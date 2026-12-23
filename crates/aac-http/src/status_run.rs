use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::io::AsyncReadExt;

#[derive(Clone)]
pub(crate) struct RunCancel {
    token: aac_transport::CancellationToken,
    deadline: Option<tokio::time::Instant>,
}

impl RunCancel {
    pub(crate) fn disabled() -> Self {
        Self {
            token: aac_transport::CancellationToken::new(),
            deadline: None,
        }
    }

    pub(crate) fn new(
        token: aac_transport::CancellationToken,
        deadline: Option<tokio::time::Instant>,
    ) -> Self {
        Self { token, deadline }
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.token.is_cancelled()
    }

    #[cfg(test)]
    pub(crate) fn deadline(&self) -> Option<tokio::time::Instant> {
        self.deadline
    }

    #[cfg(test)]
    pub(crate) async fn cancelled(&self) {
        self.token.cancelled().await;
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Run {
    pub code: Option<i32>,
    pub stdout: String,
    pub timed_out: bool,
    pub missing: bool,
}

pub(crate) fn deadline_budget(timeout_ms: u64) -> (Duration, Duration) {
    let reserve = (timeout_ms / 5).clamp(1, 250).min(timeout_ms);
    (
        Duration::from_millis(timeout_ms.saturating_sub(reserve)),
        Duration::from_millis(reserve),
    )
}

fn run_sync_deadlines(
    started: std::time::Instant,
    timeout_ms: u64,
) -> (std::time::Instant, std::time::Instant) {
    let (active_budget, cleanup_budget) = deadline_budget(timeout_ms);
    let active = started + active_budget;
    (active, active + cleanup_budget)
}

pub(crate) fn child_env() -> Vec<(String, String)> {
    let allowed = [
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "LANG",
        "SSH_AUTH_SOCK",
        "USERPROFILE",
        "SystemRoot",
        "ComSpec",
        "PATHEXT",
        "ProgramData",
    ];
    let mut env: Vec<(String, String)> = std::env::vars()
        .filter(|(name, _)| allowed.iter().any(|key| key.eq_ignore_ascii_case(name)))
        .collect();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&path)
        .filter(|dir| !dir.as_os_str().is_empty())
        .collect();
    if let Some(home) = std::env::var_os("HOME") {
        let local = Path::new(&home).join(".local/bin");
        if !dirs.contains(&local) {
            dirs.push(local);
        }
    }
    if let Ok(path) = std::env::join_paths(dirs) {
        env.retain(|(name, _)| !name.eq_ignore_ascii_case("PATH"));
        env.push(("PATH".to_owned(), path.to_string_lossy().into_owned()));
    }
    env
}

#[cfg(unix)]
#[allow(unsafe_code)]
mod unix_process_group {
    use std::os::unix::io::AsRawFd;
    use std::time::Duration;

    pub(super) fn make_pipe_nonblocking(pipe: &std::process::ChildStdout) -> bool {
        let fd = pipe.as_raw_fd();
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        flags >= 0 && unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } >= 0
    }

    pub(super) fn kill_process_group(pid: u32) -> bool {
        unsafe { libc::kill(-(pid as i32), libc::SIGKILL) == 0 }
    }

    pub(super) fn process_group_exists(pid: u32) -> bool {
        if unsafe { libc::kill(-(pid as i32), 0) } == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }

    pub(super) fn wait_group_empty_until(pid: u32, deadline: std::time::Instant) -> bool {
        while process_group_exists(pid) {
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        true
    }

    pub(super) fn wait_group_empty_for(pid: u32, duration: Duration) -> bool {
        wait_group_empty_until(pid, std::time::Instant::now() + duration)
    }

    pub(super) async fn wait_group_empty_until_async(
        pid: u32,
        deadline: tokio::time::Instant,
    ) -> bool {
        while process_group_exists(pid) {
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        true
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows_job {
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
        QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};

    const CREATE_SUSPENDED: u32 = 0x0000_0004;

    fn for_each_process_thread(pid: u32, mut visit: impl FnMut(u32) -> bool) {
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
        if snapshot.is_null() || snapshot == INVALID_HANDLE_VALUE {
            return;
        }
        let mut entry = THREADENTRY32 {
            dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut more = unsafe { Thread32First(snapshot, &mut entry) } != 0;
        while more {
            if entry.th32OwnerProcessID == pid && !visit(entry.th32ThreadID) {
                break;
            }
            more = unsafe { Thread32Next(snapshot, &mut entry) } != 0;
        }
        let _ = unsafe { CloseHandle(snapshot) };
    }

    pub(super) fn resume_process(pid: u32) -> bool {
        let mut matched = false;
        let mut resumed = false;
        for_each_process_thread(pid, |thread_id| {
            matched = true;
            let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, thread_id) };
            if thread.is_null() {
                return true;
            }
            if unsafe { ResumeThread(thread) } != u32::MAX {
                resumed = true;
            }
            let _ = unsafe { CloseHandle(thread) };
            true
        });
        matched && resumed
    }

    pub(super) trait SuspendedCommand {
        type Child;
        fn spawn_suspended(&mut self) -> std::io::Result<Self::Child>;
        fn child_pid(child: &Self::Child) -> Option<u32>;
        fn child_process(child: &Self::Child) -> Option<usize>;
    }

    impl SuspendedCommand for std::process::Command {
        type Child = std::process::Child;

        fn spawn_suspended(&mut self) -> std::io::Result<Self::Child> {
            use std::os::windows::process::CommandExt;
            self.creation_flags(CREATE_SUSPENDED);
            self.spawn()
        }

        fn child_pid(child: &Self::Child) -> Option<u32> {
            Some(child.id())
        }

        fn child_process(child: &Self::Child) -> Option<usize> {
            use std::os::windows::io::AsRawHandle;
            Some(child.as_raw_handle() as usize)
        }
    }

    impl SuspendedCommand for tokio::process::Command {
        type Child = tokio::process::Child;

        fn spawn_suspended(&mut self) -> std::io::Result<Self::Child> {
            self.creation_flags(CREATE_SUSPENDED);
            self.spawn()
        }

        fn child_pid(child: &Self::Child) -> Option<u32> {
            child.id()
        }

        fn child_process(child: &Self::Child) -> Option<usize> {
            child.raw_handle().map(|handle| handle as usize)
        }
    }

    pub(super) fn spawn_tree_child<C: SuspendedCommand>(
        command: &mut C,
    ) -> std::io::Result<(C::Child, Option<ProcessJob>)> {
        let child = command.spawn_suspended()?;
        let job = C::child_pid(&child)
            .zip(C::child_process(&child))
            .and_then(|(pid, process)| {
                let job = ProcessJob::create()?;
                if !job.assign(process) {
                    return None;
                }
                #[cfg(test)]
                {
                    assert_eq!(
                        ProcessJob::threads_are_suspended(pid),
                        Some(true),
                        "the child resumed before joining the job"
                    );
                    assert!(
                        job.holds(process),
                        "the child must be in the job before it resumes"
                    );
                }
                if !resume_process(pid) {
                    return None;
                }
                Some(job)
            });
        Ok((child, job))
    }

    pub(super) struct ProcessJob {
        handle: usize,
    }

    impl ProcessJob {
        pub(super) fn create() -> Option<Self> {
            let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if handle.is_null() {
                return None;
            }
            let job = Self {
                handle: handle as usize,
            };
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = unsafe {
                SetInformationJobObject(
                    job.handle(),
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const core::ffi::c_void,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            };
            if ok == 0 {
                return None;
            }
            Some(job)
        }

        fn handle(&self) -> HANDLE {
            self.handle as HANDLE
        }

        pub(super) fn assign(&self, process: usize) -> bool {
            unsafe { AssignProcessToJobObject(self.handle(), process as HANDLE) != 0 }
        }

        pub(super) fn terminate(&self) {
            let _ = unsafe { TerminateJobObject(self.handle(), 1) };
        }

        pub(super) fn active_processes(&self) -> Option<u32> {
            let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
            let mut used = 0_u32;
            let ok = unsafe {
                QueryInformationJobObject(
                    self.handle(),
                    JobObjectBasicAccountingInformation,
                    &mut info as *mut _ as *mut core::ffi::c_void,
                    std::mem::size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                    &mut used,
                )
            };
            (ok != 0).then_some(info.ActiveProcesses)
        }

        pub(super) fn wait_empty_until(&self, deadline: std::time::Instant) -> bool {
            loop {
                match self.active_processes() {
                    Some(0) | None => return true,
                    Some(_) if std::time::Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Some(_) => return false,
                }
            }
        }

        pub(super) fn wait_empty_for(&self, duration: Duration) -> bool {
            self.wait_empty_until(std::time::Instant::now() + duration)
        }

        #[cfg(test)]
        fn holds(&self, process: usize) -> bool {
            use windows_sys::Win32::System::JobObjects::IsProcessInJob;
            let mut inside = 0;
            let answered = unsafe { IsProcessInJob(process as HANDLE, self.handle(), &mut inside) };
            answered != 0 && inside != 0
        }

        #[cfg(test)]
        pub(super) fn threads_are_suspended(pid: u32) -> Option<bool> {
            use windows_sys::Win32::System::Threading::SuspendThread;
            let mut found = false;
            let mut all = true;
            for_each_process_thread(pid, |thread_id| {
                let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, thread_id) };
                if thread.is_null() {
                    all = false;
                    return true;
                }
                found = true;
                let previous = unsafe { SuspendThread(thread) };
                if previous == u32::MAX {
                    all = false;
                } else {
                    all &= previous > 0;
                    if unsafe { ResumeThread(thread) } == u32::MAX {
                        all = false;
                    }
                }
                let _ = unsafe { CloseHandle(thread) };
                true
            });
            found.then_some(all)
        }

        pub(super) async fn wait_empty_until_async(&self, deadline: tokio::time::Instant) -> bool {
            loop {
                match self.active_processes() {
                    Some(0) | None => return true,
                    Some(_) if tokio::time::Instant::now() < deadline => {
                        tokio::time::sleep(Duration::from_millis(1)).await;
                    }
                    Some(_) => return false,
                }
            }
        }
    }

    impl Drop for ProcessJob {
        fn drop(&mut self) {
            let _ = unsafe { CloseHandle(self.handle()) };
        }
    }
}

#[cfg(windows)]
use windows_job::ProcessJob;

static HELPER_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

enum PipeEvent {
    Bytes(Vec<u8>),
    End,
    Error,
}

struct PipeReader {
    cancel: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl PipeReader {
    fn start(
        pipe: std::process::ChildStdout,
    ) -> Option<(std::sync::mpsc::Receiver<PipeEvent>, Self)> {
        #[cfg(unix)]
        if !unix_process_group::make_pipe_nonblocking(&pipe) {
            return None;
        }
        let (events, rx) = std::sync::mpsc::sync_channel(2);
        let cancel = Arc::new(AtomicBool::new(false));
        let thread_cancel = Arc::clone(&cancel);
        let thread = std::thread::spawn(move || read_pipe(pipe, events, thread_cancel));
        Some((
            rx,
            Self {
                cancel,
                thread: Some(thread),
            },
        ))
    }
}

impl Drop for PipeReader {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn send_pipe_event(
    events: &std::sync::mpsc::SyncSender<PipeEvent>,
    event: PipeEvent,
    cancel: &AtomicBool,
) -> bool {
    let mut event = Some(event);
    loop {
        if cancel.load(Ordering::Acquire) {
            return false;
        }
        let Some(value) = event.take() else {
            return false;
        };
        match events.try_send(value) {
            Ok(()) => return true,
            Err(std::sync::mpsc::TrySendError::Full(value)) => {
                event = Some(value);
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => return false,
        }
    }
}

fn read_pipe(
    mut pipe: std::process::ChildStdout,
    events: std::sync::mpsc::SyncSender<PipeEvent>,
    cancel: Arc<AtomicBool>,
) {
    use std::io::Read;
    let mut buffer = [0_u8; 8192];
    loop {
        if cancel.load(Ordering::Acquire) {
            return;
        }
        match pipe.read(&mut buffer) {
            Ok(0) => {
                let _ = send_pipe_event(&events, PipeEvent::End, &cancel);
                return;
            }
            Ok(count) => {
                if !send_pipe_event(&events, PipeEvent::Bytes(buffer[..count].to_vec()), &cancel) {
                    return;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(_) => {
                let _ = send_pipe_event(&events, PipeEvent::Error, &cancel);
                return;
            }
        }
    }
}

struct SyncTreeChild {
    child: std::process::Child,
    pid: u32,
    #[cfg(windows)]
    job: Option<ProcessJob>,
    cleaned: bool,
}

#[cfg(unix)]
fn sync_tree_child(command: &mut std::process::Command) -> std::io::Result<Option<SyncTreeChild>> {
    let child = command.spawn()?;
    Ok(Some(SyncTreeChild {
        pid: child.id(),
        child,
        cleaned: false,
    }))
}

#[cfg(windows)]
fn sync_tree_child(command: &mut std::process::Command) -> std::io::Result<Option<SyncTreeChild>> {
    let (mut child, job) = windows_job::spawn_tree_child(command)?;
    let Some(job) = job else {
        let _ = child.kill();
        let _ = child.wait();
        return Ok(None);
    };
    Ok(Some(SyncTreeChild {
        pid: child.id(),
        child,
        job: Some(job),
        cleaned: false,
    }))
}

impl SyncTreeChild {
    fn start_kill(&mut self) {
        #[cfg(unix)]
        if !unix_process_group::kill_process_group(self.pid) {
            let _ = self.child.kill();
        }
        #[cfg(windows)]
        {
            if let Some(job) = &self.job {
                job.terminate();
            } else {
                let _ = self.child.kill();
            }
        }
    }

    fn reap_until(&mut self, deadline: std::time::Instant) -> bool {
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) | Err(_) => return true,
                Ok(None) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Ok(None) => return false,
            }
        }
    }

    fn cleanup(&mut self, deadline: std::time::Instant) -> bool {
        if self.cleaned {
            return true;
        }
        self.start_kill();
        let reaped = self.reap_until(deadline);
        #[cfg(unix)]
        let empty = unix_process_group::wait_group_empty_until(self.pid, deadline);
        #[cfg(windows)]
        let empty = self
            .job
            .as_ref()
            .map(|job| job.wait_empty_until(deadline))
            .unwrap_or(true);
        self.cleaned = reaped && empty;
        self.cleaned
    }
}

impl Drop for SyncTreeChild {
    fn drop(&mut self) {
        if self.cleaned {
            return;
        }
        self.start_kill();
        let deadline = std::time::Instant::now() + Duration::from_millis(50);
        let _ = self.reap_until(deadline);
        #[cfg(unix)]
        let _ = unix_process_group::wait_group_empty_for(self.pid, Duration::from_millis(20));
        #[cfg(windows)]
        if let Some(job) = &self.job {
            let _ = job.wait_empty_for(Duration::from_millis(20));
        }
    }
}

#[cfg(test)]
thread_local! {
    static RUN_SYNC_DEADLINES: std::cell::Cell<
        Option<(std::time::Instant, std::time::Instant, std::time::Instant)>,
    > = const { std::cell::Cell::new(None) };
}

pub(crate) fn run_sync(file: &Path, args: &[String], timeout_ms: u64, max_bytes: usize) -> Run {
    let started = std::time::Instant::now();
    let (active_deadline, hard_deadline) = run_sync_deadlines(started, timeout_ms);
    let mut command = std::process::Command::new(file);
    command
        .args(args)
        .env_clear()
        .envs(child_env())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut tree = match sync_tree_child(&mut command) {
        Ok(Some(tree)) => tree,
        Ok(None) => return Run::default(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Run {
                missing: true,
                ..Run::default()
            };
        }
        Err(_) => return Run::default(),
    };
    let Some(child_stdout) = tree.child.stdout.take() else {
        tree.cleanup(hard_deadline);
        return Run::default();
    };
    let Some((rx, reader)) = PipeReader::start(child_stdout) else {
        tree.cleanup(hard_deadline);
        return Run::default();
    };
    let mut stdout = Vec::new();
    let mut pipe_open = true;
    let mut exited = false;
    let mut code = None;
    let mut timed_out = false;
    let mut failed = false;
    #[cfg(test)]
    RUN_SYNC_DEADLINES.with(|slot| slot.set(Some((started, active_deadline, hard_deadline))));
    'run: loop {
        if !exited {
            match tree.child.try_wait() {
                Ok(Some(status)) => {
                    exited = true;
                    code = status.code();
                }
                Ok(None) => {}
                Err(_) => {
                    failed = true;
                    break 'run;
                }
            }
        }
        if exited && !pipe_open {
            break 'run;
        }
        let now = std::time::Instant::now();
        if now >= active_deadline {
            timed_out = true;
            break 'run;
        }
        let wait = (active_deadline - now).min(Duration::from_millis(5));
        if !pipe_open {
            std::thread::sleep(wait);
            continue;
        }
        match rx.recv_timeout(wait) {
            Ok(PipeEvent::Bytes(bytes)) => {
                if stdout.len() + bytes.len() > max_bytes {
                    failed = true;
                    break 'run;
                }
                stdout.extend_from_slice(&bytes);
            }
            Ok(PipeEvent::End) => pipe_open = false,
            Ok(PipeEvent::Error) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                failed = true;
                break 'run;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    let cleanup_ok = tree.cleanup(hard_deadline);
    drop(reader);
    if timed_out {
        return Run {
            timed_out: true,
            ..Run::default()
        };
    }
    if failed || !cleanup_ok || !exited || pipe_open {
        return Run::default();
    }
    Run {
        code,
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        timed_out: false,
        missing: false,
    }
}

pub(crate) async fn run(file: &Path, args: &[String], timeout_ms: u64, max_bytes: usize) -> Run {
    let _guard = HELPER_LOCK.lock().await;
    run_unlocked(file, args, timeout_ms, max_bytes, RunCancel::disabled()).await
}

pub(crate) async fn run_machine_cancellable(
    file: &Path,
    args: &[String],
    timeout_ms: u64,
    max_bytes: usize,
    cancel: RunCancel,
) -> Run {
    run_unlocked(file, args, timeout_ms, max_bytes, cancel).await
}

struct AsyncTreeChild {
    child: tokio::process::Child,
    pid: u32,
    #[cfg(windows)]
    job: Option<ProcessJob>,
    cleaned: bool,
}

#[cfg(unix)]
async fn async_tree_child(
    command: &mut tokio::process::Command,
) -> std::io::Result<Option<AsyncTreeChild>> {
    let mut child = command.spawn()?;
    let Some(pid) = child.id() else {
        let _ = child.kill().await;
        return Ok(None);
    };
    Ok(Some(AsyncTreeChild {
        child,
        pid,
        cleaned: false,
    }))
}

#[cfg(windows)]
async fn async_tree_child(
    command: &mut tokio::process::Command,
) -> std::io::Result<Option<AsyncTreeChild>> {
    let (mut child, job) = windows_job::spawn_tree_child(command)?;
    let Some(job) = job else {
        let _ = child.kill().await;
        return Ok(None);
    };
    let Some(pid) = child.id() else {
        let _ = child.kill().await;
        return Ok(None);
    };
    Ok(Some(AsyncTreeChild {
        child,
        pid,
        job: Some(job),
        cleaned: false,
    }))
}

impl AsyncTreeChild {
    fn start_kill(&mut self) {
        #[cfg(unix)]
        if !unix_process_group::kill_process_group(self.pid) {
            let _ = self.child.start_kill();
        }
        #[cfg(windows)]
        {
            if let Some(job) = &self.job {
                job.terminate();
            } else {
                let _ = self.child.start_kill();
            }
        }
    }

    async fn cleanup(&mut self, deadline: tokio::time::Instant) -> bool {
        if self.cleaned {
            return true;
        }
        self.start_kill();
        let reaped = match tokio::time::timeout_at(deadline, self.child.wait()).await {
            Ok(Ok(_)) | Ok(Err(_)) => true,
            Err(_) => false,
        };
        #[cfg(unix)]
        let empty = unix_process_group::wait_group_empty_until_async(self.pid, deadline).await;
        #[cfg(windows)]
        let empty = match &self.job {
            Some(job) => job.wait_empty_until_async(deadline).await,
            None => true,
        };
        self.cleaned = reaped && empty;
        self.cleaned
    }
}

impl Drop for AsyncTreeChild {
    fn drop(&mut self) {
        if self.cleaned {
            return;
        }
        self.start_kill();
        let deadline = std::time::Instant::now() + Duration::from_millis(50);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) | Err(_) => break,
                Ok(None) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Ok(None) => break,
            }
        }
        #[cfg(unix)]
        let _ = unix_process_group::wait_group_empty_for(self.pid, Duration::from_millis(20));
        #[cfg(windows)]
        if let Some(job) = &self.job {
            let _ = job.wait_empty_for(Duration::from_millis(20));
        }
    }
}

async fn run_unlocked(
    file: &Path,
    args: &[String],
    timeout_ms: u64,
    max_bytes: usize,
    cancel: RunCancel,
) -> Run {
    let started = tokio::time::Instant::now();
    let (active_budget, cleanup_budget) = deadline_budget(timeout_ms);
    let active_deadline = started + active_budget;
    let mut command = tokio::process::Command::new(file);
    command
        .args(args)
        .env_clear()
        .envs(child_env())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut tree = match async_tree_child(&mut command).await {
        Ok(Some(tree)) => tree,
        Ok(None) => return Run::default(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Run {
                missing: true,
                ..Run::default()
            };
        }
        Err(_) => {
            return Run {
                code: None,
                ..Run::default()
            };
        }
    };
    let Some(mut child_stdout) = tree.child.stdout.take() else {
        let deadline = tokio::time::Instant::now() + cleanup_budget;
        tree.cleanup(deadline).await;
        return Run::default();
    };
    let mut stdout = Vec::new();
    let mut pipe_open = true;
    let mut exited = false;
    let mut code = None;
    let mut timed_out = false;
    let mut failed = false;
    let mut buffer = [0_u8; 8192];
    'run: loop {
        if exited && !pipe_open {
            break 'run;
        }
        tokio::select! {
            _ = cancel.token.cancelled() => {
                timed_out = true;
                break 'run;
            }
            _ = tokio::time::sleep_until(active_deadline) => {
                timed_out = true;
                break 'run;
            }
            waited = tree.child.wait(), if !exited => {
                exited = true;
                match waited {
                    Ok(status) => code = status.code(),
                    Err(_) => {
                        failed = true;
                        break 'run;
                    }
                }
            }
            read = child_stdout.read(&mut buffer), if pipe_open => {
                match read {
                    Ok(0) => pipe_open = false,
                    Ok(count) if stdout.len() + count > max_bytes => {
                        failed = true;
                        break 'run;
                    }
                    Ok(count) => stdout.extend_from_slice(&buffer[..count]),
                    Err(_) => {
                        failed = true;
                        break 'run;
                    }
                }
            }
        }
    }
    let now = tokio::time::Instant::now();
    let mut cleanup_deadline = now + cleanup_budget;
    if let Some(deadline) = cancel.deadline {
        cleanup_deadline = cleanup_deadline.min(deadline);
    }
    let cleanup_ok = tree.cleanup(cleanup_deadline).await;
    if timed_out {
        return Run {
            timed_out: true,
            ..Run::default()
        };
    }
    if failed || !cleanup_ok || !exited || pipe_open || stdout.len() > max_bytes {
        return Run::default();
    }
    Run {
        code,
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        timed_out: false,
        missing: false,
    }
}

const SSH_ISOLATION: [&str; 11] = [
    "BatchMode=yes",
    "ConnectTimeout=5",
    "ConnectionAttempts=1",
    "StrictHostKeyChecking=yes",
    "VerifyHostKeyDNS=no",
    "UpdateHostKeys=no",
    "ForwardAgent=no",
    "ForwardX11=no",
    "GlobalKnownHostsFile=none",
    "PermitLocalCommand=no",
    "ClearAllForwardings=yes",
];

#[must_use]
pub(crate) fn ssh_argv(host: &str, command: &str, keepalive: Option<(u64, u64)>) -> Vec<String> {
    let mut args = vec!["-T".to_owned()];
    for option in SSH_ISOLATION {
        args.push("-o".to_owned());
        args.push(option.to_owned());
    }
    if let Some((interval, count_max)) = keepalive {
        args.push("-o".to_owned());
        args.push(format!("ServerAliveInterval={interval}"));
        args.push("-o".to_owned());
        args.push(format!("ServerAliveCountMax={count_max}"));
    }
    args.push("--".to_owned());
    args.push(host.to_owned());
    args.push(command.to_owned());
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    const WINDOWS_HELPER_BUDGETS_MS: [u64; 4] = [15_000, 30_000, 60_000, 120_000];

    #[cfg(unix)]
    const UNIX_HELPER_BUDGETS_MS: [u64; 4] = [1_000, 2_000, 5_000, 10_000];

    #[cfg(windows)]
    const STREAM_BUDGET_MS: u64 = 120_000;

    fn written_pid(path: &Path) -> Option<u32> {
        std::fs::read_to_string(path).ok()?.trim().parse().ok()
    }

    fn assert_run_sync_deadlines(budget: u64) {
        let (started, active, hard) = RUN_SYNC_DEADLINES
            .with(std::cell::Cell::get)
            .expect("run_sync recorded its deadlines");
        let (active_budget, _) = deadline_budget(budget);
        assert_eq!(
            active.duration_since(started),
            active_budget,
            "run_sync active deadline for {budget} ms"
        );
        assert_eq!(
            hard.duration_since(started),
            Duration::from_millis(budget),
            "run_sync hard deadline for {budget} ms"
        );
    }

    #[test]
    fn run_sync_deadlines_match_the_requested_timeout() {
        let started = std::time::Instant::now();
        for (budget, active_ms) in [
            (100, 80),
            (1_000, 800),
            (2_000, 1_750),
            (10_000, 9_750),
            (15_000, 14_750),
        ] {
            let (active, hard) = run_sync_deadlines(started, budget);
            assert_eq!(active, started + Duration::from_millis(active_ms));
            assert_eq!(hard, started + Duration::from_millis(budget));
        }
    }

    #[test]
    fn deadline_budget_reserves_a_fifth_for_cleanup_between_one_and_250_ms() {
        assert_eq!(deadline_budget(0), (Duration::ZERO, Duration::ZERO));
        assert_eq!(
            deadline_budget(1),
            (Duration::ZERO, Duration::from_millis(1))
        );
        assert_eq!(
            deadline_budget(5),
            (Duration::from_millis(4), Duration::from_millis(1))
        );
        assert_eq!(
            deadline_budget(120),
            (Duration::from_millis(96), Duration::from_millis(24))
        );
        assert_eq!(
            deadline_budget(1_250),
            (Duration::from_millis(1_000), Duration::from_millis(250))
        );
        assert_eq!(
            deadline_budget(45_000),
            (Duration::from_millis(44_750), Duration::from_millis(250))
        );
    }

    #[test]
    fn ssh_isolates_the_connection_and_ends_with_the_alias_and_command() {
        let args = ssh_argv("nas1-agent", "true", Some((5, 2)));
        assert!(args.contains(&"BatchMode=yes".to_owned()));
        assert!(args.contains(&"ServerAliveInterval=5".to_owned()));
        assert_eq!(&args[args.len() - 3..], ["--", "nas1-agent", "true"]);
    }

    fn quoted(path: &Path) -> String {
        let text = path.to_string_lossy();
        assert!(!text.contains('\''), "test path contains a single quote");
        format!("'{text}'")
    }

    fn poll_child_for(
        child: &mut std::process::Child,
        timeout: Duration,
    ) -> Option<std::process::ExitStatus> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return Some(status),
                Ok(None) => {}
                Err(error) => panic!("the test child could not be waited: {error}"),
            }
            if std::time::Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn poll_child_capped(
        child: &mut std::process::Child,
        timeout: Duration,
        message: &str,
    ) -> std::process::ExitStatus {
        if let Some(status) = poll_child_for(child, timeout) {
            return status;
        }
        let _ = child.kill();
        if poll_child_for(child, Duration::from_secs(30)).is_none() {
            panic!("a killed test child did not exit within 30 seconds");
        }
        panic!("{message}");
    }

    fn command_status_capped_after(
        command: &mut std::process::Command,
        timeout: Duration,
        message: &str,
    ) -> bool {
        let Ok(mut child) = command.spawn() else {
            return false;
        };
        poll_child_capped(&mut child, timeout, message).success()
    }

    fn command_status_capped(command: &mut std::process::Command, message: &str) -> bool {
        command_status_capped_after(command, Duration::from_secs(30), message)
    }

    #[cfg(windows)]
    fn command_stdout_capped(
        command: &mut std::process::Command,
        message: &str,
    ) -> Option<Vec<u8>> {
        use std::io::Read;
        let mut child = command.stdout(Stdio::piped()).spawn().ok()?;
        let status = poll_child_capped(&mut child, Duration::from_secs(10), message);
        let mut stdout = Vec::new();
        child
            .stdout
            .take()
            .expect("the capped test command lost its stdout pipe")
            .read_to_end(&mut stdout)
            .expect("the capped test command stdout could not be read");
        status.success().then_some(stdout)
    }

    #[cfg(windows)]
    fn child_pids(parent: u32, since: &str) -> Result<Vec<u32>, String> {
        let script = format!(
            "$cutoff = [datetime]::Parse('{since}', [System.Globalization.CultureInfo]::InvariantCulture); Get-CimInstance Win32_Process -Filter \"ParentProcessId = {parent}\" | Where-Object {{ $created = if ($_.CreationDate -is [datetime]) {{ $_.CreationDate }} else {{ [datetime]$_.CreationDate }}; $created -ge $cutoff }} | Select-Object -ExpandProperty ProcessId"
        );
        let mut command = std::process::Command::new("powershell.exe");
        command
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(script)
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        let out = command_stdout_capped(
            &mut command,
            "the abandoned-descendant probe did not finish within 10 seconds",
        )
        .ok_or_else(|| {
            "the abandoned-descendant probe could not be spawned or exited non-zero".to_owned()
        })?;
        Ok(String::from_utf8_lossy(&out)
            .lines()
            .filter_map(|line| line.trim().parse().ok())
            .collect())
    }

    #[cfg(windows)]
    fn kill_abandoned_descendants(parent: u32, since: &str, children: &[u32]) {
        for child in children {
            let pid_text = child.to_string();
            let mut command = std::process::Command::new("taskkill");
            command
                .args(["/PID", pid_text.as_str(), "/T", "/F"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let _ = command_status_capped_after(
                &mut command,
                Duration::from_secs(10),
                "the abandoned-descendant kill did not finish within 10 seconds",
            );
        }
        let left = child_pids(parent, since).unwrap_or_else(|error| panic!("{error}"));
        assert!(
            left.is_empty(),
            "abandoned descendant(s) still alive after cleanup: {left:?}"
        );
    }

    fn read_pid_capped(path: &Path) -> u32 {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            if let Ok(text) = std::fs::read_to_string(path)
                && let Ok(pid) = text.trim().parse::<u32>()
            {
                return pid;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the helper child had not written its pid by run_sync's deadline or within 30 seconds after"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[cfg(unix)]
    fn process_exists(pid: u32) -> bool {
        let mut command = std::process::Command::new("/bin/kill");
        command
            .arg("-0")
            .arg(pid.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command_status_capped(
            &mut command,
            "the kill -0 liveness probe did not finish within 30 seconds",
        )
    }

    #[cfg(windows)]
    fn process_exists(pid: u32) -> bool {
        let wanted = format!("\"{pid}\"");
        let mut command = std::process::Command::new("tasklist");
        command
            .args(["/FO", "CSV", "/FI"])
            .arg(format!("PID eq {pid}"))
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        command_stdout_capped(
            &mut command,
            "the tasklist liveness probe did not finish within 10 seconds",
        )
        .is_some_and(|stdout| String::from_utf8_lossy(&stdout).contains(&wanted))
    }

    fn assert_process_gone(pid: u32) {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while process_exists(pid) {
            assert!(
                std::time::Instant::now() < deadline,
                "the helper child was still alive 30 seconds after the timeout"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn run_sync_timeout_case(close_stdout: bool) {
        #[cfg(unix)]
        run_sync_timeout_on_unix(close_stdout);
        #[cfg(windows)]
        run_sync_timeout_on_windows(close_stdout);
    }

    #[cfg(unix)]
    fn run_sync_timeout_on_unix(close_stdout: bool) {
        let mut last_budget = 0;
        let mut tries = 0;
        for budget in UNIX_HELPER_BUDGETS_MS {
            tries += 1;
            last_budget = budget;
            let scratch = tempfile::tempdir().expect("test scratch");
            let pid_file = scratch.path().join("child.pid");
            let finished = scratch.path().join("finished");
            let pid_path = quoted(&pid_file);
            let finished_path = quoted(&finished);
            let sleep_seconds = budget / 1_000 + 5;
            let script = if close_stdout {
                format!(
                    "printf '%s' \"$$\" > {pid_path}; exec 1>&-; sleep {sleep_seconds}; printf done > {finished_path}"
                )
            } else {
                format!(
                    "printf '%s' \"$$\" > {pid_path}; sleep {sleep_seconds}; printf done > {finished_path}"
                )
            };
            let args = vec!["-c".to_owned(), script];
            let result = run_sync(&PathBuf::from("/bin/sh"), &args, budget, 1024);
            assert!(result.timed_out, "run_sync did not time out: {result:?}");
            assert!(!result.missing);
            assert!(result.stdout.is_empty());
            assert_run_sync_deadlines(budget);
            let Some(pid) = written_pid(&pid_file) else {
                continue;
            };
            assert_process_gone(pid);
            assert!(
                !finished.exists(),
                "run_sync waited for its child past the {budget} ms deadline"
            );
            return;
        }
        panic!("the Unix helper never started within {last_budget} ms on any of {tries} tries");
    }

    #[cfg(windows)]
    fn run_sync_timeout_on_windows(close_stdout: bool) {
        let mut last_budget = 0;
        let mut tries = 0;
        for budget in WINDOWS_HELPER_BUDGETS_MS {
            tries += 1;
            last_budget = budget;
            let scratch = tempfile::tempdir().expect("test scratch");
            let pid_file = scratch.path().join("child.pid");
            let finished = scratch.path().join("finished");
            let path = pid_file.to_string_lossy().replace('\'', "''");
            let done = finished.to_string_lossy().replace('\'', "''");
            let sleep_seconds = budget / 1_000 + 5;
            let script = if close_stdout {
                format!(
                    "$o=[System.Console]::OpenStandardOutput(); [System.IO.File]::WriteAllText('{path}',$PID); $o.Close(); Start-Sleep -Seconds {sleep_seconds}; [System.IO.File]::WriteAllText('{done}','done')"
                )
            } else {
                format!(
                    "[System.IO.File]::WriteAllText('{path}',$PID); Start-Sleep -Seconds {sleep_seconds}; [System.IO.File]::WriteAllText('{done}','done')"
                )
            };
            let args = vec![
                "-NoProfile".to_owned(),
                "-NonInteractive".to_owned(),
                "-Command".to_owned(),
                script,
            ];
            let result = run_sync(Path::new("powershell.exe"), &args, budget, 1024);
            assert!(result.timed_out, "run_sync did not time out: {result:?}");
            assert!(!result.missing);
            assert!(result.stdout.is_empty());
            assert_run_sync_deadlines(budget);
            let Some(pid) = written_pid(&pid_file) else {
                continue;
            };
            assert_process_gone(pid);
            assert!(
                !finished.exists(),
                "run_sync waited for its PowerShell child past the {budget} ms deadline"
            );
            return;
        }
        panic!(
            "the PowerShell helper never started within {last_budget} ms on any of {tries} tries"
        );
    }

    #[test]
    fn run_sync_times_out_when_stdout_stays_open_without_writes() {
        run_sync_timeout_case(false);
    }

    #[test]
    fn run_sync_times_out_when_stdout_closes_but_the_child_stays_alive() {
        run_sync_timeout_case(true);
    }

    fn large_stream_command(root: &Path) -> (PathBuf, Vec<String>, PathBuf, PathBuf) {
        let pid_file = root.join("stream-child.pid");
        let marker_file = root.join("stream-finished");
        #[cfg(unix)]
        {
            let pid_path = quoted(&pid_file);
            let marker_path = quoted(&marker_file);
            let chunk = "x".repeat(8192);
            let script = format!(
                "printf '%s' \"$$\" > {pid_path}; i=0; while [ \"$i\" -lt 1024 ]; do printf '%s' '{chunk}'; i=$((i + 1)); done; printf done > {marker_path}; exec sleep 90"
            );
            (
                PathBuf::from("/bin/sh"),
                vec!["-c".to_owned(), script],
                pid_file,
                marker_file,
            )
        }
        #[cfg(windows)]
        {
            let pid_path = pid_file.to_string_lossy().replace('\'', "''");
            let marker_path = marker_file.to_string_lossy().replace('\'', "''");
            let sleep_seconds = STREAM_BUDGET_MS / 1_000 + 60;
            let script = format!(
                "[System.IO.File]::WriteAllText('{pid_path}',$PID); $chunk = 'x' * 8192; for ($i = 0; $i -lt 1024; $i++) {{ [System.Console]::Out.Write($chunk) }}; [System.IO.File]::WriteAllText('{marker_path}','done'); Start-Sleep -Seconds {sleep_seconds}"
            );
            (
                PathBuf::from("powershell.exe"),
                vec![
                    "-NoProfile".to_owned(),
                    "-NonInteractive".to_owned(),
                    "-Command".to_owned(),
                    script,
                ],
                pid_file,
                marker_file,
            )
        }
    }

    fn assert_large_stream_cut(result: Run, pid: u32, marker_file: &Path, caller: &str) {
        let fixture = FixtureProcess(pid);
        let child_alive = process_exists(pid);
        let stream_finished = marker_file.is_file();
        drop(fixture);
        assert!(
            !child_alive,
            "{caller} left the over-cap stream child alive"
        );
        assert!(
            !stream_finished,
            "{caller} read the whole 8 MiB stream before enforcing the cap"
        );
        assert!(
            !result.timed_out,
            "{caller} reported the over-cap stream as a timeout: {result:?}"
        );
        assert!(
            !result.missing,
            "{caller} reported the stream child missing"
        );
        assert_eq!(
            result.code, None,
            "{caller} gave the over-cap stream an exit code: {result:?}"
        );
        assert!(
            result.stdout.is_empty(),
            "{caller} returned bytes from the over-cap stream"
        );
    }

    #[test]
    fn run_sync_stops_an_open_stream_at_the_output_cap() {
        #[cfg(unix)]
        let budget = 30_000u64;
        #[cfg(windows)]
        let budget = STREAM_BUDGET_MS;
        let scratch = tempfile::tempdir().expect("test scratch");
        let (program, args, pid_file, marker_file) = large_stream_command(scratch.path());
        let result = run_sync(&program, &args, budget, 64 * 1024);
        let Some(pid) = written_pid(&pid_file) else {
            panic!("the stream helper never started within {budget} ms");
        };
        assert_large_stream_cut(result, pid, &marker_file, "run_sync");
    }

    #[tokio::test]
    async fn run_stops_an_open_stream_at_the_output_cap() {
        #[cfg(unix)]
        let budget = 30_000u64;
        #[cfg(windows)]
        let budget = STREAM_BUDGET_MS;
        let scratch = tempfile::tempdir().expect("test scratch");
        let (program, args, pid_file, marker_file) = large_stream_command(scratch.path());
        let result = run(&program, &args, budget, 64 * 1024).await;
        let Some(pid) = written_pid(&pid_file) else {
            panic!("the stream helper never started within {budget} ms");
        };
        assert_large_stream_cut(result, pid, &marker_file, "run");
    }

    #[cfg(unix)]
    fn kill_fixture_process(pid: u32) {
        let mut command = std::process::Command::new("/bin/kill");
        command
            .arg("-9")
            .arg(pid.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _ = command_status_capped(
            &mut command,
            "the fixture kill did not finish within 30 seconds",
        );
    }

    #[cfg(windows)]
    fn kill_fixture_process(pid: u32) {
        let mut command = std::process::Command::new("taskkill");
        command
            .arg("/PID")
            .arg(pid.to_string())
            .args(["/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _ = command_status_capped_after(
            &mut command,
            Duration::from_secs(10),
            "the fixture taskkill did not finish within 10 seconds",
        );
    }

    struct FixtureProcess(u32);

    impl Drop for FixtureProcess {
        fn drop(&mut self) {
            kill_fixture_process(self.0);
        }
    }

    #[cfg(target_os = "linux")]
    fn stdout_pipe_inode(pid: u32) -> String {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        let fd = Path::new("/proc").join(pid.to_string()).join("fd/1");
        loop {
            if let Ok(target) = std::fs::read_link(&fd) {
                let text = target.to_string_lossy().into_owned();
                if text.starts_with("pipe:[") {
                    return text;
                }
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the descendant did not inherit a stdout pipe within 30 seconds"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[cfg(target_os = "linux")]
    fn this_process_holds_pipe(pipe: &str) -> bool {
        std::fs::read_dir("/proc/self/fd")
            .map(|entries| {
                entries.filter_map(Result::ok).any(|entry| {
                    std::fs::read_link(entry.path())
                        .map(|target| target.to_string_lossy() == pipe)
                        .unwrap_or(false)
                })
            })
            .unwrap_or(false)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn run_sync_kills_a_quiet_descendant_and_closes_its_pipe_reader() {
        let scratch = tempfile::tempdir().expect("test scratch");
        let pid_file = scratch.path().join("descendant.pid");
        let pid_path = quoted(&pid_file);
        let script = format!("sleep 90 & printf '%s' \"$!\" > {pid_path}; wait");
        let args = vec!["-c".to_owned(), script];
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let result = run_sync(Path::new("/bin/sh"), &args, 180, 1024);
            let _ = done_tx.send(result);
        });
        let pid = read_pid_capped(&pid_file);
        let fixture = FixtureProcess(pid);
        let pipe = stdout_pipe_inode(pid);
        let result = done_rx
            .recv_timeout(Duration::from_secs(30))
            .expect("run_sync did not return within 30 seconds");
        let worker_deadline = std::time::Instant::now() + Duration::from_secs(30);
        while !worker.is_finished() {
            assert!(
                std::time::Instant::now() < worker_deadline,
                "the run_sync worker thread did not finish within 30 seconds"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        worker.join().expect("the run_sync worker thread panicked");
        assert!(
            result.timed_out,
            "run_sync did not time out behind the quiet descendant: {result:?}"
        );
        let descendant_alive = process_exists(pid);
        let pipe_still_open = this_process_holds_pipe(&pipe);
        drop(fixture);
        assert!(
            !descendant_alive && !pipe_still_open,
            "after run_sync returned, descendant_alive={descendant_alive} pipe_still_open={pipe_still_open}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn the_abandoned_descendant_probe_skips_children_older_than_the_try() {
        let scratch = tempfile::tempdir().expect("test scratch");
        let parent_file = scratch.path().join("probe-parent.pid");
        let child_file = scratch.path().join("probe-child.pid");
        let staged = scratch.path().join("probe-child.pid.tmp");
        let parent_path = parent_file.to_string_lossy().replace('\'', "''");
        let child_path = child_file.to_string_lossy().replace('\'', "''");
        let staged_path = staged.to_string_lossy().replace('\'', "''");
        let script = format!(
            "[System.IO.File]::WriteAllText('{parent_path}', $PID); $p = Start-Process powershell.exe -ArgumentList '-NoProfile','-NonInteractive','-Command','Start-Sleep -Seconds 120' -PassThru -WindowStyle Hidden; [System.IO.File]::WriteAllText('{staged_path}', $p.Id); Move-Item -Force '{staged_path}' '{child_path}'; Wait-Process -Id $p.Id"
        );
        let mut helper = std::process::Command::new("powershell.exe");
        helper
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(script)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut helper = helper.spawn().expect("spawn the probe helper");
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        let (parent, child) = loop {
            if let (Some(parent), Some(child)) =
                (written_pid(&parent_file), written_pid(&child_file))
            {
                break (parent, child);
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the probe helper did not publish its parent and child within 30 seconds"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        let _child_fixture = FixtureProcess(child);
        let _parent_fixture = FixtureProcess(parent);
        let script = format!(
            "(Get-CimInstance Win32_Process -Filter \"ProcessId = {child}\").CreationDate.AddSeconds(1).ToString('o')"
        );
        let mut command = std::process::Command::new("powershell.exe");
        command
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(&script)
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        let after = command_stdout_capped(
            &mut command,
            "the child creation time probe did not finish within 10 seconds",
        )
        .expect("the child creation time probe failed");
        let after = String::from_utf8_lossy(&after).trim().to_owned();
        let unscoped = child_pids(parent, "2000-01-01T00:00:00")
            .expect("the unscoped probe should find the child");
        assert!(
            unscoped.contains(&child),
            "the probe did not find a child created after the cutoff: {unscoped:?}"
        );
        let scoped =
            child_pids(parent, &after).expect("the scoped probe should complete without children");
        assert!(
            !scoped.contains(&child),
            "the probe matched a child created before the cutoff: {scoped:?}"
        );
        let _ = helper.kill();
        let _ = helper.wait();
    }

    #[cfg(windows)]
    #[test]
    fn run_sync_kills_a_descendant_in_its_job() {
        let mut last_budget = 0;
        let mut tries = 0;
        for budget in WINDOWS_HELPER_BUDGETS_MS {
            tries += 1;
            last_budget = budget;
            let scratch = tempfile::tempdir().expect("test scratch");
            let parent_file = scratch.path().join("parent.pid");
            let pid_file = scratch.path().join("descendant.pid");
            let staged = scratch.path().join("descendant.pid.tmp");
            let parent_path = parent_file.to_string_lossy().replace('\'', "''");
            let path = pid_file.to_string_lossy().replace('\'', "''");
            let staged_path = staged.to_string_lossy().replace('\'', "''");
            let sleep_seconds = budget / 1_000 + 60;
            let script = format!(
                "[System.IO.File]::WriteAllText('{parent_path}', $PID); $p = Start-Process powershell.exe -ArgumentList '-NoProfile','-NonInteractive','-Command','Start-Sleep -Seconds {sleep_seconds}' -PassThru -WindowStyle Hidden; [System.IO.File]::WriteAllText('{staged_path}', $p.Id); Move-Item -Force '{staged_path}' '{path}'; Wait-Process -Id $p.Id"
            );
            let args = vec![
                "-NoProfile".to_owned(),
                "-NonInteractive".to_owned(),
                "-Command".to_owned(),
                script,
            ];
            let since = chrono::Local::now()
                .format("%Y-%m-%dT%H:%M:%S%.6f%:z")
                .to_string();
            let result = run_sync(Path::new("powershell.exe"), &args, budget, 1024);
            let Some(pid) = written_pid(&pid_file) else {
                if let Some(parent) = written_pid(&parent_file) {
                    let children =
                        child_pids(parent, &since).unwrap_or_else(|error| panic!("{error}"));
                    kill_abandoned_descendants(parent, &since, &children);
                    assert!(
                        children.is_empty(),
                        "run_sync returned while a child of its helper was still alive: {children:?}"
                    );
                }
                assert!(
                    result.timed_out,
                    "run_sync did not time out on an attempt without a published descendant pid: {result:?}"
                );
                assert!(!result.missing);
                continue;
            };
            let fixture = FixtureProcess(pid);
            assert!(
                result.timed_out,
                "run_sync did not time out behind the descendant: {result:?}"
            );
            let descendant_alive = process_exists(pid);
            drop(fixture);
            assert!(
                !descendant_alive,
                "the descendant was still alive when run_sync returned"
            );
            return;
        }
        panic!(
            "the PowerShell helper never started its descendant within {last_budget} ms on any of {tries} tries"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_missing_program_is_named_and_a_slow_one_times_out() {
        let missing = run(Path::new("/definitely/not/a/program"), &[], 1_000, 1024).await;
        assert!(missing.missing);
        let slow = run(
            Path::new("/bin/sh"),
            &["-c".to_owned(), "sleep 5".to_owned()],
            100,
            1024,
        )
        .await;
        assert!(slow.timed_out);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn output_past_the_cap_is_a_failure() {
        let over = run(
            Path::new("/bin/sh"),
            &["-c".to_owned(), "printf 'abcdefghij'".to_owned()],
            1_000,
            4,
        )
        .await;
        assert_eq!(over.code, None);
        let ok = run(
            Path::new("/bin/sh"),
            &["-c".to_owned(), "printf 'ok'".to_owned()],
            1_000,
            4,
        )
        .await;
        assert_eq!(ok.code, Some(0));
        assert_eq!(ok.stdout, "ok");
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_windows_child_is_capped_and_times_out() {
        let over = run(
            Path::new("cmd"),
            &["/c".to_owned(), "echo abcdefghij".to_owned()],
            10_000,
            4,
        )
        .await;
        assert_eq!(over.code, None);
        assert_eq!(over.stdout, "");
        let ok = run(
            Path::new("cmd"),
            &["/c".to_owned(), "echo ok".to_owned()],
            10_000,
            64,
        )
        .await;
        assert_eq!(ok.code, Some(0));
        assert_eq!(ok.stdout, "ok\r\n");
        let slow = run(
            Path::new("cmd"),
            &["/c".to_owned(), "ping -n 3 127.0.0.1 >NUL".to_owned()],
            100,
            1024,
        )
        .await;
        assert!(slow.timed_out);
        assert!(!slow.missing);
    }

    #[cfg(windows)]
    #[test]
    fn a_tree_child_is_jobbed_while_suspended_before_it_runs() {
        let scratch = tempfile::tempdir().expect("test scratch");
        let marker = scratch.path().join("started");
        let marker_path = marker.to_string_lossy().replace('\'', "''");
        let script = format!(
            "[System.IO.File]::WriteAllText('{marker_path}','ran'); Start-Sleep -Seconds 120"
        );
        let mut command = std::process::Command::new("powershell.exe");
        command
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(script)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let (mut child, job) =
            windows_job::spawn_tree_child(&mut command).expect("spawn the tree child");
        let job = job.expect("the suspended child joined its job");
        let pid = child.id();
        let _fixture = FixtureProcess(pid);
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while !marker.is_file() {
            assert!(
                std::time::Instant::now() < deadline,
                "the resumed child did not run within 30 seconds"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            job.active_processes().is_some_and(|count| count >= 1),
            "the running child is not accounted to the job"
        );
        job.terminate();
        assert!(
            job.wait_empty_until(std::time::Instant::now() + Duration::from_secs(30)),
            "the job did not empty within 30 seconds after termination"
        );
        assert!(
            poll_child_for(&mut child, Duration::from_secs(30)).is_some(),
            "the terminated child was not reaped within 30 seconds"
        );
    }
    #[cfg(windows)]
    #[test]
    fn the_windows_child_environment_carries_programdata() {
        assert!(
            std::env::var_os("ProgramData").is_some(),
            "a Windows host always sets ProgramData; the ssh client needs it"
        );
        assert!(
            child_env()
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("ProgramData")),
            "the helper environment dropped ProgramData"
        );
    }
}
