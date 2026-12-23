#![allow(dead_code)]
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn temp_dir(name: &str) -> PathBuf {
    let base = std::env::temp_dir().join("aac-store-tests");
    fs::create_dir_all(&base).unwrap();
    for _ in 0..100 {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = base.join(format!(
            "{name}-{}-{}-{n}",
            std::process::id(),
            aac_store::fsx::random_hex(8)
        ));
        match fs::create_dir(&dir) {
            Ok(()) => return dir,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("temp_dir: {}", e),
        }
    }
    panic!("temp_dir: could not create a unique folder for {name}")
}

pub fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else if entry.file_name() != "store.lock" {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

pub fn find(dir: &Path, suffix: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().ends_with(suffix))
        .collect();
    out.sort();
    out
}

pub struct Unreadable {
    #[cfg(unix)]
    files: Vec<PathBuf>,
    #[cfg(windows)]
    _held: Vec<fs::File>,
}

impl Unreadable {
    pub fn hold(files: &[PathBuf]) -> Unreadable {
        assert!(!files.is_empty());
        #[cfg(unix)]
        {
            set_mode(files, 0);
            Unreadable { files: files.to_vec() }
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let touched = std::time::SystemTime::now();
            let hold = |path: &PathBuf| {
                let file = fs::OpenOptions::new().write(true).open(path).unwrap();
                file.set_modified(touched).unwrap();
                drop(file);
                fs::OpenOptions::new().read(true).share_mode(0).open(path).unwrap()
            };
            Unreadable {
                _held: files.iter().map(hold).collect(),
            }
        }
    }
}

#[cfg(unix)]
fn set_mode(files: &[PathBuf], mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    for path in files {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }
}

#[cfg(unix)]
impl Drop for Unreadable {
    fn drop(&mut self) {
        set_mode(&self.files, 0o600);
    }
}

pub struct OpensButCannotBeRead {
    #[cfg(unix)]
    path: PathBuf,
    #[cfg(windows)]
    _locked: fs::File,
}

impl OpensButCannotBeRead {
    pub fn hold(path: &Path) -> OpensButCannotBeRead {
        #[cfg(unix)]
        {
            fs::rename(path, path.with_file_name("aside")).unwrap();
            fs::create_dir(path).unwrap();
            OpensButCannotBeRead {
                path: path.to_path_buf(),
            }
        }
        #[cfg(windows)]
        {
            let file = fs::OpenOptions::new().read(true).write(true).open(path).unwrap();
            file.lock().unwrap();
            OpensButCannotBeRead { _locked: file }
        }
    }
}

#[cfg(unix)]
impl Drop for OpensButCannotBeRead {
    fn drop(&mut self) {
        fs::remove_dir(&self.path).unwrap();
        fs::rename(self.path.with_file_name("aside"), &self.path).unwrap();
    }
}
