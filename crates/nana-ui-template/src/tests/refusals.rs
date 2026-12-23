//! Every rule a file is refused by, with where it says so.

use super::{file, parse, refused, refused_at};
use crate::DiagnosticKind::{
    Attribute, Block, Directive, Limit, Script, Style, Syntax, UnknownElement, UnknownVariable,
};
use crate::{AllowList, Component, DiagnosticKind, Limits, Template};

#[test]
fn accepts_the_sample_of_the_contract() {
    parse(
        r#"<template>
  <Column class="cover">
    <AssetImage :asset="asset" />
    <Text v-if="asset.fields.episodeNumber" class="badge">第 {{ asset.fields.episodeNumber }} 集</Text>
  </Column>
</template>
<style scoped>
.cover { border-radius: var(--radius-sm); }
.badge { color: var(--text); background: var(--bg-elev); }
</style>
"#,
    )
    .unwrap();
}

#[test]
fn blocks() {
    let text = "<template><Text>a</Text></template>";
    refused_at(
        &format!("{text}\n<script>let a = '</p>'</script>"),
        Script,
        2,
        1,
    );
    refused_at(
        &format!("{text}\n  <script setup src=\"x\"/>"),
        Script,
        2,
        3,
    );
    refused_at(
        &format!("{text}<i18n>x</i18n>"),
        Block,
        1,
        text.len() as u32 + 1,
    );
    refused_at(&format!("{text}\n{text}"), Block, 2, 1);
    refused_at(
        &format!("{text}<style lang=\"scss\"></style>"),
        Block,
        1,
        36,
    );
    refused_at(
        &format!("{text}<style src=\"a.css\"></style>"),
        Block,
        1,
        36,
    );
    refused_at("<style></style>", Block, 1, 1);
    refused_at("", Block, 1, 1);
    refused_at("<template></template>", Block, 1, 1);
    refused_at(
        "<template lang=\"pug\"><Text>a</Text></template>",
        Block,
        1,
        1,
    );
    refused_at(&file("<Text>a</Text><Text>b</Text>"), Block, 1, 25);
    refused_at("stray", Syntax, 1, 1);
}

#[test]
fn malformed_markup() {
    refused_at(&file("\n<Column>\n<Text>a</Column>"), Syntax, 3, 8);
    refused_at("<template>\n<Column>", Syntax, 2, 1);
    refused_at("<template><Text>a</Text>", Syntax, 1, 1);
    refused_at(&file("<Text>{{ asset</Text>"), Syntax, 1, 17);
    refused_at(&file("<Text class=a>b</Text>"), Syntax, 1, 23);
    refused_at(&file("<!-- open"), Syntax, 1, 11);
    refused_at("<template><Text", Syntax, 1, 11);
    refused_at("<template><Text a=\"b", Syntax, 1, 19);
    refused_at("<style>.a {}", Syntax, 1, 1);
    // Columns count characters, not bytes.
    refused_at(&file("<Column>页面</Column>"), Syntax, 1, 19);
    refused_at("<template><Text>页面</Tex></template>", Syntax, 1, 19);
}

#[test]
fn elements_and_attributes_off_the_list() {
    refused_at(&file("<Button>a</Button>"), UnknownElement, 1, 11);
    refused_at(&file("<div />"), UnknownElement, 1, 11);
    refused_at(
        &file("<Column><script>1</script></Column>").replace(">1<", "><"),
        Script,
        1,
        19,
    );
    refused_at(
        &file("<Text foreground=\"accent\">a</Text>"),
        Attribute,
        1,
        17,
    );
    refused_at(&file("<Column :gap=\"4\" />"), Attribute, 1, 19);
    refused_at(&file("<Progress colour=\"red\" />"), Attribute, 1, 21);
    refused_at(&file("<AssetImage :src=\"asset\" />"), Attribute, 1, 23);
    refused_at(&file("<AssetImage fit=\"tile\" />"), Attribute, 1, 23);
    refused_at(&file("<AssetImage asset=\"a1\" />"), Attribute, 1, 23);
    refused_at(&file("<Progress max=\"lots\" />"), Attribute, 1, 21);
    refused_at(&file("<Progress indeterminate=\"1\" />"), Attribute, 1, 21);
    refused_at(
        &file("<Text class=\"a\" class=\"b\">a</Text>"),
        Attribute,
        1,
        27,
    );
    refused_at(&file("<Progress max=\"1\" :max=\"2\" />"), Attribute, 1, 29);
    refused_at(&file("<Text><Text>a</Text></Text>"), Syntax, 1, 17);
    refused_at(&file("<Progress>a</Progress>"), Syntax, 1, 21);
}

#[test]
fn directives() {
    for (markup, column) in [
        // Not this version's.
        ("<Text @click=\"asset.a\">a</Text>", 25),
        ("<Text v-on:click=\"asset.a\">a</Text>", 25),
        ("<Text v-model=\"asset.a\">a</Text>", 25),
        ("<Text v-html=\"asset.a\">a</Text>", 25),
        ("<Text v-bind:class=\"asset.a\">a</Text>", 25),
        ("<Text #default>a</Text>", 25),
        // Misplaced or incomplete.
        ("<Text v-else>a</Text>", 25),
        ("<Text v-else-if=\"asset\">a</Text>", 25),
        ("<Text :key=\"asset.id\">a</Text>", 25),
        ("<Text key=\"a\">a</Text>", 25),
        ("<Text v-for=\"t in asset.tags\">a</Text>", 25),
        ("<Text v-for=\"asset.tags\" :key=\"1\">a</Text>", 25),
        (
            "<Text v-for=\"(a, a) in asset.tags\" :key=\"1\">a</Text>",
            25,
        ),
        ("<Text v-for :key=\"1\">a</Text>", 25),
        (
            "<Text v-if=\"asset\" v-for=\"t in asset.tags\" :key=\"t\">a</Text>",
            38,
        ),
        ("<Text v-if=\"asset\" v-else>a</Text>", 38),
    ] {
        refused_at(
            &file(&format!("<Column>{markup}</Column>")),
            Directive,
            1,
            column,
        );
    }
    refused_at(
        &file("<Column><Text v-if=\"asset\">a</Text><Text/><Text v-else>b</Text></Column>"),
        Directive,
        1,
        59,
    );
    refused_at(&file("<Text v-if=\"asset\">a</Text>"), Directive, 1, 17);
    refused_at(
        &file("<Text v-for=\"a in asset\" :key=\"a\">a</Text>"),
        Directive,
        1,
        17,
    );
}

/// A sheet over an element it could apply to, on line 2.
fn styled(css: &str) -> String {
    format!("<template><Text class=\"a\">x</Text></template>\n<style>{css}</style>")
}

#[test]
fn styles() {
    for css in [
        "@media (width > 1px) { .a { color: red } }",
        "@import 'a.css';",
        "@font-face { font-family: x; src: url(x.woff) }",
        "@keyframes k { from { opacity: 0 } }",
        "@layer x { .a { color: red } }",
        "@container (width > 1px) { .a { color: red } }",
        "#a { color: red }",
        "[a] { color: red }",
        ".a:hover { color: red }",
        ".a::before { color: red }",
        ":root { color: red }",
        ".a + .b { color: red }",
        ".a ~ .b { color: red }",
        ".a { .b { color: red } }",
        ".a { &.b { color: red } }",
        ".a { --x: 1px }",
        ".a { transition: opacity 1s }",
        ".a { animation: k 1s }",
        ".a { position: fixed }",
        ".a { position: STICKY }",
        ".a { background: url(https://example.com/a.png) }",
        ".a { background: url('a.png') }",
        ".a { background-image: linear-gradient(red, blue) }",
        ".a { font-family: x }",
        ".a { filter: blur(2px) }",
        ".a { transform: scale(2) }",
        ".a { cursor: pointer }",
        ".a { overflow: scroll }",
        ".a { width: calc(1px + 2%) }",
        ".a { width: min(1px, 2%) }",
        ".a { width: clamp(1px, 2%, 3px) }",
        ".a { color: light-dark(red, blue) }",
        ".a { color: color-mix(in srgb, var(--accent), white) }",
        ".a { color: color-mix(in srgb, accent 20%, white) }",
        ".a { color: color-mix(in srgb, var(--accent) 20%, var(--text) 20%) }",
        ".a { color: color-mix(in srgb, color-mix(in srgb, var(--accent), transparent), red) }",
        ".a { color: theme(text) }",
        ".a { color: nonsense }",
        ".a { nonsense: red }",
        ".a { -moz-appearance: none }",
        ".a { width: 1parsec }",
        ".a { color }",
        ".a { color: }",
    ] {
        let found = refused(&styled(css));
        assert!(
            found
                .iter()
                .all(|found| found.kind == Style && found.line == 2),
            "{css}: {found:?}"
        );
    }
    refused_at(
        &styled("\n.a {\n  color: red;\n  cursor: help;\n}"),
        Style,
        5,
        3,
    );
}

#[test]
fn style_variables() {
    refused_at(&styled(".a { color: var(--nope) }"), UnknownVariable, 2, 20);
    // A fallback does not make a name known, and theme names the host did
    // not hand out stay the host's.
    refused_at(
        &styled(".a { color: var(--nope, red) }"),
        UnknownVariable,
        2,
        20,
    );
    refused_at(
        &styled(".a { color: var(--nana-text) }"),
        UnknownVariable,
        2,
        20,
    );
    refused_at(
        &styled(".a { color: color-mix(in srgb, var(--nope), transparent) }"),
        UnknownVariable,
        2,
        39,
    );
}

#[test]
fn limits() {
    let with = |change: fn(&mut Limits), source: &str| -> Vec<(DiagnosticKind, u32)> {
        let mut limits = Limits::default();
        change(&mut limits);
        Template::parse(source, &limits, &AllowList::new())
            .err()
            .unwrap_or_default()
            .into_iter()
            .map(|found| (found.kind, found.column))
            .collect()
    };
    let small = file("<Column><Text>a</Text></Column>");
    assert_eq!(with(|_| {}, &small), []);
    assert_eq!(with(|l| l.source_bytes = 50, &small), [(Limit, 1)]);
    assert_eq!(with(|l| l.tag_depth = 2, &small), []);
    assert_eq!(with(|l| l.tag_depth = 1, &small), [(Limit, 19)]);
    assert_eq!(with(|l| l.elements = 1, &small), [(Limit, 19)]);
    assert_eq!(with(|l| l.nodes = 2, &small), []);
    assert_eq!(with(|l| l.nodes = 1, &small), [(Limit, 1)]);
    let sheet =
        "<template><Text>a</Text></template><style>.a{} .b{}</style><style>.c, .d{}</style>";
    assert_eq!(with(|l| (l.style_rules, l.selectors) = (3, 4), sheet), []);
    assert_eq!(with(|l| l.style_rules = 2, sheet), [(Limit, 67)]);
    assert_eq!(with(|l| l.selectors = 3, sheet), [(Limit, 71)]);
}

#[test]
fn reports_everything_at_once_in_file_order() {
    let found = refused(
        "<script></script>\n<template><Column><b/><Text>{{ x }}</Text></Column></template>\n\
         <style>.a { cursor: help }</style>",
    );
    let kinds: Vec<_> = found.iter().map(|found| found.kind).collect();
    assert_eq!(
        kinds,
        [Script, UnknownElement, DiagnosticKind::UnknownName, Style]
    );
    // A file wrong everywhere still gives a report of a sane size.
    let found = refused(&file(&format!("<Column>{}</Column>", "<b/>".repeat(4_000))));
    assert_eq!(found.len(), 50);
    assert_eq!(
        found[0].to_string(),
        "1:19: `b` is not an element this template has"
    );
}

#[test]
fn a_host_cannot_register_what_templates_must_not_have() {
    let mut allow = AllowList::new();
    for value in [
        "calc(1px + 2px)",
        "light-dark(red, blue)",
        "url(x)",
        "var(--a)",
        "",
        "color-mix(in srgb, theme(accent), white)",
    ] {
        assert!(allow.variable("--a", value).is_err(), "{value}");
    }
    assert!(allow.variable("a", "red").is_err());
    let component = |name: &str| Component::new(name, |_| unreachable!());
    assert!(allow.component(component("Text")).is_err());
    assert!(allow.component(component("lower")).is_err());
    assert!(allow.component(component("Mine")).is_ok());
    assert!(allow.component(component("Mine")).is_err());
    assert!(allow.data("true").is_err());
    assert!(allow.data("a b").is_err());
    assert!(allow.data("asset").is_ok());
    assert!(allow.formatter("asset", |_| None).is_err());
}
