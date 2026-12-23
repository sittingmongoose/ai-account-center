use crate::antigravity_runtime::{RegistryRead, empty_inventory, read_registry};
use aac_files::read::Read;
use aac_status::read_context::Envelope;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

pub(crate) fn desktop_profiles(root: &Path) -> Option<Value> {
    compose_manifest(desktop_manifest(root)?.as_deref())
}

pub(crate) fn desktop_manifest(root: &Path) -> Option<Option<Vec<u8>>> {
    let (file, policy) = crate::registered::file(root, "claude-desktop-profiles")?;
    match aac_files::read::read(&file, &policy) {
        Read::Absent => Some(None),
        Read::Bytes(bytes, _) => Some(Some(bytes)),
        _ => None,
    }
}

pub(crate) fn compose_manifest(bytes: Option<&[u8]>) -> Option<Value> {
    match bytes {
        None => Some(json!({ "profiles": [] })),
        Some(bytes) => aac_views::claude_desktop::profiles(bytes).ok(),
    }
}

fn antigravity_host(root: &Path) -> Option<Arc<crate::antigravity_host::Host>> {
    crate::antigravity_host::Host::shared(root)
}

fn now_ms() -> i64 {
    aac_core::UtcMs::now()
        .ok()
        .and_then(|at| i64::try_from(at.get()).ok())
        .unwrap_or(0)
}

fn empty_quotas(at: i64) -> Value {
    crate::antigravity_quota::public_quotas(&[], at, at).unwrap_or(Value::Null)
}

pub(crate) fn antigravity_inventory(root: &Path) -> Option<Value> {
    if !cfg!(target_os = "linux") {
        return Some(empty_inventory());
    }
    match read_registry(root) {
        RegistryRead::Absent => Some(empty_inventory()),
        RegistryRead::Available(_) => antigravity_host(root)?.inventory(now_ms()),
        RegistryRead::Unreadable => None,
    }
}

pub(crate) fn antigravity_quotas(root: &Path, refresh: bool, at: i64) -> Option<Value> {
    if !cfg!(target_os = "linux") {
        return Some(empty_quotas(at));
    }
    match read_registry(root) {
        RegistryRead::Absent => Some(empty_quotas(at)),
        RegistryRead::Available(_) => {
            let quotas = antigravity_host(root)?.quotas(refresh, at);
            (!quotas.is_null()).then_some(quotas)
        }
        RegistryRead::Unreadable => None,
    }
}

fn envelope(bytes: &[u8]) -> Option<Envelope> {
    crate::json_object::from_slice(bytes, &["data", "presentation"]).ok()
}

pub(crate) fn answer(
    path: &str,
    root: &Path,
    bytes: &[u8],
    cache: Option<&crate::account_usage::AccountUsageCache>,
) -> Option<Value> {
    match path {
        "/api/claude/desktop-profiles" if bytes.is_empty() => desktop_profiles(root),
        "/api/claude/desktop-profiles/usage" => {
            let input: Value =
                crate::json_object::from_slice(bytes, &["platform", "fetchedAt", "profiles"])
                    .ok()?;
            aac_views::claude_desktop::usage(&input).ok()
        }
        "/api/codex/profiles" => {
            let input: Value = crate::json_object::from_slice(
                bytes,
                &["instancesDir", "env", "registry", "profiles", "activated"],
            )
            .ok()?;
            aac_views::codex_profiles::summary(&input).ok()
        }
        "/api/codex/profiles/quotas" if bytes.is_empty() => {
            let at = now_ms();
            let rows = crate::codex_quotas::rows_from_cache(cache?, at);
            crate::codex_quotas::answer(root, rows, at)
        }
        "/api/codex/profiles/quotas" => aac_views::codex_profiles::quotas(envelope(bytes)?).ok(),
        "/api/antigravity/profiles" if bytes.is_empty() => antigravity_inventory(root),
        "/api/antigravity/profiles" => aac_views::antigravity::inventory(envelope(bytes)?).ok(),
        "/api/antigravity/profiles/quotas" if bytes.is_empty() => {
            antigravity_quotas(root, false, now_ms())
        }
        "/api/antigravity/profiles/quotas" => aac_views::antigravity::quotas(envelope(bytes)?).ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_adopted_generation_answers_codex_profile_quotas() {
        let directory = tempfile::tempdir().expect("temporary registry");
        std::fs::write(
            directory.path().join("codex-profiles.yaml"),
            "version: '1.0'\ndefault: work\nprofiles:\n  work:\n    type: codex\n    created: '2026-10-01T00:00:00Z'\n    last_used: null\n",
        )
        .expect("write the registry");
        use base64::Engine as _;
        let encode = |value: serde_json::Value| {
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value.to_string())
        };
        let token = format!(
            "{}.{}.{}",
            encode(json!({"alg": "none", "typ": "JWT"})),
            encode(json!({"email": "work@example.com"})),
            encode(json!("signature"))
        );
        let instance = directory.path().join("codex-instances/work");
        std::fs::create_dir_all(&instance).expect("instance folder");
        std::fs::write(
            instance.join("auth.json"),
            json!({"tokens": {"id_token": token, "account_id": null}}).to_string(),
        )
        .expect("saved login");
        let iso = "2026-01-01T00:00:00.000Z";
        let cache = crate::account_usage::AccountUsageCache::default();
        cache
            .publish(
                crate::account_usage::Desktop::Mac,
                false,
                1,
                json!({
                    "schemaVersion": 1,
                    "updatedAt": iso,
                    "accounts": [{
                        "id": "codex:work",
                        "capabilities": {"codexProfile": "work"},
                        "status": "ok",
                        "fetchedAt": iso,
                        "sampledAt": iso,
                        "windows": [{
                            "key": "five_hour",
                            "label": "5-hour limit",
                            "usedPercent": 24.0,
                            "resetAt": iso
                        }]
                    }]
                }),
                json!({"order": {}, "epochs": {iso: 1_767_225_600_000_i64}}),
                crate::account_usage::Showing::Live,
            )
            .expect("publish the generation");
        let answer = answer(
            "/api/codex/profiles/quotas",
            directory.path(),
            b"",
            Some(&cache),
        )
        .expect("the adopted generation answers");
        assert_eq!(answer["profiles"][0]["profileName"], "work");
        assert_eq!(answer["profiles"][0]["status"], "available");
        assert_eq!(answer["profiles"][0]["windows"][0]["key"], "five_hour");
        assert_eq!(answer["profiles"][0]["windows"][0]["usedPercent"], 24.0);
    }
}
