use super::lifecycle_trash::Trash;
use crate::{
    account_usage::sources,
    lifecycle_maintenance::{self, Step},
    lifecycle_queue::LifecycleQueues,
    public_auth::{now, storage},
};
use aac_files::{
    key_sweep, process, profile_staging,
    profile_writes::{
        AntigravityMaintenanceLease, antigravity_holder_record as holder_record, boot_id_shape,
        process_start_ticks as process_start, recorded_boot_id as boot_id,
    },
    registry::Owners,
};
use aac_transport::CancellationToken;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::task::JoinHandle;

struct Maintenance {
    root: PathBuf,
    owners: Owners,
    queues: LifecycleQueues,
    trash: Arc<Trash>,
}

pub(super) fn start(
    root: PathBuf,
    owners: Owners,
    trash: Arc<Trash>,
    cancel: CancellationToken,
) -> JoinHandle<()> {
    let owner = Arc::new(Maintenance {
        queues: LifecycleQueues::new(root.clone()),
        root,
        owners,
        trash,
    });
    tokio::spawn(async move {
        lifecycle_maintenance::run(
            move |step| {
                let owner = owner.clone();
                async move {
                    owner.step(step).await;
                    Ok::<_, ()>(())
                }
            },
            cancel.cancelled(),
        )
        .await;
    })
}

impl Maintenance {
    async fn step(&self, step: Step) {
        match step {
            Step::CodexStaging => {
                let root = self.root.clone();
                let _ = tokio::task::spawn_blocking(move || profile_staging::sweep(&root, clock()))
                    .await;
            }
            Step::OrphanKeys => self.sweep_keys().await,
            Step::AntigravityStaging => {
                let root = self.root.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let now = clock();
                    let _ = profile_staging::sweep_antigravity(&root, now);
                    let boot = boot_id();
                    profile_staging::sweep_antigravity_markers(&root, now, |bytes, mtime| {
                        holder_stale(bytes, mtime, now, boot.as_deref())
                    })
                })
                .await;
            }
            Step::AntigravityOrphans => {
                let root = self.root.clone();
                let _ = tokio::task::spawn_blocking(move || sweep_antigravity_orphans(&root)).await;
            }
            Step::ClaudeTrash => self.trash.sweep_due().await,
        }
    }

    async fn sweep_keys(&self) {
        for provider in aac_providers::dashboard_providers().filter(|provider| provider.key_store) {
            let provider = provider.id.as_str();
            let root = self.root.clone();
            let owners = self.owners.clone();
            let _ = self
                .queues
                .run(&format!("key:{provider}"), async move {
                    tokio::task::spawn_blocking(move || {
                        let Ok(sources::Sources::V2(entries)) = sources::read_registry(&root)
                        else {
                            return;
                        };
                        let named: Vec<String> = entries
                            .into_iter()
                            .filter_map(|entry| match entry.credential {
                                sources::Credential::AacKey { key_id }
                                    if entry.provider == provider =>
                                {
                                    Some(key_id)
                                }
                                _ => None,
                            })
                            .collect();
                        let _ = key_sweep::sweep_owned(&root, &owners, provider, &named, clock());
                    })
                    .await
                })
                .await;
        }
    }
}

fn clock() -> u64 {
    u64::try_from(now()).unwrap_or_default()
}

pub(super) fn antigravity_signin_running(root: &Path, profile: &str) -> bool {
    let file = root
        .join("antigravity-signin")
        .join(format!("{profile}.running"));
    let Ok(stat) = aac_files::read::stat(&file) else {
        return aac_files::read::entry_exists(&file).unwrap_or(true);
    };
    let mtime = stat.mtime_ms as u64;
    let now = clock();
    let stale = aac_files::read_bounded(&file, 512)
        .ok()
        .and_then(|bytes| holder_stale(&bytes, mtime, now, boot_id().as_deref()))
        .unwrap_or_else(|| now.saturating_sub(mtime) > 30 * 60_000);
    !stale
}

fn sweep_antigravity_orphans(root: &Path) -> Option<(usize, usize)> {
    let marker = holder_record()?;
    let lease = AntigravityMaintenanceLease::claim(root, marker.as_bytes()).ok()?;
    let state = crate::antigravity_runtime::read_state(root)?;
    let saved = state
        .profiles
        .into_iter()
        .map(|profile| profile.id)
        .collect::<Vec<_>>();
    lease.writer().antigravity_sweep(root, &saved).ok()
}

fn digits(value: &str) -> bool {
    (1..=20).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_digit())
}

fn optional(value: &Value, predicate: impl Fn(&str) -> bool) -> Option<Option<&str>> {
    if value.is_null() {
        return Some(None);
    }
    value.as_str().filter(|text| predicate(text)).map(Some)
}

pub(crate) fn holder_stale(bytes: &[u8], mtime: u64, now: u64, boot: Option<&str>) -> Option<bool> {
    holder_stale_after(bytes, mtime, now, boot, 30 * 60_000)
}

pub(crate) fn holder_stale_after(
    bytes: &[u8],
    mtime: u64,
    now: u64,
    boot: Option<&str>,
    silent_after_ms: u64,
) -> Option<bool> {
    let record: Value = serde_json::from_slice(bytes).ok()?;
    let pid = u32::try_from(record["pid"].as_u64()?).ok()?;
    if pid == 0 {
        return None;
    }
    let started = u64::try_from(storage::timestamp(record["startedAt"].as_str()?)?).ok()?;
    let start = optional(&record["processStart"], digits)?;
    let recorded_boot = optional(&record["bootId"], boot_id_shape)?;
    if recorded_boot
        .zip(boot)
        .is_some_and(|(recorded, current)| recorded != current)
        || process::is_dead(pid)
        || start
            .zip(process_start(pid))
            .is_some_and(|(recorded, current)| recorded != current)
    {
        return Some(true);
    }
    Some(now.saturating_sub(mtime.max(started)) > silent_after_ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn marker(pid: u32, process_start: Option<&str>) -> Vec<u8> {
        let started = "2026-12-26T00:00:00.000Z";
        let mut record = json!({"pid": pid, "startedAt": started});
        if let Some(start) = process_start {
            record["processStart"] = json!(start);
        }
        if let Some(boot) = boot_id() {
            record["bootId"] = json!(boot);
        }
        serde_json::to_vec(&record).expect("the marker")
    }

    #[test]
    fn a_marker_from_before_start_times_holds_the_account_for_half_an_hour_of_silence() {
        let pid = std::process::id();
        let mtime = 1_800_000_000_000_u64;
        let written = marker(pid, None);
        let boot = boot_id();
        let half = 30 * 60_000;
        assert_eq!(
            holder_stale_after(&written, mtime, mtime + 29 * 60_000, boot.as_deref(), half),
            Some(false),
            "a marker with no start time still holds the account while it is writing"
        );
        assert_eq!(
            holder_stale_after(&written, mtime, mtime + 31 * 60_000, boot.as_deref(), half),
            Some(true),
            "after half an hour of silence a marker with no start time holds nothing, so a new sign-in can start"
        );
        let named = marker(pid, process_start(pid).as_deref());
        assert_eq!(
            holder_stale_after(&named, mtime, mtime + 31 * 60_000, boot.as_deref(), half),
            Some(false),
            "a marker that names this program keeps holding the account however long it is quiet"
        );
    }
}
