use crate::activity;
use crate::contract::Report;
use crate::engine::{self, Config, Engine};
use crate::error::Result;
use crate::fail;
use crate::{capture, fsx, runs, usage};
use serde::Deserialize;
use serde_json::{Value as Json, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

const META_VALUE_MAX: usize = 16 * 1024;
const META_KEY_MAX: usize = 128;

#[derive(Default)]
pub struct Slot {
    engine: Mutex<Option<Arc<Engine>>>,
    opener: Mutex<()>,
    retired: AtomicBool,
}

impl Slot {
    pub fn new(engine: Option<Arc<Engine>>) -> Self {
        Self {
            engine: Mutex::new(engine),
            ..Self::default()
        }
    }

    fn held(&self) -> MutexGuard<'_, Option<Arc<Engine>>> {
        self.engine.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn one_opener(&self) -> MutexGuard<'_, ()> {
        self.opener.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn engine(&self) -> Option<Arc<Engine>> {
        self.held().clone()
    }

    pub fn take(&self) -> Option<Arc<Engine>> {
        self.held().take()
    }

    pub fn take_once_opened(&self) -> Option<Arc<Engine>> {
        let _opener = self.one_opener();
        self.take()
    }

    pub fn retire(&self) {
        self.retired.store(true, Ordering::Release);
    }

    fn admit_opener(&self) -> Result<()> {
        if self.retired.load(Ordering::Acquire) {
            fail!("closed", "the store is closing for good");
        }
        Ok(())
    }

    fn keep(&self, engine: Arc<Engine>) -> Result<Arc<Engine>> {
        let mut held = self.held();
        if let Err(closed) = self.admit_opener() {
            drop(held);
            engine.close()?;
            return Err(closed);
        }
        *held = Some(Arc::clone(&engine));
        Ok(engine)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenArgs {
    dir: String,
    cache_bytes: Option<usize>,
    retention_days: Option<u64>,
    activity_retention_days: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MaintainArgs {
    now_ms: Option<u64>,
    verify: Option<bool>,
    compact: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackupArgs {
    roots: Vec<String>,
    with_redb: bool,
    keep_daily: Option<usize>,
    keep_with_redb: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AcceptLossArgs {
    file: String,
    #[serde(default)]
    note: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BurnArgs {
    series: Vec<usage::SeriesRef>,
    spans_ms: Vec<u64>,
    now_ms: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PeriodArgs {
    series: Vec<usage::SeriesRef>,
    from_ms: u64,
    to_ms: u64,
}

fn parse<T: serde::de::DeserializeOwned>(args: &str) -> Result<T> {
    serde_json::from_str(args).map_err(|e| crate::error::Error::new("invalid", e.to_string()))
}

pub fn open_engine(dir: &str, cache_bytes: Option<usize>, retention_days: Option<u64>) -> Result<Engine> {
    open_engine_with(dir, cache_bytes, retention_days, None)
}

pub fn open_engine_with(
    dir: &str,
    cache_bytes: Option<usize>,
    retention_days: Option<u64>,
    activity_retention_days: Option<u64>,
) -> Result<Engine> {
    let mut config = Config::default();
    if let Some(bytes) = cache_bytes {
        config.cache_bytes = bytes.clamp(2 << 20, 256 << 20);
    }
    if let Some(days) = retention_days {
        config.retention_days = if days == 0 { 0 } else { days.clamp(7, 3650) };
    }
    config.activity_retention_days = activity_retention_days.map(|d| d.clamp(90, 36_500));
    Engine::open(
        &PathBuf::from(dir),
        config,
        vec![
            Box::new(usage::UsageProjector),
            Box::new(capture::CaptureProjector),
            Box::new(activity::ActivityProjector),
            Box::new(runs::RunsProjector),
            Box::new(crate::logins::LoginProjector),
        ],
    )
}

pub fn open_slot(slot: &Slot, args: &str) -> Result<Arc<Engine>> {
    let a: OpenArgs = parse(args)?;
    let _opener = slot.one_opener();
    slot.admit_opener()?;
    if let Some(engine) = slot.engine() {
        fsx::real_dir_exists(Path::new(&a.dir))?;
        if !fsx::same_dir(&engine.dir, Path::new(&a.dir)) {
            fail!("already_open", "another store is already open");
        }
        return Ok(engine);
    }
    slot.keep(Arc::new(open_engine_with(
        &a.dir,
        a.cache_bytes,
        a.retention_days,
        a.activity_retention_days,
    )?))
}

pub fn dispatch(slot: &Slot, method: &str, args: &str) -> Result<String> {
    let answer = match method {
        "open" => open_slot(slot, args)?.status()?,
        "close" => {
            if let Some(engine) = slot.take_once_opened() {
                engine.close()?;
            }
            json!({ "closed": true })
        }
        "restore" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct RestoreArgs {
                dir: String,
                backup_dir: String,
            }
            let a: RestoreArgs = parse(args)?;
            let _opener = slot.one_opener();
            slot.admit_opener()?;
            if slot.engine().is_some() {
                fail!("already_open", "close the store before a restore");
            }
            engine::restore(&PathBuf::from(a.dir), &PathBuf::from(a.backup_dir))?
        }
        _ => match slot.engine() {
            Some(engine) => call(&engine, method, args)?,
            None => fail!("closed", "the store is not open"),
        },
    };
    Ok(answer.to_string())
}

pub fn call(engine: &Engine, method: &str, args: &str) -> Result<Json> {
    Ok(match method {
        "status" => {
            let mut status = engine.status()?;
            status["capture"] = capture::health(engine)?;
            let bytes = status["redbBytes"].as_u64().unwrap_or(0);
            status["storageHealth"] = json!({
                "rawPolicy": if engine.config.retention_days == 0 { "forever" } else { "explicit_retention" },
                "hotBytes": bytes, "hotBudgetBytes": 2u64 << 30,
                "budgetWarning": bytes >= (2u64 << 30) * 4 / 5,
                "budgetExceeded": bytes >= 2u64 << 30,
                "automaticDeletion": false,
                "projectedYearBytes": null,
                "quotaTemporaries": crate::storage_health::quota_temporaries(&engine.dir),
            });
            for (key, field) in [
                (crate::sampler::REJECTIONS, "quotaBackfillRejections"),
                ("analytics_migration_failures", "analyticsMigrationFailures"),
            ] {
                if let Some(values) = engine.get_meta(key)?
                    && let Ok(Json::Object(values)) = serde_json::from_str(&values)
                    && !values.is_empty()
                {
                    status["storageHealth"][field] = Json::Object(values);
                }
            }
            status
        }
        "captureReports" => {
            if args.len() > 8 * 1024 * 1024 {
                fail!("invalid", "capture batch too large");
            }
            #[derive(Deserialize)]
            struct CaptureArgs {
                reports: Vec<capture::Report>,
            }
            capture::record(engine, parse::<CaptureArgs>(args)?.reports)?
        }
        "captureHistory" => capture::history(engine, parse(args)?)?,
        "counts" => usage::counts(engine)?,
        "record" => {
            #[derive(Deserialize)]
            struct RecordArgs {
                observations: Vec<Json>,
            }
            let a: RecordArgs = parse(args)?;
            let mut valid = Vec::with_capacity(a.observations.len());
            let mut rejected = 0;
            for o in a.observations {
                match serde_json::from_value::<usage::Sampled>(o) {
                    Ok(s) => valid.push(s),
                    Err(_) => rejected += 1,
                }
            }
            let mut result = serde_json::to_value(usage::record(engine, valid)?)?;
            result["rejected"] = json!(result["rejected"].as_u64().unwrap_or(0) + rejected);
            result
        }
        "historyRecords" => usage::history_records(engine, &parse(args)?)?,
        "activityIngest" => {
            #[derive(Deserialize)]
            struct IngestArgs {
                reports: Vec<Json>,
            }
            let a: IngestArgs = parse(args)?;
            let mut reports = Vec::with_capacity(a.reports.len());
            let mut unparsed = Vec::new();
            for (index, value) in a.reports.into_iter().enumerate() {
                match serde_json::from_value::<Report>(value) {
                    Ok(r) => reports.push((index, r)),
                    Err(e) => unparsed.push(json!({ "index": index, "code": "invalid", "message": e.to_string() })),
                }
            }
            let list: Vec<Report> = reports.iter().map(|(_, r)| r.clone()).collect();
            let mut result = serde_json::to_value(activity::ingest(engine, &list)?)?;
            if let Some(refused) = result["refused"].as_array_mut() {
                for r in refused.iter_mut() {
                    if let Some(i) = r["index"].as_u64() {
                        r["index"] = json!(reports[i as usize].0);
                    }
                }
                refused.extend(unparsed);
            }
            result
        }
        "activityRange" => activity::range(engine, &parse(args)?)?,
        "activityMessages" => activity::messages(engine, &parse(args)?)?,
        "activityImportCodexV1" => {
            #[derive(Deserialize)]
            struct ImportArgs {
                path: String,
                computer: String,
            }
            let a: ImportArgs = parse(args)?;
            crate::legacy::import_codex_v1(engine, std::path::Path::new(&a.path), &a.computer)?
        }
        "activitySources" => activity::sources(engine, &parse(args)?)?,
        "activityOldest" => activity::oldest(engine)?,
        "activityModels" => activity::models(engine)?,
        "activityCounts" => activity::counts(engine)?,
        "activityBackfill" => {
            #[derive(Deserialize)]
            struct BackfillArgs {
                computer: String,
                tool: String,
                #[serde(flatten)]
                row: activity::BackfillRow,
            }
            let a: BackfillArgs = parse(args)?;
            activity::backfill_mark(engine, &a.computer, &a.tool, a.row)?;
            json!({ "ok": true })
        }
        "oldest" => usage::oldest(engine)?,
        "burnLong" => {
            let a: BurnArgs = parse(args)?;
            usage::burn_long(engine, &a.series, &a.spans_ms, a.now_ms)?
        }
        "periods" => {
            let a: PeriodArgs = parse(args)?;
            usage::periods(engine, &a.series, a.from_ms, a.to_ms)?
        }
        "seriesPoints" => usage::series_points(engine, &parse(args)?)?,
        "seriesList" => usage::series_list(engine, &parse(args)?)?,
        "usageAt" => {
            #[derive(Deserialize)]
            struct AtArgs {
                t: u64,
            }
            usage::usage_at(engine, parse::<AtArgs>(args)?.t)?
        }
        "maintain" => {
            let a: MaintainArgs = parse(args)?;
            let now = a.now_ms.unwrap_or_else(engine::now_ms);
            let sealed = engine.seal_and_compress(now)?;
            let closed = usage::close_days(engine, now)?;
            let activity_closed = activity::close_days(engine, now)?;
            let pruned = usage::prune(engine, now)?;
            let migrated = usage::migrate_account_states(engine, false)?;
            let activity_pruned = activity::prune(engine, now, engine.config.activity_retention_days)?;
            let backed: Option<u64> = engine.get_meta("backup_readings_seq")?.and_then(|v| v.parse().ok());
            let retired = usage::retire_segments(engine, now, Some(backed.unwrap_or(0)))?;
            let verified = if a.verify.unwrap_or(false) {
                engine.verify()?
            } else {
                Json::Null
            };
            let compacted = if a.compact.unwrap_or(false) {
                json!(engine.compact()?)
            } else {
                Json::Null
            };
            json!({ "sealed": sealed, "closed": closed, "pruned": pruned, "migrated": migrated, "retired": retired, "verified": verified, "compacted": compacted,
                    "activity": { "closed": activity_closed, "pruned": activity_pruned } })
        }
        "acceptLoss" => {
            let a: AcceptLossArgs = parse(args)?;
            engine.accept_loss(&a.file, &a.note)?
        }
        "backup" => {
            let a: BackupArgs = parse(args)?;
            let roots: Vec<PathBuf> = a.roots.iter().map(PathBuf::from).collect();
            engine.backup(
                &roots,
                a.with_redb,
                a.keep_daily.unwrap_or(7),
                a.keep_with_redb.unwrap_or(4),
            )?
        }
        "setMeta" => {
            #[derive(Deserialize)]
            struct MetaArgs {
                key: String,
                value: String,
            }
            let a: MetaArgs = parse(args)?;
            if !a.key.starts_with("ts:") {
                fail!("invalid", "TypeScript meta keys start with ts:");
            }
            if !usage::text_ok(&a.key, META_KEY_MAX) {
                fail!("invalid", "the meta key is empty, too long or not plain text");
            }
            if !usage::text_ok(&a.value, META_VALUE_MAX) {
                fail!("invalid", "the meta value is empty, too long or not plain text");
            }
            engine.set_meta(&a.key, &a.value)?;
            json!({ "ok": true })
        }
        "getMeta" => {
            #[derive(Deserialize)]
            struct MetaKey {
                key: String,
            }
            json!(engine.get_meta(&parse::<MetaKey>(args)?.key)?)
        }
        "runsScan" => runs::scan(engine, &parse(args)?)?,
        "runsRecord" => runs::record(engine, parse(args)?)?,
        "runsQuery" => runs::query(engine, &parse(args)?)?,
        "runsIdentity" => runs::identity_table(engine)?,
        "runsAudit" => runs::audit(engine)?,
        "runsStatus" => runs::status(engine)?,
        "runsRefused" => runs::refused(engine)?,
        "runOriginal" | "runHistory" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct RunArgs {
                run_id: String,
                sha256: Option<String>,
            }
            let a: RunArgs = parse(args)?;
            if method == "runOriginal" {
                runs::original(engine, &a.run_id, a.sha256.as_deref())?
            } else {
                runs::history(engine, &a.run_id)?
            }
        }
        _ => fail!("invalid", "unknown method {method}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_retired_slot_closes_the_store_an_opener_brings_late() {
        let home = std::env::temp_dir().join(format!(
            "aac-store-retired-slot-{}-{}",
            std::process::id(),
            fsx::random_hex(8)
        ));
        let args = json!({ "dir": home }).to_string();
        let slot = Slot::default();
        let opening = slot.one_opener();
        slot.retire();
        assert!(slot.take().is_none());
        let late = Arc::new(open_engine_with(&home.to_string_lossy(), None, None, None).expect("open"));
        let kept = slot.keep(Arc::clone(&late));
        assert_eq!(kept.err().map(|e| e.code), Some("closed"));
        drop(opening);
        assert!(slot.engine().is_none());
        assert_eq!(late.set_meta("late", "x").err().map(|e| e.code), Some("closed"));
        drop(late);
        assert_eq!(open_slot(&slot, &args).err().map(|e| e.code), Some("closed"));
        let restore = json!({ "dir": home, "backupDir": home.join("backup") }).to_string();
        let refused = dispatch(&slot, "restore", &restore);
        assert_eq!(refused.err().map(|e| e.code), Some("closed"));
        let next = open_slot(&Slot::default(), &args).expect("the folder opens again");
        next.close().expect("close");
        drop(next);
        std::fs::remove_dir_all(home).expect("remove the store home");
    }

    #[test]
    fn a_close_call_takes_the_store_an_opener_is_still_bringing() {
        let home = tempfile::tempdir().expect("store home");
        let slot = Slot::default();
        let opening = slot.one_opener();
        let (closed, answer) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let slot = &slot;
            scope.spawn(move || closed.send(dispatch(slot, "close", "{}")).expect("answer"));
            assert!(
                answer.recv_timeout(std::time::Duration::from_millis(300)).is_err(),
                "the close answered before the opener was done"
            );
            let dir = home.path().join("store");
            let engine = slot
                .keep(Arc::new(open_engine(&dir.to_string_lossy(), None, None).expect("open")))
                .expect("kept");
            drop(opening);
            answer.recv().expect("close answered").expect("closed");
            assert_eq!(engine.set_meta("late", "x").err().map(|e| e.code), Some("closed"));
            assert!(slot.engine().is_none());
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_the_open_store_is_refused() {
        let home = tempfile::tempdir().expect("store home");
        let (dir, link) = (home.path().join("store"), home.path().join("link"));
        let slot = Slot::default();
        open_slot(&slot, &json!({ "dir": dir }).to_string()).expect("open");
        std::os::unix::fs::symlink(&dir, &link).expect("link");
        let refused = open_slot(&slot, &json!({ "dir": link }).to_string());
        assert_eq!(refused.err().map(|e| e.code), Some("unsafe_path"));
        open_slot(&slot, &json!({ "dir": dir }).to_string()).expect("the folder itself");
    }
}
