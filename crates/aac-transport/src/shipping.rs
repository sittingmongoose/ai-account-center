use crate::{CallOptions, Computer, ProcessOutput};
use aac_config::{OperatingSystem, TransportConfig};
use aac_core::{Cause, Failure};
use aac_protocol::{EXIT_AGENT_MISSING, Event, Handshake, PROTOCOL_VERSION, Request, frame_cap};
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{Mutex, mpsc};

/// The single package policy shared with the labelled TS fallback.
pub fn artifact_cap() -> usize {
    static CAP: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *CAP.get_or_init(|| {
        serde_json::from_str::<serde_json::Value>(include_str!(
            "../../../config/tables/agent-transport-policy.json"
        ))
        .ok()
        .and_then(|v| v["artifactMaxBytes"].as_u64())
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0)
    })
}

/// The agent swap a host runs for one mode, as the exact text it runs. `__AAC_AGENT_SHA256__`
/// and `__AAC_MODE__` are the only substitutions, and the hash is the 64 lowercase hex
/// [`AgentArtifact::load`] already validated. Every path ends with one `readback:` line
/// describing the bytes on disk, so a caller can report what the host saw instead of the step
/// that failed.
///
/// On POSIX that text is the whole command (`sh -c <text>`). On Windows only the modes that must
/// not touch the host travel this way — `prepare`, `probe` and `run` — because the swap itself is
/// too large for the remote shell's command line: [`shipping_swap_script`] is written beside the
/// agent by `prepare` and run by path, and `commit` is a `-File` invocation of it. See
/// [`shipping_argv`] for the final argument vector of each mode.
#[doc(hidden)]
pub fn shipping_script(os: OperatingSystem, hash: &str, mode: &str) -> String {
    let text = if os == OperatingSystem::Windows {
        match mode {
            "prepare" => include_str!("shipping-windows-prepare.ps1"),
            _ => include_str!("shipping-windows-probe.ps1"),
        }
    } else {
        include_str!("shipping-posix.sh")
    };
    text.replace("__AAC_AGENT_SHA256__", hash)
        .replace("__AAC_MODE__", mode)
}

/// The Windows swap itself: the prologue, plus the commit body.
/// `prepare` writes these bytes beside the agent from stdin and `commit` runs the file by path,
/// so this text is never part of a command line.
#[doc(hidden)]
pub fn shipping_swap_script(hash: &str) -> String {
    format!(
        "{}{}",
        include_str!("shipping-windows-prologue.ps1"),
        include_str!("shipping-windows.ps1")
    )
    .replace("__AAC_AGENT_SHA256__", hash)
}

/// The launcher for one mode. POSIX runs the text through `sh -c`. Windows runs `prepare`,
/// `probe` and `run` as one `-Command` argument (still far below the 8,191-character shell limit
/// and the 32,767-character process limit, because the swap is not in it), and `commit` as
/// `-File <scriptPath>`, which needs the path the host's `prepare` replied with.
#[doc(hidden)]
pub fn shipping_argv(
    os: OperatingSystem,
    hash: &str,
    mode: &str,
    script_path: Option<&str>,
) -> Result<Vec<OsString>, Failure> {
    if os != OperatingSystem::Windows {
        return Ok(vec![
            "sh".into(),
            "-c".into(),
            shipping_script(os, hash, mode).into(),
        ]);
    }
    if mode != "commit" {
        return Ok(vec![
            "powershell.exe".into(),
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-Command".into(),
            shipping_script(os, hash, mode).into(),
        ]);
    }
    let Some(path) = script_path else {
        return Err(Failure::new(
            Cause::Bug,
            "the Windows swap script has not been prepared",
        ));
    };
    Ok(vec![
        "powershell.exe".into(),
        "-NoProfile".into(),
        "-NonInteractive".into(),
        "-ExecutionPolicy".into(),
        "Bypass".into(),
        "-File".into(),
        path.into(),
        "-Mode".into(),
        "commit".into(),
        "-Hash".into(),
        hash.into(),
    ])
}

/// The launch kit's outcome for "a verified agent is live, but not the requested bytes".
const EXIT_AGENT_REPLACED: i32 = 3;
/// The launch kit's outcome for "no launchable agent is live"; its read-back names the copies.
const EXIT_AGENT_ABSENT: i32 = 4;

/// The launcher's first line: what the script read back from disk, or nothing when it printed
/// none (a host whose script predates the read-back, or a mode that only executes).
fn readback_line(stdout: &[u8]) -> &[u8] {
    let Some(end) = stdout.iter().position(|c| *c == b'\n') else {
        return &[];
    };
    let line = match stdout[..end].strip_suffix(b"\r") {
        Some(line) => line,
        None => &stdout[..end],
    };
    if line.starts_with(b"readback: ") && line.len() <= 2048 {
        line
    } else {
        &[]
    }
}

/// The agent's own handshake: everything a launcher printed after its read-back line.
fn handshake_line(stdout: &[u8]) -> &[u8] {
    if readback_line(stdout).is_empty() {
        return stdout;
    }
    match stdout.iter().position(|c| *c == b'\n') {
        Some(end) => &stdout[end + 1..],
        None => &[],
    }
}

/// A failure detail built from the host's read-back, falling back to the caller's summary when
/// the script reported none. Nothing here is inferred from the step that failed.
fn readback_detail(stdout: &[u8], fallback: &str) -> String {
    let line = readback_line(stdout);
    if line.is_empty() {
        return fallback.to_owned();
    }
    format!("{fallback}: {}", String::from_utf8_lossy(line))
}

/// An artifact verified locally against an explicit SHA-256 manifest and handshake.
/// Binary contents are never formatted in diagnostics; the source path is used only for SCP.
#[derive(Clone)]
pub struct AgentArtifact {
    path: PathBuf,
    hash: String,
    expected: Handshake,
}

impl AgentArtifact {
    /// Verify a regular non-symlink artifact up to 64 MiB. A mismatched or malformed manifest
    /// is refused before any connection or remote write occurs. Resolve the path once to an
    /// absolute spelling before verification; Local execution and SCP use that exact path.
    pub fn load(path: PathBuf, hash: String, expected: Handshake) -> Result<Self, Failure> {
        if hash.len() != 64
            || !hash
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            || expected.name != "aac-agent"
            || expected.protocol != PROTOCOL_VERSION
            || expected.version.is_empty()
            || expected.target.is_empty()
            || !expected
                .version
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-+".contains(&c))
            || !expected
                .target
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
        {
            return Err(Failure::new(Cause::AgentMismatch, "invalid agent manifest"));
        }
        let artifact = Self {
            path: std::path::absolute(path)?,
            hash,
            expected,
        };
        // Windows appends `.exe` to a program name that has no extension before the loader searches
        // PATH, so a verified file with no extension launches a *different* file whenever one sits
        // beside it: measured on Windows 11, a pinned `fixture-agent` launched the unverified
        // `fixture-agent.exe` next to it. The catalog names the real executable, so an ambiguous
        // spelling is refused instead.
        #[cfg(windows)]
        if artifact.path.extension().is_none() {
            return Err(Failure::new(Cause::AgentMismatch, "invalid agent manifest"));
        }
        artifact.verify()?;
        Ok(artifact)
    }

    fn verify(&self) -> Result<(), Failure> {
        let bytes = aac_files::read_bounded(&self.path, artifact_cap()).map_err(|_| {
            Failure::new(
                Cause::AgentMismatch,
                "pinned agent artifact could not be read",
            )
        })?;
        if aac_core::sha256_hex(&bytes) != self.hash {
            return Err(Failure::new(
                Cause::AgentMismatch,
                "agent artifact hash mismatch",
            ));
        }
        Ok(())
    }
}

/// Hash-pinned health/agent client. Shipping is explicit through `ensure` or `call`; callers
/// authorize cache-only upload by constructing the client with an artifact manifest.
#[derive(Clone)]
pub struct AgentClient {
    computer: Computer,
    artifact: AgentArtifact,
    allow_shipping: bool,
    ready: Arc<Mutex<bool>>,
    /// The Windows swap script's path, exactly as the host's `prepare` replied with it.
    swap_path: Arc<Mutex<Option<String>>>,
}

impl AgentClient {
    /// Pair a computer with a locally verified artifact; this does not contact it.
    pub fn new(computer: Computer, artifact: AgentArtifact) -> Self {
        Self {
            computer,
            artifact,
            allow_shipping: true,
            ready: Arc::new(Mutex::new(false)),
            swap_path: Arc::new(Mutex::new(None)),
        }
    }

    /// Use only an already installed, pinned agent. Exit 87 or an old handshake refuses;
    /// this policy never prepares a cache, invokes SCP, or changes a remote file.
    pub fn existing(computer: Computer, artifact: AgentArtifact) -> Self {
        Self {
            allow_shipping: false,
            ..Self::new(computer, artifact)
        }
    }

    /// Share this registry entry's pooled computer with a fixed package helper.
    pub fn computer(&self) -> &Computer {
        &self.computer
    }

    /// Check SHA-256 before every use and cache a successful handshake for this client.
    /// When shipping is allowed, exit 87 permits exactly one upload to
    /// `.part`, remote verification and atomic rename. Other errors never trigger an upload.
    /// All stages share the original deadline, cancellation token and byte cap.
    pub async fn ensure(&self, options: &CallOptions) -> Result<(), Failure> {
        let _lease = tokio::select! {
            biased;
            _ = options.cancel.cancelled() => return Err(Failure::new(Cause::Cancelled, "shipping cancelled")),
            _ = tokio::time::sleep_until(options.deadline) => return Err(Failure::new(Cause::Timeout, "shipping deadline exceeded")),
            lease = self.computer.shipping_lock() => lease,
        };
        self.verify(options).await?;
        let mut ready = self.ready.lock().await;
        if *ready {
            return Ok(());
        }
        self.ensure_locked(options).await?;
        *ready = true;
        Ok(())
    }

    async fn ensure_locked(&self, options: &CallOptions) -> Result<(), Failure> {
        if matches!(self.computer.config.transport, TransportConfig::Local) {
            let output = self
                .computer
                .execute(
                    &[self.artifact.path.as_os_str().into(), "--version".into()],
                    &[],
                    options,
                )
                .await?;
            return self.handshake(output);
        }
        let output = self
            .computer
            .execute(&self.launcher("probe").await?, &[], options)
            .await?;
        if output.code == Some(0) {
            return self.handshake(output);
        }
        if output.code != Some(EXIT_AGENT_MISSING) {
            return Err(Failure::new(
                Cause::AgentMismatch,
                &readback_detail(&output.stdout, "agent launcher failed"),
            ));
        }
        if !self.allow_shipping {
            return Err(Failure::new(
                Cause::AgentMismatch,
                &readback_detail(&output.stdout, "existing agent missing or damaged"),
            ));
        }
        // On Windows the swap text is written beside the agent here, from stdin, so every later
        // mode is a short command and the swap is never part of a command line.
        let swap = match self.computer.config.os {
            OperatingSystem::Windows => shipping_swap_script(&self.artifact.hash),
            _ => String::new(),
        };
        let prepared = self
            .computer
            .execute(&self.launcher("prepare").await?, swap.as_bytes(), options)
            .await?;
        if prepared.code != Some(0) {
            return Err(Failure::new(
                Cause::NotWritable,
                "agent cache preparation failed",
            ));
        }
        let (part, swap) = if self.computer.config.os == OperatingSystem::Windows {
            let reply: serde_json::Value =
                serde_json::from_slice(&prepared.stdout).map_err(|_| {
                    Failure::new(Cause::AgentMismatch, "invalid agent cache path reply")
                })?;
            let part = reply
                .get("partPath")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| Failure::new(Cause::AgentMismatch, "missing agent cache path"))?;
            let part = part.replace('\\', "/");
            if part.len() > 4096
                || part.chars().any(char::is_control)
                || !part.ends_with(&format!("/aac-agent-{}.part", self.artifact.hash))
                || !(part.starts_with('/')
                    || (part.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                        && part.as_bytes().get(1) == Some(&b':')))
            {
                return Err(Failure::new(
                    Cause::AgentMismatch,
                    "invalid agent cache upload path",
                ));
            }
            let script = reply
                .get("scriptPath")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| Failure::new(Cause::AgentMismatch, "missing agent swap path"))?;
            let script = script.replace('\\', "/");
            if script.len() > 4096
                || script.chars().any(char::is_control)
                || !script.ends_with("/aac-agent-swap.ps1")
                || !(script.starts_with('/')
                    || (script
                        .as_bytes()
                        .first()
                        .is_some_and(u8::is_ascii_alphabetic)
                        && script.as_bytes().get(1) == Some(&b':')))
            {
                return Err(Failure::new(
                    Cause::AgentMismatch,
                    "invalid agent swap path",
                ));
            }
            (part, Some(script))
        } else {
            (
                format!(
                    ".cache/ai-account-center/bin/aac-agent-{}.part",
                    self.artifact.hash
                ),
                None,
            )
        };
        *self.swap_path.lock().await = swap;
        self.verify(options).await?;
        let upload = self
            .computer
            .scp(&self.artifact.path, &part, options)
            .await?;
        if upload.code != Some(0) {
            return Err(Failure::new(Cause::NotWritable, "agent upload failed"));
        }
        let installed = self
            .computer
            .execute(&self.launcher("commit").await?, &[], options)
            .await?;
        // Each refused outcome is the read-back's own verdict, and the summary claims only what
        // that exit code now guarantees: 87 nothing moved, 3 a verified agent that launches is
        // live, 4 none is. The detail names what the host read, so an operator sees the copies
        // without an SSH session.
        match installed.code {
            Some(0) => self.handshake(installed),
            Some(EXIT_AGENT_MISSING) => Err(Failure::new(
                Cause::AgentMismatch,
                &readback_detail(&installed.stdout, "agent commit changed nothing"),
            )),
            Some(EXIT_AGENT_REPLACED) => Err(Failure::new(
                Cause::AgentMismatch,
                &readback_detail(
                    &installed.stdout,
                    "agent commit left another verified agent live",
                ),
            )),
            Some(EXIT_AGENT_ABSENT) => Err(Failure::new(
                Cause::AgentMissing,
                &readback_detail(&installed.stdout, "no verified agent is live"),
            )),
            _ => Err(Failure::new(
                Cause::AgentMismatch,
                &readback_detail(&installed.stdout, "agent commit failed"),
            )),
        }
    }

    async fn verify(&self, options: &CallOptions) -> Result<(), Failure> {
        static VERIFY: std::sync::OnceLock<Arc<tokio::sync::Semaphore>> =
            std::sync::OnceLock::new();
        let semaphore = VERIFY
            .get_or_init(|| Arc::new(tokio::sync::Semaphore::new(4)))
            .clone();
        let artifact = self.artifact.clone();
        tokio::select! {
            biased;
            _ = options.cancel.cancelled() => Err(Failure::new(Cause::Cancelled, "verification cancelled")),
            _ = tokio::time::sleep_until(options.deadline) => Err(Failure::new(Cause::Timeout, "verification deadline exceeded")),
            result = async move {
                let permit = semaphore.acquire_owned().await.map_err(|_| Failure::new(Cause::Bug, "verification pool closed"))?;
                tokio::task::spawn_blocking(move || { let _permit = permit; artifact.verify() }).await.map_err(|_| Failure::new(Cause::Bug, "verification failed"))?
            } => result,
        }
    }

    /// Execute a request after verifying its agent, then validate bounded NDJSON correlation,
    /// version and terminal ordering. A failure event remains a failure, with no value invented.
    pub async fn call(
        &self,
        request: &Request,
        options: &CallOptions,
    ) -> Result<Vec<Event>, Failure> {
        request.validate()?;
        self.ensure(options).await?;
        let mut input = serde_json::to_vec(request)
            .map_err(|_| Failure::new(Cause::Refused, "request encoding failed"))?;
        let cap = frame_cap(&request.verb);
        if input.len() >= cap {
            return Err(Failure::new(
                Cause::OutputTooLarge,
                "agent request cap exceeded",
            ));
        }
        input.push(b'\n');
        let argv = if matches!(self.computer.config.transport, TransportConfig::Local) {
            vec![self.artifact.path.as_os_str().into()]
        } else {
            self.launcher("run").await?
        };
        let output = self.computer.execute(&argv, &input, options).await?;
        if output.code == Some(EXIT_AGENT_MISSING) {
            *self.ready.lock().await = false;
        }
        self.events(request, output)
    }

    /// Same verified call with bounded later stdin frames. Validated progress is streamed;
    /// terminal events are returned only after the child exits and all output is checked.
    pub async fn call_controlled(
        &self,
        request: &Request,
        options: &CallOptions,
        controls: mpsc::Receiver<Vec<u8>>,
        progress: mpsc::Sender<Event>,
    ) -> Result<Vec<Event>, Failure> {
        let input = serde_json::to_vec(request)
            .map_err(|_| Failure::new(Cause::Refused, "request encoding failed"))?;
        self.call_controlled_encoded(request, &input, options, controls, progress)
            .await
    }

    /// Preserve raw argument spellings (duplicate keys, numbers and whitespace) across the
    /// service hop. The validated envelope must describe exactly these bytes.
    pub async fn call_controlled_encoded(
        &self,
        request: &Request,
        encoded: &[u8],
        options: &CallOptions,
        controls: mpsc::Receiver<Vec<u8>>,
        progress: mpsc::Sender<Event>,
    ) -> Result<Vec<Event>, Failure> {
        request.validate()?;
        let decoded: Request = serde_json::from_slice(encoded)
            .map_err(|_| Failure::new(Cause::Refused, "invalid request encoding"))?;
        if &decoded != request {
            return Err(Failure::new(Cause::Refused, "request encoding mismatch"));
        }
        self.ensure(options).await?;
        let mut input = encoded.to_vec();
        if input.len() >= frame_cap(&request.verb) {
            return Err(Failure::new(
                Cause::OutputTooLarge,
                "agent request cap exceeded",
            ));
        }
        input.push(b'\n');
        let argv = if matches!(self.computer.config.transport, TransportConfig::Local) {
            vec![self.artifact.path.as_os_str().into()]
        } else {
            self.launcher("run").await?
        };
        let (sender, mut chunks) = mpsc::channel(4);
        let execute =
            self.computer
                .execute_controlled(&argv, input.into(), options, controls, sender);
        tokio::pin!(execute);
        let mut buffer = Vec::new();
        let mut terminal = false;
        let mut output = None;
        loop {
            tokio::select! {
                result = &mut execute, if output.is_none() => { output = Some(result?); },
                chunk = chunks.recv() => {
                    let Some(chunk) = chunk else { break; };
                    buffer.extend(chunk);
                    while let Some(n) = buffer.iter().position(|c| *c == b'\n') {
                        if terminal || n >= frame_cap(&request.verb) { return Err(Failure::new(Cause::AgentMismatch, "invalid agent event ordering or size")); }
                        let event: Event = serde_json::from_slice(&buffer[..n]).map_err(|_| Failure::new(Cause::AgentMismatch, "invalid agent event JSON"))?;
                        check_event(request, &event)?;
                        terminal = !matches!(event, Event::Progress { .. });
                        if !terminal {
                            tokio::select! {
                                _ = options.cancel.cancelled() => return Err(Failure::new(Cause::Cancelled,"agent receiver closed")),
                                _ = tokio::time::sleep_until(options.deadline) => return Err(Failure::new(Cause::Timeout,"agent progress deadline")),
                                sent = progress.send(event) => sent.map_err(|_| Failure::new(Cause::Cancelled,"agent receiver closed"))?,
                            }
                        }
                        buffer.drain(..=n);
                    }
                    if buffer.len() >= frame_cap(&request.verb) { return Err(Failure::new(Cause::OutputTooLarge, "agent event cap exceeded")); }
                }
            }
        }
        let output = match output {
            Some(output) => output,
            None => execute.await?,
        };
        if output.code == Some(EXIT_AGENT_MISSING) {
            *self.ready.lock().await = false;
        }
        self.events(request, output)
    }

    /// [`Self::call_controlled_encoded`] for a request whose arguments and result are large (an
    /// Analytics scan: megabytes of prints in, up to the frame cap out). The envelope is written
    /// here around the caller's arguments text, which is checked without a value tree and sent
    /// as a shared part (never copied); the terminal result comes back as its JSON text, carved
    /// out of the agent's output without a copy or a value tree.
    #[allow(clippy::too_many_arguments)]
    pub async fn call_controlled_args(
        &self,
        verb: &str,
        id: &str,
        deadline_ms: u64,
        args: crate::StdinPart,
        options: &CallOptions,
        controls: mpsc::Receiver<Vec<u8>>,
        progress: mpsc::Sender<Event>,
    ) -> Result<RawTerminal, Failure> {
        let request = Request {
            protocol: PROTOCOL_VERSION,
            verb: verb.to_owned(),
            id: id.to_owned(),
            deadline_ms,
            args: raw_args((*args).as_ref())?,
        };
        request.validate()?;
        self.ensure(options).await?;
        let head = format!(
            "{{\"protocol\":{PROTOCOL_VERSION},\"verb\":{},\"id\":{},\"deadlineMs\":{deadline_ms},\"args\":",
            serde_json::Value::from(verb),
            serde_json::Value::from(id),
        )
        .into_bytes();
        let input = crate::Stdin::default()
            .part(Arc::new(head))
            .part(args)
            .part(Arc::new(b"}\n"));
        // The frame without its line end.
        if input.len() > frame_cap(&request.verb) {
            return Err(Failure::new(
                Cause::OutputTooLarge,
                "agent request cap exceeded",
            ));
        }
        let argv = if matches!(self.computer.config.transport, TransportConfig::Local) {
            vec![self.artifact.path.as_os_str().into()]
        } else {
            self.launcher("run").await?
        };
        let (sender, mut chunks) = mpsc::channel(4);
        let execute = self
            .computer
            .execute_controlled(&argv, input, options, controls, sender);
        tokio::pin!(execute);
        let mut buffer = Vec::new();
        let mut terminal = false;
        let mut output = None;
        loop {
            tokio::select! {
                result = &mut execute, if output.is_none() => { output = Some(result?); },
                chunk = chunks.recv() => {
                    let Some(chunk) = chunk else { break; };
                    if terminal {
                        // Only the terminal line can follow; the output check reads it.
                        continue;
                    }
                    buffer.extend(chunk);
                    while let Some(n) = buffer.iter().position(|c| *c == b'\n') {
                        if terminal || n >= frame_cap(&request.verb) { return Err(Failure::new(Cause::AgentMismatch, "invalid agent event ordering or size")); }
                        let head = RawEvent::read(&buffer[..n])?;
                        head.check(&request)?;
                        terminal = head.kind != "progress";
                        if !terminal {
                            let event: Event = serde_json::from_slice(&buffer[..n]).map_err(|_| Failure::new(Cause::AgentMismatch, "invalid agent event JSON"))?;
                            tokio::select! {
                                _ = options.cancel.cancelled() => return Err(Failure::new(Cause::Cancelled,"agent receiver closed")),
                                _ = tokio::time::sleep_until(options.deadline) => return Err(Failure::new(Cause::Timeout,"agent progress deadline")),
                                sent = progress.send(event) => sent.map_err(|_| Failure::new(Cause::Cancelled,"agent receiver closed"))?,
                            }
                        }
                        buffer.drain(..=n);
                    }
                    if terminal {
                        buffer = Vec::new();
                    } else if buffer.len() >= frame_cap(&request.verb) { return Err(Failure::new(Cause::OutputTooLarge, "agent event cap exceeded")); }
                }
            }
        }
        drop(buffer);
        let output = match output {
            Some(output) => output,
            None => execute.await?,
        };
        if output.code == Some(EXIT_AGENT_MISSING) {
            *self.ready.lock().await = false;
        }
        raw_terminal(&request, output)
    }

    fn events(&self, request: &Request, output: ProcessOutput) -> Result<Vec<Event>, Failure> {
        let cap = frame_cap(&request.verb);
        let mut events = Vec::new();
        let mut terminal = false;
        for line in output
            .stdout
            .split(|c| *c == b'\n')
            .filter(|line| !line.is_empty())
        {
            if terminal || line.len() >= cap {
                return Err(Failure::new(
                    Cause::AgentMismatch,
                    "invalid agent event ordering or size",
                ));
            }
            let event: Event = serde_json::from_slice(line)
                .map_err(|_| Failure::new(Cause::AgentMismatch, "invalid agent event JSON"))?;
            let (protocol, id) = match &event {
                Event::Progress { protocol, id, .. } => (protocol, id),
                Event::Result { protocol, id, .. } | Event::Failure { protocol, id, .. } => {
                    terminal = true;
                    (protocol, id)
                }
            };
            if *protocol != PROTOCOL_VERSION || id != &request.id {
                return Err(Failure::new(
                    Cause::AgentMismatch,
                    "agent event correlation mismatch",
                ));
            }
            events.push(event);
        }
        if !terminal
            || !output.stdout.ends_with(b"\n")
            || (output.code != Some(0) && !matches!(events.last(), Some(Event::Failure { .. })))
        {
            return Err(Failure::new(
                Cause::AgentMismatch,
                "agent did not complete its request",
            ));
        }
        Ok(events)
    }

    fn handshake(&self, output: ProcessOutput) -> Result<(), Failure> {
        let reply = handshake_line(&output.stdout);
        if output.code != Some(0) || reply.len() > 4096 {
            return Err(Failure::new(Cause::AgentMismatch, "agent handshake failed"));
        }
        let actual: Handshake = serde_json::from_slice(reply)
            .map_err(|_| Failure::new(Cause::AgentMismatch, "invalid agent handshake"))?;
        if actual != self.artifact.expected {
            return Err(Failure::new(
                Cause::AgentMismatch,
                "agent identity or version mismatch",
            ));
        }
        Ok(())
    }

    async fn launcher(&self, mode: &str) -> Result<Vec<OsString>, Failure> {
        let swap = self.swap_path.lock().await;
        shipping_argv(
            self.computer.config.os,
            &self.artifact.hash,
            mode,
            swap.as_deref(),
        )
    }
}

/// The terminal event of a raw call: the result value's JSON text, or the agent's failure.
#[derive(Debug)]
pub enum RawTerminal {
    /// The `value` of the `result` event, as the agent wrote it.
    Result(Vec<u8>),
    /// The agent's terminal failure.
    Failure(Failure),
}

/// The envelope of an encoded request, checked as [`Request::validate`] checks a parsed one,
/// without a value tree of its arguments (only their `action`, which a deadline cap may read).
/// A large request's arguments, checked as a JSON object without a value tree: only its
/// `action` (which bounds the deadline) is read.
fn raw_args(args: &[u8]) -> Result<serde_json::Value, Failure> {
    use serde_json::value::RawValue;
    use std::collections::BTreeMap;
    let refused = || Failure::new(Cause::Refused, "invalid request encoding");
    if !args.starts_with(b"{") {
        return Err(Failure::new(Cause::Refused, "invalid request envelope"));
    }
    let entries: BTreeMap<String, &RawValue> =
        serde_json::from_slice(args).map_err(|_| refused())?;
    let mut reduced = serde_json::Map::new();
    if let Some(action) = entries.get("action") {
        reduced.insert(
            "action".into(),
            serde_json::from_str(action.get()).map_err(|_| refused())?,
        );
    }
    Ok(serde_json::Value::Object(reduced))
}

/// One output line's type, protocol and id, its other fields left as text.
struct RawEvent<'a> {
    kind: String,
    protocol: u32,
    id: String,
    value: Option<&'a serde_json::value::RawValue>,
}

impl<'a> RawEvent<'a> {
    fn read(line: &'a [u8]) -> Result<Self, Failure> {
        use serde_json::value::RawValue;
        let invalid = || Failure::new(Cause::AgentMismatch, "invalid agent event JSON");
        let fields: std::collections::BTreeMap<String, &'a RawValue> =
            serde_json::from_slice(line).map_err(|_| invalid())?;
        let text = |name: &str| fields.get(name).map(|raw| raw.get()).ok_or_else(invalid);
        let kind: String = serde_json::from_str(text("type")?).map_err(|_| invalid())?;
        if !matches!(kind.as_str(), "progress" | "result" | "failure") {
            return Err(invalid());
        }
        Ok(RawEvent {
            protocol: serde_json::from_str(text("protocol")?).map_err(|_| invalid())?,
            id: serde_json::from_str(text("id")?).map_err(|_| invalid())?,
            value: fields.get("value").copied(),
            kind,
        })
    }

    fn check(&self, request: &Request) -> Result<(), Failure> {
        if self.protocol != PROTOCOL_VERSION || self.id != request.id {
            return Err(Failure::new(
                Cause::AgentMismatch,
                "agent event correlation mismatch",
            ));
        }
        Ok(())
    }
}

/// [`AgentClient::events`] for a raw call: the same ordering, size, correlation and exit checks,
/// with the result value carved out of the output.
fn raw_terminal(request: &Request, output: ProcessOutput) -> Result<RawTerminal, Failure> {
    let cap = frame_cap(&request.verb);
    let mismatch = |detail: &'static str| Failure::new(Cause::AgentMismatch, detail);
    let stdout = &output.stdout;
    let mut terminal: Option<Result<(usize, usize), Failure>> = None;
    for line in stdout
        .split(|c| *c == b'\n')
        .filter(|line| !line.is_empty())
    {
        if terminal.is_some() || line.len() >= cap {
            return Err(mismatch("invalid agent event ordering or size"));
        }
        let event = RawEvent::read(line)?;
        event.check(request)?;
        match event.kind.as_str() {
            "progress" => {
                serde_json::from_slice::<Event>(line)
                    .map_err(|_| mismatch("invalid agent event JSON"))?;
            }
            "result" => {
                let value = event
                    .value
                    .ok_or_else(|| mismatch("invalid agent event JSON"))?;
                let start = value.get().as_ptr() as usize - stdout.as_ptr() as usize;
                terminal = Some(Ok((start, start + value.get().len())));
            }
            _ => match serde_json::from_slice::<Event>(line) {
                Ok(Event::Failure { failure, .. }) => terminal = Some(Err(failure)),
                _ => return Err(mismatch("invalid agent event JSON")),
            },
        }
    }
    let failed = matches!(terminal, Some(Err(_)));
    if terminal.is_none() || !stdout.ends_with(b"\n") || (output.code != Some(0) && !failed) {
        return Err(mismatch("agent did not complete its request"));
    }
    match terminal {
        Some(Ok((start, end))) => {
            let mut bytes = output.stdout;
            bytes.truncate(end);
            bytes.drain(..start);
            Ok(RawTerminal::Result(bytes))
        }
        Some(Err(failure)) => Ok(RawTerminal::Failure(failure)),
        None => Err(mismatch("agent did not complete its request")),
    }
}

fn check_event(request: &Request, event: &Event) -> Result<(), Failure> {
    let (protocol, id) = match event {
        Event::Progress { protocol, id, .. }
        | Event::Result { protocol, id, .. }
        | Event::Failure { protocol, id, .. } => (protocol, id),
    };
    if *protocol != PROTOCOL_VERSION || id != &request.id {
        return Err(Failure::new(
            Cause::AgentMismatch,
            "agent event correlation mismatch",
        ));
    }
    Ok(())
}
