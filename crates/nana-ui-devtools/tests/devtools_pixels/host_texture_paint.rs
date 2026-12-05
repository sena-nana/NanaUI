//! Avatar / Thumbnail / GpuTextureView are host-texture slots. Asserting that a
//! binding lands in the component (or that its accessibility box exists) does
//! not prove the texture is ever sampled — a painter cache that outlived its
//! binding paints the placeholder forever while every structural assertion
//! stays green. These tests therefore assert on painted pixels.

use nana_ui::runtime::{Avatar, DocumentId, GpuTextureView, RuntimeDocument, Thumbnail};
use nana_ui::{
    GpuTextureDescriptor, GpuTextureFormat, GpuTextureRegion, GpuTextureUsages, HostTexture,
    HostTextureAlphaMode, HostTextureRegistry, HostTextureRgba8Format,
};
use nana_ui_devtools::offscreen::{self, OffscreenSnapshots, Size};

const SLOT: &str = "test.cover";
const W: u32 = 96;
const H: u32 = 96;
/// Opaque red, distinct from every semantic surface colour in both themes.
const FILL: [u8; 4] = [255, 0, 0, 255];

/// A 1×1 opaque red texture registered under [`SLOT`].
fn register_fill(gpu: &OffscreenSnapshots, registry: &HostTextureRegistry) {
    registry.register(SLOT, solid(gpu, FILL), 1, 1, HostTextureAlphaMode::Opaque);
}

/// Fraction of pixels close to [`FILL`].
fn fill_ratio(pixels: &[u8]) -> f32 {
    let (chunks, _) = pixels.as_chunks::<4>();
    let hits = chunks
        .iter()
        .filter(|p| p[0] > 200 && p[1] < 80 && p[2] < 80)
        .count();
    hits as f32 / chunks.len().max(1) as f32
}

/// One device and one painter throughout. A fresh painter per paint would
/// re-extract cold and pass no matter what its cross-frame host-texture cache
/// keys on — that is exactly the false green this file exists to avoid.
fn paint_with(
    gpu: &mut OffscreenSnapshots,
    scene: &nana_ui::runtime::host::UiScene,
    registry: &HostTextureRegistry,
) -> Vec<u8> {
    gpu.paint_layers_scaled(
        &[(scene, true)],
        Size::new(W, H),
        1.0,
        [1.0, 1.0, 1.0, 1.0],
        Some(registry),
        None,
    )
    .expect("paint")
}

#[test]
fn avatar_bound_after_mount_reaches_the_screen() {
    let Some(mut gpu) = offscreen::optional() else {
        return;
    };
    let registry = HostTextureRegistry::new();
    register_fill(&gpu, &registry);

    let id = DocumentId::new(1).unwrap();
    let mut document = RuntimeDocument::new(id);
    let avatar = document
        .context_mut()
        .create_component(id, Avatar::new("").size(80.0))
        .unwrap();
    let mut session =
        nana_ui_devtools::agent::RuntimeAgentSession::new(document, W, H).expect("session");
    session.flush().expect("flush");

    let before = paint_with(&mut gpu, &session.document().scene().clone(), &registry);
    assert!(
        fill_ratio(&before) < 0.01,
        "nothing is bound yet, so nothing may sample the texture"
    );

    // Same painter, same session: this is the frame where the cache decides
    // whether the cached (empty) sample is reused or the new texture is read.
    session
        .document_mut()
        .context_mut()
        .update_component(avatar, |view, _| {
            view.resource = SLOT.into();
        })
        .unwrap();
    session.flush().expect("flush");

    let after = paint_with(&mut gpu, &session.document().scene().clone(), &registry);
    assert!(
        fill_ratio(&after) > 0.2,
        "a texture bound after mount must reach the screen (fill={})",
        fill_ratio(&after)
    );
}

#[test]
fn thumbnail_bound_after_mount_reaches_the_screen() {
    let Some(mut gpu) = offscreen::optional() else {
        return;
    };
    let registry = HostTextureRegistry::new();
    register_fill(&gpu, &registry);

    let id = DocumentId::new(1).unwrap();
    let mut document = RuntimeDocument::new(id);
    let thumbnail = document
        .context_mut()
        .create_component(id, Thumbnail::loading())
        .unwrap();
    let mut session =
        nana_ui_devtools::agent::RuntimeAgentSession::new(document, W, H).expect("session");
    session.flush().expect("flush");

    let before = paint_with(&mut gpu, &session.document().scene().clone(), &registry);
    assert!(
        fill_ratio(&before) < 0.01,
        "a loading thumbnail must not paint the texture colour"
    );

    session
        .document_mut()
        .context_mut()
        .update_component(thumbnail, |view, _| {
            view.resource = SLOT.into();
            view.state = nana_ui::runtime::ThumbnailState::Ready;
        })
        .unwrap();
    session.flush().expect("flush");

    let after = paint_with(&mut gpu, &session.document().scene().clone(), &registry);
    assert!(
        fill_ratio(&after) > 0.05,
        "a thumbnail bound after mount must reach the screen (fill={})",
        fill_ratio(&after)
    );
}

#[test]
fn thumbnail_bound_after_scroll_reaches_the_screen() {
    use nana_ui::runtime::{
        LengthSpec, NodeStyle, OverflowSpec, ScrollAxes, ScrollOffset, ScrollView, Stack,
    };
    use std::sync::Arc;

    let Some(mut gpu) = offscreen::optional() else {
        return;
    };
    let registry = HostTextureRegistry::new();
    register_fill(&gpu, &registry);

    let id = DocumentId::new(1).unwrap();
    let mut document = RuntimeDocument::new(id);
    let (scroll, thumb) = {
        let cx = document.context_mut();
        let mut scroll_style = NodeStyle::default();
        {
            let layout = Arc::make_mut(&mut scroll_style.layout);
            layout.width = Some(nana_ui::runtime::LengthSpec::Px(W as f32));
            layout.height = Some(nana_ui::runtime::LengthSpec::Px(H as f32));
            layout.overflow_y = OverflowSpec::Scroll;
        }
        let scroll = cx
            .create_component(
                id,
                ScrollView::new(ScrollAxes::Vertical).style(scroll_style),
            )
            .unwrap();
        let content = cx
            .create_detached_component(
                id,
                Stack::column(0.0)
                    .width(LengthSpec::Px(W as f32))
                    .height(LengthSpec::Px(H as f32 * 6.0)),
            )
            .unwrap();
        cx.append_child(scroll, content).unwrap();
        let spacer = cx
            .create_detached_component(
                id,
                Stack::column(0.0)
                    .width(LengthSpec::Px(W as f32))
                    .height(LengthSpec::Px(H as f32 * 4.0)),
            )
            .unwrap();
        cx.append_child(content, spacer).unwrap();
        let mut thumb = Thumbnail::loading();
        {
            let layout = Arc::make_mut(&mut thumb.style.layout);
            layout.width = Some(LengthSpec::Px(W as f32));
            layout.height = Some(LengthSpec::Px(H as f32));
        }
        let thumb = cx.create_detached_component(id, thumb).unwrap();
        cx.append_child(content, thumb).unwrap();
        (scroll, thumb)
    };
    let mut session =
        nana_ui_devtools::agent::RuntimeAgentSession::new(document, W, H).expect("session");
    session
        .document_mut()
        .context_mut()
        .scroll_to(
            scroll,
            ScrollOffset {
                x: 0.0,
                y: H as f32 * 4.0,
            },
        )
        .unwrap();
    session.flush().expect("flush");
    session
        .document_mut()
        .context_mut()
        .update_component(thumb, |view, _| {
            view.resource = SLOT.into();
            view.state = nana_ui::runtime::ThumbnailState::Ready;
        })
        .unwrap();
    session.flush().expect("flush");

    let state = session
        .document()
        .context()
        .read(thumb, |view| (view.state, view.resource.to_string()))
        .unwrap();
    assert_eq!(state.0, nana_ui::runtime::ThumbnailState::Ready);
    assert_eq!(state.1, SLOT);
    assert!(
        session
            .document()
            .context()
            .world()
            .custom_render(thumb.stable_id())
            .is_some()
    );
    let bounds = session
        .document()
        .scene()
        .draw_node_bounds(thumb.stable_id())
        .expect("scrolled thumbnail bounds");
    assert!(
        bounds.y < H as f32 && bounds.y + bounds.height > 0.0,
        "late-bound cover must sit in the viewport, got {bounds:?}"
    );

    let after = paint_with(&mut gpu, &session.document().scene().clone(), &registry);
    assert!(
        fill_ratio(&after) > 0.05,
        "a thumbnail bound after scrolling into view must reach the screen (fill={}, bounds={bounds:?})",
        fill_ratio(&after)
    );
}

/// Every view of one host-texture slot in a frame must carry the same scene
/// revision, or `frame_graph` rejects the whole frame with
/// `ConflictingExternalResource` and nothing paints. Host-texture views carry
/// none of their own, so any two of them can share a slot — what a product does
/// when the same cover appears both as an avatar and as a plain texture view.
#[test]
fn avatar_and_texture_view_can_share_one_slot() {
    let Some(mut gpu) = offscreen::optional() else {
        return;
    };
    let registry = HostTextureRegistry::new();
    register_fill(&gpu, &registry);

    let id = DocumentId::new(1).unwrap();
    let mut document = RuntimeDocument::new(id);
    let (avatar, view) = {
        let cx = document.context_mut();
        let avatar = cx.create_component(id, Avatar::new("").size(40.0)).unwrap();
        let view = cx.create_component(id, GpuTextureView::new("")).unwrap();
        (avatar, view)
    };
    let mut session =
        nana_ui_devtools::agent::RuntimeAgentSession::new(document, W, H).expect("session");
    session.flush().expect("flush");

    // Host delivery: one texture, both views bound to its slot.
    session
        .document_mut()
        .context_mut()
        .update_component(avatar, |node, _| {
            node.resource = SLOT.into();
        })
        .unwrap();
    session
        .document_mut()
        .context_mut()
        .update_component(view, |node, _| {
            node.resource = SLOT.into();
        })
        .unwrap();
    session.flush().expect("flush");

    let painted = paint_with(&mut gpu, &session.document().scene().clone(), &registry);
    assert!(
        fill_ratio(&painted) > 0.05,
        "both views must paint the shared texture (fill={})",
        fill_ratio(&painted)
    );
}

/// A 1×1 texture of one colour.
fn solid(gpu: &OffscreenSnapshots, rgba: [u8; 4]) -> HostTexture {
    let texture = gpu
        .gpu
        .create_texture(&GpuTextureDescriptor {
            label: Some("host texture paint evidence"),
            width: 1,
            height: 1,
            format: GpuTextureFormat::RGBA8_UNORM_SRGB,
            usage: GpuTextureUsages::SAMPLED | GpuTextureUsages::COPY_DST,
        })
        .unwrap();
    gpu.gpu
        .write_texture(&texture, GpuTextureRegion::full(1, 1), &rgba, 4)
        .unwrap();
    HostTexture::new(&texture)
}

/// A view mounted once and never touched again, over one painter.
fn untouched_view(
    gpu: &mut OffscreenSnapshots,
    registry: &HostTextureRegistry,
) -> nana_ui::runtime::host::UiScene {
    let id = DocumentId::new(1).unwrap();
    let mut document = RuntimeDocument::new(id);
    document
        .context_mut()
        .create_component(id, GpuTextureView::new(SLOT))
        .unwrap();
    let mut session =
        nana_ui_devtools::agent::RuntimeAgentSession::new(document, W, H).expect("session");
    session.flush().expect("flush");
    let scene = session.document().scene().clone();
    let first = paint_with(gpu, &scene, registry);
    assert!(
        fill_ratio(&first) > 0.5,
        "the first texture paints ({})",
        fill_ratio(&first)
    );
    scene
}

/// The registry is the only identity of a slot's texture: a host that
/// registers a new texture under the slot (new pixels, a replaced view) shows
/// it on the next paint of the same, unchanged scene.
#[test]
fn re_registering_a_slot_reaches_an_untouched_view() {
    let Some(mut gpu) = offscreen::optional() else {
        return;
    };
    let registry = HostTextureRegistry::new();
    register_fill(&gpu, &registry);
    let scene = untouched_view(&mut gpu, &registry);

    registry.register(
        SLOT,
        solid(&gpu, [0, 255, 0, 255]),
        1,
        1,
        HostTextureAlphaMode::Opaque,
    );
    let second = paint_with(&mut gpu, &scene, &registry);
    assert!(
        fill_ratio(&second) < 0.01,
        "the unchanged scene must sample the new texture (red={})",
        fill_ratio(&second)
    );
}

/// What a device rebuild does to a registry: every binding is dropped, then
/// the host registers its textures again. The views showing them are not told.
#[test]
fn a_registry_rebuilt_after_device_loss_reaches_an_untouched_view() {
    let Some(mut gpu) = offscreen::optional() else {
        return;
    };
    let registry = HostTextureRegistry::new();
    register_fill(&gpu, &registry);
    let scene = untouched_view(&mut gpu, &registry);

    assert_eq!(registry.invalidate_all(), 1);
    registry.register(
        SLOT,
        solid(&gpu, [0, 255, 0, 255]),
        1,
        1,
        HostTextureAlphaMode::Opaque,
    );
    let rebuilt = paint_with(&mut gpu, &scene, &registry);
    assert!(
        fill_ratio(&rebuilt) < 0.01,
        "the re-registered texture must replace the old one (red={})",
        fill_ratio(&rebuilt)
    );
}

#[test]
fn uploaded_rgba8_host_texture_renders_updates_and_removes_cleanly() {
    let Some(mut gpu) = offscreen::optional() else {
        return;
    };
    let registry = HostTextureRegistry::new();

    // 2x2 opaque RGBA8 image: left half red, right half green.
    let initial_rgba = [
        255, 0, 0, 255, 0, 255, 0, 255, // row 0
        255, 0, 0, 255, 0, 255, 0, 255, // row 1
    ];
    let first = gpu
        .upload_rgba8_texture(
            &registry,
            SLOT,
            2,
            2,
            HostTextureRgba8Format::SrgbStraight,
            &initial_rgba,
        )
        .expect("upload initial rgba8");
    assert_eq!(first.alpha_mode, HostTextureAlphaMode::Opaque);

    let id = DocumentId::new(1).unwrap();
    let mut document = RuntimeDocument::new(id);
    document
        .context_mut()
        .create_component(id, GpuTextureView::new(SLOT))
        .unwrap();
    let mut session =
        nana_ui_devtools::agent::RuntimeAgentSession::new(document, W, H).expect("session");
    session.flush().expect("flush");
    let scene = session.document().scene().clone();

    let px_at = |pixels: &[u8], x: u32, y: u32| -> [u8; 4] {
        let idx = ((y * W + x) * 4) as usize;
        [
            pixels[idx],
            pixels[idx + 1],
            pixels[idx + 2],
            pixels[idx + 3],
        ]
    };

    let first_frame = paint_with(&mut gpu, &scene, &registry);
    let left = px_at(&first_frame, 12, H / 2);
    let right = px_at(&first_frame, W - 12, H / 2);
    assert!(
        left[0] > 200 && left[1] < 40 && left[2] < 40,
        "left pixel should be red, got {left:?}"
    );
    assert!(
        right[1] > 200 && right[0] < 40 && right[2] < 40,
        "right pixel should be green, got {right:?}"
    );

    // Same-size in-place update: left half blue, right half yellow.
    let updated_rgba = [
        0, 0, 255, 255, 255, 255, 0, 255, // row 0
        0, 0, 255, 255, 255, 255, 0, 255, // row 1
    ];
    let second = gpu
        .upload_rgba8_texture(
            &registry,
            SLOT,
            2,
            2,
            HostTextureRgba8Format::SrgbStraight,
            &updated_rgba,
        )
        .expect("in-place rgba8 update");
    assert_eq!(second.texture.id(), first.texture.id());

    let second_frame = paint_with(&mut gpu, &scene, &registry);
    let left2 = px_at(&second_frame, 12, H / 2);
    let right2 = px_at(&second_frame, W - 12, H / 2);
    assert!(
        left2[2] > 200 && left2[0] < 40 && left2[1] < 40,
        "updated left pixel should be blue, got {left2:?}"
    );
    assert!(
        right2[0] > 200 && right2[1] > 200 && right2[2] < 40,
        "updated right pixel should be yellow, got {right2:?}"
    );

    // Resized translucent straight-alpha update over white clear [1, 1, 1, 1]:
    // left column fully transparent with non-zero RGB (must NOT bleed red!),
    // right column 50% blue over white.
    let translucent_rgba = [
        255, 0, 0, 0, 0, 0, 255, 128, // row 0
    ];
    let third = gpu
        .upload_rgba8_texture(
            &registry,
            SLOT,
            2,
            1,
            HostTextureRgba8Format::SrgbStraight,
            &translucent_rgba,
        )
        .expect("resized translucent update");
    assert_eq!(third.alpha_mode, HostTextureAlphaMode::Premultiplied);
    assert_ne!(third.texture.id(), first.texture.id());

    let third_frame = paint_with(&mut gpu, &scene, &registry);
    let transparent_px = px_at(&third_frame, 12, H / 2);
    assert!(
        transparent_px[0] > 240 && transparent_px[1] > 240 && transparent_px[2] > 240,
        "fully transparent texel must not bleed RGB over white clear, got {transparent_px:?}"
    );
    let blended_px = px_at(&third_frame, W - 12, H / 2);
    assert!(
        blended_px[2] > 220 && blended_px[0] < 200 && blended_px[1] < 200,
        "50% blue over white should be light blue, got {blended_px:?}"
    );

    if let Some(dir) = std::env::var_os("NANA_STAGE0_SNAPSHOT_DIR") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let size = Size::new(W, H);
        offscreen::write_painter_png(&dir.join("host_texture_initial.png"), size, &first_frame)
            .expect("write host_texture_initial.png");
        offscreen::write_painter_png(&dir.join("host_texture_updated.png"), size, &second_frame)
            .expect("write host_texture_updated.png");
        offscreen::write_painter_png(
            &dir.join("host_texture_translucent.png"),
            size,
            &third_frame,
        )
        .expect("write host_texture_translucent.png");
    }

    // Removing the slot clears it cleanly.
    assert!(gpu.remove_host_texture(&registry, SLOT).is_some());
    assert!(registry.get(SLOT).is_none());
    assert!(
        gpu.paint_layers_scaled(
            &[(&scene, true)],
            Size::new(W, H),
            1.0,
            [1.0, 1.0, 1.0, 1.0],
            Some(&registry),
            None,
        )
        .is_err()
    );
}
