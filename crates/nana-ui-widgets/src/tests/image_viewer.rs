use crate::{ImageViewer, ImageViewerContent, ImageViewerEvent};
use nana_ui_runtime::__framework::test_input::{Gesture, KeyFixture, TestInput};
use nana_ui_runtime::{AppContext, DocumentId, InputModifiers};
use std::sync::{Arc, Mutex};

fn edit_key(key: &str, text: Option<&str>, modifiers: InputModifiers) -> Gesture {
    Gesture::from(KeyFixture {
        pressed: true,
        key: key.into(),
        text: text.map(str::to_string),
        code: key.into(),
        repeat: false,
        modifiers,
    })
}

fn plain_key(key: &str) -> Gesture {
    edit_key(key, None, InputModifiers::default())
}

/// ← / → on a viewer that shows a gallery ask for the neighbouring image,
/// from the viewer or from a control inside it; at an end there is nowhere
/// to go and the key passes on.
#[cfg(feature = "image-viewer")]
#[test]
fn arrow_keys_step_through_an_image_viewer_gallery() {
    let mut context = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let viewer = context
        .create_component(
            document,
            ImageViewer::new(ImageViewerContent::None).gallery(0, 3),
        )
        .unwrap();
    ImageViewer::assemble(&mut context, viewer).unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&events);
    context
        .on(viewer, move |_viewer, event: &ImageViewerEvent, _cx| {
            observed.lock().unwrap().push(*event);
        })
        .unwrap();
    assert!(context.focus_node(document, viewer.stable_id()).unwrap());
    let mut adapter = TestInput::default();
    let mut press = |context: &mut AppContext, key: &str| {
        adapter
            .dispatch(context, document, &plain_key(key))
            .unwrap()
            .handled
    };
    // The first image: nothing before it.
    assert!(!press(&mut context, "ArrowLeft"));
    assert!(press(&mut context, "ArrowRight"));
    context
        .update_component(viewer, |viewer, _| {
            viewer.gallery = Some(crate::ImageViewerPosition::new(2, 3))
        })
        .unwrap();
    let close = context
        .world()
        .node(viewer.stable_id())
        .unwrap()
        .children
        .last()
        .copied()
        .unwrap();
    assert!(context.focus_node(document, close).unwrap());
    assert!(press(&mut context, "ArrowLeft"));
    // The last image: nothing after it.
    assert!(!press(&mut context, "ArrowRight"));
    assert_eq!(
        *events.lock().unwrap(),
        [ImageViewerEvent::Next, ImageViewerEvent::Previous]
    );
}

/// A palette and a viewer under one host open by their signals: the viewer
/// takes the palette's place, and Escape clears its signal.
#[cfg(feature = "image-viewer")]
#[test]
fn a_palette_and_a_viewer_open_by_their_signals_and_hear_the_host() {
    use crate::CommandPalette;
    use nana_ui_runtime::OverlayHost;
    use nana_ui_runtime::view::{entity_ref, signal, widget};
    let mut cx = crate::tests::context();
    let document = DocumentId::new(1).unwrap();
    let parts = std::cell::Cell::new(None);
    let _view = cx
        .mount_view_root(document, || {
            let (searching, viewing) = (signal(false), signal(false));
            let (host, palette, viewer) = (entity_ref(), entity_ref(), entity_ref());
            parts.set(Some((searching, viewing, host, palette, viewer)));
            widget(OverlayHost::new()).entity_ref(host).children((
                widget(CommandPalette::new("命令", []))
                    .entity_ref(palette)
                    .model(searching),
                widget(ImageViewer::new(ImageViewerContent::None))
                    .entity_ref(viewer)
                    .model(viewing),
            ))
        })
        .unwrap();
    let (searching, viewing, host, palette, viewer) = parts.get().unwrap();
    let active = |cx: &AppContext| {
        let host = host.get().unwrap().stable_id();
        cx.world().overlay_host(host).unwrap().active
    };
    assert_eq!(active(&cx), None);

    searching.set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(active(&cx), palette.get().map(|it| it.stable_id()));

    viewing.set(true);
    cx.flush_reactive().unwrap();
    let viewer = viewer.get().map(|it| it.stable_id());
    assert_eq!(active(&cx), viewer);
    assert!(!searching.get_untracked(), "the viewer took its place");

    TestInput::default()
        .dispatch(&mut cx, document, &plain_key("Escape"))
        .unwrap();
    cx.flush_reactive().unwrap();
    assert!(!viewing.get_untracked(), "the host closed it");
}
