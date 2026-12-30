//! Fields bound after the control was built: what each write does to the
//! control, beyond storing the value.

use std::sync::Arc;

use nana_ui_core::ContentFit;

use super::*;
use crate::{
    ActionMenu, ActionMenuItem, AnchoredActionMenu, AppContext, Button, ConfirmDialog, DocumentId,
    Entity, LengthSpec, MenuItemMark, NodeStyle, OverlayHost, Popover, Thumbnail,
};

fn document() -> DocumentId {
    DocumentId::new(1).unwrap()
}

/// Mounts `view` and gives its one root as a `C`.
fn mounted<C: crate::View, V: IntoView + 'static>(
    cx: &mut AppContext,
    view: impl FnOnce() -> V + 'static,
) -> Entity<C> {
    cx.mount_view_root(document(), view)
        .unwrap()
        .root::<C>()
        .unwrap()
}

#[test]
fn a_menu_item_s_check_and_keep_open_follow_their_signals() {
    let mut cx = AppContext::new();
    let (checked, keep_open) = (signal(false), signal(false));
    let item: Entity<ActionMenuItem> = mounted(&mut cx, move || {
        action_menu_item("缩略图")
            .checked(checked)
            .keep_open(keep_open)
    });
    let state = |cx: &AppContext| cx.read(item, |item| (item.mark, item.keep_open)).unwrap();
    // Bound but off is an unticked checkbox, not a plain command.
    assert_eq!(state(&cx), (MenuItemMark::Check(false), false));
    checked.set(true);
    keep_open.set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(state(&cx), (MenuItemMark::Check(true), true));
}

#[test]
fn disabling_an_open_menu_closes_it_and_keeps_it_closed() {
    let mut cx = AppContext::new();
    let (disabled, open) = (signal(false), signal(true));
    let menu: Entity<ActionMenu> = mounted(&mut cx, move || {
        action_menu("更多").disabled(disabled).open(open)
    });
    let state = |cx: &AppContext| {
        cx.read(menu, |menu| (menu.disabled, menu.popover.open))
            .unwrap()
    };
    assert_eq!(state(&cx), (false, true));
    disabled.set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(state(&cx), (true, false));
    open.set(false);
    cx.flush_reactive().unwrap();
    open.set(true);
    cx.flush_reactive().unwrap();
    assert_eq!(state(&cx), (true, false));
}

#[test]
fn a_popover_s_width_and_trigger_style_follow_their_signals() {
    let mut cx = AppContext::new();
    let width = signal(240.0_f32);
    let style = signal(None::<NodeStyle>);
    let popover: Entity<Popover> =
        mounted(&mut cx, move || popover().width(width).trigger_style(style));
    let read = |cx: &AppContext| {
        cx.read(popover, |popover| {
            (popover.width, popover.trigger_style.clone())
        })
        .unwrap()
    };
    assert_eq!(read(&cx), (240.0, None));
    let mut round = NodeStyle::default();
    round.layout_mut().width = Some(LengthSpec::Px(36.0));
    width.set(1.0);
    style.set(Some(round.clone()));
    cx.flush_reactive().unwrap();
    // As the builder keeps it: never narrower than a menu can be.
    assert_eq!(read(&cx), (Popover::new().width(1.0).width, Some(round)));
}

#[test]
fn an_anchored_menu_s_width_changes_its_surface_and_keeps_its_height() {
    let mut cx = AppContext::new();
    let width = signal(200.0_f32);
    let menu: Entity<AnchoredActionMenu> = mounted(&mut cx, move || {
        widget(AnchoredActionMenu::new(10.0, 10.0).menu_size(180.0, 300.0)).width(width)
    });
    width.set(260.0);
    cx.flush_reactive().unwrap();
    cx.read(menu, |menu| {
        assert_eq!((menu.width, menu.height), (260.0, 300.0));
        assert_eq!(menu.style.layout.width, Some(LengthSpec::Px(260.0)));
        assert_eq!(menu.style.layout.height, Some(LengthSpec::Px(300.0)));
    })
    .unwrap();
}

#[test]
fn a_confirm_dialog_s_words_and_busy_reach_the_buttons_it_made() {
    let mut cx = AppContext::new();
    let title = signal(Arc::<str>::from("删除？"));
    let message = signal(Arc::<str>::from("不能撤销"));
    let busy = signal(false);
    let host: Entity<OverlayHost> = mounted(&mut cx, move || {
        widget(OverlayHost::new()).children(
            widget(ConfirmDialog::new("", "").open(true))
                .title(title)
                .message(message)
                .busy(busy)
                .confirm(button("删掉")),
        )
    });
    let dialog = Entity::<ConfirmDialog>::from_stable_id(
        cx.world().node(host.stable_id()).unwrap().children[0],
    );
    let slots = cx
        .read(dialog, |dialog| dialog.confirm_slots().cloned())
        .unwrap()
        .unwrap();
    let disabled = |cx: &AppContext, id| cx.world().accessibility(id).unwrap().disabled;
    cx.focus_node(document(), slots.cancel).unwrap();

    title.set("清空？".into());
    message.set("回收站里的都会没有".into());
    busy.set(true);
    cx.flush_reactive().unwrap();
    cx.read(dialog, |dialog| {
        assert_eq!(&*dialog.title, "清空？");
        assert_eq!(&*dialog.message, "回收站里的都会没有");
    })
    .unwrap();
    assert!(disabled(&cx, slots.cancel), "the dialog made this one");
    assert!(
        !disabled(&cx, slots.confirm),
        "the application gave this one"
    );
    assert_eq!(
        cx.world().focused(document()),
        Some(dialog.stable_id()),
        "focus stays in the dialog, off its actions"
    );

    busy.set(false);
    cx.flush_reactive().unwrap();
    assert!(!disabled(&cx, slots.cancel));
}

/// A button given in place of one the dialog made is the application's, and
/// so is the disabled state of one it made.
#[test]
fn a_confirm_dialog_leaves_the_application_s_buttons_and_disabled_state_alone() {
    let mut cx = AppContext::new();
    let dialog = cx
        .create_component(document(), ConfirmDialog::new("a", "b"))
        .unwrap();
    cx.assemble_confirm_dialog(dialog).unwrap();
    let made = cx
        .read(dialog, |dialog| dialog.confirm_slots().cloned())
        .unwrap()
        .unwrap();
    let confirm = Entity::<Button>::from_stable_id(made.confirm);
    let disabled = |cx: &AppContext, button: Entity<Button>| {
        let state = cx.world().accessibility(button.stable_id()).unwrap();
        state.disabled
    };
    cx.update_component(confirm, |button, _| button.disabled = true)
        .unwrap();
    for busy in [false, true, false] {
        cx.update_component(dialog, |dialog, _| dialog.busy = busy)
            .unwrap();
        assert!(disabled(&cx, confirm));
        let cancel = Entity::from_stable_id(made.cancel);
        assert_eq!(disabled(&cx, cancel), busy);
    }
    // Written while the dialog is busy, either way, it holds afterwards.
    for allowed in [true, false] {
        cx.update_component(dialog, |dialog, _| dialog.busy = true)
            .unwrap();
        cx.update_component(confirm, |button, _| button.disabled = !allowed)
            .unwrap();
        assert!(disabled(&cx, confirm), "nothing to press while busy");
        cx.update_component(dialog, |dialog, _| dialog.busy = false)
            .unwrap();
        assert_eq!(disabled(&cx, confirm), !allowed);
    }

    let cancel = cx
        .create_detached_component(document(), Button::new("Mine"))
        .unwrap();
    let confirm = cx
        .create_detached_component(document(), crate::IconButton::new(crate::Icons::Close, "x"))
        .unwrap();
    cx.set_confirm_slots(
        dialog,
        crate::ConfirmSlots {
            cancel: cancel.stable_id(),
            confirm: confirm.stable_id(),
            ..made
        },
    )
    .unwrap();
    cx.update_component(dialog, |dialog, _| {
        dialog.title = "t".into();
        dialog.busy = true;
    })
    .unwrap();
    assert_eq!(
        cx.read(cancel, |cancel| cancel.label.clone()).unwrap(),
        "Mine"
    );
    assert!(!disabled(&cx, cancel));
}

#[test]
fn a_text_input_s_read_only_and_a_thumbnail_s_fit_follow_their_signals() {
    let mut cx = AppContext::new();
    let read_only = signal(true);
    let input: Entity<crate::TextInput> = mounted(&mut cx, move || {
        text_input().value("只读").read_only(read_only)
    });
    assert!(cx.read(input, |input| input.read_only).unwrap());
    read_only.set(false);
    cx.flush_reactive().unwrap();
    assert!(!cx.read(input, |input| input.read_only).unwrap());

    let fit = signal(ContentFit::Cover);
    let picture: Entity<Thumbnail> = mounted(&mut cx, move || thumbnail().fit(fit));
    assert_eq!(
        cx.read(picture, |picture| picture.fit).unwrap(),
        ContentFit::Cover
    );
    fit.set(ContentFit::Contain);
    cx.flush_reactive().unwrap();
    assert_eq!(
        cx.read(picture, |picture| picture.fit).unwrap(),
        ContentFit::Contain
    );
}
