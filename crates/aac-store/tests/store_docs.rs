//! `docs/store.md` names every finding the usage projector can raise.
//!
//! The projector discloses what it could not reconstruct rather than filling it in, and the
//! dashboard shows a finding by its kind, so a kind the docs never name is a sentence nobody can
//! look up. `late_rows_unavailable` has been documented from the start (`docs/store.md` 3.3);
//! `period_rows_unavailable` — an open period whose first readings retention retired — shipped
//! with tests and no line, so this pins both.

use std::path::PathBuf;

/// The `*_unavailable` finding kinds the usage projector names, in source order.
fn usage_finding_kinds() -> Vec<String> {
    let mut rest = include_str!("../src/usage.rs");
    let mut kinds = Vec::new();
    while let Some(at) = rest.find("_unavailable\"") {
        let head = &rest[..at];
        let start = head.rfind('"').expect("a kind starts its own literal");
        kinds.push(format!("{}{}", &head[start + 1..], "_unavailable"));
        rest = &rest[at + "_unavailable\"".len()..];
    }
    kinds
}

fn docs() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/store.md");
    std::fs::read_to_string(&path).expect("docs/store.md reads")
}

#[test]
fn every_usage_finding_kind_is_named_in_the_store_docs() {
    let docs = docs();
    let kinds = usage_finding_kinds();
    assert_eq!(
        kinds.iter().map(String::as_str).collect::<Vec<_>>(),
        ["late_rows_unavailable", "period_rows_unavailable"],
        "a new usage finding needs a line in this list and in docs/store.md"
    );
    for kind in &kinds {
        assert!(
            docs.contains(kind.as_str()),
            "docs/store.md never names `{kind}`, a finding the usage projector can raise"
        );
    }
}
