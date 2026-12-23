use aac_status::share::report::parse_report_file;
use serde_json::{Value as Json, json};

fn card(reason: &str) -> Json {
    json!({
        "schema": "agent-reports/card@1",
        "id": "vm.lead--reason",
        "writer": "vm.lead",
        "seq": 2,
        "writtenAt": "2026-12-23T00:00:00Z",
        "askedAt": "2026-12-23T00:00:00Z",
        "title": "Answer the question",
        "kind": "action",
        "state": "withdrawn",
        "reason": reason,
    })
}

fn parse(reason: &str) -> Result<(Json, String), String> {
    let bytes = serde_json::to_vec(&card(reason)).unwrap();
    parse_report_file("card", &bytes, "vm.lead", "vm.lead--reason")
}

#[test]
fn a_closed_card_keeps_a_long_relayed_reason_in_full() {
    for reason in [format!("Jared via Grok: {}", "words ".repeat(664)), "🪁".repeat(2000)] {
        let (view, _) = parse(&reason).expect("a reason of exactly 4000 UTF-16 units is valid");
        assert_eq!(view["reason"], reason);
        assert_eq!(view["state"], "withdrawn");
    }
}

#[test]
fn a_closed_card_refuses_a_reason_over_the_new_cap_and_keeps_old_files() {
    assert_eq!(parse(&"🪁".repeat(2001)).unwrap_err(), "reason is missing or not valid");
    let old = "r".repeat(500);
    let (view, _) = parse(&old).expect("an old 500-unit reason is still valid");
    assert_eq!(view["reason"], old);
}
