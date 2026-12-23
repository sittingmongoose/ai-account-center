use crate::antigravity_runtime::{RegistryRead, RegistryState, empty_inventory, read_registry};
use aac_files::read::Read;
use aac_status::read_context::Envelope;
use aac_views::decline::Decline;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadFailure {
    NotNow,
    Refused(Decline),
}

impl ReadFailure {
    pub(crate) fn decline(self) -> Decline {
        match self {
            Self::NotNow => Decline::Stale,
            Self::Refused(decline) => decline,
        }
    }
}

impl From<Decline> for ReadFailure {
    fn from(decline: Decline) -> Self {
        Self::Refused(decline)
    }
}

impl From<ReadFailure> for Decline {
    fn from(failure: ReadFailure) -> Self {
        failure.decline()
    }
}

pub(crate) fn desktop_profiles(root: &Path) -> Result<Value, ReadFailure> {
    let manifest = desktop_manifest(root)?;
    compose_manifest(manifest.as_deref()).ok_or(ReadFailure::Refused(Decline::Unsupported))
}

pub(crate) fn desktop_manifest(root: &Path) -> Result<Option<Vec<u8>>, ReadFailure> {
    let (file, policy) = crate::registered::file(root, "claude-desktop-profiles")
        .ok_or(ReadFailure::Refused(Decline::Unsupported))?;
    manifest_outcome(aac_files::read::read(&file, &policy))
}

fn manifest_outcome(outcome: Read) -> Result<Option<Vec<u8>>, ReadFailure> {
    match outcome {
        Read::Absent => Ok(None),
        Read::Bytes(bytes, _) => Ok(Some(bytes)),
        Read::Unproved | Read::Unreadable(_) | Read::ChainUnreadable(_) => Err(ReadFailure::NotNow),
        _ => Err(ReadFailure::Refused(Decline::Unsupported)),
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

pub(crate) fn antigravity_inventory(root: &Path) -> Result<Value, ReadFailure> {
    if !cfg!(target_os = "linux") {
        return Ok(empty_inventory());
    }
    inventory_outcome(read_registry(root), antigravity_host(root), now_ms())
}

fn inventory_outcome(
    outcome: RegistryRead<RegistryState>,
    host: Option<Arc<crate::antigravity_host::Host>>,
    now: i64,
) -> Result<Value, ReadFailure> {
    match outcome {
        RegistryRead::Absent => Ok(empty_inventory()),
        RegistryRead::Available(_) => host
            .ok_or(ReadFailure::NotNow)?
            .inventory(now)
            .ok_or(ReadFailure::NotNow),
        RegistryRead::Unreadable => Err(ReadFailure::NotNow),
    }
}

pub(crate) fn antigravity_quotas(
    root: &Path,
    refresh: bool,
    at: i64,
) -> Result<Value, ReadFailure> {
    if !cfg!(target_os = "linux") {
        return Ok(empty_quotas(at));
    }
    match read_registry(root) {
        RegistryRead::Absent => Ok(empty_quotas(at)),
        RegistryRead::Available(_) => {
            let quotas = antigravity_host(root)
                .ok_or(ReadFailure::NotNow)?
                .quotas(refresh, at);
            if quotas.is_null() {
                Err(ReadFailure::NotNow)
            } else {
                Ok(quotas)
            }
        }
        RegistryRead::Unreadable => Err(ReadFailure::NotNow),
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
        "/api/claude/desktop-profiles" if bytes.is_empty() => desktop_profiles(root).ok(),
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
        "/api/antigravity/profiles" if bytes.is_empty() => antigravity_inventory(root).ok(),
        "/api/antigravity/profiles" => aac_views::antigravity::inventory(envelope(bytes)?).ok(),
        "/api/antigravity/profiles/quotas" if bytes.is_empty() => {
            antigravity_quotas(root, false, now_ms()).ok()
        }
        "/api/antigravity/profiles/quotas" => aac_views::antigravity::quotas(envelope(bytes)?).ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn a_gated_unproved_manifest_read_is_not_now_and_a_broken_manifest_is_refused() {
        let gate = Arc::new(Barrier::new(2));
        let waiting = Arc::clone(&gate);
        let reader = std::thread::spawn(move || {
            waiting.wait();
            manifest_outcome(Read::Unproved)
        });
        gate.wait();
        assert_eq!(reader.join().expect("reader"), Err(ReadFailure::NotNow));
        let broken = tempfile::tempdir().expect("broken root");
        std::fs::write(
            broken.path().join("claude-desktop-profiles.json"),
            b"not json",
        )
        .expect("broken manifest");
        assert_eq!(
            desktop_profiles(broken.path()).err(),
            Some(ReadFailure::Refused(Decline::Unsupported))
        );
        let absent = tempfile::tempdir().expect("absent root");
        assert_eq!(
            desktop_profiles(absent.path()).expect("no app is empty"),
            json!({"profiles": []})
        );
    }

    #[test]
    fn a_gated_unreadable_registry_is_not_now_and_an_absent_one_is_empty() {
        let gate = Arc::new(Barrier::new(2));
        let waiting = Arc::clone(&gate);
        let reader = std::thread::spawn(move || {
            waiting.wait();
            inventory_outcome(RegistryRead::Unreadable, None, 0)
        });
        gate.wait();
        assert_eq!(reader.join().expect("reader"), Err(ReadFailure::NotNow));
        assert_eq!(
            inventory_outcome(RegistryRead::Absent, None, 0).expect("no app is empty"),
            empty_inventory()
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_unreadable_registry_file_is_not_now() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().expect("root");
        let directory = root.path().join("antigravity-profiles");
        std::fs::create_dir(&directory).expect("registry directory");
        let file = directory.join("registry-000000000001.json");
        std::fs::write(&file, b"not json").expect("broken registry");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))
            .expect("private mode");
        assert_eq!(
            antigravity_inventory(root.path()).err(),
            Some(ReadFailure::NotNow)
        );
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
