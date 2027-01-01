//! Files read while another writer keeps replacing them by rename.

use aac_files::read::{Ancestors, Read, ReadPolicy, open, private_store, read};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const READS: usize = 50_000;
const SAVES: usize = 100;
const WINDOWS_RENAME: &str = "no such name while Windows was still renaming";
const FIRST: &[u8] = b"{\"version\":2,\"accounts\":[\"first\"]}";
const SECOND: &[u8] = b"{\"version\":2,\"accounts\":[\"second\",\"third\"]}";

fn save(path: &Path, bytes: &[u8], renames: &AtomicUsize) -> std::io::Result<()> {
    let next = path.with_extension("next");
    fs::write(&next, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&next, fs::Permissions::from_mode(0o600))?;
    }
    renames.fetch_add(1, Ordering::SeqCst);
    let renamed = fs::rename(&next, path);
    renames.fetch_add(1, Ordering::SeqCst);
    renamed
}

#[cfg(windows)]
fn during_a_replacement(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::PermissionDenied
}

#[cfg(not(windows))]
fn during_a_replacement(_error: &std::io::Error) -> bool {
    false
}

fn outcomes_while_saving(take: impl Fn(&Path, &Path) -> Read) -> (BTreeMap<String, usize>, usize) {
    let dir = tempfile::tempdir().expect("folder");
    let root = dir.path().canonicalize().expect("canonical folder");
    let file = root.join("list.json");
    let renames = AtomicUsize::new(0);
    save(&file, FIRST, &renames).expect("first save");
    let stop = AtomicBool::new(false);
    let ended = AtomicBool::new(false);
    let saved = AtomicUsize::new(0);
    let mut reads = 0_usize;
    let mut seen = BTreeMap::new();
    let saves = std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let mut saves = 0_usize;
            let outcome = loop {
                if stop.load(Ordering::Relaxed) {
                    break Ok(());
                }
                let bytes = if saves.is_multiple_of(2) {
                    SECOND
                } else {
                    FIRST
                };
                match save(&file, bytes, &renames) {
                    Ok(()) => {
                        saves += 1;
                        saved.store(saves, Ordering::SeqCst);
                    }
                    Err(error) if during_a_replacement(&error) => {}
                    Err(error) => break Err(error),
                }
            };
            ended.store(true, Ordering::SeqCst);
            outcome.map(|()| saves)
        });
        while reads < READS || saved.load(Ordering::SeqCst) <= SAVES {
            if ended.load(Ordering::SeqCst) {
                break;
            }
            let before = renames.load(Ordering::SeqCst);
            let outcome = take(&root, &file);
            let a_rename_ran = before % 2 == 1 || renames.load(Ordering::SeqCst) != before;
            let word = match outcome {
                Read::Bytes(bytes, _) if bytes == FIRST || bytes == SECOND => "whole".to_owned(),
                Read::Absent if cfg!(windows) && a_rename_ran => WINDOWS_RENAME.to_owned(),
                other => format!("{other:?}"),
            };
            *seen.entry(word).or_insert(0) += 1;
            reads += 1;
        }
        stop.store(true, Ordering::Relaxed);
        writer
            .join()
            .expect("writer")
            .unwrap_or_else(|error| panic!("a save failed: {error}"))
    });
    println!("{reads} reads during {saves} saves: {seen:?}");
    (seen, reads)
}

fn never_unreadable(take: impl Fn(&Path, &Path) -> Read) {
    let (mut seen, reads) = outcomes_while_saving(take);
    let inside_a_rename = seen.remove(WINDOWS_RENAME).unwrap_or(0);
    assert_eq!(
        seen,
        BTreeMap::from([("whole".to_owned(), reads - inside_a_rename)])
    );
}

#[test]
fn a_file_saved_all_the_time_is_never_unreadable() {
    never_unreadable(|_, file| read(file, &ReadPolicy::capped(4096)));
}

#[test]
fn a_file_below_a_checked_folder_saved_all_the_time_is_never_unreadable() {
    never_unreadable(|root, file| {
        read(
            file,
            &ReadPolicy::capped(4096).ancestors(Ancestors::NoLinkBelow(root)),
        )
    });
}

#[test]
fn a_private_store_saved_all_the_time_is_never_unreadable() {
    never_unreadable(|_, file| private_store(file, 4096));
}

#[test]
fn a_file_opened_in_part_while_it_is_saved_is_never_unreadable() {
    never_unreadable(|_, file| {
        use std::io::Read as _;
        match open(file, &ReadPolicy::capped(4096)) {
            Ok((mut file, meta)) => {
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes).expect("opened bytes");
                Read::Bytes(bytes, Box::new(meta))
            }
            Err(outcome) => outcome,
        }
    });
}

#[test]
fn an_outcome_no_replacement_explains_keeps_its_name() {
    let dir = tempfile::tempdir().expect("folder");
    let root = dir.path().canonicalize().expect("canonical folder");
    let file = root.join("list.json");
    fs::write(&file, b"0123456789").expect("file");
    let short = ReadPolicy::capped(4);
    let whole = ReadPolicy::capped(10);
    assert!(matches!(read(&file, &short), Read::TooLarge));
    assert!(matches!(read(&file, &whole), Read::Bytes(bytes, _) if bytes == b"0123456789"));
    assert!(matches!(read(&root, &whole), Read::Directory));
    assert!(matches!(read(&root.join("none"), &whole), Read::Absent));
    let other = tempfile::tempdir().expect("other folder");
    let elsewhere = ReadPolicy::capped(10).ancestors(Ancestors::NoLinkBelow(other.path()));
    assert!(matches!(read(&file, &elsewhere), Read::Unproved));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let link = root.join("link.json");
        std::os::unix::fs::symlink(&file, &link).expect("link");
        assert!(matches!(read(&link, &whole), Read::Link));
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).expect("mode");
        assert!(matches!(read(&file, &whole), Read::Unreadable(_)));
    }
}
