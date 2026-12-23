#![cfg(test)]
use super::*;
use aac_store::activity::totals;
use aac_store::engine::LogId;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};

const WORTH: u64 = 4;
const MOST_REQUESTS: usize = 14;
const MINUTE: i64 = 60_000;
const ORDERS: u64 = 48;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Edit {
    Add(usize),
    CopyWhole(usize),
    CopyPart(usize, usize),
    GoOnInNewFile(usize),
    MoveLine(usize),
    Shorten(usize, usize),
    Move(usize),
    Delete(usize),
    PutBack(usize),
    DropFirst(usize, usize),
    DropOne(usize, usize),
    Rewrite(usize),
    Header(usize),
    Times(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Read {
    Whole,
    Cut { lines: u64, parts: u64 },
    Lost,
}

#[derive(Clone, Debug, PartialEq)]
struct Step {
    edits: Vec<Edit>,
    read: Read,
}

fn step(edits: &[Edit]) -> Step {
    Step {
        edits: edits.to_vec(),
        read: Read::Whole,
    }
}

fn cut(edits: &[Edit], lines: u64, parts: u64) -> Step {
    Step {
        edits: edits.to_vec(),
        read: Read::Cut { lines, parts },
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Lines {
    Kept,
    WrittenAnew,
}

#[derive(Clone, Copy)]
struct Kind {
    name: &'static str,
    files: usize,
    lines: Lines,
}

impl Kind {
    fn copies(self) -> bool {
        self.files > 1 && matches!(self.name, "claude" | "codex" | "omp")
    }

    fn has(self, edit: Edit) -> bool {
        match edit {
            Edit::CopyWhole(_) | Edit::CopyPart(..) => self.copies(),
            Edit::GoOnInNewFile(_) => self.copies() && self.name == "codex",
            Edit::MoveLine(_) => self.copies() && self.name != "codex",
            Edit::Move(_) => matches!(self.name, "claude" | "codex" | "omp"),
            Edit::DropFirst(..) | Edit::DropOne(..) | Edit::Rewrite(_) => {
                self.lines == Lines::WrittenAnew
            }
            Edit::Header(_) => self.lines == Lines::WrittenAnew && self.name != "muse",
            Edit::Times(_) => {
                self.lines == Lines::WrittenAnew && matches!(self.name, "claude" | "codex")
            }
            _ => true,
        }
    }
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) % sides as u64) as usize
    }

    fn edit(&mut self, kind: Kind) -> Edit {
        loop {
            let file = self.roll(kind.files);
            let edit = match self.roll(24) {
                0..=7 => Edit::Add(file),
                8..=9 => Edit::CopyWhole(file),
                10 => Edit::CopyPart(file, 1 + self.roll(3)),
                11 if kind.name == "codex" => Edit::GoOnInNewFile(file),
                11 => Edit::MoveLine(file),
                12..=13 => Edit::Shorten(file, 1 + self.roll(2)),
                14 => Edit::Move(file),
                15 => Edit::Delete(file),
                16 => Edit::PutBack(file),
                17..=18 => Edit::DropFirst(file, 1 + self.roll(2)),
                19 => Edit::DropOne(file, self.roll(6)),
                20 => Edit::Rewrite(file),
                21..=22 => Edit::Header(file),
                _ => Edit::Times(file),
            };
            if kind.has(edit) {
                return edit;
            }
        }
    }

    fn order(kind: Kind, seed: u64) -> Vec<Step> {
        let mut dice = Dice((seed + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        for _ in 0..8 {
            dice.roll(2);
        }
        let mut steps = vec![step(&vec![Edit::Add(0); 1 + dice.roll(4)])];
        for _ in 0..3 + dice.roll(6) {
            let edits = (0..1 + dice.roll(3)).map(|_| dice.edit(kind)).collect();
            let read = match dice.roll(6) {
                0 => Read::Cut {
                    lines: 1 + dice.roll(5) as u64,
                    parts: 1 + dice.roll(3) as u64,
                },
                1 => Read::Lost,
                _ => Read::Whole,
            };
            steps.push(Step { edits, read });
        }
        steps.push(step(&[]));
        steps
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Line {
    request: usize,
    at: i64,
}

#[derive(Clone, Debug, PartialEq)]
struct Log {
    session: usize,
    parent: Option<usize>,
    part: usize,
    place: usize,
    header: usize,
    width: usize,
    lines: Vec<Line>,
    tip: Option<usize>,
}

struct Request {
    before: Option<usize>,
    session: usize,
}

#[derive(Default)]
struct Known {
    sure: bool,
    hours: BTreeSet<i64>,
    sessions: BTreeSet<usize>,
}

fn written_at(request: usize) -> i64 {
    request as i64 * (11 * MINUTE + 1_000)
}

struct Truth {
    kind: Kind,
    requests: Vec<Request>,
    sessions: usize,
    files: [Option<Log>; 2],
    saved: [Vec<Log>; 2],
    known: BTreeMap<usize, Known>,
}

impl Truth {
    fn new(kind: Kind) -> Truth {
        Truth {
            kind,
            requests: Vec::new(),
            sessions: 0,
            files: [None, None],
            saved: [Vec::new(), Vec::new()],
            known: BTreeMap::new(),
        }
    }

    fn next_session(&mut self) -> usize {
        self.sessions += 1;
        self.sessions - 1
    }

    fn copy(&mut self, from: usize, keep: usize) {
        let Some(source) = self.files[from].clone() else {
            return;
        };
        let session = self.next_session();
        let mut lines: Vec<Line> = source.lines.iter().take(keep).copied().collect();
        if self.kind.name == "codex" {
            let now = written_at(self.requests.len()) - MINUTE;
            lines.iter_mut().for_each(|line| line.at = now);
        }
        self.files[1 - from] = Some(Log {
            session,
            parent: Some(source.session),
            part: 0,
            tip: lines.last().map(|line| line.request),
            lines,
            ..source
        });
    }

    fn edit(&mut self, edit: Edit) {
        match edit {
            Edit::Add(file) => {
                if self.requests.len() >= MOST_REQUESTS {
                    return;
                }
                let request = self.requests.len();
                if self.files[file].is_none() {
                    let session = self.next_session();
                    self.files[file] = Some(Log {
                        session,
                        parent: None,
                        part: 0,
                        place: 0,
                        header: 0,
                        width: 0,
                        lines: Vec::new(),
                        tip: None,
                    });
                }
                let log = self.files[file].as_mut().expect("a file");
                log.lines.push(Line {
                    request,
                    at: written_at(request),
                });
                let before = log.tip.replace(request);
                let session = log.session;
                self.requests.push(Request { before, session });
            }
            Edit::CopyWhole(from) => self.copy(from, usize::MAX),
            Edit::CopyPart(from, keep) => self.copy(from, keep),
            Edit::GoOnInNewFile(from) => {
                if let Some(source) = self.files[from].clone() {
                    let earlier = source.lines.iter().rev().nth(1);
                    self.files[1 - from] = Some(Log {
                        part: source.part + 1,
                        place: 0,
                        tip: earlier.map(|line| line.request),
                        lines: Vec::new(),
                        ..source
                    });
                }
            }
            Edit::MoveLine(from) => {
                let line = self.files[from].as_mut().and_then(|log| log.lines.pop());
                if let Some(line) = line {
                    if self.files[1 - from].is_none() {
                        self.copy(from, 0);
                    }
                    let target = self.files[1 - from].as_mut().expect("the other file");
                    target.lines.push(line);
                }
            }
            Edit::PutBack(file) => {
                while let Some(saved) = self.saved[file].pop() {
                    if self.files[file].as_ref() != Some(&saved) {
                        self.files[file] = Some(saved);
                        break;
                    }
                }
            }
            Edit::Delete(file) => self.files[file] = None,
            Edit::Shorten(file, _)
            | Edit::Move(file)
            | Edit::DropFirst(file, _)
            | Edit::DropOne(file, _)
            | Edit::Rewrite(file)
            | Edit::Header(file)
            | Edit::Times(file) => {
                if let Some(log) = self.files[file].as_mut() {
                    Self::change(log, edit);
                }
            }
        }
    }

    fn change(log: &mut Log, edit: Edit) {
        match edit {
            Edit::Shorten(_, count) => log.lines.truncate(log.lines.len().saturating_sub(count)),
            Edit::DropFirst(_, count) => {
                log.lines.drain(..count.min(log.lines.len()));
            }
            Edit::DropOne(_, at) => {
                if !log.lines.is_empty() {
                    log.lines.remove(at % log.lines.len());
                }
            }
            Edit::Move(_) => log.place += 1,
            Edit::Rewrite(_) => log.width += 7,
            Edit::Header(_) => log.header += 1,
            Edit::Times(_) => log.lines.iter_mut().for_each(|line| line.at = -MINUTE),
            _ => {}
        }
    }

    fn covered_by_totals(&self, log: &Log) -> Vec<(usize, i64)> {
        let mut covered = Vec::new();
        if self.kind.name != "codex" {
            return covered;
        }
        for pair in log.lines.windows(2) {
            let mut before = self.requests[pair[1].request].before;
            while let Some(request) = before.filter(|request| *request != pair[0].request) {
                covered.push((request, pair[1].at));
                before = self.requests[request].before;
            }
        }
        covered
    }

    fn learn(&mut self, lab: &Lab, whole: bool) {
        let mut seen: Vec<(usize, i64, usize, bool)> = Vec::new();
        for log in self.files.iter().flatten() {
            seen.extend(
                log.lines
                    .iter()
                    .map(|line| (line.request, line.at, log.session, true)),
            );
            seen.extend(
                self.covered_by_totals(log)
                    .into_iter()
                    .map(|(request, at)| (request, at, log.session, false)),
            );
        }
        for (request, at, session, _) in &seen {
            let known = self.known.entry(*request).or_default();
            if !known.sure {
                known.hours.insert((lab.at + at).div_euclid(HOUR) * HOUR);
                known.sessions.insert(*session);
            }
        }
        if whole {
            for (request, _, _, shown) in seen {
                if shown && let Some(known) = self.known.get_mut(&request) {
                    known.sure = true;
                }
            }
            for (file, log) in self.files.iter().enumerate() {
                self.saved[file].extend(log.clone());
            }
        }
    }

    fn total_before(&self, request: usize) -> (u64, u64) {
        let (mut tokens, mut count) = (0, 0);
        let mut at = Some(request);
        while let Some(request) = at {
            tokens += WORTH.pow(request as u32);
            count += 1;
            at = self.requests[request].before;
        }
        (tokens, count)
    }

    fn session_name(&self, session: usize) -> String {
        match self.kind.name {
            "omp" => format!("2026-12-17T10-00-00_s-{session}"),
            "muse" => format!("session-{session}"),
            _ => format!("aaaaaaaa-0000-0000-0000-{session:012}"),
        }
    }

    fn session_key(&self, session: usize) -> String {
        aac_usage::util::session_key(self.kind.name, Some(&self.session_name(session)))
            .expect("a session key")
    }

    fn path(&self, lab: &Lab, log: &Log) -> PathBuf {
        let name = self.session_name(log.session);
        let place = log.place;
        let relative = match self.kind.name {
            "claude" => format!(".claude/projects/-home-u-proj{place}/{name}.jsonl"),
            "codex" => {
                let file = format!("rollout-2026-12-01T00-00-{:02}-{name}.jsonl", log.part);
                match place % 2 {
                    1 => format!(".codex/archived_sessions/{file}"),
                    _ => format!(".codex/sessions/2026/12/01/{file}"),
                }
            }
            "omp" => format!(".omp/agent/sessions/project{place}/{name}.jsonl"),
            "muse" => format!(".local/share/muse/sessions/{name}/session.jsonl"),
            _ => format!(".vibe/logs/session/unified/{name}/journal/0000000000000001.jsonl"),
        };
        lab.root.join(relative)
    }

    fn head(&self, lab: &Lab, log: &Log) -> String {
        let name = self.session_name(log.session);
        let started = iso(lab, 0);
        let lines = match self.kind.name {
            "claude" => vec![
                json!({"type": "user", "timestamp": started, "cwd": "/home/u/proj",
                "sessionId": name, "message": {"role": "user", "content": format!("x{}", log.header)}}),
            ],
            "codex" => std::iter::once(log.session)
                .chain(log.parent)
                .map(|session| {
                    json!({"timestamp": started, "type": "session_meta",
                        "payload": {"id": self.session_name(session), "model_provider": "openai",
                            "cli_version": format!("0.{}", log.header), "cwd": "/home/u/p"}})
                })
                .collect(),
            "omp" => vec![
                json!({"type": "session", "timestamp": started, "cwd": "/home/u/proj",
                "id": name, "title": format!("t{}", log.header)}),
            ],
            _ => Vec::new(),
        };
        lines.iter().map(|line| line.to_string() + "\n").collect()
    }

    fn line(&self, lab: &Lab, log: &Log, line: Line) -> String {
        let at = iso(lab, line.at);
        let request = line.request;
        let input = WORTH.pow(request as u32);
        let wide = "x".repeat(log.width + 1);
        let lines = match self.kind.name {
            "claude" => {
                let answer = json!({"type": "assistant", "timestamp": at,
                    "sessionId": self.session_name(log.session), "cwd": "/home/u/proj",
                    "requestId": format!("r-{request}"),
                    "message": {"id": format!("msg-{request}"), "model": "claude-opus-5-5", "content": wide,
                        "usage": {"input_tokens": input, "output_tokens": 1}}});
                vec![answer; 1 + request % 2]
            }
            "codex" => {
                let usage = |input: u64, output: u64| {
                    json!({"input_tokens": input, "cached_input_tokens": 0, "cache_write_input_tokens": 0,
                        "output_tokens": output, "reasoning_output_tokens": 0, "total_tokens": input + output})
                };
                let (total, count) = self.total_before(request);
                let counted = json!({"timestamp": at, "type": "event_msg",
                    "payload": {"type": "token_count", "info": {
                        "total_token_usage": usage(total, count), "last_token_usage": usage(input, 1)}}});
                let thread = self.session_name(self.requests[request].session);
                let mut lines = vec![
                    json!({"timestamp": at, "type": "turn_context", "payload": {"model": "gpt-6.1-sol", "summary": wide}}),
                    json!({"timestamp": at, "type": "token_usage_record", "payload": {
                        "thread_id": thread, "session_id": thread, "turn_id": format!("turn-{request}"),
                        "root_turn_id": format!("turn-{request}"), "response_id": format!("resp-{request}"),
                        "model": "gpt-6.1-sol", "usage": usage(input, 1),
                        "turn_token_usage": usage(input, 1), "thread_token_usage": usage(total, count)}}),
                ];
                lines.extend(vec![counted; 1 + request % 2]);
                lines
            }
            "omp" => vec![
                json!({"type": "message", "id": format!("turn-{request}"), "timestamp": at,
                "message": {"role": "assistant", "model": "test-model", "content": wide,
                    "timestamp": lab.at + written_at(request), "responseId": format!("resp-{request}"),
                    "usage": {"input": input, "output": 1, "cacheRead": 0, "cacheWrite": 0}}}),
            ],
            "muse" => vec![json!({"recorded_at": lab.at + line.at, "note": wide,
                "payload": {"event": {"kind": "model_completed", "model": "fixture-model",
                    "usage": {"input_tokens": input, "output_tokens": 1,
                        "cache_read_tokens": 0, "cache_write_tokens": 0}}}})],
            _ => vec![
                json!({"type": "core_input", "sequence": request, "note": wide, "payload": {"input": {
                "command": {"action_id": format!("a-{request}"), "type": "generate", "result": {"usage": {
                    "input_tokens": input, "output_tokens": 1, "cached_input_tokens": 0,
                    "cache_write_tokens": 0, "reasoning_tokens": 0, "total_tokens": input + 1}}},
                "determinism": {"random_seed": 0, "time_unix_ms": lab.at + line.at},
                "input_id": format!("in-{request}"), "protocol_version": 1}}}),
            ],
        };
        lines.iter().map(|line| line.to_string() + "\n").collect()
    }

    fn vibe_meta(&self, lab: &Lab, log: &Log) -> String {
        json!({"session_id": self.session_name(log.session), "start_time": iso(lab, 0),
            "title": format!("t{}", log.header), "environment": {"working_directory": "/home/u/work"},
            "config": {"active_model": "devstral-3", "model_name": "devstral-3"}})
        .to_string()
    }
}

fn iso(lab: &Lab, at: i64) -> String {
    aac_num::ecma::to_iso_string(lab.at + at).expect("iso")
}

#[derive(Default)]
struct Disk {
    files: BTreeMap<PathBuf, String>,
}

impl Disk {
    fn put(&mut self, lab: &Lab, truth: &Truth) {
        let mut wanted = BTreeMap::new();
        for log in truth.files.iter().flatten() {
            let path = truth.path(lab, log);
            if truth.kind.name == "vibe" {
                let folder = path.parent().and_then(Path::parent).expect("folder");
                wanted.insert(folder.join("meta.json"), truth.vibe_meta(lab, log));
            }
            let text = log
                .lines
                .iter()
                .map(|line| truth.line(lab, log, *line))
                .collect::<String>();
            wanted.insert(path, truth.head(lab, log) + &text);
        }
        let gone: Vec<PathBuf> = self
            .files
            .keys()
            .filter(|path| !wanted.contains_key(*path))
            .cloned()
            .collect();
        for old in gone {
            let held = self.files.remove(&old).expect("a held file");
            let moved = wanted
                .iter()
                .find(|(path, text)| !self.files.contains_key(*path) && **text == held)
                .map(|(path, _)| path.clone());
            match moved {
                Some(path) => {
                    std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
                    std::fs::rename(&old, &path).expect("move");
                    self.files.insert(path, held);
                }
                None => std::fs::remove_file(&old).expect("delete"),
            }
        }
        for (path, text) in wanted {
            std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
            match self
                .files
                .get(&path)
                .and_then(|held| text.strip_prefix(held.as_str()))
            {
                Some("") => {}
                Some(rest) => lab.append(&path, rest),
                None => lab.write(&path, &text),
            }
            self.files.insert(path, text);
        }
    }
}

#[derive(Default)]
struct View {
    hours: BTreeMap<i64, u64>,
    sessions: BTreeMap<String, u64>,
    requests: u64,
}

fn page(lab: &Lab) -> View {
    let query = json!({"fromMs": lab.cutoff(), "toMs": lab.now + HOUR, "sessionSample": 2000});
    let answer =
        aac_store::ops::call(&lab.store, "activityRange", &query.to_string()).expect("range");
    let mut view = View::default();
    for row in answer["rows"].as_array().expect("rows") {
        *view
            .hours
            .entry(row[0].as_i64().expect("hour"))
            .or_default() += row[5].as_u64().expect("input");
        view.requests += row[12].as_u64().expect("requests");
    }
    for session in answer["sessions"]["sample"].as_array().expect("sessions") {
        let tokens = session["parts"]
            .as_array()
            .expect("parts")
            .iter()
            .map(|part| part["inputTokens"].as_u64().expect("input"))
            .sum::<u64>();
        let key = session["sessionKey"].as_str().expect("key").to_owned();
        *view.sessions.entry(key).or_default() += tokens;
    }
    view
}

fn days(lab: &Lab) -> std::ops::RangeInclusive<u32> {
    (lab.cutoff() / DAY) as u32..=(lab.now / DAY) as u32 + 1
}

fn records(lab: &Lab) -> View {
    let names = {
        let logs = lab.store.lock_logs().expect("logs");
        let both = [LogId::Readings, LogId::Ledger].map(|id| logs.peek(id));
        totals::RecordNames::read(&both).expect("names")
    };
    let mut view = View::default();
    let filed = lab.store.with_db(|db| {
        for day in days(lab) {
            for record in totals::day_records(&**db, day, "ubuntu", lab.kind)? {
                let filed = names.filed("ubuntu", lab.kind, &record);
                let hour = (filed.at as i64).div_euclid(HOUR) * HOUR;
                *view.hours.entry(hour).or_default() += record.i;
                let session = filed.session.unwrap_or_default();
                *view.sessions.entry(session).or_default() += record.i;
                view.requests += 1;
            }
        }
        Ok(())
    });
    filed.expect("records");
    view
}

fn rows_unlike_records(lab: &Lab) -> usize {
    lab.store
        .with_db(|db| totals::rows_unlike_records(&**db, days(lab)))
        .expect("compare")
        .len()
}

fn counted<K: Clone + Ord>(sums: &BTreeMap<K, u64>) -> BTreeMap<usize, Vec<(K, u64)>> {
    let mut counted: BTreeMap<usize, Vec<(K, u64)>> = BTreeMap::new();
    for (place, worth) in sums {
        let (mut rest, mut request) = (*worth, 0);
        while rest > 0 {
            if rest % WORTH > 0 {
                counted
                    .entry(request)
                    .or_default()
                    .push((place.clone(), rest % WORTH));
            }
            rest /= WORTH;
            request += 1;
        }
    }
    counted
}

impl Truth {
    fn faults(&self, lab: &Lab, view: &View) -> Vec<String> {
        let hours = counted(&view.hours);
        let sessions = counted(&view.sessions);
        let mut faults = Vec::new();
        let last = hours
            .keys()
            .chain(sessions.keys())
            .copied()
            .max()
            .map_or(0, |last| last + 1);
        for request in 0..last.max(self.requests.len()) {
            let known = self.known.get(&request);
            let sure = known.is_some_and(|known| known.sure);
            let places = hours.get(&request).map_or(&[][..], Vec::as_slice);
            let times: u64 = places.iter().map(|(_, times)| times).sum();
            if times > 1 {
                faults.push(format!("request {request} counts {times} times"));
            } else if times == 0 && sure {
                faults.push(format!("request {request} is missing"));
            } else if times == 1 && known.is_none_or(|known| !known.hours.contains(&places[0].0)) {
                let hour = (places[0].0 - lab.at.div_euclid(HOUR) * HOUR) / HOUR;
                faults.push(format!(
                    "request {request} stands in the wrong hour ({hour:+})"
                ));
            }
            let named = sessions.get(&request).map_or(&[][..], Vec::as_slice);
            let named_times: u64 = named.iter().map(|(_, times)| times).sum();
            if named_times > 1 {
                faults.push(format!(
                    "request {request} counts {named_times} times in the sessions"
                ));
            } else if named_times == 0 && sure {
                faults.push(format!("request {request} is missing in the sessions"));
            } else if named_times == 1
                && known.is_none_or(|known| {
                    !known
                        .sessions
                        .iter()
                        .any(|session| self.session_key(*session) == named[0].0)
                })
            {
                faults.push(format!("request {request} stands under another session"));
            }
        }
        let times: u64 = hours.values().flatten().map(|(_, times)| times).sum();
        let certain = hours
            .iter()
            .filter(|(request, _)| self.known.get(request).is_some_and(|known| known.sure))
            .count() as u64;
        if faults.is_empty() && !(certain..=times).contains(&view.requests) {
            faults.push(format!("{} requests are shown for {times}", view.requests));
        }
        faults
    }
}

fn read(lab: &Lab, read: Read) -> Result<bool, String> {
    match read {
        Read::Lost => {
            lab.answer_is_lost.set(true);
            lab.scan(true);
            lab.answer_is_lost.set(false);
            Ok(false)
        }
        Read::Cut { lines, parts } => {
            for _ in 0..parts {
                if !lab.unfinished(&lab.scan_lines(true, Some(lines))) {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        Read::Whole => {
            for _ in 0..8 {
                if !lab.unfinished(&lab.scan(true)) {
                    return Ok(true);
                }
            }
            Err("still reading after eight whole scans".into())
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Outcome {
    page: Option<(usize, Vec<String>)>,
    records: Option<(usize, Vec<String>)>,
    rows_unlike_records: Option<(usize, usize)>,
}

impl Outcome {
    fn is_right(&self) -> bool {
        self.page.is_none() && self.rows_unlike_records.is_none()
    }
}

fn run(kind: Kind, order: &[Step]) -> Outcome {
    let lab = Lab::of(kind.name);
    let mut truth = Truth::new(kind);
    let mut disk = Disk::default();
    let mut outcome = Outcome::default();
    for (at, step) in order.iter().enumerate() {
        for edit in step.edits.iter().filter(|edit| kind.has(**edit)) {
            truth.edit(*edit);
        }
        disk.put(&lab, &truth);
        let whole = match read(&lab, step.read) {
            Ok(arrived) => arrived,
            Err(reason) => {
                outcome.page.get_or_insert((at, vec![reason]));
                return outcome;
            }
        };
        truth.learn(&lab, whole);
        let shown = truth.faults(&lab, &page(&lab));
        if !shown.is_empty() {
            outcome.page.get_or_insert((at, shown));
        }
        let recorded = truth.faults(&lab, &records(&lab));
        if !recorded.is_empty() {
            outcome.records.get_or_insert((at, recorded));
        }
        let unlike = rows_unlike_records(&lab);
        if unlike > 0 {
            outcome.rows_unlike_records.get_or_insert((at, unlike));
        }
        if outcome.page.is_some() && outcome.records.is_some() {
            return outcome;
        }
    }
    outcome
}

fn shortest(kind: Kind, mut order: Vec<Step>, wrong: fn(&Outcome) -> bool) -> Vec<Step> {
    loop {
        let mut fewer = Vec::new();
        for at in 0..order.len() {
            let mut without = order.clone();
            without.remove(at);
            fewer.push(without);
            for edit in 0..order[at].edits.len() {
                let mut without = order.clone();
                without[at].edits.remove(edit);
                fewer.push(without);
            }
        }
        match fewer.into_iter().find(|order| wrong(&run(kind, order))) {
            Some(found) => order = found,
            None => return order,
        }
    }
}

struct Question {
    name: &'static str,
    examples: usize,
    wrong: fn(&Outcome) -> bool,
}

fn every_order_counts_once(kind: Kind) {
    let next = AtomicU64::new(0);
    let found = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(2, usize::from) {
            scope.spawn(|| {
                loop {
                    let seed = next.fetch_add(1, Ordering::Relaxed);
                    if seed >= ORDERS {
                        return;
                    }
                    let outcome = run(kind, &Dice::order(kind, seed));
                    found.lock().expect("found").push((seed, outcome));
                }
            });
        }
    });
    let mut found = found.into_inner().expect("found");
    found.sort_by_key(|(seed, _)| *seed);
    let views = [
        Question {
            name: "the page is wrong",
            examples: 1,
            wrong: |outcome| outcome.page.is_some(),
        },
        Question {
            name: "its rows differ from the records",
            examples: 1,
            wrong: |outcome| outcome.rows_unlike_records.is_some(),
        },
        Question {
            name: "the records under their first time and session are wrong",
            examples: 3,
            wrong: |outcome| outcome.records.is_some(),
        },
        Question {
            name: "those records are wrong and the page is right",
            examples: 1,
            wrong: |outcome| outcome.records.is_some() && outcome.page.is_none(),
        },
    ];
    let mut told = String::new();
    for Question {
        name,
        examples,
        wrong,
    } in views
    {
        let seeds: Vec<u64> = found
            .iter()
            .filter(|(_, outcome)| wrong(outcome))
            .map(|(seed, _)| *seed)
            .collect();
        told += &format!("\n{name} in {} of {ORDERS} orders", seeds.len());
        for seed in seeds.iter().take(examples) {
            let order = shortest(kind, Dice::order(kind, *seed), wrong);
            told += &format!(
                "\n  order {seed}, shortened: {order:?}\n    {:?}",
                run(kind, &order)
            );
        }
    }
    assert!(
        found.iter().all(|(_, outcome)| outcome.is_right()),
        "{} with {} file(s):{told}",
        kind.name,
        kind.files,
    );
}

macro_rules! orders {
    ($($test:ident: $name:literal, $files:literal, $lines:ident;)*) => {$(
        #[test]
        fn $test() {
            every_order_counts_once(Kind { name: $name, files: $files, lines: Lines::$lines });
        }
    )*};
}

orders! {
    one_claude_file_counts_every_request_once: "claude", 1, Kept;
    two_claude_files_count_every_request_once: "claude", 2, Kept;
    one_claude_file_written_anew_counts_every_request_once: "claude", 1, WrittenAnew;
    two_claude_files_written_anew_count_every_request_once: "claude", 2, WrittenAnew;
    one_codex_file_counts_every_request_once: "codex", 1, Kept;
    two_codex_files_count_every_request_once: "codex", 2, Kept;
    one_codex_file_written_anew_counts_every_request_once: "codex", 1, WrittenAnew;
    two_codex_files_written_anew_count_every_request_once: "codex", 2, WrittenAnew;
    one_omp_file_counts_every_request_once: "omp", 1, Kept;
    two_omp_files_count_every_request_once: "omp", 2, Kept;
    one_omp_file_written_anew_counts_every_request_once: "omp", 1, WrittenAnew;
    two_omp_files_written_anew_count_every_request_once: "omp", 2, WrittenAnew;
    one_muse_file_counts_every_request_once: "muse", 1, Kept;
    two_muse_files_count_every_request_once: "muse", 2, Kept;
    one_muse_file_written_anew_counts_every_request_once: "muse", 1, WrittenAnew;
    two_muse_files_written_anew_count_every_request_once: "muse", 2, WrittenAnew;
    one_vibe_file_counts_every_request_once: "vibe", 1, Kept;
    two_vibe_files_count_every_request_once: "vibe", 2, Kept;
    one_vibe_file_written_anew_counts_every_request_once: "vibe", 1, WrittenAnew;
    two_vibe_files_written_anew_count_every_request_once: "vibe", 2, WrittenAnew;
}

fn counts_once(name: &'static str, order: &[Step]) {
    let kind = Kind {
        name,
        files: 2,
        lines: Lines::WrittenAnew,
    };
    let outcome = run(kind, order);
    assert!(outcome.is_right(), "{name}: {order:?}\n{outcome:?}");
}

#[test]
fn a_codex_turn_left_out_before_a_new_header_is_not_replaced_by_its_neighbour() {
    let five = [Edit::Add(0); 5];
    for lines in [1, 3, 4] {
        counts_once(
            "codex",
            &[
                step(&five),
                step(&[Edit::Times(0), Edit::DropOne(0, 1)]),
                cut(&[Edit::Header(0)], lines, 40),
                step(&[]),
            ],
        );
    }
    counts_once(
        "codex",
        &[
            step(&five),
            step(&[Edit::Times(0)]),
            step(&[Edit::Header(0)]),
        ],
    );
}

#[test]
fn an_omp_request_removed_in_one_file_and_written_to_another_counts_once() {
    counts_once(
        "omp",
        &[
            step(&[Edit::Add(0)]),
            step(&[Edit::Shorten(0, 1)]),
            step(&[Edit::PutBack(0), Edit::MoveLine(0)]),
        ],
    );
    counts_once(
        "omp",
        &[
            step(&[Edit::Add(0), Edit::Add(0)]),
            step(&[Edit::MoveLine(0)]),
        ],
    );
}

#[test]
fn a_claude_request_moved_during_a_cut_scan_does_not_hold_up_the_tool() {
    counts_once(
        "claude",
        &[
            step(&[Edit::Add(0), Edit::Add(0), Edit::Add(1)]),
            cut(&[Edit::MoveLine(0)], 1, 1),
            step(&[Edit::Delete(0)]),
            step(&[Edit::Add(1)]),
        ],
    );
    counts_once(
        "claude",
        &[
            step(&[Edit::Add(0), Edit::Add(0), Edit::Add(1)]),
            step(&[Edit::MoveLine(0)]),
            step(&[Edit::Delete(0)]),
            step(&[Edit::Add(1)]),
        ],
    );
}

#[test]
fn a_codex_turn_rolled_back_after_its_reading_is_not_counted_again_with_the_next_one() {
    counts_once(
        "codex",
        &[
            step(&[Edit::Add(0), Edit::Add(0), Edit::Add(0)]),
            step(&[Edit::Shorten(0, 1)]),
            step(&[Edit::Add(0)]),
            step(&[Edit::Add(0)]),
        ],
    );
    counts_once(
        "codex",
        &[
            step(&[Edit::Add(0), Edit::Add(0), Edit::Add(0)]),
            step(&[Edit::Add(0)]),
            step(&[Edit::Add(0)]),
        ],
    );
}

fn shown(lab: &Lab) -> (u64, u64) {
    let view = page(lab);
    assert_eq!(
        view.hours.values().sum::<u64>(),
        view.sessions.values().sum::<u64>(),
        "the hours and the sessions agree"
    );
    (view.hours.values().sum(), view.requests)
}

#[test]
fn a_resumed_claude_session_counts_once_and_two_equal_sessions_count_twice() {
    let sessions = [
        "aaaaaaaa-0000-0000-0000-000000000001",
        "aaaaaaaa-0000-0000-0000-000000000002",
    ];
    for (second_id, expected) in [("msg-1", (37, 1)), ("msg-2", (74, 2))] {
        let lab = Lab::of("claude");
        let folder = lab.dir(".claude/projects/-home-u-proj");
        for (session, id) in sessions.iter().zip(["msg-1", second_id]) {
            lab.write(
                &folder.join(format!("{session}.jsonl")),
                &lab.claude(session, id, 37, 0),
            );
            lab.scan(true);
        }
        assert_eq!(shown(&lab), expected, "the second file holds {second_id}");
    }
}

#[test]
fn a_codex_child_with_its_parents_lines_counts_once_and_two_equal_first_turns_count_twice() {
    let sessions = [
        "aaaaaaaa-0000-0000-0000-000000000001",
        "aaaaaaaa-0000-0000-0000-000000000002",
    ];
    for (parent_lines_at, expected) in [(Some(0), (37, 1)), (Some(2), (37, 1)), (None, (74, 2))] {
        let lab = Lab::of("codex");
        lab.write(
            &lab.codex_path(sessions[0]),
            &lab.codex(sessions[0], &[(0, 37)]),
        );
        lab.scan(true);
        let second = match parent_lines_at {
            Some(hour) => lab.codex(sessions[1], &[]) + &lab.codex(sessions[0], &[(hour, 37)]),
            None => lab.codex(sessions[1], &[(0, 37)]),
        };
        lab.write(&lab.codex_path(sessions[1]), &second);
        lab.scan(true);
        assert_eq!(
            shown(&lab),
            expected,
            "the parent's lines stand in the child at hour {parent_lines_at:?}"
        );
    }
}

#[test]
fn an_omp_fork_counts_once_and_two_requests_in_one_millisecond_count_twice() {
    let lab = Lab::of("omp");
    let folder = lab.sessions("project");
    let head = |id: &str| {
        json!({"type": "session", "id": id, "timestamp": lab.iso(0), "cwd": "/home/u/p"})
            .to_string()
            + "\n"
    };
    let request = lab.record(37, "turn-1", 0, 0);
    lab.write(
        &folder.join("2026-12-17T10-00-00_one.jsonl"),
        &(head("one") + &request),
    );
    lab.scan(true);
    assert_eq!(shown(&lab), (37, 1));
    lab.write(
        &folder.join("2026-12-17T11-00-00_two.jsonl"),
        &(head("two") + &request),
    );
    lab.scan(true);
    assert_eq!(shown(&lab), (37, 1), "the fork holds the same request");
    lab.write(
        &folder.join("2026-12-17T12-00-00_three.jsonl"),
        &(head("three") + &lab.record(37, "turn-2", 0, 0)),
    );
    lab.scan(true);
    assert_eq!(
        shown(&lab),
        (74, 2),
        "another request in the same millisecond"
    );
}

#[test]
fn a_lost_answer_comes_again_and_an_answer_that_came_is_not_counted_again() {
    for name in ["claude", "codex", "omp", "muse", "vibe"] {
        counts_once(
            name,
            &[
                step(&[Edit::Add(0)]),
                Step {
                    edits: vec![Edit::Add(0), Edit::Add(0)],
                    read: Read::Lost,
                },
                step(&[]),
            ],
        );
        counts_once(
            name,
            &[step(&[Edit::Add(0), Edit::Add(0)]), step(&[]), step(&[])],
        );
    }
}

#[test]
fn an_answer_lost_while_a_file_is_deleted_does_not_hold_up_the_tool() {
    let lost = |edits: &[Edit]| Step {
        edits: edits.to_vec(),
        read: Read::Lost,
    };
    for name in ["claude", "codex", "omp"] {
        for gone in [Edit::Delete(1), Edit::Move(1)] {
            counts_once(
                name,
                &[
                    step(&[Edit::Add(0), Edit::Add(1)]),
                    lost(&[gone]),
                    step(&[Edit::Add(0)]),
                ],
            );
            counts_once(
                name,
                &[
                    step(&[Edit::Add(0), Edit::Add(1)]),
                    step(&[gone]),
                    step(&[Edit::Add(0)]),
                ],
            );
        }
    }
}

#[test]
fn a_shortened_vibe_log_keeps_its_usage_and_adds_only_the_new_request() {
    counts_once(
        "vibe",
        &[
            step(&[Edit::Add(0), Edit::Add(0), Edit::Add(0)]),
            step(&[Edit::DropFirst(0, 2)]),
            step(&[Edit::Add(0)]),
        ],
    );
    counts_once(
        "vibe",
        &[
            step(&[Edit::Add(0), Edit::Add(0), Edit::Add(0)]),
            step(&[Edit::Add(0)]),
        ],
    );
}
