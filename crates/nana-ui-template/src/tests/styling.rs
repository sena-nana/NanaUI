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
        .shown(mounted)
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
        "<Column class=\"a\">".repeat(11),
        "</Column>".repeat(11)
    );
    let chain = |parts: usize, with: &str| {
        format!("{}.x {{ padding: 1px }}", format!(".a{with}").repeat(parts))
    };
    assert_eq!(padding_of(&deep, &chain(3, " ")), 1.0);
    assert_eq!(padding_of(&deep, &chain(3, " > ")), 1.0);
    assert_eq!(padding_of(&deep, &format!(".b {}", chain(2, " "))), 0.0);
    assert_eq!(
        padding_of(&deep, &format!(".a > .b {}", chain(1, " "))),
        0.0
    );
    // `.o` is the parent of the second level only: a `.a` between must be
    // found further in, not at the first place that fits.
    let mixed = "<Column class=\"o\"><Column class=\"a\"><Column class=\"a\">\
                 <Column class=\"b\"><Text class=\"x\">t</Text></Column>\
                 </Column></Column></Column>";
    assert_eq!(
        padding_of(mixed, ".o > .a .x { padding: 1px }"),
        1.0,
        "the nearest `.a` is not the child of `.o`"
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
    let nodes = stage.shown(&mounted);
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
    let id = stage.shown(&mounted)[1];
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
        .map(|mounted| layout(&stage, stage.shown(mounted)[1]))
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
            let id = stage.shown(&mounted)[1];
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
        let depth = 11;
        let source = format!(
            "<template>{}<Text class=\"a\">x</Text>{}</template>\
             <style>.a {{ {declarations} }}</style>",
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
        "2000px", "200px", "100px", "100%", "20em", "12.5rem", "5em", "-1em", "1000", "10", "0.1",
        "0.00001", "0", "-1000",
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
        "width: 100%; padding: 2000px; margin: 2000px; min-height: 2000px",
        "font-size: 200px; width: 20em; padding: 20em; margin: 20em; gap: 20em; line-height: 10",
        "position: relative; left: 100%; top: 2000px; border-width: 2000px; height: 100%",
        "flex: 1000 1000 100%; padding: 20em; aspect-ratio: 10; width: 100%",
        "aspect-ratio: 0.1; width: 100%; margin: 20em; gap: 2000px",
    ] {
        assert!(nested(together), "{together}");
    }
    for refused in [
        "width: 2001px",
        "width: 1e999px",
        "width: 101%",
        "width: 20.1em",
        "width: 10vw",
        "width: 1in",
        "width: -1px",
        "font-size: 201px",
        "font-size: 13rem",
        "font-size: 1em",
        "font-size: 120%",
        "font-size: larger",
        "font-size: 0",
        "margin: 5%",
        "margin: -1px",
        "margin-left: -0.1em",
        "padding: 1px 5%",
        "min-width: 100%",
        "min-height: 1%",
        "gap: 10%",
        "left: -1px",
        "inset: 0 -4px",
        "z-index: 11",
        "z-index: -1",
        "aspect-ratio: 1 / 11",
        "aspect-ratio: 1 / 0",
        "aspect-ratio: 0",
        "align-items: baseline",
        "align-self: last baseline",
        "letter-spacing: -30px",
    ] {
        assert!(!nested(refused), "{refused}");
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
            let parent = stage.parent;
            let mounted = template
                .mount(stage.document.context_mut(), parent, json!({}))
                .unwrap_or_else(|error| panic!("{property}: {value}: {error}"));
            stage.settle();
            let layout = format!("{:?}", layout(&stage, stage.shown(&mounted)[0]));
            assert!(
                !layout.contains("ThemePair") && !layout.contains("Calc("),
                "{property}: {value} gives {layout}"
            );
            stage.unmount(mounted);
        }
    }
    assert!(accepted > 150, "only {accepted} accepted");
}
