use serde_json::{Value, json};
use std::sync::LazyLock;

static COMPUTERS: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../web-dashboard/public/computers.json"))
        .expect("the dashboard computer table is valid JSON")
});

fn text(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn named<'a>(rows: &'a Value, id: &str) -> Option<&'a Value> {
    rows.as_array()?.iter().find(|row| row["id"] == id)
}

fn handle_words(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_.".contains(&b))
}

fn generated_handle(name: &str) -> bool {
    name.strip_prefix("t3-")
        .is_some_and(|id| id.len() == 8 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn agent_name(asked_by: &Value) -> Option<String> {
    let name = text(asked_by)?;
    if generated_handle(name) {
        return None;
    }
    let Some((prefix, agent)) = name
        .split_once('.')
        .filter(|(prefix, agent)| handle_words(prefix) && handle_words(agent))
    else {
        return Some(name.to_owned());
    };
    crate::computers::exact_computer(prefix)?;
    if agent.contains('.') || generated_handle(agent) {
        return None;
    }
    let words = agent
        .split(['-', '_'])
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = words.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect())
}

fn add_names(card: &mut Value, projects: &Value, machines: &Value) {
    let project = text(&card["project"]);
    let board = project.and_then(|id| named(projects, id));
    let project_name = board.and_then(|p| text(&p["label"])).or(project);
    let stream = text(&card["stream"]);
    let stream_name = text(&card["streamLabel"]).or_else(|| {
        let id = stream?;
        board
            .and_then(|board| named(&board["streams"], id))
            .and_then(|row| text(&row["label"]))
            .or(Some(id))
    });
    let computer = text(&card["writer"]).and_then(|writer| writer.split_once('.').map(|(computer, _)| computer));
    let computer_name = computer.and_then(|id| {
        let configured = if id == "vm" { "ubuntu" } else { id };
        named(machines, id)
            .or_else(|| named(machines, configured))
            .and_then(|machine| text(&machine["label"]))
            .or_else(|| text(&COMPUTERS[configured]["label"]))
    });
    let names = [
        ("projectName", project_name.map(str::to_owned)),
        ("streamName", stream_name.map(str::to_owned)),
        ("agentName", agent_name(&card["askedBy"])),
        ("computerName", computer_name.map(str::to_owned)),
    ];
    if let Some(card) = card.as_object_mut() {
        for (key, name) in names {
            if let Some(name) = name {
                card.insert(key.to_owned(), json!(name));
            }
        }
    }
}

pub(crate) fn add_names_to_cards(snapshot: &mut Value) {
    let Some(view) = snapshot.as_object_mut() else { return };
    let Some(held_cards) = view.get_mut("cards") else {
        return;
    };
    let mut cards = std::mem::take(held_cards);
    let empty = Value::Null;
    let projects = view.get("projects").unwrap_or(&empty);
    let machines = view.get("machines").and_then(|m| m.get("rows")).unwrap_or(&empty);
    if let Some(open) = cards.get_mut("open").and_then(Value::as_array_mut) {
        for card in open {
            add_names(card, projects, machines);
        }
    }
    if let Some(answered) = cards.get_mut("answered").and_then(Value::as_array_mut) {
        for entry in answered {
            if let Some(card) = entry.get_mut("card") {
                add_names(card, projects, machines);
            }
        }
    }
    view.insert("cards".to_owned(), cards);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_use_the_card_and_the_matching_project_and_computer() {
        let card = json!({
            "id": "vm.status-lead--Q1", "seq": 2, "cardSha256": "exact",
            "writer": "vm.status-lead", "project": "aac", "stream": "STATUS",
            "askedBy": "vm.status-lead"
        });
        let mut snapshot = json!({
            "cards": {"open": [card], "answered": [{"card": card}]},
            "projects": [{"id": "aac", "label": "AI Account Center",
                "streams": [{"id": "STATUS", "label": "Agent status"}]}],
            "machines": {"rows": [{"id": "ubuntu", "label": "Ubuntu VM"}]}
        });
        add_names_to_cards(&mut snapshot);
        let open = &snapshot["cards"]["open"][0];
        assert_eq!(open, &snapshot["cards"]["answered"][0]["card"]);
        assert_eq!(open["projectName"], "AI Account Center");
        assert_eq!(open["streamName"], "Agent status");
        assert_eq!(open["agentName"], "Status lead");
        assert_eq!(open["computerName"], "Ubuntu VM");
        assert_eq!(open["seq"], 2);
        assert_eq!(open["cardSha256"], "exact");
    }

    #[test]
    fn dotted_askers_use_known_computer_prefixes_and_never_show_writer_ids() {
        let mac_alias = COMPUTERS["mac"]["sshAlias"].as_str().unwrap();
        let mac_alias_asker = format!("{mac_alias}.chart-review");
        for (asked, expected) in [
            ("mac.helper", Some("Helper")),
            ("vm.status-lead", Some("Status lead")),
            ("alexisgamingpc.review-lead", Some("Review lead")),
            (mac_alias_asker.as_str(), Some("Chart review")),
            ("Dr. Rivera", Some("Dr. Rivera")),
            ("Release 2.1 reviewer", Some("Release 2.1 reviewer")),
            ("AlexisGamingPC.review-lead", Some("AlexisGamingPC.review-lead")),
            ("chart-review", Some("chart-review")),
            ("unknown.helper", None),
            ("unknown.helper-other", None),
            ("mac.t3-1234abcd", None),
            ("mac.vm.helper", None),
            ("mac.", Some("mac.")),
        ] {
            let mut card = json!({"writer": "vm.fixture", "askedBy": asked});
            add_names(&mut card, &Value::Null, &Value::Null);
            assert_eq!(card["agentName"].as_str(), expected, "{asked}");
        }
    }

    #[test]
    fn a_stream_label_without_an_id_gets_a_name_in_both_card_lists() {
        let card = json!({"stream": null, "streamLabel": "Editorial review"});
        let mut snapshot = json!({"cards": {"open": [card], "answered": [{"card": card}]}});
        add_names_to_cards(&mut snapshot);
        assert_eq!(snapshot["cards"]["open"][0]["streamName"], "Editorial review");
        assert_eq!(
            snapshot["cards"]["answered"][0]["card"]["streamName"],
            "Editorial review"
        );
    }

    #[test]
    fn an_invalid_card_list_is_left_for_the_status_shape_check() {
        let original = json!({"cards": 1});
        let mut view = original.clone();
        add_names_to_cards(&mut view);
        assert_eq!(view, original);
    }

    #[test]
    fn missing_fields_do_not_borrow_context_from_an_unrelated_project() {
        let mut card =
            json!({"writer": "windows.t3-1234abcd", "askedBy": "t3-1234abcd", "project": "other", "stream": "F"});
        add_names(
            &mut card,
            &json!([{"id": "aac", "streams": [{"id": "F", "label": "Unrelated"}]}]),
            &Value::Null,
        );
        assert_eq!(card["projectName"], "other");
        assert_eq!(card["streamName"], "F");
        assert_eq!(card["computerName"], "Windows");
        assert!(card.get("agentName").is_none());

        card["streamLabel"] = json!("Human wording from the card");
        add_names(&mut card, &Value::Null, &Value::Null);
        assert_eq!(card["streamName"], "Human wording from the card");

        let mut empty = json!({"project": "  ", "stream": null, "askedBy": ""});
        let original = empty.clone();
        add_names(&mut empty, &Value::Null, &Value::Null);
        assert_eq!(empty, original);
    }
}
