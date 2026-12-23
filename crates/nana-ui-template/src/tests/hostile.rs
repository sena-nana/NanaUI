//! Input made to break the parser: it may be refused, never crash, hang or
//! overflow. These run on a thread with a small stack, so recursion that
//! follows the input shows up long before it would in an application.

use std::time::{Duration, Instant};

use super::{host, parse};
use crate::{Limits, Template};

/// Parse on a 512 KiB stack; what comes out must only come out.
fn survive(sources: Vec<String>) {
    std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(move || {
            for source in sources {
                let started = Instant::now();
                let _ = parse(&source);
                // Generous: a slow machine is fine, growth out of proportion
                // to 256 KiB of input is not.
                assert!(
                    started.elapsed() < Duration::from_secs(20),
                    "{} bytes took {:?}: {:.60}",
                    source.len(),
                    started.elapsed(),
                    source
                );
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

const FULL: usize = 250 * 1024;

#[test]
fn deep_nesting() {
    let deep = |unit: &str| unit.repeat(FULL / unit.len());
    let sheet = |css: String| format!("<template><Text>a</Text></template><style>{css}</style>");
    let mut sources = vec![
        deep("<template>"),
        format!("<template>{}", deep("<Column>")),
        format!("<template>{}", deep("<!--")),
        format!("<template><Text>{}", deep("{{")),
        format!("<template><Text :class=\"{}\"/></template>", deep("(")),
        format!("<template><Text :class=\"{}\"/></template>", deep("!-")),
        format!("<template><Text :class=\"{}1\"/></template>", deep("1?")),
    ];
    for unit in [
        "{",
        "}",
        "(",
        "[",
        ")",
        "]",
        "a{",
        ".a{.b{",
        "@media{",
        "@supports(",
        ".a:not(",
        ".a:is(",
        "\\",
        "\"",
        "/*",
        "@",
        "#",
        ".",
        ">",
        "a,",
        ".a{color:rgb(",
        ".a{color:color-mix(in srgb,",
        ".a{width:calc(",
        ".a{color:var(--text,",
        "&",
        "url(",
        ".a{--x:{",
    ] {
        sources.push(sheet(deep(unit)));
        sources.push(sheet(format!(".a {{ color: {} }}", deep(unit))));
    }
    survive(sources);
}

/// Nested rules multiply when an engine expands them. They are refused
/// before anything does.
#[test]
fn nothing_grows_out_of_proportion() {
    let nested = "a,a,a,a{&,&,&,&{".repeat(12) + &"}".repeat(24);
    let selectors = (0..500)
        .map(|_| format!("{}{{color:red}}", [".a"; 4].join(",")))
        .collect::<String>();
    let elements = "<Text class=\"a\">x</Text>".repeat(4_900);
    let chains = (0..60)
        .map(|_| format!("{}{{color:red}}", ".a ".repeat(1_000)))
        .collect::<String>();
    let depth = "<Column class=\"a\">".repeat(31);
    let undo = "</Column>".repeat(31);
    survive(vec![
        format!("<template><Text>a</Text></template><style>{nested}</style>"),
        // Every element against every selector.
        format!("<template><Column>{elements}</Column></template><style>{selectors}</style>"),
        // Long selectors against a deep element.
        format!(
            "<template>{depth}<Text class=\"a\">x</Text>{undo}</template><style>{chains}</style>"
        ),
        // One element with a mountain of attributes or classes.
        format!(
            "<template><Text {}>x</Text></template>",
            "a ".repeat(FULL / 2)
        ),
        format!(
            "<template><Text class=\"{}\">x</Text></template><style>.a{{color:red}}</style>",
            "a ".repeat(FULL / 2)
        ),
        format!("<template><Text {}/></template>", {
            (0..20_000).map(|at| format!("a{at} ")).collect::<String>()
        }),
    ]);
}

/// Cut and spoil a valid file at every point.
#[test]
fn truncated_and_spoiled_files() {
    let whole = r#"<template>
  <!-- 注 --><Column class="cover" :class="asset.on ? 'a' : 'b'">
    <AssetImage :asset="asset" fit="cover" /><Progress :value="asset.p" max="1" />
    <Text v-if="asset.n > 1 && !asset.m['x']">第 {{ count(asset.n) }} 集 &amp;</Text><Text v-else>{{ -1.5e3 }}</Text>
    <Inline>a <Text v-for="(t, i) in asset.tags" :key="t.id">{{ t.name + i }}</Text></Inline>
  </Column>
</template>
<style scoped>
.cover > .a, Text { border: 1px solid var(--accent); color: rgb(1 2 3 / 50%) !important; }
</style>"#;
    parse(whole).unwrap();
    let cuts: Vec<usize> = whole.char_indices().map(|(at, _)| at).collect();
    let mut sources = Vec::new();
    for &at in &cuts {
        sources.push(whole[..at].to_owned());
        sources.push(whole[at..].to_owned());
        for spoil in [
            "<", ">", "\"", "{{", "}}", "{", "}", "(", "/", "\0", "é", "\u{202e}", "&#",
        ] {
            sources.push(format!("{}{spoil}{}", &whole[..at], &whole[at..]));
        }
    }
    survive(sources);
}

/// Text put together from the pieces a parser branches on, the same every
/// run.
#[test]
fn shuffled_pieces() {
    let pieces = [
        "<template>",
        "</template>",
        "<style>",
        "</style>",
        "<Column>",
        "</Column>",
        "<Text ",
        ">",
        "/>",
        "v-if=\"",
        "v-for=\"",
        ":key=\"",
        ":class=\"",
        "\"",
        "'",
        "{{",
        "}}",
        "asset",
        ".",
        "[",
        "]",
        "(",
        ")",
        "?",
        ":",
        "!",
        "-",
        "+",
        "==",
        "1",
        "1e999",
        " in ",
        " ",
        "\n",
        ".a",
        "{",
        "}",
        "color",
        ";",
        "var(--text)",
        "rgb(",
        "%",
        "!important",
        "@",
        "#",
        "&",
        "&#",
        "<!--",
        "-->",
        "漢",
        "\\",
        "/*",
        "*/",
    ];
    // A small xorshift: enough to mix, and repeatable.
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = move |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    let sources = (0..20_000)
        .map(|at| {
            let mut source = String::new();
            // Half start inside a block, where more code runs.
            match at % 4 {
                0 => source.push_str("<template><Column>"),
                1 => source.push_str("<template><Text>a</Text></template><style>.a{"),
                _ => {}
            }
            for _ in 0..next(40) {
                source.push_str(pieces[next(pieces.len())]);
            }
            source
        })
        .collect();
    survive(sources);
}

#[test]
fn a_mounted_template_at_every_limit_holds() {
    let (depth, operators) = (32, 62);
    let source = format!(
        "<template>{}<Text :class=\"{}asset.a\">x</Text>{}</template><style>.a .a {{ color: red }}</style>",
        "<Column :class=\"asset.a\">".repeat(depth - 1),
        "!".repeat(operators),
        "</Column>".repeat(depth - 1),
    );
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || {
            let limits = Limits {
                tag_depth: depth,
                expression_depth: 64,
                ..Limits::default()
            };
            let template = Template::parse(&source, &limits, &host()).unwrap();
            let mut stage = super::Stage::new();
            let mounted = stage.mount(&template, serde_json::json!({ "asset": { "a": "a" } }));
            assert_eq!(stage.nodes(mounted.roots()[0]).len(), depth);
            stage.unmount(mounted);
        })
        .unwrap()
        .join()
        .unwrap();
}
