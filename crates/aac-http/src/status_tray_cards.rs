use aac_views::decline::Decline;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};

pub(crate) const PATH: &str = "/api/status/cards";
pub(crate) const READ_BUDGET: Duration = Duration::from_secs(8);

fn words(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn fields<'a>(values: impl IntoIterator<Item = (&'a str, Option<&'a str>)>) -> Vec<Value> {
    values
        .into_iter()
        .filter_map(|(label, value)| Some(json!({"label":label, "text":value?})))
        .collect()
}

fn card_for_tray(card: &Value, time_zone: chrono_tz::Tz) -> Option<Value> {
    let title = words(&card["title"])?;
    let date = words(&card["neededBy"]["at"])
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map(|at| {
            at.with_timezone(&time_zone)
                .format("%b %-d, %Y at %-I:%M %p %Z")
                .to_string()
        });
    let reversible = card["reversible"]["yes"].as_bool().map(|yes| {
        let answer = if yes { "Yes" } else { "No" };
        match words(&card["reversible"]["how"]) {
            Some(how) => format!("{answer} — {how}"),
            None => answer.to_owned(),
        }
    });
    let context = fields([
        ("Project", words(&card["projectName"])),
        ("Stream", words(&card["streamName"])),
        ("Asked by", words(&card["agentName"])),
        ("Computer", words(&card["computerName"])),
        ("About", words(&card["about"])),
        ("What's happening", words(&card["now"])),
        ("Waiting on this", words(&card["blocks"])),
        ("If unanswered", words(&card["neededBy"]["ifNoAnswer"])),
        ("Needed by", date.as_deref()),
        ("Can be undone", reversible.as_deref()),
    ]);
    let recommendation = &card["recommendation"];
    let recommended = words(&recommendation["key"])
        .filter(|_| card["kind"] != "judgement")
        .and_then(|key| rows(&card["options"]).find(|option| option["key"] == key))
        .and_then(|option| words(&option["label"]))
        .map(|label| {
            json!({
                "title": label,
                "fields": fields([
                    ("Why", words(&recommendation["why"])),
                    ("Confidence", words(&recommendation["confidence"])),
                    ("What would change it", words(&recommendation["flip"])),
                ])
            })
        });
    let options: Vec<_> = rows(&card["options"])
        .filter_map(|option| Some(json!({
            "title": words(&option["label"])?,
            "fields": fields([("Gets", words(&option["gets"])), ("Costs", words(&option["costs"]))])
        })))
        .collect();
    Some(json!({
        "id": words(&card["id"])?,
        "title": title,
        "kind": words(&card["kind"]),
        "label": words(&card["label"]),
        "context": context,
        "options": options,
        "recommendation": recommended,
    }))
}

#[derive(Deserialize)]
struct StatusCards {
    cards: OpenCards,
}

#[derive(Deserialize)]
struct OpenCards {
    open: Vec<Value>,
}

impl StatusCards {
    fn tray_view(&self, time_zone: chrono_tz::Tz) -> Value {
        json!({
            "cards": self.cards.open.iter().filter(|card| card["kind"] != "sample")
                .filter_map(|card| card_for_tray(card, time_zone)).collect::<Vec<_>>()
        })
    }
}

pub(crate) async fn read(
    produce: &Arc<crate::status_produce::Produce>,
    limits: Option<&crate::limits::Limits>,
    now: u64,
    time_zone: &str,
    zone: &aac_status::produce::facts::ZoneFacts,
) -> Result<Value, Decline> {
    let view = tokio::time::timeout(
        READ_BUDGET,
        produce.view_async_encoded(limits, now, time_zone, zone, false, None),
    )
    .await
    .map_err(|_| Decline::Deadline)??;
    let crate::view_reply::EncodedView::Payload { bytes, .. } = view else {
        return Err(Decline::Internal);
    };
    let status: StatusCards = serde_json::from_slice(&bytes).map_err(|_| Decline::Shape)?;
    let time_zone = time_zone.parse().map_err(|_| Decline::Locale)?;
    Ok(status.tray_view(time_zone))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tray_receives_open_card_words_without_answer_or_thread_data() {
        let status = json!({
            "threads": {"rows":[{"private":true}]},
            "cards": {
                "answered": [{"card": {"id": "past", "title": "Past question"}}],
                "open": [{
                    "id": "vm.agent--Q1", "label": "Q1", "title": "Pick a route", "kind": "question",
                    "projectName": "Example project", "askedBy": "vm.agent", "agentName": "Support agent",
                    "computerName": "Ubuntu", "streamName": "Delivery",
                    "about": "Sign-in retry", "now": "The service is slow.",
                    "blocks": "The rollout.", "neededBy": {"at":"2026-12-07T15:00:00Z","ifNoAnswer":"It waits."},
                    "reversible": {"yes": false, "how": "Old logins are gone."},
                    "options": [{"key":"A","label":"Retry", "gets":"A new attempt", "costs":"Five minutes"}, {"key":"B","label":"Wait","gets":"A quiet hour","costs":"Nothing"}],
                    "recommendation": {"key":"A", "why":"It is quick."}, "seq":4, "cardSha256":"private",
                    "notes":[{"note":"private"}]
                }, {"id":"sample","title":"Not a question","kind":"sample"}]
            }
        });
        let status: StatusCards = serde_json::from_value(status).expect("tray card input");
        let tray = status.tray_view(chrono_tz::America::New_York);
        let cards = tray["cards"].as_array().expect("open cards");
        assert_eq!(cards.len(), 1);
        let card = &cards[0];
        let labels: Vec<_> = rows(&card["context"])
            .filter_map(|row| words(&row["label"]))
            .collect();
        assert_eq!(
            labels,
            [
                "Project",
                "Stream",
                "Asked by",
                "Computer",
                "About",
                "What's happening",
                "Waiting on this",
                "If unanswered",
                "Needed by",
                "Can be undone"
            ]
        );
        assert_eq!(card["context"][8]["text"], "Dec 7, 2026 at 10:00 AM EST");
        assert_eq!(card["options"][0]["fields"][1]["text"], "Five minutes");
        assert_eq!(card["recommendation"]["title"], "Retry");
        assert_eq!(
            card["recommendation"]["fields"].as_array().map(Vec::len),
            Some(1)
        );
        for protected in [
            "threads",
            "answered",
            "askedBy",
            "seq",
            "cardSha256",
            "notes",
            "past",
            "private",
        ] {
            assert!(
                !tray.to_string().contains(protected),
                "{protected} escaped the tray projection"
            );
        }
    }

    #[test]
    fn blank_fields_do_not_make_rows_and_judgement_has_no_recommendation() {
        let card = card_for_tray(
            &json!({
                "id":"v","title":"Judge this","kind":"judgement", "about":"  ", "blocks":null,
                "neededBy":{"at":"invalid", "ifNoAnswer":""},
                "options":[{"key":"A","label":"A","gets":"  ", "costs":null}],
                "recommendation":{"key":"A"}
            }),
            chrono_tz::UTC,
        )
        .expect("tray card");
        assert_eq!(card["context"], json!([]));
        assert_eq!(card["options"][0]["fields"], json!([]));
        assert_eq!(card["recommendation"], Value::Null);
    }
}
