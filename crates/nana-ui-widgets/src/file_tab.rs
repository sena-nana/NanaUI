//! Editor file tab: one open-document item for host-built tab strips.
//!
//! One tab = leading document glyph + name + unsaved dot + close button, on
//! the [`nana_ui_runtime::ListItem`] row chrome (selected plate, hover/press states).
//! The name ellipsizes past [`FILE_TAB_MAX_WIDTH`]; the dot tracks [`FileTab::dirty`];
//! the close button honors [`FileTab::close_disabled`]. Body clicks emit
//! [`FileTabEvent::Activate`]; the close button emits [`FileTabEvent::Close`]
//! (close stays a request — the host owns removal). Assemble with
//! [`FileTab::assemble`] after creating or mutating the tab: it
//! idempotently builds the internal children and syncs them to the current
//! fields.

use std::sync::Arc;

use nana_ui_core::ButtonKind;
use nana_ui_runtime::{
    AccessibilityState, Activate, AppContext, ComponentView, ControlSize, Entity, FrameworkError,
    Icon, IconButton, IconVisual, Icons, InteractionState, LengthSpec, ListItem, ListItemSlots,
    MutationQueue, NodeKind, NodeStyle, SemanticColorRole, StableNodeId, Stack, Text, TextContent,
    UiWorld,
};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SidebarRowIcon {
    pub(crate) icon: Icon,
}

impl SidebarRowIcon {
    pub(crate) fn new(icon: Icon) -> Self {
        Self { icon }
    }

    fn style() -> NodeStyle {
        const ROW_ICON_SIZE: f32 = 16.0;
        let mut style = NodeStyle::default();
        let layout = Arc::make_mut(&mut style.layout);
        layout.width = Some(LengthSpec::Px(ROW_ICON_SIZE));
        layout.height = Some(LengthSpec::Px(ROW_ICON_SIZE));
        layout.min_width = Some(LengthSpec::Px(ROW_ICON_SIZE));
        layout.min_height = Some(LengthSpec::Px(ROW_ICON_SIZE));
        let extent = nana_ui_core::ThemeToken::Type(nana_ui_core::TypeRole::Meta);
        layout.theme.width = Some(extent.into());
        layout.theme.height = Some(extent.into());
        layout.theme.min_width = Some(extent.into());
        layout.theme.min_height = Some(extent.into());
        layout.flex_grow = Some(0.0);
        layout.flex_shrink = Some(0.0);
        style
    }
}

impl ComponentView for SidebarRowIcon {
    fn wants_metrics_reproject() -> bool {
        true
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "sidebar-row-icon".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        if world.text(id) != Some("") {
            mutations.set_text(
                id,
                TextContent {
                    value: String::new().into(),
                },
            );
        }
        let visual = IconVisual {
            icon: self.icon,
            size: world.node_theme(id).typography().meta,
            tooltip: None,
        };
        if nana_ui_runtime::__framework::world_widget_visual_as::<IconVisual>(world, id)
            != Some(&visual)
        {
            mutations.set_widget_visual(id, Some(visual));
        }
        nana_ui_runtime::__framework::view_components::project_common(
            id,
            world,
            mutations,
            &Self::style(),
            InteractionState {
                pointer_events: false,
                focusable: false,
            },
            AccessibilityState::default(),
        );
    }
}

/// 单个文件 tab 的最大宽度:名字超出即省略号截断。
pub const FILE_TAB_MAX_WIDTH: f32 = 180.0;
pub const FILE_TAB_DOT_SIZE: f32 = nana_ui_core::space::MD;

/// Host-facing events for one file tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileTabEvent {
    /// The tab body was activated (click / keyboard activation).
    Activate,
    /// The close button was pressed. Closing stays host-owned.
    Close,
}

/// One open-document tab (glyph + name + unsaved dot + close).
#[derive(Debug, Clone, PartialEq)]
pub struct FileTab {
    pub label: Arc<str>,
    pub icon: Icon,
    pub dirty: bool,
    pub selected: bool,
    pub close_disabled: bool,
    /// The close control's accessible name; `None` says the framework's
    /// (`file_tab.close`).
    pub close_label: Option<Arc<str>>,
    pub max_width: f32,
    pub style: NodeStyle,
    pub(crate) leading: Option<StableNodeId>,
    pub(crate) name_row: Option<StableNodeId>,
    pub(crate) name: Option<StableNodeId>,
    pub(crate) dot: Option<StableNodeId>,
    pub(crate) close: Option<StableNodeId>,
}

impl FileTab {
    pub fn new(label: impl Into<Arc<str>>) -> Self {
        Self {
            label: label.into(),
            icon: Icons::File,
            dirty: false,
            selected: false,
            close_disabled: false,
            close_label: None,
            max_width: FILE_TAB_MAX_WIDTH,
            style: ListItem::new(String::new()).style,
            leading: None,
            name_row: None,
            name: None,
            dot: None,
            close: None,
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = icon;
        self
    }

    pub fn dirty(mut self, dirty: bool) -> Self {
        self.dirty = dirty;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn close_disabled(mut self, close_disabled: bool) -> Self {
        self.close_disabled = close_disabled;
        self
    }

    pub fn close_label(mut self, close_label: impl Into<Arc<str>>) -> Self {
        self.close_label = Some(close_label.into());
        self
    }

    pub fn max_width(mut self, max_width: f32) -> Self {
        self.max_width = max_width;
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }

    fn effective_style(&self) -> NodeStyle {
        let mut style = self.style.clone();
        let layout = Arc::make_mut(&mut style.layout);
        layout.max_width = Some(LengthSpec::Px(self.max_width));
        style
    }
}

impl ComponentView for FileTab {
    const BEHAVIOR: nana_ui_runtime::scene_contract::TypeBehavior<Self> =
        nana_ui_runtime::scene_contract::TypeBehavior {
            activation: Some(FileTab::activate),
            assembler: Some(FileTab::assemble),
            ..nana_ui_runtime::scene_contract::TypeBehavior::NONE
        };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "file-tab".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        let mut item = ListItem::new(self.label.as_ref())
            .selected(self.selected)
            .slots(ListItemSlots {
                leading: self.leading,
                content: self.name_row,
                trailing: self.close,
            });
        item.style = self.effective_style();
        item.project(id, world, mutations);
    }
}

impl FileTab {
    /// Idempotently build and sync the tab's internal children. Call after
    /// creating the tab and after mutating its fields.
    pub fn assemble(cx: &mut AppContext, tab: Entity<FileTab>) -> Result<bool, FrameworkError> {
        let document = cx
            .world()
            .node(tab.stable_id())
            .ok_or(FrameworkError::MissingView(tab.stable_id()))?
            .document;
        let snapshot = cx.read(tab, Clone::clone)?;
        let created = snapshot.leading.is_none();
        let leading = match snapshot.leading.filter(|id| cx.world().contains(*id)) {
            Some(id) => Entity::<SidebarRowIcon>::from_stable_id(id),
            None => cx.create_detached_component(document, SidebarRowIcon::new(snapshot.icon))?,
        };
        let name_row = match snapshot.name_row.filter(|id| cx.world().contains(*id)) {
            Some(id) => Entity::<Stack>::from_stable_id(id),
            None => cx.create_detached_component(
                document,
                Stack::row(4.0)
                    .grow(1.0)
                    .shrink(1.0)
                    .min_width(LengthSpec::Px(0.0)),
            )?,
        };
        let name = match snapshot.name.filter(|id| cx.world().contains(*id)) {
            Some(id) => Entity::<Text>::from_stable_id(id),
            None => cx.create_detached_component(document, Text::new(snapshot.label.as_ref()))?,
        };
        let dot = match snapshot.dot.filter(|id| cx.world().contains(*id)) {
            Some(id) => Entity::<Text>::from_stable_id(id),
            None => cx.create_detached_component(document, unsaved_dot())?,
        };
        let close_label = snapshot
            .close_label
            .clone()
            .unwrap_or_else(|| Arc::clone(&cx.world().framework_strings().file_tab_close));
        let close = match snapshot.close.filter(|id| cx.world().contains(*id)) {
            Some(id) => Entity::<IconButton>::from_stable_id(id),
            None => cx.create_detached_component(
                document,
                IconButton::new(Icons::Close, Arc::clone(&close_label))
                    .size(ControlSize::Small)
                    .kind(ButtonKind::Text),
            )?,
        };

        if created {
            cx.observe(close, tab, |tab, _: &Activate, cx| {
                if !tab.close_disabled {
                    cx.emit(FileTabEvent::Close);
                }
            })?;
        }

        cx.update_component(leading, |icon, _| icon.icon = snapshot.icon)?;
        cx.update_component(name_row, |stack, _| {
            *stack = Stack::row(4.0)
                .grow(1.0)
                .shrink(1.0)
                .min_width(LengthSpec::Px(0.0));
        })?;
        cx.update_component(name, |text, _| {
            if text.value != snapshot.label.as_ref() {
                text.value = snapshot.label.to_string();
            }
            text.style.set_foreground(Some(if snapshot.selected {
                SemanticColorRole::Text
            } else {
                SemanticColorRole::Faint
            }));
            let layout = Arc::make_mut(&mut text.style.layout);
            layout.white_space = nana_ui_core::WhiteSpaceSpec::Nowrap;
            layout.text_overflow_ellipsis = true;
            layout.min_width = Some(LengthSpec::Px(0.0));
            layout.flex_shrink = Some(1.0);
        })?;
        cx.update_component(dot, |text, _| {
            let layout = Arc::make_mut(&mut text.style.layout);
            layout.hidden = !snapshot.dirty;
            layout.flex_shrink = Some(0.0);
        })?;
        cx.update_component(close, |button, _| {
            button.disabled = snapshot.close_disabled;
            button.label = close_label;
            Arc::make_mut(&mut button.style.layout).flex_shrink = Some(0.0);
        })?;
        cx.update_component(tab, |tab, _| {
            tab.leading = Some(leading.stable_id());
            tab.name_row = Some(name_row.stable_id());
            tab.name = Some(name.stable_id());
            tab.dot = Some(dot.stable_id());
            tab.close = Some(close.stable_id());
        })?;
        nana_ui_runtime::__framework::cx_append_children(
            cx,
            name_row.stable_id(),
            &[name.stable_id(), dot.stable_id()],
        )?;
        nana_ui_runtime::__framework::cx_append_children(
            cx,
            tab.stable_id(),
            &[leading.stable_id(), name_row.stable_id(), close.stable_id()],
        )?;
        Ok(created)
    }

    pub fn activate(cx: &mut AppContext, entity: Entity<FileTab>) -> Result<bool, FrameworkError> {
        cx.update_component(entity, |_tab, cx| cx.emit(FileTabEvent::Activate))?;
        Ok(true)
    }
}

/// 未保存圆点:与名字同行的小号 Muted 圆点。
fn unsaved_dot() -> Text {
    let mut text = Text::new("●");
    text.style.set_foreground(Some(SemanticColorRole::Muted));
    let layout = Arc::make_mut(&mut text.style.layout);
    layout.font_size = Some(FILE_TAB_DOT_SIZE);
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_runtime::AppContext;
    use nana_ui_runtime::DocumentId;

    fn assembled_tab(context: &mut AppContext) -> (Entity<FileTab>, FileTab) {
        let document = DocumentId::new(1).unwrap();
        let tab = context
            .create_component(document, FileTab::new("未命名 1"))
            .unwrap();
        FileTab::assemble(context, tab).unwrap();
        let snapshot = context.read(tab, Clone::clone).unwrap();
        (tab, snapshot)
    }

    #[test]
    fn assemble_creates_children_once_and_syncs_them() {
        let mut context = AppContext::new();
        let (tab, snapshot) = assembled_tab(&mut context);
        assert!(
            snapshot
                .leading
                .is_some_and(|id| context.world().contains(id))
        );
        assert!(
            snapshot
                .name_row
                .is_some_and(|id| context.world().contains(id))
        );
        assert!(
            snapshot
                .close
                .is_some_and(|id| context.world().contains(id))
        );
        // name + dot live inside the name row, close trails on the tab.
        let name_row = context
            .world()
            .node(snapshot.name_row.unwrap())
            .map(|node| node.children.clone())
            .unwrap();
        assert_eq!(name_row.len(), 2, "name + dot: {name_row:?}");
        let tab_children = context
            .world()
            .node(tab.stable_id())
            .map(|node| node.children.clone())
            .unwrap();
        assert_eq!(
            tab_children,
            vec![
                snapshot.leading.unwrap(),
                snapshot.name_row.unwrap(),
                snapshot.close.unwrap()
            ],
            "icon / name row / close"
        );

        // Re-assembly reuses the same children (idempotent).
        assert!(!FileTab::assemble(&mut context, tab).unwrap());
        let rebuilt = context.read(tab, Clone::clone).unwrap();
        assert_eq!(rebuilt.leading, snapshot.leading);
        assert_eq!(rebuilt.name_row, snapshot.name_row);
        assert_eq!(rebuilt.close, snapshot.close);
    }

    #[test]
    fn dirty_and_selected_flow_into_children() {
        let mut context = AppContext::new();
        let (tab, snapshot) = assembled_tab(&mut context);
        let name = Entity::<Text>::from_stable_id(snapshot.name.unwrap());
        let dot = Entity::<Text>::from_stable_id(snapshot.dot.unwrap());
        let close = Entity::<IconButton>::from_stable_id(snapshot.close.unwrap());

        let clean_dot_hidden = context.read(dot, |text| text.style.layout.hidden).unwrap();
        assert!(clean_dot_hidden, "干净文档不显示圆点");

        context
            .update_component(tab, |tab, _| {
                tab.dirty = true;
                tab.selected = true;
                tab.close_disabled = true;
                tab.label = Arc::from("效果.toyung");
            })
            .unwrap();
        FileTab::assemble(&mut context, tab).unwrap();

        assert!(!context.read(dot, |text| text.style.layout.hidden).unwrap());
        let (value, foreground) = context
            .read(name, |text| {
                (text.value.clone(), text.style.foreground_role())
            })
            .unwrap();
        assert_eq!(value, "效果.toyung");
        assert_eq!(foreground, Some(SemanticColorRole::Text));
        assert!(context.read(close, |button| button.disabled).unwrap());
    }

    #[test]
    fn body_emits_activate_and_close_button_emits_close() {
        let mut context = AppContext::new();
        let (tab, snapshot) = assembled_tab(&mut context);
        let events = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = std::sync::Arc::clone(&events);
        context
            .on(tab, move |_, event: &FileTabEvent, _| {
                sink.lock().unwrap().push(*event);
            })
            .unwrap();

        FileTab::activate(&mut context, tab).unwrap();
        let close = Entity::<IconButton>::from_stable_id(snapshot.close.unwrap());
        context.activate_icon_button(close).unwrap();
        assert_eq!(
            *events.lock().unwrap(),
            vec![FileTabEvent::Activate, FileTabEvent::Close],
            "tab body and close button emit distinct events"
        );

        // Disabled close is inert on both the button and the observed path.
        events.lock().unwrap().clear();
        context
            .update_component(tab, |tab, _| tab.close_disabled = true)
            .unwrap();
        FileTab::assemble(&mut context, tab).unwrap();
        context.activate_icon_button(close).unwrap();
        assert!(
            events.lock().unwrap().is_empty(),
            "disabled close emits nothing"
        );
    }

    #[test]
    fn long_tab_name_shrinks_and_keeps_close_button_within_max_width() {
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let tab = context
            .create_component(
                document,
                FileTab::new("very_long_file_name_that_must_truncate_before_pushing_close_out.rs")
                    .dirty(true),
            )
            .unwrap();
        FileTab::assemble(&mut context, tab).unwrap();
        context
            .layout_document(document, nana_ui_runtime::LayoutViewport::new(800.0, 200.0))
            .unwrap();

        let snapshot = context.read(tab, Clone::clone).unwrap();
        let tab_box = context
            .world()
            .layout_box(tab.stable_id())
            .expect("tab layout box");
        let name_row_box = context
            .world()
            .layout_box(snapshot.name_row.unwrap())
            .expect("name_row layout box");
        let close_box = context
            .world()
            .layout_box(snapshot.close.unwrap())
            .expect("close layout box");

        assert!(
            tab_box.width <= FILE_TAB_MAX_WIDTH + 0.5,
            "tab width should stay within FILE_TAB_MAX_WIDTH: {tab_box:?}"
        );
        assert!(
            close_box.x + close_box.width <= tab_box.x + tab_box.width + 0.5,
            "close button overflowed tab bounds: close={close_box:?} tab={tab_box:?}"
        );
        assert!(
            name_row_box.x + name_row_box.width <= close_box.x + 0.5,
            "name_row overlapped close button: name_row={name_row_box:?} close={close_box:?}"
        );
    }
}
