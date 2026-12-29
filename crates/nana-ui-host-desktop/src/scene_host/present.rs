//! Scene host present coordination.

use super::*;
use crate::hosted_context::SurfaceFrame;
#[cfg(any(target_os = "macos", target_os = "windows"))]
use nana_ui_renderer::SceneGpuRendererRegistry;

/// A frame slot for one window present, or nothing when every slot is in
/// flight. Callers acquire the swapchain only after this returns. Slots free
/// in completion callbacks, which run when the device is polled: poll once
/// without waiting before giving up.
pub(super) fn reserve_scene_host_frame(
    gpu: &nana_gpu::GpuContext,
    label: &'static str,
) -> Option<nana_gpu::FrameContext> {
    gpu.try_begin_frame(label).or_else(|| {
        gpu.poll();
        gpu.try_begin_frame(label)
    })
}

impl<Program: RuntimeProgram> WindowManager<Program> {
    /// `true` when prepare ran (encode may have been skipped). `false` on abort.
    pub(super) fn tick_hidden_gpu(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
    ) -> bool {
        if self.render_suspended {
            return false;
        }
        if self.graphics.take_device_lost() {
            self.recover_device(event_loop);
            return false;
        }
        if !self.window_contexts.contains_key(&id) {
            return false;
        }
        self.sync_compositor_clock(id);
        self.program.prepare_window_frame(id, &self.context_for(id));
        let output = self.sync_window_output(id)
            && self
                .program
                .window_output(id)
                .is_some_and(|config| config.while_hidden);
        if output {
            // A zero-sized window still flushes and draws its output, at the
            // last size it had a surface for (Issue #304).
            if !super::schedule::drawable_surface(self.output_geometry_of(id).physical_size) {
                return true;
            }
            // The output needs the document flushed; it shares the frame
            // with the window's producers.
            let producers = self.program.scene_resource_producers(id);
            return self.tick_hidden_output(event_loop, id, producers);
        }
        if !super::schedule::drawable_surface(self.geometry_of(id).physical_size) {
            return true;
        }
        let Some(producers) = self.program.scene_resource_producers(id) else {
            self.producer_frames.remove(id);
            return true;
        };
        let Some(scene) = self
            .program
            .read_document(id, |document| document.shared_scene())
        else {
            return false;
        };
        let Some(producer_frame) =
            self.prepare_window_producers(id, scene.as_ref(), Some(&producers))
        else {
            return true;
        };
        let Some(mut frame) =
            reserve_scene_host_frame(self.graphics.gpu(), "NanaUI hidden gpu tick")
        else {
            self.retry_frame_soon(id);
            return false;
        };
        match self.encode_window_producers(
            scene.as_ref(),
            Some(&producers),
            Some(producer_frame),
            &mut frame,
        ) {
            Ok(encoded) => {
                let submission = frame.submit();
                self.commit_window_producers(encoded, &submission);
                true
            }
            Err(error) => {
                drop(frame);
                self.program
                    .report_host_failure(HostFailure::ResourceProduction { window: id, error });
                false
            }
        }
    }

    fn rearm_frame_demand(&mut self, id: WindowId) {
        self.update_frame_schedule(id, crate::runtime_host::FrameSchedule::defer);
    }

    /// Every frame slot is in flight: try again shortly, whatever the window
    /// asked for, since the slots free without anything asking for a frame.
    pub(super) fn retry_frame_soon(&mut self, id: WindowId) {
        self.update_frame_schedule(id, crate::runtime_host::FrameSchedule::retry);
    }

    fn serve_frame_demand(&mut self, id: WindowId) {
        self.update_frame_schedule(id, crate::runtime_host::FrameSchedule::advance_served);
    }

    /// A frame may close its own window; a closed window keeps no schedule.
    fn update_frame_schedule(
        &mut self,
        id: WindowId,
        update: impl FnOnce(
            &mut crate::runtime_host::FrameSchedule,
            nana_ui_renderer::FrameDemand,
            Instant,
        ) -> Option<Instant>,
    ) {
        if !self.window_contexts.contains_key(&id) {
            return;
        }
        let demand = self.window_frame_demand(id);
        update(
            self.frame_schedules.entry(id).or_default(),
            demand,
            Instant::now(),
        );
    }

    pub(super) fn redraw(&mut self, event_loop: &dyn ActiveEventLoop, id: WindowId) {
        if self.render_suspended || !self.can_present(id) {
            self.rearm_frame_demand(id);
            return;
        }
        // The next frame is paced from here, so this frame's own work does
        // not stretch the period (`FrameSchedule::note_presented`).
        let began = Instant::now();
        let frame_started = nana_diagnostics::metrics_enabled().then_some(began);
        if frame_started.is_some() {
            // Deliver completion callbacks of earlier submissions for
            // `gpu.completion`. Before the device-lost check, so a loss this
            // poll reports is handled in this frame either way.
            crate::host_diagnostics::poll_completions(self.graphics.gpu());
        }
        if self.graphics.take_device_lost() {
            self.recover_device(event_loop);
            self.rearm_frame_demand(id);
            return;
        }
        if !self.window_contexts.contains_key(&id) {
            self.rearm_frame_demand(id);
            return;
        }
        // Until the startup thread's painter arrives the splash, or nothing,
        // stays up; its arrival wakes the loop and asks for this frame again.
        if !self.take_startup_painter(false) {
            self.rearm_frame_demand(id);
            return;
        }
        // AppKit calls this synchronously from its live-resize tracking loop.
        // A step inside the commit interval returns before surface configure
        // and document layout; the drawable already on screen stays up.
        if self.defer_native_live_resize(id) {
            return;
        }
        // Before the program's messages and frame hook, which may start a
        // reveal or a motion; once more below, just ahead of the flush.
        self.sync_compositor_clock(id);
        let queued = self.drain_program_messages(id);
        self.apply_update(event_loop, queued, Some(id));
        self.then(event_loop, move |host, event_loop| {
            host.present_window(event_loop, id, began, frame_started);
        });
    }

    /// Draw and present `id`'s frame, once its messages have been applied.
    fn present_window(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        id: WindowId,
        began: Instant,
        frame_started: Option<Instant>,
    ) {
        use nana_diagnostics::framework::host as stage;
        if event_loop.exiting() || self.render_suspended || !self.can_present(id) {
            self.rearm_frame_demand(id);
            return;
        }
        let size_out_of_sync = self
            .window_contexts
            .get(&id)
            .is_some_and(|host| host.surface.physical_size() != host.geometry.physical_size);
        if size_out_of_sync {
            self.sync_geometry(id);
        }
        let mut stage_clock = crate::host_diagnostics::PresentationClock::start();
        self.program.prepare_window_frame(id, &self.context_for(id));
        stage_clock.mark(&stage::PRESENTATION_PREPARE_NS);
        self.sync_window_output(id);
        self.sync_compositor_clock(id);
        self.reconcile_browser_lifetimes();
        // The content's geometry: under a content zoom the document lays out
        // in a smaller logical viewport and paints at a larger scale.
        let geometry = self.content_geometry_of(id);
        let material = self.material_of(id);
        let viewport = LayoutViewport::new(geometry.logical_size.0, geometry.logical_size.1);
        let a11y_enabled = self.is_accessibility_activated(id);
        let Some(flush) = self.program.write_document(id, |document| {
            document.set_accessibility_enabled(a11y_enabled);
            document
                .context_mut()
                .set_scale_factor(geometry.scale_factor);
            nana_ui_renderer::__framework::flush_presentation(
                document,
                viewport,
                &mut self.driver.text,
            )
        }) else {
            self.program
                .report_host_failure(HostFailure::MissingDocument { window: id });
            self.fail_output_trace(id);
            self.rearm_frame_demand(id);
            return;
        };
        let update = match flush {
            Ok(update) => update,
            Err(error) => {
                self.fail_output_trace(id);
                // The frame did not settle; Runtime restored its dirty work,
                // so the next redraw retries. Skipping keeps the process alive.
                self.program
                    .report_host_failure(HostFailure::FrameDidNotSettle {
                        window: id,
                        error: error.to_string(),
                    });
                self.rearm_frame_demand(id);
                return;
            }
        };
        // A cursor declaration can change under a resting pointer; the
        // Runtime re-derives it once the document's computed styles settle.
        if update.cursor_changed {
            self.refresh_window_input(id, Some(event_loop));
        }
        self.sync_native_window_controls(id, &update);
        let Some(pending) = self.accessibility_pending_mut(id) else {
            self.rearm_frame_demand(id);
            return;
        };
        pending.stage(update.accessibility);
        let Some(scene) = self
            .program
            .write_document(id, |document| document.shared_scene())
        else {
            self.program
                .report_host_failure(HostFailure::MissingDocument { window: id });
            self.fail_output_trace(id);
            self.rearm_frame_demand(id);
            return;
        };
        self.sync_native_browsers(id, scene.as_ref());
        self.sync_shadow_body(id, scene.as_ref());
        self.sync_input_region(id);
        let frame_plan = scene.frame_plan().ok();
        self.update_image_targets(id, scene.as_ref(), frame_plan.as_deref());
        let Some(host) = self.window_contexts.get(&id) else {
            return;
        };
        let profile = host.surface.profile().scene_profile();
        // Display HDR metadata is cached by the surface and refreshed only on
        // window/display events.  It is a presentation uniform, not part of
        // the profile/pipeline cache key, so headroom changes do not rebuild
        // Scene state or shaders.
        let presentation_parameters = host.surface.presentation_parameters();
        // Decided before the drawable is acquired: a macOS handoff changes how
        // this frame is presented.
        let takes_over = self.prepare_startup_frame(id);
        // A primary window under its splash lays out and settles like any
        // other, so a takeover finds its first frame ready, but presents
        // nothing until something asked to take over.
        if self.startup_holds(id) {
            self.rearm_frame_demand(id);
            return;
        }
        // Take a frame slot before the drawable. A transparent swapchain has
        // nothing else to composite once its drawable is taken, so waiting
        // for a slot after acquiring it blanks the window; with every slot in
        // flight the presented frame stays on screen and this one is skipped.
        let trace_enabled = self.program.output_trace_enabled(id);
        stage_clock.mark(&stage::PRESENTATION_SETTLE_NS);
        let Some(mut recording) =
            reserve_scene_host_frame(self.graphics.gpu(), "NanaUI scene host frame")
        else {
            nana_diagnostics::metric!(nana_diagnostics::framework::gpu::FRAMES_SKIPPED);
            self.defer_output_trace(
                id,
                nana_ui_renderer::output::OutputTraceDeferral::FrameSlots,
            );
            self.retry_frame_soon(id);
            return;
        };
        stage_clock.mark(&stage::PRESENTATION_RESERVE_NS);
        self.resize_window(id);
        let frame = match self.acquire_frame(id) {
            Ok(SurfaceFrame::Ready(frame)) => frame,
            Ok(SurfaceFrame::Retry) => {
                drop(recording);
                self.defer_output_trace(
                    id,
                    nana_ui_renderer::output::OutputTraceDeferral::SurfaceAcquire,
                );
                self.request_redraw_urgent(id);
                return;
            }
            Ok(SurfaceFrame::Skipped) => {
                drop(recording);
                self.defer_output_trace(
                    id,
                    nana_ui_renderer::output::OutputTraceDeferral::SurfaceAcquire,
                );
                nana_diagnostics::metric!(nana_diagnostics::framework::gpu::FRAMES_SKIPPED);
                self.rearm_frame_demand(id);
                return;
            }
            Err(error) => {
                drop(recording);
                self.fail_output_trace(id);
                self.rearm_frame_demand(id);
                self.suspend_surface(id, error);
                return;
            }
        };
        stage_clock.mark(&stage::PRESENTATION_ACQUIRE_NS);
        let tex_size = [frame.texture.width(), frame.texture.height()];
        let surface_size_diverged =
            tex_size != [geometry.physical_size.0, geometry.physical_size.1];
        let target = nana_gpu::__framework::render_target(
            self.graphics.gpu(),
            frame
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default()),
            frame.texture.format(),
            tex_size,
        );
        // Everything recorded for this window goes into one frame. On every
        // failure path it is dropped before the surface texture it targets:
        // nothing may still reference the texture the surface is asked to
        // abandon (DX12), and dropping it rolls the painter's retained writes
        // back.
        let producers = self.program.scene_resource_producers(id);
        let producer_frame = self.prepare_window_producers(id, scene.as_ref(), producers.as_ref());
        let encoded_producers = match self.encode_window_producers(
            scene.as_ref(),
            producers.as_ref(),
            producer_frame,
            &mut recording,
        ) {
            Ok(encoded) => encoded,
            Err(error) => {
                drop(recording);
                drop(target);
                self.discard_frame(id, frame);
                self.fail_output_trace(id);
                self.program
                    .report_host_failure(HostFailure::ResourceProduction { window: id, error });
                self.rearm_frame_demand(id);
                return;
            }
        };
        stage_clock.mark(&stage::PRESENTATION_RESOURCES_NS);
        let host_textures = self.program.host_textures(id);
        if let Some(registry) = host_textures.as_ref() {
            if let Some(plan) = frame_plan.as_ref() {
                let kept = match self.texture_subscriptions.get_mut(&id) {
                    Some((at, subscribed, subscription))
                        if nana_ui_renderer::__framework::texture_subscription_observes(
                            subscription,
                            registry,
                        ) =>
                    {
                        Some((at, &**subscribed))
                    }
                    _ => None,
                };
                if let Err(drawn) =
                    scene_list_is_kept(kept, scene.as_ref(), plan.host_texture_slots())
                {
                    let pending = Arc::clone(&self.texture_redraws);
                    let proxy = self.proxy.clone();
                    let observed = Arc::clone(&plan.host_texture_slots);
                    let subscription = registry.subscribe(move |slot| {
                        if slot.is_empty() || observed.iter().any(|entry| entry.as_str() == slot) {
                            pending.lock().expect("texture redraws").insert(id);
                            proxy.wake_up();
                        }
                    });
                    self.texture_subscriptions.insert(
                        id,
                        (drawn, Arc::clone(&plan.host_texture_slots), subscription),
                    );
                }
            }
        } else {
            self.texture_subscriptions.remove(&id);
        }
        let theme = self.resolve_window_theme(id);
        let window_background = self.program.window_background_for(id);
        let fetch_host = self.program.resource_fetch_host(id);
        let clear_material = if self
            .window_contexts
            .get(&id)
            .is_some_and(|host| host.surface_handoff.paints_opaque_clear())
        {
            MaterialOutcome::chosen_solid()
        } else {
            material
        };
        let mut viewport =
            scene_paint_viewport(&geometry, clear_material, theme.as_ref(), window_background);
        if surface_size_diverged {
            viewport.physical_size = tex_size;
        }
        let profile = nana_ui_renderer::__framework::effective_presentation_profile_for_frame(
            &profile,
            scene.as_ref(),
            viewport.clear_color,
            host_textures.as_ref(),
        );
        // Only the native-content path inserts into the registry.
        #[allow(unused_mut)]
        let mut gpu_renderers = self.program.scene_gpu_renderers(id);
        #[cfg(target_os = "windows")]
        let windows_composition = self
            .window_contexts
            .get(&id)
            .and_then(|host| host.surface.windows_composition())
            .cloned();
        #[cfg(target_os = "windows")]
        let composition = windows_composition
            .as_ref()
            .map(|composition| composition.tree().clone());
        #[cfg(target_os = "macos")]
        let composition = self.native_layer_tree(id, &scene);
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let has_native_content = if let Some(composition) = composition.as_ref() {
            match self.sync_native_content(
                id,
                composition,
                &scene,
                geometry.logical_size,
                geometry.scale_factor,
                tex_size,
            ) {
                Ok(true) => {
                    // Native content is drawn into the painter's linear
                    // working target, which is fp16 for P3/HDR profiles and
                    // extended-color scenes. Caching it by the acquired
                    // surface format would create an incompatible pipeline
                    // when that target is unorm.
                    let renderer = self
                        .native_renderers
                        .entry(profile.working_format())
                        .or_default()
                        .clone();
                    gpu_renderers
                        .get_or_insert_with(SceneGpuRendererRegistry::new)
                        .insert(nana_ui_runtime::NATIVE_CONTENT_RENDERER, renderer);
                    true
                }
                Ok(false) => false,
                Err(error) => {
                    drop(recording);
                    drop(target);
                    self.discard_frame(id, frame);
                    self.fail_output_trace(id);
                    self.program
                        .report_host_failure(HostFailure::ResourceProduction { window: id, error });
                    self.rearm_frame_demand(id);
                    return;
                }
            }
        } else {
            nana_ui_renderer::__framework::scene_has_native_content(&scene)
        };
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let has_native_content = nana_ui_renderer::__framework::scene_has_native_content(&scene);
        // Subpixel text only onto an sRGB frame whose alpha stays opaque when
        // presented: DirectComposition surfaces negotiate `PreMultiplied` even
        // for solid windows, and an opaque clear + dual-source alpha=1.0
        // keeps every presented pixel opaque without colored fringes.
        let opaque = self.window_contexts.get(&id).is_some_and(|host| {
            surface_is_opaque_srgb(
                host.surface.alpha_mode(),
                host.presentation.effective().wants_transparent_surface(),
                &viewport,
                profile,
                has_native_content,
            )
        });
        let output_step = self.plan_window_output(
            id,
            scene.as_ref(),
            host_textures.as_ref(),
            gpu_renderers.as_ref(),
            producers.as_ref(),
            viewport.clear_color,
        );
        let output_shares_window = if let Some(state) = self.window_outputs.get_mut(&id) {
            state.can_share_window(
                self.graphics.gpu(),
                &geometry,
                profile,
                viewport,
                opaque,
                has_native_content,
            );
            state.shares_direct_frame(output_step.as_ref())
        } else {
            false
        };
        let target_id = nana_ui_renderer::RenderTargetId(id.0);
        let alpha = surface_alpha_encoding(opaque, &viewport, profile, has_native_content);
        let text_aa = opaque
            .then(nana_ui_renderer::__framework::SubpixelOrder::system)
            .flatten();
        let configure_generation = self
            .window_contexts
            .get(&id)
            .map_or(0, |host| host.surface.configure_generation());
        // What this backbuffer still shows, if the swapchain kept its pixels
        // since the painter last painted them: the painter then writes only
        // what has changed since. A frame that shares the window's output is
        // not painted onto the buffer by the painter at all.
        let buffer_index = frame.buffer_index();
        let held = self.backbuffers.entry(id).or_default().held(
            configure_generation,
            buffer_index,
            frame.preserved() && !output_shares_window,
        );
        let direct = nana_ui_renderer::__framework::DirectPresentation {
            id: target_id,
            profile,
            viewport,
            alpha,
            text_aa,
            parameters: presentation_parameters,
            held,
        };
        stage_clock.mark(&stage::PRESENTATION_PLAN_NS);
        // This frame samples every host texture slot as it stands now, so a
        // wake for this window queued before here is answered by it. Above
        // all the one its own `prepare_window_frame` raised by binding a
        // producer frame into a slot: left queued, every producer frame
        // presented twice. A slot replaced from here on queues a fresh wake.
        if let Ok(mut pending) = self.texture_redraws.lock() {
            pending.remove(&id);
        }
        let (output, encoded_presentation) = match self.encode_presentation(
            id,
            output_step,
            Some(direct),
            scene.as_ref(),
            &mut recording,
            Some(&target),
            host_textures.as_ref(),
            gpu_renderers.as_ref(),
            fetch_host,
        ) {
            Ok(encoded) => encoded,
            Err(error) => {
                drop(recording);
                drop(target);
                self.backbuffers.remove(&id);
                self.discard_frame(id, frame);
                self.fail_output_trace(id);
                self.program
                    .report_host_failure(HostFailure::UnpaintableScene {
                        window: id,
                        error: error.to_string(),
                    });
                self.rearm_frame_demand(id);
                return;
            }
        };
        let shared_paint = encoded_presentation.shared;
        let direct_ui = encoded_presentation.direct_ui;
        let direct_presented = !shared_paint && direct_ui;
        // What the painter left on the backbuffer, when it is the painter's
        // frame that the buffer shows.
        let painted = if direct_presented {
            encoded_presentation.painted
        } else {
            nana_ui_renderer::__framework::TargetPainted::default()
        };
        stage_clock.mark(&stage::PRESENTATION_ENCODE_NS);
        let submission = recording.submit();
        stage_clock.mark(&stage::PRESENTATION_SUBMIT_NS);
        self.commit_window_producers(encoded_producers, &submission);
        let trace_waits = trace_enabled
            .then(|| nana_ui_renderer::output::OutputTraceWait::from_submission(&submission));
        if let Some(state) = self.window_outputs.get_mut(&id) {
            state.trace_host_submission(direct_ui, trace_waits);
        }
        let output = self.complete_window_output(id, output, &submission);
        let mut output_work = self
            .window_outputs
            .get(&id)
            .map(|state| state.last_work())
            .unwrap_or_default();
        output_work.ui_renders += usize::from(direct_ui);
        output_work.submissions = 1;
        let gpu_work = encoded_presentation.gpu_work;
        self.record_presentation_work(id, output_work, gpu_work);
        if frame_started.is_some() {
            crate::host_diagnostics::watch_submission(nana_gpu::__framework::queue(
                self.graphics.gpu(),
            ));
        }
        let submit = submission.cpu_duration();
        if let Some(painter) = self.painter.as_mut() {
            painter.record_submit(&submission);
        }
        stage_clock.mark(&stage::PRESENTATION_POST_SUBMIT_NS);
        // What the painter wrote brought this buffer up from the frame it
        // held; the dirty rectangle is about the frame on screen.
        let screen_damage = self.backbuffers.entry(id).or_default().present(
            configure_generation,
            buffer_index,
            painted,
        );
        if let Some(rect) = screen_damage {
            self.graphics
                .present_frame_with_damage(frame, &[[rect.x, rect.y, rect.width, rect.height]]);
        } else {
            self.graphics.present_frame(frame);
        }
        #[cfg(target_os = "windows")]
        if let Some(window) = self.window(id) {
            nana_window::validate_client_area(window.as_ref());
        }
        self.note_window_presented(id, began);
        self.note_surface_handoff_presented(id, Instant::now());
        stage_clock.mark(&stage::PRESENTATION_PRESENT_NS);
        self.note_native_live_resize_presented(id);
        crate::host_diagnostics::frame_presented(frame_started, submit, gpu_work);
        if id == WindowId::PRIMARY {
            crate::host_diagnostics::record_refresh_rate(
                self.window_contexts
                    .get(&id)
                    .and_then(|host| host.refresh_rate_millihertz),
            );
        }
        if let Some(host) = self.window_contexts.get_mut(&id) {
            self.graphics.apply_pending_reconfigure(&mut host.surface);
        }
        if surface_size_diverged {
            self.sync_geometry(id);
            self.request_redraw_urgent(id);
        }
        self.serve_frame_demand(id);
        // Before any program callback can move the document away from the
        // scene just painted.
        if shared_paint {
            let targets = self
                .window_outputs
                .get(&id)
                .map(|state| state.target_ids())
                .unwrap_or_default();
            self.commit_image_sizes(id, nana_ui_renderer::__framework::output_profile(), targets);
        } else {
            self.commit_image_sizes(id, profile, [nana_ui_renderer::RenderTargetId(id.0)]);
        }
        if direct_ui {
            self.observe_direct_output_trace(id, profile, viewport.physical_size, trace_waits);
        } else {
            self.direct_output_traces.remove(&id);
        }
        // The one transaction boundary for this window's composition tree.
        // Backends stage; the host publishes, and only when something was
        // staged — a retained compositor does not follow the GPU's frame rate.
        #[cfg(target_os = "windows")]
        if let Some(composition) = windows_composition
            && let Err(error) = composition.commit()
        {
            self.fail_output_trace(id);
            self.program
                .report_host_failure(HostFailure::ResourceProduction {
                    window: id,
                    error: error.to_string(),
                });
            self.request_redraw(id);
            return;
        }
        self.deliver_window_output(id, output);
        // The frame is presented (and, on Windows, its composition published):
        // it may now show a primary held without a splash, and end the startup.
        self.startup_window_presented(id);
        if takes_over {
            self.startup_frame_presented(event_loop);
        }
        // Publish semantics for the frame just presented. Application callbacks
        // below may commit new work intended for the next frame.
        #[cfg(not(target_os = "android"))]
        if !self.is_live_resize(id) {
            self.synchronize_accessibility(id);
        }
        // Layout moved the caret, or the field under it: the IME follows.
        self.refresh_window_input(id, None);
        stage_clock.mark(&stage::PRESENTATION_FINISH_NS);
        let mut update = self
            .program
            .window_frame_presented(id, &self.context_for(id));
        if self.driver.bind_after_present.remove(&id) {
            update = update.merge(self.program.bind_window(id, &self.context_for(id)));
        }
        self.sync_appearance();
        self.apply_update(event_loop, update, None);
    }
    /// Hands the natural sizes `targets` of the `profile` painter learned
    /// while painting `id`'s scene to its document (Issue #263), once the
    /// frame is presented. The boxes that read them lay out on the next
    /// frame, which is asked for.
    pub(super) fn commit_image_sizes(
        &mut self,
        id: WindowId,
        _profile: nana_ui_renderer::ScenePresentationProfile,
        targets: impl IntoIterator<Item = nana_ui_renderer::RenderTargetId>,
    ) {
        let Some(painter) = self.painter.as_mut() else {
            return;
        };
        let sizes: Vec<_> = targets
            .into_iter()
            .flat_map(|target| painter.take_image_natural_sizes(Some(target)))
            .collect();
        if sizes.is_empty() {
            return;
        }
        let committed = self.program.write_document(id, |document| {
            nana_ui_renderer::commit_image_natural_sizes(document.context_mut(), &sizes)
        });
        match committed {
            Some(Ok(true)) => self.request_redraw(id),
            Some(Ok(false)) | None => {}
            Some(Err(error)) => self
                .program
                .report_host_failure(HostFailure::ResourceProduction {
                    window: id,
                    error: error.to_string(),
                }),
        }
    }

    /// The layers below this window's UI, made when its scene first has
    /// native content to put there. `None` while its surface has no alpha to
    /// open for them, or when AppKit gives it no place below the UI.
    #[cfg(target_os = "macos")]
    fn native_layer_tree(
        &mut self,
        id: WindowId,
        scene: &nana_ui_scene::UiScene,
    ) -> Option<nana_window::native_layer::MacosLayerTree> {
        if let Some(tree) = self.native_layers.get(&id) {
            return Some(tree.clone());
        }
        let host = self.window_contexts.get(&id)?;
        if host.surface.alpha_mode() == nana_ui_renderer::SurfaceAlphaMode::Opaque
            || !nana_ui_renderer::__framework::scene_has_native_content(scene)
        {
            return None;
        }
        let window = Arc::clone(host.surface.window());
        match nana_window::native_layer::MacosLayerTree::new(window) {
            Ok(tree) => {
                self.native_layers.insert(id, tree.clone());
                Some(tree)
            }
            Err(error) => {
                self.program
                    .report_host_failure(HostFailure::ResourceProduction {
                        window: id,
                        error: error.to_string(),
                    });
                None
            }
        }
    }

    /// Mirrors this frame's native-content regions into the window's
    /// composition tree, doing nothing when nothing they depend on moved.
    ///
    /// Returns whether the scene has native content at all, which is what
    /// decides if the opening renderer has to be registered for this frame.
    /// The decision itself lives on [`nana_ui_renderer::__framework::NativeContentMirror`]; this only
    /// hands the result to the backend.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn sync_native_content(
        &mut self,
        id: WindowId,
        composition: &dyn std::any::Any,
        scene: &nana_ui_scene::UiScene,
        logical_size: (f32, f32),
        scale_factor: f32,
        physical_size: [u32; 2],
    ) -> Result<bool, String> {
        // The mirror stays in the map across the backend call: the context that
        // call receives reports this window's mirroring counters, and taking the
        // mirror out would hand the backend zeros.
        let outcome = self.native_content.entry(id).or_default().sync_with_scale(
            scene,
            nana_ui_scene::SceneRect {
                x: 0.0,
                y: 0.0,
                width: logical_size.0,
                height: logical_size.1,
            },
            scale_factor,
            physical_size,
        )?;
        // Whether the opening renderer is needed this frame is a property of
        // the scene, not of how many regions survived clipping: an
        // unregistered custom renderer fails the whole frame.
        let present = outcome.scene_has_native_content();
        let nana_ui_renderer::__framework::NativeContentSync::Stage { .. } = outcome else {
            return Ok(present);
        };
        // Copied out so the backend call can borrow the host. This is the
        // changed-geometry path, which already walked the scene; a settled frame
        // never gets here.
        let regions = self
            .native_content
            .get(&id)
            .map(|mirror| mirror.regions().to_vec())
            .unwrap_or_default();
        let staged = self.program.desktop_native_content_frame(
            id,
            composition,
            &regions,
            &self.context_for(id),
        );
        if staged.is_err() {
            // The backend did not take them, so the mirror must not go on
            // claiming the compositor has them — the retry after this frame's
            // failure would otherwise find itself settled and stage nothing.
            if let Some(mirror) = self.native_content.get_mut(&id) {
                mirror.invalidate();
            }
        }
        staged.map(|()| present)
    }

    fn discard_frame(&mut self, id: WindowId, frame: wgpu::SurfaceTexture) {
        if let Some(host) = self.window_contexts.get_mut(&id) {
            self.graphics.abandon_frame(&mut host.surface, frame);
        }
    }

    pub(super) fn acquire_frame(&mut self, id: WindowId) -> Result<SurfaceFrame, HostedGpuError> {
        let host = self
            .window_contexts
            .get_mut(&id)
            .ok_or(HostedGpuError::SurfaceValidation)?;
        self.graphics.acquire(&mut host.surface)
    }
    pub(super) fn recover_device(&mut self, _event_loop: &dyn ActiveEventLoop) {
        // Marks the loss handled. `nana-gpu` already recorded the
        // `gpu.device_lost` fault and its snapshot when the loss arrived.
        let _ = self.graphics.take_device_lost_report();
        if self.embedded {
            self.render_suspended = true;
            self.next_gpu_retry = None;
            return;
        }
        let mut recovery_windows = self.known_window_ids();
        if recovery_windows.is_empty() {
            // Nothing can seed a replacement device yet. The next window's
            // first frame finds the loss again and recovers with its surface.
            self.graphics.rearm_device_loss();
            return;
        }
        recovery_windows.sort_unstable();
        // Any live window may seed the replacement device, since adapter choice
        // depends on its surface. A device failure does not, so stop there.
        let mut rebuilt = None;
        let choice = self.graphics.adapter_choice().clone();
        let power_preference = self.graphics.power_preference();
        for &id in &recovery_windows {
            let surface = &mut self.window_contexts.get_mut(&id).unwrap().surface;
            match crate::hosted_context::block_on(crate::HostedGpuShared::rebuild_for_surface(
                surface,
                choice.clone(),
                power_preference,
                self.gpu_backend_policy,
            )) {
                Ok(graphics) => {
                    rebuilt = Some((id, graphics));
                    break;
                }
                Err(HostedGpuError::Device(_)) => break,
                Err(_) => {}
            }
        }
        let Some((base, graphics)) = rebuilt else {
            // Retried every GPU_RETRY_INTERVAL; report the first failure only.
            if self.next_gpu_retry.is_none() {
                nana_diagnostics::fault!(nana_diagnostics::framework::gpu::DEVICE_RECOVERY_FAILED);
            }
            self.render_suspended = true;
            self.next_gpu_retry = Some(Instant::now() + GPU_RETRY_INTERVAL);
            return;
        };
        let mut outcomes = vec![(base, Ok(()))];
        for &id in recovery_windows.iter().filter(|&&id| id != base) {
            let surface = &mut self.window_contexts.get_mut(&id).unwrap().surface;
            outcomes.push((id, graphics.recreate_surface(surface)));
        }
        self.switch_gpu(graphics, outcomes);
    }

    /// Adopt a replacement device. Windows whose surface failed on it recover
    /// individually; every other window presents on the new device immediately.
    /// Adopt `graphics`, onto which every window's surface was already rebound.
    pub(super) fn switch_gpu(
        &mut self,
        graphics: crate::HostedGpuShared,
        outcomes: Vec<(WindowId, Result<(), HostedGpuError>)>,
    ) {
        let mut failed = Vec::new();
        for (id, outcome) in outcomes {
            self.window_contexts.get_mut(&id).unwrap().surface_retry = None;
            if let Err(error) = outcome {
                failed.push((id, error));
            }
        }
        self.graphics = graphics;
        // Before the painters and the program's renderers rebuild: they
        // compile through the cache the store restores here.
        if let Some(cache) = &mut self.pipeline_cache {
            cache.replace_device(self.graphics.gpu());
        }
        self.reset_startup_latch();
        // A replacement device can be on a different backend than the one this
        // process started on. Whether a window opened from now on can reach a
        // platform compositor is that device's answer, not the old one's.
        self.composition = nana_ui_renderer::__framework::composition_available_for_backend(
            self.gpu_backend_policy,
            self.graphics.adapter_info().backend,
        );
        self.retire_window_outputs();
        if let Some(painter) = self.painter.as_mut() {
            self.retained_url_cache = Some(nana_ui_renderer::__framework::painter_take_url_cache(
                painter,
            ));
        }
        self.painter = None;
        self.native_renderers.clear();
        self.next_gpu_retry = None;
        self.render_suspended = false;
        self.bump_all_surface_generations();
        for (id, error) in failed {
            self.suspend_surface(id, error);
        }
        self.refresh_material();
        invalidate_program_host_textures(self.known_window_ids(), |id| {
            self.program.host_textures(id)
        });
        self.program.rebuild_gpu(&self.context());
        crate::host_diagnostics::record_adapter(self.graphics.adapter_info());
        nana_diagnostics::event!(nana_diagnostics::framework::gpu::DEVICE_RECOVERED);
        self.request_redraw_all();
    }
    pub(super) fn suspend_surface(&mut self, id: WindowId, error: HostedGpuError) {
        // WGPU delivers a destroyed device's callback during polling, after its
        // submissions finish. Surface failure alone must not decide its scope.
        self.graphics.gpu().poll();
        // A lost device fails every surface; leave it to process-wide recovery
        // instead of reporting per-window surface failures.
        if !self.embedded && self.graphics.is_device_lost() {
            return;
        }
        let Some(host) = self.window_contexts.get_mut(&id) else {
            return;
        };
        // Surface errors do not imply device loss. Keep the other windows alive,
        // and never let repeated appearance updates postpone or bypass this retry.
        if host.surface_retry.is_none() {
            host.surface_retry = Some(Instant::now() + GPU_RETRY_INTERVAL);
            nana_diagnostics::event!(
                nana_diagnostics::framework::gpu::SURFACE_SUSPENDED,
                window = id.0
            );
            self.program
                .report_host_failure(HostFailure::SurfaceRecovery {
                    window: id,
                    error: error.to_string(),
                });
        }
    }

    pub(super) fn retry_surfaces(&mut self, now: Instant) {
        if self.render_suspended {
            return;
        }
        let mut recovered = Vec::new();
        for id in self.known_window_ids() {
            let host = self.window_contexts.get_mut(&id).unwrap();
            if retry_surface(&mut host.surface, &mut host.surface_retry, now, |surface| {
                self.graphics.recreate_surface(surface)
            }) {
                host.applied_appearance = None;
                recovered.push(id);
            }
        }
        if recovered.is_empty() {
            return;
        }
        for id in recovered {
            self.bump_window_surface_generation(id);
            if let Err(error) = self.sync_window_material(id) {
                self.suspend_surface(id, error);
            } else {
                self.request_redraw(id);
            }
        }
    }
    /// One shared painter serves every presentation profile, sharing glyph and
    /// icon atlases, text caches, URL textures and skin materials while
    /// switching working-format pipeline sets on demand.
    pub(super) fn try_painter_mut(
        &mut self,
        profile: nana_ui_renderer::ScenePresentationProfile,
    ) -> Result<&mut SceneWgpuPainter, nana_ui_renderer::ScenePaintError> {
        if self.painter.is_none() && self.startup_painter.is_some() {
            self.take_startup_painter(true);
        }
        // A device switch clears the painter; one that still names another
        // device would only refuse every frame.
        let current = self.graphics.gpu().generation();
        if self
            .painter
            .as_ref()
            .is_some_and(|painter| painter.gpu().generation() != current)
        {
            if let Some(painter) = self.painter.as_mut() {
                self.retained_url_cache = Some(
                    nana_ui_renderer::__framework::painter_take_url_cache(painter),
                );
            }
            self.painter = None;
        }
        if self.painter.is_none() {
            let painter =
                SceneWgpuPainter::try_new_with_presentation(self.graphics.gpu(), profile)?;
            self.adopt_painter(painter);
        }
        let painter = self.painter.as_mut().expect("painter was just inserted");
        nana_ui_renderer::__framework::painter_try_select_presentation(painter, profile)?;
        Ok(painter)
    }

    pub(super) fn retain_active_presentations(&mut self) {
        let Some(painter) = self.painter.as_mut() else {
            return;
        };
        let mut profiles: Vec<nana_ui_renderer::ScenePresentationProfile> = self
            .window_contexts
            .values()
            .map(|ctx| ctx.surface.profile().scene_profile())
            .collect();
        if !self.window_outputs.is_empty() {
            profiles.push(nana_ui_renderer::__framework::output_profile());
        }
        if !profiles.is_empty() {
            nana_ui_renderer::__framework::painter_retain_presentations(painter, &profiles);
        }
    }

    /// Starts saving pipelines compiled from now on to the host's store.
    pub(super) fn watch_pipeline_cache(&mut self) {
        if let Some(cache) = &mut self.pipeline_cache {
            cache.watch(self.graphics.gpu());
        }
    }

    /// Takes the painter the startup thread built, once it has, waiting for it
    /// when `wait`. Returns whether none is still to come.
    pub(super) fn take_startup_painter(&mut self, wait: bool) -> bool {
        let Some((_, receiver)) = &self.startup_painter else {
            return true;
        };
        let received = if wait {
            receiver
                .recv()
                .map_err(|_| mpsc::TryRecvError::Disconnected)
        } else {
            receiver.try_recv()
        };
        let built = match received {
            Ok(built) => built,
            Err(mpsc::TryRecvError::Empty) => return false,
            // The thread stopped without one; a painter is built when needed.
            Err(mpsc::TryRecvError::Disconnected) => {
                self.startup_painter = None;
                self.watch_pipeline_cache();
                return true;
            }
        };
        self.startup_painter = None;
        // The startup thread restored and saved the cache before sending
        // the painter; saves from here on cannot race its restore.
        self.watch_pipeline_cache();
        startup::record_device_start(&self.startup.handle, None, Some(built.build));
        if self.painter.is_none() {
            self.adopt_painter(built.painter);
        }
        true
    }

    /// Installs a painter built elsewhere (the startup thread builds the first
    /// one alongside the device) with this host's image waker.
    pub(super) fn adopt_painter(&mut self, mut painter: SceneWgpuPainter) {
        if let Some(cache) = self.retained_url_cache.take() {
            nana_ui_renderer::__framework::painter_restore_url_cache(&mut painter, cache);
        }
        let (targets, redraws, proxy) = (
            Arc::clone(&self.image_targets),
            Arc::clone(&self.texture_redraws),
            self.proxy.clone(),
        );
        painter.set_image_update_waker(Arc::new(move |key| {
            let ids = targets
                .lock()
                .ok()
                .and_then(|targets| targets.get(key).cloned())
                .unwrap_or_default();
            if !ids.is_empty()
                && let Ok(mut pending) = redraws.lock()
            {
                pending.extend(ids);
            }
            proxy.wake_up();
        }));
        let (redraws, proxy) = (Arc::clone(&self.material_redraws), self.proxy.clone());
        let wake = self.material_waker.get_or_insert_with(|| {
            Arc::new(move || {
                redraws.store(true, std::sync::atomic::Ordering::Release);
                proxy.wake_up();
            })
        });
        painter.set_material_waker(Arc::clone(wake));
        self.note_startup_painter();
        self.painter = Some(painter);
    }
}

/// Whether the frame being presented is an opaque sRGB target suitable for
/// ClearType subpixel text.
///
/// An `Opaque` surface always qualifies; a `PreMultiplied` surface (such as
/// Windows DirectComposition) also qualifies when the window is solid, clears
/// opaquely, and has no transparent native-content openings, because the
/// scene clears alpha to `1.0` and `TEXT_FRAGMENT_DUAL_SOURCE` writes `1.0` to
/// destination alpha.
pub(crate) fn surface_is_opaque_srgb(
    alpha_mode: nana_ui_renderer::SurfaceAlphaMode,
    effective_transparent: bool,
    viewport: &nana_ui_renderer::ScenePaintViewport,
    profile: nana_ui_renderer::ScenePresentationProfile,
    has_native_content: bool,
) -> bool {
    matches!(
        profile.color_space,
        nana_ui_renderer::ScenePresentationColorSpace::Srgb
    ) && (alpha_mode == nana_ui_renderer::SurfaceAlphaMode::Opaque
        || (!effective_transparent
            && !has_native_content
            && viewport.clear
            && viewport.clear_color[3] >= 1.0 - 1.0e-5))
}

/// Selects [`AlphaEncoding`] for a window paint pass.
///
/// An opaque surface, or a cleared sRGB surface with opaque `clear_color` and
/// no transparent native-content openings, keeps destination alpha at `1.0`,
/// where `Linear` and `Gamma` alpha encoding are identical, unlocking zero-blit
/// `Direct` routing without compositor dark fringes. Scenes with
/// `NATIVE_CONTENT_RENDERER` openings on a non-opaque surface punch transparent
/// holes (`alpha = 0`) and therefore require `Gamma`.
pub(crate) fn surface_alpha_encoding(
    opaque: bool,
    viewport: &nana_ui_renderer::ScenePaintViewport,
    profile: nana_ui_renderer::ScenePresentationProfile,
    has_native_content: bool,
) -> nana_ui_renderer::AlphaEncoding {
    if opaque
        || (!has_native_content
            && viewport.clear
            && viewport.clear_color[3] >= 1.0 - 1.0e-5
            && matches!(
                profile.color_space,
                nana_ui_renderer::ScenePresentationColorSpace::Srgb
            ))
    {
        nana_ui_renderer::AlphaEncoding::Linear
    } else {
        nana_ui_renderer::AlphaEncoding::Gamma
    }
}

/// Preserve the retained native target until a complete replacement is ready.
/// A failed attempt consumes its deadline, so repeated loop wakes cannot spin.
pub(super) fn retry_surface<T, E>(
    surface: &mut T,
    deadline: &mut Option<Instant>,
    now: Instant,
    rebind: impl FnOnce(&mut T) -> Result<(), E>,
) -> bool {
    if !deadline.is_some_and(|deadline| now >= deadline) {
        return false;
    }
    match rebind(surface) {
        Ok(()) => {
            *deadline = None;
            true
        }
        Err(_) => {
            *deadline = Some(now + GPU_RETRY_INTERVAL);
            false
        }
    }
}

/// Retry suspended window surfaces and bump `surface_generation` ONLY for the
/// recovered window(s), leaving healthy sibling windows untouched.
#[cfg(test)]
pub(super) fn recover_window_surfaces<T, E>(
    windows: &mut [(
        WindowId,
        &mut T,
        &mut Option<Instant>,
        &mut u64,
        &mut nana_ui_renderer::RuntimeDocument,
    )],
    now: Instant,
    mut rebind: impl FnMut(WindowId, &mut T) -> Result<(), E>,
) -> Vec<WindowId> {
    let mut recovered = Vec::new();
    for (id, surface, retry, generation, document) in windows {
        if retry_surface(*surface, retry, now, |surface| rebind(*id, surface)) {
            let doc_gen = document.scene().surface_generation();
            let next = super::schedule::advance_surface_generation(generation, doc_gen);
            document.set_surface_generation(next);
            recovered.push(*id);
        }
    }
    recovered
}

#[cfg(test)]
mod surface_recovery_tests {
    use super::*;

    #[test]
    fn failed_window_retains_surface_and_backs_off_without_touching_healthy_window() {
        let now = Instant::now();
        let mut failed_surface = 10;
        let mut healthy_surface = 20;
        let mut failed_deadline = Some(now);
        let mut healthy_deadline = None;
        assert!(!retry_surface(
            &mut failed_surface,
            &mut failed_deadline,
            now,
            |_| Err::<(), _>("unavailable")
        ));
        assert_eq!(failed_surface, 10);
        assert_eq!(failed_deadline, Some(now + GPU_RETRY_INTERVAL));
        for time in [now, now + GPU_RETRY_INTERVAL / 2] {
            assert!(!retry_surface(
                &mut failed_surface,
                &mut failed_deadline,
                time,
                |_| -> Result<(), ()> { panic!("retried before deadline") }
            ));
            assert!(!retry_surface(
                &mut healthy_surface,
                &mut healthy_deadline,
                time,
                |_| -> Result<(), ()> { panic!("healthy window recreated") }
            ));
        }
        assert!(retry_surface(
            &mut failed_surface,
            &mut failed_deadline,
            now + GPU_RETRY_INTERVAL,
            |surface| {
                assert_eq!(*surface, 10);
                *surface = 11;
                Ok::<_, ()>(())
            }
        ));
        assert_eq!(failed_surface, 11);
        assert_eq!(failed_deadline, None);
        assert_eq!(healthy_surface, 20);
        assert_eq!(healthy_deadline, None);
    }
}

#[cfg(test)]
mod present_order_tests {
    /// The method `signature` starts, up to the end of its body.
    fn source_of(signature: &str) -> &'static str {
        let source = include_str!("present.rs");
        let start = source.find(signature).expect(signature);
        let body = &source[start..];
        // Without the newline after it: a Windows checkout ends lines in `\r\n`.
        &body[..body.find("\n    }").expect("the method ends")]
    }

    /// `present_window` reserves a frame slot before `acquire_frame`: with every slot
    /// in flight it returns before `get_current_texture`, instead of taking
    /// the drawable and then waiting on the GPU.
    #[test]
    fn redraw_reserves_a_frame_before_acquiring_the_swapchain() {
        let body = source_of("fn present_window(");
        let reserve = body
            .find("reserve_scene_host_frame")
            .expect("redraw reserves a frame slot");
        let resize = body
            .find("self.resize_window(id)")
            .expect("redraw resizes the swapchain");
        let acquire = body
            .find("self.acquire_frame(id)")
            .expect("redraw acquires the swapchain");
        assert!(reserve < resize, "ResizeBuffers waits for a frame slot");
        assert!(resize < acquire, "the swapchain resizes before acquire");
        let before_acquire = &body[..acquire];
        assert!(
            before_acquire.contains("retry_frame_soon"),
            "a full pipeline skips the frame and tries again"
        );
        // `GpuContext::begin_frame` waits for a slot.
        let blocking = body
            .match_indices("begin_frame(")
            .any(|(index, _)| !body[..index].ends_with("try_"));
        assert!(!blocking, "the window thread never blocks on a frame slot");
    }
    /// The next frame is paced from when this one began: an instant taken
    /// before the program prepares the frame and handed to
    /// `note_window_presented`, never one taken after the present.
    #[test]
    fn redraw_paces_the_next_frame_from_when_this_one_began() {
        let redraw = source_of("fn redraw(");
        let began = redraw
            .find("let began = Instant::now();")
            .expect("redraw notes when the frame began");
        let handed_on = redraw
            .find("host.present_window(event_loop, id, began, frame_started);")
            .expect("redraw hands on when the frame began");
        assert!(began < handed_on);
        let body = source_of("fn present_window(");
        let prepare = body
            .find("prepare_window_frame")
            .expect("the frame is prepared");
        let presented = body
            .find("self.note_window_presented(id, began);")
            .expect("the present is paced from the frame's start");
        assert!(prepare < presented);
    }
}
