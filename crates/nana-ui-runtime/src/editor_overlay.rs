//! Retained IDE/LSP editor overlay IR shared between `world/text/editor_presentation.rs`,
//! `TextArea`, and `nana-ui-code-editor`.

use std::sync::Arc;

use crate::components::{
    TextCodeFold, TextCompletion, TextHover, TextInlay, TextSignatureHelp, TextSnippetSession,
};
use crate::mutation::TextEditorOverlayCmd;
use crate::schedule::DirtyMask;
use crate::store::NodeStore;
use crate::{StableNodeId, UiWorld};

/// 代码折叠视图状态（仅喂过折叠区间的编辑器节点持有条目）。
#[derive(Clone, Debug, Default)]
pub struct TextFoldViewState {
    /// 宿主上一次喂入的折叠区间（用于重喂时的漂移匹配）。
    pub offered: Arc<[TextCodeFold]>,
    /// 当前折叠态的区间（`offered` 的子集，按 `start` 排序）。
    pub collapsed: Vec<TextCodeFold>,
}

/// 补全弹层会话状态（仅候选会话活跃的编辑器节点持有条目）。
#[derive(Clone, Debug)]
pub struct TextCompletionViewState {
    pub items: Arc<[TextCompletion]>,
    pub selected: usize,
    /// 第一条可见候选的绝对下标。
    pub scroll: usize,
    /// Esc 关闭标记：会话数据保留（宿主重喂相同列表不复活弹层），
    /// 换新列表或宿主撤空重喂后清除。
    pub dismissed: bool,
}

/// hover 文档浮窗状态（仅宿主喂入 hover 的编辑器节点持有条目）。
#[derive(Clone, Debug)]
pub struct TextHoverViewState {
    pub doc: TextHover,
    /// 正文滚过的逻辑行数。
    pub scroll: usize,
    /// 由诊断 span 指针命中写入。离开 span 时框架撤掉；宿主喂入的
    /// 符号 hover 把此位置为 false。
    pub diagnostic: bool,
}

/// Typed extension trait for optional IDE/LSP overlay state attached to a `TextInput` node.
pub trait TextEditorOverlay: std::any::Any + Send + Sync {
    fn is_empty(&self) -> bool;
    fn has_active_popup(&self) -> bool;
    fn has_diagnostic_hover(&self) -> bool;
}

/// Typed attachment slot stored on [`NodeStore`] only for editors carrying IDE/LSP overlays.
#[derive(Clone, Debug, Default)]
pub struct EditorExtensionSlot<T: TextEditorOverlay = CodeEditorOverlayState> {
    pub state: T,
}

/// Retained IDE/LSP overlay state for a code-editor node, stored out-of-line in
/// [`NodeStore::attachments`] via [`EditorExtensionSlot`].
#[derive(Clone, Debug, Default)]
pub struct CodeEditorOverlayState {
    pub fold_view: Option<TextFoldViewState>,
    pub inlays: Option<Arc<[TextInlay]>>,
    pub snippet: Option<TextSnippetSession>,
    pub completion: Option<TextCompletionViewState>,
    pub hover: Option<TextHoverViewState>,
    pub signature: Option<TextSignatureHelp>,
}

impl TextEditorOverlay for CodeEditorOverlayState {
    fn is_empty(&self) -> bool {
        self.fold_view.is_none()
            && self.inlays.is_none()
            && self.snippet.is_none()
            && self.completion.is_none()
            && self.hover.is_none()
            && self.signature.is_none()
    }

    fn has_active_popup(&self) -> bool {
        self.completion.as_ref().is_some_and(|c| !c.dismissed)
            || self.hover.is_some()
            || self.signature.is_some()
    }

    fn has_diagnostic_hover(&self) -> bool {
        self.hover.as_ref().is_some_and(|h| h.diagnostic)
    }
}

impl NodeStore {
    pub fn editor_overlay(&self, id: StableNodeId) -> Option<&CodeEditorOverlayState> {
        self.attachment::<EditorExtensionSlot>(id)
            .map(|slot| &slot.state)
    }

    pub fn set_editor_overlay_field(
        &mut self,
        id: StableNodeId,
        update: impl FnOnce(&mut CodeEditorOverlayState),
    ) {
        if let Some(slot) = self.attachment_mut::<EditorExtensionSlot>(id) {
            update(&mut slot.state);
            if slot.state.is_empty() {
                self.set_attachment::<EditorExtensionSlot>(id, None);
            }
            return;
        }
        let mut slot = EditorExtensionSlot::<CodeEditorOverlayState>::default();
        update(&mut slot.state);
        if !slot.state.is_empty() {
            self.set_attachment(id, Some(slot));
        }
    }

    pub fn text_fold_view(&self, id: StableNodeId) -> Option<&TextFoldViewState> {
        self.editor_overlay(id)?.fold_view.as_ref()
    }

    pub fn set_text_fold_view(&mut self, id: StableNodeId, value: Option<TextFoldViewState>) {
        self.set_editor_overlay_field(id, |overlay| overlay.fold_view = value);
    }

    pub fn text_inlays(&self, id: StableNodeId) -> Option<&Arc<[TextInlay]>> {
        self.editor_overlay(id)?.inlays.as_ref()
    }

    pub fn set_text_inlays(&mut self, id: StableNodeId, value: Option<Arc<[TextInlay]>>) {
        self.set_editor_overlay_field(id, |overlay| overlay.inlays = value);
    }

    pub fn text_snippet_session(&self, id: StableNodeId) -> Option<&TextSnippetSession> {
        self.editor_overlay(id)?.snippet.as_ref()
    }

    pub fn set_text_snippet_session(
        &mut self,
        id: StableNodeId,
        value: Option<TextSnippetSession>,
    ) {
        self.set_editor_overlay_field(id, |overlay| overlay.snippet = value);
    }

    pub fn text_completion_view(&self, id: StableNodeId) -> Option<&TextCompletionViewState> {
        self.editor_overlay(id)?.completion.as_ref()
    }

    pub fn text_completion_view_mut(
        &mut self,
        id: StableNodeId,
    ) -> Option<&mut TextCompletionViewState> {
        self.attachment_mut::<EditorExtensionSlot>(id)
            .and_then(|slot| slot.state.completion.as_mut())
    }

    pub fn set_text_completion_view(
        &mut self,
        id: StableNodeId,
        value: Option<TextCompletionViewState>,
    ) {
        self.set_editor_overlay_field(id, |overlay| overlay.completion = value);
    }

    pub fn text_hover_view(&self, id: StableNodeId) -> Option<&TextHoverViewState> {
        self.editor_overlay(id)?.hover.as_ref()
    }

    pub fn text_hover_view_mut(&mut self, id: StableNodeId) -> Option<&mut TextHoverViewState> {
        self.attachment_mut::<EditorExtensionSlot>(id)
            .and_then(|slot| slot.state.hover.as_mut())
    }

    pub fn set_text_hover_view(&mut self, id: StableNodeId, value: Option<TextHoverViewState>) {
        self.set_editor_overlay_field(id, |overlay| overlay.hover = value);
    }

    pub fn text_signature(&self, id: StableNodeId) -> Option<&TextSignatureHelp> {
        self.editor_overlay(id)?.signature.as_ref()
    }

    pub fn set_text_signature(&mut self, id: StableNodeId, value: Option<TextSignatureHelp>) {
        self.set_editor_overlay_field(id, |overlay| overlay.signature = value);
    }

    pub(crate) fn text_overlay_nodes(&self) -> impl Iterator<Item = StableNodeId> + '_ {
        self.attachments_of::<EditorExtensionSlot>()
            .filter_map(|(id, slot)| slot.state.has_active_popup().then_some(id))
    }

    /// 持有 hover 浮窗状态的节点（稀疏表直接迭代，命中测试路由用）。
    pub fn text_hover_ids(&self) -> impl Iterator<Item = StableNodeId> + '_ {
        self.attachments_of::<EditorExtensionSlot>()
            .filter_map(|(id, slot)| slot.state.hover.as_ref().map(|_| id))
    }

    pub(crate) fn diagnostic_hover_ids(&self) -> Vec<StableNodeId> {
        self.attachments_of::<EditorExtensionSlot>()
            .filter_map(|(id, slot)| slot.state.has_diagnostic_hover().then_some(id))
            .collect()
    }
}

/// Core `TextArea` overlay projection commands implemented directly on [`TextEditorOverlayCmd`]
/// so `TextArea` stays decoupled from `nana-ui-code-editor`.
#[allow(clippy::enum_variant_names)] // Named after what each one sets.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TextAreaOverlaySyncCmd {
    SetInlays {
        inlays: Arc<[TextInlay]>,
    },
    SetCompletions {
        items: Arc<[TextCompletion]>,
    },
    SetHover {
        hover: Option<Box<TextHover>>,
    },
    SetSignature {
        help: Option<Box<TextSignatureHelp>>,
    },
}

impl TextEditorOverlayCmd for TextAreaOverlaySyncCmd {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn clone_box(&self) -> Box<dyn TextEditorOverlayCmd> {
        Box::new(self.clone())
    }

    fn dyn_eq(&self, other: &dyn std::any::Any) -> bool {
        other.downcast_ref::<Self>() == Some(self)
    }

    fn apply(&self, world: &mut UiWorld, id: StableNodeId) {
        match self {
            Self::SetInlays { inlays } => {
                let value = world
                    .nodes()
                    .text_input(id)
                    .map(|state| state.value_shared())
                    .unwrap_or_default();
                let normalized = crate::world::normalize_text_inlays(&value, inlays);
                let changed = world
                    .nodes()
                    .text_inlays(id)
                    .map(|fed| fed.as_ref() != normalized.as_slice())
                    .unwrap_or(!normalized.is_empty());
                if changed {
                    if normalized.is_empty() {
                        world.nodes_mut().set_text_inlays(id, None);
                    } else {
                        world
                            .nodes_mut()
                            .set_text_inlays(id, Some(normalized.into()));
                    }
                    world.mark(id, DirtyMask::TEXT | DirtyMask::RENDER);
                }
            }
            Self::SetCompletions { items } => {
                let unchanged = match world.nodes().text_completion_view(id) {
                    Some(fed) => {
                        Arc::ptr_eq(&fed.items, items) || fed.items.as_ref() == items.as_ref()
                    }
                    None => items.is_empty(),
                };
                if unchanged {
                    return;
                }
                let next = if items.is_empty() {
                    None
                } else {
                    match world.nodes().text_completion_view(id) {
                        Some(fed) if fed.items.as_ref() == items.as_ref() => Some(fed.clone()),
                        _ => Some(TextCompletionViewState {
                            items: Arc::clone(items),
                            selected: 0,
                            scroll: 0,
                            dismissed: false,
                        }),
                    }
                };
                world.nodes_mut().set_text_completion_view(id, next);
                world.mark(id, DirtyMask::RENDER);
            }
            Self::SetHover { hover } => {
                let current = world.nodes().text_hover_view(id);
                let changed = match (hover.as_deref(), current) {
                    (None, None) => false,
                    (None, Some(state)) => !state.diagnostic,
                    (Some(next), Some(state)) => state.diagnostic || state.doc != *next,
                    (Some(_), None) => true,
                };
                if !changed {
                    return;
                }
                match hover.as_deref() {
                    Some(doc) => {
                        let scroll = current
                            .filter(|state| !state.diagnostic && state.doc == *doc)
                            .map(|state| state.scroll)
                            .unwrap_or(0);
                        world.nodes_mut().set_text_hover_view(
                            id,
                            Some(TextHoverViewState {
                                doc: doc.clone(),
                                scroll,
                                diagnostic: false,
                            }),
                        );
                    }
                    None => {
                        world.nodes_mut().set_text_hover_view(id, None);
                    }
                }
                world.mark(id, DirtyMask::RENDER);
            }
            Self::SetSignature { help } => {
                let changed = match (help.as_deref(), world.nodes().text_signature(id)) {
                    (None, None) => false,
                    (None, Some(_)) => true,
                    (Some(next), Some(fed)) => next != fed,
                    (Some(_), None) => true,
                };
                if changed {
                    world
                        .nodes_mut()
                        .set_text_signature(id, help.as_deref().cloned());
                    world.mark(id, DirtyMask::RENDER);
                }
            }
        }
    }
}
