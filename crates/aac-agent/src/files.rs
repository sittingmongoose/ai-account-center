use aac_core::{Cause, Failure};
use aac_files::read::{self, Read, ReadPolicy};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub(crate) use aac_files::path::{Hop, hop, linked_within, python::normpath as lexical, safe_name};

pub(crate) fn env_ccs_roots() -> BTreeMap<String, String> {
    ["CCS_DIR", "CCS_HOME"]
        .iter()
        .filter_map(|key| {
            std::env::var_os(key).and_then(|value| {
                value
                    .to_str()
                    .map(|value| ((*key).to_owned(), value.to_owned()))
            })
        })
        .collect()
}

pub(crate) fn resolve_ccs_root(
    explicit_ccs: Option<&str>,
    explicit_home: Option<&Path>,
) -> Result<PathBuf, Failure> {
    let home = match explicit_home {
        Some(home) => home.to_path_buf(),
        None => std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)
            .ok_or_else(|| Failure::new(Cause::NotInstalled, "no home folder"))?,
    };
    if !home.is_absolute() {
        return Err(Failure::new(Cause::Refused, "invalid home"));
    }
    let env = if explicit_home.is_some() {
        BTreeMap::new()
    } else {
        env_ccs_roots()
    };
    let root = aac_files::login_rollback::selected_ccs_root(&home, &env, explicit_ccs)?;
    if !root.is_absolute() {
        return Err(Failure::new(Cause::Refused, "invalid home"));
    }
    Ok(root)
}

pub(crate) fn double_root(raw: &str) -> bool {
    let unproved = aac_files::path::python::double_root(raw);
    if unproved {
        crate::proof::reject();
    }
    unproved
}

pub(crate) fn canonical_home(raw: &str) -> bool {
    let canonical = aac_files::path::python::canonical_home(raw);
    if !canonical {
        crate::proof::reject();
    }
    canonical
}

pub(crate) enum Regular {
    Missing,
    Unusual,
    TooLarge,
    Failed,
    Foreign,
    Loose,
    Read(Vec<u8>, #[allow(dead_code)] fs::Metadata),
}

impl From<Read> for Regular {
    fn from(outcome: Read) -> Self {
        match outcome {
            Read::Bytes(bytes, meta) => Regular::Read(bytes, *meta),
            Read::Absent | Read::Unreadable(std::io::ErrorKind::NotADirectory) => Regular::Missing,
            Read::Link | Read::Directory | Read::NotRegular => Regular::Unusual,
            Read::TooLarge => Regular::TooLarge,
            Read::Foreign => Regular::Foreign,
            Read::BadMode => Regular::Loose,
            Read::Unreadable(_) | Read::ChainUnreadable(_) | Read::Unproved => Regular::Failed,
        }
    }
}

pub(crate) fn read_with(path: &Path, policy: &ReadPolicy) -> Regular {
    read::read(path, policy).into()
}

pub(crate) fn read_regular(path: &Path, cap: usize) -> Regular {
    read_with(path, &ReadPolicy::capped(cap as u64))
}

#[cfg(unix)]
pub(crate) fn open_regular(path: &Path, cap: u64) -> Option<(fs::File, fs::Metadata)> {
    read::open(path, &ReadPolicy::capped(cap)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declines_are_recorded_where_a_shared_rule_refuses() {
        #[cfg(unix)]
        for raw in ["/home/a", "/", "/tmp/fixture-1"] {
            assert!(crate::proof::scope(|| serde_json::json!(canonical_home(raw))) == true);
        }
        #[cfg(windows)]
        for raw in [r"C:\Users\a", r"C:\", r"C:\tmp\fixture-1"] {
            assert!(crate::proof::scope(|| serde_json::json!(canonical_home(raw))) == true);
        }
        for raw in [
            "//home/a",
            "/tmp//fixture",
            "/tmp/fixture/",
            "relative",
            "",
            r"C:\Users\\a",
            r"C:\Users\a\",
            "C:relative",
        ] {
            assert_eq!(
                crate::proof::scope(|| serde_json::json!(canonical_home(raw))),
                crate::proof::fallback(),
                "{raw:?}"
            );
        }
        assert_eq!(
            crate::proof::scope(|| serde_json::json!(double_root("//x"))),
            crate::proof::fallback()
        );
        assert!(crate::proof::scope(|| serde_json::json!(double_root("/x"))) == false);
    }

    #[test]
    #[allow(unsafe_code)]
    fn outcomes_keep_the_agents_grouping() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("a.json");
        fs::write(&file, b"{}")?;
        assert!(matches!(read_regular(&file, 2), Regular::Read(ref b, _) if b == b"{}"));
        assert!(matches!(read_regular(&file, 1), Regular::TooLarge));
        assert!(matches!(
            read_regular(&dir.path().join("none"), 9),
            Regular::Missing
        ));
        assert!(matches!(
            read_regular(&file.join("below"), 9),
            Regular::Missing
        ));
        assert!(matches!(
            read_regular(dir.path(), 1 << 20),
            Regular::Unusual
        ));
        #[cfg(unix)]
        {
            let link = dir.path().join("link.json");
            std::os::unix::fs::symlink(&file, &link)?;
            assert!(matches!(read_regular(&link, 1 << 20), Regular::Unusual));
            let fifo = dir.path().join("fifo");
            let name = std::ffi::CString::new(fifo.to_string_lossy().as_bytes())?;
            assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
            assert!(matches!(read_regular(&fifo, 1 << 20), Regular::Unusual));
            assert!(open_regular(&fifo, 9).is_none());
        }
        Ok(())
    }
}
