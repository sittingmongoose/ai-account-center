mod common;

use aac_store::engine::{Engine, now_ms};
use aac_store::{event, frame, log, msgpack, ops};
use common::{Unreadable, copy_dir, find, temp_dir};
use serde_json::{Value as Json, json};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

const MIN: u64 = 60_000;
const HOUR: u64 = 60 * MIN;
const DAY: u64 = 24 * HOUR;
const KEPT_DAYS: u64 = 7;
const DAYS_BEFORE_TODAY: u64 = 3;
const LOGS: [&str; 2] = ["readings", "ledger"];

type Checked<T = ()> = Result<T, String>;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Write,
    LoseRecord(usize),
    Gone(usize),
    Held(usize),
    Damaged(usize),
    CutShort(usize),
    Back(usize),
    AllBack,
    Compress,
    CloseDay,
    WeeklyCheck,
    Retention,
    Backup { with_database: bool },
    Restore,
    Restart,
    Crash,
    CrashAndHoldTheFileBeingWritten(usize),
    LoseDatabase { clean: bool },
}
use Step::*;

enum Fault {
    Gone,
    Held { _until_dropped: Unreadable },
    Damaged,
}

struct Away {
    path: PathBuf,
    kept: PathBuf,
    fault: Fault,
    noticed: bool,
}

#[derive(Clone, Default)]
struct Rows {
    written: BTreeSet<String>,
    expected: BTreeSet<String>,
    lost: bool,
    summed: Vec<(u64, f64)>,
    closed_days: BTreeSet<u64>,
}

struct World {
    root: PathBuf,
    store: PathBuf,
    backups: PathBuf,
    engine: Option<Engine>,
    first: u64,
    next: u64,
    only_held: bool,
    rows: Rows,
    away: Vec<Away>,
    backup: Option<(PathBuf, Rows)>,
    refused: u64,
    retired: u64,
}

fn ensure(holds: bool, otherwise: impl FnOnce() -> String) -> Checked {
    if holds { Ok(()) } else { Err(otherwise()) }
}

fn call(engine: &Engine, method: &str, args: Json) -> Checked<Json> {
    ops::call(engine, method, &args.to_string()).map_err(|e| format!("{method}: {e}"))
}

fn iso(ms: u64) -> String {
    aac_store::usage::iso(ms as i64)
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap().to_str().unwrap().to_owned()
}

impl World {
    fn new() -> Checked<World> {
        let root = temp_dir("orders");
        let mut world = World {
            store: root.join("store"),
            backups: root.join("backups-0"),
            root,
            engine: None,
            first: now_ms() / DAY * DAY - DAYS_BEFORE_TODAY * DAY + HOUR,
            next: 0,
            only_held: true,
            rows: Rows::default(),
            away: Vec::new(),
            backup: None,
            refused: 0,
            retired: 0,
        };
        world.start()?;
        Ok(world)
    }

    fn copy(&self) -> Checked<World> {
        let root = temp_dir("orders");
        let store = root.join("store");
        copy_dir(&self.store, &store);
        let mut world = World {
            store,
            backups: root.join("backups-0"),
            root,
            engine: None,
            rows: self.rows.clone(),
            away: Vec::new(),
            backup: None,
            ..*self
        };
        world.start()?;
        Ok(world)
    }

    fn engine(&self) -> &Engine {
        self.engine.as_ref().unwrap()
    }

    fn close(&mut self) -> Checked {
        let engine = self.engine.take().unwrap();
        engine.close().map_err(|e| format!("close: {e}"))
    }

    fn held(&self) -> bool {
        self.away.iter().any(|a| matches!(a.fault, Fault::Held { .. }))
    }

    fn try_start(&mut self) -> aac_store::error::Result<()> {
        self.engine = Some(ops::open_engine(self.store.to_str().unwrap(), None, Some(KEPT_DAYS))?);
        Ok(())
    }

    fn start(&mut self) -> Checked {
        if let Err(refusal) = self.try_start() {
            ensure(refusal.code == "unreadable" && self.held(), || {
                format!("start: {refusal}")
            })?;
            ensure(!self.only_held, || {
                format!("refused although files were only ever held: {refusal}")
            })?;
            self.refused += 1;
            self.away.retain(|a| !matches!(a.fault, Fault::Held { .. }));
            self.try_start().map_err(|e| format!("start after a refusal: {e}"))?;
        }
        let status = self.engine().status().unwrap();
        for away in &mut self.away {
            let log = LOGS
                .iter()
                .find(|log| away.path.starts_with(self.store.join("log").join(log)));
            let trusted = status["integrity"]["openCheck"][log.unwrap()] == "clean_close";
            away.noticed = !trusted || matches!(away.fault, Fault::Gone);
        }
        if self.away.is_empty() {
            let (state, findings) = self.status();
            let expected = if self.rows.lost { "degraded" } else { "ready" };
            ensure(state == expected, || {
                format!(
                    "started with every file here, a row really lost: {}, but {state} {findings}",
                    self.rows.lost
                )
            })?;
            let missing: Vec<String> = self.rows.expected.difference(&self.shown()?).cloned().collect();
            ensure(missing.is_empty(), || {
                format!("started with every file here, rows not shown: {missing:?}")
            })?;
            self.sums_are_right()?;
        }
        Ok(())
    }

    fn status(&self) -> (String, String) {
        let status = self.engine().status().unwrap();
        let findings: Vec<String> = status["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                let text = |key: &str| f[key].as_str().unwrap_or_default().to_owned();
                format!("{} {}[{}..{}]", text("log"), text("kind"), f["start_seq"], f["end_seq"])
            })
            .collect();
        (status["state"].as_str().unwrap().to_owned(), format!("{findings:?}"))
    }

    fn points(&self, resolution: &str) -> Checked<Vec<Json>> {
        let today = now_ms() / DAY * DAY;
        let days = json!({ "fromMs": today - 5 * DAY, "toMs": today + 2 * DAY, "resolution": resolution });
        let answer = call(self.engine(), "seriesPoints", days)?;
        let series = answer["series"].as_array().unwrap().iter();
        Ok(series.flat_map(|s| s["points"].as_array().unwrap()).cloned().collect())
    }

    fn sums_are_right(&self) -> Checked {
        if self.rows.lost {
            return Ok(());
        }
        for (resolution, length) in [("hour", HOUR), ("day", DAY)] {
            let mut wanted: Vec<(u64, f64, f64, f64, u64)> = Vec::new();
            let mut before = None;
            for (at, used) in &self.rows.summed {
                let start = at / length * length;
                if wanted.last().is_none_or(|sum| sum.0 != start) {
                    wanted.push((start, 0.0, 0.0, 0.0, 0));
                }
                let sum = wanted.last_mut().unwrap();
                sum.1 += used - before.unwrap_or(*used);
                (sum.2, sum.3, sum.4) = (*used, *used, sum.4 + 1);
                before = Some(*used);
            }
            let number = |point: &Json, at: usize| point[at].as_f64().unwrap_or(-1.0);
            let whole = |point: &Json, at: usize| point[at].as_u64().unwrap();
            let shown: Vec<_> = self
                .points(resolution)?
                .iter()
                .map(|p| (whole(p, 0), number(p, 1), number(p, 2), number(p, 3), whole(p, 5)))
                .collect();
            ensure(shown == wanted, || {
                format!(
                    "{resolution} values (start, consumed, last, highest, readings): {shown:?}, but written {wanted:?}"
                )
            })?;
        }
        Ok(())
    }

    fn shown(&self) -> Checked<BTreeSet<String>> {
        let readings = self.points("raw")?;
        let points = readings.iter().map(|p| &p[0]);
        let runs = call(self.engine(), "runsQuery", json!({}))?;
        let ids = runs["runs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|run| run["doc"]["id"].as_str().unwrap().to_owned());
        let rows: Vec<String> = points.map(Json::to_string).chain(ids).collect();
        let shown: BTreeSet<String> = rows.iter().cloned().collect();
        ensure(shown.len() == rows.len(), || format!("a row is shown twice: {rows:?}"))?;
        Ok(shown)
    }

    fn holds_after_every_step(&self) -> Checked {
        let (state, findings) = self.status();
        let shown = self.shown()?;
        let invented: Vec<&String> = shown.difference(&self.rows.written).collect();
        ensure(invented.is_empty(), || format!("rows nobody wrote: {invented:?}"))?;
        if state == "ready" {
            let raw = self.engine().status().unwrap();
            let accepted: Vec<String> = raw["lossesAccepted"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|one| one["file"].as_str())
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let unnamed: Vec<String> = self
                .away
                .iter()
                .filter(|a| a.noticed)
                .map(|a| file_name(&a.path))
                .filter(|name| !accepted.contains(name))
                .collect();
            ensure(unnamed.is_empty(), || {
                format!("ready while files are away: {unnamed:?} {findings}")
            })?;
            let missing: Vec<&String> = self.rows.expected.difference(&shown).collect();
            ensure(missing.is_empty() || !accepted.is_empty(), || {
                format!("ready while rows are not shown: {missing:?}")
            })?;
        }
        Ok(())
    }

    fn write(&mut self) -> Checked {
        for _ in 0..3 {
            let at = self.first + self.next * 7 * MIN;
            let used = 1.0 + self.next as f64 / 4.0;
            self.next += 1;
            let reading = json!({
                "account": { "identity": format!("{:064x}", 1), "provider": "claude", "account_id": "claude:a1",
                    "platform": "ubuntu", "source": "test source", "status": "ok", "is_active": true },
                "sampled_at_ms": at, "observed_at_ms": at,
                "windows": [{ "identity": "[\"five_hour\",\"rate_limit\",null]", "key": "five_hour", "label": "5 hour",
                    "kind": "rate_limit", "used_pct": used, "remaining_pct": 100.0 - used }],
            });
            call(self.engine(), "record", json!({ "observations": [reading] }))?;
            if !self.rows.closed_days.contains(&(at / DAY)) {
                self.rows.summed.push((at, used));
            }
            let id = format!("vm.lead--{at}");
            let run = json!({
                "schema": "agent-reports/run@1", "id": id, "writer": "vm.lead", "seq": self.next,
                "writtenAt": iso(at), "source": "observed", "project": "proj", "stream": null,
                "task": { "id": format!("node:delegated-task:command%3A{at}"), "type": "build", "title": "Task" },
                "model": { "id": "gpt-6.1-sol", "provider": "openai", "harness": "codex", "effort": null },
                "startedAt": iso(at - MIN), "endedAt": iso(at), "wallSeconds": 60, "outcome": "done",
                "cost": null, "scope": {}, "review": null, "flags": [], "evidence": []
            });
            let share = self.root.join(format!("share-{at}"));
            let day = share.join("v1/writers/vm.lead/runs").join(&iso(at)[..10]);
            fs::create_dir_all(&day).unwrap();
            fs::write(day.join(format!("{id}.json")), run.to_string()).unwrap();
            let scan = call(
                self.engine(),
                "runsScan",
                json!({ "root": share, "budget": 100, "full": true }),
            )?;
            let recorded = call(
                self.engine(),
                "runsRecord",
                json!({ "files": scan["files"], "refused": scan["refused"], "threads": scan["threads"],
                    "catalog": scan["catalog"], "nowMs": now_ms() }),
            )?;
            ensure(recorded["recorded"] == json!(1), || format!("runsRecord: {recorded}"))?;
            fs::remove_dir_all(share).unwrap();
            for row in [at.to_string(), id] {
                self.rows.written.insert(row.clone());
                self.rows.expected.insert(row);
            }
        }
        Ok(())
    }

    fn written_frames(&self, name: &str) -> Vec<(log::Scanned, String)> {
        let Some(active) = self.file_being_written(name) else {
            return Vec::new();
        };
        let bytes = fs::read(&active).unwrap();
        let of_this_log = |row: &&String| row.starts_with("vm.lead--") == (name == "ledger");
        let mut frames = Vec::new();
        for f in log::scan(&bytes).frames {
            let frame = frame::decode(&bytes[f.offset..], log::GENERATION, None).unwrap();
            let event = event::Event::decode(&frame).unwrap();
            let payload = msgpack::to_json(&event.payload).to_string();
            let mut rows = self.rows.written.iter().filter(of_this_log);
            if ["usage.sampled", "run.recorded"].contains(&event.event_type.as_str())
                && let Some(row) = rows.find(|row| payload.contains(row.as_str()))
            {
                frames.push((f, row.clone()));
            }
        }
        frames
    }

    fn file_being_written(&self, name: &str) -> Option<PathBuf> {
        find(&self.store.join("log").join(name), ".active").pop()
    }

    fn lose_record(&mut self, pick: usize) -> Checked {
        self.only_held = false;
        let name = LOGS[pick % 2];
        if self.written_frames(name).is_empty() {
            self.write()?;
        }
        let mut frames = self.written_frames(name);
        if frames.is_empty() {
            return Ok(());
        }
        let (frame, row) = frames.swap_remove(pick / 2 % frames.len());
        let active = self.file_being_written(name).unwrap();
        let bytes = fs::read(&active).unwrap();
        fs::write(
            &active,
            [&bytes[..frame.offset], &bytes[frame.offset + frame.len..]].concat(),
        )
        .unwrap();
        self.rows.expected.remove(&row);
        self.rows.lost = true;
        Ok(())
    }

    fn files_here(&self) -> Vec<PathBuf> {
        let mut files = Vec::new();
        for name in LOGS {
            for suffix in [".seglog", ".zst"] {
                files.extend(find(&self.store.join("log").join(name), suffix));
            }
        }
        files.retain(|path| self.away.iter().all(|a| a.path != *path));
        files
    }

    fn take_away(&mut self, pick: usize, fault: impl FnOnce(&Path, &Path) -> Fault) {
        let files = self.files_here();
        if files.is_empty() {
            return;
        }
        let path = files[pick % files.len()].clone();
        let log = file_name(path.parent().unwrap());
        let kept = self.root.join(format!("kept-{log}-{}", file_name(&path)));
        let fault = fault(&path, &kept);
        self.away.push(Away {
            path,
            kept,
            fault,
            noticed: false,
        });
    }

    fn back(&mut self, index: usize) {
        let away = self.away.swap_remove(index);
        match away.fault {
            Fault::Held { .. } => {}
            Fault::Gone => fs::rename(&away.kept, &away.path).unwrap(),
            Fault::Damaged => {
                fs::copy(&away.kept, &away.path).unwrap();
                fs::remove_file(&away.kept).unwrap();
            }
        }
    }

    fn maintain(&mut self, now: u64) -> Checked<Json> {
        let answer = call(self.engine(), "maintain", json!({ "nowMs": now }))?;
        let closed = answer["closed"]["closed"].as_array().unwrap();
        self.rows
            .closed_days
            .extend(closed.iter().map(|day| day.as_u64().unwrap()));
        Ok(answer)
    }

    fn close_day(&mut self) -> Checked<Json> {
        let next_day = (self.first / DAY + 1) * DAY;
        let answer = self.maintain(next_day + 3 * HOUR)?;
        if next_day / DAY < now_ms() / DAY {
            self.first += DAY;
        }
        Ok(answer)
    }

    fn retention(&mut self) -> Checked {
        let before: Vec<String> = {
            let logs = self.engine().lock_logs().unwrap();
            logs.readings
                .manifest()
                .segments
                .iter()
                .map(|s| s.start_seq.to_string())
                .collect()
        };
        let answer = self.maintain(now_ms() + (KEPT_DAYS + 2) * DAY)?;
        let retired = answer["retired"]["retired"].as_u64().unwrap() as usize;
        self.retired += retired as u64;
        let readings = self.store.join("log/readings");
        let starts = |path: &Path| {
            let name = file_name(path);
            let start = name.split('-').nth(2).unwrap().trim_start_matches('0').to_owned();
            before.iter().take(retired).any(|s| *s == start)
        };
        let is_retired = |a: &Away| a.path.starts_with(&readings) && starts(&a.path);
        self.rows.lost |= self.away.iter().any(is_retired);
        self.away.retain(|a| !is_retired(a));
        self.rows.expected.retain(|row| row.starts_with("vm.lead--"));
        Ok(())
    }

    fn make_backup(&mut self, with_database: bool) -> Checked {
        let made = call(
            self.engine(),
            "backup",
            json!({ "roots": [self.backups], "withRedb": with_database, "keepDaily": 50 }),
        );
        match made {
            Ok(made) => {
                let set = self.backups.join("sets").join(made["id"].as_str().unwrap());
                self.backup = Some((set, self.rows.clone()));
                Ok(())
            }
            Err(error) => ensure(!self.away.is_empty(), || error),
        }
    }

    fn restore(&mut self) -> Checked {
        let Some((set, rows)) = self.backup.clone() else {
            return Ok(());
        };
        self.away.clear();
        self.close()?;
        ops::dispatch(
            &ops::Slot::new(None),
            "restore",
            &json!({ "dir": self.store, "backupDir": set }).to_string(),
        )
        .map_err(|e| format!("restore: {e}"))?;
        self.rows = rows;
        self.backup = None;
        self.backups = self.root.join(format!("backups-{}", self.next));
        self.next += 1;
        self.start()
    }

    fn take(&mut self, step: Step) -> Checked {
        self.only_held &= !matches!(step, Gone(_) | Damaged(_) | CutShort(_) | LoseDatabase { .. });
        match step {
            Write => self.write()?,
            LoseRecord(pick) => self.lose_record(pick)?,
            Gone(pick) => self.take_away(pick, |path, kept| {
                fs::rename(path, kept).unwrap();
                Fault::Gone
            }),
            Held(pick) => self.take_away(pick, |path, _| Fault::Held {
                _until_dropped: Unreadable::hold(&[path.to_path_buf()]),
            }),
            Damaged(pick) => self.take_away(pick, |path, kept| {
                fs::copy(path, kept).unwrap();
                let mut bytes = fs::read(path).unwrap();
                match bytes.last_mut() {
                    Some(last) => *last ^= 1,
                    None => bytes.push(1),
                }
                fs::write(path, bytes).unwrap();
                Fault::Damaged
            }),
            CutShort(pick) => self.take_away(pick, |path, kept| {
                fs::copy(path, kept).unwrap();
                let bytes = fs::read(path).unwrap();
                let last = log::scan(&bytes).frames.last().map_or(bytes.len() - 1, |f| f.offset);
                fs::write(path, &bytes[..last]).unwrap();
                Fault::Damaged
            }),
            Back(_) if self.away.is_empty() => {}
            Back(pick) => self.back(pick % self.away.len()),
            AllBack => (0..self.away.len()).rev().for_each(|index| self.back(index)),
            Compress => {
                let later = now_ms() + 2 * DAY;
                self.engine().seal_and_compress(later).map_err(|e| e.to_string())?;
            }
            CloseDay => {
                self.close_day()?;
            }
            WeeklyCheck => {
                self.engine().verify().map_err(|e| format!("verify: {e}"))?;
                self.away.iter_mut().for_each(|a| a.noticed = true);
            }
            Retention => self.retention()?,
            Backup { with_database } => self.make_backup(with_database)?,
            Restore => self.restore()?,
            Restart => {
                self.close()?;
                self.start()?;
            }
            Crash => {
                self.engine = None;
                self.start()?;
            }
            CrashAndHoldTheFileBeingWritten(pick) => {
                self.engine = None;
                if let Some(active) = self.file_being_written(LOGS[pick % 2]) {
                    let held = Unreadable::hold(&[active]);
                    let refusal = self.try_start().err().map(|e| e.code);
                    ensure(refusal == Some("unreadable"), || {
                        format!("start while the file being written is held: {refusal:?}")
                    })?;
                    drop(held);
                }
                self.start()?;
            }
            LoseDatabase { clean } => {
                if clean {
                    self.close()?;
                }
                self.engine = None;
                fs::remove_file(self.store.join("aac.redb")).unwrap();
                self.start()?;
            }
        }
        self.holds_after_every_step()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        self.engine = None;
        self.away.clear();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn run(mut world: World, steps: &[Step]) -> Checked<World> {
    for (at, step) in steps.iter().enumerate() {
        world.take(*step).map_err(|why| format!("step {at} {step:?}: {why}"))?;
    }
    Ok(world)
}

struct Random(u64);

impl Random {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (z ^ (z >> 31)) % limit
    }

    fn step(&mut self) -> Step {
        let pick = self.below(64) as usize;
        match self.below(27) {
            0..=2 => Write,
            3 => LoseRecord(pick),
            4..=6 => Gone(pick),
            7..=8 => Held(pick),
            9 => Damaged(pick),
            10 => CutShort(pick),
            11..=12 => Back(pick),
            13 => Compress,
            14..=15 => WeeklyCheck,
            16..=17 => Retention,
            18..=19 => Backup {
                with_database: pick.is_multiple_of(2),
            },
            20 => Restore,
            21..=22 => Restart,
            23 => Crash,
            24 => CrashAndHoldTheFileBeingWritten(pick),
            25 => CloseDay,
            _ => LoseDatabase {
                clean: pick.is_multiple_of(2),
            },
        }
    }

    fn any_steps(&mut self, limit: u64) -> Vec<Step> {
        (0..self.below(limit)).map(|_| self.step()).collect()
    }

    fn one_of(&mut self, steps: impl Fn(usize) -> Vec<Step>) -> Vec<Step> {
        let mut steps = steps(self.below(64) as usize);
        vec![steps.swap_remove(self.below(steps.len() as u64) as usize)]
    }

    fn life_of_a_file(&mut self) -> Vec<Step> {
        [
            self.any_steps(3),
            self.one_of(|pick| vec![Gone(pick), Held(pick), Damaged(pick), CutShort(pick)]),
            self.one_of(|_| vec![Restart, Crash, LoseDatabase { clean: true }, WeeklyCheck]),
            self.one_of(|_| vec![CloseDay, CloseDay, Write, WeeklyCheck]),
            self.any_steps(2),
            self.one_of(|pick| vec![Back(pick), AllBack]),
            self.one_of(|_| vec![WeeklyCheck, Retention, Backup { with_database: false }, Restart, Write]),
            self.any_steps(2),
        ]
        .concat()
    }
}

fn generated(seed: u64) -> Vec<Step> {
    let mut random = Random(seed);
    let mut steps = if seed.is_multiple_of(2) {
        let length = 4 + random.below(6);
        (0..length).map(|_| random.step()).collect()
    } else {
        random.life_of_a_file()
    };
    steps.extend([AllBack, Restart, Restart]);
    steps
}

fn shortest(start: &World, mut steps: Vec<Step>, mut why: String) -> (Vec<Step>, String) {
    let mut at = 0;
    while at < steps.len() {
        let mut shorter = steps.clone();
        shorter.remove(at);
        match start.copy().and_then(|world| run(world, &shorter)) {
            Err(still) => (steps, why, at) = (shorter, still, 0),
            Ok(_) => at += 1,
        }
    }
    (steps, why)
}

#[test]
fn every_row_that_exists_is_shown_and_the_status_is_degraded_exactly_when_one_is_lost() {
    const ORDERS: u64 = 200;
    let start_after = |steps: &[Step]| {
        let mut start = run_new(&[steps, &[Restart, Backup { with_database: true }]].concat());
        start.close().unwrap();
        start
    };
    let nothing_lost = start_after(&[Write, Restart, Write]);
    let one_row_lost = start_after(&[Write, LoseRecord(2), Restart, Write]);
    let start = |seed: u64| if seed % 4 == 3 { &one_row_lost } else { &nothing_lost };
    let next = AtomicU64::new(0);
    let passed: Mutex<[u64; 3]> = Mutex::default();
    let failed: Mutex<Vec<(u64, Vec<Step>, String)>> = Mutex::default();
    let started = std::time::Instant::now();
    let threads = 2 * std::thread::available_parallelism().map_or(1, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let seed = next.fetch_add(1, Ordering::Relaxed);
                    if seed >= ORDERS {
                        break;
                    }
                    let steps = generated(seed);
                    match start(seed).copy().and_then(|world| run(world, &steps)) {
                        Ok(world) => {
                            let mut passed = passed.lock().unwrap();
                            let seen = [world.refused, world.retired, u64::from(world.rows.lost)];
                            passed.iter_mut().zip(seen).for_each(|(sum, one)| *sum += one);
                        }
                        Err(why) => failed.lock().unwrap().push((seed, steps, why)),
                    }
                }
            });
        }
    });
    let passed = passed.into_inner().unwrap();
    println!(
        "{ORDERS} orders in {:?}; refused starts, retired files, orders with a lost row: {passed:?}",
        started.elapsed()
    );
    let mut failed = failed.into_inner().unwrap();
    failed.sort_by_key(|(seed, ..)| *seed);
    let count = failed.len();
    let shown: String = failed
        .into_iter()
        .take(12)
        .map(|(seed, steps, why)| {
            let (steps, why) = shortest(start(seed), steps, why);
            format!("\nseed {seed}: {steps:?}\n  {why}")
        })
        .collect();
    assert_eq!(count, 0, "{count} of {ORDERS} orders failed:{shown}");
    assert!(passed.iter().all(|seen| *seen > 0), "{passed:?}");
}

fn run_new(steps: &[Step]) -> World {
    let world = World::new().and_then(|world| run(world, steps));
    world.unwrap_or_else(|why| panic!("{steps:?}\n{why}"))
}

fn ends(steps: &[Step], state: &str, rows: usize) {
    let world = run_new(steps);
    let (now, findings) = world.status();
    assert_eq!(now, state, "{steps:?} {findings}");
    assert_eq!(world.shown().unwrap().len(), rows, "{steps:?} {findings}");
}

const TWO_FILES_EACH: [Step; 4] = [Write, Restart, Write, Restart];

fn after_two_files(steps: &[Step]) -> Vec<Step> {
    [&TWO_FILES_EACH, steps].concat()
}

#[test]
fn a_check_between_the_return_of_a_gone_file_and_the_next_start_leaves_no_loss() {
    for database in [Restart, LoseDatabase { clean: true }] {
        let with_check = [Gone(0), Restart, AllBack, WeeklyCheck, Restart, database];
        ends(&after_two_files(&with_check), "ready", 12);
        let without = [Gone(0), Restart, AllBack, Restart, database];
        ends(&after_two_files(&without), "ready", 12);
    }
}

#[test]
fn a_check_between_the_return_of_a_damaged_file_and_the_next_start_leaves_no_loss() {
    for compressed in [&[][..], &[Compress][..]] {
        for noticed in [&[Damaged(0), Crash][..], &[Damaged(0), WeeklyCheck, Restart][..]] {
            let with_check = [compressed, noticed, &[AllBack, WeeklyCheck, Restart]].concat();
            ends(&after_two_files(&with_check), "ready", 12);
            let without = [compressed, noticed, &[AllBack, Restart]].concat();
            ends(&after_two_files(&without), "ready", 12);
        }
    }
}

#[test]
fn a_file_that_returns_while_another_is_held_leaves_no_loss_after_a_check() {
    let away = [Gone(0), Restart, Back(0), Held(1), Restart];
    let with_check = [&away[..], &[WeeklyCheck, AllBack, WeeklyCheck, Restart]].concat();
    ends(&after_two_files(&with_check), "ready", 12);
    let without = [&away[..], &[AllBack, Restart]].concat();
    ends(&after_two_files(&without), "ready", 12);
}

#[test]
fn retention_waits_for_a_file_that_is_back_until_a_start_has_used_it() {
    let backed_up = after_two_files(&[Backup { with_database: false }]);
    for noticed in [
        &[Gone(0), Restart][..],
        &[Damaged(0), Crash],
        &[Damaged(0), WeeklyCheck],
    ] {
        let back = run_new(&[&backed_up[..], noticed, &[AllBack, Retention]].concat());
        assert_eq!(back.retired, 0, "{noticed:?}");
        let used = run(back, &[Restart, Retention, Restart]).unwrap_or_else(|why| panic!("{noticed:?} {why}"));
        assert_eq!(used.retired, 2, "{noticed:?}");
        assert_eq!(used.status().0, "ready", "{noticed:?}");
        let away = run_new(&[&backed_up[..], noticed, &[Retention, LoseDatabase { clean: true }]].concat());
        assert_eq!(away.retired, 2, "{noticed:?}");
        assert_eq!(away.status().0, "degraded", "{noticed:?}");
    }
}

#[test]
fn a_record_that_is_really_lost_stays_named_after_its_file_was_away() {
    let lost_between_others = [Write, Write, LoseRecord(2), Restart];
    let away: [&[Step]; 3] = [
        &[Restart],
        &[Gone(0), Restart, AllBack, Restart],
        &[Held(0), Crash, AllBack, WeeklyCheck, Restart],
    ];
    for then in away {
        for database in [Restart, LoseDatabase { clean: true }] {
            ends(&[&lost_between_others[..], then, &[database]].concat(), "degraded", 11);
        }
    }
    ends(
        &[Write, Write, Restart, Gone(0), Restart, AllBack, Restart],
        "ready",
        12,
    );
}

#[test]
fn a_record_lost_at_the_end_of_the_file_being_written_is_named_from_the_next_start() {
    for lost in [LoseRecord(0), LoseRecord(4)] {
        ends(&[Write, lost, Restart, Restart], "degraded", 5);
    }
    ends(&[Write, Restart, Restart], "ready", 6);
}

const CLOSED_WHILE_AWAY: [&[Step]; 5] = [
    &[Gone(0), Restart, CloseDay],
    &[Damaged(0), Crash, CloseDay],
    &[CutShort(1), Crash, CloseDay],
    &[Gone(0), Restart, Back(0), Held(1), Crash, CloseDay],
    &[Damaged(0), Restart, Gone(1), Restart, CloseDay],
];

#[test]
fn a_day_waits_to_close_until_a_file_that_may_return_is_used_again() {
    for away in CLOSED_WHILE_AWAY {
        for database in [Restart, LoseDatabase { clean: true }] {
            let steps = [away, &[AllBack, CloseDay, Restart, CloseDay, database]].concat();
            let world = run_new(&after_two_files(&steps));
            assert_eq!(world.status().0, "ready", "{steps:?}");
            assert_eq!(world.rows.closed_days.len(), DAYS_BEFORE_TODAY as usize, "{steps:?}");
            assert_eq!(world.rows.summed.len(), 6, "{steps:?}");
            world.sums_are_right().unwrap();
        }
    }
}

#[test]
fn a_day_closes_when_the_tables_hold_all_its_readings() {
    let neighbours: [&[Step]; 6] = [
        &[],
        &[Held(0), Crash],
        &[Damaged(0), WeeklyCheck],
        &[Gone(0)],
        &[Gone(0), Restart, AllBack, Restart],
        &[Gone(2), Restart],
    ];
    for before in neighbours {
        let mut world = run_new(&after_two_files(before));
        let answer = world.close_day().unwrap();
        assert_eq!(
            answer["closed"]["closed"].as_array().unwrap().len(),
            1,
            "{before:?} {answer}"
        );
        let world = run(world, &[AllBack, Restart, LoseDatabase { clean: true }]).unwrap();
        world.sums_are_right().unwrap();
        assert_eq!(world.status().0, "ready", "{before:?}");
    }
    let closed_before = [CloseDay, Gone(0), Restart, CloseDay, AllBack, Restart];
    ends(&after_two_files(&closed_before), "ready", 12);
}

#[test]
fn a_file_that_never_comes_back_holds_the_days_only_until_retention_takes_it() {
    let backed_up = after_two_files(&[Backup { with_database: false }, Gone(0), Restart]);
    let mut world = run_new(&backed_up);
    let gone = file_name(&world.away[0].path);
    let answer = world.close_day().unwrap();
    assert_eq!(answer["closed"], json!({ "closed": [], "waitsFor": gone }));
    assert_eq!(answer["activity"]["closed"], json!({ "closed": [], "waitsFor": gone }));
    let world = run(world, &[Restart, Retention]).unwrap();
    assert!(!world.rows.closed_days.is_empty());
    assert_eq!(world.retired, 2);
    let world = run(world, &[Restart, LoseDatabase { clean: true }]).unwrap();
    assert_eq!(world.status().0, "degraded");
    let readings: Vec<u64> = world
        .points("day")
        .unwrap()
        .iter()
        .map(|p| p[5].as_u64().unwrap())
        .collect();
    assert_eq!(readings, [3], "the day keeps what the file left");
}

#[test]
fn accepting_a_lost_readings_file_lets_the_open_days_close() {
    let steps = after_two_files(&[Backup { with_database: false }, Gone(0), Restart]);
    let mut world = run_new(&steps);
    let gone = file_name(&world.away[0].path);
    let answer = world.close_day().unwrap();
    assert_eq!(
        answer["closed"],
        json!({ "closed": [], "waitsFor": gone }),
        "before the command the days wait"
    );
    assert_eq!(world.status().0, "degraded", "the store is degraded before the command");

    let accepted = call(world.engine(), "acceptLoss", json!({ "file": gone })).unwrap();
    assert_eq!(accepted["file"].as_str(), Some(gone.as_str()), "{accepted}");
    let start = accepted["startSeq"].as_u64().expect("a segment start");
    let end = accepted["endSeq"].as_u64().expect("a segment end");
    assert_eq!(accepted["kind"], json!("segment_missing"), "{accepted}");

    let status = world.engine().status().unwrap();
    assert_eq!(status["state"], json!("ready"), "after the command: {status}");
    assert_eq!(
        status["lossesAccepted"],
        json!([{
            "log": "readings",
            "file": gone,
            "startSeq": start,
            "endSeq": end,
            "kind": "segment_missing",
            "acceptedAt": accepted["acceptedAt"],
            "note": "",
        }]),
        "status says what was accepted: {status}"
    );

    let closed = world.close_day().unwrap();
    let days = closed["closed"]["closed"].as_array().unwrap();
    assert!(!days.is_empty(), "after the command the days close: {closed}");
    assert!(closed["closed"].get("waitsFor").is_none(), "{closed}");

    let world = run(world, &[Restart]).unwrap();
    let status = world.engine().status().unwrap();
    assert_eq!(
        status["state"],
        json!("ready"),
        "a restart keeps the acceptance: {status}"
    );
    assert_eq!(status["lossesAccepted"].as_array().unwrap().len(), 1, "{status}");
}

#[test]
fn accept_loss_refuses_a_file_that_is_here_or_only_held() {
    let world = run_new(&after_two_files(&[]));
    let here = file_name(&world.files_here()[0]);
    let refused = call(world.engine(), "acceptLoss", json!({ "file": here })).unwrap_err();
    assert!(refused.contains("not_lost"), "{refused}");

    let world = run_new(&after_two_files(&[Held(0)]));
    let held = file_name(&world.away[0].path);
    let refused = call(world.engine(), "acceptLoss", json!({ "file": held })).unwrap_err();
    assert!(!refused.contains("no_such_file"), "{refused}");
    assert!(refused.contains("held") || refused.contains("not_lost"), "{refused}");
    let status = world.engine().status().unwrap();
    assert_eq!(status["lossesAccepted"].as_array().unwrap().len(), 0, "{status}");

    let refused = call(
        world.engine(),
        "acceptLoss",
        json!({ "file": "readings-0000-0000.seglog" }),
    )
    .unwrap_err();
    assert!(refused.contains("no_such_file"), "{refused}");
}

#[test]
fn a_loss_in_one_log_ends_although_the_other_log_was_trusted() {
    let found_while_filling = [Damaged(2), Restart, Gone(0), Restart, Back(0), Crash, AllBack, Restart];
    ends(&after_two_files(&found_while_filling), "ready", 12);
    let both_at_once = [Damaged(2), Restart, Gone(0), Restart, AllBack, Restart];
    ends(&after_two_files(&both_at_once), "ready", 12);
    let its_ledger_file_away = [Gone(1), Restart, Restart, Back(0), Gone(5)];
    for database in [LoseDatabase { clean: true }, Restart] {
        let told_again = [&its_ledger_file_away[..], &[database, AllBack, Restart, Restart]].concat();
        ends(&after_two_files(&told_again), "ready", 12);
    }
}

#[test]
fn a_file_that_cannot_be_compressed_is_named_once() {
    let failures = |steps: &[Step]| {
        let (_, findings) = run_new(&after_two_files(steps)).status();
        findings.matches("compress_failed").count()
    };
    assert_eq!(failures(&[Gone(0), Compress, Compress, Compress]), 1);
    assert_eq!(failures(&[Gone(0), Gone(0), Compress, Compress]), 2);
    assert_eq!(failures(&[Compress, Compress]), 0);
}

fn analytics_after_a_close(fault: Option<Step>) -> (String, Vec<String>) {
    let mut world = World::new().unwrap();
    let day = world.first / DAY * DAY;
    for hours in [&[2][..], &[2, 5][..]] {
        let read = day + (hours[hours.len() - 1] + 1) * HOUR;
        let cells: Vec<Json> = hours
            .iter()
            .map(|hour| {
                json!({ "hour": iso(day + hour * HOUR), "sessionKey": "0123456789abcdef", "route": "", "modelRaw": "gpt-6",
                    "inputTokens": 100 * hour, "outputTokens": 0, "cacheCreationTokens": 0, "cacheReadTokens": 0,
                    "costUsd": *hour as f64 / 1e4, "fallbackCostUsd": 0.0, "events": 2 })
            })
            .collect();
        let report = json!({ "schema": "aac.usage-report.v1", "computer": "ubuntu", "tool": "codex", "readAt": iso(read),
            "state": "ok", "complete": true, "coverFrom": iso(read - 31 * DAY), "cells": cells, "messages": [] });
        let answer = call(world.engine(), "activityIngest", json!({ "reports": [report] })).unwrap();
        assert_eq!(answer["accepted"], json!(1), "{answer}");
        world.close().unwrap();
        world.start().unwrap();
    }
    if let Some(fault) = fault {
        world = run(world, &[fault, Restart]).unwrap();
    }
    world.maintain(day + DAY + 75 * HOUR).unwrap();
    let mut world = run(world, &[AllBack, Restart]).unwrap();
    let answer = world.maintain(day + DAY + 75 * HOUR).unwrap();
    let closed_late = answer["activity"]["closed"]["closed"].as_array().unwrap().len();
    assert_eq!(closed_late, usize::from(fault == Some(Gone(0))), "{fault:?} {answer}");
    let world = run(world, &[LoseDatabase { clean: true }]).unwrap();
    let range = json!({ "fromMs": day, "toMs": day + DAY });
    let answer = call(world.engine(), "activityRange", range).unwrap();
    let mut rows: Vec<String> = answer["rows"].as_array().unwrap().iter().map(Json::to_string).collect();
    rows.sort();
    (world.status().0, rows)
}

#[test]
fn an_analytics_day_waits_for_the_same_files() {
    let (state, wanted) = analytics_after_a_close(None);
    assert_eq!((state.as_str(), wanted.len()), ("ready", 2), "{wanted:?}");
    for fault in [Gone(0), Gone(2)] {
        assert_eq!(
            analytics_after_a_close(Some(fault)),
            (state.clone(), wanted.clone()),
            "{fault:?}"
        );
    }
}

fn day_readings(world: &World) -> Vec<u64> {
    world
        .points("day")
        .unwrap()
        .iter()
        .map(|p| p[5].as_u64().unwrap())
        .collect()
}

#[test]
fn rev_store_a_file_held_since_the_last_start_is_not_accepted_as_lost() {
    let mut world = run_new(&after_two_files(&[
        Backup { with_database: false },
        LoseDatabase { clean: true },
        Held(0),
    ]));
    let held = file_name(&world.away[0].path);
    let there = world.away[0].path.exists();
    let answer = call(world.engine(), "acceptLoss", json!({ "file": held }));
    println!("RESULT held file on disk {there}: accept-loss answered {answer:?}");
    let closed = world.close_day().unwrap();
    println!("RESULT held file: close after it {}", closed["closed"]);
    world.back(0);
    let world = run(world, &[Restart]);
    match &world {
        Ok(world) => println!(
            "RESULT held file free again and restarted: day readings {:?}, sums {:?}, state {:?}",
            day_readings(world),
            world.sums_are_right(),
            world.status().0
        ),
        Err(why) => println!("RESULT held file free again and restarted: {why}"),
    }
    assert!(answer.as_ref().is_err_and(|e| e.contains("held")), "{answer:?}");
}

#[test]
fn rev_store_a_damaged_file_that_is_here_is_not_accepted_as_missing() {
    let world = run_new(&after_two_files(&[
        Backup { with_database: false },
        Damaged(0),
        LoseDatabase { clean: true },
    ]));
    let here = file_name(&world.away[0].path);
    let answer = call(world.engine(), "acceptLoss", json!({ "file": here }));
    println!(
        "RESULT damaged file on disk {}: accept-loss answered {answer:?}",
        world.away[0].path.exists()
    );
    assert!(answer.as_ref().is_err_and(|e| e.contains("not_lost")), "{answer:?}");
}

#[test]
fn rev_store_neighbour_a_held_file_nobody_accepted_gives_its_day_whole() {
    let mut world = run_new(&after_two_files(&[
        Backup { with_database: false },
        LoseDatabase { clean: true },
        Held(0),
    ]));
    let closed = world.close_day().unwrap();
    println!("RESULT held, not accepted: {}", closed["closed"]);
    world.back(0);
    let mut world = run(world, &[Restart]).unwrap();
    world.close_day().unwrap();
    println!(
        "RESULT held, not accepted, free again: day readings {:?}",
        day_readings(&world)
    );
    world.sums_are_right().unwrap();
}

#[test]
fn rev_store_neighbour_a_gone_file_is_accepted() {
    let world = run_new(&after_two_files(&[Backup { with_database: false }, Gone(0), Restart]));
    let gone = file_name(&world.away[0].path);
    call(world.engine(), "acceptLoss", json!({ "file": gone })).unwrap();
}

#[test]
fn accept_loss_after_the_tables_are_rebuilt_takes_the_files_own_word() {
    for (fault, word) in [(Damaged(0), "not_lost"), (Held(0), "held")] {
        let steps = after_two_files(&[Backup { with_database: false }, LoseDatabase { clean: true }, fault]);
        let world = run_new(&steps);
        let file = file_name(&world.away[0].path);
        let refused = call(world.engine(), "acceptLoss", json!({ "file": file })).unwrap_err();
        println!("RESULT rebuilt tables, {word} expected: {refused}");
        assert!(
            refused.starts_with(&format!("acceptLoss: {word}: ")),
            "a rebuilt store still finds the file where it lies: {steps:?} {refused}"
        );
    }
}
