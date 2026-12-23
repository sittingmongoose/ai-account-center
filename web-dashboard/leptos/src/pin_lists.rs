use crate::api::{PinnedList, PinnedPanel};
use crate::fmt;

fn saved_seconds(list: &PinnedList, server_now_ms: f64) -> Option<i64> {
    let at = list.read_at_ms.filter(|_| list.state == "saved")?;
    let seconds = ((server_now_ms - at) / 1000.0).floor();
    seconds.is_finite().then_some(seconds as i64)
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

pub(crate) fn count_words(panel: &PinnedPanel) -> Option<(String, String)> {
    if panel.unavailable.is_some() {
        return None;
    }
    let words = panel.head.split(" · ").next().unwrap_or_default();
    let digits = words.chars().take_while(char::is_ascii_digit).count();
    Some(if digits == 0 {
        (panel.counts.pinned.to_string(), " pinned in T3".to_string())
    } else {
        (words[..digits].to_string(), words[digits..].to_string())
    })
}

pub(crate) fn header_words(panel: &PinnedPanel, server_now_ms: f64) -> Option<String> {
    let mut ages: Vec<i64> = panel
        .lists
        .iter()
        .filter_map(|list| saved_seconds(list, server_now_ms))
        .collect();
    ages.sort_unstable();
    let (newest, oldest) = (fmt::long_age(*ages.first()?), fmt::long_age(*ages.last()?));
    Some(match (ages.len(), newest == oldest) {
        (1, _) => format!("1 list saved {oldest}"),
        (n, true) => format!("{n} lists saved {oldest}"),
        (n, false) => format!("{n} lists saved, oldest {oldest}"),
    })
}

pub(crate) fn list_lines(panel: &PinnedPanel, server_now_ms: f64) -> Vec<String> {
    let mut groups: Vec<(String, Vec<&str>)> = Vec::new();
    for list in &panel.lists {
        let words = match (list.state.as_str(), saved_seconds(list, server_now_ms)) {
            (_, Some(seconds)) => format!("Saved {}", fmt::long_age(seconds)),
            ("waiting", None) => "Not answered yet".to_string(),
            _ => continue,
        };
        let name = list.label.strip_prefix("the ").unwrap_or(&list.label);
        match groups.iter_mut().find(|(held, _)| *held == words) {
            Some((_, names)) => names.push(name),
            None => groups.push((words, vec![name])),
        }
    }
    groups.sort_by_key(|(words, _)| words == "Not answered yet");
    groups
        .into_iter()
        .map(|(words, names)| format!("{words}: {}", names.join(", ")))
        .collect()
}

pub(crate) fn row_words(panel: &PinnedPanel, machine: &str, server_now_ms: f64) -> Option<String> {
    let list = panel.lists.iter().find(|list| list.machine == machine)?;
    let seconds = saved_seconds(list, server_now_ms)?;
    Some(format!("Saved list, {}", fmt::long_age(seconds)))
}

pub(crate) fn empty_words(panel: &PinnedPanel) -> Option<String> {
    if let Some(why) = &panel.unavailable {
        return Some(format!("{}.", capital(why.trim_end_matches('.'))));
    }
    panel.updates.is_empty().then(|| {
        if panel.lists.iter().any(|list| list.state == "saved") {
            "No threads were pinned when these lists were saved.".to_string()
        } else {
            "No threads are pinned in T3.".to_string()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: f64 = 1_798_000_000_000.0;
    const HOUR: f64 = 3_600_000.0;

    fn panel(value: serde_json::Value) -> PinnedPanel {
        serde_json::from_value(value).expect("the panel reads")
    }

    fn saved(machine: &str, label: &str, hours: f64) -> serde_json::Value {
        json!({"machine": machine, "label": label, "state": "saved", "readAtMs": NOW - hours * HOUR})
    }

    fn waiting(machine: &str, label: &str) -> serde_json::Value {
        json!({"machine": machine, "label": label, "state": "waiting"})
    }

    #[test]
    fn a_saved_list_says_its_age_in_the_header_the_line_and_the_row() {
        let shown = panel(json!({
            "head": "5 pinned so far, waiting for 2 computers · 1 looping",
            "counts": {"pinned": 5},
            "lists": [
                saved("vm", "the VM", 72.0),
                waiting("mac", "the Mac"),
                saved("nas1", "Nas1", 72.0),
                waiting("odroid", "Odroid"),
                {"machine": "alexis", "label": "Alexis PC", "state": "failed"},
            ],
            "updates": [{"id": "a"}]
        }));
        assert_eq!(
            count_words(&shown),
            Some(("5".into(), " pinned so far, waiting for 2 computers".into()))
        );
        assert_eq!(
            header_words(&shown, NOW).as_deref(),
            Some("2 lists saved 3 d ago")
        );
        assert_eq!(
            list_lines(&shown, NOW),
            ["Saved 3 d ago: VM, Nas1", "Not answered yet: Mac, Odroid"]
        );
        assert_eq!(
            row_words(&shown, "vm", NOW).as_deref(),
            Some("Saved list, 3 d ago")
        );
        for current in ["mac", "alexis", "windows"] {
            assert_eq!(row_words(&shown, current, NOW), None, "{current}");
        }
        assert_eq!(empty_words(&shown), None);
        assert_eq!(
            header_words(&shown, NOW + 24.0 * HOUR).as_deref(),
            Some("2 lists saved 4 d ago"),
            "the age keeps counting on an open page"
        );
    }

    #[test]
    fn without_the_servers_time_no_age_is_made_up() {
        let shown = panel(json!({"lists": [saved("vm", "the VM", 72.0)]}));
        assert_eq!(header_words(&shown, f64::NAN), None);
        assert_eq!(row_words(&shown, "vm", f64::NAN), None);
        assert!(list_lines(&shown, f64::NAN).is_empty());
    }

    #[test]
    fn lists_saved_at_different_times_name_the_oldest() {
        let shown =
            panel(json!({"lists": [saved("vm", "the VM", 2.0), saved("mac", "the Mac", 72.0)]}));
        assert_eq!(
            header_words(&shown, NOW).as_deref(),
            Some("2 lists saved, oldest 3 d ago")
        );
        assert_eq!(
            list_lines(&shown, NOW),
            ["Saved 2 h ago: VM", "Saved 3 d ago: Mac"]
        );
        let one = panel(json!({"lists": [saved("vm", "the VM", 2.0)]}));
        assert_eq!(
            header_words(&one, NOW).as_deref(),
            Some("1 list saved 2 h ago")
        );
    }

    #[test]
    fn nothing_pinned_is_said_only_when_every_list_was_read() {
        let unread = panel(json!({
            "unavailable": "waiting for the Mac; the others have no pinned threads",
            "lists": [waiting("mac", "the Mac")]
        }));
        assert_eq!(count_words(&unread), None);
        assert_eq!(
            empty_words(&unread).as_deref(),
            Some("Waiting for the Mac; the others have no pinned threads.")
        );
        let all_saved = panel(json!({
            "head": "0 pinned in T3", "lists": [saved("vm", "the VM", 72.0)]
        }));
        assert_eq!(
            empty_words(&all_saved).as_deref(),
            Some("No threads were pinned when these lists were saved.")
        );
        let read = panel(json!({"head": "0 pinned in T3"}));
        assert_eq!(
            empty_words(&read).as_deref(),
            Some("No threads are pinned in T3.")
        );
        assert_eq!(header_words(&read, NOW), None);
        assert!(list_lines(&read, NOW).is_empty());
    }

    #[test]
    fn an_older_dashboard_without_lists_keeps_its_count() {
        let older = panel(json!({"counts": {"pinned": 4}, "updates": [{"id": "a"}]}));
        assert_eq!(
            count_words(&older),
            Some(("4".into(), " pinned in T3".into()))
        );
    }
}
