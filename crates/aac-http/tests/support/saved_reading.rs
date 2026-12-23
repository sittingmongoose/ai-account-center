//! An account whose last reading is on disk before a dashboard starts.
//!
//! A start shows it as cached until the first collection has ended, and as ok from then on,
//! so its row also tells which of the two a fixture's answer shows.

use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, path::Path};

fn private(path: &Path, value: &Value) -> std::io::Result<()> {
    fs::write(path, value.to_string())?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

/// The registered account the reading belongs to.
pub fn source() -> Value {
    json!({
        "id":"zai:usage","provider":"zai","platform":"ubuntu","label":"Measured fixture",
        "credential":{"kind":"discover"},
    })
}

/// Save a reading of 25% taken at `sampled_at` under the canonical `root`.
pub fn save(root: &Path, sampled_at: &str, now: i64) -> std::io::Result<()> {
    let binding = json!(["zai:usage", "zai", "ubuntu", null, source()["credential"]]).to_string();
    let key = aac_core::sha256_hex(aac_views::js_json::write(&json!([
        root, "zai", "zai:usage", binding,
        [{"host":"ubuntu","platform":"ubuntu","sshHost":null,"selector":"discover"}],
        null, null
    ])));
    let identity = json!({"kind":"zai-credential","key":"b".repeat(64)});
    let candidate = json!({
        "locator":"c".repeat(64),"revision":"d".repeat(64),"selectors":["discover"],
        "identity":identity,"email":null,"plan":"Fixture"
    });
    let reading = json!({
        "status":"ok","email":null,"plan":"Fixture","fetchedAt":sampled_at,"sampledAt":sampled_at,
        "windows":[{"key":"hourly","label":"Hourly","usedPercent":25,"remainingPercent":75}]
    });
    let folder = root.join("account-usage-failover");
    fs::create_dir(&folder)?;
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700))?;
    private(
        &folder.join(format!("{key}.json")),
        &json!({"version":1,"key":key,"identity":identity,"primary":candidate,
            "saved":{"candidate":candidate,"host":"nas1","fallback":true,"reading":reading},
            "nextAttempt":now + 600_000,"fresh":true,"freshUntil":now + 600_000,
            "primaryFailure":null,"primarySignIn":[],"observedPlan":null,"observedPlanAt":null,
            "observedPlanPeer":null
        }),
    )
}
