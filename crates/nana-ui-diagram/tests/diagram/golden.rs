//! Display-list goldens: every fixture laid out with the fixed
//! measure, dumped as text. Re-bless with `NANA_DIAGRAM_BLESS=1`.

use crate::common;

use nana_ui_diagram::{DiagramMetrics, FixedMeasure, Limits, dump, render};

#[test]
fn display_lists_match_their_goldens() {
    let bless = std::env::var_os("NANA_DIAGRAM_BLESS").is_some();
    let mut failures = Vec::new();
    let fixtures = common::fixtures();
    assert!(!fixtures.is_empty());
    for (family, name, source) in fixtures {
        let scene = render(
            &source,
            &FixedMeasure,
            &DiagramMetrics::DEFAULT,
            &Limits::DEFAULT,
        )
        .unwrap_or_else(|e| panic!("{family}/{name}: {e}"));
        let text = dump(&scene);
        let path = common::root()
            .join("golden")
            .join(&family)
            .join(format!("{name}.txt"));
        if bless {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &text).unwrap();
            continue;
        }
        // A Windows checkout may hand the golden back with CRLF endings.
        match std::fs::read_to_string(&path) {
            Ok(expected) if expected.replace("\r\n", "\n") == text => {}
            Ok(_) => failures.push(format!("{family}/{name}: differs from {}", path.display())),
            Err(_) => failures.push(format!("{family}/{name}: no golden at {}", path.display())),
        }
    }
    assert!(
        failures.is_empty(),
        "{}\nre-bless with NANA_DIAGRAM_BLESS=1",
        failures.join("\n")
    );
}

/// A typed state model with one state and one transition emphasised: the
/// accent inks land on exactly those, and nothing moves.
#[test]
fn typed_emphasis_matches_its_golden() {
    use nana_ui_diagram::typed::{Direction, StateDiagram, StateKind, StateNode, StateTransition};
    use nana_ui_diagram::{Emphasis, layout_with};

    let diagram = StateDiagram::new(Direction::LR)
        .state(StateNode::new("start").kind(StateKind::Start))
        .state(StateNode::new("tracking").label("Tracking"))
        .state(StateNode::new("holding").label("Holding"))
        .state(StateNode::new("sleep").label("Sleep"))
        .transition(StateTransition::new("start", "tracking"))
        .transition(
            StateTransition::new("tracking", "holding")
                .id("lost")
                .label("lost · 0.5 s"),
        )
        .transition(StateTransition::new("holding", "tracking").id("found"))
        .transition(
            StateTransition::new("holding", "sleep")
                .id("idle")
                .label("idle · 5 s"),
        );
    let parsed = diagram.build(&Limits::DEFAULT).unwrap();
    let scene = layout_with(
        &parsed,
        &FixedMeasure,
        &DiagramMetrics::DEFAULT,
        &Limits::DEFAULT,
        &Emphasis::new().node("holding").edge("idle"),
    )
    .unwrap();
    let text = dump(&scene);
    let path = common::root()
        .join("golden")
        .join("typed")
        .join("state-emphasis.txt");
    if std::env::var_os("NANA_DIAGRAM_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &text).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("no golden at {}", path.display()));
    assert!(
        expected.replace("\r\n", "\n") == text,
        "differs from {}\nre-bless with NANA_DIAGRAM_BLESS=1",
        path.display()
    );
}
