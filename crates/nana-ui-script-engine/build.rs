//! `FORMAT`: which `js/` of `nana-ui-script` this version reads builds of.
//! What a build holds follows from that directory and the application alone,
//! so its content names the format, and nobody has to raise a number.
//! `js/compiler/format.mjs` counts the same way.

use std::io;
use std::path::Path;

fn main() {
    let js = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nana-ui-script/js");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", js.display());
    let mut files = Vec::new();
    collect(&js, "", &mut files).unwrap_or_else(|error| panic!("{}: {error}", js.display()));
    files.sort();
    // FNV-1a, 64 bits: it tells versions apart and guards against nobody.
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for (name, text) in files {
        // A checkout on Windows may have other line ends.
        let text = text.replace("\r\n", "\n");
        for byte in name.bytes().chain([0]).chain(text.bytes()).chain([0]) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
        }
    }
    println!("cargo:rustc-env=NANA_SCRIPT_FORMAT={hash:016x}");
}

/// The files that make a build, by their path in `js/`.
fn collect(dir: &Path, prefix: &str, files: &mut Vec<(String, String)>) -> io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let own = entry.file_name();
        let name = format!("{prefix}{}", own.to_string_lossy());
        if path.is_dir() {
            if own != "node_modules" {
                collect(&path, &format!("{name}/"), files)?;
            }
        } else if [".js", ".mjs", ".vue"]
            .iter()
            .any(|end| name.ends_with(end))
        {
            files.push((name, std::fs::read_to_string(&path)?));
        }
    }
    Ok(())
}
