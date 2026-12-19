use super::{DayTrim, Ingestor, Remember, cell_day, digest, PartDigest};
use aac_num::ecma::parse_instant;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

impl Ingestor {
    pub fn trim(&self, reports: &[Value]) -> (Vec<Value>, Vec<Remember>) {
        let mut trimmed = Vec::new();
        let mut remember = Vec::new();
        for report in reports {
            let kind = report["kind"].as_str().unwrap_or("live");
            let key = format!(
                "{}\u{0}{}\u{0}{kind}",
                report["computer"].as_str().unwrap_or(""),
                report["tool"].as_str().unwrap_or(""),
            );
            let cells = report["cells"].as_array().map(Vec::as_slice).unwrap_or_default();
            let day = |cell: &Value| cell_day(cell["hour"].as_str());
            let read_at = report["readAt"].as_str().and_then(parse_instant);
            let DayTrim {
                same,
                same_set,
                digests: day_digests,
                skipped_same,
            } = self.trim_days(&key, cells, day, read_at);
            let empty = Vec::new();
            let session_digests: HashMap<String, PartDigest> = report["sessions"]
                .as_array()
                .unwrap_or(&empty)
                .iter()
                .filter_map(|s| s["sessionKey"].as_str().map(|k| (k.to_string(), digest(s))))
                .collect();
            let before_sessions = self.sessions.get(&key);
            let mut out: Map<String, Value> = report
                .as_object()
                .map(|fields| {
                    fields
                        .iter()
                        .map(|(name, value)| match name.as_str() {
                            "cells" | "sessions" => (name.clone(), Value::Null),
                            _ => (name.clone(), value.clone()),
                        })
                        .collect()
                })
                .unwrap_or_default();
            out.insert(
                "cells".into(),
                Value::Array(
                    cells
                        .iter()
                        .filter(|cell| !same_set.contains(&day(cell)))
                        .cloned()
                        .collect(),
                ),
            );
            out.insert(
                "sessions".into(),
                Value::Array(
                    report["sessions"]
                        .as_array()
                        .unwrap_or(&empty)
                        .iter()
                        .filter(|s| {
                            let k = s["sessionKey"].as_str().unwrap_or("");
                            before_sessions.and_then(|b| b.get(k)) != session_digests.get(k)
                        })
                        .cloned()
                        .collect(),
                ),
            );
            if !same.is_empty() {
                out.insert("sameDays".into(), Value::Array(same.iter().map(|d| json!(d)).collect()));
            }
            trimmed.push(Value::Object(out));
            remember.push(Remember {
                key,
                days: if kind == "live" && report["complete"] != true {
                    HashMap::new()
                } else {
                    day_digests
                },
                sessions: session_digests,
                skipped_same,
            });
        }
        (trimmed, remember)
    }
}
