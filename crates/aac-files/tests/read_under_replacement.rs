//! Files read while another writer keeps replacing them by rename.

use aac_files::read::{Ancestors, Read, ReadPolicy, open, private_store, read};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const READS: usize = 50_000;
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

fn outcomes_while_saving(take: impl Fn(&Path, &Path) -> Read) -> BTreeMap<String, usize> {
    let dir = tempfile::tempdir().expect("folder");
    let root = dir.path().canonicalize().expect("canonical folder");
    let file = root.join("list.json");
    let renames = AtomicUsize::new(0);
    save(&file, FIRST, &renames).expect("first save");
    let done = AtomicBool::new(false);
    let mut seen = BTreeMap::new();
    let mut saves = 0;
    std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let mut saves = 0_usize;
            while !done.load(Ordering::Relaxed) {
                let bytes = if saves.is_multiple_of(2) {
                    SECOND
                } else {
                    FIRST
                };
                if save(&file, bytes, &renames).is_ok() {
                    saves += 1;
                }
            }
            saves
        });
        for _ in 0..READS {
            let before = renames.load(Ordering::SeqCst);
            let outcome = take(&root, &file);
            let a_rename_ran = before % 2 == 1 || renames.load(Ordering::SeqCst) != before;
            let word = match outcome {
                Read::Bytes(bytes, _) if bytes == FIRST || bytes == SECOND => "whole".to_owned(),
                Read::Absent if cfg!(windows) && a_rename_ran => WINDOWS_RENAME.to_owned(),
                other => format!("{other:?}"),
            };
            *seen.entry(word).or_insert(0) += 1;
        }
        done.store(true, Ordering::Relaxed);
        saves = writer.join().expect("writer");
    });
    println!("{READS} reads during {saves} saves: {seen:?}");
    assert!(
        saves > 100,
        "the file was being saved all the time: {saves}"
    );
    seen
}

fn never_unreadable(take: impl Fn(&Path, &Path) -> Read) {
    let mut seen = outcomes_while_saving(take);
    let inside_a_rename = seen.remove(WINDOWS_RENAME).unwrap_or(0);
    assert_eq!(
        seen,
        BTreeMap::from([("whole".to_owned(), READS - inside_a_rename)])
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
