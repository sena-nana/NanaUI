# DynamicForm

`DynamicForm` assembles settings pages, extension configuration, and request forms from stable field descriptions (`DynamicFormField`). Each field's `id` is a stable key owned by the application (non-empty, no `/`). When a field with the same key updates, its underlying control, input focus, and edit undo history are kept; adding or removing neighboring fields does not rebuild unchanged fields.

There is no `<DynamicForm>` template tag in the control table; both authoring styles mount it with `widget(DynamicForm::new(...))`. For the dense two-column property panel of a professional tool inspector (shared, draggable label column width, mixed values), use [PropertyGrid](property-grid.md).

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
| `DynamicFormField::section(id, label)` | `SettingsCard` group card (following fields belong to this group until the next `section`) | — |
| `DynamicFormField::toggle(id, label, checked)` | `Switch` | `.disabled(bool)` |
| `DynamicFormField::choice(id, label, selected, options)` | `SettingsRow` + single-select `Dropdown` | `.disabled(bool)`, `.hint(text)`; options use `DynamicFormOption::new(value, label).disabled(bool)` |
| `DynamicFormField::field(id, label, value)` | `SettingsRow` + `TextInput` (or `TextArea` with `.multiline(true)`) | `.multiline(bool)`, `.secure(bool)`, `.disabled(bool)`, `.hint(text)`, `.binding_identity(id)`, `.commit_on_submit(bool)` |
| `DynamicFormField::number(id, label, value)` | `SettingsRow` + `ScrubField` (dragged or typed) | `.range(min, max)`, `.step(f64)`, `.precision(u8)`, `.unit(text)`, `.continuous(bool)`, `.disabled(bool)`, `.hint(text)` |
| `DynamicFormField::color(id, label, rgba)` | `SettingsRow` + `ColorField` | `.disabled(bool)`, `.hint(text)` |
| `DynamicFormField::readout(id, label, value)` | `SettingsRow` + read-only `Text`, read by assistive technology as "label: value" | `.hint(text)` |
| `DynamicFormField::text(id, value)` | Static `Text` | — |
| `DynamicFormField::error(id, value)` | Danger-state `ValidationMessage` | — |
| `DynamicFormField::action(id, label)` | `Button` (`Subtle` by default, `Danger` with `.danger(true)`) | `.enabled(bool)`, `.danger(bool)` |

**Edit identity (`binding_identity`)**: when the same field `id` switches to a different business object (for example, the list selection moves to another record), pass the new object's unique identifier to `.binding_identity(...)`. The form clears that input's undo/redo history automatically while keeping the node and focus.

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

## Properties

| Property / method | Type | Description |
| --- | --- | --- |
| `DynamicForm::new(fields)` | `impl IntoIterator<Item = DynamicFormField>` | Creates the form from a list of field descriptions |
| `.fields(fields)` | `impl IntoIterator<Item = DynamicFormField>` | Replaces the list of field descriptions |
| `.label(text)` | `impl Into<Arc<str>>` | Accessible name of the form (role `Form`) |
| `.style(style)` | `NodeStyle` | Root node style |
| `field_nodes()` | `&[(Arc<str>, StableNodeId)]` | After assembly, returns the root node ID of each field (and group card) in description order |
| `control_node(field)` | `Option<StableNodeId>` | The control node of this field, for example to move focus to it. Sections, text rows, and error rows have no control |

## Events

`DynamicFormEvent` reports only the field key (`field: Arc<str>`) and the new value; it does not modify business state for the application:

| Event variant | Payload | Description |
| --- | --- | --- |
| `DynamicFormEvent::Activate` | `{ field }` | An `Action` button was clicked |
| `DynamicFormEvent::Toggle` | `{ field, checked }` | A `Toggle` switch was flipped |
| `DynamicFormEvent::Select` | `{ field, value }` | An item was selected in a `Choice` dropdown |
| `DynamicFormEvent::Input` | `{ field, value }` | Text was entered in a single-line or multi-line `Field`. A `commit_on_submit` field does not report it |
| `DynamicFormEvent::Submit` | `{ field, value }` | A `commit_on_submit` `Field` submitted its text: Enter, or losing focus with text not yet submitted |
| `DynamicFormEvent::Number` | `{ field, value, phase }` | The value of a `Number` field; `phase` is `Preview` or `Commit` |
| `DynamicFormEvent::Color` | `{ field, value, phase }` | The RGBA (`0..=1`) of a `Color` field; `phase` as above |

`DynamicFormField` and `DynamicFormEvent` carry floating-point values: they implement `PartialEq` and not `Eq`.

## Slots

| Slot | Description |
| --- | --- |
| None | Group cards, settings rows, and inner controls are created from field descriptions and kept by key |

## See also

[PropertyGrid](property-grid.md) · [ScrubField](scrub-field.md) · [ColorField](color-field.md) · [FormField](form-field.md) · [SettingsRow](settings-row.md) · [InteractionRequestCard](interaction-request-card.md) · [Overview](index.md)
