//! Showing data, following changes, and leaving nothing behind.

use nana_ui_runtime::view::reactive_stats;
use serde_json::json;

use super::{Stage, host, parse, shown, template};
use crate::{DiagnosticKind, InstanceError, Limits, MountError, Template};

#[test]
fn shows_data_and_follows_it() {
    let template = template(
        "<Column>
           <AssetImage :asset=\"asset\" />
           <Text v-if=\"asset.fields.episode\">第 {{ asset.fields.episode }} 集</Text>
           <Text v-else-if=\"asset.rating\">{{ asset.rating }} &amp; up</Text>
           <Text v-else>-</Text>
         </Column>",
    );
    let mut stage = Stage::new();
    let mounted = stage.mount(
        &template,
        json!({ "asset": { "id": "a1", "fields": { "episode": 7 } } }),
    );
    assert_eq!(stage.texts(&mounted), ["image:a1", "第 7 集"]);
    let nodes = stage.shown(&mounted);

    // The same branch keeps its nodes.
    mounted
        .update(json!({ "asset": { "id": "a2", "fields": { "episode": 8 } } }))
        .unwrap();
    stage.settle();
    assert_eq!(stage.texts(&mounted), ["image:a2", "第 8 集"]);
    assert_eq!(stage.shown(&mounted), nodes);

    mounted
        .update(json!({ "asset": { "id": "a2", "rating": 4 } }))
        .unwrap();
    stage.settle();
    assert_eq!(stage.texts(&mounted), ["image:a2", "4 & up"]);
    mounted.update(json!({})).unwrap();
    stage.settle();
    assert_eq!(stage.texts(&mounted), ["image:none", "-"]);
}

#[test]
fn an_update_touches_only_what_changed() {
    let template = template(
        "<Column><Text>{{ asset.a }}</Text><Text>{{ asset.b }}</Text>\
         <Progress :value=\"asset.c\" max=\"2\" /></Column>",
    );
    let mut stage = Stage::new();
    let mounted = stage.mount(&template, json!({ "asset": { "a": 1, "b": 1, "c": 1 } }));
    let patched = |stage: &mut Stage, data| {
        let before = reactive_stats();
        mounted.update(data).unwrap();
        stage.settle();
        let after = reactive_stats();
        (
            after.effects_run - before.effects_run,
            after.nodes_patched - before.nodes_patched,
        )
    };
    let (_, nodes) = patched(&mut stage, json!({ "asset": { "a": 1, "b": 2, "c": 1 } }));
    assert_eq!(nodes, 1);
    // Equal data runs nothing.
    let (effects, nodes) = patched(&mut stage, json!({ "asset": { "a": 1, "b": 2, "c": 1 } }));
    assert_eq!((effects, nodes), (0, 0));
}

#[test]
fn rows_follow_their_keys() {
    let template = template(
        "<Column><Row v-for=\"(tag, i) in asset.tags\" :key=\"tag.id\">\
         <Text>{{ i }}:{{ tag.name }}</Text>\
         <Text v-for=\"part in tag.parts\" :key=\"part\">{{ tag.id }}/{{ part }}</Text>\
         </Row></Column>",
    );
    let mut stage = Stage::new();
    let tag = |id: u32, name: &str| json!({ "id": id, "name": name, "parts": ["x", "y"] });
    let mounted = stage.mount(
        &template,
        json!({ "asset": { "tags": [tag(1, "a"), tag(2, "b"), tag(3, "c")] } }),
    );
    let rows = |stage: &Stage| {
        let world = stage.document.context().world();
        world.node(stage.shown(&mounted)[0]).unwrap().children
    };
    let before = rows(&stage);
    assert_eq!(
        stage.texts(&mounted),
        [
            "0:a", "1/x", "1/y", "1:b", "2/x", "2/y", "2:c", "3/x", "3/y"
        ]
    );

    // Moved, renamed and removed: the rows that stay are the same nodes.
    mounted
        .update(json!({ "asset": { "tags": [tag(3, "c"), tag(1, "A"), tag(4, "d")] } }))
        .unwrap();
    stage.settle();
    let after = rows(&stage);
    assert_eq!(after[..2], [before[2], before[0]]);
    assert!(!before.contains(&after[2]));
    assert_eq!(
        stage.texts(&mounted),
        [
            "0:c", "3/x", "3/y", "1:A", "1/x", "1/y", "2:d", "4/x", "4/y"
        ]
    );
    mounted
        .update(json!({ "asset": { "tags": null } }))
        .unwrap();
    stage.settle();
    assert_eq!(rows(&stage), []);
    assert!(template.take_warnings().is_empty());
}

#[test]
fn bad_keys_and_lists_are_told_once() {
    let markup =
        "<Column>\n<Text v-for=\"tag in asset.tags\" :key=\"tag.id\">{{ tag.n }}</Text></Column>";
    let template = template(markup);
    let mut stage = Stage::new();
    let mounted = stage.mount(
        &template,
        json!({ "asset": { "tags": [{ "id": 1, "n": "a" }, { "id": 1, "n": "b" }, { "n": "c" }] } }),
    );
    // A second row of the same key cannot be told apart, so it is left out;
    // one without a key goes by its place.
    assert_eq!(stage.texts(&mounted), ["a", "c"]);
    mounted
        .update(json!({ "asset": { "tags": "text" } }))
        .unwrap();
    stage.settle();
    assert_eq!(stage.texts(&mounted), Vec::<String>::new());
    let found = template.take_warnings();
    let places: Vec<_> = found
        .iter()
        .map(|found| (found.line, found.column))
        .collect();
    assert_eq!(places, [(2, 39), (2, 21)], "{found:?}");
}

#[test]
fn wrong_types_use_the_default_and_warn_once() {
    let template = template(
        "<Column><Progress :value=\"asset.name\" :max=\"asset.max\" />\
         <Text>{{ asset.tags }}{{ asset.name * 2 }}</Text>\
         <AssetImage :asset=\"asset\" :fit=\"asset.name\" /></Column>",
    );
    let mut stage = Stage::new();
    let data = |name: &str| json!({ "asset": { "id": "a", "name": name, "tags": [1] } });
    let mut mounts = Vec::new();
    for at in 0..20 {
        mounts.push(stage.mount(&template, data(&format!("n{at}"))));
    }
    mounts[0].update(data("again")).unwrap();
    stage.settle();
    assert_eq!(stage.texts(&mounts[0]), ["image:a"]);
    let found = template.take_warnings();
    // `fit` is never read by the component, so it has nothing to say.
    assert_eq!(found.len(), 3, "{found:?}");
    assert!(found.iter().all(|found| found.kind == DiagnosticKind::Type));
    assert!(template.take_warnings().is_empty());
}

#[test]
fn a_component_is_built_once_and_followed() {
    use crate::{AllowList, Attr, Component};
    use nana_ui_runtime::view::{IntoView, text};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let built = Arc::new(AtomicUsize::new(0));
    let mut allow = AllowList::new();
    allow.data("asset").unwrap();
    let counter = Arc::clone(&built);
    allow
        .component(
            Component::new("Badge", move |props| {
                counter.fetch_add(1, Ordering::Relaxed);
                let (bold, size) = (props.get("bold"), props.get("size"));
                text(props.get("label").map(move |label| {
                    let bold = bold.with(|bold| bold == &json!(true));
                    let size = size.with(|size| size.as_f64());
                    format!("{}|{bold}|{size:?}", label.as_str().unwrap_or("?"))
                }))
                .into_any()
            })
            .attr(Attr::text("label").default_value("none"))
            .attr(Attr::bool("bold"))
            .attr(Attr::number("size").default_value(3)),
        )
        .unwrap();
    let source = "<template><Badge :label=\"asset.n\" bold :size=\"asset.s\"/></template>";
    let template = Template::parse(source, &Limits::default(), &allow).unwrap();
    let mut stage = Stage::new();
    let mounted = stage.mount(&template, json!({ "asset": { "n": 5, "s": 1.5 } }));
    assert_eq!(stage.texts(&mounted), ["5|true|Some(1.5)"]);
    mounted.update(json!({ "asset": { "s": "x" } })).unwrap();
    stage.settle();
    assert_eq!(stage.texts(&mounted), ["none|true|Some(3.0)"]);
    assert_eq!(built.load(Ordering::Relaxed), 1);
}

#[test]
fn text_keeps_the_spaces_that_mean_something() {
    let show = |markup: &str| {
        let template = template(markup);
        let mut stage = Stage::new();
        let mounted = stage.mount(&template, json!({ "asset": { "n": 1 } }));
        stage.texts(&mounted)
    };
    assert_eq!(
        show("<Text>\n   one\n   two {{ asset.n }}  &lt;b&gt; &copy; 3 < 4 &nbsp;\n</Text>"),
        ["one two 1 <b> &copy; 3 < 4 \u{a0}"]
    );
    assert_eq!(show("<Text>a<!-- b -->c</Text>"), ["ac"]);
    let inline = show(
        "<Inline>\n  at {{ asset.n }} <Text>b</Text> of\n  <Text v-if=\"asset.no\">x</Text>\n  \
         <Text v-else>y</Text>\n</Inline>",
    );
    assert_eq!(inline[0], "at 1 \u{fffc} of \u{fffc}");
    assert_eq!(inline[1..], ["b", "y"]);
}

#[test]
fn an_instance_stays_under_the_node_limit() {
    let limits = Limits {
        nodes: 10,
        ..Limits::default()
    };
    let source = "<template><Column><Row v-for=\"a in asset.a\" :key=\"a.id\">\
                  <Text v-for=\"b in a.b\" :key=\"b\">{{ b }}</Text></Row></Column></template>";
    let template = Template::parse(source, &limits, &host()).unwrap();
    let data = |rows: u32, cells: u32| {
        let cells: Vec<u32> = (0..cells).collect();
        let rows: Vec<_> = (0..rows)
            .map(|id| json!({ "id": id, "b": cells }))
            .collect();
        json!({ "asset": { "a": rows } })
    };
    assert_eq!(template.node_count(&data(3, 2)), 10);
    let mut stage = Stage::new();
    let mounted = stage.mount(&template, data(3, 2));
    assert_eq!(stage.shown(&mounted).len(), 10);

    // Refused as a whole: what is shown stays.
    let over = InstanceError::TooManyNodes { limit: 10 };
    assert_eq!(mounted.update(data(2, 9)), Err(over));
    stage.settle();
    assert_eq!(stage.shown(&mounted).len(), 10);
    let parent = stage.parent;
    assert!(matches!(
        template.mount(stage.document.context_mut(), parent, data(1000, 1000)),
        Err(MountError::Instance(error)) if error == over
    ));
    // Counting stops at the limit, not at the end of the data.
    assert_eq!(template.node_count(&data(1000, 1000)), 11);
}

#[test]
fn counts_what_it_mounts() {
    for markup in [
        "<Column><Text>a</Text><Row><Progress/><AssetImage/></Row></Column>",
        "<Column><Text v-if=\"asset.n\">a</Text><Row v-else><Text>b</Text></Row></Column>",
        "<Inline>a <Text>b</Text> <Text v-if=\"asset.no\">c</Text></Inline>",
    ] {
        let template = template(markup);
        let data = json!({ "asset": { "n": 1 } });
        let mut stage = Stage::new();
        let mounted = stage.mount(&template, data.clone());
        assert_eq!(
            stage.shown(&mounted).len(),
            template.node_count(&data),
            "{markup}"
        );
    }
}

#[test]
fn unmounting_leaves_nothing() {
    let source = "<template><Column :class=\"asset.kind\"><Text v-if=\"asset.n\">{{ asset.n }}</Text>\
                  <Text v-for=\"t in asset.tags\" :key=\"t\" class=\"t\">{{ t }}</Text></Column></template>\
                  <style>.big .t { padding: 4px } .t { color: var(--text) }</style>";
    let data = json!({ "asset": { "kind": "big", "n": 1, "tags": ["a", "b"] } });
    let mut stage = Stage::new();
    let count = |stage: &Stage| {
        let live = reactive_stats();
        (
            live.signals,
            live.effects,
            live.scopes,
            stage.nodes(stage.parent).len(),
        )
    };
    let before = count(&stage);
    let mut weak = Vec::new();
    for _ in 0..50 {
        // Load, show twice, change, take away: a plugin's whole life.
        let template = parse(source).unwrap();
        let mounts = [
            stage.mount(&template, data.clone()),
            stage.mount(&template, data.clone()),
        ];
        assert!(count(&stage) > before);
        mounts[0]
            .update(json!({ "asset": { "kind": "small" } }))
            .unwrap();
        stage.settle();
        for mounted in mounts {
            stage.unmount(mounted);
        }
        weak.push(std::sync::Arc::downgrade(&template.0));
    }
    assert_eq!(count(&stage), before);
    let kept = weak.iter().filter(|weak| weak.strong_count() > 0).count();
    assert_eq!(kept, 0, "templates outlive their last use");
}

#[test]
fn an_unmounted_instance_says_so() {
    use crate::Instance;
    let template = template("<Text>{{ asset.n }}</Text>");
    let mut stage = Stage::new();
    let parent = stage.parent;
    let mut kept = None;
    let view = stage
        .document
        .context_mut()
        .mount_view(parent, || {
            let instance = Instance::new(&template, json!({})).unwrap();
            kept.insert(instance).view()
        })
        .unwrap();
    view.unmount(stage.document.context_mut()).unwrap();
    let kept = kept.unwrap();
    assert_eq!(
        kept.update(json!({ "asset": 1 })),
        Err(InstanceError::Unmounted)
    );
}

#[test]
fn long_text_is_cut() {
    let long = "字".repeat(40_000);
    let data = json!({ "asset": { "n": long } });
    assert!(shown("asset.n", data.clone()).len() <= 64 * 1024);
    // Joining does not multiply it either.
    assert_eq!(shown("asset.n + asset.n", data), "");
}

#[test]
fn a_filling_view_takes_the_space_it_is_given() {
    use nana_ui_runtime::LengthSpec;
    use nana_ui_runtime::view::{IntoView, column};
    let template = super::parse(
        "<template><Column class=\"all\"><Text>a</Text></Column></template>
         <style>.all { width: 100%; height: 100% }</style>",
    )
    .unwrap();
    let mut stage = Stage::new();
    let id = stage.parent;
    let card = stage
        .document
        .context_mut()
        .mount_view(id, || {
            let filling = crate::Instance::new(&template, json!({})).unwrap();
            column()
                .width(LengthSpec::Px(120.0))
                .height(LengthSpec::Px(80.0))
                .children(vec![filling.filling_view()])
                .into_any()
        })
        .unwrap();
    stage.settle();
    let root = stage.nodes(card.roots()[0])[2];
    let bounds = stage.document.context().world().layout_box(root).unwrap();
    assert_eq!((bounds.width, bounds.height), (120.0, 80.0));
}
