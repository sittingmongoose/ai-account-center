use super::{array, js_whitespace, s};
use serde_json::{Value as V, json};

const FIRST_READING: &str = "Waiting for the first reading.";

#[must_use]
pub fn source_is_behind(source: &V) -> bool {
    !matches!(source["state"].as_str(), Some("ok" | "unconfigured" | "waiting"))
}

#[must_use]
pub fn awaits(collected: &V, computer: &str) -> bool {
    collected["error"].is_null() && array(&collected["waiting"]).iter().any(|id| id == computer)
}

#[must_use]
pub fn waiting_ref(source: &V) -> V {
    json!({
        "id": source["id"],
        "label": source["label"],
        "state": "waiting",
        "asOf": null,
        "ageSeconds": null,
        "detail": FIRST_READING,
    })
}

fn waiting_for(names: &[&str]) -> String {
    format!("Waiting for {}.", names.join(", "))
}

#[must_use]
pub fn still_waiting(collected: &V, labels: &V, clock: &str) -> Option<String> {
    let names: Vec<&str> = collected["waiting"]
        .as_array()?
        .iter()
        .filter_map(V::as_str)
        .map(|id| labels[id].as_str().unwrap_or(id))
        .collect();
    if names.is_empty() {
        return None;
    }
    let any_read = array(&collected["data"]).iter().any(|row| row["readAt"].is_number());
    let waiting = waiting_for(&names);
    Some(if any_read {
        format!("{waiting} The rest read {clock}.")
    } else {
        waiting
    })
}

#[must_use]
pub fn machines_reading(rows: &[V], clock: &str) -> (&'static str, String) {
    let (waiting, off): (Vec<&V>, Vec<&V>) = rows
        .iter()
        .filter(|row| row["state"] != "ok")
        .partition(|row| row["state"] == "stale" && row["asOf"].is_null());
    let names: Vec<&str> = waiting.iter().map(|row| s(&row["label"])).collect();
    let mut words: Vec<String> = off
        .iter()
        .map(|row| {
            format!("{} {}: {}", s(&row["label"]), s(&row["state"]), s(&row["detail"]))
                .trim_matches(js_whitespace)
                .to_owned()
        })
        .collect();
    match (off.is_empty(), names.is_empty()) {
        (true, true) => ("ok", format!("All {} machines read by {clock}.", rows.len())),
        (true, false) => ("waiting", format!("{} The rest read {clock}.", waiting_for(&names))),
        (false, nobody_awaited) => {
            if !nobody_awaited {
                words.push(waiting_for(&names));
            }
            ("stale", words.join(" "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(label: &str, state: &str, as_of: V, detail: V) -> V {
        json!({"label": label, "state": state, "asOf": as_of, "detail": detail})
    }

    #[test]
    fn machines_wait_for_the_unanswered_ones_and_name_only_the_others_as_a_problem() {
        let read = || machine("Ubuntu VM", "ok", json!("2026-12-23T12:00:00Z"), V::Null);
        let unread = |label| machine(label, "stale", V::Null, json!(FIRST_READING));
        let down = || machine("Mac", "unreachable", V::Null, json!("ssh failed (since 7:00 AM)."));
        let old = || {
            machine(
                "Nas1",
                "stale",
                json!("2026-12-23T11:00:00Z"),
                json!("No new reading since 6:00 AM."),
            )
        };
        for (rows, want) in [
            (vec![read(), read()], ("ok", "All 2 machines read by 7:01 AM.")),
            (
                vec![read(), unread("Odroid"), unread("Unraid")],
                ("waiting", "Waiting for Odroid, Unraid. The rest read 7:01 AM."),
            ),
            (
                vec![read(), down(), old(), unread("Odroid")],
                (
                    "stale",
                    "Mac unreachable: ssh failed (since 7:00 AM). Nas1 stale: No new reading since 6:00 AM. Waiting for Odroid.",
                ),
            ),
        ] {
            let (state, detail) = machines_reading(&rows, "7:01 AM");
            assert_eq!((state, detail.as_str()), want);
        }
    }

    #[test]
    fn a_waiting_source_is_neither_current_nor_behind() {
        for (state, behind) in [
            ("ok", false),
            ("unconfigured", false),
            ("waiting", false),
            ("missing", true),
            ("stale", true),
            ("error", true),
            ("unreadable", true),
        ] {
            assert_eq!(source_is_behind(&json!({"state": state})), behind, "{state}");
        }
    }

    #[test]
    fn nobody_is_awaited_once_the_whole_source_failed() {
        let labels = json!({"mac": "Mac"});
        let waiting = json!({"data": [], "error": null, "waiting": ["mac"]});
        assert!(awaits(&waiting, "mac") && !awaits(&waiting, "vm"));
        assert_eq!(
            still_waiting(&waiting, &labels, "7:01 AM").as_deref(),
            Some("Waiting for Mac.")
        );
        let failed = json!({"data": [], "error": {"reason": "no list"}, "waiting": ["mac"]});
        assert!(!awaits(&failed, "mac"));
    }
}
