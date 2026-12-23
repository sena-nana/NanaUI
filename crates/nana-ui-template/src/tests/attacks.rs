//! Files that pass every check of their own yet would hurt the host: hang
//! it, fail its frames, fill its memory or paint outside their place.

use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};

use super::interactions::{active, parse_active};
use super::{Stage, file, parse};
use crate::limits::HARD_TAG_DEPTH;
use crate::{DiagnosticKind, InstanceError, Limits, MountError, Template};

/// Run `work` on its own thread and fail when it takes longer than `limit`.
/// The debug build is slow; what this catches takes minutes.
fn within<T: Send + 'static>(limit: Duration, work: impl FnOnce() -> T + Send + 'static) -> T {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || send.send(work()));
    receive
        .recv_timeout(limit)
        .expect("took too long, or panicked")
}

fn with_css(markup: &str, css: &str) -> String {
    format!("{}<style>{css}</style>", file(markup))
}

/// Refused at parse time, or shown without failing the frame.
fn refused_or_shown(source: &str, data: Value) {
    let Ok(template) = parse(source) else { return };
    let mut stage = Stage::new();
    let parent = stage.parent;
    let context = stage.document.context_mut();
    let mounted = match template.mount(context, parent, data) {
        Ok(mounted) => mounted,
        Err(MountError::Instance(_)) => return,
        // A host's own commit would have failed the same way.
        Err(MountError::Framework(error)) => panic!("{source}: {error}"),
    };
    for _ in 0..2 {
        stage
            .try_settle()
            .unwrap_or_else(|error| panic!("{source}: {error}"));
    }
    drop(mounted);
}

#[test]
fn nothing_inside_inline_can_fail_the_frame() {
    let declarations = [
        "height: 50%",
        "height: 100%",
        "min-height: 50%",
        "max-height: 50%",
        "aspect-ratio: 1",
        "aspect-ratio: 2; width: 100%",
        "position: absolute",
        "position: absolute; left: 0; height: 50%",
        "display: flex; height: 100%",
    ];
    for css in declarations {
        for markup in [
            "<Inline>a<Text class=\"p\">x</Text></Inline>",
            "<Inline>a<Text :class=\"asset.c\">x</Text></Inline>",
            "<Inline>a<Column><Text class=\"p\"/></Column></Inline>",
            "<Inline>a<Column class=\"p\"><Text>x</Text></Column></Inline>",
            "<Inline>a<Row v-if=\"true\"><Text :class=\"asset.c\"/></Row></Inline>",
            "<Inline>a<Text v-for=\"n in asset.n\" :key=\"n\" class=\"p\">{{ n }}</Text></Inline>",
            "<Column class=\"p\"><Inline class=\"p\">a<Text>x</Text></Inline></Column>",
        ] {
            let source = with_css(markup, &format!(".p {{ {css} }}"));
            refused_or_shown(&source, json!({ "asset": { "c": "p", "n": [1, 2] } }));
        }
    }
}

#[test]
fn layout_does_not_grow_with_every_level() {
    within(Duration::from_secs(60), || {
        let row = "<Row class=\"r\">";
        let column = "<Column class=\"c\">";
        let source = with_css(
            &format!(
                "{}<Text>x</Text>{}",
                format!("{row}{column}").repeat(9),
                "</Column></Row>".repeat(9)
            ),
            ".r { align-items: baseline } \
             .c { min-width: 100%; min-height: 100%; margin: 5% }",
        );
        refused_or_shown(&source, json!({}));
    });
}

#[test]
fn repeated_classes_do_not_multiply() {
    within(Duration::from_secs(30), || {
        let rules =
            ".a{color:red}".repeat(400) + &format!("{}{{color:red}}", ".a,".repeat(1_500) + ".a");
        let source = with_css(
            &format!("<Text class=\"{}\">x</Text>", "a ".repeat(115_000)),
            &rules,
        );
        assert!(parse(&source).is_ok(), "one class is one class");
    });
}

#[test]
fn matching_has_a_budget() {
    within(Duration::from_secs(30), || {
        let classes: String = (0..10_000).map(|at| format!("k{at} ")).collect();
        let selectors = format!("{}.z Text{{color:red}}", ".z Text,".repeat(1_999));
        let texts = "<Text>x</Text>".repeat(400);
        let source = with_css(
            &format!("<Column class=\"{classes}\">{texts}</Column>"),
            &selectors,
        );
        let found = parse(&source).err().unwrap();
        assert!(found.iter().any(|one| one.kind == DiagnosticKind::Limit));

        // The same by way of the data.
        let source = with_css(
            &format!("<Column :class=\"asset.c\">{texts}</Column>"),
            &selectors,
        );
        if let Ok(template) = parse(&source) {
            let mut stage = Stage::new();
            let parent = stage.parent;
            let context = stage.document.context_mut();
            let _ = template.mount(context, parent, json!({ "asset": { "c": classes } }));
        }
    });
}

#[test]
fn what_is_not_shown_still_counts() {
    let chains = "<Text v-if=\"asset.no\">x</Text>".repeat(100);
    let source = file(&format!(
        "<Column><Column v-for=\"n in asset.list\" :key=\"n\">{chains}</Column></Column>"
    ));
    let limits = Limits {
        nodes: 40,
        ..Limits::default()
    };
    let template = Template::parse(&source, &limits, &super::host()).unwrap();
    let mut stage = Stage::new();
    let parent = stage.parent;
    let list: Vec<u32> = (0..30).collect();
    let error = template
        .mount(
            stage.document.context_mut(),
            parent,
            json!({ "asset": { "list": list } }),
        )
        .err()
        .expect("3000 hidden conditions were accepted");
    drop(error);
}

#[test]
fn huge_text_with_huge_margins_stays_finite() {
    for size in ["10000px", "10000em", "200%", "200px"] {
        for more in [
            "margin: 200%",
            "margin: 200%; height: 10000em",
            "height: 20em",
        ] {
            let source = with_css(
                &format!(
                    "{}<Text class=\"a\">x</Text>{}",
                    "<Row class=\"a\">".repeat(30),
                    "</Row>".repeat(30)
                ),
                &format!(".a {{ font-size: {size}; {more} }}"),
            );
            refused_or_shown(&source, json!({}));
        }
    }
}

#[test]
fn text_of_one_instance_has_a_limit() {
    let source =
        file("<Column><Text v-for=\"(t, i) in asset.list\" :key=\"i\">{{ t }}</Text></Column>");
    let template = parse(&source).unwrap();
    let mut stage = Stage::new();
    let parent = stage.parent;
    let list = vec!["长 ".repeat(15_000); 39];
    assert!(
        template
            .mount(
                stage.document.context_mut(),
                parent,
                json!({ "asset": { "list": list } }),
            )
            .is_err()
    );
}

/// `view` after the scope of the instance has gone shows nothing.
#[test]
fn an_instance_outliving_its_scope_shows_nothing() {
    use nana_ui_runtime::view::{IntoView, column};
    let template = super::template("<Text>{{ asset.a }}</Text>");
    let mut stage = Stage::new();
    let id = stage.parent;
    let mut kept = None;
    let first = stage
        .document
        .context_mut()
        .mount_view(id, || {
            let instance = crate::Instance::new(&template, json!({})).unwrap();
            kept = Some(instance.clone());
            instance.view()
        })
        .unwrap();
    first.unmount(stage.document.context_mut()).unwrap();
    let kept = kept.unwrap();
    assert_eq!(kept.update(json!({})), Err(InstanceError::Unmounted));
    stage
        .document
        .context_mut()
        .mount_view(id, || column().children(vec![kept.view()]).into_any())
        .unwrap();
    stage.settle();
}

#[test]
fn many_attributes_are_refused_quickly() {
    within(Duration::from_secs(5), || {
        let many: String = (0..30_000).map(|at| format!("a{at} ")).collect();
        let found = parse(&file(&format!("<Text {many}/>"))).err().unwrap();
        assert!(found.iter().any(|one| one.kind == DiagnosticKind::Limit));
    });
}

#[test]
fn bare_role_names_are_not_colours() {
    for css in [
        "color: accent",
        "background: Surface",
        "border: 1px solid border-soft",
        "color: color-mix(in srgb, accent, transparent)",
        "border-left-color: danger",
    ] {
        let found = parse(&with_css(
            "<Text class=\"a\">x</Text>",
            &format!(".a {{ {css} }}"),
        ))
        .err()
        .unwrap_or_else(|| panic!("accepted {css}"));
        assert_eq!(found[0].kind, DiagnosticKind::UnknownVariable, "{css}");
    }
}

/// Every way a host can give its component a width of its own, against
/// every way a template can.
#[test]
fn the_template_has_the_last_word_on_styles() {
    use crate::{AllowList, Attr, Component};
    use nana_ui_runtime::LengthSpec;
    use nana_ui_runtime::view::{IntoView, column};

    let mut allow = AllowList::new();
    allow.data("asset").unwrap();
    allow
        .component(
            Component::new("Bar", |props| {
                let width = props
                    .get("w")
                    .map(|width| Some(LengthSpec::Px(width.as_f64().unwrap_or(0.0) as f32)));
                props
                    .style(column().height(8.0), |bar| bar.width(width))
                    .into_any()
            })
            .attr(Attr::number("w")),
        )
        .unwrap();
    allow
        .component(Component::new("Fixed", |props| {
            props.style(column().width(50.0), |bar| bar).into_any()
        }))
        .unwrap();
    let show = |markup: &str| {
        let source = with_css(markup, ".wide { width: 100px } .tall { height: 30px }");
        Template::parse(&source, &Limits::default(), &allow).unwrap()
    };
    let data = |w: u32, c: &str| json!({ "asset": { "w": w, "c": c } });
    let mut stage = Stage::new();
    let check = |stage: &mut Stage, markup: &str, steps: &[(u32, &str, (f32, f32))]| {
        let template = show(&format!("<Column>{markup}</Column>"));
        let mounted = stage.mount(&template, data(steps[0].0, steps[0].1));
        for (w, classes, expected) in steps {
            mounted.update(data(*w, classes)).unwrap();
            stage.settle();
            let id = stage.shown(&mounted)[1];
            let found = stage.document.context().world().layout_box(id).unwrap();
            assert_eq!(
                (found.width, found.height),
                *expected,
                "{markup} at {w}, {classes:?}"
            );
        }
        stage.unmount(mounted);
    };
    check(
        &mut stage,
        "<Bar :w=\"asset.w\" class=\"wide\"/>",
        &[(40, "", (100.0, 8.0)), (60, "", (100.0, 8.0))],
    );
    // What the template leaves alone keeps following the host, also while
    // another class covers it.
    check(
        &mut stage,
        "<Bar :w=\"asset.w\" :class=\"asset.c\"/>",
        &[
            (40, "", (40.0, 8.0)),
            (60, "", (60.0, 8.0)),
            (60, "tall", (60.0, 30.0)),
            (70, "tall", (70.0, 30.0)),
            (70, "wide tall", (100.0, 30.0)),
            (100, "wide", (100.0, 8.0)),
            (100, "", (100.0, 8.0)),
            (80, "wide", (100.0, 8.0)),
            (90, "wide", (100.0, 8.0)),
            (90, "", (90.0, 8.0)),
        ],
    );
    check(
        &mut stage,
        "<Fixed class=\"wide tall\"/>",
        &[(0, "", (100.0, 30.0))],
    );
    check(
        &mut stage,
        "<Fixed :class=\"asset.c\"/>",
        &[
            (0, "wide", (100.0, 0.0)),
            (0, "", (50.0, 0.0)),
            (0, "tall", (50.0, 30.0)),
        ],
    );
}

#[test]
fn a_template_paints_only_in_its_place() {
    let source = with_css(
        "<Column class=\"box\"><Text class=\"out\">x</Text></Column>",
        ".box { position: relative; width: 50px; height: 20px; z-index: 10 } \
         .out { position: absolute; left: 100%; top: 100px; width: 40px; height: 40px; \
                background: red; z-index: 10 }",
    );
    let template = parse(&source).unwrap();
    let mut stage = Stage::new();
    let mounted = stage.mount(&template, json!({}));
    let world = stage.document.context().world();
    let frame = mounted.roots()[0];
    let layout = &world.node_style(frame).unwrap().layout;
    assert!(layout.creates_paint_stacking_context() && layout.z_index.is_none());
    let place = world.layout_box(frame).unwrap();
    assert_eq!(place.height, 20.0);
    let out = stage.shown(&mounted)[1];
    let found = world.layout_box(out).unwrap();
    assert!(found.y >= place.y + place.height, "the case is outside");
    let scene = stage.document.scene();
    let drawn: Vec<_> = scene
        .primitives()
        .filter(|drawn| drawn.node == out)
        .collect();
    assert!(!drawn.is_empty());
    for drawn in drawn {
        assert!(
            drawn
                .clips
                .iter()
                .any(|clip| clip.bounds.height <= place.height),
            "{:?} is not cut to {place:?}",
            drawn.clips
        );
    }
}

/// The same limit for classes that come from data, noted once.
#[test]
fn classes_from_data_are_cut() {
    let source = with_css(
        "<Text :class=\"asset.c\">x</Text>",
        ".k0 { padding: 1px } .last { padding: 2px }",
    );
    let template = parse(&source).unwrap();
    let mut stage = Stage::new();
    let names: String = (0..40).map(|at| format!("k{at} ")).collect();
    let mounted = stage.mount(
        &template,
        json!({ "asset": { "c": format!("{names} last") } }),
    );
    let layout = |stage: &Stage| {
        let id = stage.shown(&mounted)[0];
        let world = stage.document.context().world();
        format!("{:?}", world.node_style(id).unwrap().layout.padding)
    };
    assert!(layout(&stage).contains("1.0"), "{}", layout(&stage));
    assert_eq!(template.take_warnings().len(), 1);
    let repeated = format!("{}last", "k1 ".repeat(200));
    mounted
        .update(json!({ "asset": { "c": repeated } }))
        .unwrap();
    stage.settle();
    assert!(layout(&stage).contains("2.0"), "{}", layout(&stage));
}

#[test]
fn every_new_ceiling_is_named() {
    let limit = |source: String| {
        let found = parse(&source)
            .err()
            .unwrap_or_else(|| panic!("accepted {source:.80}"));
        assert_eq!(
            found[0].kind,
            DiagnosticKind::Limit,
            "{source:.80}: {found:?}"
        );
    };
    let names: String = (0..33).map(|at| format!("k{at} ")).collect();
    limit(file(&format!("<Text class=\"{names}\">x</Text>")));
    limit(file(&format!("<Text>{}</Text>", "x".repeat(4_097))));
    limit(with_css(
        "<Text>x</Text>",
        &format!(".a {{ {} }}", "color: red;".repeat(65)),
    ));
    let attributes: String = (0..65).map(|at| format!("a{at} ")).collect();
    let found = parse(&file(&format!("<Text {attributes}/>")))
        .err()
        .unwrap();
    assert!(
        found
            .iter()
            .any(|found| found.kind == DiagnosticKind::Limit)
    );
    limit(file(&format!(
        "<Column>{}</Column>",
        format!("<Text>{}</Text>", "x".repeat(4_000)).repeat(9)
    )));
    for css in [".a .a .a .a .b { color: red }", ".a.b.c.d.e { color: red }"] {
        let found = parse(&with_css("<Text>x</Text>", css)).err().unwrap();
        assert_eq!(found[0].kind, DiagnosticKind::Style, "{css}");
    }
}

/// Styles the checks accept, drawn at random over every property, one or two
/// elements repeated as deep as any configuration allows: the frame must
/// settle, and soon. Fixed seeds, so a failure repeats.
#[test]
fn accepted_styles_lay_out_in_time() {
    let rounds: u64 = std::env::var("TEMPLATE_FUZZ")
        .ok()
        .and_then(|rounds| rounds.parse().ok())
        .unwrap_or(150);
    let first: u64 = std::env::var("TEMPLATE_FUZZ_SEED")
        .ok()
        .and_then(|seed| seed.parse().ok())
        .unwrap_or(0);
    let mut slowest = (0, String::new());
    for seed in first..first + rounds {
        let source = random_layout(seed);
        let limits = Limits {
            tag_depth: usize::MAX,
            ..Limits::default()
        };
        let template = Template::parse(&source, &limits, &active())
            .unwrap_or_else(|found| panic!("seed {seed}: {source}: {found:?}"));
        let started = std::time::Instant::now();
        let tried = source.clone();
        within(Duration::from_secs(20), move || {
            let mut stage = Stage::new();
            let parent = stage.parent;
            template
                .mount(stage.document.context_mut(), parent, rows())
                .unwrap_or_else(|error| panic!("seed {seed}: {tried}: {error}"));
            stage.settle();
            stage.settle();
        });
        let took = started.elapsed().as_millis();
        if took > slowest.0 {
            slowest = (took, format!("seed {seed}: {source}"));
        }
    }
    // Hundreds of times what a plain template of the size takes, and still
    // far below what growing with every level would.
    assert!(slowest.0 < 2_000, "{} ms: {}", slowest.0, slowest.1);
    if first > 0 {
        println!("{} ms: {}", slowest.0, slowest.1);
    }
}

/// Every control that is not text, each of `class`.
fn every_control(class: &str) -> String {
    let choices = "options='[\"one\", \"two\"]'";
    [
        "<Button label=\"Go\"".to_owned(),
        "<TextInput value=\"x\"".to_owned(),
        "<TextArea value=\"x y\"".to_owned(),
        "<Switch label=\"On\"".to_owned(),
        format!("<Select value=\"one\" {choices}"),
        format!("<Segmented value=\"one\" {choices}"),
        "<Slider value=\"3\" label=\"Size\"".to_owned(),
        "<Progress value=\"0.5\"".to_owned(),
        "<Table columns='[\"a\", { \"key\": \"b\", \"width\": 50 }]' :rows=\"asset.rows\""
            .to_owned(),
    ]
    .map(|tag| format!("{tag} class=\"{class}\"/>"))
    .concat()
        + &format!(
            "<VirtualList row-height=\"20\" class=\"{class}\">\
             <Text v-for=\"r in asset.rows\" :key=\"r.a\">{{{{ r.a }}}}</Text></VirtualList>\
             <Scroll class=\"{class}\"><Text>in it</Text></Scroll>"
        )
}

fn rows() -> Value {
    let rows: Vec<_> = (0..40).map(|n| json!({ "a": n, "b": "x" })).collect();
    json!({ "asset": { "rows": rows } })
}

fn random_layout(seed: u64) -> String {
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5851_f42d_4c95_7f2d;
    let mut next = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 16) as usize % below
    };
    let sizes = [
        "0",
        "auto",
        "1px",
        "40px",
        "2000px",
        "50%",
        "100%",
        "33%",
        "20em",
        "min-content",
        "max-content",
        "fit-content",
    ];
    let mut rules = Vec::new();
    for _ in 0..3 {
        let mut rule = String::new();
        for _ in 0..2 + next(7) {
            let mut pick = |of: &[&str]| of[next(of.len())].to_owned();
            let align = [
                "start",
                "end",
                "center",
                "stretch",
                "flex-start",
                "flex-end",
                "space-between",
                "space-around",
                "normal",
            ];
            let length = ["0", "1px", "7px", "40px", "2000px", "1em", "20em"];
            let options: [(&str, String); 26] = [
                ("width", pick(&sizes)),
                ("height", pick(&sizes)),
                (
                    "min-width",
                    pick(&[
                        "0",
                        "auto",
                        "40px",
                        "2000px",
                        "20em",
                        "min-content",
                        "max-content",
                    ]),
                ),
                (
                    "min-height",
                    pick(&[
                        "0",
                        "auto",
                        "40px",
                        "2000px",
                        "20em",
                        "min-content",
                        "max-content",
                    ]),
                ),
                ("max-width", pick(&sizes[2..])),
                ("max-height", pick(&sizes[2..])),
                (
                    "margin",
                    pick(&["0", "auto", "7px", "2000px", "20em", "auto 1px"]),
                ),
                ("padding", pick(&length)),
                ("gap", pick(&length)),
                (
                    "flex",
                    pick(&[
                        "1",
                        "0 0 auto",
                        "1 1 100%",
                        "1000 1000 0",
                        "none",
                        "1 1 50%",
                        "1 0 40px",
                    ]),
                ),
                ("flex-wrap", pick(&["wrap", "nowrap", "wrap-reverse"])),
                (
                    "flex-direction",
                    pick(&["row", "column", "row-reverse", "column-reverse"]),
                ),
                ("align-items", pick(&align)),
                ("align-self", pick(&align)),
                ("align-content", pick(&align)),
                ("justify-content", pick(&align)),
                ("aspect-ratio", pick(&["1", "10", "0.1", "16 / 9", "auto"])),
                ("position", pick(&["relative", "absolute", "static"])),
                (
                    "inset",
                    pick(&["0", "auto", "40px", "100%", "50% 0 auto 0"]),
                ),
                (
                    "display",
                    pick(&[
                        "flex",
                        "block",
                        "inline-flex",
                        "inline-block",
                        "none",
                        "inline",
                        "contents",
                    ]),
                ),
                ("overflow", pick(&["hidden", "visible", "clip"])),
                ("box-sizing", pick(&["border-box", "content-box"])),
                ("border-width", pick(&length)),
                ("font-size", pick(&["1px", "200px", "12.5rem", "14px"])),
                (
                    "white-space",
                    pick(&["nowrap", "normal", "pre", "pre-wrap"]),
                ),
                (
                    "line-height",
                    pick(&["0", "1", "10", "2000px", "100%", "normal"]),
                ),
            ];
            let (name, value) = &options[next(options.len())];
            // Only what a file can hold is worth laying out.
            let declaration = format!("{name}: {value};");
            if parse(&with_css(
                "<Text>x</Text>",
                &format!(".a {{ {declaration} }}"),
            ))
            .is_ok()
            {
                rule.push_str(&declaration);
            }
        }
        rules.push(rule);
    }
    let tags = [["Row", "Column"][next(2)], ["Row", "Column"][next(2)]];
    let siblings = next(2) == 1;
    let levels = HARD_TAG_DEPTH - 1;
    // What is new is drawn last, so earlier seeds keep the styles they had.
    let scrolls = next(3) == 0;
    let (mut markup, levels) = match next(3) {
        // Some of them hold something themselves.
        0 => (every_control("c"), levels - 1),
        _ => (
            String::from("<Text class=\"c\">some words to wrap</Text>"),
            levels,
        ),
    };
    for level in (0..levels).rev() {
        let class = ["a", "b"][level % 2];
        let tag = if scrolls && level % 3 == 0 {
            "Scroll"
        } else {
            tags[level % 2]
        };
        let more = if siblings {
            "<Text class=\"c\">x y</Text>"
        } else {
            ""
        };
        markup = format!("<{tag} class=\"{class}\">{markup}{more}</{tag}>");
    }
    with_css(
        &markup,
        &format!(
            ".a {{ {} }} .b {{ {} }} .c {{ {} }}",
            rules[0], rules[1], rules[2]
        ),
    )
}

/// Every declaration a file may hold, on a line of text, on a piece of it
/// and on the boxes around: refused, or shown. The pairs meet through a
/// class from data as well, which no check at parse time can rule out.
#[test]
fn no_style_on_a_line_of_text_fails_the_frame() {
    let values = [
        "0",
        "1",
        "10",
        "4px",
        "2000px",
        "50%",
        "100%",
        "20em",
        "1rem",
        "auto",
        "none",
        "normal",
        "min-content",
        "fit-content",
        "center",
        "stretch",
        "row",
        "wrap",
        "1 1 0",
        "0.1",
        "hidden",
        "absolute",
        "relative",
        "block",
        "flex",
        "underline",
        "nowrap",
        "pre",
        "break-all",
        "red",
        "1px solid red",
        "bold",
        "inherit",
        "initial",
        "unset",
    ];
    let properties = [
        "display",
        "flex",
        "flex-direction",
        "flex-wrap",
        "order",
        "align-items",
        "align-self",
        "align-content",
        "justify-content",
        "width",
        "height",
        "min-width",
        "min-height",
        "max-width",
        "max-height",
        "aspect-ratio",
        "overflow",
        "position",
        "top",
        "inset",
        "z-index",
        "gap",
        "padding",
        "margin",
        "font-size",
        "font-weight",
        "line-height",
        "letter-spacing",
        "text-align",
        "text-decoration",
        "text-overflow",
        "white-space",
        "word-break",
        "overflow-wrap",
        "line-clamp",
        "background",
        "opacity",
        "border",
        "border-width",
        "border-radius",
    ];
    let mut shown = 0;
    for (place, on_line, class) in [
        ("line", "line", ""),
        ("piece", "", "piece"),
        ("around", "", ""),
    ] {
        for property in properties {
            for value in values {
                let declaration = format!("{property}: {value}");
                let source = with_css(
                    &format!(
                        "<Row class=\"box\"><Column :class=\"asset.c\"><Inline class=\"{on_line}\">a \
                         <Text class=\"{class}\">b</Text> <Text v-if=\"asset.c\">c d</Text></Inline>\
                         </Column></Row>"
                    ),
                    &format!(".{place} {{ {declaration} }} .box {{ height: 50px }}"),
                );
                if parse(&source).is_ok() {
                    shown += 1;
                    refused_or_shown(&source, json!({ "asset": { "c": "around" } }));
                }
            }
        }
    }
    assert!(shown > 700, "only {shown} shown");
}

/// The same declarations as above on every control: none has a layout of its
/// own that a file can break.
#[test]
fn no_style_on_a_control_fails_the_frame() {
    let declarations = [
        "display: none",
        "display: block",
        "display: inline",
        "display: inline-block",
        "display: contents",
        "flex: 1",
        "flex: 0 0 auto",
        "flex-direction: row-reverse",
        "flex-wrap: wrap",
        "width: 0; height: 0",
        "width: 2000px; height: 2000px",
        "width: min-content; height: fit-content",
        "height: 50%; min-height: 100%",
        "max-width: 1px; max-height: 1px",
        "aspect-ratio: 0.1",
        "position: absolute",
        "position: absolute; inset: 0",
        "padding: 2000px",
        "margin: auto",
        "overflow: visible",
        "overflow: hidden",
        "font-size: 1px",
        "font-size: 200px",
        "line-height: 0",
        "white-space: pre-wrap",
        "border: 40px solid red",
        "opacity: 0",
    ];
    for css in declarations {
        for around in ["Column", "Row", "Scroll"] {
            let markup = format!("<{around}>{}</{around}>", every_control("p"));
            let source = with_css(&markup, &format!(".p {{ {css} }}"));
            let Ok(template) = parse_active(&source) else {
                continue;
            };
            let mut stage = Stage::new();
            let mounted = stage.mount(&template, rows());
            stage.settle();
            assert!(stage.shown(&mounted).len() > 20, "{css}");
        }
    }
}
