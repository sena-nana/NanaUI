# DynamicForm

`DynamicForm` assembles settings pages, extension configuration, and request forms from stable field descriptions (`DynamicFormField`). Each field's `id` is a stable key owned by the application (non-empty, no `/`). When a field with the same key updates, its underlying control, input focus, and edit undo history are kept; adding or removing neighboring fields does not rebuild unchanged fields.

There is no `<DynamicForm>` template tag in the control table; both authoring styles mount it with `widget(DynamicForm::new(...))`. A form has two presentations: the default settings page, and the dense [inspector](#presentation) of a professional tool's property panel. Fields, their `id`s, and events are the same in both. When the application supplies each row's control itself, or needs a draggable shared label column and mixed values, use [PropertyGrid](property-grid.md).

## How it works

The control projects application data, host textures, or theme tokens. The application still owns domain state; interaction events express user intent.

```mermaid
flowchart LR
  Data["Application data / host texture"] --> Widget["DynamicForm"]
  Theme["Theme tokens"] --> Widget
  Widget --> Node["UiWorld node"] --> Scene["UiScene"]
  Widget -->|"action or request"| App["Application decides whether to act"]
```

## Basic usage

:::api

```rust view
use nana_ui::runtime::view;
use nana_ui::runtime::view::widget;
use nana_ui::runtime::{DynamicForm, DynamicFormEvent, DynamicFormField, DynamicFormOption};

widget(DynamicForm::new([
    DynamicFormField::section("general", "General"),
    DynamicFormField::field("name", "Project name", "NanaApp")
        .binding_identity("project-name")
        .hint("Shown in the title bar"),
    DynamicFormField::toggle("enabled", "Enable sync", true),
    DynamicFormField::choice(
        "mode",
        "Run mode",
        "safe",
        [
            DynamicFormOption::new("safe", "Safe"),
            DynamicFormOption::new("fast", "Fast"),
        ],
    ),
    DynamicFormField::action("reset", "Restore defaults").danger(true),
]))
.on(|event: &DynamicFormEvent| {
    // Update application state and validation results by field id
})
```

```rust rust
use nana_ui::runtime::view::widget;
use nana_ui::runtime::{DynamicForm, DynamicFormEvent, DynamicFormField, DynamicFormOption};

widget(DynamicForm::new([
    DynamicFormField::section("general", "General"),
    DynamicFormField::field("name", "Project name", "NanaApp")
        .binding_identity("project-name")
        .hint("Shown in the title bar"),
    DynamicFormField::toggle("enabled", "Enable sync", true),
    DynamicFormField::choice(
        "mode",
        "Run mode",
        "safe",
        [
            DynamicFormOption::new("safe", "Safe"),
            DynamicFormOption::new("fast", "Fast"),
        ],
    ),
    DynamicFormField::action("reset", "Restore defaults").danger(true),
]))
.on(|event: &DynamicFormEvent| {
    // Update application state and validation results by field id
})
```

:::

When you create it by hand through `create_component`, call `cx.assemble_dynamic_form(form)?`; in a declarative view the framework assembles it automatically.

## Field types and edit history

`DynamicFormField` provides ten row descriptions:

| Constructor | Generated control | Optional modifiers |
| --- | --- | --- |
| `DynamicFormField::section(id, label)` | `SettingsCard` group card (following fields belong to this group until the next `section`); a collapsible one is a `SettingsCollapsibleCard` with a title band | `.collapsible(bool)`, `.expanded(bool)`, `.summary(text)`, `.description(text)`, `.description_open(bool)`, see [Collapsible sections](#collapsible-sections) |
| `DynamicFormField::toggle(id, label, checked)` | `Switch`; in the inspector presentation, `SettingsRow` + `Checkbox` | `.disabled(bool)` |
| `DynamicFormField::choice(id, label, selected, options)` | `SettingsRow` + single-select `Dropdown`; in the inspector presentation, a `Select` | `.disabled(bool)`, `.hint(text)`, `.stacked(bool)`; options use `DynamicFormOption::new(value, label).disabled(bool)` |
| `DynamicFormField::field(id, label, value)` | `SettingsRow` + `TextInput` (or `TextArea` with `.multiline(true)`) | `.multiline(bool)`, `.secure(bool)`, `.disabled(bool)`, `.hint(text)`, `.stacked(bool)`, `.binding_identity(id)`, `.commit_on_submit(bool)` |
| `DynamicFormField::number(id, label, value)` | `SettingsRow` + `ScrubField` (dragged or typed) | `.range(min, max)`, `.step(f64)`, `.precision(u8)`, `.unit(text)`, `.continuous(bool)`, `.disabled(bool)`, `.hint(text)`, `.stacked(bool)` |
| `DynamicFormField::color(id, label, rgba)` | `SettingsRow` + `ColorField` | `.disabled(bool)`, `.hint(text)`, `.stacked(bool)` |
| `DynamicFormField::readout(id, label, value)` | `SettingsRow` + read-only `Text`, read by assistive technology as "label: value" | `.hint(text)`, `.stacked(bool)` |
| `DynamicFormField::text(id, value)` | Static `Text` | — |
| `DynamicFormField::error(id, value)` | Danger-state `ValidationMessage` | — |
| `DynamicFormField::action(id, label)` | `Button` (`Subtle` by default, `Danger` with `.danger(true)`) | `.enabled(bool)`, `.danger(bool)` |

**Edit identity (`binding_identity`)**: when the same field `id` switches to a different business object (for example, the list selection moves to another record), pass the new object's unique identifier to `.binding_identity(...)`. The form clears that input's undo/redo history automatically while keeping the node and focus.

**Stacking (`stacked`)**: `.stacked(true)` puts the control under the label, as wide as the row, whatever the row's width. Use it for long text or a wide control that does not fit on one line.

**A number field** is a whole number with no bounds by default. `.precision(n)` sets the decimal places, and the value is rounded to them; `.continuous(true)` shows that many places without rounding. `.step(x)` is what an arrow key moves the value by, and what one pixel of a drag does.

## Preview and commit

Number and colour events carry a phase (`DynamicFormPhase`):

- `Preview`: a drag is still going. The application may show the value live, but it is not yet the user's answer.
- `Commit`: a drag released, an arrow-key step, a typed number confirmed with Enter. One change has exactly one `Commit`.

A text field reports `Input` on every edit by default. With `.commit_on_submit(true)` it reports `Submit` instead, only when the text is submitted: Enter, or leaving the input with text not yet submitted. Escape then puts the description's value back and reports nothing.

```rust
use nana_ui::runtime::view::widget;
use nana_ui::runtime::{DynamicForm, DynamicFormEvent, DynamicFormField, DynamicFormPhase};

widget(DynamicForm::new([
    DynamicFormField::field("title", "Title", "Untitled").commit_on_submit(true),
    DynamicFormField::number("opacity", "Opacity", 0.8)
        .range(0.0, 1.0)
        .step(0.01)
        .precision(2),
    DynamicFormField::color("tint", "Tint", [0.2, 0.5, 1.0, 1.0]),
    DynamicFormField::readout("size", "Size", "1920 × 1080"),
]))
.on(|event: &DynamicFormEvent| match event {
    DynamicFormEvent::Number { field, value, phase } => {
        // Preview: update the picture only; Commit: write state and record an undo step
    }
    DynamicFormEvent::Submit { field, value } => {
        // The user confirmed this text
    }
    _ => {}
})
```

**A value being changed belongs to the control.** A number the user is dragging or typing, a colour whose picker is open, and the unsubmitted text of a `commit_on_submit` field are not replaced by a description passed in meanwhile. The application therefore does not have to write every `Preview`, or every keystroke, back.

**Once the change ends, the description is the value.** After a `Commit` or a `Submit` the form aligns the control with the description again. An application that accepted the change writes the new value into the description; one that did not sees the control return to the old value. A colour field whose picker is open is the exception: it aligns on the first update after the picker closes.

## Presentation

`.presentation(...)` picks how the whole form is laid out (`DynamicFormPresentation`). Switching it changes no field `id` and no event, so the application's event handling stays as it is.

| | `Settings` (default) | `Inspector` |
| --- | --- | --- |
| Rows | Label on the left with its hint underneath, control at the right edge; below 900 px of row width the control goes under the label | Labels in one fixed column, each control running from the column's edge to the end of the row; a row is as tall as a small control, and rows sit closer together |
| Label column | None | Shared by the whole form; `.label_column(px)` sets its width, 96 by default |
| Control size | Each control's default | Small (`ControlSize::Small`) |
| Toggle fields | `Switch`, carrying its own label | `Checkbox`, named by the row's label |
| Choice fields | `Dropdown` | `Select` |
| Hints (`hint`) | Shown under the label | Behind a help button after the label; the row keeps its height |

```rust
use nana_ui::runtime::view::widget;
use nana_ui::runtime::{DynamicForm, DynamicFormField, DynamicFormPresentation};

widget(
    DynamicForm::new([
        DynamicFormField::section("transform", "Transform").collapsible(true),
        DynamicFormField::number("x", "X", 12.5).precision(1).unit("px"),
        DynamicFormField::number("y", "Y", -40.0).precision(1).unit("px"),
        DynamicFormField::toggle("visible", "Visible", true),
        DynamicFormField::field("name", "Name", "Rounded rectangle").stacked(true),
    ])
    .presentation(DynamicFormPresentation::Inspector)
    .label_column(112.0),
)
```

An inspector row has the same minimum height as a [PropertyGrid](property-grid.md) row (one small control), and the label column has the same default width. The two divide the work this way: `DynamicForm` creates the controls from field descriptions and relays their events; `PropertyGrid` owns only the rows and labels, takes each control from the application as a child, and adds a draggable label column and mixed values.

## Collapsible sections

`.collapsible(true)` lets a section fold: its title becomes a band the user presses to hide or show the section's rows. Fields in a folded section are left out of Tab focus traversal; their controls and any unsubmitted input are kept.

There are two ways to hold the expanded state:

- **The form keeps it**: write only `.collapsible(true)`. The section starts unfolded, stays as the user left it, and description updates do not change it.
- **The application decides**: write `.expanded(bool)`. A press on the title band only reports `SectionToggled`; the section stays as the description says until the application writes the new value back. Use this to store the state in preferences.

A collapsible section can carry two pieces of text:

- `.summary(text)`: shown in the title band while the section is folded, for example "3 items". Hidden while unfolded.
- `.description(text)`: what the section is for. The title band gains a help button that shows or hides this text above the section's rows; it starts hidden. This state can be handed to the application the same way: with `.description_open(bool)` the button only reports `DescriptionToggled`.

Both live in the title band, so they apply only to collapsible sections.

```rust
use nana_ui::runtime::{DynamicFormEvent, DynamicFormField};

// the folded state lives in the application
DynamicFormField::section("export", "Export")
    .expanded(prefs.export_expanded)
    .summary("PNG, 2×")
    .description("Format and scale used when exporting the selected layers.");

// in the event handler
// DynamicFormEvent::SectionToggled { section, expanded } => prefs.set_expanded(section, *expanded),
```

## Properties

| Property / method | Type | Description |
| --- | --- | --- |
| `DynamicForm::new(fields)` | `impl IntoIterator<Item = DynamicFormField>` | Creates the form from a list of field descriptions |
| `.fields(fields)` | `impl IntoIterator<Item = DynamicFormField>` | Replaces the list of field descriptions |
| `.label(text)` | `impl Into<Arc<str>>` | Accessible name of the form (role `Form`) |
| `.presentation(presentation)` | `DynamicFormPresentation` | How the form is laid out: `Settings` (default) or `Inspector` |
| `.label_column(width)` | `f32` | Width of the inspector's label column in logical pixels, 96 by default. A value that is not a positive number is ignored |
| `.style(style)` | `NodeStyle` | Root node style |
| `field_nodes()` | `&[(Arc<str>, StableNodeId)]` | After assembly, returns the root node ID of each field (and group card) in description order |
| `control_node(field)` | `Option<StableNodeId>` | The control node of this field, for example to move focus to it. Its kind follows the presentation (a toggle field is a `Switch` or a `Checkbox`, a choice field a `Dropdown` or a `Select`). Sections, text rows, and error rows have no control |

## Events

`DynamicFormEvent` reports only the field key (`field: Arc<str>`) and the new value; it does not modify business state for the application:

| Event variant | Payload | Description |
| --- | --- | --- |
| `DynamicFormEvent::Activate` | `{ field }` | An `Action` button was clicked |
| `DynamicFormEvent::Toggle` | `{ field, checked }` | A `Toggle` field (switch or checkbox) was flipped |
| `DynamicFormEvent::Select` | `{ field, value }` | An item was selected in a `Choice` field |
| `DynamicFormEvent::Input` | `{ field, value }` | Text was entered in a single-line or multi-line `Field`. A `commit_on_submit` field does not report it |
| `DynamicFormEvent::Submit` | `{ field, value }` | A `commit_on_submit` `Field` submitted its text: Enter, or losing focus with text not yet submitted |
| `DynamicFormEvent::Number` | `{ field, value, phase }` | The value of a `Number` field; `phase` is `Preview` or `Commit` |
| `DynamicFormEvent::Color` | `{ field, value, phase }` | The RGBA (`0..=1`) of a `Color` field; `phase` as above |
| `DynamicFormEvent::SectionToggled` | `{ section, expanded }` | The user pressed a collapsible section's title band. `expanded` is the state the press asks for |
| `DynamicFormEvent::DescriptionToggled` | `{ section, open }` | The user pressed a section's help button. `open` is the state the press asks for |

`DynamicFormField` and `DynamicFormEvent` carry floating-point values: they implement `PartialEq` and not `Eq`.

## Slots

| Slot | Description |
| --- | --- |
| None | Group cards, settings rows, and inner controls are created from field descriptions and kept by key |

## See also

[PropertyGrid](property-grid.md) · [ScrubField](scrub-field.md) · [ColorField](color-field.md) · [FormField](form-field.md) · [SettingsRow](settings-row.md) · [InteractionRequestCard](interaction-request-card.md) · [Overview](index.md)
