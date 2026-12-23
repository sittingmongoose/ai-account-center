use crate::feed::{Feeds, Generation, HOME_ANTIGRAVITY, HOME_DASHBOARD, HOME_OPENS};
use aac_num::ecma::{iso_prefixed, parse_instant, to_iso_string};
use aac_num::intl::ascii_compare;
use aac_views::decline::Decline;
use aac_views::home::fed as view_fed;
use aac_views::js_json;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

const FEED_CAP: usize = 4 * 1024 * 1024;
const EXACT_DEPTH: usize = 64;
const TIME_MIN: f64 = 100_000_000_000.0;
const TIME_MAX: f64 = 8_640_000_000_000_000.0;
const SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Inputs {
    pub(crate) platform: String,
    pub(crate) secure: bool,
    pub(crate) dashboard: Value,
    pub(crate) opens: Value,
    pub(crate) antigravity: Value,
}

fn json_exact(value: &Value, depth: usize) -> bool {
    if depth > EXACT_DEPTH {
        return false;
    }
    match value {
        Value::Object(map) => map
            .iter()
            .all(|(key, member)| key != "__proto__" && json_exact(member, depth + 1)),
        Value::Array(items) => items.iter().all(|member| json_exact(member, depth + 1)),
        _ => true,
    }
}

fn sort_words(dashboard: &Value) -> Result<Vec<String>, Decline> {
    let mut words = Vec::new();
    if let Some(accounts) = dashboard.get("accounts").and_then(Value::as_array) {
        for account in accounts {
            words.push(match account.get("id") {
                Some(Value::String(id)) => id.clone(),
                _ => String::new(),
            });
        }
    }
    if let Some(rows) = dashboard
        .get("claudeSignIns")
        .and_then(|renewal| renewal.get("signIns"))
        .and_then(Value::as_array)
    {
        for row in rows {
            words.push(string_coercion(row.get("profile"))?);
        }
    }
    Ok(words)
}

fn string_coercion(value: Option<&Value>) -> Result<String, Decline> {
    match value {
        None => Ok("undefined".into()),
        Some(Value::Null) => Ok("null".into()),
        Some(Value::Bool(flag)) => Ok(flag.to_string()),
        Some(Value::String(text)) => Ok(text.clone()),
        Some(Value::Number(number)) => Ok(aac_num::ecma::to_string(
            number.as_f64().ok_or(Decline::Number)?,
        )),
        Some(Value::Object(_) | Value::Array(_)) => Err(Decline::Unsupported),
    }
}

fn ranks(words: &[String]) -> Result<Map<String, Value>, Decline> {
    let mut seen = HashSet::new();
    let mut unique: Vec<&String> = words.iter().filter(|w| seen.insert(w.as_str())).collect();
    for word in &unique {
        if ascii_compare(word, word).is_none() {
            return Err(Decline::Collation);
        }
    }
    unique.sort_by(|a, b| ascii_compare(a, b).unwrap_or(Ordering::Equal));
    let mut order = Map::new();
    let mut rank = 0usize;
    for (index, word) in unique.iter().enumerate() {
        if index > 0 && ascii_compare(unique[index - 1], word) != Some(Ordering::Equal) {
            rank += 1;
        }
        order.insert((*word).clone(), Value::from(rank));
    }
    Ok(order)
}

fn reset_epochs(dashboard: &Value) -> Result<Map<String, Value>, Decline> {
    let accounts = dashboard
        .get("accounts")
        .and_then(Value::as_array)
        .ok_or(Decline::Shape)?;
    let mut seen = HashSet::new();
    let mut epochs = Map::new();
    let mut add = |text: &str, epochs: &mut Map<String, Value>| -> Result<(), Decline> {
        if !seen.insert(text.to_owned()) {
            return Ok(());
        }
        let ms = if text.is_empty() {
            None
        } else if iso_prefixed(text) {
            Some(parse_instant(text).ok_or(Decline::Date)?)
        } else {
            return Err(Decline::Date);
        };
        epochs.insert(text.to_owned(), ms.map(Value::from).unwrap_or(Value::Null));
        Ok(())
    };
    for account in accounts {
        let Some(row) = account.as_object() else {
            continue;
        };
        if let Some(Value::String(text)) = row.get("sampledAt") {
            add(text, &mut epochs)?;
        }
        if let Some(windows) = row.get("windows").and_then(Value::as_array) {
            for window in windows {
                let Some(window) = window.as_object() else {
                    continue;
                };
                for key in ["resetAt", "sampledAt"] {
                    if let Some(Value::String(text)) = window.get(key) {
                        add(text, &mut epochs)?;
                    }
                }
            }
        }
    }
    Ok(epochs)
}

pub(crate) fn dashboard_facts(dashboard: &Value) -> Result<Vec<u8>, Decline> {
    let mut facts = Map::new();
    facts.insert(
        "order".into(),
        Value::Object(ranks(&sort_words(dashboard)?)?),
    );
    facts.insert("epochs".into(), Value::Object(reset_epochs(dashboard)?));
    Ok(js_json::write(&Value::Object(facts)))
}

pub(crate) fn dashboard_text(dashboard: &Value) -> Result<Vec<u8>, Decline> {
    let mut top = dashboard.as_object().ok_or(Decline::Shape)?.clone();
    top.insert("updatedAt".into(), Value::String(String::new()));
    Ok(js_json::write(&Value::Object(top)))
}

pub(crate) fn antigravity_envelope(inventory: &Value) -> Result<Vec<u8>, Decline> {
    if !json_exact(inventory, 0) {
        return Err(Decline::Shape);
    }
    let mut epochs: Map<String, Value> = Map::new();
    let mut times: Vec<i64> = Vec::new();
    let mut times_seen: HashSet<i64> = HashSet::new();
    fn visit(
        value: &Value,
        epochs: &mut Map<String, Value>,
        times: &mut Vec<i64>,
        times_seen: &mut HashSet<i64>,
    ) -> Result<(), Decline> {
        match value {
            Value::String(text) if iso_prefixed(text) => {
                let ms = parse_instant(text).ok_or(Decline::Date)?;
                epochs.entry(text.clone()).or_insert(Value::from(ms));
                if times_seen.insert(ms) {
                    times.push(ms);
                }
            }
            Value::Number(number) => {
                let ms = number.as_f64().ok_or(Decline::Number)?;
                if ms.is_finite()
                    && ms.fract() == 0.0
                    && ms.abs() <= SAFE_INTEGER
                    && (TIME_MIN..=TIME_MAX).contains(&ms)
                {
                    let ms = ms as i64;
                    if times_seen.insert(ms) {
                        times.push(ms);
                    }
                }
            }
            Value::Array(items) => {
                for member in items {
                    visit(member, epochs, times, times_seen)?;
                }
            }
            Value::Object(map) => {
                for member in map.values() {
                    visit(member, epochs, times, times_seen)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    visit(inventory, &mut epochs, &mut times, &mut times_seen)?;
    let mut dates = Map::new();
    for ms in &times {
        let mut words = Map::new();
        words.insert(
            "iso".into(),
            Value::String(to_iso_string(*ms).ok_or(Decline::Date)?),
        );
        dates.insert(ms.to_string(), Value::Object(words));
    }
    let mut presentation = Map::new();
    presentation.insert("dates".into(), Value::Object(dates));
    presentation.insert("epochs".into(), Value::Object(epochs));
    presentation.insert("order".into(), Value::Object(Map::new()));
    let mut envelope = Map::new();
    envelope.insert("data".into(), inventory.clone());
    envelope.insert("presentation".into(), Value::Object(presentation));
    Ok(js_json::write(&Value::Object(envelope)))
}

struct Held {
    key: [u8; 32],
    generation: Option<String>,
    refused: Option<Decline>,
}

fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).into()
}

#[derive(Default)]
struct State {
    last: u64,
    sources: HashMap<String, Held>,
}

#[derive(Default)]
pub(crate) struct HomeProducer {
    state: Mutex<State>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(0))
}

fn next_generation(last: &mut u64) -> String {
    *last = (*last + 1).max(now_ms() * 1000);
    last.to_string()
}

fn seen(last: &mut u64, held: &str) {
    if let Ok(number) = held.parse::<u64>()
        && number > *last
    {
        *last = number;
    }
}

pub(crate) struct Captured {
    pub(crate) dashboard: Arc<Generation>,
    pub(crate) dashboard_view: Arc<view_fed::Dashboard>,
    pub(crate) opens: Arc<Generation>,
    pub(crate) antigravity: Arc<Generation>,
}

struct Ensured {
    dashboard_source: String,
    dashboard: Arc<Generation>,
    opens: Arc<Generation>,
    antigravity: Arc<Generation>,
}

impl HomeProducer {
    pub(crate) fn produce(&self, feeds: &Feeds, inputs: &Inputs) -> Result<Value, Decline> {
        let ensured = self.ensure(feeds, inputs)?;
        Ok(serde_json::json!({
            "dashboard": ensured.dashboard.id,
            "opens": ensured.opens.id,
            "antigravity": ensured.antigravity.id,
        }))
    }

    pub(crate) fn capture(&self, feeds: &Feeds, inputs: &Inputs) -> Result<Captured, Decline> {
        let ensured = self.ensure(feeds, inputs)?;
        let dashboard_view =
            feeds.dashboard_of(&ensured.dashboard_source, &ensured.dashboard, false)?;
        Ok(Captured {
            dashboard: ensured.dashboard,
            dashboard_view,
            opens: ensured.opens,
            antigravity: ensured.antigravity,
        })
    }

    fn ensure(&self, feeds: &Feeds, inputs: &Inputs) -> Result<Ensured, Decline> {
        if inputs.platform != "mac" && inputs.platform != "windows" {
            return Err(Decline::Shape);
        }
        if !json_exact(&inputs.dashboard, 0) {
            return Err(Decline::Shape);
        }
        let dashboard_data = dashboard_text(&inputs.dashboard)?;
        let dashboard_key = sha256_bytes(&dashboard_data);
        let opens_bytes = js_json::write(&inputs.opens);
        let opens_key = sha256_bytes(&opens_bytes);
        let inventory_bytes = js_json::write(&inputs.antigravity);
        let inventory_key = sha256_bytes(&inventory_bytes);
        let source = format!(
            "{HOME_DASHBOARD}{}-{}",
            inputs.platform,
            u8::from(inputs.secure)
        );
        let mut state = self.state.lock().map_err(|_| Decline::Internal)?;
        let dashboard = ensure_source(&mut state, feeds, &source, dashboard_key, || {
            let facts = dashboard_facts(&inputs.dashboard)?;
            Ok((dashboard_data, facts))
        })?;
        let opens = ensure_source(&mut state, feeds, HOME_OPENS, opens_key, || {
            Ok((opens_bytes, b"null".to_vec()))
        })?;
        let antigravity =
            ensure_source(&mut state, feeds, HOME_ANTIGRAVITY, inventory_key, || {
                Ok((antigravity_envelope(&inputs.antigravity)?, b"null".to_vec()))
            })?;
        Ok(Ensured {
            dashboard_source: source,
            dashboard,
            opens,
            antigravity,
        })
    }
}

fn ensure_source(
    state: &mut State,
    feeds: &Feeds,
    source: &str,
    key: [u8; 32],
    build: impl FnOnce() -> Result<(Vec<u8>, Vec<u8>), Decline>,
) -> Result<Arc<Generation>, Decline> {
    if let Some(held) = state.sources.get(source)
        && held.key == key
    {
        match (&held.generation, held.refused) {
            (Some(generation), _) => {
                if let Ok(current) = feeds.current(source, generation) {
                    return Ok(current);
                }
            }
            (None, Some(refused)) => return Err(refused),
            (None, None) => return Err(Decline::Shape),
        }
    }
    let (data, facts) = build()?;
    let generation = next_generation(&mut state.last);
    if data.len() + facts.len() + generation.len() + 64 > FEED_CAP {
        state.sources.insert(
            source.to_owned(),
            Held {
                key,
                generation: None,
                refused: Some(Decline::Unsupported),
            },
        );
        return Err(Decline::Unsupported);
    }
    let mut body = Vec::with_capacity(data.len() + facts.len() + generation.len() + 48);
    body.extend_from_slice(br#"{"generation":""#);
    body.extend_from_slice(generation.as_bytes());
    body.extend_from_slice(br#"","data":"#);
    body.extend_from_slice(&data);
    body.extend_from_slice(br#","facts":"#);
    body.extend_from_slice(&facts);
    body.push(b'}');
    let (reply, captured) = feeds.put_captured(source, &body)?;
    let held = reply
        .get("generation")
        .and_then(Value::as_str)
        .ok_or(Decline::Internal)?;
    if held != generation {
        seen(&mut state.last, held);
        return Err(Decline::Stale);
    }
    state.sources.insert(
        source.to_owned(),
        Held {
            key,
            generation: Some(held.to_owned()),
            refused: None,
        },
    );
    Ok(captured)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_change_key_blanks_updated_at_in_its_own_position() {
        let dashboard =
            json!({"schemaVersion": 1, "updatedAt": "2026-11-19T00:00:00.000Z", "accounts": []});
        assert_eq!(
            dashboard_text(&dashboard).unwrap(),
            br#"{"schemaVersion":1,"updatedAt":"","accounts":[]}"#
        );
        let dashboard = json!({"accounts": []});
        assert_eq!(
            dashboard_text(&dashboard).unwrap(),
            br#"{"accounts":[],"updatedAt":""}"#
        );
    }

    #[test]
    fn ranks_and_epochs_are_the_ts_facts() {
        let dashboard = json!({
            "accounts": [
                {"id": "b", "sampledAt": "2026-11-14T10:00:00.000Z",
                 "windows": [{"resetAt": "2026-11-14T12:00:00.000Z", "sampledAt": ""}]},
                {"id": "A", "windows": [{"resetAt": "2026-11-14T10:00:00.000Z"}]},
                {"id": "a"}, {"id": "B"}
            ],
            "claudeSignIns": {"signIns": [{"profile": "z"}, {"profile": null}, {}]}
        });
        let facts: Value = serde_json::from_slice(&dashboard_facts(&dashboard).unwrap()).unwrap();
        let order = facts["order"].as_object().unwrap();
        let words: Vec<&str> = order.keys().map(String::as_str).collect();
        assert_eq!(words, vec!["a", "A", "b", "B", "null", "undefined", "z"]);
        assert_eq!(order["a"], json!(0));
        assert_eq!(order["A"], json!(1));
        assert_eq!(order["null"], json!(4));
        let epochs = facts["epochs"].as_object().unwrap();
        assert_eq!(
            epochs.keys().map(String::as_str).collect::<Vec<_>>(),
            vec!["2026-11-14T10:00:00.000Z", "2026-11-14T12:00:00.000Z", ""]
        );
        assert_eq!(
            epochs["2026-11-14T10:00:00.000Z"],
            json!(1_794_650_400_000i64)
        );
        assert_eq!(epochs[""], Value::Null);
    }

    #[test]
    fn a_non_ascii_sort_word_declines_collation() {
        let dashboard = json!({"accounts": [{"id": "é"}]});
        assert_eq!(dashboard_facts(&dashboard), Err(Decline::Collation));
    }

    #[test]
    fn a_legacy_date_string_declines_date() {
        let dashboard = json!({"accounts": [{"sampledAt": "Nov 14, 2026"}]});
        assert_eq!(dashboard_facts(&dashboard), Err(Decline::Date));
    }

    #[test]
    fn the_envelope_is_the_iso_only_presentation() {
        let inventory = json!({
            "schemaVersion": 1,
            "hostId": "ubuntu",
            "profiles": [{"at": "2026-11-14T10:00:00.000Z", "ms": 1_794_650_400_000i64}]
        });
        let text = antigravity_envelope(&inventory).unwrap();
        let value: Value = serde_json::from_slice(&text).unwrap();
        assert_eq!(value["data"], inventory);
        let presentation = value["presentation"].as_object().unwrap();
        assert_eq!(
            presentation.keys().map(String::as_str).collect::<Vec<_>>(),
            vec!["dates", "epochs", "order"]
        );
        assert_eq!(
            presentation["dates"]["1794650400000"]["iso"],
            json!("2026-11-14T10:00:00.000Z")
        );
        assert_eq!(
            presentation["epochs"]["2026-11-14T10:00:00.000Z"],
            json!(1_794_650_400_000i64)
        );
        assert_eq!(presentation["order"], json!({}));
        assert_eq!(
            text,
            br#"{"data":{"schemaVersion":1,"hostId":"ubuntu","profiles":[{"at":"2026-11-14T10:00:00.000Z","ms":1794650400000}]},"presentation":{"dates":{"1794650400000":{"iso":"2026-11-14T10:00:00.000Z"}},"epochs":{"2026-11-14T10:00:00.000Z":1794650400000},"order":{}}}"#
        );
    }

    #[test]
    fn a_proto_key_or_excess_depth_declines_shape() {
        let inventory = json!({"__proto__": {}});
        assert_eq!(antigravity_envelope(&inventory), Err(Decline::Shape));
        let mut deep = json!({});
        for _ in 0..70 {
            deep = json!({"nested": deep});
        }
        assert_eq!(antigravity_envelope(&deep), Err(Decline::Shape));
    }

    #[test]
    fn the_producer_pushes_once_per_change_and_names_the_held_generations() {
        let feeds = Feeds::new();
        let producer = HomeProducer::default();
        let inputs = Inputs {
            platform: "mac".into(),
            secure: false,
            dashboard: json!({"schemaVersion": 1, "updatedAt": "x", "accounts": []}),
            opens: json!([]),
            antigravity: json!({"schemaVersion": 1, "hostId": "ubuntu", "profiles": []}),
        };
        let first = producer.produce(&feeds, &inputs).unwrap();
        let second = producer.produce(&feeds, &inputs).unwrap();
        assert_eq!(
            first, second,
            "an unchanged input names the same generations"
        );
        let mut changed = inputs.dashboard.clone();
        changed["updatedAt"] = json!("y");
        let mut same_key = inputs.clone();
        same_key.dashboard = changed;
        assert_eq!(producer.produce(&feeds, &same_key).unwrap(), first);
        let mut new_content = inputs.clone();
        new_content.dashboard["accounts"] = json!([{"id": "a", "windows": []}]);
        let third = producer.produce(&feeds, &new_content).unwrap();
        assert_ne!(third["dashboard"], first["dashboard"]);
        assert_eq!(third["opens"], first["opens"]);
        let held = feeds
            .current("home-dashboard-mac-0", third["dashboard"].as_str().unwrap())
            .unwrap();
        assert!(matches!(
            held.prepared,
            crate::feed::Prepared::Dashboard(None)
        ));
        feeds
            .dashboard("home-dashboard-mac-0", &held.id)
            .expect("the held dashboard prepares");
    }

    #[test]
    fn the_producer_texts_are_the_ts_producer_texts() {
        let goldens: Value = serde_json::from_str(include_str!(
            "../../../tests/spec/home-producer-goldens.json"
        ))
        .unwrap();
        let entries = goldens["entries"].as_array().unwrap();
        let (mut equal, mut declined) = (0, 0);
        for entry in entries {
            let name = entry["name"].as_str().unwrap();
            let dashboard = &entry["dashboard"];
            let antigravity = &entry["antigravity"];
            if entry.get("expectDecline") == Some(&Value::Bool(true)) {
                let refused = !json_exact(dashboard, 0)
                    || dashboard_text(dashboard).is_err()
                    || dashboard_facts(dashboard).is_err()
                    || !json_exact(antigravity, 0)
                    || antigravity_envelope(antigravity).is_err();
                assert!(refused, "{name}: the producer must decline this input");
                declined += 1;
                continue;
            }
            let expected = &entry["expected"];
            assert_eq!(
                dashboard_text(dashboard).unwrap(),
                expected["dashboardText"].as_str().unwrap().as_bytes(),
                "{name}: change-key text"
            );
            assert_eq!(
                dashboard_facts(dashboard).unwrap(),
                expected["facts"].as_str().unwrap().as_bytes(),
                "{name}: facts"
            );
            assert_eq!(
                js_json::write(&entry["opens"]),
                expected["opensText"].as_str().unwrap().as_bytes(),
                "{name}: opens text"
            );
            assert_eq!(
                antigravity_envelope(antigravity).unwrap(),
                expected["antigravityEnvelope"].as_str().unwrap().as_bytes(),
                "{name}: ISO envelope"
            );
            equal += 1;
        }
        assert!(equal > 0 && declined > 0);
        eprintln!("home producer goldens: {equal} byte-equal, {declined} declined");
    }
}
