use aac_files::read::Stat;
use aac_status::share::reports::{AgentReportsReader, Limits};
use aac_status::share::{Dirent, NodeFs, ReadError, ShareFs};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

fn write_card(root: &Path, writer: &str, local: &str, state: &str) {
    let id = format!("{writer}--{local}");
    let folder = root.join("v1").join("writers").join(writer).join("cards");
    std::fs::create_dir_all(&folder).unwrap();
    let doc = json!({
        "schema": "agent-reports/card@1", "id": id, "writer": writer, "seq": 1,
        "writtenAt": "2026-12-20T10:00:00Z", "askedAt": "2026-12-20T10:00:00Z",
        "title": local, "kind": "action", "state": state,
    });
    std::fs::write(folder.join(format!("{id}.json")), serde_json::to_vec(&doc).unwrap()).unwrap();
}

#[test]
fn closed_cards_never_push_out_an_open_one_on_a_real_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for n in 0..6 {
        write_card(&root, "vm.early", &format!("old{n}"), "withdrawn");
    }
    let limits = Limits {
        cards: 2,
        ..Limits::default()
    };
    let mut reader = AgentReportsReader::new(root.clone(), limits);
    reader.scan(&NodeFs, 1_000);
    let late = ["mac.late", "nas1.late", "windows.late"];
    for writer in late {
        write_card(&root, writer, "new", "open");
    }
    for now in [2_000, 3_000, 200_000, 400_000] {
        reader.scan(&NodeFs, now);
        let state = reader.snapshot();
        for writer in late {
            assert!(
                state
                    .cards
                    .iter()
                    .any(|card| card.doc["id"] == format!("{writer}--new")),
                "the open card of {writer} is read at {now}"
            );
        }
    }
    let state = reader.snapshot();
    assert_eq!(state.cards.len(), limits.cards + late.len());
    assert!(state.problems.iter().any(|problem| problem.file == "limits/cards"
        && problem.reason
            == "4 closed card files past the limit of 2 were not read; open and recently changed ones are kept"));
}

#[test]
fn an_open_card_past_the_byte_limit_is_read_and_named_by_the_second_reader() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    write_card(&root, "windows.late", "waiting", "open");
    let limits = Limits {
        bytes: 1,
        ..Limits::default()
    };
    let mut reader = AgentReportsReader::new(root, limits);
    reader.scan(&NodeFs, 1_000);
    let state = reader.snapshot();
    assert!(state.cards.iter().any(|card| card.doc["id"] == "windows.late--waiting"));
    assert_eq!(
        state
            .problems
            .iter()
            .find(|problem| problem.file == "limits/bytes")
            .map(|problem| problem.reason.as_str()),
        Some("1 open or damaged card files past the limit of 0 MB were read and kept")
    );
}

#[derive(Default)]
struct MemShare {
    files: BTreeMap<String, (Vec<u8>, f64)>,
    dirs: BTreeMap<String, f64>,
}

impl MemShare {
    fn dir(&mut self, path: &str, at: f64) {
        self.dirs.insert(path.to_owned(), at);
    }

    fn file(&mut self, path: &str, bytes: Vec<u8>, at: f64) {
        self.files.insert(path.to_owned(), (bytes, at));
    }

    fn thread(&mut self, writer: &str, written_at: &str, at: f64) {
        self.dir(&format!("/reports/v1/writers/{writer}"), at);
        self.file(
            &format!("/reports/v1/writers/{writer}/thread.json"),
            serde_json::to_vec(&json!({
                "schema": "agent-reports/thread@1",
                "writer": writer,
                "seq": 1,
                "writtenAt": written_at,
                "state": "waiting",
                "doing": "Waits for an answer",
                "agent": {"name": writer.split_once('.').unwrap().1},
            }))
            .unwrap(),
            at,
        );
    }

    fn card(&mut self, writer: &str, local: &str, state: &str, seq: u64, at: f64) {
        let writer_dir = format!("/reports/v1/writers/{writer}");
        self.dirs.entry(writer_dir.clone()).or_insert(at);
        self.dir(&format!("{writer_dir}/cards"), at);
        let id = format!("{writer}--{local}");
        self.file(
            &format!("/reports/v1/writers/{writer}/cards/{id}.json"),
            serde_json::to_vec(&json!({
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
            }))
            .unwrap(),
            at,
        );
    }
}

fn plain(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

impl ShareFs for MemShare {
    fn list(&self, dir: &Path) -> io::Result<Vec<Dirent>> {
        let dir = plain(dir);
        if !self.dirs.contains_key(&dir) {
            return Err(io::Error::from_raw_os_error(2));
        }
        let prefix = format!("{dir}/");
        let mut out = Vec::new();
        for path in self.dirs.keys().chain(self.files.keys()) {
            let Some(name) = path.strip_prefix(&prefix) else {
                continue;
            };
            if name.contains('/') {
                continue;
            }
            out.push(Dirent {
                name: name.to_owned(),
                is_dir: self.dirs.contains_key(path),
                is_file: self.files.contains_key(path),
            });
        }
        Ok(out)
    }

    fn stat(&self, file: &Path) -> io::Result<Stat> {
        let file = plain(file);
        let (mtime, size, is_file, is_dir) = if let Some((bytes, at)) = self.files.get(&file) {
            (*at, bytes.len() as u64, true, false)
        } else if let Some(at) = self.dirs.get(&file) {
            (*at, 0, false, true)
        } else {
            return Err(io::Error::from_raw_os_error(2));
        };
        Ok(Stat {
            size,
            mtime_ms: mtime,
            ctime_ms: mtime,
            device: 1,
            inode: 1,
            file: is_file,
            dir: is_dir,
        })
    }

    fn read(&self, file: &Path, cap: usize) -> Result<Vec<u8>, ReadError> {
        let file = plain(file);
        let Some((bytes, _)) = self.files.get(&file) else {
            return Err(ReadError::Io(io::Error::from_raw_os_error(2)));
        };
        Ok(bytes[..bytes.len().min(cap + 1)].to_vec())
    }
}

#[test]
fn the_second_reader_reads_the_thread_of_a_quiet_writer_with_an_open_card() {
    let mut fs = MemShare::default();
    for dir in [
        "/reports",
        "/reports/v1",
        "/reports/v1/writers",
        "/reports/v1/writers/vm.fresh",
        "/reports/v1/writers/vm.older",
    ] {
        fs.dir(dir, 1.0);
    }
    fs.thread("vm.fresh", "2026-12-20T14:00:00Z", 900.0);
    fs.thread("vm.older", "2026-12-10T10:00:00Z", 4.0);
    fs.thread("nas1.quiet", "2026-12-12T10:00:00Z", 5.0);
    fs.card("nas1.quiet", "waiting", "open", 1, 5.0);
    let limits = Limits {
        writers: 1,
        ..Limits::default()
    };
    let mut reader = AgentReportsReader::new(PathBuf::from("/reports"), limits);
    let mut now = 1_000;
    for _ in 0..2 {
        now += 10_000;
        reader.scan(&fs, now);
    }
    let state = reader.snapshot();
    assert!(state.cards.iter().any(|card| card.doc["id"] == "nas1.quiet--waiting"));
    let read: BTreeSet<&str> = state.threads.iter().map(|row| row.writer.as_str()).collect();
    assert_eq!(read, BTreeSet::from(["nas1.quiet", "vm.fresh"]));
    fs.card("nas1.quiet", "waiting", "withdrawn", 2, 950.0);
    for _ in 0..14 {
        now += 10_000;
        reader.scan(&fs, now);
    }
    let read: BTreeSet<String> = reader.snapshot().threads.iter().map(|row| row.writer.clone()).collect();
    assert_eq!(read, BTreeSet::from(["vm.fresh".to_owned()]));
}
