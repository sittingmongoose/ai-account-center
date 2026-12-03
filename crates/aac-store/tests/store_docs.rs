use std::path::PathBuf;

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
