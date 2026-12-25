//! What expressions give, and what they refuse.

use serde_json::json;

use super::{parse, refused, refused_at, shown, template};
use crate::{AllowList, DiagnosticKind, Limits, Template};

#[test]
fn reads_fields_items_and_literals() {
    let data = json!({ "asset": {
        "name": "山", "size": 9007199254740993u64, "rating": 4.5,
        "tags": ["a", "b"], "fields": { "of day": 3 }, "on": true,
    }});
    for (expression, expected) in [
        ("asset.name", "山"),
        ("asset['name']", "山"),
        ("asset.size", "9007199254740993"),
        ("asset.rating", "4.5"),
        ("asset.tags[1]", "b"),
        ("asset.tags[asset.tags.length - 1]", "b"),
        ("asset.fields[\"of day\"]", "3"),
        ("asset.name.length", "1"),
        ("asset.on", "true"),
        ("'it\\'s'", "it's"),
        ("1.50", "1.5"),
        ("null", ""),
    ] {
        assert_eq!(shown(expression, data.clone()), expected, "{expression}");
    }
}

#[test]
fn computes_with_the_usual_precedence() {
    let data = json!({ "asset": { "n": 6 } });
    for (expression, expected) in [
        ("1 + 2 * 3", "7"),
        ("(1 + 2) * 3", "9"),
        ("10 - 4 - 3", "3"),
        ("asset.n / 4", "1.5"),
        ("-asset.n + 1", "-5"),
        ("asset.n > 5 && asset.n <= 6", "true"),
        ("!asset.n || asset.n != 6", "false"),
        ("1 == '1'", "false"),
        ("asset.n === 6 ? 'six' : 'other'", "six"),
        ("false ? 1 : true ? 2 : 3", "2"),
        ("'n' + asset.n", "n6"),
        ("'a' < 'b'", "true"),
        ("asset.none || 'fallback'", "fallback"),
        ("count(asset.n + 1)", "7 items"),
    ] {
        assert_eq!(shown(expression, data.clone()), expected, "{expression}");
    }
}

#[test]
fn nothing_gives_nothing() {
    let data = json!({ "asset": { "name": null, "tags": [] } });
    for expression in [
        "asset.name",
        "asset.missing.deeper[3].still",
        "asset.tags[0]",
        "asset.tags[-1]",
        "asset.missing + 1",
        "asset.missing + ' 集'",
        "asset.missing > 3",
        "-asset.missing",
        "1 / 0",
        "count(asset.missing)",
    ] {
        assert_eq!(shown(expression, data.clone()), "", "{expression}");
    }
    assert_eq!(shown("asset.name == null", data.clone()), "true");
    // Data without the name at all is nothing too.
    assert_eq!(shown("asset.name", json!({})), "");
    assert_eq!(shown("asset.name", json!(null)), "");
}

#[test]
fn has_no_way_to_change_or_call_anything() {
    for expression in [
        "asset.name = 1",
        "asset.n += 1",
        "asset.n++",
        "() => 1",
        "asset.name.trim()",
        "asset.tags[0]()",
        "`text`",
        "{ a: 1 }",
        "[1, 2]",
        "asset?.name",
        "asset.name ?? 1",
        "asset.name; 1",
        "new Date",
        "1 +",
        "(1",
        "asset.",
        "asset[1",
        "1 ? 2",
        "'open",
        "'\\x41'",
        "12px",
        "",
    ] {
        let found = refused(&super::file(&format!(
            "<Text>{{{{ {expression} }}}}</Text>"
        )));
        assert!(
            matches!(
                found[0].kind,
                DiagnosticKind::Expression | DiagnosticKind::UnknownName
            ),
            "{expression}: {found:?}"
        );
    }
}

#[test]
fn knows_only_registered_names() {
    use DiagnosticKind::UnknownName;
    refused_at(
        "<template><Text>{{ window }}</Text></template>",
        UnknownName,
        1,
        20,
    );
    refused_at(
        "<template><Text>{{ alert(1) }}</Text></template>",
        UnknownName,
        1,
        20,
    );
    refused_at(
        "<template><Text>{{ count }}</Text></template>",
        UnknownName,
        1,
        20,
    );
    // Prototype names are fields like any other: missing.
    assert_eq!(
        shown(
            "asset.constructor.prototype",
            serde_json::json!({ "asset": {} })
        ),
        ""
    );
}

#[test]
fn depth_is_limited_whatever_nests() {
    let nested = |open: &str, close: &str, depth: usize| {
        parse(&super::file(&format!(
            "<Text>{{{{ {}1{} }}}}</Text>",
            open.repeat(depth),
            close.repeat(depth)
        )))
    };
    for (open, close) in [
        ("(", ")"),
        ("!", ""),
        ("- ", ""),
        ("1 + ", ""),
        ("asset[", "]"),
        ("count(", ")"),
        ("true ? 1 : ", ""),
        ("true ? ", " : 1"),
    ] {
        assert!(nested(open, close, 10).is_ok(), "{open}");
        for depth in [17, 40_000 / open.len()] {
            let found = nested(open, close, depth).unwrap_err();
            assert_eq!(found[0].kind, DiagnosticKind::Limit, "{open} {found:?}");
        }
    }
    // Operators in a row build a tree just as deep.
    assert!(nested("asset.a.b.c.d.e.f.g.h.i.j.k.l.m.n.o.p.q + ", "", 1).is_err());
}

#[test]
fn a_host_cannot_raise_depth_past_safety() {
    let limits = Limits {
        expression_depth: usize::MAX,
        tag_depth: usize::MAX,
        source_bytes: usize::MAX,
        ..Limits::default()
    };
    let deep = format!(
        "<template><Text>{{{{ {}1 }}}}</Text></template>",
        "!".repeat(9_999)
    );
    assert!(Template::parse(&deep, &limits, &AllowList::new()).is_err());
    let deep = format!("<template>{}</template>", "<Column>".repeat(9_999));
    assert!(Template::parse(&deep, &limits, &AllowList::new()).is_err());
}

#[test]
fn lists_the_data_it_reads() {
    let paths = |markup: &str| -> Vec<String> {
        template(markup)
            .data_paths()
            .iter()
            .map(ToString::to_string)
            .collect()
    };
    assert_eq!(
        paths(
            "<Column :class=\"asset.kind\">\
             <Text v-if=\"asset.rating > 3\">{{ asset.fields.a }} {{ asset.fields['b'] }}</Text>\
             <Progress :value=\"asset.progress\" />\
             </Column>"
        ),
        [
            "asset.fields.a",
            "asset.fields.b",
            "asset.kind",
            "asset.progress",
            "asset.rating"
        ]
    );
    // A component that says what it looks at is taken at its word.
    assert_eq!(
        paths("<AssetImage :asset=\"asset\" />"),
        ["asset.id", "asset.kind"]
    );
    // A loop reads its whole list; its variable adds nothing.
    assert_eq!(
        paths(
            "<Column><Text v-for=\"(tag, i) in asset.tags\" :key=\"tag.id\">\
             {{ i }}{{ tag.name }}</Text></Column>"
        ),
        ["asset.tags"]
    );
    assert_eq!(
        paths("<Text>{{ asset.tags.length }}</Text>"),
        ["asset.tags"]
    );
    // What an index picks is known only later, so the list counts.
    assert_eq!(
        paths("<Text>{{ asset.tags[asset.at].name }}</Text>"),
        ["asset.at", "asset.tags"]
    );
    assert_eq!(paths("<Text>{{ asset.a }}{{ asset }}</Text>"), ["asset"]);
}
