use super::parity_tests::compose_status_for_test;
use super::reports::{CardState, CompactAgentReportsReader, CompactAgentReportsState};
use aac_files::read::Stat;
use aac_status::share::reports::Limits;
use aac_status::share::{Dirent, ReadError, ShareFs};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const WRITERS: &str = "/reports/v1/writers";
const PASS_MS: u64 = 10_000;

#[derive(Default)]
struct Share {
    files: RefCell<BTreeMap<String, (Vec<u8>, f64)>>,
    folder_dates: RefCell<BTreeMap<String, f64>>,
    stale_listings: RefCell<BTreeSet<String>>,
    card_stats: Cell<usize>,
}

fn plain(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

impl Share {
    fn card(&self, writer: &str, local: &str, state: &str, seq: u64, at: f64) {
        let id = format!("{writer}--{local}");
        let doc = json!({
            "schema": "agent-reports/card@1",
            "id": id,
            "writer": writer,
            "seq": seq,
            "writtenAt": "2026-12-20T10:00:00Z",
            "askedAt": "2026-12-20T10:00:00Z",
            "title": format!("Question {local}"),
            "label": local,
            "kind": "action",
            "state": state,
        });
        self.files.borrow_mut().insert(
            format!("{WRITERS}/{writer}/cards/{id}.json"),
            (serde_json::to_vec(&doc).expect("card"), at),
        );
    }

    fn closed_cards(&self, writer: &str, count: usize, from: f64) {
        for n in 0..count {
            self.card(
                writer,
                &format!("old{n:03}"),
                "withdrawn",
                1,
                from + n as f64,
            );
        }
    }

    fn thread(&self, writer: &str, written_at: &str, at: f64) {
        let doc = json!({
            "schema": "agent-reports/thread@1",
            "writer": writer,
            "seq": 1,
            "writtenAt": written_at,
            "state": "waiting",
            "doing": "Waits for an answer",
            "agent": {"name": writer.split_once('.').expect("writer name").1},
        });
        self.files.borrow_mut().insert(
            format!("{WRITERS}/{writer}/thread.json"),
            (serde_json::to_vec(&doc).expect("thread"), at),
        );
    }

    fn damaged_card(&self, writer: &str, local: &str, at: f64) {
        self.files.borrow_mut().insert(
            format!("{WRITERS}/{writer}/cards/{writer}--{local}.json"),
            (b"{".to_vec(), at),
        );
    }

    fn card_bytes(&self) -> u64 {
        self.files
            .borrow()
            .values()
            .map(|(bytes, _)| bytes.len() as u64)
            .max()
            .expect("a card")
    }

    fn folder_date(&self, writer: &str, at: f64) {
        self.folder_dates
            .borrow_mut()
            .insert(format!("{WRITERS}/{writer}"), at);
    }
}

impl ShareFs for Share {
    fn list(&self, dir: &Path) -> io::Result<Vec<Dirent>> {
        let dir = plain(dir);
        if self.stale_listings.borrow().contains(&dir) {
            return Err(io::Error::from_raw_os_error(116));
        }
        let prefix = format!("{dir}/");
        let mut rows: BTreeMap<String, bool> = BTreeMap::new();
        for path in self.files.borrow().keys() {
            if let Some(rest) = path.strip_prefix(&prefix) {
                let (name, is_dir) = match rest.split_once('/') {
                    Some((name, _)) => (name, true),
                    None => (rest, false),
                };
                rows.insert(name.to_owned(), is_dir);
            }
        }
        if rows.is_empty() {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        Ok(rows
            .into_iter()
            .map(|(name, is_dir)| Dirent {
                name,
                is_dir,
                is_file: !is_dir,
            })
            .collect())
    }

    fn stat(&self, file: &Path) -> io::Result<Stat> {
        let file = plain(file);
        let stat = |size: u64, at: f64, is_file: bool| Stat {
            size,
            mtime_ms: at,
            ctime_ms: at,
            device: 1,
            inode: 0,
            file: is_file,
            dir: !is_file,
        };
        if let Some((bytes, at)) = self.files.borrow().get(&file) {
            if file.contains("/cards/") {
                self.card_stats.set(self.card_stats.get() + 1);
            }
            return Ok(stat(bytes.len() as u64, *at, true));
        }
        let prefix = format!("{file}/");
        if self
            .files
            .borrow()
            .keys()
            .any(|path| path.starts_with(&prefix))
        {
            let at = self
                .folder_dates
                .borrow()
                .get(&file)
                .copied()
                .unwrap_or(1.0);
            return Ok(stat(0, at, false));
        }
        Err(io::Error::from(io::ErrorKind::NotFound))
    }

    fn read(&self, file: &Path, _cap: usize) -> Result<Vec<u8>, ReadError> {
        self.files
            .borrow()
            .get(&plain(file))
            .map(|(bytes, _)| bytes.clone())
            .ok_or_else(|| ReadError::Io(io::Error::from(io::ErrorKind::NotFound)))
    }
}

struct Desk {
    share: Share,
    reader: CompactAgentReportsReader,
    now: u64,
}

impl Desk {
    fn new(share: Share, writers: usize, cards: usize) -> Self {
        Self::with_limits(
            share,
            Limits {
                writers,
                cards,
                ..Limits::default()
            },
        )
    }

    fn with_limits(share: Share, limits: Limits) -> Self {
        Self {
            share,
            reader: CompactAgentReportsReader::new(PathBuf::from("/reports"), limits),
            now: 1_797_764_400_000,
        }
    }

    fn scan(&mut self) -> CompactAgentReportsState {
        self.now += PASS_MS;
        self.reader.scan(&self.share, self.now);
        self.reader.snapshot()
    }

    fn scans(&mut self, passes: usize) -> CompactAgentReportsState {
        for _ in 1..passes {
            self.scan();
        }
        self.scan()
    }
}

fn state_of(state: &CompactAgentReportsState, id: &str) -> Option<CardState> {
    state
        .cards
        .iter()
        .filter_map(|row| row.card())
        .find(|card| card.id.as_ref() == id)
        .map(|card| card.state.clone())
}

fn problem(state: &CompactAgentReportsState, file: &str) -> Option<String> {
    state
        .problems
        .iter()
        .find(|problem| problem.file.as_ref() == file)
        .map(|problem| problem.reason.to_string())
}

const PASSES_TO_FORGET: usize = 14;

#[test]
fn a_new_open_card_of_a_late_writer_is_read_past_many_closed_cards_of_an_early_one() {
    let share = Share::default();
    share.closed_cards("vm.early", 8, 100.0);
    let mut desk = Desk::new(share, 1000, 3);
    desk.scan();
    desk.share.card("windows.late", "new", "open", 1, 900.0);
    assert_eq!(
        state_of(&desk.scan(), "windows.late--new"),
        Some(CardState::Open)
    );
}

#[test]
fn an_open_card_older_than_every_closed_one_is_read_and_stays() {
    let share = Share::default();
    share.closed_cards("vm.early", 8, 100.0);
    share.card("windows.late", "waiting", "open", 1, 5.0);
    let mut desk = Desk::new(share, 1000, 3);
    for passes in [1, 1, PASSES_TO_FORGET] {
        assert_eq!(
            state_of(&desk.scans(passes), "windows.late--waiting"),
            Some(CardState::Open)
        );
    }
}

#[test]
fn a_share_at_the_limit_is_read_whole_and_one_more_leaves_out_the_oldest_closed_card() {
    let share = Share::default();
    share.closed_cards("vm.early", 3, 100.0);
    share.card("windows.late", "waiting", "open", 1, 5.0);
    let mut desk = Desk::new(share, 1000, 3);
    let full = desk.scans(PASSES_TO_FORGET);
    assert_eq!(full.cards.len(), 4);
    assert!(full.complete);
    assert_eq!(problem(&full, "limits/cards"), None);

    desk.share.card("vm.early", "newest", "withdrawn", 1, 500.0);
    let over = desk.scans(PASSES_TO_FORGET);
    assert_eq!(over.cards.len(), 4);
    assert_eq!(state_of(&over, "vm.early--old000"), None);
    assert_eq!(
        state_of(&over, "windows.late--waiting"),
        Some(CardState::Open)
    );
    assert!(!over.complete);
    assert_eq!(
        problem(&over, "limits/cards").as_deref(),
        Some(
            "1 closed card files past the limit of 3 were not read; open and recently changed ones are kept"
        )
    );
}

#[test]
fn a_card_closed_past_the_limit_is_read_as_closed_and_one_opened_again_comes_back() {
    let share = Share::default();
    share.closed_cards("vm.early", 8, 100.0);
    share.card("windows.late", "waiting", "open", 1, 5.0);
    let mut desk = Desk::new(share, 1000, 3);
    desk.scans(PASSES_TO_FORGET);

    desk.share
        .card("windows.late", "waiting", "withdrawn", 2, 900.0);
    let closed = desk.scans(PASSES_TO_FORGET);
    assert_eq!(
        state_of(&closed, "windows.late--waiting"),
        Some(CardState::Withdrawn)
    );

    assert_eq!(state_of(&closed, "vm.early--old000"), None);
    desk.share.card("vm.early", "old000", "open", 2, 950.0);
    assert_eq!(
        state_of(&desk.scans(6), "vm.early--old000"),
        Some(CardState::Open)
    );
}

#[test]
fn an_open_card_outlives_a_cards_folder_that_cannot_be_listed_for_a_moment() {
    let share = Share::default();
    share.closed_cards("vm.early", 8, 100.0);
    share.card("windows.late", "waiting", "open", 1, 5.0);
    let mut desk = Desk::new(share, 1000, 3);
    desk.scan();
    let folder = format!("{WRITERS}/windows.late/cards");
    desk.share
        .stale_listings
        .borrow_mut()
        .insert(folder.clone());
    let missed = desk.scan();
    assert_eq!(
        state_of(&missed, "windows.late--waiting"),
        Some(CardState::Open)
    );
    assert_eq!(problem(&missed, "writers/windows.late/cards"), None);
    desk.share.stale_listings.borrow_mut().remove(&folder);
    assert_eq!(
        state_of(&desk.scans(PASSES_TO_FORGET), "windows.late--waiting"),
        Some(CardState::Open)
    );
}

#[test]
fn cards_of_a_writer_past_the_writer_limit_are_read() {
    let share = Share::default();
    share.closed_cards("vm.fresh", 1, 100.0);
    share.folder_date("vm.fresh", 900.0);
    share.card("nas1.quiet", "waiting", "open", 1, 5.0);
    share.folder_date("nas1.quiet", 5.0);
    let mut desk = Desk::new(share, 1, 100);
    let first = desk.scan();
    assert_eq!(
        state_of(&first, "nas1.quiet--waiting"),
        Some(CardState::Open)
    );
    assert_eq!(
        problem(&first, "limits/writers").as_deref(),
        Some(
            "1 active writers past the limit of 1 were not read, apart from their cards; the most recently changed are kept"
        )
    );
    desk.share.card("nas1.quiet", "second", "open", 1, 950.0);
    assert_eq!(
        state_of(&desk.scan(), "nas1.quiet--second"),
        Some(CardState::Open)
    );
}

#[test]
fn a_quiet_scan_past_the_limit_looks_at_a_sixth_of_the_cards_left_out() {
    let share = Share::default();
    share.closed_cards("vm.early", 70, 100.0);
    let mut desk = Desk::new(share, 1000, 10);
    desk.scans(2);
    desk.share.card_stats.set(0);
    desk.scan();
    assert_eq!(desk.share.card_stats.get(), 10 + 10);
}

#[test]
fn the_pinned_panel_gets_only_the_reference_fields_of_a_closed_card() {
    let share = Share::default();
    share.card("vm.early", "closed", "withdrawn", 3, 100.0);
    share.card("vm.early", "waiting", "open", 1, 100.0);
    let state = Desk::new(share, 10, 10).scan();
    let pinned = state.to_pinned_reports();
    let docs: BTreeMap<&str, &serde_json::Value> = pinned
        .cards
        .iter()
        .map(|row| (row.file.rsplit("--").next().expect("local id"), &*row.doc))
        .collect();
    assert_eq!(
        docs["closed.json"],
        &json!({"id": "vm.early--closed", "label": "closed", "seq": 3, "state": "withdrawn"})
    );
    assert_eq!(docs["waiting.json"]["title"], "Question waiting");
}

#[test]
fn an_open_card_of_a_quiet_writer_shows_its_askers_state_and_how_long_it_is_quiet() {
    let share = Share::default();
    share.thread("vm.fresh", "2026-12-20T14:00:00Z", 900.0);
    share.folder_date("vm.fresh", 900.0);
    share.thread("vm.older", "2026-12-10T10:00:00Z", 4.0);
    share.folder_date("vm.older", 4.0);
    share.thread("nas1.quiet", "2026-12-12T10:00:00Z", 5.0);
    share.card("nas1.quiet", "waiting", "open", 1, 5.0);
    share.folder_date("nas1.quiet", 5.0);
    let mut desk = Desk::new(share, 1, 100);
    let state = Arc::new(desk.scans(2));
    let quota =
        json!({"root": "", "state": "ok", "scannedAt": desk.now, "docs": [], "problems": []});
    let now = i64::try_from(desk.now).expect("time") + 4 * 86_400_000;
    let page = compose_status_for_test(Arc::clone(&state), &quota, now);
    let card = &page["cards"]["open"][0];
    assert_eq!(card["id"], "nas1.quiet--waiting");
    assert_eq!(card["askerState"], "waiting");
    assert_eq!(
        card["quietNotice"],
        "asked 4 days ago; thread quiet since 2026-12-12"
    );
    let read: BTreeSet<&str> = state
        .threads
        .iter()
        .map(|row| row.writer.as_ref())
        .collect();
    assert_eq!(read, BTreeSet::from(["nas1.quiet", "vm.fresh"]));

    desk.share
        .card("nas1.quiet", "waiting", "withdrawn", 2, 950.0);
    let closed = desk.scans(PASSES_TO_FORGET);
    let read: Vec<&str> = closed
        .threads
        .iter()
        .map(|row| row.writer.as_ref())
        .collect();
    assert_eq!(read, ["vm.fresh"]);
}

#[test]
fn a_reopened_card_is_read_when_open_and_damaged_cards_alone_reach_the_limit() {
    let share = Share::default();
    share.closed_cards("vm.early", 6, 100.0);
    share.card("vm.late", "one", "open", 1, 5.0);
    share.card("vm.late", "two", "open", 1, 5.0);
    share.damaged_card("vm.late", "three", 5.0);
    share.damaged_card("vm.late", "four", 5.0);
    let mut desk = Desk::new(share, 1000, 3);
    let over = desk.scans(PASSES_TO_FORGET);
    assert_eq!(state_of(&over, "vm.early--old000"), None);
    desk.share.card("vm.early", "old000", "open", 2, 950.0);
    assert_eq!(
        state_of(&desk.scans(6), "vm.early--old000"),
        Some(CardState::Open)
    );
    assert_eq!(
        problem(&over, "limits/cards").as_deref(),
        Some(
            "3 closed card files past the limit of 3 were not read; open and recently changed ones are kept"
        )
    );
}

#[test]
fn an_open_card_past_the_byte_limit_is_read_in_the_first_scan() {
    let share = Share::default();
    share.closed_cards("vm.early", 10, 100.0);
    share.card("windows.late", "waiting", "open", 1, 5.0);
    let bytes = share.card_bytes() * 5;
    let mut desk = Desk::with_limits(
        share,
        Limits {
            bytes,
            ..Limits::default()
        },
    );
    for _ in 0..PASSES_TO_FORGET {
        let state = desk.scan();
        assert_eq!(
            state_of(&state, "windows.late--waiting"),
            Some(CardState::Open)
        );
        assert!(state.cards.len() <= 6, "{} cards held", state.cards.len());
        assert!(problem(&state, "limits/bytes").is_some());
    }

    desk.share
        .card("windows.late", "waiting", "withdrawn", 2, 900.0);
    assert_ne!(
        state_of(&desk.scan(), "windows.late--waiting"),
        Some(CardState::Open)
    );
    desk.share.card("vm.early", "old009", "open", 2, 950.0);
    assert_eq!(
        state_of(&desk.scan(), "vm.early--old009"),
        Some(CardState::Open)
    );
}

#[test]
fn open_and_damaged_cards_alone_past_the_byte_limit_name_the_overrun() {
    let share = Share::default();
    share.card("windows.late", "one", "open", 1, 5.0);
    share.damaged_card("windows.late", "two", 6.0);
    share.card("windows.late", "waiting", "open", 1, 7.0);
    let mut desk = Desk::with_limits(
        share,
        Limits {
            bytes: 0,
            ..Limits::default()
        },
    );
    let state = desk.scan();
    assert_eq!(state_of(&state, "windows.late--one"), Some(CardState::Open));
    assert_eq!(
        state_of(&state, "windows.late--waiting"),
        Some(CardState::Open)
    );
    assert_eq!(
        problem(&state, "limits/bytes").as_deref(),
        Some("3 open or damaged card files past the limit of 0 MB were read and kept")
    );
}
