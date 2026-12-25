//! Templates behave as Vue's do: what is given by object, by name and by a
//! parent, slots, identity, refs and hooks. Bound as in a release.

use nana_ui::runtime::{Button, Text, TextInput};
use nana_ui_script::Script;

use crate::Stage;

mod bundle {
    include!(concat!(env!("OUT_DIR"), "/vue_script.rs"));
}

fn page() -> Stage {
    let page = Stage::new(Script::builder(bundle::BUNDLE, bundle::CONTROLS));
    assert_eq!(page.errors(), [""; 0]);
    page
}

impl Stage {
    fn button<R>(&self, label: &str, read: impl Fn(&Button) -> R) -> Vec<R> {
        let all = self.all(|button: &Button| (button.label.to_string(), read(button)));
        let named = all.into_iter().filter(|(_, (name, _))| name == label);
        named.map(|(_, (_, read))| read).collect()
    }

    fn input<R>(&self, label: &str, read: impl Fn(&TextInput) -> R) -> R {
        let all = self.all(|input: &TextInput| {
            (
                input.label.as_deref().unwrap_or_default().to_owned(),
                read(input),
            )
        });
        let named = all.into_iter().find(|(_, (name, _))| name == label);
        named.unwrap_or_else(|| panic!("no field {label}")).1.1
    }

    fn write(&mut self, label: &str, value: &str) {
        let all =
            self.all(|input: &TextInput| input.label.as_deref().unwrap_or_default().to_owned());
        let at = all.iter().position(|(_, name)| name == label).unwrap();
        self.type_into(at, value);
    }

    /// The last `n` lines of the page's log.
    fn said(&self, n: usize) -> String {
        let texts = self.texts();
        let lines: Vec<_> = texts.last().unwrap().split('|').collect();
        lines[lines.len().saturating_sub(n)..].join("|")
    }
}

#[test]
fn slots_have_names_conditions_and_lists() {
    let mut page = page();
    assert!(page.has("no head") && page.has("at left 3") && page.has("0 for right"));
    page.click("move");
    assert!(page.has("at right 3") && !page.has("at left 3"));
    page.click("head");
    assert!(page.has("head"));
    page.click("head");
    assert!(!page.has("head"));
    page.click("both");
    let found: Vec<_> = page
        .texts()
        .into_iter()
        .filter(|t| t.contains(" for "))
        .collect();
    assert_eq!(found, ["0 for left", "1 for right"]);
    assert_eq!(page.errors(), [""; 0]);
}

#[test]
fn objects_and_names_from_scripts_give_attributes_and_events() {
    let mut page = page();
    assert_eq!(page.button("object", |b| b.disabled), [true]);
    page.click("enable");
    assert_eq!(page.button("object", |b| b.disabled), [false]);
    page.click("object");
    assert_eq!(page.said(2), "own|object");
    let named = |page: &Stage| {
        page.input("named", |i| {
            (
                i.placeholder.to_string(),
                format!("{:?}", i.accessible_description),
            )
        })
    };
    assert_eq!(named(&page).0, "hint");
    page.click("rename");
    let (placeholder, supporting) = named(&page);
    assert!(placeholder.is_empty() && supporting.contains("hint"));
    page.click("event");
    assert_eq!(page.said(1), "dynamic");
    page.click("none");
    page.click("event");
    assert_eq!(page.said(1), "dynamic");
    assert_eq!(page.said(2), "object|dynamic", "nobody listens any more");
}

#[test]
fn a_root_element_takes_what_its_component_does_not_declare() {
    let mut page = page();
    let look = |page: &Stage, at: usize| {
        page.button("field 0", |b| {
            let layout = &b.style.layout;
            let sizes = (layout.width.clone(), layout.height.clone());
            (
                format!("{:?}", b.kind),
                format!("{sizes:?}"),
                layout.display,
            )
        })[at]
            .clone()
    };
    let (kind, sizes, _) = look(&page, 0);
    assert_eq!(kind, "Primary");
    assert!(sizes.contains("222") && sizes.contains("30"), "{sizes}");
    // Through a component whose root is a component.
    let (kind, sizes, _) = look(&page, 1);
    assert!(kind == "Danger" && sizes.contains("222"), "{kind} {sizes}");
    // Where it is bound instead, and declared nowhere.
    assert_eq!(look(&page, 2).0, "Ghost");
    assert!(page.has("kind,disabled"));

    page.click("plain");
    assert_eq!(look(&page, 0).0, "Subtle");
    // Both the component's own listener and its parent's.
    page.click("field 0");
    assert!(page.button("field 1", |_| ()).len() == 1 && page.said(1) == "fell");
    page.click("field 0");
    assert_eq!(page.said(1), "through");
    page.click("field 1");
    let shown = page.button("field 2", |b| b.style.layout.hidden);
    page.click("hide");
    assert_ne!(shown, page.button("field 2", |b| b.style.layout.hidden));
    assert_eq!(page.errors(), [""; 0]);
}

#[test]
fn another_key_or_component_is_another_instance() {
    let mut page = page();
    let fields = page.button("field 0", |_| ()).len();
    // The one with `:key`, by its ref.
    let at = |page: &Stage| page.button("field 0", |_| ()).len();
    let field = page.all(|b: &Button| b.label.to_string());
    let next = field.iter().position(|(_, label)| label == "next").unwrap();
    let keyed = field[next - 1].0;
    let press = |page: &mut Stage, button| {
        page.document.context_mut().activate_button(button).unwrap();
        page.settle();
    };
    press(&mut page, keyed);
    assert_eq!(at(&page), fields - 1);
    page.click("next");
    assert_eq!(at(&page), fields, "a new key starts anew");
    page.click("reset");
    assert_eq!(page.said(1), "typed 0", "the ref is the new one's");

    let levels = |page: &Stage| {
        page.texts()
            .iter()
            .filter(|t| t.starts_with("level"))
            .count()
    };
    assert_eq!(levels(&page), 2, "a local name, and itself");
    page.click("other");
    assert_eq!((at(&page), levels(&page)), (fields - 1, 3));
    page.click("other");
    assert_eq!((at(&page), levels(&page)), (fields - 1, 2));
    assert_eq!(page.errors(), [""; 0]);
}

#[test]
fn refs_reach_controls_and_components() {
    let mut page = page();
    page.click("edit");
    assert_eq!(page.said(1), "true");
    let focused = {
        let cx = page.document.context();
        let input =
            page.all(|input: &TextInput| input.label.as_deref().unwrap_or_default().to_owned());
        let (input, _) = input.iter().find(|(_, label)| label == "edited").unwrap();
        cx.world()
            .focused(cx.world().document_of(input.stable_id()).unwrap())
            == Some(input.stable_id())
    };
    assert!(focused, "after `await nextTick()` the new field is there");
    let selection = page.input("edited", |i| i.state.selection);
    assert_eq!((selection.anchor, selection.focus), (0, 4));
    page.click("close");
    page.click("edit");
    assert_eq!(page.said(1), "true");
    page.click("drop");
    assert_eq!(page.said(1), "rows 2");
    assert!(page.has("own true"));
    assert_eq!(page.errors(), [""; 0]);
}

#[test]
fn model_modifiers_cast_and_leave_the_text_alone() {
    let mut page = page();
    page.write("trim", " ab ");
    assert_eq!(page.input("trim", |i| i.state.value.to_string()), " ab ");
    page.write("number", "1.50");
    assert_eq!(page.input("number", |i| i.state.value.to_string()), "1.50");
    page.click("model");
    assert!(page.has("[ab] number 1.5 [BA]"), "{:?}", page.texts());
}

#[test]
fn hooks_run_around_an_update_and_once_is_once() {
    let mut page = page();
    page.click("melt");
    assert!(page.has("once 0") && page.has("memo 1") && page.has("life 1"));
    assert_eq!(page.said(2), "before 1|updated 1");
    let red = page.all(|t: &Text| (t.value.clone(), format!("{:?}", t.style.layout.width)));
    let red = red
        .into_iter()
        .find(|(_, (value, _))| value == "red")
        .unwrap();
    assert!(red.1.1.contains("33"), "{}", red.1.1);
    assert_eq!(page.errors(), [""; 0]);
}
