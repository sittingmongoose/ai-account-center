use super::recent::{CardFiles, WriterFolders};
use super::{
    MISSING_GRACE_MS, PERSISTENT_LISTING_ERROR, PERSISTENT_SHARE_ERROR, Problem, SEQ_WENT_BACK, ShareFs,
    TransientMisses, compare, folder_row_problem, is_missing, is_transient, sha256_hex, share_local_path, showable,
    stat_key,
};
use crate::validate::is_writer_name;
use indexmap::IndexMap;
use serde_json::{Map, Value as Json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub struct Limits {
    pub writers: usize,
    pub cards: usize,
    pub bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            writers: 1000,
            cards: 10_000,
            bytes: 64 * 1024 * 1024,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SeenReport {
    pub file: String,
    pub writer: String,
    pub doc: std::sync::Arc<Json>,
    pub sha256: String,
    pub first_seen_at: u64,
    pub written_at_ms: i64,
    pub problem: Option<Problem>,
}

#[derive(Clone, Debug)]
struct Entry {
    kind: &'static str,
    writer: String,
    stat_key: String,
    good: Option<Arc<SeenReport>>,
    problem: Option<Problem>,
    missing_since: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct AgentReportsState {
    pub root: String,
    pub state: &'static str,
    pub scanned_at: Option<u64>,
    pub complete: bool,
    pub threads: Vec<Arc<SeenReport>>,
    pub tasks: Vec<Arc<SeenReport>>,
    pub cards: Vec<Arc<SeenReport>>,
    pub problems: Vec<Problem>,
    pub boards: Map<String, Json>,
}

pub struct AgentReportsReader {
    root: PathBuf,
    limits: Limits,
    entries: IndexMap<String, Entry>,
    folder_problems: IndexMap<String, Problem>,
    boards: Map<String, Json>,
    board_paths: Vec<(String, Option<PathBuf>)>,
    state: &'static str,
    scanned_at: Option<u64>,
    complete: bool,
    scan_partial: bool,
    scan_bytes: u64,
    over_bytes: u64,
    over_cards: u64,
    misses: TransientMisses,
    listing_misses: TransientMisses,
    writers: WriterFolders,
    card_files: CardFiles<String>,
}

impl AgentReportsReader {
    pub fn new(root: PathBuf, limits: Limits) -> Self {
        Self {
            root,
            limits,
            entries: IndexMap::new(),
            folder_problems: IndexMap::new(),
            boards: Map::new(),
            board_paths: Vec::new(),
            state: "missing",
            scanned_at: None,
            complete: false,
            scan_partial: false,
            scan_bytes: 0,
            over_bytes: 0,
            over_cards: 0,
            misses: TransientMisses::default(),
            listing_misses: TransientMisses::default(),
            writers: WriterFolders::default(),
            card_files: CardFiles::default(),
        }
    }

    pub fn scanned_at(&self) -> Option<u64> {
        self.scanned_at
    }

    pub fn complete(&self) -> bool {
        self.complete
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn set_problem(
        &mut self,
        rel: &str,
        kind: &'static str,
        writer: &str,
        reason: &str,
        stat_key: &str,
        since: u64,
    ) -> bool {
        let mut entry = self.entries.get(rel).cloned().unwrap_or(Entry {
            kind,
            writer: writer.to_string(),
            stat_key: String::new(),
            good: None,
            problem: None,
            missing_since: None,
        });
        let changed = entry.problem.as_ref().map(|p| p.reason.as_str()) != Some(reason);
        if changed {
            entry.problem = Some(Problem {
                file: rel.to_string(),
                reason: reason.to_string(),
                since,
            });
        }
        entry.stat_key = stat_key.to_string();
        if changed && let Some(good) = &mut entry.good {
            Arc::make_mut(good).problem = entry.problem.clone();
        }
        self.entries.insert(rel.to_string(), entry);
        changed
    }

    fn transient(&mut self, rel: &str, kind: &'static str, writer: &str, now: u64) -> bool {
        match self.misses.miss(rel, now) {
            None => false,
            Some(since) => self.set_problem(rel, kind, writer, PERSISTENT_SHARE_ERROR, "", since),
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the scan preserves document and file provenance"
    )]
    fn accept(
        &mut self,
        rel: &str,
        kind: &'static str,
        writer: &str,
        doc: Json,
        sha256: String,
        stat_key: &str,
        now: u64,
    ) -> bool {
        let seq = doc["seq"].as_u64().unwrap_or(0);
        let written_at = doc["writtenAt"].as_str().unwrap_or_default();
        let mut entry = self.entries.get(rel).cloned().unwrap_or(Entry {
            kind,
            writer: writer.to_string(),
            stat_key: stat_key.to_string(),
            good: None,
            problem: None,
            missing_since: None,
        });
        if let Some(good) = &entry.good
            && seq < good.doc["seq"].as_u64().unwrap_or(0)
        {
            return self.set_problem(rel, kind, writer, SEQ_WENT_BACK, stat_key, now);
        }
        let had_problem = entry.problem.is_some();
        entry.stat_key = stat_key.to_string();
        entry.problem = None;
        if let Some(good) = &mut entry.good
            && good.sha256 == sha256
        {
            if had_problem {
                Arc::make_mut(good).problem = None;
            }
            self.entries.insert(rel.to_string(), entry);
            return had_problem;
        }
        entry.good = Some(Arc::new(SeenReport {
            file: rel.to_string(),
            writer: writer.to_string(),
            written_at_ms: aac_num::ecma::parse_instant(written_at).unwrap_or(0),
            doc: std::sync::Arc::new(doc),
            sha256,
            first_seen_at: now,
            problem: None,
        }));
        self.entries.insert(rel.to_string(), entry);
        true
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the scan retains bounded read context for each document"
    )]
    fn visit(
        &mut self,
        fs: &dyn ShareFs,
        file: &Path,
        rel: &str,
        kind: &'static str,
        writer: &str,
        card_id: &str,
        seen: &mut HashSet<String>,
        now: u64,
    ) -> bool {
        let cap = match kind {
            "thread" => super::report::THREAD_CAP,
            "tasks" => super::report::TASKS_CAP,
            _ => super::report::CARD_CAP,
        };
        let stat = match fs.stat(file) {
            Ok(stat) => stat,
            Err(error) => {
                seen.insert(rel.to_string());
                self.scan_partial = true;
                if is_transient(&error) {
                    return self.transient(rel, kind, writer, now);
                }
                self.misses.clear(rel);
                return self.set_problem(rel, kind, writer, "could not be read", "", now);
            }
        };
        if !stat.file {
            seen.insert(rel.to_string());
            return self.set_problem(rel, kind, writer, "is not a regular file", "", now);
        }
        let key = stat_key(&stat);
        let within_cap = stat.size <= cap as u64;
        let past_budget = within_cap && self.scan_bytes + stat.size > self.limits.bytes;
        if past_budget && (kind != "card" || self.card_files.is_closed(rel, &key)) {
            self.over_bytes += 1;
            return false;
        }
        if within_cap && !past_budget {
            self.scan_bytes += stat.size;
        }
        seen.insert(rel.to_string());
        if let Some(entry) = self.entries.get(rel)
            && entry.stat_key == key
        {
            if past_budget {
                self.over_cards += 1;
            }
            self.misses.clear(rel);
            return false;
        }
        if stat.size > cap as u64 {
            return self.set_problem(
                rel,
                kind,
                writer,
                &format!("larger than the {} KB cap", cap / 1024),
                &key,
                now,
            );
        }
        let bytes = match fs.read(file, cap) {
            Ok(bytes) => bytes,
            Err(super::ReadError::OverCap) => {
                return self.set_problem(
                    rel,
                    kind,
                    writer,
                    &format!("larger than the {} KB cap", cap / 1024),
                    &key,
                    now,
                );
            }
            Err(super::ReadError::Io(error)) => {
                self.scan_partial = true;
                if is_transient(&error) {
                    return self.transient(rel, kind, writer, now);
                }
                self.misses.clear(rel);
                return self.set_problem(rel, kind, writer, "could not be read", "", now);
            }
        };
        self.misses.clear(rel);
        match super::report::parse_report_file(kind, &bytes, writer, card_id) {
            Err(reason) => {
                if past_budget {
                    self.over_cards += 1;
                }
                self.set_problem(rel, kind, writer, &reason, &key, now)
            }
            Ok((doc, sha256)) => {
                if past_budget && doc["state"] != "open" {
                    seen.remove(rel);
                    self.over_bytes += 1;
                    self.card_files.judge(rel, Some(key.clone()));
                    if !self.entries.contains_key(rel) {
                        return false;
                    }
                } else if past_budget {
                    self.over_cards += 1;
                }
                self.accept(rel, kind, writer, doc, sha256, &key, now)
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the scan distinguishes failure scopes and transient retries"
    )]
    fn listing_failed(
        &mut self,
        name: &str,
        folder: &str,
        error: &std::io::Error,
        seen: &mut HashSet<String>,
        failed_listings: &mut HashSet<String>,
        now: u64,
        folder_problems: &mut IndexMap<String, Problem>,
        before: &IndexMap<String, Problem>,
    ) -> bool {
        self.scan_partial = true;
        let rel = if folder.is_empty() {
            format!("writers/{name}")
        } else {
            format!("writers/{name}/cards")
        };
        let mut reason = Some("folder could not be listed".to_string());
        let mut since = now;
        if is_transient(error) {
            failed_listings.insert(rel.clone());
            match self.listing_misses.miss(&rel, since) {
                None => reason = None,
                Some(first) => {
                    reason = Some(PERSISTENT_LISTING_ERROR.to_string());
                    since = first;
                }
            }
        }
        if let Some(reason) = &reason {
            put_folder_problem(folder_problems, before, &rel, reason, since);
        }
        let prefix = format!("writers/{name}/{folder}");
        let keys: Vec<String> = self
            .entries
            .keys()
            .filter(|key| key.starts_with(&prefix))
            .cloned()
            .collect();
        let mut changed = false;
        for key in keys {
            seen.insert(key.clone());
            if let Some(reason) = &reason {
                let entry = self.entries.get(&key).cloned().expect("listed entry");
                if self.set_problem(&key, entry.kind, &entry.writer, &folder_row_problem(reason), "", since) {
                    changed = true;
                }
            }
        }
        changed
    }

    pub fn scan(&mut self, fs: &dyn ShareFs, now: u64) -> bool {
        let writers_dir = self.root.join("v1").join("writers");
        let mut changed = false;
        self.scan_partial = false;
        self.scan_bytes = 0;
        self.over_bytes = 0;
        self.over_cards = 0;
        let writers = match fs.list(&writers_dir) {
            Ok(writers) => writers,
            Err(error) => {
                self.complete = false;
                if self.scanned_at.is_some() && error.kind() != std::io::ErrorKind::NotFound && is_transient(&error) {
                    return false;
                }
                let next = if is_missing(&error) { "missing" } else { "error" };
                changed = self.state != next;
                self.state = next;
                self.scanned_at = Some(now);
                return changed;
            }
        };
        if self.state != "ok" {
            changed = true;
        }
        self.state = "ok";
        let mut seen = HashSet::new();
        let mut folder_problems = IndexMap::new();
        let before = self.folder_problems.clone();
        let mut failed_listings = HashSet::new();
        let mut names = Vec::new();
        for dirent in &writers {
            let name = &dirent.name;
            if name.starts_with('.') || !dirent.is_dir {
                continue;
            }
            if !is_writer_name(name) {
                if showable(name) {
                    put_folder_problem(
                        &mut folder_problems,
                        &before,
                        &format!("writers/{name}"),
                        "folder name is not a writer name",
                        now,
                    );
                }
                continue;
            }
            names.push(name.clone());
        }
        let asking: HashSet<&str> = self
            .entries
            .values()
            .filter(|entry| entry.kind == "card" && entry.good.as_ref().is_some_and(|good| is_open_card(good)))
            .map(|entry| entry.writer.as_str())
            .collect();
        let kept = self
            .writers
            .select(names.clone(), self.limits.writers, fs, &writers_dir, &asking);
        if kept.len() < names.len() {
            self.scan_partial = true;
            put_folder_problem(
                &mut folder_problems,
                &before,
                "limits/writers",
                &format!(
                    "{} active writers past the limit of {} were not read, apart from their cards; the most recently changed are kept",
                    names.len() - kept.len(),
                    self.limits.writers
                ),
                now,
            );
        }
        let past = self.writers.past_the_limit_with_cards();
        let mut card_files: Vec<String> = Vec::new();
        let mut previous: Option<(&String, bool)> = None;
        for (name, reads_reports) in kept
            .iter()
            .map(|name| (name, true))
            .chain(past.iter().map(|name| (name, false)))
        {
            if let Some((done, was)) = previous.take()
                && changed != was
            {
                self.writers.redate(fs, &writers_dir, done);
            }
            previous = Some((name, changed));
            let base = writers_dir.join(name);
            if reads_reports {
                let listed: HashSet<String> = match fs.list(&base) {
                    Ok(entries) => entries.into_iter().map(|entry| entry.name).collect(),
                    Err(error) => {
                        if self.listing_failed(
                            name,
                            "",
                            &error,
                            &mut seen,
                            &mut failed_listings,
                            now,
                            &mut folder_problems,
                            &before,
                        ) {
                            changed = true;
                        }
                        continue;
                    }
                };
                for (file, kind) in [("thread.json", "thread"), ("tasks.json", "tasks")] {
                    if !listed.contains(file) {
                        continue;
                    }
                    let rel = format!("writers/{name}/{file}");
                    if self.visit(fs, &base.join(file), &rel, kind, name, "", &mut seen, now) {
                        changed = true;
                    }
                }
                if !listed.contains("cards") {
                    continue;
                }
            }
            let mut cards = match fs.list(&base.join("cards")) {
                Ok(cards) => cards,
                Err(error) => {
                    if self.listing_failed(
                        name,
                        "cards/",
                        &error,
                        &mut seen,
                        &mut failed_listings,
                        now,
                        &mut folder_problems,
                        &before,
                    ) {
                        changed = true;
                    }
                    Vec::new()
                }
            };
            cards.sort_by(|a, b| compare(&a.name, &b.name));
            for card in cards {
                if card.name.starts_with('.') || !card.name.ends_with(".json") {
                    continue;
                }
                let rel = format!("writers/{name}/cards/{}", card.name);
                if !showable(&card.name) {
                    continue;
                }
                if !card.is_file {
                    self.scan_partial = true;
                    if self.entries.contains_key(&rel) {
                        seen.insert(rel.clone());
                        self.misses.clear(&rel);
                        if self.set_problem(&rel, "card", name, "is not a regular file", "", now) {
                            changed = true;
                        }
                    } else {
                        put_folder_problem(&mut folder_problems, &before, &rel, "is not a regular file", now);
                    }
                    continue;
                }
                card_files.push(rel);
            }
        }
        if let Some((done, was)) = previous.take()
            && changed != was
        {
            self.writers.redate(fs, &writers_dir, done);
        }
        let reports_dir = self.root.join("v1");
        let listed_cards = card_files.len();
        let read_cards = self.card_files.select(card_files, self.limits.cards, fs, &reports_dir);
        let cards_over = listed_cards - read_cards.len();
        for rel in read_cards {
            let Some((name, id)) = card_of_file(&rel) else { continue };
            let card_changed = self.visit(fs, &reports_dir.join(&rel), &rel, "card", name, id, &mut seen, now);
            changed |= card_changed;
            if card_changed {
                self.card_files.redate(fs, &reports_dir, &rel);
            }
            if seen.contains(&rel) {
                let closed = self
                    .entries
                    .get(rel.as_str())
                    .filter(|entry| entry.problem.is_none())
                    .filter(|entry| entry.good.as_ref().is_some_and(|good| !is_open_card(good)))
                    .map(|entry| entry.stat_key.clone());
                self.card_files.judge(&rel, closed);
            }
        }
        if cards_over > 0 {
            self.scan_partial = true;
            put_folder_problem(
                &mut folder_problems,
                &before,
                "limits/cards",
                &format!(
                    "{cards_over} closed card files past the limit of {} were not read; open and recently changed ones are kept",
                    self.limits.cards
                ),
                now,
            );
        }
        if self.over_bytes > 0 || self.over_cards > 0 {
            self.scan_partial = true;
            let mb = self.limits.bytes / (1024 * 1024);
            let reason = match (self.over_bytes, self.over_cards) {
                (0, cards) => {
                    format!("{cards} open or damaged card files past the limit of {mb} MB were read and kept")
                }
                (files, 0) => format!("{files} files past the limit of {mb} MB were not read"),
                (files, cards) => format!(
                    "{files} files past the limit of {mb} MB were not read; {cards} open or damaged card files were read and kept past it"
                ),
            };
            put_folder_problem(&mut folder_problems, &before, "limits/bytes", &reason, now);
        }
        self.entries.retain(|key, entry| {
            if seen.contains(key) {
                entry.missing_since = None;
                return true;
            }
            let missing_since = *entry.missing_since.get_or_insert(now);
            let retained = now.saturating_sub(missing_since) < MISSING_GRACE_MS;
            changed |= !retained;
            retained
        });
        self.misses.keep_only(&seen);
        self.listing_misses.keep_only(&failed_listings);
        if !same_problems(&self.folder_problems, &folder_problems) {
            changed = true;
        }
        self.folder_problems = folder_problems;
        if changed {
            self.refresh_board_paths();
        }
        if self.stat_boards(fs) {
            changed = true;
        }
        self.scanned_at = Some(now);
        let unseen_card = self
            .entries
            .values()
            .any(|entry| entry.kind == "card" && entry.problem.is_some() && entry.good.is_none());
        self.complete = !self.scan_partial && !unseen_card;
        changed
    }

    fn refresh_board_paths(&mut self) {
        let mut paths: Vec<String> = Vec::new();
        let mut push = |path: &str| {
            if !paths.iter().any(|held| held == path) {
                paths.push(path.to_string());
            }
        };
        for entry in self.entries.values() {
            if entry.kind == "tasks"
                && let Some(row) = &entry.good
                && let Some(board) = row.doc["board"].as_str()
            {
                push(board);
            }
        }
        for entry in self.entries.values() {
            if entry.kind != "thread" {
                continue;
            }
            let Some(row) = &entry.good else { continue };
            if let Some(links) = row.doc["links"].as_array() {
                for link in links {
                    if link["label"]
                        .as_str()
                        .is_some_and(|label| label.to_ascii_lowercase().contains("board"))
                        && let Some(path) = link["path"].as_str()
                    {
                        push(path);
                    }
                }
            }
        }
        self.board_paths = paths
            .into_iter()
            .map(|given| {
                let local = share_local_path(&given, &self.root);
                (given, local)
            })
            .collect();
    }

    fn stat_boards(&mut self, fs: &dyn ShareFs) -> bool {
        let mut next = Map::new();
        for (given, local) in &self.board_paths {
            let mtime = local
                .as_ref()
                .and_then(|local| fs.stat(local).ok().filter(|stat| stat.file).map(|stat| stat.mtime_ms));
            next.insert(given.clone(), mtime.map(Json::from).unwrap_or(Json::Null));
        }
        let changed =
            next.len() != self.boards.len() || next.iter().any(|(key, value)| self.boards.get(key) != Some(value));
        self.boards = next;
        changed
    }

    pub fn snapshot(&self) -> AgentReportsState {
        let mut problems: Vec<Problem> = self
            .entries
            .values()
            .filter_map(|entry| entry.problem.clone())
            .chain(self.folder_problems.values().cloned())
            .collect();
        problems.sort_by(|a, b| compare(&a.file, &b.file));
        let mut threads = Vec::new();
        let mut tasks = Vec::new();
        let mut cards = Vec::new();
        for entry in self.entries.values() {
            let Some(good) = &entry.good else { continue };
            match entry.kind {
                "thread" => threads.push(good.clone()),
                "tasks" => tasks.push(good.clone()),
                _ => cards.push(good.clone()),
            }
        }
        AgentReportsState {
            root: self.root.to_string_lossy().into_owned(),
            state: self.state,
            scanned_at: self.scanned_at,
            complete: self.complete,
            threads,
            tasks,
            cards,
            problems,
            boards: self.boards.clone(),
        }
    }

    pub fn read_card_now(&self, fs: &dyn ShareFs, card_id: &str) -> Result<Option<(Json, String)>, std::io::Error> {
        let at = card_id.find("--").unwrap_or_else(|| card_id.len().saturating_sub(1));
        let writer = &card_id[..at];
        if !is_writer_name(writer) {
            return Ok(None);
        }
        let folder = self.root.join("v1").join("writers").join(writer).join("cards");
        let file = folder.join(format!("{card_id}.json"));
        let listed = match fs.list(&folder) {
            Ok(listed) => listed,
            Err(error) => {
                if !is_missing(&error) {
                    return Err(error);
                }
                fs.stat(&self.root.join("v1"))?;
                return Ok(None);
            }
        };
        if !listed.iter().any(|entry| entry.name == format!("{card_id}.json")) {
            return Ok(None);
        }
        let stat = fs.stat(&file)?;
        if !stat.file || stat.size > super::report::CARD_CAP as u64 {
            return Ok(None);
        }
        let bytes = match fs.read(&file, super::report::CARD_CAP) {
            Ok(bytes) => bytes,
            Err(super::ReadError::OverCap) => return Ok(None),
            Err(super::ReadError::Io(error)) => return Err(error),
        };
        let Ok((doc, sha256)) = super::report::parse_report_file("card", &bytes, writer, card_id) else {
            return Ok(None);
        };
        let held = self
            .entries
            .get(&format!("writers/{writer}/cards/{card_id}.json"))
            .and_then(|entry| entry.good.as_ref());
        if let Some(held) = held
            && doc["seq"].as_u64().unwrap_or(0) < held.doc["seq"].as_u64().unwrap_or(0)
        {
            return Ok(None);
        }
        Ok(Some((doc, sha256)))
    }
}

pub fn card_of_file(rel: &str) -> Option<(&str, &str)> {
    let (writer, card) = rel.strip_prefix("writers/")?.split_once("/cards/")?;
    Some((writer, card.strip_suffix(".json")?))
}

fn is_open_card(row: &SeenReport) -> bool {
    row.doc["state"] == "open"
}

fn same_problems(before: &IndexMap<String, Problem>, after: &IndexMap<String, Problem>) -> bool {
    before.len() == after.len()
        && after
            .iter()
            .all(|(key, value)| before.get(key).map(|p| p.reason.as_str()) == Some(value.reason.as_str()))
}

fn put_folder_problem(
    folder_problems: &mut IndexMap<String, Problem>,
    before: &IndexMap<String, Problem>,
    file: &str,
    reason: &str,
    since: u64,
) {
    let since = match before.get(file) {
        Some(prior) if prior.reason == reason => prior.since,
        _ => since,
    };
    folder_problems.insert(
        file.to_string(),
        Problem {
            file: file.to_string(),
            reason: reason.to_string(),
            since,
        },
    );
}

pub fn state_json(state: &AgentReportsState) -> Json {
    let mut out = state_metadata(state);
    out.insert(
        "threads".into(),
        Json::Array(state.threads.iter().map(|row| row_json(row, None)).collect()),
    );
    out.insert(
        "tasks".into(),
        Json::Array(state.tasks.iter().map(|row| row_json(row, None)).collect()),
    );
    out.insert(
        "cards".into(),
        Json::Array(state.cards.iter().map(|row| row_json(row, None)).collect()),
    );
    append_state_details(state, &mut out);
    Json::Object(out)
}

pub(crate) fn state_metadata(state: &AgentReportsState) -> Map<String, Json> {
    let mut out = Map::new();
    out.insert("root".to_string(), Json::from(state.root.clone()));
    out.insert("state".to_string(), Json::from(state.state));
    out.insert(
        "scannedAt".to_string(),
        state.scanned_at.map(Json::from).unwrap_or(Json::Null),
    );
    out.insert("complete".to_string(), Json::from(state.complete));
    out
}

pub(crate) fn append_state_details(state: &AgentReportsState, out: &mut Map<String, Json>) {
    out.insert(
        "problems".to_string(),
        Json::Array(state.problems.iter().map(problem_json_ref).collect()),
    );
    out.insert("boards".to_string(), Json::Object(state.boards.clone()));
}

pub(crate) fn row_json(row: &SeenReport, blocker: Option<&Json>) -> Json {
    let mut doc = (*row.doc).clone();
    if let (Some(blocker), Some(doc)) = (blocker, doc.as_object_mut()) {
        doc.insert("blockedOn".to_owned(), blocker.clone());
    }
    let mut out = Map::new();
    out.insert("file".to_string(), Json::from(row.file.clone()));
    out.insert("writer".to_string(), Json::from(row.writer.clone()));
    out.insert("doc".to_string(), doc);
    out.insert("sha256".to_string(), Json::from(row.sha256.clone()));
    out.insert("firstSeenAt".to_string(), Json::from(row.first_seen_at));
    out.insert("writtenAtMs".to_string(), Json::from(row.written_at_ms));
    out.insert("problem".to_string(), problem_json(row.problem.as_ref()));
    Json::Object(out)
}

fn problem_json(problem: Option<&Problem>) -> Json {
    match problem {
        None => Json::Null,
        Some(problem) => problem_json_ref(problem),
    }
}

fn problem_json_ref(problem: &Problem) -> Json {
    serde_json::json!({
        "file": problem.file,
        "reason": problem.reason,
        "since": problem.since,
    })
}

pub fn digest(bytes: &[u8]) -> String {
    sha256_hex(bytes)
}

#[cfg(test)]
mod folder_date_tests {
    use super::super::{Dirent, ReadError, ShareFs};
    use super::*;
    use aac_files::read::Stat;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::io;

    struct StubFs {
        mtimes: RefCell<HashMap<String, f64>>,
        folder_stats: RefCell<usize>,
        card_folder_stats: RefCell<usize>,
        listed: RefCell<Vec<String>>,
    }

    impl StubFs {
        fn new(mtimes: &[(&str, f64)]) -> Self {
            Self {
                mtimes: RefCell::new(mtimes.iter().map(|(name, at)| (name.to_string(), *at)).collect()),
                folder_stats: RefCell::new(0),
                card_folder_stats: RefCell::new(0),
                listed: RefCell::new(Vec::new()),
            }
        }
        fn reset_counts(&self) {
            *self.folder_stats.borrow_mut() = 0;
            *self.card_folder_stats.borrow_mut() = 0;
            self.listed.borrow_mut().clear();
        }
        fn kept(&self) -> Vec<String> {
            let mut listed = self.listed.borrow().clone();
            listed.sort();
            listed
        }
    }

    impl ShareFs for StubFs {
        fn list(&self, dir: &Path) -> io::Result<Vec<Dirent>> {
            let name = dir
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            if name == "writers" {
                return Ok(self
                    .mtimes
                    .borrow()
                    .keys()
                    .map(|writer| Dirent {
                        name: writer.clone(),
                        is_dir: true,
                        is_file: false,
                    })
                    .collect());
            }
            self.listed.borrow_mut().push(name);
            Ok(Vec::new())
        }

        fn stat(&self, file: &Path) -> io::Result<Stat> {
            if file.ends_with("cards") {
                *self.card_folder_stats.borrow_mut() += 1;
                return Err(io::Error::from_raw_os_error(2));
            }
            *self.folder_stats.borrow_mut() += 1;
            let name = file
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let mtime = self.mtimes.borrow().get(&name).copied().unwrap_or(0.0);
            Ok(Stat {
                size: 0,
                mtime_ms: mtime,
                ctime_ms: mtime,
                device: 1,
                inode: 0,
                file: false,
                dir: true,
            })
        }

        fn read(&self, _file: &Path, _cap: usize) -> Result<Vec<u8>, ReadError> {
            Err(ReadError::Io(io::Error::from_raw_os_error(2)))
        }
    }

    #[test]
    fn over_limit_selection_holds_folder_dates_instead_of_statting_every_pass() {
        let fs = StubFs::new(&[
            ("vm.a", 1.0),
            ("vm.b", 2.0),
            ("vm.c", 3.0),
            ("vm.d", 4.0),
            ("vm.e", 5.0),
        ]);
        let mut reader = AgentReportsReader::new(
            PathBuf::from("/reports"),
            Limits {
                writers: 2,
                cards: 500,
                bytes: 64 * 1024 * 1024,
            },
        );
        reader.scan(&fs, 1_000);
        assert_eq!(*fs.folder_stats.borrow(), 5, "first scan dates every folder");
        assert_eq!(fs.kept(), ["vm.d", "vm.e"], "newest two folders are kept");

        fs.reset_counts();
        reader.scan(&fs, 2_000);
        assert!(
            *fs.folder_stats.borrow() < 5,
            "quiet scan statted {} folders",
            fs.folder_stats.borrow()
        );
        assert_eq!(fs.kept(), ["vm.d", "vm.e"], "the kept set stands on held dates");
        assert_eq!(
            *fs.card_folder_stats.borrow(),
            0,
            "a quiet scan looks for no new cards folder"
        );

        fs.mtimes.borrow_mut().insert("vm.a".to_string(), 99.0);
        let mut entered = false;
        for step in 0..6 {
            fs.reset_counts();
            reader.scan(&fs, 3_000 + step);
            if fs.kept().contains(&"vm.a".to_string()) {
                entered = true;
                break;
            }
        }
        assert!(entered, "a changed folder past the limit re-enters");
    }
}
