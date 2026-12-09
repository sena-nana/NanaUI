# Theme audit baseline

`theme-hardcoding.json` is the maintained inventory used by the repository gate.
The reports under `archive/docs-notes/performance-data/` (tag `docs-archive`) are historical phase
evidence and keep their original source population.

The 2026-10-17 baseline records the source at
`891edf1d985f0bf20867117e28762d5030a851dc`. The September Phase 1 report scanned
131 components; the current tree has 146, including AreaLayout, PropertyGrid,
ScrubField, TimelineEditor and newer feedback controls. Their constructor
defaults, shared geometry, animation helpers and constants changed the inventory:

| Category | September phase report | Current inventory |
| --- | ---: | ---: |
| Component design numbers | 21 | 25 |
| Component motion values | 2 | 3 |
| Shared design numbers | 73 | 78 |
| Shared motion values | 19 | 27 |
| Module constants | 87 | 111 |
| Color literals, component and shared | 0 | 0 |

This records existing debt; it does not remove hardcoding or change product
appearance. The test still rejects growth in component/shared color literals,
design numbers, motion values, and module constants. Prefer moving a value to
the Theme. A population change requiring a new baseline must include a reviewed
inventory diff and its reason; do not rewrite a historical report or update the
baseline merely to hide an unexplained failure.

Regenerate and verify from the repository root:

```sh
python3 scripts/audit-theme-hardcoding.py --output scripts/baselines/theme-hardcoding.json
python3 scripts/audit-theme-hardcoding.py --check scripts/baselines/theme-hardcoding.json
python3 -m unittest discover -s scripts/tests -v
```

## 2026-10-20 re-record

The gate had been failing on `main` since the chrome marks (`84599a4db`), the
public animation-run builder (`ff9e4c895`) and the native Mermaid engine
(`7b3b98b38`, `62d4b5e9d`): shared motion 27 → 28 and module constants
111 → 114.

- Module constants are back to 111 without a new baseline: the keycap height and
  edge in `view/marks.rs` and the diagram label size in `markdown_diagram.rs`
  now read the default theme scales (`type_scale::LINE + 2 × space::XS`,
  `space::XXS`, `type_scale::BODY`), the same pixels as before.
- Shared motion 28 is recorded: the new one is `Easing::Linear` in
  `AnimationSpec::run`, the documented "linear until `with_curve`" default of a
  one-off run, not a design value a component picks.
- Shared design numbers drop 78 → 65: `markdown_drawing.rs` 14 → 2 because the
  Mermaid SVG path was removed and the new layout engine lives in the
  `nana-ui-diagram` crate, outside this scan's root; `rich_text.rs` 5 → 4.
  `markdown_diagram.rs` and `view/marks.rs` join the shared inventory with role
  reads only. Components scanned 146 → 148.

## 2026-10-29 re-record

The gate had been failing on `main` since `faf41be3c` (sena-nana/NanaUI#371).
The inventory diff against the previous baseline source (`efb90d29b`), each
entry reviewed:

- Shared design numbers 63 → 84 (+23, −2). All 23 additions are zeros, not
  design values: the empty box a migrated component's geometry falls back to
  when layout published no part (`world/geometry.rs`, 12), zero-width carets
  and runs (`text_edit.rs`, `layout_engine.rs`, `layout_engine/inline.rs`,
  `layout_engine/overlay.rs`, `inline_content.rs`, `store.rs`, `menus.rs`), a
  zero initial `gap_after`/`height` in `layout_engine/parts.rs` and `measure.rs`,
  and the reset `border_width = Some(0.0)` before AreaLayout's header divider.
  The two removals are the 14 × 14 Card spinner box `world/geometry.rs`
  placed by hand before Card's header became published parts (`faf41be3c`).
- Shared motion 28 → 30: the touch-scroll velocity window and frame interval
  in `framework/touch_scroll.rs`, sampling constants of the gesture physics.
- Module constants 113 → 124: the ten touch-scroll physics constants (slop,
  rest thresholds, deceleration, rubber band, fling) and the animation channel
  id `animation::ATTENTION`. SettingsRow also added two real design values,
  and both now read the installed theme instead of being recorded: the
  control's minimum beside a trailing node is three `ControlSize::Medium`
  heights (96 px in the default theme, as before), and the flash's hold is
  `MotionTokens::attention_hold` (0.2 by default, validated to `0.0..=1.0`).
- The test modules `world/issue201.rs` and `world/issue205.rs` were scanned as
  shared code because they lacked an inner `#![cfg(test)]`; they now carry
  one, which removed their fixtures from the inventory.
- Component totals are unchanged (design numbers 25, motion 3). Components
  scanned 149 → 156.

## 2026-10-30 re-record

The gate had been failing on `main` since `1cc119510` (submenu aim): shared
motion 30 → 31 and module constants 124 → 125. Both are the safe-triangle's
input tolerances in `submenu_aim.rs`, of the same kind as the touch-scroll
physics recorded on 2026-10-29: `AIM_GRACE` (300 ms a pointer may rest in the
triangle before the row under it takes over) and `AIM_TOLERANCE` (4 px of
hand wobble the triangle allows). They tune how a pointer is read, not how a
theme looks, so they are recorded rather than moved onto the Theme. Token
reads rose 1071 → 1085 with the commits in between (`e215bb088` among them); nothing else changed.

## 2026-11-20 re-record (#341 convergence)

Issue #341 retired all production `type_scale::*` references across
`crates/nana-ui-runtime/src`, added `FontSizeContext::DEFAULT_ROOT_PX` and
`OpacityTokens::{disabled, notice_tint}`, routed remaining visual constants and
text-editor/motion helpers through live `CompiledTheme` tokens, and added the
`static_type_scale == 0` check plus CI enforcement in `.github/workflows/ci.yml`:

- Component `design_number`: 25 → 24
- Shared `design_number`: 93 → 69
- Shared `motion`: 31 → 27
- Module constants: 102 → 67
- Production `type_scale::` lines (`static_type_scale`): 86 → 0
- `token_reads`: 1230 → 1438

What stays in the remaining counts (24 component, 69 shared design numbers,
27 shared motion values, 67 module constants) are intentional zeros (`0.0`),
identity opacities (`1.0`), `999.0` pill radii pinned by the `chip` and
`status-badge` semantic snapshot baselines (`radius=999.00`), internal
constants/physics tolerances (`touch_scroll.rs`, `submenu_aim.rs`, `dock.rs`,
`timeline.rs`), and public literal builder defaults.

## 2026-12-05 re-record

The gate had been failing on `main` since 2026-11-23 (`fdf60f734`,
`7699d95d6`, `a891c83f9`), and later commits added to it while it was red.
Against the 2026-11-20 baseline: shared design numbers 69 → 71, shared motion
27 → 31, module constants 67 → 78. Component totals are unchanged (design
numbers 24, motion 0). Each addition reviewed:

- Shared design numbers +2, neither a design value: the recorder's identity
  `opacity: 1.0` in `custom_paint.rs`, and the reset `border_width = Some(0.0)`
  on the field inside `view/search_input.rs`, whose border the wrapper draws.
- Shared motion +4, all frame intervals or gesture timing: the 16 ms sampling
  interval of one more `animation.rs` builder, the 16 ms
  `DEFAULT_PRESENTATION_FRAME_INTERVAL` a document clock assumes before the
  host reports its display's (`presentation_clock.rs`), and the select menu's
  wheel glide (`GLIDE_DURATION` 180 ms, `GLIDE_INTERVAL` 8 ms in
  `framework/select_menu.rs`), which copies a scroll view's so a menu and the
  page under it move alike.
- Module constants +11. Ten tune geometry or how a pointer is read, of the
  same kind as the touch-scroll physics and the submenu aim recorded before:
  `PATH_FLATTEN_TOLERANCE` (`custom_paint.rs`), `MIN_REGION_EXTENT`
  (`world/hit_test/interaction_region.rs`), the directional-focus grid's
  `CELL_SIZE` (`world/focus_nav.rs`), `DIAGRAM_CLICK_SLOP` (`rich_text.rs`),
  `TABLE_RESIZE_HANDLE` (the column edge's grab width, `data_table.rs`),
  `SCRUB_FINE` / `SCRUB_COARSE` (`framework/value_input.rs`), `SCRUB_SPAN_PX`
  (`view_components/controls/text_input.rs`), and FloatingPane's public snap
  defaults `DEFAULT_SNAP_THRESHOLD` / `DEFAULT_SNAP_GAP`
  (`view/floating_pane.rs`), which an application overrides per pane.
- The eleventh is a design value and is recorded as debt, not excused:
  `ALERT_BAR_WIDTH` (3 px, the bar down a GFM alert's left edge,
  `rich_text.rs`). It is a public constant with no 3 px step in the theme to
  read; moving it needs a token or a recipe, which changes the theme schema.
- The rest of the diff is files splitting (`view_components.rs`, `settings.rs`,
  `shell.rs`, `dock.rs`, `world/geometry.rs`, `world/text.rs`,
  `framework/text_edit.rs` into modules) with their counts carried over.
  Components scanned 160 → 168, token reads 1438 → 1530.

## 2026-12-05 re-record, after `de38204ac`

The editor-convergence and dynamic-form branches merged the same day with the
gate still unread on them. Against the record above: component design numbers
24 → 25, shared design numbers 71 → 73, module constants 78 → 79. Each
addition reviewed:

- Component design numbers +1 and shared +1, both resets rather than values:
  `border_width = Some(0.0)` on `SettingsCollapsibleHeader`, whose one edge
  `border_sides.bottom_width` then draws at the theme's hairline
  (`settings/group.rs`), and `border_width: Some(0.0)` on the XYPad's root
  surface when its domain is an ellipse and the painter draws the outline
  (`xy_pad.rs`).
- Shared design numbers +1, a second use of a value already recorded: the
  1.6 px edge stroke in `graph_canvas.rs`, now also the width of an edge's
  arrowhead. It is debt of the same size as before, written twice.
- Module constants +1: `LABEL_COLUMN` (96 px, `dynamic_form.rs`), the names'
  column of the inspector presentation until `DynamicForm::label_column` says
  otherwise. It copies `PropertyGrid`'s default so the two line up; a form
  overrides it.
- Colour roles and token reads rose with the new components (components
  scanned 168 → 169, token reads 1530 → 1578); roles read the theme and are
  not what the gate counts against.

## 2026-12-09 re-record (merge laughing-gates-ui5vyh and recent main changes)

Merges `origin/claude/laughing-gates-ui5vyh` (component defaults writing theme
expressions beside default-theme pixels) and catches up the baseline for changes
that landed on `main` after `28661985c` (`760f04b22`, `ac9f4bace`, `68d008414`):

- Component `design_number`: 25 → 25 (net 0: `Chip` 1 → 0 and `StatusBadge`
  2 → 1 moved from `999.0` to `FULL_RADIUS` with `ThemeToken::Radius(RadiusTier::Full)`
  in `origin/claude/laughing-gates-ui5vyh`; `HoverCard` 2 → 3 and `TextArea`
  0 → 1 came from `ac9f4bace`/`68d008414` already on `main`).
- Shared `design_number`: 73 → 79 (+5 in `markdown_drawing.rs` from
  `ac9f4bace`/`68d008414`, +1 `viewport_inset: 0.0` in `popover.rs` from
  `760f04b22`).
- Module constants: 79 → 82 (+3 in `rich_text.rs`: `CODE_HEADER_HEIGHT`,
  `CODE_ACTION_BTN_WIDTH`, `CODE_ACTION_BTN_HEIGHT`, from `ac9f4bace`/`68d008414`).
- Components scanned: 169 → 171 (`DockHeader`, `HostSurface` already on `main`);
  `token_reads`: 1578 → 1640 (theme expressions added across `AppTitleBar`,
  `Card`, `Chip`, `Dropdown`, `FormField`, `LabeledValue`, `PathField`,
  `ReorderList`, `SegmentedOption`, `StatusBadge`, `form_surfaces.rs`,
  `popover.rs`, `select.rs`, `view/marks.rs`, and `workspace.rs`).

# Dist size baseline

`dist-size.json` records the byte size of each `[profile.dist]` artifact per
platform (`<sys.platform>-<machine>`); `scripts/check-dist-size.py` fails when
an artifact grows past `tolerance` (5%) of its record. CI's `dist-size` job
builds and checks `target/dist/reactive-sfc` on macOS arm64.

```sh
cargo build --profile dist -p reactive-sfc --bin reactive-sfc --locked
python3 scripts/check-dist-size.py
python3 scripts/check-dist-size.py --update   # intentional change: re-record, then add a section below
```

## 2026-11-23 first record

`darwin-arm64` `target/dist/reactive-sfc`: 6,067,856 B at `a97929839`, rustc
1.99.0. The Phase 5 figure in `docs/reference/resource-budgets.md` (5,835,088 B,
measured at `6a80e848e`) is 4.0% lower. Rebuilt with the same toolchain, `6a80e848e` is 5,851,712 B, so
the toolchain accounts for 16 KB and code for the rest; the per-commit
attribution is in `docs/reference/resource-budgets.md`.

## 2026-11-23 re-record: `PAIR_PAGES` zero-initialized

`darwin-arm64` `target/dist/reactive-sfc`: 6,067,856 → 6,034,928 B. The theme
color pair page table in `nana-ui-core` (`style_model::PAIR_PAGES`) was an
array of 1024 `OnceLock`s whose initial value is not all zeros, so it shipped
24,576 B in `__DATA,__data`; it is now an all-zero `AtomicPtr` directory. On
the same HEAD the binary went from 6,067,968 to 6,034,928 B.

## 2026-12-05 re-record: two weeks of features, and the vector engine in every program

`darwin-arm64` `target/dist/reactive-sfc`: 6,034,928 → 6,402,176 B (+6.1%),
rustc 1.99.0. The gate first failed at `841776b4b` (2026-11-25) and has
failed on every push since `d4885669e` (2026-11-26). The program itself did
not change; rebuilt today, `0556aff67` is still exactly
6,034,928 B, so all of it is framework code.

Sizes CI's `dist-size` job measured, per push, counting the commits since
the push measured before it (segments are 16 KB aligned):

| Push ending at | Commits | Step |
| --- | ---: | ---: |
| `0a53ce413` isolation-group effects on document time | 1 | +16,560 B |
| `5c0e03b33` (2026-11-24 refactor batch) | 19 | +83,120 B |
| `4a041fc4e` (focus navigation, `:selected`, `vertical-align`) | 9 | +33,280 B |
| `52d898b88` multi-format `DataTransfer` clipboard | 1 | +49,968 B |
| `841776b4b` (paint batch P3, COLRv1, `PaintPath` booleans, motion tracks) | 21 | +265,952 B |
| `37aca4855` (crates.io release preparation) | 4 | −148,928 B |
| `09bbf9dc4` | 2 | −16,640 B |
| `d4885669e` (focus scopes, presence, elevation) | 7 | +33,168 B |
| `781369972` (`StyleOp` CSS engine) | 9 | +33,328 B |
| `2c333f5d5` | 1 | −16,512 B |
| `036d62460` | 1 | +16,560 B |
| `3b25e22ef` (painter phases 1–5) | 5 | +16,512 B |

By symbol, from the link maps of the two ends (`__TEXT,__text` +361,044 B;
a symbol is charged to the first group whose name it carries, so each
group includes the generics instantiated for it):

| Group | Baseline | Now | Change |
| --- | ---: | ---: | ---: |
| `i_overlay`, `i_tree`, `i_key_sort`, `i_float`, `i_shape` | 0 | 98,677 B | +98,677 B |
| `libm` (reached through `i_float`) | 0 | 9,144 B | +9,144 B |
| `read_fonts`, `skrifa` | 291,972 B | 361,760 B | +69,788 B |
| `nana_text` | 206,900 B | 231,260 B | +24,360 B |
| clipboard and `data_transfer` | 17,782 B | 37,272 B | +19,490 B |
| the rest of `nana_ui_runtime` | 1,261,904 B | 1,348,668 B | +86,764 B |
| the rest of `nana_ui` | 595,072 B | 633,396 B | +38,324 B |
| the rest of `nana_ui_core` | 192,960 B | 210,612 B | +17,652 B |
| `url`, `idna`, `icu_*` | 36,354 B | 0 | −36,354 B |

- **The vector engine, 107.8 KB, is the largest single piece** and what
  carries the total over the limit (without it the growth is 4.3%). At the
  baseline a program that painted no path booleans linked none of it:
  `i_overlay` sat behind `vector-boolean` and a small planar fallback stood
  in. `856529769` removed the fallback and the feature, `4083ccda2` has
  Runtime's `PaintPath` booleans call it, and strokes, outlines and effects
  now tessellate through it. It is linked into `reactive-sfc`, which paints
  no custom path at all.
- Fonts: `read_fonts::ps` (CFF charstring evaluators) 62 → 101 KB and
  `skrifa::color` 0 → 15 KB, with COLRv1 (`22544637a`); neither dependency
  changed version.
- Inside Runtime no item stands out: style ops and responsive variants +14 KB,
  focus +12 KB, the rest spread over the controls and world code the pushes
  above added. Much of the per-module movement is code that changed its path
  (`SceneWgpuPainter` −46 KB against `scene_paint::frame_plan` +52 KB).

Recorded because every piece traces to a change made on purpose, and a gate
that stays red no longer notices the next 5%. The vector
engine is the piece to revisit if a minimal window's size is to come back
down.
