//! The fork's cheaper Metal encoding: command buffers created on first use,
//! bindings skipped when the slot already holds them, staging buffers reused.
//!
//! None of it may be visible, so these check results through the public API.
//! They run on every backend the machine has.

use std::time::Duration;

use nana_wgpu_fork_tests::{device, no_adapter};

const BACKENDS: [wgpu::Backends; 3] = [
    wgpu::Backends::METAL,
    wgpu::Backends::DX12,
    wgpu::Backends::VULKAN,
];

/// Offset alignment every adapter accepts.
const STRIDE: u64 = 256;

/// Software adapters take their time; a hung device still fails the test.
const GPU_TIMEOUT: Duration = Duration::from_secs(15);

fn on_each_backend(
    test: &str,
    features: wgpu::Features,
    run: impl Fn(&wgpu::Device, &wgpu::Queue),
) {
    let _gpu_guard = nana_wgpu_fork_tests::gpu_lock();
    for backend in BACKENDS {
        match device(backend, features) {
            Some((_, device, queue)) if device.features().contains(features) => {
                run(&device, &queue);
            }
            _ => no_adapter(test, backend),
        }
    }
}

fn buffer(device: &wgpu::Device, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("encoding overhead test"),
        size,
        usage: usage | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    })
}

fn read(device: &wgpu::Device, queue: &wgpu::Queue, from: &wgpu::Buffer) -> Vec<u8> {
    let to = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("encoding overhead readback"),
        size: from.size(),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(from, 0, &to, 0, from.size());
    queue.submit([encoder.finish()]);
    to.slice(..)
        .map_async(wgpu::MapMode::Read, |result| result.unwrap());
    device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(GPU_TIMEOUT),
        })
        .unwrap();
    to.slice(..).get_mapped_range().unwrap().to_vec()
}

/// The first `u32` of each `STRIDE` bytes.
fn slots(bytes: &[u8]) -> Vec<u32> {
    bytes
        .chunks(STRIDE as usize)
        .map(|slot| u32::from_ne_bytes(slot[..4].try_into().unwrap()))
        .collect()
}

#[test]
fn empty_command_buffers_complete_and_cost_no_budget() {
    on_each_backend(
        "empty_command_buffers",
        wgpu::Features::empty(),
        |device, queue| {
            // More finished, unsubmitted command buffers than a Metal queue has
            // (4096), all of them empty.
            let empties: Vec<_> = (0..5000)
                .map(|_| device.create_command_encoder(&Default::default()).finish())
                .collect();

            // Work still goes through while they are held, wherever the empty
            // ones sit in the submission.
            let from = buffer(device, STRIDE, wgpu::BufferUsages::empty());
            let to = buffer(device, STRIDE, wgpu::BufferUsages::empty());
            queue.write_buffer(&from, 0, &7u32.to_ne_bytes());
            let mut encoder = device.create_command_encoder(&Default::default());
            encoder.push_debug_group("a group with nothing encoded yet");
            encoder.copy_buffer_to_buffer(&from, 0, &to, 0, STRIDE);
            encoder.pop_debug_group();
            let mut empties = empties.into_iter();
            let before = empties.next();
            let after = empties.next();
            queue.submit(before.into_iter().chain([encoder.finish()]).chain(after));
            assert_eq!(slots(&read(device, queue, &to)), [7]);

            // A submission with nothing in it still completes.
            let (sender, receiver) = std::sync::mpsc::channel();
            let index = queue.submit(empties);
            queue.on_submitted_work_done(move || sender.send(()).unwrap());
            device
                .poll(wgpu::PollType::Wait {
                    submission_index: Some(index),
                    timeout: Some(GPU_TIMEOUT),
                })
                .unwrap();
            receiver.try_recv().unwrap();
        },
    );
}

/// Every way a buffer slot can change between two dispatches: another buffer,
/// another offset, back to the first, and immediates taking over the slot of a
/// buffer that is then bound again.
#[test]
fn rebinding_reaches_the_shader() {
    on_each_backend(
        "rebinding_reaches_the_shader",
        wgpu::Features::IMMEDIATES,
        |device, queue| {
            let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(4),
                },
                count: None,
            };
            let layout = |entries: &[wgpu::BindGroupLayoutEntry]| {
                device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: None,
                    entries,
                })
            };
            let output = layout(&[entry(
                0,
                wgpu::BufferBindingType::Storage { read_only: false },
            )]);
            let input = layout(&[entry(0, wgpu::BufferBindingType::Uniform)]);
            let pipeline = |source: &str, groups: &[Option<&wgpu::BindGroupLayout>], immediates| {
                let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: None,
                    source: wgpu::ShaderSource::Wgsl(source.into()),
                });
                let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: groups,
                    immediate_size: immediates,
                });
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: None,
                    layout: Some(&layout),
                    module: &module,
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    cache: None,
                })
            };
            let from_buffer = pipeline(
                "@group(0) @binding(0) var<storage, read_write> output: u32;
                 @group(1) @binding(0) var<uniform> value: u32;
                 @compute @workgroup_size(1) fn main() { output = value; }",
                &[Some(&output), Some(&input)],
                0,
            );
            let from_immediates = pipeline(
                "@group(0) @binding(0) var<storage, read_write> output: u32;
                 // naga's HLSL backend takes immediates only as a struct.
                 struct Immediates { value: u32 }
                 var<immediate> immediates: Immediates;
                 @compute @workgroup_size(1) fn main() { output = immediates.value; }",
                &[Some(&output)],
                4,
            );

            let results = buffer(device, STRIDE * 8, wgpu::BufferUsages::STORAGE);
            let inputs = [10u32, 20].map(|base| {
                let inputs = buffer(device, STRIDE * 2, wgpu::BufferUsages::UNIFORM);
                for slot in 0..2 {
                    queue.write_buffer(&inputs, STRIDE * slot, &(base + slot as u32).to_ne_bytes());
                }
                inputs
            });
            let group = |layout, buffer| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer,
                            offset: 0,
                            size: wgpu::BufferSize::new(4),
                        }),
                    }],
                })
            };
            let output_group = group(&output, &results);
            let input_groups = inputs.each_ref().map(|inputs| group(&input, inputs));

            enum Value {
                /// Input buffer and slot in it.
                Buffer(usize, u32),
                Immediate(u32),
            }
            use Value::*;
            let dispatches = [
                Buffer(0, 0),
                Buffer(0, 1),
                Buffer(1, 1),
                Buffer(0, 1),
                Immediate(30),
                Buffer(0, 1),
                Buffer(1, 0),
                Buffer(1, 0),
            ];
            let mut encoder = device.create_command_encoder(&Default::default());
            // Twice, so that a second pass starts from the first one's bindings.
            for pass_index in 0..2 {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                for (slot, value) in dispatches.iter().enumerate() {
                    if slot / 4 != pass_index {
                        continue;
                    }
                    let offset = slot as u32 * STRIDE as u32;
                    match *value {
                        Buffer(inputs, input_slot) => {
                            pass.set_pipeline(&from_buffer);
                            pass.set_bind_group(0, &output_group, &[offset]);
                            pass.set_bind_group(
                                1,
                                &input_groups[inputs],
                                &[input_slot * STRIDE as u32],
                            );
                        }
                        Immediate(value) => {
                            pass.set_pipeline(&from_immediates);
                            pass.set_bind_group(0, &output_group, &[offset]);
                            pass.set_immediates(0, &value.to_ne_bytes());
                        }
                    }
                    pass.dispatch_workgroups(1, 1, 1);
                }
            }
            queue.submit([encoder.finish()]);
            assert_eq!(
                slots(&read(device, queue, &results)),
                [10, 11, 21, 11, 30, 11, 20, 20]
            );
        },
    );
}

/// Uploads of many sizes, frame after frame with several in flight, each land
/// intact: no buffer goes around while the GPU still reads it.
#[test]
fn reused_staging_buffers_hold_only_their_upload() {
    on_each_backend(
        "reused_staging",
        wgpu::Features::empty(),
        |device, queue| {
            const SIZES: [u64; 6] = [4, 252, 260, 4096, 70_000, 2 << 20];
            const FRAMES: u8 = 24;
            let targets = SIZES.map(|size| buffer(device, size, wgpu::BufferUsages::empty()));
            let kept: Vec<_> = (0..FRAMES)
                .map(|frame| {
                    let mut encoder = device.create_command_encoder(&Default::default());
                    let kept = SIZES.map(|size| buffer(device, size, wgpu::BufferUsages::empty()));
                    for ((target, kept), size) in targets.iter().zip(&kept).zip(SIZES) {
                        queue.write_buffer(target, 0, &vec![frame + 1; size as usize]);
                        encoder.copy_buffer_to_buffer(target, 0, kept, 0, size);
                    }
                    queue.submit([encoder.finish()]);
                    device.poll(wgpu::PollType::Poll).unwrap();
                    kept
                })
                .collect();
            for (frame, kept) in kept.iter().enumerate() {
                for kept in kept {
                    let bytes = read(device, queue, kept);
                    assert!(
                        bytes.iter().all(|&byte| byte == frame as u8 + 1),
                        "frame {frame}, {} bytes",
                        bytes.len()
                    );
                }
            }

            // What a view leaves unwritten is zero, not an earlier upload.
            let target = &targets[3];
            queue
                .write_buffer_with(target, 0, wgpu::BufferSize::new(4096).unwrap())
                .unwrap()
                .slice(..4)
                .copy_from_slice(&[9; 4]);
            let bytes = read(device, queue, target);
            assert_eq!(bytes[..4], [9; 4]);
            assert!(bytes[4..].iter().all(|&byte| byte == 0));
        },
    );
}
