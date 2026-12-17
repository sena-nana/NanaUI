#!/usr/bin/env python3
"""Guard the retained-tree and compatibility boundaries.

This is intentionally a small source-contract check.  It does not try to
replace Rust type checking; it prevents the documented migration boundaries
from silently drifting back into a second public API or stale BrowserView
contract.
"""

from __future__ import annotations

from pathlib import Path
import re
import sys


ROOT = Path(__file__).resolve().parents[1]


# Names that left the `nana_ui` root when the compatibility surface was
# removed; they live under `nana_ui::runtime`.  Consumers outside the
# default workspace build (Android, docs, rustdoc links) are not compiled by
# every CI job, so a stale root path must be caught textually.
REMOVED_ROOT_NAMES = frozenset(
    """
    AboutMetadata AboutSection ActionDescriptor ActionId ActionMatch ActionMenu ActionMenuItem ActionPickerNavigation
    ActionRegistry ActionRegistryError AnchoredActionMenu AnchoredMenuPlacement AppShell AppTitleBar AppTitleBarControls AppearanceEvent
    AppearanceSection Avatar BrowseRequested Button CONTEXT_IME_COMPOSING CONTEXT_MODAL CONTEXT_TEXT_INPUT CalendarHeatmap
    CalendarHeatmapActiveCell CalendarHeatmapCell CalendarHeatmapCellPaint CalendarHeatmapDatum CalendarHeatmapDayLabel CalendarHeatmapEvent CalendarHeatmapLabelPaint CalendarHeatmapModel
    CalendarHeatmapMonthLabel CalendarHeatmapOptions CalendarLevelResolver CalendarLevelStrategy CalendarMonthFormatter CalendarTitleFormatter CapturedStroke Card
    Checkbox Chip ChipDismissed ColorChanged ColorField ColorInput CommandPalette CommandPaletteEvent
    CommandPaletteItem ConfirmDialog ContentFit ContextMenu ContextMenuEvent ContextMenuItem ContextPredicate ControlSize
    DesktopShell Dialog Dock DockFloatingSurface DockPanel DockSurfaceSpec DockWorkspaceEvent DonutChart
    DonutSlice Drawer DrawerSide Dropdown DropdownEvent DropdownOption DropdownSelection EmptyState
    ExpansionState FormField GpuTextureView GpuView GpuViewMode GpuViewPalette GraphCanvas GraphCanvasAdjustment
    GraphCanvasEvent GraphCanvasHit GraphInteraction GraphMinimap GraphMinimapEvent GraphNodeContent GraphPointerButton GraphScrollDelta
    HIGHLIGHT_PRESENTER HighlightPresentation HostedTextarea IconButton IconGlyph ImageSampling ImageViewer ImageViewerContent
    ImageViewerEvent ImageViewerGeometry ImageViewerHit ImageViewerOffset InteractiveCard KeyBinding KeyCaptureEvent KeyCaptureLayer
    KeyContext KeyInput KeyModifiers KeyStroke KeyedOrder Keymap KeymapLayer KeymapMatch
    KeymapState LabeledValue LevelMeter ListItem MarkdownBlock MarkdownBlockKind MarkdownImage MarkdownSpan
    MarkdownTable MarkdownTableAlignment MediaTransportBar MediaTransportDensity MediaTransportEvent MediaTransportIcons MediaTransportPlacement MediaTransportSlots
    MenuActionMap MenuActionMapError NativeMarkdown OVERLAY_IDLE OverlayHost OverlayLocks OverlayVisibility OverlayVisibilityConfig
    PaneChrome PaneChromeAction PaneChromeActionKind PaneTree PaneTreeNode PathField Popover PopoverAlignment
    PopoverPlacement Progress ProgressCancelled QrCode QrCodeError RangeField ReorderItem ReorderList
    ReorderListEvent ReorderListPointer ReorderRowPaint RichSpan RichTextEvent SearchDropdown SearchDropdownEvent SearchDropdownOption
    SegmentedControl Select SelectOption SelectableRichText SelectionGesture SelectionMode SelectionModifiers SelectionMove
    SelectionOrder SelectionState SelectionStep SettingsCard SettingsCollapsibleCard SettingsRow SidebarFooter SidebarFooterButton
    SidebarFrame SidebarRow SidebarRowState SidebarRowTone SidebarSection SidebarSectionSlots SidebarSectionState SingleSelection
    Skeleton Spinner SplitPane SplitPaneModel SplitPaneMutation StatusBadge StatusTone Switch
    SwitchControlPosition SyntectHighlighter TabDragGroup TabDragLease TabDragSurface TabOption TableColumn TableCursor
    TableNavigation Tabs TabsEvent Text TextArea TextInput TextSelectionGroup TextSelectionGroupId
    TextSelectionSnapshot Textarea Thumbnail ThumbnailState TimeSeriesChart TimeSeriesLayer Toast ToastTone
    Tooltip TreeDropIntent TreeDropPosition TreeNavigation TreeNode TreeView TreeViewEvent ValidationIntent
    ValidationMessage VirtualAlignment VirtualFrozenWindow VirtualListLayout VirtualListMaterialization VirtualListMaterializationError VirtualListMaterializer VirtualListMount
    VirtualListWindow VirtualScrollAnchor VirtualTableFrozenWindow VirtualTableLayout VirtualTableMaterialization VirtualTableMaterializer VirtualTableWindow VirtualTreeLayout
    VirtualTreeRow VirtualTreeWindow VirtualViewport WORKSPACE_REGION_TRANSITION_DURATION Workspace WorkspaceModel WorkspaceMutation WorkspaceRegionSlot
    WorkspaceResizeHandle XYPad XYPadEvent XYPadValue keyed_order
    """.split()
)
SCANNED_ROOTS = ("crates", "examples", "platform", "tools", "docs")
SCANNED_SUFFIXES = {".rs", ".md", ".vue"}
SKIPPED_PARTS = {"target", "node_modules", "dist", ".git"}
LEGACY_MATERIALIZE = re.compile(
    r"\bmaterialize_virtual_(?:list|table|tree)(?:_in)?(?!_retained)\b"
)
LEGACY_SUBSCRIPTION = re.compile(r"\bSubscription::new\b")
LEGACY_COMPAT_WORLD_MUT = re.compile(r"\bcompat_world_mut\b")
RUST_SCAN_ROOTS = ("crates", "examples", "platform", "tools")


def stale_root_paths() -> list[str]:
    pattern = re.compile(r"(?<![:\w])nana_ui::(\w+)\b")
    hits = []
    for top in SCANNED_ROOTS:
        for path in (ROOT / top).rglob("*"):
            if path.suffix not in SCANNED_SUFFIXES or not path.is_file():
                continue
            if SKIPPED_PARTS.intersection(path.parts):
                continue
            # Upgrade notes describe the removal itself.
            if path.name.startswith("consumer-upgrade-"):
                continue
            text = path.read_text(encoding="utf-8", errors="ignore")
            for number, line in enumerate(text.splitlines(), 1):
                # Migration tables name the old path next to its removal.
                if "已删除" in line or "removed" in line.lower():
                    continue
                for match in pattern.finditer(line):
                    if match.group(1) in REMOVED_ROOT_NAMES:
                        rel = path.relative_to(ROOT)
                        hits.append(f"{rel}:{number}: nana_ui::{match.group(1)}")
    return hits


def legacy_compat_calls(root: Path) -> list[str]:
    """Return any callers or definitions of removed legacy virtualizers or Subscription::new."""
    hits = []
    for top in RUST_SCAN_ROOTS:
        base = root / top
        if not base.is_dir():
            continue
        for path in base.rglob("*.rs"):
            if not path.is_file() or SKIPPED_PARTS.intersection(path.parts):
                continue
            rel = path.relative_to(root).as_posix()
            text = path.read_text(encoding="utf-8", errors="ignore")
            for number, line in enumerate(text.splitlines(), 1):
                if LEGACY_MATERIALIZE.search(line):
                    hits.append(f"{rel}:{number}: legacy virtual materializer")
                if LEGACY_SUBSCRIPTION.search(line):
                    hits.append(f"{rel}:{number}: Subscription::new")
                if LEGACY_COMPAT_WORLD_MUT.search(line):
                    hits.append(f"{rel}:{number}: compat_world_mut")
    return hits


EXTRACTED_RUNTIME_CRATES = (
    "crates/nana-ui-code-editor",
    "crates/nana-ui-widgets",
    "crates/nana-ui-shell",
)
INHERENT_RUNTIME_IMPL = re.compile(
    r"\bimpl\b(?:\s*<[^>]*>)?\s+(?:[\w:]+::)*(?:AppContext|UiWorld)\b"
)
TRAIT_FOR_RUNTIME_IMPL = re.compile(
    r"\bimpl\b([^{;]*)\bfor\s+(?:[\w:]+::)*(?:AppContext|UiWorld)\b"
)
EXT_TRAIT_FOR_RUNTIME_IMPL = re.compile(
    r"\bimpl\b[^{;]*\b\w+Ext\b[^{;]*\bfor\s+(?:[\w:]+::)*(?:AppContext|UiWorld)\b"
)


def _strip_rust_comments(text: str) -> str:
    out: list[str] = []
    i = 0
    n = len(text)
    while i < n:
        if text.startswith("//", i):
            end = text.find("\n", i)
            i = n if end == -1 else end
        elif text.startswith("/*", i):
            end = text.find("*/", i + 2)
            out.append("\n" * (text[i : n if end == -1 else end + 2].count("\n")))
            i = n if end == -1 else end + 2
        else:
            out.append(text[i])
            i += 1
    return "".join(out)


def runtime_extension_impls(root: Path) -> list[str]:
    """Forbid inherent AppContext/UiWorld impls in extracted crates and any
    widget/shell Extension Traits on AppContext/UiWorld across the workspace."""
    hits: list[str] = []
    for top in RUST_SCAN_ROOTS:
        base = root / top
        if not base.is_dir():
            continue
        for path in base.rglob("*.rs"):
            if not path.is_file() or SKIPPED_PARTS.intersection(path.parts):
                continue
            rel = path.relative_to(root).as_posix()
            stripped = _strip_rust_comments(path.read_text(encoding="utf-8", errors="ignore"))
            in_extracted = any(rel.startswith(f"{crate}/") for crate in EXTRACTED_RUNTIME_CRATES)
            in_runtime = rel.startswith("crates/nana-ui-runtime/")
            for number, line in enumerate(stripped.splitlines(), 1):
                if in_extracted and INHERENT_RUNTIME_IMPL.search(line):
                    hits.append(f"{rel}:{number}: forbidden inherent AppContext/UiWorld impl")
                if not in_runtime and TRAIT_FOR_RUNTIME_IMPL.search(line):
                    hits.append(f"{rel}:{number}: forbidden extension trait impl on AppContext/UiWorld")
                elif in_runtime and EXT_TRAIT_FOR_RUNTIME_IMPL.search(line):
                    hits.append(f"{rel}:{number}: forbidden *Ext trait impl on AppContext/UiWorld")
    return hits


PRUNED_LEGACY_FILES = (
    ("crates/nana-ui/src/selection.rs", "deprecated nana-ui selection.rs shim must stay removed"),
    ("crates/nana-ui/src/virtual_list.rs", "deprecated nana-ui virtual_list.rs shim must stay removed"),
    (
        "crates/nana-ui-core/src/settings.rs",
        "removed nana-ui-core/src/settings.rs must stay pruned (moved to nana-ui-shell::settings_model)",
    ),
)


def pruned_legacy_files(root: Path) -> list[str]:
    hits = [message for rel, message in PRUNED_LEGACY_FILES if (root / rel).exists()]
    core_lib = root / "crates/nana-ui-core/src/lib.rs"
    if core_lib.is_file():
        stripped = _strip_rust_comments(core_lib.read_text(encoding="utf-8", errors="ignore"))
        if re.search(r"\bmod\s+settings\s*;", stripped):
            hits.append("crates/nana-ui-core/src/lib.rs must not declare `mod settings;`")
    return hits


def fail(message: str) -> None:
    print(f"API convergence: {message}", file=sys.stderr)
    raise SystemExit(1)


def main() -> int:
    nana_ui = (ROOT / "crates/nana-ui/src/lib.rs").read_text(encoding="utf-8")
    framework = (
        ROOT / "crates/nana-ui-runtime/src/framework.rs"
    ).read_text(encoding="utf-8")
    runtime_lib = (
        ROOT / "crates/nana-ui-runtime/src/lib.rs"
    ).read_text(encoding="utf-8")
    runtime_hooks = (
        ROOT / "crates/nana-ui-runtime/src/framework/hooks.rs"
    ).read_text(encoding="utf-8")
    runtime_document = (
        ROOT / "crates/nana-ui-headless/src/runtime_document.rs"
    ).read_text(encoding="utf-8")
    application = (ROOT / "crates/nana-ui-host-desktop/src/application.rs").read_text(
        encoding="utf-8"
    )
    wgpu_interop = (ROOT / "crates/nana-gpu/src/wgpu_interop.rs").read_text(
        encoding="utf-8"
    )
    task_workbench_path = ROOT / "examples/task-workbench/src/lib.rs"
    gpu_slots = (
        ROOT / "crates/nana-ui-runtime/src/gpu_slots.rs"
    ).read_text(encoding="utf-8")
    architecture = (ROOT / "docs/reference/architecture.md").read_text(encoding="utf-8")
    components = (ROOT / "docs/reference/components.md").read_text(encoding="utf-8")
    application_api = (ROOT / "docs/reference/application-api.md").read_text(encoding="utf-8")
    readme = (ROOT / "docs/index.md").read_text(encoding="utf-8")

    if "pub use nana_ui_runtime::*" in nana_ui:
        fail("wildcard nana_ui_runtime re-export bypasses the compatibility surface")
    if "Compatibility widget surface" in nana_ui:
        fail("deprecated root widget surface must be removed")
    if "pub fn world_mut" in framework:
        fail("deprecated AppContext::world_mut must be removed")
    if "compat_world_mut" in framework:
        fail("removed AppContext::compat_world_mut must stay removed")
    if "TypeHooks" in framework or "TypeHooks" in runtime_lib or "TypeHooks" in runtime_hooks:
        fail("removed TypeHooks placeholder must stay removed")
    for pruned_error in pruned_legacy_files(ROOT):
        fail(pruned_error)
    if "pub struct Subscription" in framework:
        fail("removed Subscription wrapper must stay removed")
    if "pub fn typed" in framework:
        fail("removed AppContext::typed alias must stay removed")
    if "pub fn typed" in runtime_document:
        fail("removed RuntimeDocument::typed alias must stay removed")
    if "pub fn typed" in application:
        fail("removed ApplicationWindow::typed alias must stay removed")
    if "fn for_state" in application:
        fail("removed ApplicationWindow::for_state alias must stay removed")
    if "fn lock_submission" in wgpu_interop:
        fail("removed WgpuInterop::lock_submission must stay removed")
    if not task_workbench_path.is_file():
        fail("examples/task-workbench/src/lib.rs golden example is missing")
    task_workbench = task_workbench_path.read_text(encoding="utf-8")
    for required in ("Store", "each_virtual", "validity_of", "ValidationMessage", "ActionRegistry"):
        if required not in task_workbench:
            fail(f"examples/task-workbench/src/lib.rs must exercise {required}")
    if "TextArea as Textarea" in nana_ui:
        fail("deprecated nana_ui::Textarea alias must be removed")
    if "应用内打开网页" in architecture and "未实现" in architecture:
        fail("architecture.md still describes BrowserView as unimplemented")
    if "没有应用内浏览器控件" in components:
        fail("components.md still contradicts the BrowserView contract")
    for name, text in (("application-api.md", application_api), ("README.md", readme)):
        if any("应用内打开网页" in line and "未实现" in line for line in text.splitlines()):
            fail(f"{name} still describes the BrowserView path as unimplemented")
        if any("nana.webview" in line and "目前未实现" in line for line in text.splitlines()):
            fail(f"{name} still describes the obsolete Vue webview proposal")
    if "proposed `WebView` (unimplemented)" in gpu_slots:
        fail("gpu_slots.rs still carries the obsolete WebView contract")

    stale = stale_root_paths()
    if stale:
        fail(
            "removed root names must be referenced via nana_ui::runtime:\n  "
            + "\n  ".join(stale)
        )

    legacy = legacy_compat_calls(ROOT)
    if legacy:
        fail(
            "removed legacy virtual materializers and Subscription::new must stay absent:\n  "
            + "\n  ".join(legacy)
        )

    ext_impls = runtime_extension_impls(ROOT)
    if ext_impls:
        fail(
            "AppContext/UiWorld must not acquire extracted impls or extension traits:\n  "
            + "\n  ".join(ext_impls)
        )

    print("API convergence: OK")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
