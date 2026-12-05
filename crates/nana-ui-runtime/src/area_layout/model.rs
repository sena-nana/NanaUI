//! The area tree of an [`crate::AreaLayout`] (#340): what the window is cut
//! into, which editor each area shows, which one is maximized. Pure data with
//! its geometry, so an application can build, check and persist a layout
//! without a document.

use serde::{Deserialize, Serialize};

use crate::LayoutBox;

/// Which way a split cuts its rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AreaAxis {
    /// Side by side: the dividing line is vertical.
    Horizontal,
    /// One above the other: the dividing line is horizontal.
    Vertical,
}

/// A node of the area tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AreaNode {
    Area {
        id: String,
    },
    Split {
        axis: AreaAxis,
        /// The first child's share of the split's extent along `axis`.
        ratio: f32,
        first: Box<AreaNode>,
        second: Box<AreaNode>,
    },
}

/// One area: which editor it shows and the application state it restores.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Area {
    pub id: String,
    /// The application's editor type id, e.g. `viewport`.
    pub editor: String,
    /// The key the application keeps the area's own state under.
    #[serde(default)]
    pub state: Option<String>,
    /// Whether this area is collapsed to its header bar / collapsed width.
    #[serde(default)]
    pub collapsed: bool,
}

/// A layout that does not hold together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AreaLayoutError {
    /// Two leaves, or two areas, share an id.
    DuplicateArea(String),
    /// A leaf has no area, or an area no leaf.
    Unmatched(String),
    /// The maximized area is not in the layout.
    UnknownMaximized(String),
    Json(String),
}

impl std::fmt::Display for AreaLayoutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateArea(id) => write!(f, "area {id} appears twice"),
            Self::Unmatched(id) => write!(f, "area {id} is not both a leaf and an area"),
            Self::UnknownMaximized(id) => write!(f, "maximized area {id} is not in the layout"),
            Self::Json(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for AreaLayoutError {}

/// The whole layout: the tree, its areas and the maximized one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AreaLayoutModel {
    pub root: AreaNode,
    pub areas: Vec<Area>,
    /// Shown alone over the whole layout until restored.
    #[serde(default)]
    pub maximized: Option<String>,
}

/// A divider between the two sides of a split.
#[derive(Debug, Clone, PartialEq)]
pub struct AreaSplitter {
    /// The way to the split from the root: `false` the first child, `true`
    /// the second.
    pub path: Vec<bool>,
    pub axis: AreaAxis,
    /// The gap between the two sides, where the divider is grabbed.
    pub bar: LayoutBox,
    /// The split's whole rectangle.
    pub span: LayoutBox,
}

/// Where everything goes for one size of the layout.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AreaGeometry {
    pub areas: Vec<(String, LayoutBox)>,
    pub splitters: Vec<AreaSplitter>,
}

impl AreaGeometry {
    pub fn area(&self, id: &str) -> Option<LayoutBox> {
        self.areas
            .iter()
            .find(|(area, _)| area == id)
            .map(|(_, bounds)| *bounds)
    }

    /// The area at `(x, y)`.
    pub fn area_at(&self, x: f32, y: f32) -> Option<&str> {
        self.areas
            .iter()
            .find(|(_, bounds)| bounds.contains(x, y))
            .map(|(id, _)| id.as_str())
    }
}

impl AreaLayoutModel {
    /// One area showing `editor`.
    pub fn single(id: impl Into<String>, editor: impl Into<String>) -> Self {
        let id = id.into();
        Self {
            root: AreaNode::Area { id: id.clone() },
            areas: vec![Area {
                id,
                editor: editor.into(),
                state: None,
                collapsed: false,
            }],
            maximized: None,
        }
    }

    pub fn area(&self, id: &str) -> Option<&Area> {
        self.areas.iter().find(|area| area.id == id)
    }

    pub fn area_mut(&mut self, id: &str) -> Option<&mut Area> {
        self.areas.iter_mut().find(|area| area.id == id)
    }

    /// Collapse or expand `id` to its header bar or collapsed width.
    /// Returns `false` if `id` is missing or already in that state.
    pub fn set_collapsed(&mut self, id: &str, collapsed: bool) -> bool {
        match self.area_mut(id) {
            Some(area) if area.collapsed != collapsed => {
                area.collapsed = collapsed;
                true
            }
            _ => false,
        }
    }

    /// Show `editor` in `id`. The content is the application's to swap.
    pub fn set_editor(&mut self, id: &str, editor: impl Into<String>) -> bool {
        match self.area_mut(id) {
            Some(area) => {
                area.editor = editor.into();
                true
            }
            None => false,
        }
    }

    /// An id no area has yet.
    pub fn fresh_id(&self) -> String {
        (1..)
            .map(|n| format!("area-{n}"))
            .find(|id| self.area(id).is_none())
            .expect("an unused id")
    }

    /// Cut `id` along `axis`; the new area `new` (showing the same editor)
    /// takes the second side, `1 - ratio` of it.
    pub fn split(&mut self, id: &str, axis: AreaAxis, ratio: f32, new: impl Into<String>) -> bool {
        let new = new.into();
        let Some(editor) = self.area(id).map(|area| area.editor.clone()) else {
            return false;
        };
        if self.area(&new).is_some() {
            return false;
        }
        if leaf_depth(&self.root, id).is_none_or(|depth| depth >= crate::MAX_SPLIT_DEPTH) {
            return false;
        }
        let Some(node) = find_leaf(&mut self.root, id) else {
            return false;
        };
        *node = AreaNode::Split {
            axis,
            ratio: ratio.clamp(0.0, 1.0),
            first: Box::new(AreaNode::Area { id: id.to_owned() }),
            second: Box::new(AreaNode::Area { id: new.clone() }),
        };
        self.areas.push(Area {
            id: new,
            editor,
            state: None,
            collapsed: false,
        });
        self.maximized = None;
        true
    }

    /// `keep` and `remove` are the two sides of one split: `keep` takes the
    /// whole of it.
    pub fn can_join(&self, keep: &str, remove: &str) -> bool {
        sibling_split(&self.root, keep, remove)
    }

    /// Join `remove` into `keep` ([`Self::can_join`]).
    pub fn join(&mut self, keep: &str, remove: &str) -> bool {
        if !self.can_join(keep, remove) {
            return false;
        }
        replace_split(&mut self.root, keep, remove);
        self.areas.retain(|area| area.id != remove);
        if self.maximized.as_deref() == Some(remove) {
            self.maximized = None;
        }
        true
    }

    /// Show `id` alone, or everything again when it already is (`None`
    /// restores).
    pub fn toggle_maximized(&mut self, id: Option<&str>) {
        self.maximized = match id {
            Some(id) if self.maximized.as_deref() != Some(id) && self.area(id).is_some() => {
                Some(id.to_owned())
            }
            _ => None,
        };
    }

    /// Set the ratio of the split at `path`.
    pub fn set_ratio(&mut self, path: &[bool], ratio: f32) -> bool {
        let mut node = &mut self.root;
        for second in path {
            match node {
                AreaNode::Split {
                    first, second: s, ..
                } => {
                    node = if *second { s } else { first };
                }
                AreaNode::Area { .. } => return false,
            }
        }
        match node {
            AreaNode::Split { ratio: r, .. } => {
                *r = ratio.clamp(0.0, 1.0);
                true
            }
            AreaNode::Area { .. } => false,
        }
    }

    /// The ids of the leaves, first to last.
    pub fn leaves(&self) -> Vec<&str> {
        let mut out = Vec::new();
        collect_leaves(&self.root, &mut out);
        out
    }

    /// Check the tree and the areas match, ids are unique and the maximized
    /// area exists.
    pub fn validate(&self) -> Result<(), AreaLayoutError> {
        let leaves = self.leaves();
        let mut seen = std::collections::HashSet::new();
        for leaf in &leaves {
            if !seen.insert(*leaf) {
                return Err(AreaLayoutError::DuplicateArea((*leaf).to_owned()));
            }
            if self.area(leaf).is_none() {
                return Err(AreaLayoutError::Unmatched((*leaf).to_owned()));
            }
        }
        let mut areas = std::collections::HashSet::new();
        for area in &self.areas {
            if !areas.insert(area.id.as_str()) {
                return Err(AreaLayoutError::DuplicateArea(area.id.clone()));
            }
            if !seen.contains(area.id.as_str()) {
                return Err(AreaLayoutError::Unmatched(area.id.clone()));
            }
        }
        if let Some(id) = &self.maximized
            && !seen.contains(id.as_str())
        {
            return Err(AreaLayoutError::UnknownMaximized(id.clone()));
        }
        Ok(())
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("an area layout serializes")
    }

    pub fn from_json(json: &str) -> Result<Self, AreaLayoutError> {
        let model: Self =
            serde_json::from_str(json).map_err(|e| AreaLayoutError::Json(e.to_string()))?;
        model.validate()?;
        Ok(model)
    }

    /// Where every area and divider goes in `bounds`, `gap` px between
    /// areas, each side of a split at least `min` px (as far as the split
    /// is large enough). Collapsed areas and all-collapsed subtrees collapse
    /// to the default small-control extent along their split axis.
    pub fn geometry(&self, bounds: LayoutBox, gap: f32, min: f32) -> AreaGeometry {
        let default_collapsed = nana_ui_core::UI_METRICS.small_control_height();
        self.geometry_with_collapsed(bounds, gap, min, default_collapsed, default_collapsed)
    }

    /// Like [`Self::geometry`], with explicit collapsed extents in logical px:
    /// `collapsed_width` for horizontal splits and `collapsed_height` for
    /// vertical splits.
    pub fn geometry_with_collapsed(
        &self,
        bounds: LayoutBox,
        gap: f32,
        min: f32,
        collapsed_width: f32,
        collapsed_height: f32,
    ) -> AreaGeometry {
        let bounds = LayoutBox {
            width: if bounds.width.is_finite() {
                bounds.width.max(0.0)
            } else {
                0.0
            },
            height: if bounds.height.is_finite() {
                bounds.height.max(0.0)
            } else {
                0.0
            },
            ..bounds
        };
        let gap = if gap.is_finite() { gap.max(0.0) } else { 0.0 };
        let min = if min.is_finite() { min.max(0.0) } else { 0.0 };
        let collapsed_width = if collapsed_width.is_finite() {
            collapsed_width.max(0.0)
        } else {
            0.0
        };
        let collapsed_height = if collapsed_height.is_finite() {
            collapsed_height.max(0.0)
        } else {
            0.0
        };
        let mut geometry = AreaGeometry::default();
        if let Some(id) = &self.maximized {
            geometry.areas.push((id.clone(), bounds));
            return geometry;
        }
        place(
            self,
            &self.root,
            bounds,
            gap,
            min,
            collapsed_width,
            collapsed_height,
            None,
            &mut Vec::new(),
            &mut geometry,
        );
        geometry
    }
}

/// `ratio` kept so both sides of a `extent` px split, `gap` between them,
/// are at least `min` px.
pub(crate) fn clamp_ratio(ratio: f32, extent: f32, gap: f32, min: f32) -> f32 {
    let usable = (extent - gap).max(0.0);
    if usable <= 2.0 * min {
        return 0.5;
    }
    let low = min / usable;
    ratio.clamp(low, 1.0 - low)
}

/// Collapsed extent of `node` along `axis` if and only if every leaf in `node`
/// is collapsed; `None` if any leaf is expanded.
pub(crate) fn collapsed_extent(
    model: &AreaLayoutModel,
    node: &AreaNode,
    axis: AreaAxis,
    gap: f32,
    collapsed_width: f32,
    collapsed_height: f32,
) -> Option<f32> {
    match node {
        AreaNode::Area { id } => model
            .area(id)
            .filter(|area| area.collapsed)
            .map(|_| match axis {
                AreaAxis::Horizontal => collapsed_width,
                AreaAxis::Vertical => collapsed_height,
            }),
        AreaNode::Split {
            axis: split_axis,
            first,
            second,
            ..
        } => {
            let e1 = collapsed_extent(model, first, axis, gap, collapsed_width, collapsed_height)?;
            let e2 = collapsed_extent(model, second, axis, gap, collapsed_width, collapsed_height)?;
            Some(if *split_axis == axis {
                e1 + gap + e2
            } else {
                e1.max(e2)
            })
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn place(
    model: &AreaLayoutModel,
    node: &AreaNode,
    bounds: LayoutBox,
    gap: f32,
    min: f32,
    collapsed_width: f32,
    collapsed_height: f32,
    constrained_axis: Option<AreaAxis>,
    path: &mut Vec<bool>,
    out: &mut AreaGeometry,
) {
    match node {
        AreaNode::Area { id } => out.areas.push((id.clone(), bounds)),
        AreaNode::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let extent = match axis {
                AreaAxis::Horizontal => bounds.width,
                AreaAxis::Vertical => bounds.height,
            }
            .max(0.0);
            let bar_extent = gap.min(extent);
            let usable = (extent - bar_extent).max(0.0);
            let c1 = collapsed_extent(model, first, *axis, gap, collapsed_width, collapsed_height);
            let c2 = collapsed_extent(model, second, *axis, gap, collapsed_width, collapsed_height);
            let (a, first_constrained, second_constrained) = match (c1, c2) {
                (Some(e1), None) => {
                    let a = e1.round().clamp(0.0, usable);
                    (a, Some(*axis), None)
                }
                (None, Some(e2)) => {
                    let b = e2.round().clamp(0.0, usable);
                    ((usable - b).max(0.0), None, Some(*axis))
                }
                (Some(e1), Some(e2)) if constrained_axis == Some(*axis) => {
                    let total = e1 + e2;
                    let share = if total > 0.0 { e1 / total } else { 0.5 };
                    let a = (usable * share).round().clamp(0.0, usable);
                    (a, Some(*axis), Some(*axis))
                }
                (Some(_), Some(_)) => {
                    let clamped = clamp_ratio(*ratio, extent, bar_extent, min);
                    let a = (usable * clamped).round().clamp(0.0, usable);
                    (a, constrained_axis, constrained_axis)
                }
                (None, None) => {
                    let clamped = clamp_ratio(*ratio, extent, bar_extent, min);
                    let a = (usable * clamped).round().clamp(0.0, usable);
                    (a, None, None)
                }
            };
            let b = (usable - a).max(0.0);
            let (one, bar, two) = match axis {
                AreaAxis::Horizontal => (
                    LayoutBox { width: a, ..bounds },
                    LayoutBox {
                        x: bounds.x + a,
                        width: bar_extent,
                        ..bounds
                    },
                    LayoutBox {
                        x: bounds.x + a + bar_extent,
                        width: b,
                        ..bounds
                    },
                ),
                AreaAxis::Vertical => (
                    LayoutBox {
                        height: a,
                        ..bounds
                    },
                    LayoutBox {
                        y: bounds.y + a,
                        height: bar_extent,
                        ..bounds
                    },
                    LayoutBox {
                        y: bounds.y + a + bar_extent,
                        height: b,
                        ..bounds
                    },
                ),
            };
            out.splitters.push(AreaSplitter {
                path: path.clone(),
                axis: *axis,
                bar,
                span: bounds,
            });
            path.push(false);
            place(
                model,
                first,
                one,
                gap,
                min,
                collapsed_width,
                collapsed_height,
                first_constrained,
                path,
                out,
            );
            path.pop();
            path.push(true);
            place(
                model,
                second,
                two,
                gap,
                min,
                collapsed_width,
                collapsed_height,
                second_constrained,
                path,
                out,
            );
            path.pop();
        }
    }
}

fn find_leaf<'a>(node: &'a mut AreaNode, id: &str) -> Option<&'a mut AreaNode> {
    match node {
        AreaNode::Area { id: leaf } if leaf == id => Some(node),
        AreaNode::Area { .. } => None,
        AreaNode::Split { first, second, .. } => {
            if let Some(found) = find_leaf(first, id) {
                return Some(found);
            }
            find_leaf(second, id)
        }
    }
}

impl AreaLayoutModel {
    /// Splits on the deepest path from the root to an area, counted without
    /// recursing; see [`crate::MAX_SPLIT_DEPTH`].
    pub fn split_depth(&self) -> usize {
        let mut deepest = 0;
        let mut open = vec![(&self.root, 0)];
        while let Some((node, depth)) = open.pop() {
            deepest = deepest.max(depth);
            if let AreaNode::Split { first, second, .. } = node {
                open.push((first, depth + 1));
                open.push((second, depth + 1));
            }
        }
        deepest
    }

    /// Replaces each split [`crate::MAX_SPLIT_DEPTH`] deep with its first
    /// area, and drops the areas under the rest of it (and the maximized one,
    /// if it was among them): no walk the framework makes goes deeper.
    /// Whether anything was folded. Walked and taken apart without recursing,
    /// so a tree of any depth folds on any stack.
    pub fn fold_past_split_depth(&mut self) -> bool {
        if self.split_depth() <= crate::MAX_SPLIT_DEPTH {
            return false;
        }
        let mut dropped = Vec::new();
        let mut open = vec![(&mut self.root, 0)];
        while let Some((node, depth)) = open.pop() {
            match node {
                AreaNode::Split { .. } if depth == crate::MAX_SPLIT_DEPTH => {
                    let deep = std::mem::replace(node, AreaNode::Area { id: String::new() });
                    *node = first_area(deep, &mut dropped);
                }
                AreaNode::Split { first, second, .. } => {
                    open.push((first.as_mut(), depth + 1));
                    open.push((second.as_mut(), depth + 1));
                }
                AreaNode::Area { .. } => {}
            }
        }
        self.areas.retain(|area| !dropped.contains(&area.id));
        if self
            .maximized
            .as_ref()
            .is_some_and(|id| dropped.contains(id))
        {
            self.maximized = None;
        }
        true
    }
}

/// The first area of `node`, the ids of the others pushed onto `dropped`;
/// taken apart by value so no split drops into another.
fn first_area(node: AreaNode, dropped: &mut Vec<String>) -> AreaNode {
    let mut first = None;
    let mut pending = vec![node];
    while let Some(node) = pending.pop() {
        match node {
            AreaNode::Area { id } if first.is_none() => first = Some(AreaNode::Area { id }),
            AreaNode::Area { id } => dropped.push(id),
            AreaNode::Split { first, second, .. } => {
                pending.push(*second);
                pending.push(*first);
            }
        }
    }
    first.expect("a split holds an area")
}

/// Splits above the area `id`, counted without recursing.
fn leaf_depth(root: &AreaNode, id: &str) -> Option<usize> {
    let mut open = vec![(root, 0)];
    while let Some((node, depth)) = open.pop() {
        match node {
            AreaNode::Area { id: leaf } if leaf == id => return Some(depth),
            AreaNode::Area { .. } => {}
            AreaNode::Split { first, second, .. } => {
                open.push((first, depth + 1));
                open.push((second, depth + 1));
            }
        }
    }
    None
}

fn is_leaf(node: &AreaNode, id: &str) -> bool {
    matches!(node, AreaNode::Area { id: leaf } if leaf == id)
}

fn sibling_split(node: &AreaNode, a: &str, b: &str) -> bool {
    match node {
        AreaNode::Area { .. } => false,
        AreaNode::Split { first, second, .. } => {
            (is_leaf(first, a) && is_leaf(second, b))
                || (is_leaf(first, b) && is_leaf(second, a))
                || sibling_split(first, a, b)
                || sibling_split(second, a, b)
        }
    }
}

fn replace_split(node: &mut AreaNode, keep: &str, remove: &str) -> bool {
    let AreaNode::Split { first, second, .. } = node else {
        return false;
    };
    if (is_leaf(first, keep) && is_leaf(second, remove))
        || (is_leaf(first, remove) && is_leaf(second, keep))
    {
        *node = AreaNode::Area {
            id: keep.to_owned(),
        };
        return true;
    }
    replace_split(first, keep, remove) || replace_split(second, keep, remove)
}

fn collect_leaves<'a>(node: &'a AreaNode, out: &mut Vec<&'a str>) {
    match node {
        AreaNode::Area { id } => out.push(id),
        AreaNode::Split { first, second, .. } => {
            collect_leaves(first, out);
            collect_leaves(second, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn four() -> AreaLayoutModel {
        let mut model = AreaLayoutModel::single("outliner", "outliner");
        assert!(model.split("outliner", AreaAxis::Horizontal, 0.2, "viewport"));
        model.set_editor("viewport", "viewport");
        assert!(model.split("viewport", AreaAxis::Horizontal, 0.75, "params"));
        model.set_editor("params", "parameters");
        assert!(model.split("params", AreaAxis::Vertical, 0.5, "props"));
        model.set_editor("props", "properties");
        model
    }

    #[test]
    fn a_split_past_the_split_depth_is_refused() {
        let mut model = AreaLayoutModel::single("a0", "editor");
        let mut last = String::from("a0");
        for n in 1..=crate::MAX_SPLIT_DEPTH {
            let next = format!("a{n}");
            assert!(model.split(&last, AreaAxis::Horizontal, 0.5, next.as_str()));
            last = next;
        }
        assert!(!model.split(&last, AreaAxis::Horizontal, 0.5, "past"));
        assert!(model.area("past").is_none());
        // A shallower area still splits.
        assert!(model.split("a0", AreaAxis::Vertical, 0.5, "beside"));
    }

    #[test]
    fn splits_place_areas_side_by_side_with_gaps() {
        let model = four();
        assert_eq!(model.leaves(), ["outliner", "viewport", "params", "props"]);
        let geometry = model.geometry(
            LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 1002.0,
                height: 602.0,
            },
            2.0,
            40.0,
        );
        let outliner = geometry.area("outliner").unwrap();
        assert_eq!(
            (outliner.x, outliner.width, outliner.height),
            (0.0, 200.0, 602.0)
        );
        let viewport = geometry.area("viewport").unwrap();
        // 0.75 of the 798 px left beside the outliner's divider
        assert_eq!((viewport.x, viewport.width), (202.0, 599.0));
        let params = geometry.area("params").unwrap();
        let props = geometry.area("props").unwrap();
        assert_eq!(
            (params.x, params.width, params.height),
            (803.0, 199.0, 300.0)
        );
        assert_eq!((props.y, props.height), (302.0, 300.0));
        assert_eq!(geometry.splitters.len(), 3);
        assert_eq!(geometry.splitters[0].bar.x, 200.0);
        assert_eq!(geometry.area_at(900.0, 400.0), Some("props"));
    }

    #[test]
    fn a_ratio_keeps_both_sides_at_least_the_minimum() {
        assert_eq!(clamp_ratio(0.01, 402.0, 2.0, 40.0), 0.1);
        assert_eq!(clamp_ratio(0.99, 402.0, 2.0, 40.0), 0.9);
        assert_eq!(clamp_ratio(0.3, 60.0, 2.0, 40.0), 0.5, "too small for both");
    }

    #[test]
    fn join_takes_a_sibling_only() {
        let mut model = four();
        assert!(!model.can_join("outliner", "props"), "not one split");
        assert!(model.can_join("props", "params"));
        assert!(model.join("props", "params"));
        assert_eq!(model.leaves(), ["outliner", "viewport", "props"]);
        assert!(model.area("params").is_none());
        assert!(model.validate().is_ok());
    }

    #[test]
    fn maximize_shows_one_area_and_restores() {
        let mut model = four();
        model.toggle_maximized(Some("viewport"));
        let bounds = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 800.0,
            height: 600.0,
        };
        let geometry = model.geometry(bounds, 2.0, 40.0);
        assert_eq!(geometry.areas, [("viewport".to_owned(), bounds)]);
        assert!(geometry.splitters.is_empty());
        model.toggle_maximized(Some("viewport"));
        assert_eq!(model.maximized, None);
    }

    #[test]
    fn layouts_round_trip_through_json_and_bad_ones_are_refused() {
        let mut model = four();
        model.area_mut("viewport").unwrap().state = Some("camera-1".into());
        model.toggle_maximized(Some("props"));
        let back = AreaLayoutModel::from_json(&model.to_json()).unwrap();
        assert_eq!(back, model);
        let mut broken = model.clone();
        broken.areas.pop();
        assert!(matches!(
            AreaLayoutModel::from_json(&broken.to_json()),
            Err(AreaLayoutError::Unmatched(_))
        ));
        assert_eq!(model.fresh_id(), "area-1");
    }

    #[test]
    fn set_collapsed_reports_only_real_state_changes() {
        let mut model = four();
        assert!(!model.set_collapsed("missing", true));
        assert!(!model.set_collapsed("outliner", false));
        assert!(model.set_collapsed("outliner", true));
        assert!(model.area("outliner").unwrap().collapsed);
        assert!(!model.set_collapsed("outliner", true));
        assert!(model.set_collapsed("outliner", false));
        assert!(!model.area("outliner").unwrap().collapsed);
    }

    #[test]
    fn vertical_and_horizontal_collapse_give_remaining_extent_and_preserve_ratio() {
        let bounds = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 802.0,
            height: 602.0,
        };
        // Vertical collapse (first leaf, then second leaf)
        let mut vert = AreaLayoutModel::single("top", "editor_a");
        assert!(vert.split("top", AreaAxis::Vertical, 0.3, "bottom"));
        let original_ratio = match &vert.root {
            AreaNode::Split { ratio, .. } => *ratio,
            _ => panic!("expected split"),
        };
        let baseline = vert.geometry_with_collapsed(bounds, 2.0, 40.0, 32.0, 28.0);
        assert_eq!(baseline.area("top").unwrap().height, 180.0);
        assert_eq!(baseline.area("bottom").unwrap().height, 420.0);

        assert!(vert.set_collapsed("top", true));
        let collapsed_top = vert.geometry_with_collapsed(bounds, 2.0, 40.0, 32.0, 28.0);
        assert_eq!(collapsed_top.area("top").unwrap().height, 28.0);
        assert_eq!(collapsed_top.area("bottom").unwrap().y, 30.0);
        assert_eq!(collapsed_top.area("bottom").unwrap().height, 572.0);
        assert_eq!(
            match &vert.root {
                AreaNode::Split { ratio, .. } => *ratio,
                _ => panic!("expected split"),
            },
            original_ratio
        );

        assert!(vert.set_collapsed("top", false));
        assert!(vert.set_collapsed("bottom", true));
        let collapsed_bottom = vert.geometry_with_collapsed(bounds, 2.0, 40.0, 32.0, 28.0);
        assert_eq!(collapsed_bottom.area("top").unwrap().height, 572.0);
        assert_eq!(collapsed_bottom.area("bottom").unwrap().y, 574.0);
        assert_eq!(collapsed_bottom.area("bottom").unwrap().height, 28.0);

        assert!(vert.set_collapsed("bottom", false));
        let restored = vert.geometry_with_collapsed(bounds, 2.0, 40.0, 32.0, 28.0);
        assert_eq!(restored.area("top"), baseline.area("top"));
        assert_eq!(restored.area("bottom"), baseline.area("bottom"));

        // Horizontal collapse uses collapsed_width
        let mut horiz = AreaLayoutModel::single("left", "editor_a");
        assert!(horiz.split("left", AreaAxis::Horizontal, 0.25, "right"));
        assert!(horiz.set_collapsed("left", true));
        let collapsed_left = horiz.geometry_with_collapsed(bounds, 2.0, 40.0, 36.0, 28.0);
        assert_eq!(collapsed_left.area("left").unwrap().width, 36.0);
        assert_eq!(collapsed_left.area("right").unwrap().x, 38.0);
        assert_eq!(collapsed_left.area("right").unwrap().width, 764.0);

        // Default geometry() defaults collapsed extent to small_control_height (28.0)
        let default_collapsed = horiz.geometry(bounds, 2.0, 40.0);
        assert_eq!(
            default_collapsed.area("left").unwrap().width,
            nana_ui_core::UI_METRICS.small_control_height()
        );
    }

    #[test]
    fn recursive_subtree_collapse_propagates_upward_across_axes() {
        // Outer Horizontal: [Vertical(outliner, Vertical(layers, inspector)) | viewport]
        let mut model = AreaLayoutModel::single("outliner", "outliner");
        assert!(model.split("outliner", AreaAxis::Horizontal, 0.2, "viewport"));
        assert!(model.split("outliner", AreaAxis::Vertical, 0.5, "layers"));
        assert!(model.split("layers", AreaAxis::Vertical, 0.5, "inspector"));

        let bounds = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 1002.0,
            height: 602.0,
        };
        let expanded = model.geometry_with_collapsed(bounds, 2.0, 40.0, 28.0, 28.0);
        assert_eq!(expanded.area("outliner").unwrap().width, 200.0);
        assert_eq!(expanded.area("viewport").unwrap().width, 800.0);

        // Collapsing only outliner + layers leaves inspector expanded: outer Horizontal keeps 200px
        assert!(model.set_collapsed("outliner", true));
        assert!(model.set_collapsed("layers", true));
        let partial = model.geometry_with_collapsed(bounds, 2.0, 40.0, 28.0, 28.0);
        assert_eq!(partial.area("outliner").unwrap().width, 200.0);
        assert_eq!(partial.area("outliner").unwrap().height, 28.0);
        assert_eq!(partial.area("layers").unwrap().height, 28.0);
        assert_eq!(partial.area("inspector").unwrap().height, 542.0);
        assert_eq!(partial.area("viewport").unwrap().width, 800.0);

        // Collapsing inspector too means every leaf in the left column is collapsed:
        // subtree propagates collapsed state upward to the outer Horizontal split!
        assert!(model.set_collapsed("inspector", true));
        let all_left = model.geometry_with_collapsed(bounds, 2.0, 40.0, 28.0, 28.0);
        assert_eq!(all_left.area("outliner").unwrap().width, 28.0);
        assert_eq!(all_left.area("layers").unwrap().width, 28.0);
        assert_eq!(all_left.area("inspector").unwrap().width, 28.0);
        assert_eq!(all_left.area("viewport").unwrap().x, 30.0);
        assert_eq!(all_left.area("viewport").unwrap().width, 972.0);

        // Same-axis nested subtree: Vertical(Vertical(outliner, layers), inspector)
        let mut same_axis = AreaLayoutModel::single("outliner", "outliner");
        assert!(same_axis.split("outliner", AreaAxis::Vertical, 0.5, "inspector"));
        assert!(same_axis.split("outliner", AreaAxis::Vertical, 0.25, "layers"));
        assert!(same_axis.set_collapsed("outliner", true));
        assert!(same_axis.set_collapsed("layers", true));
        let stacked = same_axis.geometry_with_collapsed(bounds, 2.0, 10.0, 28.0, 28.0);
        assert_eq!(stacked.area("outliner").unwrap().height, 28.0);
        assert_eq!(stacked.area("layers").unwrap().height, 28.0);
        assert_eq!(stacked.area("inspector").unwrap().y, 60.0);
        assert_eq!(stacked.area("inspector").unwrap().height, 542.0);

        // Expanding one leaf restores exact outer width
        assert!(model.set_collapsed("inspector", false));
        let restored = model.geometry_with_collapsed(bounds, 2.0, 40.0, 28.0, 28.0);
        assert_eq!(restored.area("outliner").unwrap().width, 200.0);
        assert_eq!(restored.area("viewport").unwrap().width, 800.0);
    }

    #[test]
    fn all_collapsed_and_tiny_bounds_never_produce_negative_sizes() {
        let mut model = four();
        for id in ["outliner", "viewport", "params", "props"] {
            assert!(model.set_collapsed(id, true));
        }
        for bounds in [
            LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 800.0,
                height: 600.0,
            },
            LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
            LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 0.0,
            },
            LayoutBox {
                x: 0.0,
                y: 0.0,
                width: -5.0,
                height: -10.0,
            },
        ] {
            let g = model.geometry_with_collapsed(bounds, 2.0, 40.0, 28.0, 28.0);
            assert_eq!(g.areas.len(), 4);
            for (id, rect) in &g.areas {
                assert!(rect.width >= 0.0, "{id} negative width: {rect:?}");
                assert!(rect.height >= 0.0, "{id} negative height: {rect:?}");
            }
            for splitter in &g.splitters {
                assert!(splitter.bar.width >= 0.0);
                assert!(splitter.bar.height >= 0.0);
            }
        }
    }

    #[test]
    fn area_json_without_collapsed_field_defaults_to_expanded_and_round_trips() {
        let legacy_json = r#"{
            "root": {
                "kind": "split",
                "axis": "horizontal",
                "ratio": 0.25,
                "first": { "kind": "area", "id": "left" },
                "second": { "kind": "area", "id": "right" }
            },
            "areas": [
                { "id": "left", "editor": "outliner", "state": null },
                { "id": "right", "editor": "viewport" }
            ],
            "maximized": null
        }"#;
        let mut model = AreaLayoutModel::from_json(legacy_json).unwrap();
        assert!(!model.area("left").unwrap().collapsed);
        assert!(!model.area("right").unwrap().collapsed);
        assert!(model.set_collapsed("left", true));
        let round_trip = AreaLayoutModel::from_json(&model.to_json()).unwrap();
        assert!(round_trip.area("left").unwrap().collapsed);
        assert!(!round_trip.area("right").unwrap().collapsed);
    }
}
