/// Call `$callback!` with the field types whose values are words (`kind="ghost"`,
/// `placement="follow-cursor"`), and every variant of each:
///
/// ```text
/// crate_name::EnumType { Variant, … }
/// ```
///
/// A script writes a variant as its name in lower case with dashes. The script
/// layer expands this into the conversion, whose match a new variant breaks,
/// and into the type declarations of `controls.d.ts`.
#[macro_export]
macro_rules! for_each_word_type {
    ($callback:path) => {
        $callback! {
            nana_ui_core::ButtonKind { Ghost, Subtle, Selected, Primary, Warning, Danger, Text, Menu }
            nana_ui_core::CardKind { Surface, Outlined, Raised, Flat, Selected }
            nana_ui_core::ContentFit { Fill, Contain, Cover, None, ScaleDown }
            nana_ui_core::ControlSize { Small, Medium, Large }
            nana_ui_core::DrawerSide { Left, Right, Bottom }
            nana_ui_core::MotionRole {
                HoverColor, OverlayFade, MenuOpacity, MenuPop, SidebarCollapse, SkeletonPulse,
                SpinnerRotation, LoadingSpin, Attention
            }
            nana_ui_core::OverlayMount { NearestModal, TopLayer, Inline }
            nana_ui_core::ScrollbarVisibility { AutoHide, Always, Hidden }
            nana_ui_core::StatusTone { Neutral, Info, Success, Warning, Danger }
            nana_ui_core::TooltipPlacement { FollowCursor, Top, Right, Bottom, Left }
            nana_ui_core::ValidationIntent { Warning, Danger }
            nana_ui_runtime::AccessibilityRole {
                Document, Text, Button, TextInput, Checkbox, Switch, Slider, ComboBox,
                ProgressIndicator, List, ListItem, ListBox, ListBoxOption, Tree, TreeItem, Table,
                Row, Cell, ColumnHeader, TabList, Tab, RadioGroup, Radio, Separator, Dialog,
                AlertDialog, Menu, MenuItem, Tooltip, Status, Toolbar, Image, Main, Navigation,
                Banner, ContentInfo, Complementary, Region, Group, Search, Form, Generic
            }
            nana_ui_runtime::GpuViewMode { Inline, Standalone }
            nana_ui_runtime::ListItemRole { ListItem, Button, ToggleButton }
            nana_ui_runtime::RowToolsRest { Yield, Reserve }
            nana_ui_runtime::ScrollAxes { Horizontal, Vertical, Both }
            nana_ui_runtime::SelectionOrientation { Horizontal, Vertical }
            nana_ui_runtime::ToolGroupMode { Actions, Exclusive, Toggles }
            nana_ui_shell::HintPlacement { Below, Help }
            nana_ui_shell::PanelEdge { Left, Right }
            nana_ui_shell::SidebarRowState { Idle, Active, AncestorActive, Disabled }
            nana_ui_shell::SidebarRowTone { Default, Warning, Error }
            nana_ui_widgets::BreadcrumbTone { Parent, Current }
            nana_ui_widgets::MediaTransportDensity { Regular, Compact, Stacked, Mini }
            nana_ui_widgets::MediaTransportPlacement { Overlay, Inline }
            nana_ui_widgets::RangeSpanOrientation { Horizontal, Vertical }
            nana_ui_widgets::RangeTickShape { Tick, Diamond, Dot, Notch }
        }
    };
}
