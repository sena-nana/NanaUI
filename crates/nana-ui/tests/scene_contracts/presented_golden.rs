//! What a painter is handed partway through an overlay's entrance and exit,
//! held against a recording.
//!
//! The other contracts here say what must hold between the pieces (the
//! trigger stays put, the scrim is outside the card's fade). This one holds
//! the numbers themselves, frame by frame: for every primitive in paint
//! order, where it is drawn, its own opacity, the groups it composites in
//! with the opacity each presents, and the clips that cut it. They are the
//! values presented, however they are evaluated: a transform a track moves
//! reads the same here whether the scene projects it or the painter's shader
//! does.
//!
//! Primitives are named by what they are, not by the node and slot that
//! carry them, so the recording holds across a change of which node paints
//! a surface.
//!
//! `NANA_BLESS_PRESENTED_GOLDEN=1` writes the recordings again.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::time::Duration;

use nana_ui::RuntimeDocument;
use nana_ui_runtime::view::{button, entity_ref, row, text, widget, with_refs};
use nana_ui_runtime::{
    ActionMenu, ActionMenuItem, Dialog, DocumentId, HoverCard, LayoutViewport, MeasureTextShaper,
    ModalSlots, OverlayHost, Popover, StableNodeId, Stack,
};
use nana_ui_scene::ScenePrimitive;

use crate::group_fade::presented_opacity;

const SURFACE_SLOT: u64 = 0xFFFF_FFE0 << 32;

fn advance(runtime: &mut RuntimeDocument, millis: u64) {
    runtime
        .context_mut()
        .advance_animations(Duration::from_millis(millis));
    runtime
        .flush(LayoutViewport::new(640.0, 480.0), &mut MeasureTextShaper)
        .unwrap();
}

/// Names for the nodes of one recording.
struct Names {
    known: HashMap<StableNodeId, &'static str>,
    /// The triggered menus: their hanging surface is named after them.
    menus: Vec<StableNodeId>,
    made: HashMap<StableNodeId, String>,
    next: HashMap<String, usize>,
}

impl Names {
    fn new(known: &[(StableNodeId, &'static str)], menus: &[StableNodeId]) -> Self {
        Self {
            known: known.iter().copied().collect(),
            menus: menus.to_vec(),
            made: HashMap::new(),
            next: HashMap::new(),
        }
    }

    /// The menu whose hanging surface `primitive` is.
    fn surface_of(&self, primitive: &ScenePrimitive) -> Option<StableNodeId> {
        (primitive.id.slot == SURFACE_SLOT && self.menus.contains(&primitive.node))
            .then_some(primitive.node)
    }

    fn node(&mut self, runtime: &RuntimeDocument, id: StableNodeId) -> String {
        if let Some(name) = self.known.get(&id) {
            return (*name).to_owned();
        }
        if let Some(name) = self.made.get(&id) {
            return name.clone();
        }
        let parent = match runtime.context().world().parent_id(id) {
            Some(parent) => self.node(runtime, parent),
            None => "root".to_owned(),
        };
        let index = self.next.entry(parent.clone()).or_default();
        let name = format!("{parent}/{index}");
        *index += 1;
        self.made.insert(id, name.clone());
        name
    }

    fn primitive(&mut self, runtime: &RuntimeDocument, primitive: &ScenePrimitive) -> String {
        if let Some(menu) = self.surface_of(primitive) {
            return format!("{}:surface", self.node(runtime, menu));
        }
        format!(
            "{}:{}",
            self.node(runtime, primitive.node),
            primitive.id.slot
        )
    }

    /// The group `node` composites as: a menu's surface, or the node's own.
    fn group(&mut self, runtime: &RuntimeDocument, node: StableNodeId, of_surface: bool) -> String {
        let name = self.node(runtime, node);
        if of_surface {
            format!("{name}:surface")
        } else {
            name
        }
    }
}

fn kind_name(primitive: &ScenePrimitive) -> String {
    let debug = format!("{:?}", primitive.kind);
    debug
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .next()
        .unwrap_or_default()
        .to_owned()
}

fn frame(runtime: &RuntimeDocument, names: &mut Names, label: &str, out: &mut String) {
    let scene = runtime.scene();
    writeln!(out, "== {label}").unwrap();
    let primitives: Vec<&ScenePrimitive> = scene.primitives().collect();
    for primitive in primitives {
        let draw = scene.draw_primitive(primitive.id).unwrap();
        let name = names.primitive(runtime, primitive);
        let b = primitive.bounds;
        let t = draw.transform.0;
        write!(
            out,
            "{name} {} box[{:.3} {:.3} {:.3} {:.3}] at[{:.3} {:.3}] m[{:.5} {:.5} {:.5} {:.5} {:.3} {:.3}] a{:.4}",
            kind_name(primitive),
            b.x,
            b.y,
            b.width,
            b.height,
            draw.origin[0],
            draw.origin[1],
            t[0],
            t[1],
            t[2],
            t[3],
            t[4],
            t[5],
            draw.paint_opacity,
        )
        .unwrap();
        let of_surface = names.surface_of(primitive).is_some();
        for group in scene.primitive_opacity_groups(primitive).iter() {
            // A menu's node is in two groups at most: its own, which its
            // trigger composites in too, and its surface's, which presents
            // the fade and is the last of the two.
            let surface = names.menus.contains(&group.node)
                && (group.opacity_motion_id != 0 || group.filter_motion_id != 0 || {
                    let _ = of_surface;
                    is_surface_group(runtime, primitive, group.node)
                });
            let group_name = names.group(runtime, group.node, surface);
            write!(
                out,
                " g[{group_name} {:.4}]",
                presented_opacity(runtime, group)
            )
            .unwrap();
        }
        for clip in draw.clips.iter() {
            let c = clip.bounds;
            let m = clip.transform.0;
            write!(
                out,
                " c[{:.3} {:.3} {:.3} {:.3} m {:.5} {:.5} {:.3} {:.3}]",
                c.x, c.y, c.width, c.height, m[0], m[3], m[4], m[5]
            )
            .unwrap();
        }
        writeln!(out).unwrap();
    }
}

/// Whether `menu`'s group over `primitive` is its hanging surface's and not
/// its own: the surface and what hangs from it are not the menu's trigger.
fn is_surface_group(
    runtime: &RuntimeDocument,
    primitive: &ScenePrimitive,
    menu: StableNodeId,
) -> bool {
    if primitive.node == menu {
        return primitive.id.slot == SURFACE_SLOT;
    }
    // What the menu holds that is not its trigger content hangs from the
    // surface. The trigger content is a child it names.
    let world = runtime.context().world();
    let mut child = primitive.node;
    while let Some(parent) = world.parent_id(child) {
        if parent == menu {
            break;
        }
        child = parent;
    }
    !runtime
        .scene()
        .primitive_opacity_groups(primitive)
        .iter()
        .filter(|group| group.node == menu)
        .count()
        .eq(&0)
        && world
            .widget_visual_as::<nana_ui_runtime::MenuSurfaceVisual>(menu)
            .and_then(|visual| visual.overlay)
            .is_none_or(|overlay| overlay.trigger_content != Some(child))
}

fn check(name: &str, recorded: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/scene_contracts/golden")
        .join(format!("{name}.txt"));
    if std::env::var_os("NANA_BLESS_PRESENTED_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, recorded).unwrap();
        return;
    }
    let held = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .replace("\r\n", "\n");
    if held == recorded {
        return;
    }
    let line = held
        .lines()
        .zip(recorded.lines())
        .position(|(held, now)| held != now)
        .unwrap_or_else(|| held.lines().count().min(recorded.lines().count()));
    panic!(
        "{name}: what is presented differs from the recording at line {}:\n  held {}\n  now  {}",
        line + 1,
        held.lines().nth(line).unwrap_or("<end>"),
        recorded.lines().nth(line).unwrap_or("<end>"),
    );
}

const OPENING: [u64; 7] = [1000, 1008, 1016, 1030, 1060, 1120, 1600];
const CLOSING: [u64; 6] = [2000, 2008, 2016, 2030, 2060, 2600];

/// Opens at 1000 and closes at 2000, recording each frame of both.
fn record_open_close(
    runtime: &mut RuntimeDocument,
    names: &mut Names,
    mut set_open: impl FnMut(&mut RuntimeDocument, bool),
) -> String {
    let mut out = String::new();
    advance(runtime, 1000);
    frame(runtime, names, "closed", &mut out);
    set_open(runtime, true);
    for now in OPENING {
        advance(runtime, now);
        frame(runtime, names, &format!("opening {now}"), &mut out);
    }
    advance(runtime, 2000);
    set_open(runtime, false);
    for now in CLOSING {
        advance(runtime, now);
        frame(runtime, names, &format!("closing {now}"), &mut out);
    }
    // Opened again before the exit has ended: the entrance starts from what
    // is presented.
    set_open(runtime, true);
    advance(runtime, 3000);
    set_open(runtime, false);
    advance(runtime, 3030);
    set_open(runtime, true);
    for now in [3030, 3038, 3060, 3600] {
        advance(runtime, now);
        frame(runtime, names, &format!("reopening {now}"), &mut out);
    }
    out
}

fn document() -> (RuntimeDocument, DocumentId, StableNodeId) {
    let id = DocumentId::new(1).unwrap();
    let mut runtime = RuntimeDocument::new(id);
    let root = runtime
        .context_mut()
        .create_component(id, Stack::column(0.0))
        .unwrap();
    (runtime, id, root.stable_id())
}

#[test]
fn a_popover_presents_what_was_recorded() {
    for (name, translucent) in [("popover", false), ("popover_translucent", true)] {
        let (mut runtime, _, root) = document();
        let (_, (popover, mark, item)) = runtime
            .context_mut()
            .mount_view(root, || {
                let popover = entity_ref::<Popover>();
                let mark = entity_ref::<nana_ui_runtime::Text>();
                let item = entity_ref::<nana_ui_runtime::Button>();
                let mut component = Popover::new().trigger("收藏");
                if translucent {
                    component = component.trigger_style(nana_ui_runtime::NodeStyle {
                        layout: std::sync::Arc::new(nana_ui_core::LayoutStyle {
                            opacity: Some(0.5),
                            ..Default::default()
                        }),
                        ..Default::default()
                    });
                }
                let view = widget(component)
                    .entity_ref(popover)
                    .trigger(row().children(text("1800").entity_ref(mark)))
                    .children(row().children(button("加入收藏夹").entity_ref(item)));
                with_refs(view, (popover, mark, item))
            })
            .unwrap();
        let menu = popover.stable_id();
        let mut names = Names::new(
            &[
                (root, "root"),
                (menu, "popover"),
                (mark.stable_id(), "mark"),
                (item.stable_id(), "item"),
            ],
            &[menu],
        );
        let recorded = record_open_close(&mut runtime, &mut names, |runtime, open| {
            runtime
                .context_mut()
                .update_component(popover, |popover, _| popover.open = open)
                .unwrap();
        });
        check(name, &recorded);
    }
}

#[test]
fn an_action_menu_presents_what_was_recorded() {
    let (mut runtime, id, root) = document();
    let cx = runtime.context_mut();
    let menu = cx
        .create_component(id, ActionMenu::new().trigger("更多").width(220.0))
        .unwrap();
    let first = cx
        .create_component(id, ActionMenuItem::new("稍后再看"))
        .unwrap();
    let second = cx
        .create_component(id, ActionMenuItem::new("不感兴趣"))
        .unwrap();
    cx.append_child(menu, first).unwrap();
    cx.append_child(menu, second).unwrap();
    cx.append_child(nana_ui_runtime::Entity::<Stack>::from_stable_id(root), menu)
        .unwrap();
    let mut names = Names::new(
        &[
            (root, "root"),
            (menu.stable_id(), "menu"),
            (first.stable_id(), "first"),
            (second.stable_id(), "second"),
        ],
        &[menu.stable_id()],
    );
    let recorded = record_open_close(&mut runtime, &mut names, |runtime, open| {
        runtime
            .context_mut()
            .update_component(menu, |menu, _| menu.popover.open = open)
            .unwrap();
    });
    check("action_menu", &recorded);
}

#[test]
fn a_hover_card_presents_what_was_recorded() {
    let (mut runtime, id, root) = document();
    let cx = runtime.context_mut();
    let card = cx
        .create_component(id, HoverCard::new().trigger("账号").width(200.0))
        .unwrap();
    let body = cx
        .create_component(id, nana_ui_runtime::Text::new("已登录"))
        .unwrap();
    cx.append_child(card, body).unwrap();
    cx.append_child(nana_ui_runtime::Entity::<Stack>::from_stable_id(root), card)
        .unwrap();
    let mut names = Names::new(
        &[
            (root, "root"),
            (card.stable_id(), "card"),
            (body.stable_id(), "body"),
        ],
        &[card.stable_id()],
    );
    let recorded = record_open_close(&mut runtime, &mut names, |runtime, open| {
        runtime
            .context_mut()
            .update_component(card, |card, _| card.open = open)
            .unwrap();
    });
    check("hover_card", &recorded);
}

#[test]
fn a_dialog_presents_what_was_recorded() {
    let document = DocumentId::new(1).unwrap();
    let mut runtime = RuntimeDocument::new(document);
    let cx = runtime.context_mut();
    let host = cx.create_component(document, OverlayHost::new()).unwrap();
    let dialog = cx
        .create_detached_component(document, Dialog::new("导出"))
        .unwrap();
    let body = cx
        .create_detached_component(document, nana_ui_runtime::Text::new("正文"))
        .unwrap();
    cx.set_modal_slots(
        dialog,
        ModalSlots {
            body: Some(body.stable_id()),
            ..Default::default()
        },
    )
    .unwrap();
    cx.append_child(host, dialog).unwrap();
    let mut names = Names::new(
        &[
            (host.stable_id(), "host"),
            (dialog.stable_id(), "dialog"),
            (body.stable_id(), "body"),
        ],
        &[],
    );
    let mut out = String::new();
    advance(&mut runtime, 1000);
    frame(&runtime, &mut names, "closed", &mut out);
    assert!(
        runtime
            .context_mut()
            .activate_overlay(host, dialog)
            .unwrap()
    );
    for now in OPENING {
        advance(&mut runtime, now);
        frame(&runtime, &mut names, &format!("opening {now}"), &mut out);
    }
    advance(&mut runtime, 2000);
    runtime.context_mut().dismiss_overlay(host).unwrap();
    for now in CLOSING {
        advance(&mut runtime, now);
        frame(&runtime, &mut names, &format!("closing {now}"), &mut out);
    }
    check("dialog", &out);
}
