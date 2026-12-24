//! Compact line icons used by NanaUI navigation surfaces.
//!
//! [`Icon`] is a `Copy` identity that holds a pointer to static Tabler geometry.
//! Unused catalog constants live in `nana-ui-runtime` (`Icons`) and are not
//! referenced by a central match table, so fat LTO can drop them.
//! [`Icon::parse_name`] delegates to a runtime-registered table when installed,
//! falling back to a tiny 4-glyph core set (`info-circle`, `circle-check`,
//! `alert-triangle`, `x` plus toast/shell aliases) for pre-runtime themes and
//! `nana-ui-core` unit tests.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::OnceLock;

/// Backend-neutral 24×24 stroke geometry. Tests and hit-testing use these shapes;
/// painters rasterize [`IconData::svg`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IconGeometry {
    pub shapes: &'static [IconShape],
}

/// One element of an icon, on its 24 × 24 grid. The painter draws these:
/// every shape is an outline two units wide with round caps and joins,
/// except where it says it is filled.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum IconShape {
    /// An outline along the path.
    Path(&'static [IconPathCommand]),
    /// The area the path encloses (non-zero), with no outline of its own.
    /// An element that is both filled and outlined is this and a
    /// [`Self::Path`] over the same commands.
    Fill(&'static [IconPathCommand]),
    Circle {
        center: [f32; 2],
        radius: f32,
    },
    Rect {
        origin: [f32; 2],
        size: [f32; 2],
        filled: bool,
    },
    RoundedRect {
        origin: [f32; 2],
        size: [f32; 2],
        radius: f32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum IconPathCommand {
    MoveTo([f32; 2]),
    LineTo([f32; 2]),
    CubicTo {
        control_a: [f32; 2],
        control_b: [f32; 2],
        to: [f32; 2],
    },
    Close,
}

#[derive(Debug)]
pub struct IconData {
    pub name: &'static str,
    pub shapes: &'static [IconShape],
    pub svg: &'static str,
}

/// Semantic icon identity. Compare by geometry pointer, not by display name.
#[derive(Clone, Copy)]
pub struct Icon(pub(crate) &'static IconData);

static ICON_NAME_RESOLVER: OnceLock<fn(&str) -> Option<Icon>> = OnceLock::new();

/// Register the full runtime icon-name table used by [`Icon::parse_name`].
///
/// Called automatically by `nana-ui-runtime` when constructing an `AppContext`.
pub fn register_icon_name_resolver(resolver: fn(&str) -> Option<Icon>) {
    let _ = ICON_NAME_RESOLVER.set(resolver);
}

static CORE_INFO_SHAPES: &[IconShape] = &[IconShape::Circle {
    center: [12.0, 12.0],
    radius: 9.0,
}];
static CORE_INFO_DATA: IconData = IconData {
    name: "info-circle",
    shapes: CORE_INFO_SHAPES,
    svg: r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="9"/></svg>"#,
};

static CORE_CHECK_PATH: &[IconPathCommand] = &[
    IconPathCommand::MoveTo([9.0, 12.0]),
    IconPathCommand::LineTo([11.0, 14.0]),
    IconPathCommand::LineTo([15.0, 10.0]),
];
static CORE_CHECK_SHAPES: &[IconShape] = &[
    IconShape::Circle {
        center: [12.0, 12.0],
        radius: 9.0,
    },
    IconShape::Path(CORE_CHECK_PATH),
];
static CORE_CHECK_DATA: IconData = IconData {
    name: "circle-check",
    shapes: CORE_CHECK_SHAPES,
    svg: r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="9"/><path d="M9 12l2 2 4-4"/></svg>"#,
};

static CORE_WARN_PATH: &[IconPathCommand] = &[
    IconPathCommand::MoveTo([12.0, 4.0]),
    IconPathCommand::LineTo([21.0, 19.0]),
    IconPathCommand::LineTo([3.0, 19.0]),
    IconPathCommand::Close,
];
static CORE_WARN_SHAPES: &[IconShape] = &[IconShape::Path(CORE_WARN_PATH)];
static CORE_WARN_DATA: IconData = IconData {
    name: "alert-triangle",
    shapes: CORE_WARN_SHAPES,
    svg: r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M12 4L21 19H3Z"/></svg>"#,
};

static CORE_X_A: &[IconPathCommand] = &[
    IconPathCommand::MoveTo([18.0, 6.0]),
    IconPathCommand::LineTo([6.0, 18.0]),
];
static CORE_X_B: &[IconPathCommand] = &[
    IconPathCommand::MoveTo([6.0, 6.0]),
    IconPathCommand::LineTo([18.0, 18.0]),
];
static CORE_X_SHAPES: &[IconShape] = &[IconShape::Path(CORE_X_A), IconShape::Path(CORE_X_B)];
static CORE_X_DATA: IconData = IconData {
    name: "x",
    shapes: CORE_X_SHAPES,
    svg: r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M18 6L6 18M6 6l12 12"/></svg>"#,
};

impl Icon {
    pub fn name(self) -> &'static str {
        self.0.name
    }

    pub fn shapes(self) -> &'static [IconShape] {
        self.0.shapes
    }

    pub fn geometry(self) -> IconGeometry {
        IconGeometry {
            shapes: self.0.shapes,
        }
    }

    /// The Tabler 24×24 source the shapes were generated from. Painters draw
    /// [`Self::shapes`]; a host icon with no shapes is drawn from this, by an
    /// application that reads SVG.
    pub fn svg(self) -> &'static str {
        self.0.svg
    }

    pub fn as_ptr(self) -> *const IconData {
        self.0
    }

    /// Extension point for host-owned product icons: wrap host static geometry
    /// without extending the framework catalog. Prefer catalog constants for
    /// generic chrome shared across surfaces.
    pub const fn from_data(data: &'static IconData) -> Self {
        Self(data)
    }

    /// Parse a stable icon name (`info-circle`, `search`, …).
    ///
    /// Delegates to the runtime-registered catalog resolver when available;
    /// otherwise resolves the 4 core status/dismiss glyphs (`info-circle`,
    /// `circle-check`, `alert-triangle`, `x` plus existing aliases).
    pub fn parse_name(raw: &str) -> Option<Self> {
        if let Some(resolver) = ICON_NAME_RESOLVER.get()
            && let Some(icon) = resolver(raw)
        {
            return Some(icon);
        }
        let s = raw.trim().to_ascii_lowercase();
        let s = s
            .strip_prefix("icon-")
            .or_else(|| s.strip_prefix("nana-"))
            .unwrap_or(s.as_str());
        let s = s
            .strip_prefix("lucide-")
            .or_else(|| s.strip_prefix("tabler-"))
            .or_else(|| s.strip_prefix("icon:"))
            .unwrap_or(s);
        let s = s.strip_suffix("-icon").unwrap_or(s);
        Some(match s {
            "about" | "info" | "circle-info" | "info-circle" => Self::from_data(&CORE_INFO_DATA),
            "circle-check" | "shield-check" | "shieldcheck" | "shield" | "success" => {
                Self::from_data(&CORE_CHECK_DATA)
            }
            "alert-triangle" | "warning" | "eye" | "visibility" => Self::from_data(&CORE_WARN_DATA),
            "close" | "x" | "x-mark" | "danger" => Self::from_data(&CORE_X_DATA),
            _ => return None,
        })
    }
}

impl PartialEq for Icon {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.0, other.0)
    }
}

impl Eq for Icon {}

impl Hash for Icon {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_ptr().hash(state);
    }
}

impl fmt::Debug for Icon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Icon").field(&self.0.name).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::{Icon, IconData, IconShape};

    #[test]
    fn parse_name_accepts_core_fallback_aliases() {
        assert_eq!(
            Icon::parse_name("info-circle").map(Icon::name),
            Some("info-circle")
        );
        assert_eq!(Icon::parse_name("about"), Icon::parse_name("info"));
        assert_eq!(
            Icon::parse_name("circle-check").map(Icon::name),
            Some("circle-check")
        );
        assert_eq!(
            Icon::parse_name("lucide-shield-check"),
            Icon::parse_name("success")
        );
        assert_eq!(
            Icon::parse_name("alert-triangle").map(Icon::name),
            Some("alert-triangle")
        );
        assert_eq!(Icon::parse_name("warning"), Icon::parse_name("eye"));
        assert_eq!(Icon::parse_name("x").map(Icon::name), Some("x"));
        assert_eq!(Icon::parse_name("nana-close"), Icon::parse_name("danger"));
    }

    #[test]
    fn parse_name_rejects_an_unknown_token() {
        assert_eq!(Icon::parse_name("not-an-icon"), None);
    }

    #[test]
    fn from_data_wraps_host_geometry() {
        static HOST_SHAPES: &[IconShape] = &[IconShape::Circle {
            center: [12.0, 12.0],
            radius: 6.0,
        }];
        static HOST: IconData = IconData {
            name: "host-dot",
            shapes: HOST_SHAPES,
            svg: r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="12" cy="12" r="6" /></svg>"#,
        };
        let icon = Icon::from_data(&HOST);
        assert_eq!(icon.name(), "host-dot");
        assert_eq!(icon.shapes().len(), 1);
        assert_eq!(icon, Icon::from_data(&HOST));
        assert_ne!(Some(icon), Icon::parse_name("x"));
    }
}
