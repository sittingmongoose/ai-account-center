//! Lane scratch guard (`aac-xtask scratch`), ported from `scripts/scratch-space.js`
//! (TOOL-ISSUES `nas1-tmp-quota`, and row 43 for the VM): the build host's /tmp is a
//! small tmpfs with one per-user quota shared by every lane running as the same
//! user, and stale lane folders had filled it. A lane keeps scratch under
//! ~/aac-lanes and deletes it; this is the check before a run starts, and the
//! report that says whose folder it is.
//!
//! Exit 1 only when `--require` names more free space than the folder has. The
//! report is bounded: each top-level entry stops counting at `MAX_FILES` so a
//! runaway folder cannot hang the check.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const MAX_FILES: usize = 20000;
const MIB: f64 = 1024.0 * 1024.0;
const USAGE: &str = "Usage: aac-xtask scratch [--path DIR] [--require GB] [--top N]";

/// Free space in decimal gigabytes, matching the JS `freeGb` (bavail * bsize / 1e9).
pub fn free_gb(dir: &Path) -> Result<f64> {
    Ok(fs2::available_space(dir)? as f64 / 1e9)
}

struct EntryBytes {
    bytes: u64,
    files: usize,
    capped: bool,
}

/// Apparent size of one entry, stopping at MAX_FILES; a symlink is never followed.
fn entry_bytes(target: &Path) -> EntryBytes {
    fn walk(file: &Path, seen: &mut EntryBytes) {
        if seen.files >= MAX_FILES {
            seen.capped = true;
            return;
        }
        let Ok(stats) = fs::symlink_metadata(file) else {
            return;
        };
        if stats.file_type().is_symlink() {
            return;
        }
        if stats.is_dir() {
            let Ok(entries) = fs::read_dir(file) else {
                return;
            };
            for entry in entries.flatten() {
                walk(&entry.path(), seen);
            }
            return;
        }
        seen.files += 1;
        seen.bytes += stats.len();
    }
    let mut seen = EntryBytes {
        bytes: 0,
        files: 0,
        capped: false,
    };
    walk(target, &mut seen);
    seen
}

fn age_days(file: &Path) -> f64 {
    let Ok(stats) = fs::metadata(file) else {
        return 0.0;
    };
    let Ok(mtime) = stats.modified() else {
        return 0.0;
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let then = mtime
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(now);
    (now - then) / 86400.0
}

/// One top-level entry in the scratch report.
pub struct ScratchEntry {
    /// Entry file name.
    pub name: String,
    /// Apparent bytes (symlinks excluded).
    pub bytes: u64,
    /// Counting stopped at the file cap.
    pub capped: bool,
    /// Age in days since last modification.
    pub age_days: f64,
}

/// Free space plus the biggest top-level entries, largest first.
pub fn check(dir: &Path, require_gb: f64, top: usize) -> Result<(f64, Vec<ScratchEntry>, bool)> {
    let free = free_gb(dir)?;
    // An unreadable scratch folder has nothing to report; free space still counts.
    let names: Vec<PathBuf> = fs::read_dir(dir)
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    let mut entries: Vec<ScratchEntry> = names
        .iter()
        .map(|file| {
            let seen = entry_bytes(file);
            ScratchEntry {
                name: file
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                bytes: seen.bytes,
                capped: seen.capped,
                age_days: age_days(file),
            }
        })
        .filter(|e| e.bytes > 0)
        .collect();
    entries.sort_by_key(|a| std::cmp::Reverse(a.bytes));
    entries.truncate(top);
    Ok((free, entries, free >= require_gb))
}

fn report(dir: &Path, free: f64, entries: &[ScratchEntry], require_gb: f64, ok: bool) {
    println!("scratch {}: {free:.1} GB free", dir.display());
    for entry in entries {
        let size = format!("{} MiB", ((entry.bytes as f64 / MIB).round() as i64).max(1));
        println!(
            "  {size:>8}  {:.0}d  {}{}",
            entry.age_days.round(),
            entry.name,
            if entry.capped { " (count stopped)" } else { "" }
        );
    }
    if !ok {
        eprintln!(
            "[X] {} has {free:.1} GB free, under the {require_gb} GB this run needs.",
            dir.display()
        );
        eprintln!(
            "[i] Lanes keep scratch under ~/aac-lanes (disk), never this folder, and delete it when done."
        );
        eprintln!(
            "[i] Delete only your own lane folders; never another lane's slot, queue entry or job."
        );
    }
}

/// The three flags, each with the value that follows it; anything else is a usage error.
fn parse(args: &[String]) -> Option<(PathBuf, f64, usize)> {
    let mut dir: PathBuf = std::env::var_os("TMPDIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let mut require_gb = 0.0f64;
    let mut top = 5usize;
    let mut i = 0;
    while i < args.len() {
        let (flag, value) = (args[i].as_str(), args.get(i + 1)?);
        match flag {
            "--path" => dir = PathBuf::from(value),
            "--require" => require_gb = value.parse().ok()?,
            "--top" => {
                let parsed: f64 = value.parse().ok()?;
                if !parsed.is_finite() || parsed < 0.0 {
                    return None;
                }
                top = parsed as usize;
            }
            _ => return None,
        }
        if flag != "--path" && !value.parse::<f64>().map(|v| v.is_finite()).unwrap_or(false) {
            return None;
        }
        i += 2;
    }
    Some((dir, require_gb, top))
}

/// Run `aac-xtask scratch [--path DIR] [--require GB] [--top N]`.
pub fn run(_root: &Path, args: &[String]) -> Result<()> {
    let Some((dir, require_gb, top)) = parse(args) else {
        eprintln!("{USAGE}");
        return Err(Box::new(crate::SilentExit(1)));
    };
    let dir = std::path::absolute(dir)?;
    let (free, entries, ok) = check(&dir, require_gb, top)?;
    report(&dir, free, &entries, require_gb, ok);
    if !ok {
        return Err(Box::new(crate::SilentExit(1)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("fixture");
        let root = dir.path().to_path_buf();
        fs::create_dir_all(root.join("small")).expect("fixture");
        fs::write(root.join("small/one.bin"), vec![0u8; 1024]).expect("fixture");
        fs::create_dir_all(root.join("big/nested")).expect("fixture");
        fs::write(root.join("big/nested/many.bin"), vec![0u8; 8 * 1024]).expect("fixture");
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("big"), root.join("link-to-big")).expect("fixture");
        (dir, root)
    }

    #[test]
    fn a_folder_with_room_passes_the_requirement_it_is_given() {
        let (_dir, root) = scratch();
        let (free, _entries, ok) = check(&root, 0.0, 5).expect("check");
        assert!(ok);
        assert!(free > 0.0);
        // Free space moves between two reads on a busy machine; the check must
        // report a reading, not a frozen one.
        assert!((free - free_gb(&root).expect("free")).abs() < 1.0);
    }

    #[test]
    fn a_requirement_the_folder_cannot_meet_fails() {
        let (_dir, root) = scratch();
        let (_free, _entries, ok) = check(&root, 1e6, 5).expect("check");
        assert!(!ok);
    }

    #[test]
    fn the_report_names_the_biggest_entry_first_and_never_follows_a_symlink() {
        let (_dir, root) = scratch();
        let (_free, entries, _ok) = check(&root, 0.0, 2).expect("check");
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["big", "small"]);
        assert!(!names.contains(&"link-to-big"));
    }

    #[test]
    fn parse_rejects_unknown_or_dangling_flags() {
        assert!(parse(&["--nope".into(), "1".into()]).is_none());
        assert!(parse(&["--path".into()]).is_none());
        assert!(parse(&["--require".into(), "abc".into()]).is_none());
        let (dir, require, top) = parse(&[
            "--path".into(),
            "/tmp/x".into(),
            "--require".into(),
            "2".into(),
            "--top".into(),
            "3".into(),
        ])
        .expect("parse");
        assert_eq!(dir, PathBuf::from("/tmp/x"));
        assert_eq!(require, 2.0);
        assert_eq!(top, 3);
    }
}
