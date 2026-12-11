use crate::registered::snapshot_settings as read_settings;
use aac_snapshot::client::{client_source_folder, computer_registry_file, sync_snapshot_client};
use aac_snapshot::publisher::{Deps, SnapshotPublisher};
use aac_snapshot::snapshot::{LongBurnEntry, LongBurnSpan, SampleEvent};
#[cfg(unix)]
use aac_views::decline::Decline;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
pub(crate) const USAGE_SAMPLE_CAP: usize = 40 * 1024 * 1024;

struct Facts {
    sign_in_rows: Vec<Value>,
    sign_in_failed: bool,
    renewal: Option<Value>,
}

enum RollupSource {
    Store(Arc<crate::store_host::StoreHost>),
    Pushed(Value, Value),
}

pub(crate) struct UsageSnapshot {
    publisher: Arc<SnapshotPublisher>,
    facts: Arc<Mutex<Option<Facts>>>,
    rollup_slot: Arc<Mutex<Option<RollupSource>>>,
    ccs_dir: PathBuf,
    store: OnceLock<Arc<crate::store_host::StoreHost>>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn hostname() -> String {
    aac_files::process::hostname().unwrap_or_else(|| "unknown".to_owned())
}

fn span(value: &Value) -> LongBurnSpan {
    LongBurnSpan {
        span_ms: value["spanMs"].as_i64().unwrap_or(0),
        consumed: value["consumed"].as_f64(),
        rate: value["rate"].as_f64(),
        coverage: value["coverage"].as_f64().unwrap_or(0.0),
        state: value["state"].as_str().unwrap_or("unknown").to_owned(),
    }
}

impl UsageSnapshot {
    pub(crate) fn new(ccs_dir: PathBuf, store: Option<Arc<crate::store_host::StoreHost>>) -> Self {
        let boot_root = ccs_dir.clone();
        let facts: Arc<Mutex<Option<Facts>>> = Arc::new(Mutex::new(None));
        let settings_root = ccs_dir.clone();
        let refresh_root = ccs_dir.clone();
        let login_root = ccs_dir.clone();
        let client_root = crate::agent_transport::package_root().unwrap_or_else(|| ccs_dir.clone());
        let sign_in_facts = Arc::clone(&facts);
        let renewal_facts = Arc::clone(&facts);
        let rollup_slot: Arc<Mutex<Option<RollupSource>>> = Arc::new(Mutex::new(None));
        let rollup_source = Arc::clone(&rollup_slot);
        let deps = Deps {
            settings: Arc::new(move || read_settings(&settings_root)),
            write: Arc::new(|directory, name, body| {
                aac_files::share::write_atomically(Path::new(directory), name, body, 0o644)
            }),
            is_directory: Arc::new(|directory| {
                std::fs::metadata(directory).map(|meta| meta.is_dir())
            }),
            refresh_seconds: Arc::new(move || read_refresh_seconds(&refresh_root)),
            sync_client: Arc::new(move |directory| {
                sync_snapshot_client(
                    Path::new(directory),
                    &client_source_folder(&client_root),
                    &computer_registry_file(&client_root),
                )
            }),
            sign_in: Arc::new(move || {
                let guard = sign_in_facts.lock().unwrap_or_else(|e| e.into_inner());
                match guard.as_ref() {
                    Some(facts) if facts.sign_in_failed => Err(()),
                    Some(facts) => Ok(facts.sign_in_rows.clone()),
                    None => Ok(Vec::new()),
                }
            }),
            sign_in_renewal: Arc::new(move || {
                let guard = renewal_facts.lock().unwrap_or_else(|e| e.into_inner());
                guard.as_ref().and_then(|facts| facts.renewal.clone())
            }),
            login_attention: Arc::new(move |at| {
                let attention = crate::public_auth::native_owners::login_attention(&login_root, at);
                (!attention.is_empty()).then(|| json!(attention))
            }),
            rollup_write: Arc::new(move |event, directory, write| {
                let source = rollup_source
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take();
                match source {
                    Some(RollupSource::Store(host)) => {
                        let Some(engine) = host.analytics_engine() else {
                            return Ok(());
                        };
                        let projected = aac_snapshot::project_agent_usage(
                            &event.accounts,
                            event.sampled_at,
                            None,
                            true,
                        );
                        aac_snapshot::exports::write_rollup_exports(
                            &engine,
                            &event.accounts,
                            &projected,
                            event.sampled_at,
                            |resolution, body| {
                                let name = if resolution == "hour" {
                                    aac_snapshot::SNAPSHOT_HISTORY_HOURLY
                                } else {
                                    aac_snapshot::SNAPSHOT_HISTORY_DAILY
                                };
                                write(directory, name, &format!("{body}\n")).map_err(|_| ())
                            },
                        )
                        .map_err(|_| ())
                    }
                    Some(RollupSource::Pushed(hourly, daily)) => {
                        write(
                            directory,
                            aac_snapshot::SNAPSHOT_HISTORY_HOURLY,
                            &format!("{}\n", aac_snapshot::js::stringify(&hourly)),
                        )
                        .map_err(|_| ())?;
                        write(
                            directory,
                            aac_snapshot::SNAPSHOT_HISTORY_DAILY,
                            &format!("{}\n", aac_snapshot::js::stringify(&daily)),
                        )
                        .map_err(|_| ())
                    }
                    None => Ok(()),
                }
            }),
            now_ms: Arc::new(now_ms),
            hostname: Arc::new(hostname),
            log: Arc::new(|event, directory| {
                let message = if event == "agent_usage_snapshot.write_stalled" {
                    "An agent usage snapshot write has not finished; later samples wait for it"
                } else {
                    "The agent usage snapshot could not be written"
                };
                tracing::warn!(target: "aac_http", event, directory, "{message}");
            }),
        };
        Self {
            publisher: Arc::new(SnapshotPublisher::new(deps)),
            facts,
            rollup_slot,
            ccs_dir: boot_root,
            store: store.map(OnceLock::from).unwrap_or_default(),
        }
    }

    #[cfg(windows)]
    pub(crate) fn attach_store(&self, store: Arc<crate::store_host::StoreHost>) {
        let _ = self.store.set(store);
    }

    #[cfg(unix)]
    pub(crate) fn accept(&self, bytes: axum::body::Bytes) -> Result<Value, Decline> {
        self.queue(move || serde_json::from_slice::<Value>(&bytes).map_err(|_| ()));
        Ok(json!({ "accepted": true }))
    }

    pub(crate) fn accept_native(&self, payload: Value) {
        self.queue(move || Ok(payload));
    }

    fn queue(&self, payload: impl FnOnce() -> Result<Value, ()> + Send + 'static) {
        let publisher = Arc::clone(&self.publisher);
        let facts_slot = Arc::clone(&self.facts);
        let rollup_slot = Arc::clone(&self.rollup_slot);
        let store = self.store.get().cloned();
        let boot_root = self.ccs_dir.clone();
        tokio::task::spawn_blocking(move || {
            let Ok(payload) = payload() else {
                tracing::warn!(target: "aac_http", event = "agent_usage_snapshot.sample_unparsable", "A pushed usage sample could not be parsed");
                return;
            };
            let Some(event) = parse_event(&payload["event"]) else {
                tracing::warn!(target: "aac_http", event = "agent_usage_snapshot.sample_shape", "A pushed usage sample was not the expected shape");
                return;
            };
            let sign_in_since = payload["signIn"]["since"].as_i64();
            let mut event = event;
            let native = payload["event"]["history"].is_null() && payload["rollups"].is_null();
            let active = native && sample_active(&boot_root, event.accounts.len());
            if active {
                enrich(store.as_deref(), &mut event);
            }
            let facts = Facts {
                sign_in_rows: payload["signIn"]["rows"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default(),
                sign_in_failed: payload["signIn"]["failed"].as_bool().unwrap_or(false),
                renewal: if payload["signInRenewal"].is_null() {
                    None
                } else {
                    Some(payload["signInRenewal"].clone())
                },
            };
            let rollup_source = if active {
                store
                    .as_ref()
                    .map(|host| RollupSource::Store(Arc::clone(host)))
            } else {
                match parse_rollups(&payload["rollups"]) {
                    Ok(Some((hourly, daily))) => Some(RollupSource::Pushed(hourly, daily)),
                    Ok(None) => None,
                    Err(()) => {
                        publisher.note(&event);
                        return;
                    }
                }
            };
            publisher.note(&event);
            if let Some(mut inner) = publisher.try_begin() {
                *facts_slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(facts);
                *rollup_slot.lock().unwrap_or_else(|e| e.into_inner()) = rollup_source;
                publisher.pass_since(&mut inner, &event, sign_in_since);
                *facts_slot.lock().unwrap_or_else(|e| e.into_inner()) = None;
                *rollup_slot.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
        });
    }
}

fn parse_event(value: &Value) -> Option<SampleEvent> {
    let accounts = value["accounts"].as_array()?.clone();
    let sampled_at = value["sampledAt"].as_i64()?;
    let history = if value["history"].is_null() {
        None
    } else {
        Some(aac_snapshot::history::QuotaHistory::from_value(
            &value["history"],
        ))
    };
    let long_burn = value["longBurn"].as_array().map(|entries| {
        entries
            .iter()
            .filter_map(|entry| {
                let key = entry[0].as_str()?.to_owned();
                let burns = &entry[1];
                Some((
                    key,
                    LongBurnEntry {
                        last7_days: span(&burns["last7Days"]),
                        last30_days: span(&burns["last30Days"]),
                    },
                ))
            })
            .collect::<HashMap<String, LongBurnEntry>>()
    });
    Some(SampleEvent {
        accounts,
        history,
        sampled_at,
        long_burn,
    })
}

fn parse_rollups(value: &Value) -> Result<Option<(Value, Value)>, ()> {
    if value.is_null() {
        return Ok(None);
    }
    if value["failed"].as_bool() == Some(true) {
        return Err(());
    }
    let filtered = |mut rollup: Value| {
        if let Some(series) = rollup.get_mut("series").and_then(Value::as_array_mut) {
            series.retain(|entry| entry["window"] != aac_store::usage::API_CREDITS_KEY);
        }
        rollup
    };
    Ok(Some((
        filtered(value["hourly"].clone()),
        filtered(value["daily"].clone()),
    )))
}

pub(crate) fn sample_active(root: &Path, accounts: usize) -> bool {
    accounts > 0 && read_settings(root).is_some()
}

const SNAPSHOT_HISTORY_MS: i64 = 7 * 86_400_000;

fn enrich(store: Option<&crate::store_host::StoreHost>, event: &mut SampleEvent) {
    let Some(engine) = store.and_then(|host| host.analytics_engine()) else {
        return;
    };
    if event.history.is_none() {
        let query = aac_store::usage::HistoryQuery {
            from_ms: event.sampled_at.saturating_sub(SNAPSHOT_HISTORY_MS).max(0) as u64,
            to_ms: event.sampled_at.max(0) as u64,
            now_ms: event.sampled_at.max(0) as u64,
            thinning: aac_store::usage::Thinning::History,
            identities: None,
        };
        if let Ok(history) = aac_snapshot::history::QuotaHistory::from_store(&engine, &query) {
            event.history = Some(history);
        }
    }
    if event.long_burn.is_none()
        && let Ok(burns) =
            aac_snapshot::exports::long_burn_for(&engine, &event.accounts, event.sampled_at)
    {
        event.long_burn = Some(burns);
    }
}

fn read_refresh_seconds(root: &Path) -> f64 {
    crate::public_auth::native_settings::refresh_interval_seconds(root) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_credits_are_removed_from_pushed_history_rollups() {
        let rollup = json!({"series": [{"window": "api_credits"}, {"window": "balance"}]});
        let (hourly, daily) = parse_rollups(&json!({"hourly": rollup, "daily": rollup}))
            .expect("valid")
            .expect("rollups");
        for export in [hourly, daily] {
            assert_eq!(export["series"], json!([{"window": "balance"}]));
        }
    }
}
