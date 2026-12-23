use aac_status::share::NodeFs;
use aac_status::share::reports::{AgentReportsReader, Limits};
use serde_json::json;
use std::path::Path;

fn write_card(root: &Path, writer: &str, local: &str, state: &str) {
    let id = format!("{writer}--{local}");
    let folder = root.join("v1").join("writers").join(writer).join("cards");
    std::fs::create_dir_all(&folder).unwrap();
    let doc = json!({
        "schema": "agent-reports/card@1", "id": id, "writer": writer, "seq": 1,
        "writtenAt": "2026-12-20T10:00:00Z", "askedAt": "2026-12-20T10:00:00Z",
        "title": local, "kind": "action", "state": state,
    });
    std::fs::write(folder.join(format!("{id}.json")), serde_json::to_vec(&doc).unwrap()).unwrap();
}

#[test]
fn closed_cards_never_push_out_an_open_one_on_a_real_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for n in 0..6 {
        write_card(&root, "vm.early", &format!("old{n}"), "withdrawn");
    }
    let limits = Limits {
        cards: 2,
        ..Limits::default()
    };
    let mut reader = AgentReportsReader::new(root.clone(), limits);
    reader.scan(&NodeFs, 1_000);
    let late = ["mac.late", "nas1.late", "windows.late"];
    for writer in late {
        write_card(&root, writer, "new", "open");
    }
    for now in [2_000, 3_000, 200_000, 400_000] {
        reader.scan(&NodeFs, now);
        let state = reader.snapshot();
        for writer in late {
            assert!(
                state
                    .cards
                    .iter()
                    .any(|card| card.doc["id"] == format!("{writer}--new")),
                "the open card of {writer} is read at {now}"
            );
        }
    }
    let state = reader.snapshot();
    assert_eq!(state.cards.len(), limits.cards + late.len());
    assert!(state.problems.iter().any(|problem| problem.file == "limits/cards"
        && problem.reason
            == "4 closed card files past the limit of 2 were not read; open and recently changed ones are kept"));
}
