//! Styles: what applies to what, theme switches, and who owns them.

use std::sync::Arc;

use nana_ui_core::ThemeAppearance;
use nana_ui_runtime::{LayoutStyle, LengthSpec, StableNodeId};
use serde_json::json;

use super::{Stage, parse};
use crate::{MountedTemplate, Template};

fn layout(stage: &Stage, id: StableNodeId) -> Arc<LayoutStyle> {
    let world = stage.document.context().world();
    Arc::clone(&world.node_style(id).unwrap().layout)
}

fn styled(markup: &str, css: &str) -> Template {
    parse(&format!(
        "<template>{markup}</template><style>{css}</style>"
    ))
    .unwrap_or_else(|found| panic!("{css}: {found:?}"))
}

/// The left padding, in pixels, of every node that shows text.
fn paddings(stage: &Stage, mounted: &MountedTemplate) -> Vec<(String, f32)> {
    let world = stage.document.context().world();
    stage
        .nodes(mounted.roots()[0])
        .into_iter()
        .filter_map(|id| {
            let text = world.text(id).filter(|text| !text.is_empty())?;
            let padding = match layout(stage, id).padding {
                Some(LengthSpec::Px(px)) => px,
                _ => 0.0,
            };
            Some((text.to_owned(), padding))
        })
        .collect()
}

fn padding_of(markup: &str, css: &str) -> f32 {
    let mut stage = Stage::new();
    let mounted = stage.mount(&styled(markup, css), json!({}));
    paddings(&stage, &mounted).last().unwrap().1
}

#[test]
fn rules_cascade() {
    let two = "<Column class=\"out\"><Text class=\"a b\">x</Text></Column>";
    for (css, expected) in [
        (".a { padding: 1px }", 1.0),
        (".c { padding: 1px }", 0.0),
        // Later wins between equals, whatever the order in `class`.
        (".b { padding: 1px } .a { padding: 2px }", 2.0),
        // More specific wins over later.
        (".a.b { padding: 1px } .a { padding: 2px }", 1.0),
        ("Text.a { padding: 1px } .a { padding: 2px }", 1.0),
        (
            ".a { padding: 1px } Text { padding: 2px } * { padding: 3px }",
            1.0,
        ),
        (".out .a { padding: 1px } .a { padding: 2px }", 1.0),
        (".out > .a { padding: 1px }", 1.0),
        (".a > .out { padding: 1px }", 0.0),
        ("Column .a { padding: 1px }", 1.0),
        // Important wins over more specific, and competes with its like.
        (".a { padding: 1px !important } .a.b { padding: 2px }", 1.0),
        (
            ".a { padding: 1px !important } .a.b { padding: 2px !important }",
            2.0,
        ),
        // One rule counts at its most specific selector that matches.
        (".a, .a.b { padding: 1px } .b { padding: 2px }", 1.0),
        (".a { padding: var(--space) }", 6.0),
    ] {
        assert_eq!(padding_of(two, css), expected, "{css}");
    }
}

#[test]
fn a_selector_reaches_through_any_number_of_levels() {
    let deep = format!(
        "{}<Text class=\"x\">t</Text>{}",
        "<Column class=\"a\">".repeat(31),
        "</Column>".repeat(31)
    );
    let chain = |parts: usize, with: &str| {
        format!("{}.x {{ padding: 1px }}", format!(".a{with}").repeat(parts))
    };
    assert_eq!(padding_of(&deep, &chain(31, " ")), 1.0);
    assert_eq!(padding_of(&deep, &chain(31, " > ")), 1.0);
    assert_eq!(padding_of(&deep, &chain(32, " ")), 0.0);
    // The classic trap for a matcher that tries places one by one.
    assert_eq!(padding_of(&deep, &format!(".b {}", chain(30, " "))), 0.0);
    assert_eq!(
        padding_of(&deep, &format!(".a > .b {}", chain(28, " "))),
        0.0
    );
}

#[test]
fn bound_classes_change_an_element_and_those_inside() {
    let template = styled(
        "<Column class=\"card\" :class=\"asset.on ? 'on wide' : ''\">\
         <Text class=\"t\">in</Text>\
         <Text v-for=\"n in asset.list\" :key=\"n\" :class=\"'n' + n\">{{ n }}</Text></Column>",
        ".t { padding: 1px } .on .t { padding: 2px } .n1 { padding: 3px } .card.on .n2 { padding: 4px }",
    );
    let mut stage = Stage::new();
    let list = json!([1, 2]);
    let mounted = stage.mount(&template, json!({ "asset": { "on": false, "list": list } }));
    let expect = |stage: &Stage, expected: [f32; 3]| {
        let found: Vec<f32> = paddings(stage, &mounted).iter().map(|(_, p)| *p).collect();
        assert_eq!(found, expected);
    };
    expect(&stage, [1.0, 3.0, 0.0]);
    for (on, expected) in [
        (true, [2.0, 3.0, 4.0]),
        (false, [1.0, 3.0, 0.0]),
        (true, [2.0, 3.0, 4.0]),
    ] {
        mounted
            .update(json!({ "asset": { "on": on, "list": list } }))
            .unwrap();
        stage.settle();
        expect(&stage, expected);
    }
}

#[test]
fn styles_reach_layout_and_paint() {
    let template = styled(
        "<Column class=\"card\"><Text class=\"t\">x</Text></Column>",
        ".card { width: 120px; height: 60px; padding: 10px; border: 1px solid var(--border-soft);
                 border-radius: var(--radius-sm); background: var(--bg-elev);
                 position: relative; overflow: hidden }
         .t { position: absolute; right: 4px; bottom: 4px; color: #ff0000; font-size: 20px;
              font-weight: 700; background: color-mix(in srgb, var(--accent) 40%, transparent) }",
    );
    let mut stage = Stage::new();
    let mounted = stage.mount(&template, json!({}));
    let nodes = stage.nodes(mounted.roots()[0]);
    let world = stage.document.context().world();
    let card = world.layout_box(nodes[0]).unwrap();
    assert_eq!((card.width, card.height), (120.0, 60.0));
    let badge = world.layout_box(nodes[1]).unwrap();
    assert!((badge.x + badge.width - (card.x + card.width - 5.0)).abs() <= 1.0);
    let text = world.computed_style(nodes[1]).unwrap();
    assert!(text.background.is_some_and(|color| color[3] < 0.5));
    let inherited = &text.inherited;
    assert_eq!(inherited.color.unwrap()[..3], [1.0, 0.0, 0.0]);
}

#[test]
fn theme_switches_are_followed() {
    let css =
        ".t { color: var(--text); background: var(--bg-elev); border: 1px solid var(--accent);
                    border-radius: var(--radius-sm) }";
    let template = styled("<Column><Text class=\"t\">x</Text></Column>", css);
    let mut stage = Stage::new();
    stage.theme(ThemeAppearance::Dark);
    let mounted = stage.mount(&template, json!({}));
    let id = stage.nodes(mounted.roots()[0])[1];
    let colors = |stage: &Stage| {
        let world = stage.document.context().world();
        let style = world.computed_style(id).unwrap();
        (style.inherited.color, style.background, style.border_color)
    };
    let dark = colors(&stage);
    stage.theme(ThemeAppearance::Light);
    let light = colors(&stage);
    assert_ne!(dark.0, light.0);
    assert_ne!(dark.1, light.1);
    assert!(light.1.is_some() && light.2.is_some());
    stage.theme(ThemeAppearance::Dark);
    assert_eq!(colors(&stage), dark);

    // The same as the theme's own colours, not merely different ones.
    let world = stage.document.context().world();
    let surface = nana_ui_core::PaintColor::ThemeRole {
        role: nana_ui_core::SemanticColorRole::Surface,
    };
    assert_eq!(
        dark.1,
        Some(surface.resolve_srgb(world.node_style_model(id)))
    );
}

#[test]
fn styles_stay_in_their_template() {
    let first = styled("<Text class=\"a\">1</Text>", ".a { padding: 1px }");
    let second = styled("<Text class=\"a\">2</Text>", "Text { padding: 2px }");
    let third = super::template("<Text class=\"a\">3</Text>");
    let mut stage = Stage::new();
    for (template, expected) in [(&first, 1.0), (&second, 2.0), (&third, 0.0), (&first, 1.0)] {
        let mounted = stage.mount(template, json!({}));
        assert_eq!(paddings(&stage, &mounted)[0].1, expected);
    }
}

#[test]
fn instances_share_layouts_and_release_them() {
    let template = styled(
        "<Column><Text class=\"a\">1</Text></Column>",
        ".a { padding: 1px; color: var(--text) }",
    );
    let mut stage = Stage::new();
    let mounts: Vec<_> = (0..3).map(|_| stage.mount(&template, json!({}))).collect();
    let layouts: Vec<_> = mounts
        .iter()
        .map(|mounted| layout(&stage, stage.nodes(mounted.roots()[0])[1]))
        .collect();
    assert!(
        layouts
            .windows(2)
            .all(|pair| Arc::ptr_eq(&pair[0], &pair[1]))
    );
    for mounted in mounts {
        stage.unmount(mounted);
    }
}

/// The runtime remembers a few recent layouts to compare against, so the
/// last ones outlive their template for a while. What must hold is that
/// loading more does not keep more.
#[test]
fn reloading_does_not_pile_up_layouts() {
    let mut stage = Stage::new();
    let mut weak = Vec::new();
    let mut kept = |rounds: usize| {
        for round in 0..rounds {
            let css = format!(".a {{ padding: {}px; color: var(--text) }}", round % 1000);
            let template = styled("<Column><Text class=\"a\">1</Text></Column>", &css);
            let mounted = stage.mount(&template, json!({}));
            let id = stage.nodes(mounted.roots()[0])[1];
            weak.push(Arc::downgrade(&layout(&stage, id)));
            stage.unmount(mounted);
        }
        weak.iter().filter(|weak| weak.strong_count() > 0).count()
    };
    let early = kept(100);
    let late = kept(400);
    assert!(
        late <= early && early <= 50,
        "{early} then {late} layouts kept"
    );
}

/// A frame fails as a whole when one box is infinite, so no template may
/// make one.
#[test]
fn extreme_sizes_stay_finite() {
    let mut stage = Stage::new();
    let mut nested = |declarations: &str| {
        let depth = 31;
        let source = format!(
            "<template>{}<Text class=\"a\">x</Text>{}</template>\
             <style>.a {{ position: relative; {declarations} }}</style>",
            "<Column class=\"a\">".repeat(depth),
            "</Column>".repeat(depth),
        );
        let Ok(template) = parse(&source) else {
            return false;
        };
        let parent = stage.parent;
        let mounted = template
            .mount(stage.document.context_mut(), parent, json!({}))
            .unwrap_or_else(|error| panic!("{declarations}: {error}"));
        stage
            .try_settle()
            .unwrap_or_else(|error| panic!("{declarations}: {error}"));
        stage.unmount(mounted);
        true
    };
    let properties = [
        "font-size",
        "width",
        "height",
        "min-width",
        "max-width",
        "padding",
        "margin",
        "gap",
        "letter-spacing",
        "line-height",
        "flex-basis",
        "border-width",
        "border-radius",
        "left",
        "flex-grow",
        "aspect-ratio",
        "z-index",
        "order",
        "flex",
        "inset",
    ];
    let values = [
        "10000px", "200%", "10000em", "10000rem", "10000vw", "-10000px", "-200%", "-10000em",
        "10000", "0.00001", "0", "-10000",
    ];
    let mut accepted = 0;
    for property in properties {
        for value in values {
            accepted += usize::from(nested(&format!("{property}: {value}")));
        }
    }
    assert!(accepted > 100, "only {accepted} accepted");
    // Everything that multiplies, at once.
    for together in [
        "width: 200%; padding: 200%; margin: -200%; min-height: 200%",
        "width: 200%; padding: 200%; margin: 200%; height: 200%; left: 200%; border-width: 10000px",
        "font-size: 10000em; width: 10000em; padding: 10000em; margin: -10000em; line-height: 10000",
        "flex: 10000 10000 200%; padding: 200%; aspect-ratio: 10000; width: 200%",
        "aspect-ratio: 0.00001; width: 200%; margin: -200%; gap: 200%",
    ] {
        assert!(nested(together), "{together}");
    }
    for value in ["10001px", "1e999px", "201%", "-1e30%", "1e300"] {
        assert!(!nested(&format!("width: {value}")), "{value}");
    }
}

#[test]
fn classes_from_data_do_not_grow_the_cache_forever() {
    let css: String = (0..12)
        .map(|bit| format!(".c{bit} {{ padding: {bit}px }}"))
        .collect();
    let template = styled("<Text :class=\"asset.c\">x</Text>", &css);
    let mut stage = Stage::new();
    let mounted = stage.mount(&template, json!({}));
    for value in 0..4096u32 {
        let classes: Vec<String> = (0..12)
            .filter(|bit| value & (1 << bit) != 0)
            .map(|bit| format!("c{bit}"))
            .collect();
        mounted
            .update(json!({ "asset": { "c": classes.join(" ") } }))
            .unwrap();
        stage.document.context_mut().flush_reactive().unwrap();
        let expected = value.checked_ilog2().map_or(0.0, |bit| bit as f32);
        assert_eq!(paddings(&stage, &mounted)[0].1, expected);
    }
    assert!(template.0.styles.cached() <= 1024);
}

/// The engine keeps two kinds of value for the life of the process. None
/// may come out of anything a template can write.
#[test]
fn no_accepted_value_is_kept_for_good() {
    let values = [
        "0",
        "4px",
        "-4px",
        "50%",
        "1.5em",
        "2rem",
        "10vw",
        "auto",
        "none",
        "normal",
        "1",
        "0.5",
        "inherit",
        "bold",
        "red",
        "#1234",
        "transparent",
        "accent",
        "currentcolor",
        "1px solid var(--accent)",
        "1px 2px 3px 4px",
        "var(--space) 4px",
        "var(--radius-sm)",
        "rgb(1 2 3 / 40%)",
        "hsl(10 20% 30%)",
        "oklch(0.5 0.1 20)",
        "color-mix(in srgb, red, blue)",
        "color-mix(in oklch, var(--accent) 20%, var(--text))",
        "color-mix(in srgb, transparent, var(--accent) 20%)",
        "color-mix(in srgb, var(--accent) 20%, transparent 30%)",
        "color-mix(in srgb, var(--accent), var(--text) 30%)",
        "center",
        "row wrap",
        "1 1 0",
        "16 / 9",
        "hidden",
        "absolute",
        "relative",
        "flex",
        "underline",
        "nowrap",
    ];
    let properties = [
        "display",
        "flex",
        "flex-flow",
        "flex-basis",
        "width",
        "max-height",
        "aspect-ratio",
        "inset",
        "left",
        "gap",
        "padding",
        "padding-inline",
        "margin",
        "margin-block",
        "font-size",
        "font-weight",
        "line-height",
        "letter-spacing",
        "text-align",
        "text-decoration",
        "white-space",
        "line-clamp",
        "color",
        "background",
        "border",
        "border-color",
        "border-left",
        "border-width",
        "border-radius",
        "border-top-left-radius",
        "opacity",
        "object-position",
        "overflow",
        "position",
    ];
    let mut accepted = 0;
    let mut stage = Stage::new();
    for property in properties {
        for value in values {
            let source = format!(
                "<template><Text class=\"a\">x</Text></template><style>.a {{ {property}: {value} }}</style>"
            );
            let Ok(template) = parse(&source) else {
                continue;
            };
            accepted += 1;
            let mounted = stage.mount(&template, json!({}));
            let layout = format!("{:?}", layout(&stage, mounted.roots()[0]));
            assert!(
                !layout.contains("ThemePair") && !layout.contains("Calc("),
                "{property}: {value} gives {layout}"
            );
            stage.unmount(mounted);
        }
    }
    assert!(accepted > 150, "only {accepted} accepted");
}
