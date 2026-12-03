//! Antigravity limits come from agy through the AAC agent. Google's internal Antigravity
//! APIs must never be called from this repository again.
use std::path::{Path, PathBuf};

const FORBIDDEN: &[&str] = &["cloudcode-pa", "v1internal", "loadCodeAssist"];

fn source_files(directory: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(directory).expect("read crates directory") {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            source_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs")
            && !path
                .components()
                .any(|part| part.as_os_str() == "tests" || part.as_os_str() == "docs")
        {
            out.push(path);
        }
    }
}

#[test]
fn no_crate_source_reads_google_internal_antigravity_apis() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repository root")
        .join("crates");
    let mut files = Vec::new();
    source_files(&root, &mut files);
    assert!(!files.is_empty(), "guard found no crate sources");
    let mut offenders = Vec::new();
    for file in &files {
        let text = std::fs::read_to_string(file).expect("read source file");
        for needle in FORBIDDEN {
            if text.contains(needle) {
                offenders.push(format!("{}: {needle}", file.display()));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "Google internal Antigravity API reads are forbidden: {offenders:?}"
    );
}
