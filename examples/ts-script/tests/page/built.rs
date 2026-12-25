//! Vue's built-in components, async components, slots with properties of Rust
//! components, and what a template does at its edges. Bound as in a release.

use nana_ui::core::LengthSpec;
use nana_ui::runtime::view::StyledComponent;
use nana_ui::runtime::{Button, StableNodeId, Stack, Text};
use nana_ui_script::Script;

use crate::Stage;

mod bundle {
    include!(concat!(env!("OUT_DIR"), "/built_script.rs"));
}

fn page(name: &str) -> Stage {
    let mut page = Stage::new(Script::builder(bundle::BUNDLE, bundle::CONTROLS));
    page.click(name);
    page
}

impl Stage {
    /// All that the pages said since the last time.
    fn news(&self, seen: &mut usize) -> Vec<String> {
        let texts = self.texts();
        let lines: Vec<_> = texts.last().unwrap().split('|').collect();
        let news = lines[*seen..].iter().map(|line| line.to_string());
        let news = news.filter(|line| !line.is_empty()).collect::<Vec<_>>();
        *seen = lines.len();
        news
    }

    fn at(&self, wanted: &str) -> Option<StableNodeId> {
        let texts = self.all(|text: &Text| text.value.clone());
        let found = texts.into_iter().find(|(_, text)| text == wanted);
        found.map(|(entity, _)| entity.stable_id())
    }

    fn parent(&self, node: StableNodeId) -> StableNodeId {
        let world = self.document.context().world();
        world.node(node).unwrap().parent.unwrap()
    }

    fn labels(&self) -> Vec<String> {
        let all = self.all(|button: &Button| button.label.to_string());
        all.into_iter().map(|(_, label)| label).collect()
    }
}

#[test]
fn kept_components_keep_their_state_and_hear_of_it() {
    let mut page = page("Alive");
    let mut seen = 0;
    assert_eq!(
        page.news(&mut seen),
        ["kept mounted", "kept on", "tab 1 mounted", "tab 1 on"]
    );
    page.click("kept 0");
    page.click("switch");
    // A component of one that is kept hears, too.
    assert_eq!(
        page.news(&mut seen),
        ["kept off", "inner mounted", "inner on"]
    );
    page.click("rename");
    page.click("switch");
    assert_eq!(page.news(&mut seen), ["inner off", "renamed on"]);
    assert!(page.labels().contains(&"renamed 1".to_owned()));
    page.click("switch");
    assert_eq!(page.news(&mut seen), ["renamed off", "inner on"]);

    page.click("tab 1 0");
    page.click("tab 2");
    page.click("tab 1");
    assert!(page.labels().contains(&"tab 1 1".to_owned()));
    page.news(&mut seen);
    // Two at most: the one that showed longest ago goes.
    page.click("tab 3");
    assert_eq!(
        page.news(&mut seen),
        [
            "tab 1 off",
            "tab 2 leaves",
            "tab 2 gone",
            "tab 3 mounted",
            "tab 3 on"
        ]
    );
    page.click("none");
    page.click("tab 1");
    let news = page.news(&mut seen);
    assert!(news.contains(&"tab 3 gone".to_owned()), "{news:?}");
    page.click("tab 3");
    assert!(page.news(&mut seen).contains(&"tab 3 mounted".to_owned()));
    page.click("close");
    let news = page.news(&mut seen);
    for name in ["renamed", "inner"] {
        assert!(news.contains(&format!("{name} gone")), "{news:?}");
    }
    assert_eq!(page.errors(), [""; 0]);
}

#[test]
fn transitions_play_and_teleports_travel() {
    let mut page = page("Moving");
    page.click("open");
    // The old one leaves in its place, the new one enters.
    assert!(page.has("popped") && page.has("folded") && page.has("slid"));
    page.wait(200);
    assert!(page.has("popped") && !page.has("folded"));
    page.click("sort");
    assert!(page.has("row 2"), "it leaves");
    page.wait(300);
    let rows: Vec<_> = page
        .texts()
        .into_iter()
        .filter(|text| text.starts_with("row"))
        .collect();
    assert_eq!(rows, ["row 3", "row 1"]);
    let list = page.parent(page.at("row 3").unwrap());
    let gaps = page.all(|stack: &Stack| StyledComponent::node_style(stack).layout.gap);
    let gap = gaps
        .into_iter()
        .find(|(stack, _)| stack.stable_id() == list);
    assert_eq!(gap.unwrap().1, Some(LengthSpec::Px(7.0)));

    let root = page._view.roots()[0];
    let travels = |page: &Stage| page.parent(page.at("travels 2").unwrap());
    assert_eq!(travels(&page), root);
    page.click("stay");
    assert_ne!(travels(&page), root);
    page.click("put");
    page.click("stay");
    let row = page.parent(page.at("place").unwrap());
    assert_eq!(travels(&page), row);
    page.click("close");
    assert!(page.at("travels 2").is_none());
    assert_eq!(page.errors(), [""; 0]);
}

#[test]
fn async_components_show_when_they_are_there() {
    let mut page = page("Async");
    let mut seen = 0;
    assert!(page.has("waiting") && page.has("loading"));
    assert_eq!(page.news(&mut seen), ["pending"]);
    page.click("two");
    page.wait(300);
    assert!(page.has("loaded") && !page.has("waiting") && !page.has("loading"));
    let news = page.news(&mut seen);
    assert!(news.contains(&"resolved".to_owned()) && news.contains(&"waits mounted".to_owned()));
    page.click("late two");
    assert_eq!(page.news(&mut seen), ["picked true"]);
    assert!(page.has("no such chunk") && page.has("inside two"));
    let errors = page.errors();
    assert!(
        errors.iter().all(|error| error.contains("no such chunk")),
        "{errors:?}"
    );
}

#[test]
fn a_boundary_shows_what_failed_on_either_side() {
    let mut page = page("Failing");
    assert!(page.has("whole") && page.has("fine"));
    page.click("rust");
    assert!(page.has("failed: rust broke"), "{:?}", page.texts());
    page.click("again");
    assert!(page.has("whole") && page.has("fine"), "{:?}", page.texts());
    page.click("script");
    assert!(page.has("failed: script broke"), "{:?}", page.texts());
    page.click("again");
    assert!(page.has("whole") && page.has("fine"), "{:?}", page.texts());
    assert_eq!(page.errors(), [""; 0]);

    // The Rust component fills its slot itself.
    assert!(page.has("a has 1 of 2") && page.has("b has 2 of 2"));
    page.click("join");
    assert!(page.has("a has 1 of 3") && page.has("c has 3 of 3"));
}

#[test]
fn what_cannot_be_read_yet_shows_nothing_and_then_does() {
    let mut page = page("Edges");
    let mut seen = 0;
    page.news(&mut seen);
    assert!(
        !page.has("secret") && page.errors().len() == 3,
        "{:?}",
        page.errors()
    );
    page.click("load");
    // The assignment itself does not throw.
    let news = page.news(&mut seen);
    assert_eq!(news, ["assigned", "ann mounted"]);
    assert!(!page.has("secret") && page.labels().contains(&"ann 0".to_owned()));
    assert!(page.has("0 refs"));
    page.click("rows");
    assert!(page.has("item 1") && page.has("item 2") && page.has("2 refs"));
    assert_eq!(page.errors().len(), 3);
}

#[test]
fn slots_classes_keys_and_the_end_are_as_in_vue() {
    let mut page = page("Edges");
    let mut seen = 0;
    page.news(&mut seen);
    let icons = |page: &Stage| {
        let texts = page.texts();
        texts.iter().filter(|text| *text == "default icon").count()
    };
    // A slot that is passed on and given nothing.
    assert_eq!(icons(&page), 2);
    page.click("icon");
    assert!(icons(&page) == 1 && page.has("own icon"));
    page.click("icon");
    assert_eq!(icons(&page), 2);
    // `active` is Base's own class and its parent's, by whoever gives it.
    let base = page.parent(page.at("base").unwrap());
    let look = page.all(|stack: &Stack| format!("{:?}", StyledComponent::node_style(stack).layout));
    let look = look
        .into_iter()
        .find(|(entity, _)| entity.stable_id() == base);
    let look = look.unwrap().1;
    assert!(look.contains("9.0") && look.contains("5.0"), "{look}");
    // A listener that is not there.
    page.click("pick");
    page.click("key");
    assert_eq!(
        page.news(&mut seen),
        ["keyed leaves", "keyed gone", "keyed mounted"]
    );
    assert!(page.has("say \"hi\""));
    page.click("order");
    // Both are due by the next frame.
    std::thread::sleep(std::time::Duration::from_millis(80));
    page.settle();
    assert_eq!(page.news(&mut seen), ["first", "second"]);
    page.click("close");
    // A parent before its children, while its refs still hold.
    let news = page.news(&mut seen);
    assert_eq!(
        news[..2],
        ["edges leave true", "base leaves true"],
        "{news:?}"
    );
    assert_eq!(page.errors().len(), 3, "{:?}", page.errors());
}
