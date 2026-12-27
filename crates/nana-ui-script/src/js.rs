//! What holds between the files of `js/`, and between them and Rust.

use std::collections::{BTreeMap, BTreeSet};

use nana_ui_script_engine::protocol;

fn read(path: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn js_and_rust_have_the_same_numbers() {
    let source = read("js/protocol.js");
    let numbers: Vec<(&str, u32)> = source
        .lines()
        .filter_map(|line| line.strip_prefix("export const ")?.split_once(" = "))
        .map(|(name, value)| (name, value.trim_end_matches(';').parse().unwrap()))
        .collect();
    assert_eq!(numbers, protocol::ALL);
}

/// Taking out what imports nothing that is left empties a set without cycles.
#[test]
fn no_js_module_imports_itself_by_way_of_others() {
    for dir in ["js", "js/compiler"] {
        let files = std::fs::read_dir(format!("{}/{dir}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let mut imports: BTreeMap<String, BTreeSet<String>> = files
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.ends_with("js"))
            .map(|name| {
                let source = read(&format!("{dir}/{name}"));
                let from = source.split("from \"./").skip(1);
                let from = from.map(|rest| rest.split('"').next().unwrap().to_owned());
                (name, from.collect())
            })
            .collect();
        assert!(imports.len() > 5, "{imports:?}");
        while !imports.is_empty() {
            let left: BTreeSet<String> = imports.keys().cloned().collect();
            imports.retain(|_, from| !from.is_disjoint(&left));
            assert!(imports.len() < left.len(), "{dir}: {imports:#?}");
        }
    }
}
