use super::{Error, Identity, Result};
use crate::codex_update::ownership::{FileIdentity, LaunchRecord};
use crate::launch::LaunchSpec;
use fs2::FileExt;
use futures_util::{SinkExt, StreamExt};
use ring::rand::{SecureRandom, SystemRandom};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::net::UnixStream;
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Message, protocol::WebSocketConfig},
};

const RECORD: &str = "codex-app-server-launch.json";
const WAIT_READY: Duration = Duration::from_secs(30);

/// Linux operations for the app-server helper started by this updater.
pub(crate) struct Native {
    user_home: PathBuf,
    home: PathBuf,
    executable: PathBuf,
    state: PathBuf,
    locks: Vec<File>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Started {
    Ready,
    Launched,
    Manual,
}

impl Native {
    pub(crate) fn new(
        user_home: PathBuf,
        home: PathBuf,
        executable: PathBuf,
        state: PathBuf,
    ) -> Self {
        Self {
            user_home,
            home: fs::canonicalize(&home).unwrap_or(home),
            executable,
            state,
            locks: Vec::new(),
        }
    }

    fn socket(&self) -> PathBuf {
        self.home.join("app-server-control/app-server-control.sock")
    }

    fn record(&self) -> Option<LaunchRecord> {
        LaunchRecord::read(&self.state, RECORD, &self.home)
    }

    pub(crate) fn restart_pending(&self) -> bool {
        self.record()
            .is_some_and(|record| !record.matches() || !record.uses_executable(&self.executable))
    }

    pub(crate) fn identity(&self) -> Option<Identity> {
        let record = self.record().filter(LaunchRecord::matches)?;
        Some(Identity {
            pid: record.pid() as u32,
            start_time: record.start_ticks().to_string(),
        })
    }

    pub(crate) async fn verify(&self) -> Result<Option<Identity>> {
        let Some(before) = self.identity() else {
            return Ok(None);
        };
        ready(&self.socket(), before.pid as i32).await?;
        Ok(self.identity().filter(|after| *after == before))
    }

    async fn acquire(&mut self, path: &Path) -> Result<()> {
        let file = aac_files::kernel::open_lock(path).map_err(|_| Error::RestartFailed)?;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match file.try_lock_exclusive() {
                Ok(()) => {
                    self.locks.push(file);
                    return Ok(());
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => return Err(Error::RestartFailed),
            }
            if Instant::now() >= deadline {
                return Err(Error::Busy);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn lock(&mut self) -> Result<()> {
        let directory = self.home.join("app-server-control");
        self.acquire(&directory.join("app-server-startup.lock"))
            .await?;
        let socket = self.socket();
        if fs::symlink_metadata(&socket).is_ok_and(|m| m.file_type().is_symlink())
            && let Ok(target) = fs::canonicalize(&socket)
        {
            let mut native_lock = target.into_os_string();
            native_lock.push(".lock");
            self.acquire(Path::new(&native_lock)).await?;
        }
        Ok(())
    }

    pub(crate) fn release(&mut self) {
        self.locks.clear();
    }

    /// Stop exactly what this install launched. No process inventory or descendant wait.
    pub(crate) async fn stop(&mut self) -> Result<(bool, u32)> {
        let result = self.stop_owned().await;
        if !matches!(result, Ok((true, _))) {
            self.release();
        }
        result
    }

    async fn stop_owned(&mut self) -> Result<(bool, u32)> {
        let Some(record) = self.record().filter(LaunchRecord::matches) else {
            return Ok((false, 0));
        };
        self.lock().await?;
        let Some(target) = record.target().map_err(|_| Error::RestartFailed)? else {
            return Ok((false, 0));
        };
        tokio::time::timeout(
            Duration::from_secs(10),
            check_idle(&self.socket(), record.pid()),
        )
        .await
        .map_err(|_| Error::Busy)??;
        if self.record().as_ref() != Some(&record) {
            return Err(Error::RestartFailed);
        }
        target
            .signal(libc::SIGTERM)
            .map_err(|_| Error::RestartFailed)?;
        if target
            .exited(Duration::from_secs(10))
            .await
            .map_err(|_| Error::RestartFailed)?
        {
            return Ok((true, 0));
        }
        if self.record().as_ref() != Some(&record) {
            return Err(Error::RestartFailed);
        }
        target
            .signal(libc::SIGKILL)
            .map_err(|_| Error::RestartFailed)?;
        if target
            .exited(Duration::from_secs(5))
            .await
            .map_err(|_| Error::RestartFailed)?
        {
            return Ok((true, 1));
        }
        Err(Error::RestartFailed)
    }

    pub(crate) async fn start(&mut self) -> Result<Started> {
        // Codex binds with its own startup lock. Leave socket creation and stale
        // socket cleanup to it, including if another process wins the launch race.
        self.release();
        let socket = self.socket();
        if let Some(identity) = self.identity() {
            ready(&socket, identity.pid as i32).await?;
            return Ok(Started::Ready);
        }
        match tokio::time::timeout(Duration::from_secs(2), UnixStream::connect(&socket)).await {
            Ok(Err(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) => {}
            Ok(Ok(_)) => return Ok(Started::Manual),
            _ => return Err(Error::RestartFailed),
        }

        let executable = fs::canonicalize(&self.executable).map_err(|_| Error::RestartFailed)?;
        self.start_helper(LaunchSpec {
            app: "codex-app-server".into(),
            exe: executable
                .into_os_string()
                .into_string()
                .map_err(|_| Error::RestartFailed)?,
            args: ["app-server", "--listen", "unix://"]
                .map(str::to_owned)
                .into(),
            cwd: Some(self.user_home.to_str().ok_or(Error::RestartFailed)?.into()),
            env: Some(vec![
                (
                    "HOME".into(),
                    self.user_home.to_str().ok_or(Error::RestartFailed)?.into(),
                ),
                (
                    "CODEX_HOME".into(),
                    self.home.to_str().ok_or(Error::RestartFailed)?.into(),
                ),
                (
                    "PATH".into(),
                    std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into()),
                ),
            ]),
            log_file: None,
        })
        .await
    }

    async fn start_helper(&self, spec: LaunchSpec) -> Result<Started> {
        let socket = self.socket();
        let record = self.launch(spec).await?;
        let until = Instant::now() + WAIT_READY;
        loop {
            if !record.matches() || Instant::now() >= until {
                return Err(Error::RestartFailed);
            }
            if ready(&socket, record.pid()).await.is_ok() && record.matches() {
                return Ok(Started::Launched);
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    async fn launch(&self, mut spec: LaunchSpec) -> Result<LaunchRecord> {
        let mut nonce = [0u8; 16];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| Error::RestartFailed)?;
        let launch_id = format!("{:032x}", u128::from_be_bytes(nonce));
        spec.env
            .get_or_insert_with(Vec::new)
            .push(("AAC_CODEX_HELPER_LAUNCH".into(), launch_id.clone()));
        // Prepare the state directory before creating a process.
        crate::apps::updater::common::private_dir(&self.state).map_err(|_| Error::RestartFailed)?;
        let executable =
            FileIdentity::read(Path::new(&spec.exe)).map_err(|_| Error::RestartFailed)?;
        if inside_service_cgroup(
            &aac_files::kernel::read_text(Path::new("/proc/self/cgroup"), 64 * 1024)
                .unwrap_or_default(),
        ) {
            let (pid, unit) = launch_service(&spec, &launch_id).await?;
            let record =
                LaunchRecord::capture(pid, executable, &self.home, &launch_id, Some(&unit))
                    .map_err(|_| Error::RestartFailed)?;
            if record.write(&self.state, RECORD).is_err() {
                if let Ok(Some(target)) = record.target() {
                    let _ = target.signal(libc::SIGTERM);
                }
                return Err(Error::RestartFailed);
            }
            return Ok(record);
        }
        let mut command = tokio::process::Command::new(&spec.exe);
        command
            .args(&spec.args)
            .current_dir(spec.cwd.as_deref().ok_or(Error::RestartFailed)?)
            .env_clear()
            .envs(spec.env.iter().flatten().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        let mut child = command.spawn().map_err(|_| Error::RestartFailed)?;
        let record = child
            .id()
            .and_then(|pid| i32::try_from(pid).ok())
            .and_then(|pid| {
                LaunchRecord::capture(pid, executable, &self.home, &launch_id, None).ok()
            });
        if let Some(record) = record
            && record.write(&self.state, RECORD).is_ok()
        {
            return Ok(record);
        }
        // A failed record write must not leave an untracked direct child behind.
        let _ = child.kill().await;
        Err(Error::RestartFailed)
    }
}

async fn launch_service(spec: &LaunchSpec, launch_id: &str) -> Result<(i32, String)> {
    let unit = format!("aac-codex-app-server-{launch_id}.service");
    let mut args = crate::launch::build_systemd_run_args(spec, &unit);
    args.insert(1, "--property=Type=exec".into());
    let mut command = tokio::process::Command::new("/usr/bin/systemd-run");
    command
        .args(args)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let env = crate::launch::systemd_run_environment(
        spec,
        std::env::var("XDG_RUNTIME_DIR").ok().as_deref(),
    )
    .ok_or(Error::RestartFailed)?;
    command.envs(env);
    let status = tokio::time::timeout(Duration::from_secs(10), command.status())
        .await
        .map_err(|_| Error::RestartFailed)?
        .map_err(|_| Error::RestartFailed)?;
    if !status.success() {
        return Err(Error::RestartFailed);
    }
    let mut command = tokio::process::Command::new("/usr/bin/systemctl");
    command
        .args(["--user", "show", "--property=MainPID", "--value", &unit])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(5), command.output())
        .await
        .map_err(|_| Error::RestartFailed)?
        .map_err(|_| Error::RestartFailed)?;
    let pid = std::str::from_utf8(&output.stdout)
        .ok()
        .and_then(|s| s.trim().parse::<i32>().ok())
        .filter(|pid| *pid > 0 && output.status.success())
        .ok_or(Error::RestartFailed)?;
    Ok((pid, unit))
}

fn inside_service_cgroup(text: &str) -> bool {
    text.lines().any(|line| {
        let mut parts = line.trim().split('/');
        parts.any(|part| {
            part.strip_prefix("user@")
                .and_then(|id| id.strip_suffix(".service"))
                .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        }) && parts.any(|part| part.ends_with(".service"))
    })
}

async fn connect(socket: &Path, pid: i32) -> Result<WebSocketStream<UnixStream>> {
    let handshake = async {
        let stream = UnixStream::connect(socket).await.map_err(|_| Error::Busy)?;
        // A competing process could have taken over this path. The handshake may
        // only check readiness or idleness for the actual recorded process.
        if stream.peer_cred().ok().and_then(|cred| cred.pid()) != Some(pid) {
            return Err(Error::Busy);
        }
        tokio_tungstenite::client_async_with_config(
            "ws://localhost/",
            stream,
            Some(
                WebSocketConfig::default()
                    .max_message_size(Some(1024 * 1024))
                    .max_frame_size(Some(1024 * 1024)),
            ),
        )
        .await
        .map(|(ws, _)| ws)
        .map_err(|_| Error::Busy)
    };
    tokio::time::timeout(Duration::from_secs(5), handshake)
        .await
        .map_err(|_| Error::Busy)?
}

async fn initialize(ws: &mut WebSocketStream<UnixStream>) -> Result<()> {
    rpc(ws,1,"initialize",serde_json::json!({"clientInfo":{"name":"ccs-activation","version":"1.0.0"},"capabilities":{"experimentalApi":true}})).await?;
    ws.send(Message::Text(
        serde_json::json!({"method":"initialized","params":{}})
            .to_string()
            .into(),
    ))
    .await
    .map_err(|_| Error::Busy)?;
    Ok(())
}

async fn ready(socket: &Path, pid: i32) -> Result<()> {
    let mut ws = connect(socket, pid).await?;
    initialize(&mut ws).await
}

async fn rpc(
    ws: &mut WebSocketStream<UnixStream>,
    id: u64,
    method: &str,
    params: serde_json::Value,
) -> Result<serde_json::Value> {
    let call = async {
        ws.send(Message::Text(
            serde_json::json!({"id":id,"method":method,"params":params})
                .to_string()
                .into(),
        ))
        .await
        .map_err(|_| Error::Busy)?;
        while let Some(message) = ws.next().await {
            let message = message.map_err(|_| Error::Busy)?;
            if message.is_close() {
                return Err(Error::Busy);
            }
            if let Message::Ping(bytes) = message {
                ws.send(Message::Pong(bytes))
                    .await
                    .map_err(|_| Error::Busy)?;
                continue;
            }
            if !message.is_text() {
                continue;
            }
            let Ok(v) = serde_json::from_str::<serde_json::Value>(
                message.to_text().map_err(|_| Error::Busy)?,
            ) else {
                continue;
            };
            if v["id"].as_u64() == Some(id) {
                if !v["error"].is_null() {
                    return Err(Error::Busy);
                }
                return v.get("result").cloned().ok_or(Error::Busy);
            }
        }
        Err(Error::Busy)
    };
    tokio::time::timeout(Duration::from_secs(5), call)
        .await
        .map_err(|_| Error::Busy)?
}
async fn check_idle(socket: &Path, pid: i32) -> Result<()> {
    let mut ws = connect(socket, pid).await?;
    initialize(&mut ws).await?;
    let mut cursor: Option<String> = None;
    let mut seen = BTreeSet::new();
    let mut id = 1;
    loop {
        id += 1;
        let mut params = serde_json::json!({"limit":100});
        if let Some(c) = &cursor {
            params["cursor"] = serde_json::Value::String(c.clone());
        }
        let loaded = rpc(&mut ws, id, "thread/loaded/list", params).await?;
        for thread in loaded["data"].as_array().ok_or(Error::Busy)? {
            let thread = thread.as_str().ok_or(Error::Busy)?;
            id += 1;
            let read = rpc(
                &mut ws,
                id,
                "thread/read",
                serde_json::json!({"threadId":thread,"includeTurns":false}),
            )
            .await?;
            if !matches!(
                read["thread"]["status"]["type"].as_str(),
                Some("idle" | "notLoaded" | "systemError")
            ) {
                return Err(Error::Busy);
            }
        }
        cursor = loaded["nextCursor"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let Some(c) = &cursor else {
            break;
        };
        if !seen.insert(c.clone()) {
            return Err(Error::Busy);
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "native_tests.rs"]
mod tests;
