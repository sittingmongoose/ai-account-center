use crate::antigravity_runtime::{RegistryRead, empty_inventory, read_registry};
use crate::last_readable::{LastReadable, Listed};
use aac_files::read::Read;
use aac_status::read_context::Envelope;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

pub(crate) struct Manifest {
    pub(crate) bytes: Option<Vec<u8>>,
    pub(crate) composed: Value,
}

impl Manifest {
    fn compose(bytes: Option<Vec<u8>>) -> Option<Self> {
        let composed = match &bytes {
            None => json!({ "profiles": [] }),
            Some(bytes) => aac_views::claude_desktop::profiles(bytes).ok()?,
        };
        Some(Self { bytes, composed })
    }

    fn empty() -> Self {
        Self {
            bytes: None,
            composed: json!({ "profiles": [] }),
        }
    }
}

static MANIFESTS: LastReadable<Arc<Manifest>> = LastReadable::new();

fn read_manifest(root: &Path, last: Option<&Arc<Manifest>>) -> Result<Option<Arc<Manifest>>, ()> {
    let (file, policy) = crate::registered::file(root, "claude-desktop-profiles").ok_or(())?;
    let bytes = match aac_files::read::read(&file, &policy) {
        Read::Absent => return Ok(None),
        Read::Bytes(bytes, _) => Some(bytes),
        _ => return Err(()),
    };
    match last {
        Some(kept) if kept.bytes == bytes => Ok(Some(kept.clone())),
        _ => Manifest::compose(bytes).map(Arc::new).map(Some).ok_or(()),
    }
}

pub(crate) fn listed_manifest(root: &Path) -> Listed<Arc<Manifest>, ()> {
    MANIFESTS.listed(
        root,
        || Arc::new(Manifest::empty()),
        |last| read_manifest(root, last),
    )
}

pub(crate) fn claude_account_removed(root: &Path) {
    MANIFESTS.after_removal(
        root,
        || Arc::new(Manifest::empty()),
        |last| read_manifest(root, last),
    );
}

pub(crate) fn shown_manifest(root: &Path) -> Arc<Manifest> {
    listed_manifest(root)
        .known()
        .unwrap_or_else(|| Arc::new(Manifest::empty()))
}

pub(crate) fn desktop_profiles(root: &Path) -> Option<Value> {
    match read_manifest(root, None) {
        Ok(Some(manifest)) => Some(manifest.composed.clone()),
        Ok(None) => Some(Manifest::empty().composed),
        Err(()) => None,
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
        RegistryRead::Available(state) => antigravity_host(root)?.inventory(&state, now_ms()),
        RegistryRead::Unreadable => None,
    }
}

pub(crate) fn shown_antigravity_inventory(root: &Path) -> Value {
    if !cfg!(target_os = "linux") {
        return empty_inventory();
    }
    crate::antigravity_runtime::listed(root)
        .known()
        .and_then(|state| antigravity_host(root)?.inventory(&state, now_ms()))
        .unwrap_or_else(empty_inventory)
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

    const LIST: &[u8] = br#"{"version":1,"profiles":[{"id":"work","email":"work@example.test","mac":{"launcherName":"Claude","launcherPath":"/Applications/Claude.app"}}]}"#;

    #[test]
    fn a_damaged_claude_list_keeps_the_last_readable_one_and_a_strict_read_still_refuses() {
        let dir = tempfile::tempdir().expect("root");
        let file = dir.path().join("claude-desktop-profiles.json");
        assert_eq!(
            desktop_profiles(dir.path()).expect("no app is empty"),
            json!({"profiles": []})
        );
        std::fs::write(&file, b"half a file").expect("damaged list");
        assert!(matches!(listed_manifest(dir.path()), Listed::Unknown(())));
        assert_eq!(shown_manifest(dir.path()).composed, json!({"profiles": []}));
        std::fs::write(&file, LIST).expect("list");
        let Listed::Current(read) = listed_manifest(dir.path()) else {
            panic!("a readable list is current");
        };
        assert_eq!(read.composed["profiles"][0]["id"], "work");
        std::fs::write(&file, b"half a file").expect("damaged list");
        assert!(matches!(listed_manifest(dir.path()), Listed::Held(_, ())));
        assert_eq!(
            shown_manifest(dir.path()).composed["profiles"][0]["id"],
            "work"
        );
        assert_eq!(desktop_profiles(dir.path()), None);
        std::fs::remove_file(&file).expect("removed list");
        let gone = listed_manifest(dir.path());
        assert!(
            gone.problem("Claude").is_some(),
            "a list that was there and is gone is not silent"
        );
        assert_eq!(
            gone.known().expect("a kept list").composed["profiles"][0]["id"],
            "work"
        );
        claude_account_removed(dir.path());
        let Listed::Current(empty) = listed_manifest(dir.path()) else {
            panic!("a removed list is empty");
        };
        assert_eq!(empty.composed, json!({"profiles": []}));
    }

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
