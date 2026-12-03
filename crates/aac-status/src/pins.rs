use crate::error::{Error, Result};
use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const TABLE: &str = "orchestration_v2_projection_threads";

const REQUIRED_COLUMNS: [&str; 5] = ["thread_id", "title", "archived_at", "deleted_at", "payload_json"];

pub const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

pub const MAX_PINNED_ROWS: usize = 1000;
pub const MAX_PIN_BYTES: usize = 1024 * 1024;

const EXPLICIT_CHILD_AFTER_MS: i64 = 60_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinnedThread {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub pinned_at: Json,
    #[serde(default)]
    pub pin_order_key: Json,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PinsRead {
    pub pinned: Vec<PinnedThread>,
    pub not_shown: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MachinePinsIn {
    pub machine: String,
    pub pinned: Vec<PinnedThread>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergedPin {
    pub machine: String,
    pub id: String,
    pub title: String,
    pub pinned_at: Json,
    pub pin_order_key: Json,
}

pub fn resolve_db_path(explicit: Option<&str>, env: Option<String>, home: Option<PathBuf>) -> Option<PathBuf> {
    for value in [explicit.map(str::to_string), env].into_iter().flatten() {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    home.map(|dir| dir.join(".t3").join("userdata").join("statev2.sqlite"))
}

pub fn default_db_path(explicit: Option<&str>) -> Option<PathBuf> {
    let env = std::env::var("AAC_T3_STATE_DB").ok();
    let home = std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|value| !value.is_empty()))
        .map(PathBuf::from);
    resolve_db_path(explicit, env, home)
}

fn missing() -> Error {
    Error::new("missing", "T3's state file is missing")
}

fn shape() -> Error {
    Error::new("shape", "T3's state file changed shape")
}

fn limit() -> Error {
    Error::new("limit", "T3's state file is past this reader's pin limits")
}

fn validate_lineage(lineage: Option<&str>, parent: Option<&str>) -> Result<()> {
    match lineage {
        None | Some("null") => Ok(()),
        Some("object") if matches!(parent, None | Some("null" | "text")) => Ok(()),
        Some(_) => Err(shape()),
    }
}

fn is_child(lineage: Option<&str>, parent: Option<&str>) -> bool {
    lineage == Some("object") && parent == Some("text")
}

fn parse_utc_ms(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    let digits = |from: usize, count: usize| -> Option<i64> {
        let span = bytes.get(from..from + count)?;
        if span.iter().all(|c| c.is_ascii_digit()) {
            std::str::from_utf8(span).ok()?.parse().ok()
        } else {
            None
        }
    };
    if bytes.len() < 17 || bytes[4] != b'-' || bytes[7] != b'-' || bytes[10] != b'T' || bytes[13] != b':' {
        return None;
    }
    let year = digits(0, 4)?;
    let month = digits(5, 2)?;
    let day = digits(8, 2)?;
    let hour = digits(11, 2)?;
    let minute = digits(14, 2)?;
    let mut at = 16;
    let mut second = 0i64;
    let mut milli = 0i64;
    if bytes.get(at) == Some(&b':') {
        second = digits(at + 1, 2)?;
        at += 3;
        if bytes.get(at) == Some(&b'.') {
            let start = at + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end].is_ascii_digit() && end - start < 9 {
                end += 1;
            }
            let fraction = &bytes[start..end];
            if fraction.is_empty() || bytes.get(end).is_some_and(|c| c.is_ascii_digit()) {
                return None;
            }
            let scaled = format!("{:0<3}", std::str::from_utf8(fraction).ok()?);
            milli = scaled[..3].parse().unwrap_or(0);
            at = end;
        }
    }
    if bytes.get(at..) != Some(b"Z".as_slice()) || !(1..=12).contains(&month) || hour > 23 || minute > 59 || second > 59
    {
        return None;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let last_day = match month {
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if day < 1 || day > last_day {
        return None;
    }
    let (y, m) = (
        if month <= 2 { year - 1 } else { year },
        if month <= 2 { month + 9 } else { month - 3 },
    );
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let epoch_seconds = days * 86_400 + hour * 3_600 + minute * 60 + second;
    Some(epoch_seconds.checked_mul(1000)? + milli)
}

fn explicit_child_pin(pinned_at: Option<&str>, created_at: Option<&str>) -> bool {
    match (pinned_at.and_then(parse_utc_ms), created_at.and_then(parse_utc_ms)) {
        (Some(pinned), Some(created)) => pinned - created > EXPLICIT_CHILD_AFTER_MS,
        _ => false,
    }
}

fn map_sqlite(error: rusqlite::Error) -> Error {
    if let rusqlite::Error::SqliteFailure(ffi, _) = &error {
        use rusqlite::ffi::ErrorCode;
        if matches!(ffi.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) {
            return Error::new("io", "T3's state file could not be read");
        }
    }
    shape()
}

fn scalar(value: SqlValue) -> Result<Json> {
    match value {
        SqlValue::Text(text) => Ok(Json::String(text)),
        SqlValue::Integer(number) => Ok(Json::Number(number.into())),
        SqlValue::Real(number) => serde_json::Number::from_f64(number).map(Json::Number).ok_or_else(shape),
        SqlValue::Null | SqlValue::Blob(_) => Err(shape()),
    }
}

pub fn read_pinned_threads(path: &Path) -> Result<PinsRead> {
    read(path, false).map(|(pinned, _, not_shown)| PinsRead { pinned, not_shown })
}

pub fn read_remote_rows(path: &Path) -> Result<Vec<Json>> {
    read(path, true).map(|(_, rows, _)| rows)
}

fn read(path: &Path, remote: bool) -> Result<(Vec<PinnedThread>, Vec<Json>, usize)> {
    if !path.is_file() {
        return Err(missing());
    }
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(|_| Error::new("io", "T3's state file could not be read"))?;
    conn.busy_timeout(BUSY_TIMEOUT)
        .map_err(|_| Error::new("io", "T3's state file could not be read"))?;
    conn.pragma_update(None, "query_only", true)
        .map_err(|_| Error::new("io", "T3's state file could not be read"))?;

    let columns: Vec<String> = {
        let mut stmt = conn
            .prepare("SELECT name FROM pragma_table_info(?1)")
            .map_err(map_sqlite)?;
        let rows = stmt
            .query_map([TABLE], |row| row.get::<_, String>(0))
            .map_err(map_sqlite)?;
        let mut names = Vec::new();
        for row in rows {
            names.push(row.map_err(map_sqlite)?);
        }
        names
    };
    if REQUIRED_COLUMNS
        .iter()
        .any(|need| !columns.iter().any(|have| have == need))
    {
        return Err(shape());
    }

    let mut stmt = conn
        .prepare(
            "SELECT thread_id, title, \
                    json_extract(payload_json, '$.pinnedAt'), \
                    json_type(payload_json, '$.pinnedAt'), \
                    json_extract(payload_json, '$.pinOrderKey'), \
                    json_type(payload_json, '$.pinOrderKey'), \
                    json_type(payload_json), \
                    json_type(payload_json, '$.lineage'), \
                    json_type(payload_json, '$.lineage.parentThreadId'), \
                    json_extract(payload_json, '$.createdAt'), \
                    json_type(payload_json, '$.createdAt') \
             FROM orchestration_v2_projection_threads \
             WHERE archived_at IS NULL AND deleted_at IS NULL \
               AND json_extract(payload_json, '$.pinnedAt') IS NOT NULL \
               AND (json_type(payload_json, '$.lineage') IS NOT 'object' \
                 OR json_type(payload_json, '$.lineage.parentThreadId') IS NOT 'text' \
                 OR (json_type(payload_json, '$.pinnedAt') = 'text' \
                     AND json_type(payload_json, '$.createdAt') = 'text' \
                     AND (julianday(json_extract(payload_json, '$.pinnedAt')) \
                        - julianday(json_extract(payload_json, '$.createdAt'))) * 86400.0 > 59.999)) \
             ORDER BY (json_extract(payload_json, '$.pinOrderKey') IS NULL) ASC, \
                    json_extract(payload_json, '$.pinOrderKey') ASC, \
                    json_extract(payload_json, '$.pinnedAt') ASC, thread_id ASC",
        )
        .map_err(map_sqlite)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, SqlValue>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, SqlValue>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, Option<String>>(6)?,
                row.get::<_, Option<String>>(7)?,
                row.get::<_, Option<String>>(8)?,
                row.get::<_, SqlValue>(9)?,
                row.get::<_, Option<String>>(10)?,
            ))
        })
        .map_err(map_sqlite)?;

    let mut pinned = Vec::new();
    let mut not_shown = 0usize;
    let mut spent = 0usize;
    let mut remote_rows = Vec::new();
    let mut remote_bytes = 0usize;
    for row in rows {
        let (
            id,
            title,
            pinned_at,
            pinned_type,
            pin_order_key,
            order_type,
            root_type,
            lineage_type,
            parent_type,
            created_at,
            created_type,
        ) = match row {
            Ok(values) => values,
            Err(rusqlite::Error::InvalidColumnType(..)) => return Err(shape()),
            Err(error) => return Err(map_sqlite(error)),
        };
        if root_type.as_deref() != Some("object")
            || !matches!(pinned_type.as_deref(), Some("text" | "integer" | "real"))
            || !matches!(order_type.as_deref(), Some("text" | "integer" | "real" | "null") | None)
        {
            return Err(shape());
        }
        validate_lineage(lineage_type.as_deref(), parent_type.as_deref())?;
        if is_child(lineage_type.as_deref(), parent_type.as_deref()) {
            let pinned_text = match (&pinned_at, pinned_type.as_deref()) {
                (SqlValue::Text(text), Some("text")) => Some(text.as_str()),
                _ => None,
            };
            let created_text = match (&created_at, created_type.as_deref()) {
                (SqlValue::Text(text), Some("text")) => Some(text.as_str()),
                _ => None,
            };
            if !explicit_child_pin(pinned_text, created_text) {
                continue;
            }
        }
        if remote {
            let created_json = match created_at.clone() {
                SqlValue::Null | SqlValue::Blob(_) => Json::Null,
                other => scalar(other).unwrap_or(Json::Null),
            };
            let row = serde_json::json!({
                "thread_id": id, "title": title,
                "pinnedAt": scalar(pinned_at.clone())?, "pinnedType": pinned_type,
                "pinOrderKey": if matches!(pin_order_key, SqlValue::Null) { Json::Null } else { scalar(pin_order_key.clone())? },
                "orderType": order_type, "rootType": root_type,
                "lineageType": lineage_type, "parentType": parent_type,
                "createdAt": created_json, "createdType": created_type,
            });
            remote_bytes += serde_json::to_vec(&row).map_err(|_| shape())?.len();
            if remote_rows.len() >= MAX_PINNED_ROWS || remote_bytes > MAX_PIN_BYTES {
                return Err(limit());
            }
            remote_rows.push(row);
        }
        let pinned_at = scalar(pinned_at)?;
        let pin_order_key = match order_type.as_deref() {
            None | Some("null") => {
                if matches!(pin_order_key, SqlValue::Null) {
                    Json::Null
                } else {
                    return Err(shape());
                }
            }
            Some("text") | Some("integer") | Some("real") => scalar(pin_order_key)?,
            Some(_) => return Err(shape()),
        };
        if pinned.len() >= MAX_PINNED_ROWS {
            not_shown += 1;
            continue;
        }
        spent += id.len()
            + title.len()
            + serde_json::to_string(&pinned_at).map(|text| text.len()).unwrap_or(0)
            + serde_json::to_string(&pin_order_key)
                .map(|text| text.len())
                .unwrap_or(0);
        if spent > MAX_PIN_BYTES {
            return Err(limit());
        }
        pinned.push(PinnedThread {
            id,
            title,
            pinned_at,
            pin_order_key,
        });
    }
    Ok((pinned, remote_rows, not_shown))
}

const REMOTE_KEYS: [&str; 11] = [
    "thread_id",
    "title",
    "pinnedAt",
    "pinnedType",
    "pinOrderKey",
    "orderType",
    "rootType",
    "lineageType",
    "parentType",
    "createdAt",
    "createdType",
];

fn remote_scalar(row: &serde_json::Map<String, Json>, value_key: &str, type_key: &str) -> Result<Json> {
    let declared = match row.get(type_key) {
        Some(Json::String(name)) => name.as_str(),
        _ => return Err(shape()),
    };
    let value = row.get(value_key).ok_or_else(shape)?;
    match (value, declared) {
        (Json::String(_), "text") => Ok(value.clone()),
        (number @ Json::Number(_), "integer") if number.as_u64().is_some() || number.as_i64().is_some() => {
            Ok(value.clone())
        }
        (number @ Json::Number(_), "real") if number.as_f64().is_some_and(|fraction| fraction.is_finite()) => {
            Ok(value.clone())
        }
        _ => Err(shape()),
    }
}

fn remote_type_name(value: &Json) -> Result<Option<&str>> {
    match value {
        Json::Null => Ok(None),
        Json::String(name) => Ok(Some(name.as_str())),
        _ => Err(shape()),
    }
}

fn remote_text<'a>(row: &'a serde_json::Map<String, Json>, value_key: &str, type_key: &str) -> Option<&'a str> {
    match (row.get(value_key), row.get(type_key)) {
        (Some(Json::String(value)), Some(Json::String(declared))) if declared == "text" => Some(value.as_str()),
        _ => None,
    }
}

pub fn parse_remote_pins(machine: &str, text: &str) -> Result<PinsRead> {
    if !crate::computers::known_machine(machine, true) {
        return Err(Error::new("invalid", "unknown machine for remote pins"));
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(PinsRead {
            pinned: Vec::new(),
            not_shown: 0,
        });
    }
    let rows: Vec<Json> = serde_json::from_str(trimmed).map_err(|_| shape())?;
    let mut pinned = Vec::new();
    let mut not_shown = 0usize;
    for row in rows {
        let Json::Object(row) = row else {
            return Err(shape());
        };
        if row.len() != REMOTE_KEYS.len() || REMOTE_KEYS.iter().any(|key| !row.contains_key(*key)) {
            return Err(shape());
        }
        let root_type = match row.get("rootType") {
            Some(Json::String(name)) => name.as_str(),
            _ => return Err(shape()),
        };
        if root_type != "object" {
            return Err(shape());
        }
        let lineage_type = remote_type_name(row.get("lineageType").ok_or_else(shape)?)?;
        let parent_type = remote_type_name(row.get("parentType").ok_or_else(shape)?)?;
        validate_lineage(lineage_type, parent_type)?;
        if is_child(lineage_type, parent_type)
            && !explicit_child_pin(
                remote_text(&row, "pinnedAt", "pinnedType"),
                remote_text(&row, "createdAt", "createdType"),
            )
        {
            continue;
        }
        let (Some(Json::String(id)), Some(Json::String(title))) = (row.get("thread_id"), row.get("title")) else {
            return Err(shape());
        };
        if id.is_empty() || title.is_empty() {
            return Err(shape());
        }
        let pin_order_key = match row.get("orderType") {
            Some(Json::Null) => match row.get("pinOrderKey") {
                Some(Json::Null) => Json::Null,
                _ => return Err(shape()),
            },
            Some(Json::String(name)) if name == "null" => match row.get("pinOrderKey") {
                Some(Json::Null) => Json::Null,
                _ => return Err(shape()),
            },
            _ => remote_scalar(&row, "pinOrderKey", "orderType")?,
        };
        let thread = PinnedThread {
            id: id.clone(),
            title: title.clone(),
            pinned_at: remote_scalar(&row, "pinnedAt", "pinnedType")?,
            pin_order_key,
        };
        if pinned.len() >= MAX_PINNED_ROWS {
            not_shown += 1;
        } else {
            pinned.push(thread);
        }
    }
    Ok(PinsRead { pinned, not_shown })
}

fn order_key_cmp(a: &Json, b: &Json) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let rank = |value: &Json| match value {
        Json::Number(_) => 0,
        Json::String(_) => 1,
        Json::Null => 2,
        _ => 3,
    };
    match (a, b) {
        (Json::Null, Json::Null) => Ordering::Equal,
        (Json::Null, _) => Ordering::Greater,
        (_, Json::Null) => Ordering::Less,
        (Json::Number(left), Json::Number(right)) => {
            left.as_f64().partial_cmp(&right.as_f64()).unwrap_or(Ordering::Equal)
        }
        (Json::String(left), Json::String(right)) => left.cmp(right),
        (Json::Number(_), Json::String(_)) => Ordering::Less,
        (Json::String(_), Json::Number(_)) => Ordering::Greater,
        _ => rank(a).cmp(&rank(b)),
    }
}

pub fn merge_pins(machines: &[MachinePins]) -> Vec<MergedPin> {
    let mut all: Vec<MergedPin> = machines
        .iter()
        .flat_map(|machine| {
            machine.pinned.iter().map(|pin| MergedPin {
                machine: machine.name.clone(),
                id: pin.id.clone(),
                title: pin.title.clone(),
                pinned_at: pin.pinned_at.clone(),
                pin_order_key: pin.pin_order_key.clone(),
            })
        })
        .collect();
    all.sort_by(|a, b| {
        order_key_cmp(&a.pin_order_key, &b.pin_order_key)
            .then_with(|| order_key_cmp(&a.pinned_at, &b.pinned_at))
            .then_with(|| a.machine.cmp(&b.machine))
            .then_with(|| a.id.cmp(&b.id))
    });
    let mut seen = HashSet::new();
    all.retain(|pin| seen.insert(pin.id.clone()));
    all
}

#[derive(Debug, Clone)]
pub struct MachinePins {
    pub name: String,
    pub pinned: Vec<PinnedThread>,
}
