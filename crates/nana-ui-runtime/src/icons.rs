//! Built-in Tabler icon constants and name parsing for NanaUI surfaces.

use nana_ui_core::icon::Icon;

/// Namespace for built-in framework [`Icon`] constants.
pub struct Icons;

/// Parse a stable shell/status icon name (`search`, `settings`, …).
///
/// Catalog icons (`puzzle`, `palette`, `atom`, …) are typed constants and
/// return `None` here so a name table cannot keep unused geometry live.
pub fn parse_name(raw: &str) -> Option<Icon> {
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
        "about" | "info" | "circle-info" | "info-circle" => Icons::About,
        "add" | "plus" => Icons::Add,
        "alert-triangle" | "warning" => Icons::AlertTriangle,
        "appearance" | "sun" => Icons::Appearance,
        "arrow-left" | "arrowleft" | "back" => Icons::ArrowLeft,
        "arrow-right" | "arrowright" => Icons::ArrowRight,
        "arrow-up" | "arrowup" => Icons::ArrowUp,
        "bot" | "robot" => Icons::Bot,
        "chevron-right" => Icons::ChevronRight,
        "chevron-up" => Icons::ChevronUp,
        "chevron-down" => Icons::ChevronDown,
        "chart" | "line-chart" | "linechart" | "chart-line" => Icons::Chart,
        "circle-x" => Icons::CircleX,
        "close" | "x" | "x-mark" | "danger" => Icons::Close,
        "eye" | "visibility" => Icons::Eye,
        "file" | "document" => Icons::File,
        "folder" | "directory" => Icons::Folder,
        "git-branch" | "gitbranch" | "branch" => Icons::GitBranch,
        "maximize" | "square" => Icons::Maximize,
        "message-square-plus" | "messagesquareplus" | "square-plus" => Icons::MessageSquarePlus,
        "minimize" | "minus" => Icons::Minimize,
        "moon" | "dark" => Icons::Moon,
        "more" | "ellipsis" | "dots" => Icons::More,
        "nodes" | "graph" | "network" => Icons::Nodes,
        "paperclip" | "attachment" | "paper-clip" => Icons::Paperclip,
        "restore" => Icons::Restore,
        "search" | "magnifier" | "magnifying-glass" => Icons::Search,
        "settings" | "gear" | "cog" => Icons::Settings,
        "shield-check" | "shieldcheck" | "shield" | "circle-check" | "success" => {
            Icons::ShieldCheck
        }
        "sidebar" | "panel-left" | "layout-panel-left" | "panel-left-open" | "panelleftopen"
        | "panel-left-close" | "panelleftclose" => Icons::Sidebar,
        "sparkles" | "sparkle" => Icons::Sparkles,
        "workspace" | "layout-dashboard" => Icons::Workspace,
        _ => return None,
    })
}

impl Icons {
    /// Parse a stable shell/status icon name (`search`, `settings`, …).
    pub fn parse_name(raw: &str) -> Option<Icon> {
        parse_name(raw)
    }
}

#[cfg(test)]
mod tests {
    use super::{Icons, parse_name};

    #[test]
    fn parse_name_accepts_shell_aliases() {
        assert_eq!(parse_name("search"), Some(Icons::Search));
        assert_eq!(parse_name("icon-settings"), Some(Icons::Settings));
        assert_eq!(parse_name("nana-close"), Some(Icons::Close));
        assert_eq!(parse_name("plus"), Some(Icons::Add));
        assert_eq!(parse_name("lucide-search-icon"), Some(Icons::Search));
        assert_eq!(parse_name("tabler-search"), Some(Icons::Search));
        assert_eq!(parse_name("icon-tabler-settings"), Some(Icons::Settings));
        assert_eq!(parse_name("lucide-folder"), Some(Icons::Folder));
        assert_eq!(parse_name("lucide-panel-left-open"), Some(Icons::Sidebar));
        assert_eq!(
            parse_name("lucide-chevron-right"),
            Some(Icons::ChevronRight)
        );
        assert_eq!(parse_name("chevron-right"), Some(Icons::ChevronRight));
        assert_eq!(parse_name("arrow-right"), Some(Icons::ArrowRight));
        assert_eq!(parse_name("chevron-down"), Some(Icons::ChevronDown));
        assert_eq!(parse_name("lucide-chevron-down"), Some(Icons::ChevronDown));
        assert_eq!(parse_name("lucide-minus"), Some(Icons::Minimize));
        assert_eq!(parse_name("lucide-square"), Some(Icons::Maximize));
        assert_eq!(parse_name("lucide-arrow-up"), Some(Icons::ArrowUp));
        assert_eq!(parse_name("lucide-bot"), Some(Icons::Bot));
        assert_eq!(parse_name("lucide-git-branch"), Some(Icons::GitBranch));
        assert_eq!(
            parse_name("lucide-message-square-plus"),
            Some(Icons::MessageSquarePlus)
        );
        assert_eq!(parse_name("lucide-paperclip"), Some(Icons::Paperclip));
        assert_eq!(parse_name("lucide-shield-check"), Some(Icons::ShieldCheck));
        assert_eq!(parse_name("lucide-sparkles"), Some(Icons::Sparkles));
        assert_eq!(parse_name("sun"), Some(Icons::Appearance));
        assert_eq!(parse_name("more"), Some(Icons::More));
        assert_eq!(parse_name("ellipsis"), Some(Icons::More));
        assert_eq!(Icons::Sun, Icons::Appearance);
    }

    #[test]
    fn parse_name_rejects_an_unknown_token() {
        assert_eq!(parse_name("not-an-icon"), None);
    }

    #[test]
    fn shell_icons_have_geometry() {
        for icon in [
            Icons::About,
            Icons::Add,
            Icons::Appearance,
            Icons::ArrowLeft,
            Icons::ArrowRight,
            Icons::ArrowUp,
            Icons::Bot,
            Icons::ChevronDown,
            Icons::ChevronRight,
            Icons::ChevronUp,
            Icons::Chart,
            Icons::Close,
            Icons::ColorPicker,
            Icons::Eye,
            Icons::File,
            Icons::Folder,
            Icons::GitBranch,
            Icons::Maximize,
            Icons::MessageSquarePlus,
            Icons::Minimize,
            Icons::Moon,
            Icons::More,
            Icons::Nodes,
            Icons::Paperclip,
            Icons::Restore,
            Icons::Search,
            Icons::Settings,
            Icons::ShieldCheck,
            Icons::Sidebar,
            Icons::Sparkles,
            Icons::Workspace,
        ] {
            assert!(!icon.shapes().is_empty(), "{icon:?}");
            assert!(!icon.svg().is_empty(), "{icon:?}");
        }
    }
}
