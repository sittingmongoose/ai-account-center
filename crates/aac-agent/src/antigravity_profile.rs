//! The records of the saved Antigravity profiles, written the same way by the dashboard for its
//! own copy and by the agent for the copy a computer keeps.
use aac_core::sha256_hex;
use aac_files::{
    antigravity_store::CREDENTIAL_FORMAT, profile_writes::AntigravityMaintenanceLease,
};
use serde_json::{Value, json};
use std::path::Path;

/// The `credential` member of a profile record: which bytes are saved and whose they are.
pub fn credential_record(identity: &Value, bytes: &[u8], saved_at: &str) -> Value {
    json!({
        "fingerprint": sha256_hex(bytes),
        "format": CREDENTIAL_FORMAT,
        "identity": identity,
        "savedAt": saved_at,
    })
}

/// Puts `fresh` in the place of profile `id`, keeping the display name the owner gave it.
pub fn replace_profile_row(rows: &mut Vec<Value>, id: &str, mut fresh: Value) {
    let label = rows
        .iter()
        .find(|row| row["id"].as_str() == Some(id))
        .and_then(|row| row.get("label"))
        .filter(|label| label.is_string())
        .cloned();
    rows.retain(|row| row["id"].as_str() != Some(id));
    if let (Some(label), Some(entry)) = (label, fresh.as_object_mut()) {
        entry.insert("label".to_owned(), label);
    }
    rows.push(fresh);
}

/// The document as its next revision, with no open transaction.
pub fn next_generation(mut document: Value) -> Option<Value> {
    let generation = document["revision"].as_i64()?.checked_add(1)?;
    document["revision"] = json!(generation);
    document["transaction"] = Value::Null;
    Some(document)
}

/// Publishes `bytes` as the registry file of `document`'s revision.
pub fn write_generation(
    root: &Path,
    lease: &AntigravityMaintenanceLease,
    document: &Value,
    bytes: &[u8],
) -> Option<()> {
    let generation = document["revision"].as_i64()?;
    lease
        .writer()
        .antigravity_index(root, &format!("{generation:012}"), bytes)
        .ok()
}
