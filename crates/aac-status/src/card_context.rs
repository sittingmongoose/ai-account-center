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

fn is_computer_prefix(prefix: &str) -> bool {
    COMPUTERS.as_object().is_some_and(|computers| {
        computers.iter().any(|(id, computer)| {
            id.eq_ignore_ascii_case(prefix)
                || text(&computer["machineId"]).is_some_and(|id| id.eq_ignore_ascii_case(prefix))
                || computer["names"].as_array().is_some_and(|names| {
                    names
                        .iter()
                        .filter_map(text)
                        .any(|name| name.eq_ignore_ascii_case(prefix))
                })
        })
    })
}

fn agent_name(asked_by: &Value) -> Option<String> {
    let name = text(asked_by)?;
    let name = match name.split_once('.') {
        Some((prefix, agent)) if is_computer_prefix(prefix) && !agent.contains('.') => agent.trim(),
        Some(_) => return None,
        None => name,
    };
    if name.starts_with("t3-") && name[3..].len() == 8 && name[3..].bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    if name
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_".contains(&b))
    {
        let words = name
            .split(['-', '_'])
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let mut chars = words.chars();
        return chars.next().map(|first| first.to_uppercase().chain(chars).collect());
    }
    Some(name.to_owned())
}

fn add_names(card: &mut Value, projects: &Value, machines: &Value) {
    let project = text(&card["project"]);
    let board = project.and_then(|id| named(projects, id));
    let project_name = board.and_then(|p| text(&p["label"])).or(project);
    let stream = text(&card["stream"]);
    let stream_name = stream.and_then(|id| {
        text(&card["streamLabel"])
            .or_else(|| named(&board?["streams"], id).and_then(|s| text(&s["label"])))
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
        for (asked, expected) in [
            ("mac.helper", Some("Helper")),
            ("vm.status-lead", Some("Status lead")),
            ("AlexisGamingPC.review-lead", Some("Review lead")),
            ("unknown.helper", None),
            ("unknown.helper-other", None),
            ("mac.t3-1234abcd", None),
            ("mac.vm.helper", None),
            ("mac.", None),
        ] {
            let mut card = json!({"writer": "vm.fixture", "askedBy": asked});
            add_names(&mut card, &Value::Null, &Value::Null);
            assert_eq!(card["agentName"].as_str(), expected, "{asked}");
        }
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
