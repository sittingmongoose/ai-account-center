//! In-memory Status fixture edits and clocks. Answers never leave this server.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Local, NaiveTime, TimeZone, Utc};
use serde_json::{Value, json};
use std::error::Error;
use std::io;
use std::sync::MutexGuard;

use super::{Fixtures, fixture_error, iso, read_json, success};

pub(super) fn reset(fixtures: &Fixtures) -> Response {
    let updated = read_json(&fixtures.status_path).and_then(|view| {
        *lock(fixtures)? = view;
        Ok(())
    });
    match updated {
        Ok(()) => success(json!({"ok": true})),
        Err(err) => fixture_error(err.as_ref()),
    }
}

pub(super) fn view(fixtures: &Fixtures, now: DateTime<Utc>) -> Response {
    match live_view(fixtures, now) {
        Ok(view) => success(view),
        Err(err) => fixture_error(err.as_ref()),
    }
}

fn lock(fixtures: &Fixtures) -> io::Result<MutexGuard<'_, Value>> {
    fixtures
        .status
        .lock()
        .map_err(|_| io::Error::other("Status fixture lock poisoned"))
}

fn live_view(fixtures: &Fixtures, now: DateTime<Utc>) -> Result<Value, Box<dyn Error>> {
    let mut view = lock(fixtures)?.clone();
    view["generatedAt"] = json!(iso(now.timestamp_millis()));
    for card in array(&mut view["cards"]["open"])? {
        if let Some(age) = card.get("askedAgo").cloned() {
            let seconds = age
                .as_i64()
                .ok_or_else(|| io::Error::other("invalid askedAgo"))?;
            let at = seconds
                .checked_mul(1000)
                .and_then(|age_ms| now.timestamp_millis().checked_sub(age_ms))
                .and_then(iso)
                .ok_or_else(|| io::Error::other("invalid askedAt"))?;
            card["askedAt"] = json!(at);
            card["ageSeconds"] = age;
        }
    }
    let local_day = now.with_timezone(&Local).date_naive();
    for lease in array(&mut view["simlock"]["leases"])? {
        if lease["sinceClock"]
            .as_str()
            .is_some_and(|clock| !clock.is_empty())
        {
            for (clock, key) in [("sinceClock", "since"), ("expiresClock", "expiresAt")] {
                let local_time =
                    NaiveTime::parse_from_str(lease[clock].as_str().unwrap_or_default(), "%H:%M")?;
                let at = Local
                    .from_local_datetime(&local_day.and_time(local_time))
                    .earliest()
                    .ok_or_else(|| {
                        io::Error::other("fixture lease clock is outside the local day")
                    })?;
                lease[key] = json!(iso(at.timestamp_millis()));
            }
        }
    }
    if view["spendByStream"].is_null() {
        view["spendByStream"] = fixtures.fixture("spend-by-stream.json")?;
    }
    Ok(view)
}

pub(super) fn answers(fixtures: &Fixtures, data: &Value) -> Response {
    let answers = match data.get("answers") {
        None | Some(Value::Null) => &[][..],
        Some(Value::Array(answers))
            if answers.iter().all(|answer| answer["cardId"].is_string()) =>
        {
            answers.as_slice()
        }
        _ => return StatusCode::BAD_REQUEST.into_response(),
    };

    match apply_answers(fixtures, answers) {
        Ok(results) => success(json!({"results": results})),
        Err(err) if err.kind() == io::ErrorKind::InvalidInput => {
            StatusCode::BAD_REQUEST.into_response()
        }
        Err(err) => fixture_error(&err),
    }
}

fn apply_answers(fixtures: &Fixtures, answers: &[Value]) -> io::Result<Vec<Value>> {
    let mut view = lock(fixtures)?;
    let mut cards = view["cards"].clone();
    let results = answers
        .iter()
        .map(|answer| apply_answer(&mut cards, answer))
        .collect::<io::Result<Vec<_>>>()?;
    view["cards"] = cards;
    Ok(results)
}

fn apply_answer(cards: &mut Value, input: &Value) -> io::Result<Value> {
    let id = &input["cardId"];
    let open = array(&mut cards["open"])?;
    let Some(index) = open.iter().position(|card| {
        card["id"] == *id
            && card["seq"] == input["cardSeq"]
            && card["cardSha256"] == input["cardSha256"]
    }) else {
        return Ok(
            json!({"cardId": id, "outcome": "card_changed", "code": "card_changed", "error": "The question changed."}),
        );
    };
    let choice = match input["kind"].as_str() {
        Some(kind @ ("done" | "object")) => json!([kind]),
        _ if input["choice"].is_array() => input["choice"].clone(),
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    };
    let now = iso(Utc::now().timestamp_millis());
    if choice.as_array().is_some_and(Vec::is_empty) {
        let mut note = json!({"at": now, "delivery": {"state": "rang", "at": now, "detail": ""}});
        copy_field(input, &mut note, "note");
        array(&mut open[index]["notes"])?.push(note);
    } else {
        let card = open.remove(index);
        let mut answer = json!({
            "kind": "answer", "choice": choice, "answeredAt": now,
            "delivery": {"state": "rang", "at": now, "detail": "Fixture server: nothing was sent."},
        });
        copy_field(input, &mut answer, "note");
        copy_field(input, &mut answer, "via");
        array(&mut cards["answered"])?.insert(0, json!({"card": card, "answer": answer}));
        for batch in array(&mut cards["batches"])? {
            array(&mut batch["cardIds"])?.retain(|card_id| card_id != id);
        }
    }
    Ok(json!({"cardId": id, "outcome": "recorded", "code": "", "error": ""}))
}

fn copy_field(from: &Value, to: &mut Value, key: &str) {
    if let Some(value) = from.get(key) {
        to[key] = value.clone();
    }
}

fn array(value: &mut Value) -> io::Result<&mut Vec<Value>> {
    value
        .as_array_mut()
        .ok_or_else(|| io::Error::other("expected an array in the Status fixture"))
}
