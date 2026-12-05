//! The dashboard session ownership marker shared with the legacy TypeScript listener.

use crate::process;
use crate::read::{Ancestors, Mode, Owner, Read, ReadPolicy};
use aac_core::{Cause, Failure};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};

const SESSION_OWNER: &str = "auth/sessions.owner";
const TAKEOVER_LOCK: &str = "sessions.owner.takeover.lock";
const HEARTBEAT: Duration = Duration::from_secs(15);
const FOREIGN_QUIET: Duration = Duration::from_secs(HEARTBEAT.as_secs() * 3);
const FOREIGN_RECHECK: Duration = Duration::from_secs(1);
const OWN_FRESHNESS: Duration = Duration::from_secs(FOREIGN_QUIET.as_secs() - HEARTBEAT.as_secs());

static LIVE_TOKENS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

#[cfg(test)]
thread_local! {
    static TAKEOVER_PROBE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

fn live_tokens() -> std::sync::MutexGuard<'static, BTreeSet<String>> {
    LIVE_TOKENS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Clone, Copy)]
struct Patience {
    foreign_quiet: Duration,
    recheck: Duration,
}

impl Patience {
    const LIVE: Self = Self {
        foreign_quiet: FOREIGN_QUIET,
        recheck: FOREIGN_RECHECK,
    };
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Verdict {
    Dead,
    ForeignFresh,
    Held,
}

#[derive(Clone, Debug)]
struct ThisMachine {
    host: String,
    boot: u64,
    booted_at: Option<SystemTime>,
    boot_id: Option<String>,
    machine_id: Option<String>,
    boot_count: Option<u32>,
}

impl ThisMachine {
    fn sample() -> Option<Self> {
        let (host, boot, booted_at) =
            process::host_boot_sample().filter(|(_, boot, _)| *boot > 0)?;
        Some(Self {
            host,
            boot,
            booted_at: Some(booted_at),
            boot_id: process::boot_id(),
            machine_id: process::machine_id(),
            boot_count: process::boot_count(),
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Machine {
    This,
    Another,
    Unproven,
}

#[derive(Default)]
struct ForeignWatch {
    seen: Option<(Vec<u8>, SystemTime, Instant)>,
}

impl ForeignWatch {
    fn quiet(
        &mut self,
        held: &[u8],
        modified: Option<SystemTime>,
        now: Instant,
        quiet: Duration,
    ) -> bool {
        let Some(modified) = modified else {
            self.seen = None;
            return false;
        };
        match &self.seen {
            Some((bytes, seen_modified, since))
                if bytes.as_slice() == held && *seen_modified == modified =>
            {
                now.saturating_duration_since(*since) >= quiet
            }
            _ => {
                self.seen = Some((held.to_owned(), modified, now));
                false
            }
        }
    }
}

type LostSignal = Box<dyn FnOnce() + Send>;

/// Gives up a live claim from any thread without the auth runtime: the file is removed
/// while it is still this process's claim, and later verification refuses.
#[derive(Clone)]
pub struct ClaimRelease(Arc<Claim>);

impl ClaimRelease {
    /// Remove the claim if it is still ours; every later `verify` refuses.
    pub fn release(&self) {
        self.0.release();
    }

    /// Run `signal` once when the claim stops being ours: another dashboard replaced or
    /// removed it, or its heartbeat could not be written. Runs at once if that already happened.
    pub fn on_lost(&self, signal: impl FnOnce() + Send + 'static) {
        self.0.on_lost(Box::new(signal));
    }
}

/// The shared lifetime auth claim. The public TS listener also takes it before
/// loading or writing persisted auth state.
pub struct SessionOwner {
    claim: Arc<Claim>,
    stop: mpsc::Sender<()>,
    heartbeat: Option<JoinHandle<()>>,
}

struct Claim {
    root: PathBuf,
    path: PathBuf,
    takeover_lock: PathBuf,
    bytes: Vec<u8>,
    token: String,
    lost: AtomicBool,
    releasing: Mutex<()>,
    lost_signal: Mutex<Option<LostSignal>>,
    #[cfg(test)]
    release_probe: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl SessionOwner {
    /// Publish a complete claim atomically, reclaiming a verified dead owner.
    /// The caller has already established the private auth directory.
    /// A claim proven to come from this machine's current boot is judged by its process,
    /// and one proven to come from an earlier boot of this machine, whose last beat came
    /// before this boot began, is reclaimed at once. Any other claim, from another host or
    /// a same-named twin, or without a machine and boot identity, is reclaimed once its
    /// heartbeat has been watched unchanged for three beats of this host's own time; while
    /// it keeps beating this waits and re-reads for up to that long before refusing.
    pub fn take(root: &Path) -> Result<Self, Failure> {
        Self::take_with(root, Patience::LIVE)
    }

    fn take_with(root: &Path, patience: Patience) -> Result<Self, Failure> {
        Self::take_with_heartbeat(root, patience, HEARTBEAT)
    }

    fn take_with_heartbeat(
        root: &Path,
        patience: Patience,
        heartbeat: Duration,
    ) -> Result<Self, Failure> {
        let path = root.join(SESSION_OWNER);
        let parent = path.parent().ok_or_else(busy)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let metadata = fs::symlink_metadata(parent)?;
            if !metadata.is_dir() || metadata.mode() & 0o022 != 0 {
                return Err(Failure::new(
                    Cause::Refused,
                    "unsafe dashboard auth directory",
                ));
            }
        }
        let mut pending = tempfile::Builder::new()
            .prefix(".sessions-owner-")
            .tempfile_in(parent)?;
        let this = ThisMachine::sample().ok_or_else(busy)?;
        let token = pending
            .path()
            .file_name()
            .ok_or_else(busy)?
            .to_string_lossy()
            .into_owned();
        let mut claim = json!({
            "pid": std::process::id(),
            "host": this.host,
            "boot": this.boot,
            "writer": "rust",
            "token": token,
        });
        if let Some(boot_id) = &this.boot_id {
            claim["bootId"] = json!(boot_id);
        }
        if let Some(machine_id) = &this.machine_id {
            claim["machineId"] = json!(machine_id);
        }
        if let Some(boot_count) = this.boot_count {
            claim["bootCount"] = json!(boot_count);
        }
        let claim = serde_json::to_vec(&claim).map_err(|_| busy())?;
        pending.write_all(&claim)?;
        pending.as_file().sync_all()?;
        let published = Published {
            root,
            path: &path,
            takeover_lock: parent.join(TAKEOVER_LOCK),
            bytes: claim,
            token,
        };
        let give_up = Instant::now() + patience.foreign_quiet + patience.recheck;
        let mut watch = ForeignWatch::default();
        let held = loop {
            let Some((held, metadata)) = Self::read_claim(root, &path)? else {
                pending.as_file().set_modified(SystemTime::now())?;
                let file = pending.persist_noclobber(&path).map_err(|_| busy())?;
                return Self::start(published, file, heartbeat);
            };
            match Self::verdict(&held, metadata.modified().ok(), &this) {
                Verdict::Dead => break held,
                Verdict::ForeignFresh => {
                    if watch.quiet(
                        &held,
                        metadata.modified().ok(),
                        Instant::now(),
                        patience.foreign_quiet,
                    ) {
                        break held;
                    }
                    if Instant::now() >= give_up {
                        return Err(busy());
                    }
                    thread::sleep(patience.recheck);
                }
                Verdict::Held => return Err(busy()),
            }
        };
        let _lease = crate::FileLease::try_hold(crate::open_lock(&published.takeover_lock)?)
            .map_err(|_| busy())?;
        let _compatibility_gate = SessionTakeover::take(parent.join("sessions.owner.lock"))?;
        #[cfg(test)]
        if let Some(probe) = TAKEOVER_PROBE.with_borrow_mut(Option::take) {
            probe();
        }
        let (again, metadata) = Self::read_claim(root, &path)?.ok_or_else(busy)?;
        let still_dead = again == held
            && match Self::verdict(&again, metadata.modified().ok(), &this) {
                Verdict::Dead => true,
                Verdict::ForeignFresh => watch.quiet(
                    &again,
                    metadata.modified().ok(),
                    Instant::now(),
                    patience.foreign_quiet,
                ),
                Verdict::Held => false,
            };
        if !still_dead {
            return Err(busy());
        }
        pending.as_file().set_modified(SystemTime::now())?;
        let file = pending.persist(&path).map_err(|_| busy())?;
        Self::start(published, file, heartbeat)
    }

    /// A handle that releases this claim from a thread that cannot reach the auth runtime.
    pub fn release_handle(&self) -> ClaimRelease {
        ClaimRelease(Arc::clone(&self.claim))
    }

    fn start(published: Published<'_>, file: File, heartbeat: Duration) -> Result<Self, Failure> {
        live_tokens().insert(published.token.clone());
        let claim = Arc::new(Claim {
            root: published.root.to_owned(),
            path: published.path.to_owned(),
            takeover_lock: published.takeover_lock,
            bytes: published.bytes,
            token: published.token,
            lost: AtomicBool::new(false),
            releasing: Mutex::new(()),
            lost_signal: Mutex::new(None),
            #[cfg(test)]
            release_probe: Mutex::new(None),
        });
        let (stop, stopped) = mpsc::channel();
        let beat = Arc::clone(&claim);
        let heartbeat = thread::Builder::new()
            .name("aac-session-owner".into())
            .spawn(move || {
                while let Err(RecvTimeoutError::Timeout) = stopped.recv_timeout(heartbeat) {
                    if beat.refresh(&file).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            claim,
            stop,
            heartbeat: Some(heartbeat),
        })
    }

    /// Confirm that the listener still owns a fresh claim before admitting or writing a session.
    pub fn verify(&self) -> Result<(), Failure> {
        self.claim.verify()
    }

    fn read_claim(
        root: &Path,
        path: &Path,
    ) -> Result<Option<(Vec<u8>, crate::read::Meta)>, Failure> {
        let policy = ReadPolicy::capped(4096)
            .ancestors(Ancestors::NoLinkBelow(root))
            .mode(Mode::Private)
            .owner(Owner::Mine);
        match crate::read::read(path, &policy) {
            Read::Bytes(bytes, metadata) => Ok(Some((bytes, *metadata))),
            Read::Absent => Ok(None),
            _ => Err(busy()),
        }
    }

    fn verdict(held: &[u8], last_beat: Option<SystemTime>, this: &ThisMachine) -> Verdict {
        #[derive(Deserialize)]
        struct SavedOwner {
            pid: u32,
            host: String,
            boot: u64,
            #[serde(rename = "bootId")]
            boot_id: Option<serde_json::Value>,
            #[serde(rename = "machineId")]
            machine_id: Option<serde_json::Value>,
            #[serde(rename = "bootCount")]
            boot_count: Option<serde_json::Value>,
            token: Option<String>,
        }
        let Ok(owner) = serde_json::from_slice::<SavedOwner>(held) else {
            return Verdict::Held;
        };
        if owner.pid == 0 || i32::try_from(owner.pid).is_err() || owner.boot == 0 {
            return Verdict::Held;
        }
        if owner.host != this.host {
            return Verdict::ForeignFresh;
        }
        let this_process_wrote_it = owner
            .token
            .is_some_and(|token| live_tokens().contains(&token));
        if this_process_wrote_it {
            return Verdict::Held;
        }
        let saved_boot_id = owner
            .boot_id
            .as_ref()
            .and_then(serde_json::Value::as_str)
            .and_then(process::normalize_boot_id);
        let saved_machine_id = owner
            .machine_id
            .as_ref()
            .and_then(serde_json::Value::as_str)
            .filter(|machine_id| process::is_machine_id(machine_id));
        let saved_boot_count = owner
            .boot_count
            .as_ref()
            .and_then(serde_json::Value::as_u64)
            .and_then(|count| u32::try_from(count).ok())
            .filter(|count| *count > 0);
        let machine = match (saved_machine_id, this.machine_id.as_deref()) {
            (Some(saved), Some(ours)) if saved == ours => Machine::This,
            (Some(_), Some(_)) => Machine::Another,
            _ => Machine::Unproven,
        };
        if machine == Machine::Another {
            return Verdict::ForeignFresh;
        }
        let boot_ids = saved_boot_id.as_deref().zip(this.boot_id.as_deref());
        let boot_counts = saved_boot_count
            .zip(this.boot_count)
            .filter(|_| machine == Machine::This);
        let same_boot = boot_ids.is_some_and(|(saved, ours)| saved == ours)
            || boot_counts.is_some_and(|(saved, ours)| saved == ours);
        if same_boot {
            let earlier_run_of_this_pid = owner.pid == std::process::id();
            return if earlier_run_of_this_pid || process::is_dead(owner.pid) {
                Verdict::Dead
            } else {
                Verdict::Held
            };
        }
        let proven_another_boot = boot_ids.is_some() || boot_counts.is_some();
        let last_beat_before_this_boot =
            last_beat
                .zip(this.booted_at)
                .is_some_and(|(beat, booted_at)| {
                    beat.checked_add(HEARTBEAT)
                        .is_some_and(|quiet_since| quiet_since <= booted_at)
                });
        if machine == Machine::This && proven_another_boot && last_beat_before_this_boot {
            return Verdict::Dead;
        }
        let same_boot_minute = owner.boot.abs_diff(this.boot) <= 2;
        let running_here = owner.pid != std::process::id() && !process::is_dead(owner.pid);
        if !proven_another_boot && same_boot_minute && running_here {
            Verdict::Held
        } else {
            Verdict::ForeignFresh
        }
    }
}

struct Published<'a> {
    root: &'a Path,
    path: &'a Path,
    takeover_lock: PathBuf,
    bytes: Vec<u8>,
    token: String,
}

impl Claim {
    fn verify(&self) -> Result<(), Failure> {
        if self.lost.load(Ordering::Acquire) {
            return Err(busy());
        }
        let Some(metadata) = self.still_ours() else {
            self.mark_lost();
            return Err(busy());
        };
        let fresh = metadata.modified().is_ok_and(|modified| {
            SystemTime::now()
                .duration_since(modified)
                .unwrap_or_default()
                < OWN_FRESHNESS
        });
        if fresh { Ok(()) } else { Err(busy()) }
    }

    fn still_ours(&self) -> Option<crate::read::Meta> {
        SessionOwner::read_claim(&self.root, &self.path)
            .ok()
            .flatten()
            .filter(|(bytes, _)| *bytes == self.bytes)
            .map(|(_, metadata)| metadata)
    }

    fn mark_lost(&self) {
        if self.lost.swap(true, Ordering::AcqRel) {
            return;
        }
        let signal = self
            .lost_signal
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(signal) = signal {
            signal();
        }
    }

    fn on_lost(&self, signal: LostSignal) {
        let mut slot = self
            .lost_signal
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.lost.load(Ordering::Acquire) {
            drop(slot);
            signal();
        } else {
            *slot = Some(signal);
        }
    }

    fn release(&self) {
        let _serial = self
            .releasing
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.lost.load(Ordering::Acquire) {
            return;
        }
        let Ok(lease) = crate::open_lock(&self.takeover_lock) else {
            return;
        };
        let Ok(_lease) = crate::FileLease::hold(lease) else {
            return;
        };
        self.lost.store(true, Ordering::Release);
        if self.still_ours().is_some() {
            let _ = fs::remove_file(&self.path);
        }
        #[cfg(test)]
        if let Some(probe) = self
            .release_probe
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            probe();
        }
    }

    fn refresh(&self, file: &File) -> Result<(), Failure> {
        if self.lost.load(Ordering::Acquire) || self.still_ours().is_none() {
            self.mark_lost();
            return Err(busy());
        }
        if file.set_modified(SystemTime::now()).is_err() {
            self.mark_lost();
            return Err(busy());
        }
        if let Err(failure) = self.verify() {
            self.mark_lost();
            return Err(failure);
        }
        Ok(())
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.release();
        live_tokens().remove(&self.token);
    }
}

impl Drop for SessionOwner {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(heartbeat) = self.heartbeat.take() {
            let _ = heartbeat.join();
        }
    }
}

struct SessionTakeover(PathBuf);

impl SessionTakeover {
    fn take(path: PathBuf) -> Result<Self, Failure> {
        match Self::create(&path) {
            Ok(()) => return Ok(Self(path)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }

        let held = fs::symlink_metadata(&path)?;
        if !Self::reclaimable(&held) {
            return Err(busy());
        }
        let again = fs::symlink_metadata(&path)?;
        if !Self::reclaimable(&again)
            || !crate::same_file(&held, &again)
            || held.modified()? != again.modified()?
        {
            return Err(busy());
        }
        fs::remove_dir(&path).map_err(|_| busy())?;
        Self::create(&path).map_err(|_| busy())?;
        Ok(Self(path))
    }

    fn create(path: &Path) -> std::io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o1700).create(path)
        }
        #[cfg(not(target_os = "linux"))]
        fs::create_dir(path)
    }

    fn reclaimable(metadata: &fs::Metadata) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if metadata.uid() != crate::path::uid() {
                return false;
            }
            #[cfg(target_os = "linux")]
            if metadata.mode() & 0o1000 != 0 {
                return metadata.is_dir();
            }
        }
        #[cfg(windows)]
        if crate::windows_reparse_point(metadata) {
            return false;
        }
        metadata.is_dir()
            && metadata
                .modified()
                .and_then(|modified| modified.elapsed().map_err(std::io::Error::other))
                .is_ok_and(|age| age > Duration::from_secs(60))
    }
}

impl Drop for SessionTakeover {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

fn busy() -> Failure {
    Failure::new(Cause::Busy, "dashboard auth owner occupied or unverified")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static BOOT_READS: AtomicU32 = AtomicU32::new(0);
    static BOOT_SOURCE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    const BRIEF: Patience = Patience {
        foreign_quiet: Duration::from_millis(600),
        recheck: Duration::from_millis(50),
    };

    fn boot_source() -> std::sync::MutexGuard<'static, ()> {
        BOOT_SOURCE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn foreign_claim(root: &Path) -> (PathBuf, Vec<u8>) {
        let marker = root.join(SESSION_OWNER);
        let claim = serde_json::to_vec(&json!({
            "pid": 7,
            "host": "recreated-container.invalid",
            "boot": 29_000_000,
            "writer": "rust",
            "token": "killed",
        }))
        .expect("claim json");
        let mut file = fs::OpenOptions::new();
        file.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            file.mode(0o600);
        }
        file.open(&marker)
            .and_then(|mut file| file.write_all(&claim))
            .expect("foreign claim written");
        (marker, claim)
    }

    fn beat(marker: &Path, at: SystemTime) {
        File::options()
            .write(true)
            .open(marker)
            .and_then(|file| file.set_modified(at))
            .expect("heartbeat");
    }

    fn drifting_boot() -> Option<(String, u64)> {
        let read = BOOT_READS.fetch_add(1, Ordering::SeqCst);
        Some(("owner-boot-test".into(), 1000 + u64::from(read > 0)))
    }

    struct RestoreSource;

    impl Drop for RestoreSource {
        fn drop(&mut self) {
            process::set_test_boot_source(None);
        }
    }

    fn fixture_root() -> tempfile::TempDir {
        let root = tempfile::tempdir().expect("fixture root");
        let auth = root.path().join("auth");
        fs::create_dir_all(&auth).expect("auth folder");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&auth, fs::Permissions::from_mode(0o700)).expect("auth mode");
        }
        root
    }

    #[cfg(unix)]
    #[test]
    fn a_finished_takeover_frees_its_lock_while_a_forked_child_still_holds_its_handle() {
        let _source = boot_source();
        let root = fixture_root();
        let lock = root.path().join("auth").join(TAKEOVER_LOCK);
        foreign_claim(root.path());
        let forked = std::rc::Rc::new(std::cell::RefCell::new(None));
        let slot = std::rc::Rc::clone(&forked);
        TAKEOVER_PROBE.set(Some(Box::new(move || {
            *slot.borrow_mut() = Some(crate::forked_child::HeldBeforeExec::fork());
        })));
        let owner = SessionOwner::take_with(root.path(), BRIEF);
        TAKEOVER_PROBE.set(None);
        let child = forked.borrow_mut().take();
        let free =
            crate::open_lock(&lock).map(|file| fs2::FileExt::try_lock_exclusive(&file).is_ok());
        let child = child.expect("the takeover forked a child under its lock");
        child.exec();
        owner
            .expect("the quiet foreign claim is reclaimed")
            .verify()
            .expect("ours");
        assert!(
            matches!(free, Ok(true)),
            "a child forked during the takeover and not yet started kept the takeover lock"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_finished_release_frees_the_takeover_lock_while_a_forked_child_still_holds_its_handle() {
        let _source = boot_source();
        let root = fixture_root();
        let lock = root.path().join("auth").join(TAKEOVER_LOCK);
        let owner = SessionOwner::take_with(root.path(), BRIEF).expect("claim taken");
        let forked = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&forked);
        *owner
            .claim
            .release_probe
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(move || {
            *slot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                Some(crate::forked_child::HeldBeforeExec::fork());
        }));
        owner.release_handle().release();
        let child = forked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
            .expect("the release forked a child under its lock");
        let free =
            crate::open_lock(&lock).map(|file| fs2::FileExt::try_lock_exclusive(&file).is_ok());
        child.exec();
        assert!(
            matches!(free, Ok(true)),
            "a child forked during the release and not yet started kept the takeover lock"
        );
    }

    #[test]
    fn samples_the_boot_identity_once_so_a_later_minute_never_makes_the_owner_stale() {
        let _source = boot_source();
        let _restore = RestoreSource;
        BOOT_READS.store(0, Ordering::SeqCst);
        process::set_test_boot_source(Some(drifting_boot));
        let root = fixture_root();
        let marker = root.path().join(SESSION_OWNER);
        let owner = SessionOwner::take(root.path()).expect("claim taken");
        let claim = fs::read(&marker).expect("claim written");
        let written: serde_json::Value = serde_json::from_slice(&claim).expect("claim json");
        assert_eq!(
            written.get("boot").and_then(serde_json::Value::as_u64),
            Some(1000)
        );
        assert_eq!(
            BOOT_READS.load(Ordering::SeqCst),
            1,
            "the identity is sampled once, at acquisition"
        );
        for _ in 0..3 {
            owner.verify().expect("the claim is still ours");
        }
        assert_eq!(
            BOOT_READS.load(Ordering::SeqCst),
            1,
            "verification never re-measures the boot identity"
        );
        assert_eq!(fs::read(&marker).expect("claim intact"), claim);
        drop(owner);
        assert!(!marker.exists(), "the owner removes its own claim");
    }

    const AT_ONCE: Duration = Duration::from_secs(5);

    static STEPPED_MINUTE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1003);

    fn stepped_boot() -> Option<(String, u64)> {
        let read = BOOT_READS.fetch_add(1, Ordering::SeqCst);
        let minute = if read == 0 {
            1000
        } else {
            STEPPED_MINUTE.load(Ordering::SeqCst)
        };
        Some(("owner-boot-test".into(), minute))
    }

    #[test]
    fn a_stepped_boot_minute_does_not_displace_a_live_owner() {
        let _source = boot_source();
        let _restore = RestoreSource;
        for stepped_minute in [1003, 997] {
            BOOT_READS.store(0, Ordering::SeqCst);
            STEPPED_MINUTE.store(stepped_minute, Ordering::SeqCst);
            process::set_test_boot_source(Some(stepped_boot));
            let root = fixture_root();
            let marker = root.path().join(SESSION_OWNER);
            let owner =
                SessionOwner::take_with_heartbeat(root.path(), BRIEF, Duration::from_millis(50))
                    .expect("owner acquires the claim");
            let held = fs::read(&marker).expect("claim bytes");
            let mut stepped = ThisMachine::sample().expect("this machine");
            stepped.boot = stepped_minute;
            assert_ne!(
                SessionOwner::verdict(&held, None, &stepped),
                Verdict::Dead,
                "the clock step to minute {stepped_minute} cannot establish that the live owner died"
            );
            let started = Instant::now();
            let second = SessionOwner::take(root.path());
            let took = started.elapsed();
            assert_eq!(
                second.err().map(|error| error.cause),
                Some(Cause::Busy),
                "a second start after a step to minute {stepped_minute}"
            );
            assert!(
                took < AT_ONCE,
                "a second start beside the live owner after a step to minute {stepped_minute} was refused only after {took:?}"
            );
            assert_eq!(fs::read(&marker).expect("claim bytes"), held);
            owner
                .verify()
                .expect("the live owner still holds the claim");
        }
    }

    fn crash_leftover_of_our_own_claim(
        root: &Path,
        edit: impl FnOnce(&mut serde_json::Value),
    ) -> (PathBuf, Vec<u8>) {
        let marker = root.join(SESSION_OWNER);
        let owner = SessionOwner::take_with(root, BRIEF).expect("a claim written on this machine");
        let mut claim: serde_json::Value =
            serde_json::from_slice(&owner.claim.bytes).expect("published claim JSON");
        drop(owner);
        assert!(!marker.exists(), "the clean owner removed its claim");
        claim["token"] = json!("crashed-before-release");
        edit(&mut claim);
        let leftover = serde_json::to_vec(&claim).expect("leftover claim JSON");
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options
            .open(&marker)
            .and_then(|mut file| file.write_all(&leftover))
            .expect("crash leftover written");
        (marker, leftover)
    }

    fn reclaimed_at_once(root: &Path, marker: &Path, leftover: &[u8], case: &str) {
        let started = Instant::now();
        let owner = SessionOwner::take(root)
            .unwrap_or_else(|error| panic!("{case}: not reclaimed: {error:?}"));
        let took = started.elapsed();
        assert!(
            took < AT_ONCE,
            "{case}: reclaimed only after {took:?}, not at once"
        );
        assert_ne!(fs::read(marker).expect("our claim"), leftover, "{case}");
        owner.verify().expect("the reclaimed claim is ours");
        drop(owner);
        assert!(!marker.exists(), "{case}");
    }

    #[cfg(unix)]
    fn running_pids_that_are_not_ours() -> Vec<u32> {
        vec![std::os::unix::process::parent_id()]
    }

    #[cfg(not(unix))]
    fn running_pids_that_are_not_ours() -> Vec<u32> {
        Vec::new()
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn a_crash_leftover_of_this_machine_and_boot_with_a_dead_pid_is_reclaimed_at_once() {
        let _source = boot_source();
        let root = fixture_root();
        let dead = ended_pid();
        let (marker, leftover) = crash_leftover_of_our_own_claim(root.path(), |claim| {
            claim["pid"] = json!(dead);
        });
        reclaimed_at_once(
            root.path(),
            &marker,
            &leftover,
            "a crash leftover of this machine and boot",
        );
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn a_crash_leftover_from_an_earlier_boot_of_this_machine_is_reclaimed_at_once() {
        let _source = boot_source();
        let mut pids = vec![ended_pid(), std::process::id()];
        pids.extend(running_pids_that_are_not_ours());
        for pid in pids {
            let root = fixture_root();
            let mut our_minute = 0;
            let (marker, leftover) = crash_leftover_of_our_own_claim(root.path(), |claim| {
                our_minute = claim["boot"].as_u64().expect("claim boot minute");
                claim["pid"] = json!(pid);
                claim["boot"] = json!(our_minute - 30);
                if let Some(boot_id) = claim.get("bootId").and_then(serde_json::Value::as_str) {
                    let earlier = if boot_id == OTHER_BOOT_ID {
                        LOCAL_BOOT_ID
                    } else {
                        OTHER_BOOT_ID
                    };
                    claim["bootId"] = json!(earlier);
                }
                if let Some(count) = claim.get("bootCount").and_then(serde_json::Value::as_u64) {
                    claim["bootCount"] = json!(if count > 1 { count - 1 } else { count + 1 });
                }
            });
            beat(
                &marker,
                SystemTime::UNIX_EPOCH + Duration::from_secs((our_minute - 10) * 60),
            );
            reclaimed_at_once(
                root.path(),
                &marker,
                &leftover,
                &format!("a leftover from an earlier boot of this machine naming pid {pid}"),
            );
        }
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn a_crash_leftover_without_a_machine_identity_is_watched_before_it_is_reclaimed() {
        let _source = boot_source();
        let root = fixture_root();
        let dead = ended_pid();
        let (marker, leftover) = crash_leftover_of_our_own_claim(root.path(), |claim| {
            claim["pid"] = json!(dead);
            if let Some(fields) = claim.as_object_mut() {
                fields.remove("machineId");
                fields.remove("bootCount");
                fields.remove("bootId");
            }
        });
        let started = Instant::now();
        let owner = SessionOwner::take_with(root.path(), BRIEF)
            .expect("an unproven quiet leftover is reclaimed after the watch");
        let took = started.elapsed();
        assert!(
            took >= BRIEF.foreign_quiet,
            "an unproven leftover was reclaimed after {took:?}, without the watch"
        );
        assert_ne!(fs::read(&marker).expect("our claim"), leftover);
        drop(owner);
    }

    #[cfg(any(unix, windows))]
    fn ended_pid() -> u32 {
        #[cfg(unix)]
        let mut command = std::process::Command::new("sh");
        #[cfg(unix)]
        command.args(["-c", "exit 0"]);
        #[cfg(windows)]
        let mut command = std::process::Command::new("cmd");
        #[cfg(windows)]
        command.args(["/D", "/C", "exit 0"]);
        let mut ended = command.spawn().expect("fixture process");
        let pid = ended.id();
        assert!(ended.wait().expect("fixture process exited").success());
        assert!(process::is_dead(pid), "fixture PID is dead");
        pid
    }

    fn a_twin_claim_is_watched_until_its_heartbeat_goes_quiet(boot_minute: u64, pid: u32) {
        let case = format!("twin booted at minute {boot_minute} with pid {pid}");
        let root = fixture_root();
        let marker = root.path().join(SESSION_OWNER);
        let other_boot = if process::boot_id().as_deref() == Some(OTHER_BOOT_ID) {
            LOCAL_BOOT_ID
        } else {
            OTHER_BOOT_ID
        };
        let held = serde_json::to_vec(&json!({
            "pid": pid,
            "host": "owner-boot-test",
            "boot": boot_minute,
            "bootId": other_boot,
            "writer": "rust",
            "token": "same-name-twin",
        }))
        .expect("twin claim JSON");
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&marker).expect("twin claim file");
        file.write_all(&held).expect("publish twin claim");
        file.set_modified(SystemTime::now()).expect("first beat");
        let (stop, stopped) = mpsc::channel::<()>();
        let heartbeat = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while let Err(RecvTimeoutError::Timeout) =
                stopped.recv_timeout(Duration::from_millis(40))
            {
                assert!(Instant::now() < deadline, "the twin heartbeat did not stop");
                file.set_modified(SystemTime::now())
                    .expect("twin heartbeat");
            }
        });
        let started = Instant::now();
        let second = SessionOwner::take_with(root.path(), BRIEF);
        drop(stop);
        heartbeat.join().expect("bounded twin heartbeat");
        assert_eq!(
            second.err().map(|error| error.cause),
            Some(Cause::Busy),
            "{case}"
        );
        assert!(started.elapsed() >= BRIEF.foreign_quiet, "{case}");
        assert_eq!(fs::read(&marker).expect("live twin claim"), held, "{case}");

        let started = Instant::now();
        let owner = SessionOwner::take_with(root.path(), BRIEF)
            .unwrap_or_else(|error| panic!("{case}: not reclaimed once quiet: {error:?}"));
        assert!(started.elapsed() >= BRIEF.foreign_quiet, "{case}");
        owner.verify().expect("the new owner holds the claim");
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn a_same_hostname_twin_keeps_its_claim_until_its_heartbeat_goes_quiet() {
        let _source = boot_source();
        let _restore = RestoreSource;
        process::set_test_boot_source(Some(fixed_boot));
        let ended = ended_pid();
        let this_pid = std::process::id();
        for (boot_minute, pid) in [
            (995, this_pid),
            (995, ended),
            (1000, this_pid),
            (1000, ended),
            (1005, this_pid),
            (1005, ended),
        ] {
            a_twin_claim_is_watched_until_its_heartbeat_goes_quiet(boot_minute, pid);
        }
        #[cfg(unix)]
        if process::boot_id().is_some() {
            for boot_minute in [995, 1000, 1005] {
                a_twin_claim_is_watched_until_its_heartbeat_goes_quiet(
                    boot_minute,
                    std::os::unix::process::parent_id(),
                );
            }
        }
    }

    #[test]
    fn a_fresh_claim_from_another_host_is_waited_for_and_reclaimed_once_its_heartbeat_goes_quiet() {
        let _source = boot_source();
        let root = fixture_root();
        let (marker, claim) = foreign_claim(root.path());
        let started = Instant::now();
        let owner = SessionOwner::take_with(root.path(), BRIEF)
            .expect("a quiet foreign claim is reclaimed after the wait");
        let waited = started.elapsed();
        assert!(
            waited >= BRIEF.foreign_quiet - Duration::from_millis(100),
            "the fresh claim was not waited for: {waited:?}"
        );
        assert!(waited < Duration::from_secs(5), "{waited:?}");
        assert_ne!(fs::read(&marker).expect("our claim"), claim);
        owner.verify().expect("the reclaimed claim is ours");
        drop(owner);
        assert!(!marker.exists());
    }

    #[test]
    fn a_claim_published_after_a_long_takeover_wait_starts_with_its_full_stale_interval() {
        let _source = boot_source();
        let patience = Patience {
            foreign_quiet: Duration::from_millis(1200),
            recheck: Duration::from_millis(50),
        };
        let second_dashboard = ("second-dashboard.invalid".to_owned(), 29_000_001);
        let root = fixture_root();
        let (marker, _) = foreign_claim(root.path());
        let owner = SessionOwner::take_with(root.path(), patience)
            .expect("the quiet foreign claim is reclaimed after the wait");
        let published = Instant::now();
        let verdict_for_second_dashboard = || {
            let (held, _metadata) = SessionOwner::read_claim(root.path(), &marker)
                .expect("claim readable")
                .expect("claim present");
            SessionOwner::verdict(&held, None, &judged(&second_dashboard, None))
        };
        assert_eq!(
            verdict_for_second_dashboard(),
            Verdict::ForeignFresh,
            "a claim just published after a long wait is not eligible for takeover"
        );
        thread::sleep(
            patience
                .foreign_quiet
                .saturating_sub(Duration::from_millis(300)),
        );
        assert!(published.elapsed() < patience.foreign_quiet);
        assert_eq!(
            verdict_for_second_dashboard(),
            Verdict::ForeignFresh,
            "the claim stays fresh until the stale threshold passes"
        );
        thread::sleep(
            patience.foreign_quiet.saturating_sub(published.elapsed()) + Duration::from_millis(200),
        );
        assert_eq!(
            verdict_for_second_dashboard(),
            Verdict::ForeignFresh,
            "one look at a foreign claim never proves it dead"
        );
        let (held, metadata) = SessionOwner::read_claim(root.path(), &marker)
            .expect("claim readable")
            .expect("claim present");
        let modified = metadata.modified().expect("heartbeat time");
        let watched_from = Instant::now();
        let mut watch = ForeignWatch::default();
        assert!(!watch.quiet(&held, Some(modified), watched_from, patience.foreign_quiet,));
        assert!(watch.quiet(
            &held,
            Some(modified),
            watched_from + patience.foreign_quiet,
            patience.foreign_quiet,
        ));
        assert!(!watch.quiet(
            &held,
            Some(modified + Duration::from_secs(1)),
            watched_from + patience.foreign_quiet + Duration::from_secs(1),
            patience.foreign_quiet,
        ));
        owner.verify().expect("the claim is still ours");
        drop(owner);
        assert!(!marker.exists());
    }

    #[test]
    fn a_claim_published_after_a_full_live_takeover_wait_is_fresh_to_a_third_dashboard() {
        let _source = boot_source();
        let third_dashboard = ("third-dashboard.invalid".to_owned(), 29_000_002);
        let root = fixture_root();
        let (marker, _) = foreign_claim(root.path());
        let started = Instant::now();
        let owner = SessionOwner::take(root.path()).expect("the killed claim is reclaimed");
        assert!(
            started.elapsed() >= FOREIGN_QUIET,
            "{:?}",
            started.elapsed()
        );
        let (held, metadata) = SessionOwner::read_claim(root.path(), &marker)
            .expect("claim readable")
            .expect("claim present");
        let age = metadata
            .modified()
            .ok()
            .and_then(|modified| SystemTime::now().duration_since(modified).ok())
            .unwrap_or_default();
        assert!(age < Duration::from_secs(1), "published claim age {age:?}");
        assert_eq!(
            SessionOwner::verdict(&held, None, &judged(&third_dashboard, None)),
            Verdict::ForeignFresh
        );
        owner.verify().expect("the reclaimed claim is ours");
    }

    fn other_dashboard_claim(marker: &Path) {
        let replacement = marker.with_extension("replacement");
        fs::write(
            &replacement,
            br#"{"pid":9,"host":"newcomer.invalid","boot":29000003,"writer":"rust","token":"newcomer"}"#,
        )
        .expect("newcomer claim");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&replacement, fs::Permissions::from_mode(0o600))
                .expect("newcomer mode");
        }
        fs::rename(&replacement, marker).expect("newcomer published");
    }

    #[test]
    fn a_release_waits_for_a_takeover_in_progress_and_leaves_the_newcomers_claim() {
        let _source = boot_source();
        let root = fixture_root();
        let marker = root.path().join(SESSION_OWNER);
        let owner = SessionOwner::take(root.path()).expect("claim taken");
        let lease =
            crate::open_lock(&root.path().join("auth").join(TAKEOVER_LOCK)).expect("takeover lock");
        fs2::FileExt::lock_exclusive(&lease).expect("newcomer holds the takeover lock");
        let release = owner.release_handle();
        let releasing = thread::spawn(move || release.release());
        thread::sleep(Duration::from_millis(300));
        assert!(
            marker.exists(),
            "the old owner removed the claim during a takeover"
        );
        other_dashboard_claim(&marker);
        fs2::FileExt::unlock(&lease).expect("takeover finished");
        releasing.join().expect("release thread");
        let left = fs::read(&marker).expect("the newcomer's claim survives");
        assert!(left.windows(8).any(|window| window == b"newcomer"));
        assert_eq!(
            owner.verify().err().map(|error| error.cause),
            Some(Cause::Busy)
        );
        drop(owner);
        assert!(
            marker.exists(),
            "dropping the old owner leaves the newcomer"
        );
    }

    #[test]
    fn concurrent_releases_remove_the_claim_once_and_never_a_newcomers() {
        let _source = boot_source();
        let root = fixture_root();
        let marker = root.path().join(SESSION_OWNER);
        let owner = SessionOwner::take(root.path()).expect("claim taken");
        let releases: Vec<_> = (0..8)
            .map(|_| {
                let release = owner.release_handle();
                thread::spawn(move || release.release())
            })
            .collect();
        for release in releases {
            release.join().expect("release thread");
        }
        assert!(!marker.exists());
        other_dashboard_claim(&marker);
        owner.release_handle().release();
        drop(owner);
        assert!(
            marker.exists(),
            "a later release never touches the newcomer"
        );
    }

    #[test]
    fn verification_refuses_a_claim_older_than_the_own_freshness_window_until_it_beats_again() {
        let _source = boot_source();
        let root = fixture_root();
        let marker = root.path().join(SESSION_OWNER);
        let owner = SessionOwner::take(root.path()).expect("claim taken");
        beat(
            &marker,
            SystemTime::now() - OWN_FRESHNESS - Duration::from_secs(1),
        );
        assert_eq!(
            owner.verify().err().map(|error| error.cause),
            Some(Cause::Busy),
            "a claim older than {OWN_FRESHNESS:?} is not trusted for a session"
        );
        beat(&marker, SystemTime::now());
        owner
            .verify()
            .expect("the same claim is trusted again once it beats");
    }

    #[test]
    fn a_claim_replaced_by_another_dashboard_signals_loss_from_the_heartbeat() {
        let _source = boot_source();
        let root = fixture_root();
        let marker = root.path().join(SESSION_OWNER);
        let owner = SessionOwner::take(root.path()).expect("claim taken");
        let (lost, signalled) = mpsc::channel();
        owner.release_handle().on_lost(move || {
            let _ = lost.send(());
        });
        other_dashboard_claim(&marker);
        signalled
            .recv_timeout(HEARTBEAT + Duration::from_secs(5))
            .expect("the heartbeat reports the lost claim");
        assert_eq!(
            owner.verify().err().map(|error| error.cause),
            Some(Cause::Busy)
        );
        let (late, late_signal) = mpsc::channel();
        owner.release_handle().on_lost(move || {
            let _ = late.send(());
        });
        late_signal
            .try_recv()
            .expect("a signal registered after the loss runs at once");
        drop(owner);
        assert!(
            marker.exists(),
            "the displaced owner leaves the newcomer's claim"
        );
    }

    #[test]
    fn a_heartbeat_that_cannot_restamp_the_claim_fresh_ends_it_as_lost() {
        let _source = boot_source();
        let root = fixture_root();
        let marker = root.path().join(SESSION_OWNER);
        let owner = SessionOwner::take(root.path()).expect("claim taken");
        let (lost, signalled) = mpsc::channel();
        owner.release_handle().on_lost(move || {
            let _ = lost.send(());
        });
        beat(
            &marker,
            SystemTime::now() - OWN_FRESHNESS - Duration::from_secs(1),
        );
        let elsewhere = root.path().join("elsewhere");
        fs::write(&elsewhere, b"beat").expect("scratch beat target");
        let file = File::options()
            .write(true)
            .open(&elsewhere)
            .expect("a writable beat target");
        assert_eq!(
            owner.claim.refresh(&file).err().map(|error| error.cause),
            Some(Cause::Busy),
            "a beat that leaves the claim stale refuses"
        );
        assert!(
            owner.claim.lost.load(Ordering::Acquire),
            "the failed beat left the claim looking held, so nothing reports it lost"
        );
        signalled
            .recv_timeout(Duration::from_secs(1))
            .expect("the failed beat reports the claim lost instead of dying quietly");
        assert!(
            marker.exists(),
            "a lost claim is reported, never removed by the owner that lost it"
        );
    }

    fn judged(identity: &(String, u64), boot_id: Option<&str>) -> ThisMachine {
        ThisMachine {
            host: identity.0.clone(),
            boot: identity.1,
            booted_at: None,
            boot_id: boot_id.map(str::to_owned),
            machine_id: None,
            boot_count: None,
        }
    }

    fn fixed_boot() -> Option<(String, u64)> {
        Some(("owner-boot-test".into(), 1000))
    }

    const LOCAL_BOOT_ID: &str = "c3334dcc-144b-4d34-a2c6-e92d106355c4";

    const OTHER_BOOT_ID: &str = "a714dda9-c228-4620-9ae3-f46bd28e4546";

    #[test]
    fn only_a_matching_boot_uuid_sets_the_boot_minute_aside() {
        let _source = boot_source();
        let root = fixture_root();
        let owner = SessionOwner::take_with(root.path(), BRIEF).expect("owner acquires the claim");
        let mut claim: serde_json::Value =
            serde_json::from_slice(&owner.claim.bytes).expect("published claim JSON");
        claim["token"] = json!("an-earlier-run-of-this-pid");
        let host = claim["host"].as_str().expect("claim host").to_owned();
        let minute = claim["boot"].as_u64().expect("claim boot minute");
        for (our_minute, saved, ours, expected) in [
            (
                minute + 3,
                LOCAL_BOOT_ID,
                Some(LOCAL_BOOT_ID),
                Verdict::Dead,
            ),
            (minute, LOCAL_BOOT_ID, Some(LOCAL_BOOT_ID), Verdict::Dead),
            (
                minute - 3,
                LOCAL_BOOT_ID,
                Some(LOCAL_BOOT_ID),
                Verdict::Dead,
            ),
            (
                minute + 3,
                OTHER_BOOT_ID,
                Some(LOCAL_BOOT_ID),
                Verdict::ForeignFresh,
            ),
            (
                minute,
                OTHER_BOOT_ID,
                Some(LOCAL_BOOT_ID),
                Verdict::ForeignFresh,
            ),
            (
                minute - 3,
                OTHER_BOOT_ID,
                Some(LOCAL_BOOT_ID),
                Verdict::ForeignFresh,
            ),
            (
                minute + 3,
                "invalid",
                Some(LOCAL_BOOT_ID),
                Verdict::ForeignFresh,
            ),
            (
                minute,
                "invalid",
                Some(LOCAL_BOOT_ID),
                Verdict::ForeignFresh,
            ),
            (
                minute - 3,
                "invalid",
                Some(LOCAL_BOOT_ID),
                Verdict::ForeignFresh,
            ),
            (minute, LOCAL_BOOT_ID, None, Verdict::ForeignFresh),
            (minute + 3, LOCAL_BOOT_ID, None, Verdict::ForeignFresh),
        ] {
            claim["bootId"] = json!(saved);
            let bytes = serde_json::to_vec(&claim).expect("claim JSON");
            assert_eq!(
                SessionOwner::verdict(&bytes, None, &judged(&(host.clone(), our_minute), ours)),
                expected,
                "saved {saved} judged from minute {our_minute} against {minute} with ours {ours:?}"
            );
        }
        drop(owner);
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn a_claim_without_a_valid_boot_uuid_and_a_dead_pid_is_watched_whatever_its_minute() {
        let pid = ended_pid();
        for (claim_minute, our_minute) in
            [(1000, 50_000), (1000, 1000), (1000, 1002), (50_000, 1000)]
        {
            let identity = ("owner-boot-test".to_owned(), our_minute);
            let legacy = json!({"pid": pid, "host": identity.0, "boot": claim_minute});
            for local in [None, Some(LOCAL_BOOT_ID)] {
                let legacy_bytes = serde_json::to_vec(&legacy).expect("legacy claim");
                assert_eq!(
                    SessionOwner::verdict(&legacy_bytes, None, &judged(&identity, local)),
                    Verdict::ForeignFresh,
                    "claim minute {claim_minute} judged from {our_minute}"
                );
                for invalid in [json!("not-a-uuid"), json!(5)] {
                    let mut claim = legacy.clone();
                    claim["bootId"] = invalid;
                    let bytes = serde_json::to_vec(&claim).expect("extended claim");
                    assert_eq!(
                        SessionOwner::verdict(&bytes, None, &judged(&identity, local)),
                        Verdict::ForeignFresh
                    );
                }
            }
        }
    }

    #[test]
    #[cfg(unix)]
    fn an_unproven_same_host_claim_is_refused_at_once_only_for_a_running_pid_near_our_boot_minute()
    {
        let dead = ended_pid();
        let live = std::os::unix::process::parent_id();
        let judged = |pid: u32, claim_boot: u64, our_boot: u64| {
            let claim = serde_json::to_vec(&json!({
                "pid": pid,
                "host": "owner-boot-test",
                "boot": claim_boot,
            }))
            .expect("claim json");
            let identity = ("owner-boot-test".to_owned(), our_boot);
            let fallback = SessionOwner::verdict(&claim, None, &judged(&identity, None));
            assert_eq!(
                SessionOwner::verdict(&claim, None, &judged(&identity, Some(LOCAL_BOOT_ID))),
                fallback
            );
            let mut other_boot: serde_json::Value =
                serde_json::from_slice(&claim).expect("claim json");
            other_boot["bootId"] = json!(OTHER_BOOT_ID);
            let other_boot = serde_json::to_vec(&other_boot).expect("claim json");
            assert_eq!(
                SessionOwner::verdict(&other_boot, None, &judged(&identity, None)),
                fallback,
                "without our own boot UUID a saved one proves nothing"
            );
            assert_eq!(
                SessionOwner::verdict(&other_boot, None, &judged(&identity, Some(LOCAL_BOOT_ID))),
                Verdict::ForeignFresh,
                "a different boot UUID is never judged by a process here"
            );
            fallback
        };
        for (pid, claim_boot, our_boot, verdict) in [
            (dead, 1000, 1000, Verdict::ForeignFresh),
            (dead, 1002, 1000, Verdict::ForeignFresh),
            (dead, 1003, 1000, Verdict::ForeignFresh),
            (dead, 998, 1000, Verdict::ForeignFresh),
            (dead, 997, 1000, Verdict::ForeignFresh),
            (live, 1000, 1000, Verdict::Held),
            (live, 1002, 1000, Verdict::Held),
            (live, 1003, 1000, Verdict::ForeignFresh),
            (live, 998, 1000, Verdict::Held),
            (live, 997, 1000, Verdict::ForeignFresh),
            (live, 997, 999, Verdict::Held),
        ] {
            assert_eq!(
                judged(pid, claim_boot, our_boot),
                verdict,
                "pid {} with claim boot {claim_boot} judged from boot {our_boot}",
                if pid == dead { "ended" } else { "running" }
            );
        }
    }

    #[test]
    fn a_claim_naming_this_pid_that_this_process_did_not_write_is_from_an_earlier_run() {
        let _source = boot_source();
        let _restore = RestoreSource;
        process::set_test_boot_source(Some(fixed_boot));
        let root = fixture_root();
        let marker = root.path().join(SESSION_OWNER);
        let mut earlier = json!({
            "pid": std::process::id(),
            "host": "owner-boot-test",
            "boot": 1000,
            "writer": "rust",
            "token": "earlier-run-of-this-container",
        });
        if let Some(boot_id) = process::boot_id() {
            earlier["bootId"] = json!(boot_id);
        }
        let earlier = serde_json::to_vec(&earlier).expect("claim json");
        fs::write(&marker, &earlier).expect("earlier claim");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&marker, fs::Permissions::from_mode(0o600)).expect("mode");
        }
        let started = Instant::now();
        let owner =
            SessionOwner::take_with(root.path(), BRIEF).expect("the earlier run's claim is dead");
        if process::boot_id().is_some() {
            assert!(
                started.elapsed() < BRIEF.foreign_quiet,
                "a claim proven to be from this boot is judged at once"
            );
        } else {
            assert!(
                started.elapsed() >= BRIEF.foreign_quiet,
                "without a boot identity the claim is watched first"
            );
        }
        assert_ne!(fs::read(&marker).expect("our claim"), earlier);
        assert_eq!(
            SessionOwner::take(root.path())
                .err()
                .map(|error| error.cause),
            Some(Cause::Busy),
            "a claim this process holds stays held"
        );
        drop(owner);
        assert!(!marker.exists());
    }

    #[test]
    fn a_claim_from_another_host_with_a_live_heartbeat_stays_refused() {
        let _source = boot_source();
        let root = fixture_root();
        let (marker, claim) = foreign_claim(root.path());
        let beating = Arc::new(AtomicBool::new(true));
        let heart = {
            let marker = marker.clone();
            let beating = Arc::clone(&beating);
            thread::spawn(move || {
                while beating.load(Ordering::Acquire) {
                    beat(&marker, SystemTime::now());
                    thread::sleep(Duration::from_millis(100));
                }
            })
        };
        let started = Instant::now();
        let refused = SessionOwner::take_with(root.path(), BRIEF);
        let waited = started.elapsed();
        beating.store(false, Ordering::Release);
        heart.join().expect("heartbeat thread");
        assert_eq!(refused.err().map(|error| error.cause), Some(Cause::Busy));
        assert!(waited < Duration::from_secs(5), "{waited:?}");
        assert_eq!(fs::read(&marker).expect("claim intact"), claim);
    }

    #[test]
    fn a_live_foreign_heartbeat_whose_clock_looks_old_stays_refused_while_it_keeps_beating() {
        let _source = boot_source();
        let root = fixture_root();
        let (marker, claim) = foreign_claim(root.path());
        let beating = Arc::new(AtomicBool::new(true));
        let heart = {
            let marker = marker.clone();
            let beating = Arc::clone(&beating);
            thread::spawn(move || {
                while beating.load(Ordering::Acquire) {
                    beat(
                        &marker,
                        SystemTime::now() - BRIEF.foreign_quiet - Duration::from_secs(2),
                    );
                    thread::sleep(Duration::from_millis(100));
                }
            })
        };
        let started = Instant::now();
        let refused = SessionOwner::take_with(root.path(), BRIEF);
        let waited = started.elapsed();
        beating.store(false, Ordering::Release);
        heart.join().expect("heartbeat thread");
        assert_eq!(refused.err().map(|error| error.cause), Some(Cause::Busy));
        assert!(waited < Duration::from_secs(5), "{waited:?}");
        assert_eq!(fs::read(&marker).expect("claim intact"), claim);
    }

    #[test]
    fn a_dead_foreign_claim_with_a_future_heartbeat_is_reclaimed_after_a_quiet_watch() {
        let _source = boot_source();
        let root = fixture_root();
        let (marker, claim) = foreign_claim(root.path());
        beat(&marker, SystemTime::now() + Duration::from_secs(60));
        let started = Instant::now();
        let owner = SessionOwner::take_with(root.path(), BRIEF)
            .expect("a quiet foreign claim is reclaimed whatever its clock said");
        let waited = started.elapsed();
        assert!(
            waited >= BRIEF.foreign_quiet - Duration::from_millis(100),
            "the claim was not watched for the quiet window: {waited:?}"
        );
        assert!(waited < Duration::from_secs(5), "{waited:?}");
        assert_ne!(fs::read(&marker).expect("our claim"), claim);
        owner.verify().expect("the reclaimed claim is ours");
        drop(owner);
        assert!(!marker.exists());
    }

    #[test]
    fn an_old_looking_foreign_claim_is_watched_for_the_quiet_window_before_it_is_reclaimed() {
        let _source = boot_source();
        let root = fixture_root();
        let (marker, claim) = foreign_claim(root.path());
        beat(&marker, SystemTime::now() - Duration::from_secs(60));
        let started = Instant::now();
        let owner = SessionOwner::take_with(root.path(), BRIEF)
            .expect("a quiet foreign claim is reclaimed after the watch");
        let waited = started.elapsed();
        assert!(
            waited >= BRIEF.foreign_quiet - Duration::from_millis(100),
            "an old-looking claim was taken without a quiet watch: {waited:?}"
        );
        assert!(waited < Duration::from_secs(5), "{waited:?}");
        assert_ne!(fs::read(&marker).expect("our claim"), claim);
        owner.verify().expect("the reclaimed claim is ours");
        drop(owner);
        assert!(!marker.exists());
    }

    #[test]
    fn a_release_with_a_live_heartbeat_never_reports_the_claim_lost() {
        let _source = boot_source();
        let root = fixture_root();
        let marker = root.path().join(SESSION_OWNER);
        let owner =
            SessionOwner::take_with_heartbeat(root.path(), BRIEF, Duration::from_millis(10))
                .expect("claim taken");
        let (lost, signalled) = mpsc::channel();
        owner.release_handle().on_lost(move || {
            let _ = lost.send(());
        });
        let (removed, remove_seen) = mpsc::channel();
        let (resume, wait_resume) = mpsc::channel();
        *owner
            .claim
            .release_probe
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Box::new(move || {
            let _ = removed.send(());
            let _ = wait_resume.recv();
        }));
        let release = owner.release_handle();
        let releasing = thread::spawn(move || release.release());
        remove_seen
            .recv_timeout(Duration::from_secs(2))
            .expect("the release reached the claim removal window");
        let deadline = Instant::now() + Duration::from_secs(2);
        while owner
            .heartbeat
            .as_ref()
            .is_some_and(|heartbeat| !heartbeat.is_finished())
            && Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(1));
        }
        assert!(
            owner
                .heartbeat
                .as_ref()
                .is_some_and(JoinHandle::is_finished),
            "the live heartbeat did not observe the removed claim"
        );
        let _ = resume.send(());
        releasing.join().expect("release thread");
        assert!(!marker.exists(), "the released claim is removed");
        assert!(
            signalled.try_recv().is_err(),
            "a clean release reported the claim as lost"
        );
        drop(owner);
    }

    #[test]
    fn a_released_claim_is_removed_and_refuses_later_verification() {
        let _source = boot_source();
        let root = fixture_root();
        let marker = root.path().join(SESSION_OWNER);
        let owner = SessionOwner::take(root.path()).expect("claim taken");
        let release = owner.release_handle();
        release.release();
        assert!(!marker.exists(), "the released claim is removed");
        assert_eq!(
            owner.verify().err().map(|error| error.cause),
            Some(Cause::Busy)
        );
        let next = SessionOwner::take(root.path()).expect("the next owner takes the claim");
        drop(owner);
        assert!(marker.exists(), "the old owner leaves the next claim alone");
        next.verify().expect("the next claim is intact");
        drop(next);
        assert!(!marker.exists());
    }

    struct LiveChild(std::process::Child);

    impl LiveChild {
        fn start() -> Self {
            #[cfg(unix)]
            let mut command = std::process::Command::new("cat");
            #[cfg(windows)]
            let mut command = {
                let mut command = std::process::Command::new("findstr");
                command.arg("never-typed");
                command
            };
            command
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null());
            let child = Self(command.spawn().expect("a live fixture process"));
            assert!(!process::is_dead(child.0.id()), "the fixture process runs");
            child
        }
    }

    impl Drop for LiveChild {
        fn drop(&mut self) {
            drop(self.0.stdin.take());
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    struct Heartbeat {
        stop: Option<mpsc::Sender<()>>,
        beating: Option<JoinHandle<()>>,
    }

    impl Heartbeat {
        fn start(marker: &Path) -> Self {
            let file = File::options()
                .write(true)
                .open(marker)
                .expect("the live owner's claim");
            let (stop, stopped) = mpsc::channel::<()>();
            let beating = thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(20);
                while let Err(RecvTimeoutError::Timeout) =
                    stopped.recv_timeout(Duration::from_millis(40))
                {
                    assert!(
                        Instant::now() < deadline,
                        "the owner heartbeat did not stop"
                    );
                    file.set_modified(SystemTime::now())
                        .expect("owner heartbeat");
                }
            });
            Self {
                stop: Some(stop),
                beating: Some(beating),
            }
        }
    }

    impl Drop for Heartbeat {
        fn drop(&mut self) {
            drop(self.stop.take());
            if let Some(beating) = self.beating.take() {
                let _ = beating.join();
            }
        }
    }

    fn refused_at_once_beside_a_live_owner_of_this_machine(owner_pid: u32, step: i64, case: &str) {
        let root = fixture_root();
        let (marker, claim) = crash_leftover_of_our_own_claim(root.path(), |claim| {
            let minute = claim["boot"].as_u64().expect("claim boot minute");
            claim["pid"] = json!(owner_pid);
            claim["token"] = json!("a-live-dashboard");
            claim["boot"] = json!(minute.saturating_add_signed(step));
        });
        let heartbeat = Heartbeat::start(&marker);
        let started = Instant::now();
        let second = SessionOwner::take(root.path());
        let took = started.elapsed();
        drop(heartbeat);
        assert_eq!(
            second.err().map(|error| error.cause),
            Some(Cause::Busy),
            "{case}: a second start beside the live owner"
        );
        assert!(
            took < AT_ONCE,
            "{case}: a second start beside the live owner was refused only after {took:?}"
        );
        assert_eq!(
            fs::read(&marker).expect("the live owner's claim"),
            claim,
            "{case}"
        );
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn a_second_start_beside_a_live_owner_of_this_machine_is_refused_at_once_after_a_boot_minute_step()
     {
        let _source = boot_source();
        let live = LiveChild::start();
        for step in [3, -3, 7 * 24 * 60, -7 * 24 * 60] {
            refused_at_once_beside_a_live_owner_of_this_machine(
                live.0.id(),
                step,
                &format!("the owner's boot minute is {step} minutes from ours"),
            );
        }
    }

    const OTHER_MACHINE_ID: &str = "8796a5b4c3d2e1f00f1e2d3c4b5a6978";

    struct RestoreProof;

    impl Drop for RestoreProof {
        fn drop(&mut self) {
            process::set_test_proof(None);
        }
    }

    fn windows_shape() -> process::TestProof {
        process::TestProof {
            boot_id: None,
            machine_id: Some(process::hash_machine_id(process::TEST_MACHINE_ID)),
            boot_count: Some(234),
        }
    }

    fn unix_shape() -> process::TestProof {
        process::TestProof {
            boot_id: Some(LOCAL_BOOT_ID.to_owned()),
            machine_id: Some(process::hash_machine_id(process::TEST_MACHINE_ID)),
            boot_count: None,
        }
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn each_identity_shape_reclaims_this_machines_crash_leftovers_at_once() {
        let _source = boot_source();
        let _restore = RestoreProof;
        let live = LiveChild::start();
        for (shape, proof) in [("windows", windows_shape()), ("unix", unix_shape())] {
            process::set_test_proof(Some(proof));
            let root = fixture_root();
            let dead = ended_pid();
            let (marker, leftover) = crash_leftover_of_our_own_claim(root.path(), |claim| {
                claim["pid"] = json!(dead);
                claim["boot"] = json!(claim["boot"].as_u64().expect("boot minute") + 7);
            });
            reclaimed_at_once(
                root.path(),
                &marker,
                &leftover,
                &format!("{shape}: a crash leftover of this boot with a stepped minute"),
            );
            for pid in [dead, live.0.id(), std::process::id()] {
                let root = fixture_root();
                let mut our_minute = 0;
                let (marker, leftover) = crash_leftover_of_our_own_claim(root.path(), |claim| {
                    our_minute = claim["boot"].as_u64().expect("boot minute");
                    claim["pid"] = json!(pid);
                    if claim.get("bootId").is_some() {
                        claim["bootId"] = json!(OTHER_BOOT_ID);
                    }
                    if claim.get("bootCount").is_some() {
                        claim["bootCount"] = json!(233);
                    }
                });
                beat(
                    &marker,
                    SystemTime::UNIX_EPOCH + Duration::from_secs((our_minute - 10) * 60),
                );
                reclaimed_at_once(
                    root.path(),
                    &marker,
                    &leftover,
                    &format!("{shape}: an earlier boot naming pid {pid}"),
                );
            }
        }
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn each_identity_shape_refuses_a_second_start_beside_a_live_owner_at_once() {
        let _source = boot_source();
        let _restore = RestoreProof;
        let live = LiveChild::start();
        for (shape, proof) in [("windows", windows_shape()), ("unix", unix_shape())] {
            process::set_test_proof(Some(proof));
            for step in [3, -3, 7 * 24 * 60, -7 * 24 * 60] {
                refused_at_once_beside_a_live_owner_of_this_machine(
                    live.0.id(),
                    step,
                    &format!("{shape}: the owner's boot minute is {step} minutes from ours"),
                );
            }
        }
    }

    fn this_machine(shape: &process::TestProof, booted_at: SystemTime) -> ThisMachine {
        ThisMachine {
            host: "owner-boot-test".into(),
            boot: 1000,
            booted_at: Some(booted_at),
            boot_id: shape.boot_id.clone(),
            machine_id: shape.machine_id.clone(),
            boot_count: shape.boot_count,
        }
    }

    fn saved_claim(pid: u32, boot: u64, fields: &[(&str, serde_json::Value)]) -> Vec<u8> {
        let mut claim = json!({
            "pid": pid,
            "host": "owner-boot-test",
            "boot": boot,
            "writer": "rust",
            "token": "an-earlier-dashboard",
        });
        for (name, value) in fields {
            claim[*name] = value.clone();
        }
        serde_json::to_vec(&claim).expect("claim json")
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn a_matching_machine_identity_proves_this_boot_or_an_earlier_one_and_nothing_else_does() {
        let dead = ended_pid();
        let live = LiveChild::start();
        let live = live.0.id();
        let booted_at = SystemTime::UNIX_EPOCH + Duration::from_secs(1000 * 60);
        let machine = json!(process::hash_machine_id(process::TEST_MACHINE_ID));
        let other_machine = json!(process::hash_machine_id(OTHER_MACHINE_ID));
        let long_before_boot = Some(booted_at - Duration::from_secs(3600));
        let just_before_boot = Some(booted_at - HEARTBEAT + Duration::from_secs(1));
        let after_boot = Some(booted_at + Duration::from_secs(60));
        let windows = windows_shape();
        let unix = unix_shape();
        let windows_proof =
            |count: u32| vec![("machineId", machine.clone()), ("bootCount", json!(count))];
        let unix_proof =
            |boot_id: &str| vec![("machineId", machine.clone()), ("bootId", json!(boot_id))];
        let mut rows = Vec::new();
        for (shape, this_boot, earlier_boot) in [
            (&windows, windows_proof(234), windows_proof(233)),
            (&unix, unix_proof(LOCAL_BOOT_ID), unix_proof(OTHER_BOOT_ID)),
        ] {
            for minute in [1000, 1003, 997, 1000 + 10_080, 1] {
                rows.push((shape, dead, minute, this_boot.clone(), None, Verdict::Dead));
                rows.push((
                    shape,
                    live,
                    minute,
                    this_boot.clone(),
                    after_boot,
                    Verdict::Held,
                ));
                rows.push((
                    shape,
                    dead,
                    minute,
                    earlier_boot.clone(),
                    long_before_boot,
                    Verdict::Dead,
                ));
                rows.push((
                    shape,
                    live,
                    minute,
                    earlier_boot.clone(),
                    long_before_boot,
                    Verdict::Dead,
                ));
                for beat in [None, just_before_boot, after_boot] {
                    rows.push((
                        shape,
                        dead,
                        minute,
                        earlier_boot.clone(),
                        beat,
                        Verdict::ForeignFresh,
                    ));
                }
            }
            for proof in [this_boot.clone(), earlier_boot.clone()] {
                let mut twin = proof.clone();
                twin[0].1 = other_machine.clone();
                rows.push((
                    shape,
                    dead,
                    1000,
                    twin.clone(),
                    long_before_boot,
                    Verdict::ForeignFresh,
                ));
                rows.push((
                    shape,
                    live,
                    1000,
                    twin,
                    long_before_boot,
                    Verdict::ForeignFresh,
                ));
            }
        }
        for (index, (shape, pid, minute, fields, beat, expected)) in rows.into_iter().enumerate() {
            let held = saved_claim(pid, minute, &fields);
            let this = this_machine(shape, booted_at);
            assert_eq!(
                SessionOwner::verdict(&held, beat, &this),
                expected,
                "row {index}: pid {} at minute {minute}, last beat {beat:?}",
                if pid == dead { "ended" } else { "running" }
            );
        }
    }

    #[test]
    #[cfg(any(unix, windows))]
    fn a_missing_or_damaged_machine_identity_never_counts_as_this_machine() {
        let dead = ended_pid();
        let booted_at = SystemTime::UNIX_EPOCH + Duration::from_secs(1000 * 60);
        let long_before_boot = Some(booted_at - Duration::from_secs(3600));
        let machine = process::hash_machine_id(process::TEST_MACHINE_ID);
        let damaged_machines = [
            None,
            Some(json!("")),
            Some(json!(machine.to_ascii_uppercase())),
            Some(json!(&machine[..63])),
            Some(json!(format!("{machine}0"))),
            Some(json!(process::TEST_MACHINE_ID)),
            Some(json!(5)),
            Some(serde_json::Value::Null),
            Some(json!({"id": machine})),
        ];
        let windows = this_machine(&windows_shape(), booted_at);
        let unix = this_machine(&unix_shape(), booted_at);
        for (index, damaged) in damaged_machines.iter().enumerate() {
            let with = |mut fields: Vec<(&'static str, serde_json::Value)>| {
                if let Some(damaged) = damaged {
                    fields.push(("machineId", damaged.clone()));
                }
                fields
            };
            for (this, fields, beat, expected, case) in [
                (
                    &windows,
                    with(vec![("bootCount", json!(234))]),
                    None,
                    Verdict::ForeignFresh,
                    "same counter",
                ),
                (
                    &windows,
                    with(vec![("bootCount", json!(233))]),
                    long_before_boot,
                    Verdict::ForeignFresh,
                    "earlier counter",
                ),
                (
                    &unix,
                    with(vec![("bootId", json!(OTHER_BOOT_ID))]),
                    long_before_boot,
                    Verdict::ForeignFresh,
                    "earlier boot UUID",
                ),
                (
                    &unix,
                    with(vec![("bootId", json!(LOCAL_BOOT_ID))]),
                    None,
                    Verdict::Dead,
                    "this boot UUID, as older builds proved it",
                ),
            ] {
                assert_eq!(
                    SessionOwner::verdict(&saved_claim(dead, 1000, &fields), beat, this),
                    expected,
                    "damaged machine identity {index}: {case}"
                );
            }
        }
        let mut unknown_here = this_machine(&windows_shape(), booted_at);
        unknown_here.machine_id = None;
        for count in [234, 233] {
            let held = saved_claim(
                dead,
                1000,
                &[("machineId", json!(machine)), ("bootCount", json!(count))],
            );
            assert_eq!(
                SessionOwner::verdict(&held, long_before_boot, &unknown_here),
                Verdict::ForeignFresh,
                "a machine that cannot read its own identity proves nothing with counter {count}"
            );
        }
        for (index, count) in [
            json!(0),
            json!(-1),
            json!("234"),
            json!(4_294_967_530_u64),
            json!(234.5),
            serde_json::Value::Null,
        ]
        .into_iter()
        .enumerate()
        {
            let held = saved_claim(
                dead,
                1000,
                &[("machineId", json!(machine)), ("bootCount", count)],
            );
            for beat in [None, long_before_boot] {
                assert_eq!(
                    SessionOwner::verdict(&held, beat, &windows),
                    Verdict::ForeignFresh,
                    "damaged boot counter {index}"
                );
            }
        }
    }

    #[test]
    fn the_claim_keeps_every_field_older_dashboards_read_and_adds_the_machine_identity() {
        let _source = boot_source();
        let _restore = RestoreProof;
        for (shape, proof) in [("windows", windows_shape()), ("unix", unix_shape())] {
            process::set_test_proof(Some(proof.clone()));
            let root = fixture_root();
            let owner = SessionOwner::take_with(root.path(), BRIEF).expect("claim taken");
            let claim: serde_json::Value =
                serde_json::from_slice(&owner.claim.bytes).expect("claim json");
            let mut names: Vec<_> = claim
                .as_object()
                .expect("claim object")
                .keys()
                .map(String::as_str)
                .collect();
            names.sort_unstable();
            let mut expected = vec!["boot", "host", "machineId", "pid", "token", "writer"];
            expected.extend(proof.boot_id.as_ref().map(|_| "bootId"));
            expected.extend(proof.boot_count.map(|_| "bootCount"));
            expected.sort_unstable();
            assert_eq!(names, expected, "{shape}");
            assert!(claim["pid"].is_u64() && claim["boot"].is_u64(), "{shape}");
            assert!(
                claim["host"].is_string() && claim["token"].is_string(),
                "{shape}"
            );
            assert_eq!(claim["machineId"], json!(proof.machine_id), "{shape}");
            assert_eq!(
                claim.get("bootCount").and_then(serde_json::Value::as_u64),
                proof.boot_count.map(u64::from),
                "{shape}"
            );
            assert_eq!(
                claim.get("bootId").and_then(serde_json::Value::as_str),
                proof.boot_id.as_deref(),
                "{shape}"
            );
            drop(owner);
        }
    }
}
