//! LiliaCode 侧边栏结构复刻：`SidebarSection.body` -> `ReorderList`(items) ->
//! `SidebarRow` 行子节点。live 行子节点负责绘制标签，行标签必须只画一份。

use nana_ui_core::ControlSize;
use std::sync::Arc;

use nana_ui::RuntimeDocument;
use nana_ui_runtime::view::{entity_ref, widget, with_refs};
use nana_ui_runtime::{
    ComponentView, DocumentId, LayoutViewport, StableNodeId, TextContent, TextMetrics, TextShaper,
};
use nana_ui_scene::ScenePrimitiveKind;
use nana_ui_shell::{SidebarRow, SidebarRowState, SidebarSection};
use nana_ui_widgets::{ReorderItem, ReorderList, ReorderListVisual};

struct TestShaper;

impl TextShaper for TestShaper {
    fn shape(
        &mut self,
        _id: StableNodeId,
        text: &TextContent,
        _style: &nana_ui_runtime::ComputedStyle,
        constraints: nana_ui_runtime::TextShapeConstraints,
    ) -> TextMetrics {
        let intrinsic = text.value.len() as f32 * 8.0;
        let width = constraints.max_width.unwrap_or(intrinsic).min(intrinsic);
        TextMetrics {
            width,
            height: 18.0,
            ascent: None,
        }
    }
}

fn row(label: &'static str, depth: u16, state: SidebarRowState) -> SidebarRow {
    SidebarRow::new(label).state(state).depth(depth)
}

#[test]
fn live_sidebar_rows_paint_their_label_exactly_once() {
    let document = DocumentId::new(1).unwrap();
    let mut runtime = RuntimeDocument::new(document);
    let (_, list) = runtime
        .context_mut()
        .mount_view_root(document, || {
            let list = entity_ref::<ReorderList>();
            let reorder = ReorderList::new([
                ReorderItem::new("p-lilia", "LiliaCode")
                    .draggable(false)
                    .drop_target(true)
                    .selected(true),
                ReorderItem::new("p-empty", "还没有对话"),
            ])
            .size(ControlSize::Medium)
            .spacing(1.0)
            .tree_drop(true)
            .live_rows(true)
            .label("项目");
            let view = (
                widget(SidebarSection::body_port()),
                widget(reorder).entity_ref(list).children((
                    widget(row("LiliaCode", 0, SidebarRowState::Active)),
                    widget(row("还没有对话", 1, SidebarRowState::Idle)),
                )),
            );
            with_refs(view, list)
        })
        .unwrap();

    runtime.context_mut().reproject_component(list).unwrap();
    runtime
        .flush(LayoutViewport::new(240.0, 400.0), &mut TestShaper)
        .unwrap();

    let mut counts: Vec<(String, usize)> = Vec::new();
    for primitive in runtime.scene().primitives() {
        if let ScenePrimitiveKind::Text { content, .. } = &primitive.kind {
            if let Some(entry) = counts.iter_mut().find(|(label, _)| label == content) {
                entry.1 += 1;
            } else {
                counts.push((content.to_string(), 1));
            }
        }
    }
    for (label, count) in &counts {
        assert_eq!(*count, 1, "label {label:?} painted {count} times");
    }
    assert!(
        counts.iter().any(|(label, _)| label == "LiliaCode"),
        "project row label missing from the scene: {counts:?}"
    );
    assert!(
        counts.iter().any(|(label, _)| label == "还没有对话"),
        "empty-row label missing from the scene: {counts:?}"
    );
}

#[test]
fn stale_rows_projected_before_children_attach_never_paint() {
    // 真实时序：列表组件在行子节点挂载之前就已投影（items 非空写入 visual），
    // 之后行挂上若数据不再变化就不会重投影——绘制端必须按实际 children 兜底。
    let document = DocumentId::new(3).unwrap();
    let mut runtime = RuntimeDocument::new(document);
    runtime
        .context_mut()
        .mount_view_root(document, || {
            let reorder = ReorderList::new([ReorderItem::new("p-lilia", "LiliaCode")
                .draggable(false)
                .drop_target(true)
                .selected(true)])
            .size(ControlSize::Medium)
            .spacing(1.0)
            .tree_drop(true)
            .live_rows(true)
            .label("项目");
            (
                widget(SidebarSection::body_port()),
                widget(reorder).children(widget(row("LiliaCode", 0, SidebarRowState::Active))),
            )
        })
        .unwrap();

    let mut shaper = TestShaper;
    runtime
        .flush(LayoutViewport::new(240.0, 400.0), &mut shaper)
        .unwrap();

    let count = runtime
        .scene()
        .primitives()
        .filter(|primitive| match &primitive.kind {
            ScenePrimitiveKind::Text { content, .. } => content == "LiliaCode",
            _ => false,
        })
        .count();
    assert_eq!(
        count, 1,
        "row label painted {count} times without reproject"
    );
}

// 保持 ComponentView 在编译期可用（widget 需要其 bound），避免未使用告警。
const _: fn() = || {
    fn assert_view<V: ComponentView>() {}
    assert_view::<SidebarRow>();
};

#[test]
fn relabeled_and_reflowed_rows_never_keep_stale_label_primitives() {
    let document = DocumentId::new(2).unwrap();
    let mut runtime = RuntimeDocument::new(document);
    let (_, (list, rows)) = runtime
        .context_mut()
        .mount_view_root(document, || {
            let list = entity_ref::<ReorderList>();
            let rows = (entity_ref::<SidebarRow>(), entity_ref::<SidebarRow>());
            let reorder = ReorderList::new([
                ReorderItem::new("p-lilia", "占位项目名")
                    .draggable(false)
                    .drop_target(true)
                    .selected(true),
                ReorderItem::new("p-empty", "占位空行"),
            ])
            .size(ControlSize::Medium)
            .spacing(1.0)
            .tree_drop(true)
            .live_rows(true)
            .label("项目");
            let view = (
                widget(SidebarSection::body_port()),
                widget(reorder).entity_ref(list).children((
                    widget(row("占位项目名", 0, SidebarRowState::Active)).entity_ref(rows.0),
                    widget(row("占位空行", 1, SidebarRowState::Idle)).entity_ref(rows.1),
                )),
            );
            with_refs(view, (list, rows))
        })
        .unwrap();

    let count_labels = |runtime: &RuntimeDocument| {
        let mut counts: Vec<(String, usize)> = Vec::new();
        for primitive in runtime.scene().primitives() {
            if let ScenePrimitiveKind::Text { content, .. } = &primitive.kind {
                if let Some(entry) = counts.iter_mut().find(|(label, _)| label == content) {
                    entry.1 += 1;
                } else {
                    counts.push((content.to_string(), 1));
                }
            }
        }
        counts
    };

    let mut shaper = TestShaper;
    runtime
        .flush(LayoutViewport::new(240.0, 400.0), &mut shaper)
        .unwrap();
    let initial = count_labels(&runtime);
    for (label, count) in &initial {
        assert_eq!(*count, 1, "initial label {label:?} painted {count} times");
    }

    // 模拟 LiliaCode sync：复用已存在的行组件更新 label，再重投影列表并多帧刷新。
    runtime
        .context_mut()
        .update_component(rows.0, |row_view, _| {
            row_view.label = Arc::from("LiliaCode");
        })
        .unwrap();
    runtime
        .context_mut()
        .update_component(rows.1, |row_view, _| {
            row_view.label = Arc::from("还没有对话");
        })
        .unwrap();
    runtime.context_mut().reproject_component(list).unwrap();
    runtime
        .flush(LayoutViewport::new(240.0, 400.0), &mut shaper)
        .unwrap();
    runtime
        .flush(LayoutViewport::new(240.0, 400.0), &mut shaper)
        .unwrap();

    let relabeled = count_labels(&runtime);
    for (label, count) in &relabeled {
        assert_eq!(
            *count, 1,
            "label {label:?} painted {count} times after relabel"
        );
    }
    assert!(
        relabeled
            .iter()
            .all(|(label, _)| label != "占位项目名" && label != "占位空行"),
        "stale placeholder labels still in the scene: {relabeled:?}"
    );
    assert!(relabeled.iter().any(|(label, _)| label == "LiliaCode"));
}

#[test]
fn declared_live_rows_never_project_self_painted_rows() {
    // 声明即契约：live_rows(true) 时无论 items 是否非空、子行是否已挂载，
    // 投影都不携带自绘行；布局交给 live 行。
    let document = DocumentId::new(4).unwrap();
    let mut runtime = RuntimeDocument::new(document);
    let list = runtime
        .context_mut()
        .mount_view_root(document, || {
            widget(
                ReorderList::new([ReorderItem::new("p-lilia", "LiliaCode")])
                    .size(ControlSize::Medium)
                    .live_rows(true),
            )
        })
        .unwrap()
        .root::<ReorderList>()
        .unwrap();

    let mut shaper = TestShaper;
    runtime
        .flush(LayoutViewport::new(240.0, 400.0), &mut shaper)
        .unwrap();

    let visual = runtime
        .context()
        .world()
        .widget_visual_as::<ReorderListVisual>(list.stable_id())
        .expect("reorder list visual");
    assert!(
        visual.rows.is_empty(),
        "declared live rows must not self-paint"
    );
}

#[test]
fn self_painted_mode_with_attached_children_still_paints_the_label_once() {
    // 误用防线：未声明 live_rows 却挂了行子节点时，绘制端按实际 children
    // 兜底，过期自绘行不得与行文字叠印。
    let document = DocumentId::new(5).unwrap();
    let mut runtime = RuntimeDocument::new(document);
    runtime
        .context_mut()
        .mount_view_root(document, || {
            let reorder = ReorderList::new([ReorderItem::new("p-lilia", "LiliaCode")])
                .size(ControlSize::Medium)
                .spacing(1.0);
            (
                widget(SidebarSection::body_port()),
                widget(reorder).children(widget(row("LiliaCode", 0, SidebarRowState::Active))),
            )
        })
        .unwrap();

    let mut shaper = TestShaper;
    runtime
        .flush(LayoutViewport::new(240.0, 400.0), &mut shaper)
        .unwrap();

    let count = runtime
        .scene()
        .primitives()
        .filter(|primitive| match &primitive.kind {
            ScenePrimitiveKind::Text { content, .. } => content == "LiliaCode",
            _ => false,
        })
        .count();
    assert_eq!(count, 1, "row label painted {count} times");
}
