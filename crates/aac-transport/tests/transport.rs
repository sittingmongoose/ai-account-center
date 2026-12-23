//! Fake-SSH tests: every remote invocation resolves to fixture executables on child PATH.
#![allow(clippy::unwrap_used)]
#![cfg(unix)]
use aac_config::{ComputerConfig, OperatingSystem, TransportConfig};
use aac_core::{Cause, ComputerId};
use aac_protocol::{Handshake, Request};
use aac_transport::*;
use serde_json::{Value, json};
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

struct Fixture {
    root: tempfile::TempDir,
    computer: Computer,
    control: std::path::PathBuf,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.control);
    }
}

impl Fixture {
    fn new() -> Self {
        Self::for_os(OperatingSystem::Linux)
    }
    fn for_os(os: OperatingSystem) -> Self {
        Self::for_endpoint(os, "fixture.invalid")
    }
    fn for_endpoint(os: OperatingSystem, host: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        for tool in ["ssh", "scp"] {
            aac_test_support::write_executable(
                root.path().join(tool),
                include_str!("fake_ssh.py"),
                0o700,
            )
            .unwrap();
        }
        std::fs::write(root.path().join("scenario.json"), "{\"mode\":\"ok\"}").unwrap();
        let config = ComputerConfig {
            id: ComputerId::new("fixture").unwrap(),
            label: "Fixture".into(),
            os,
            transport: TransportConfig::Ssh {
                host: host.into(),
                user: Some("fixture".into()),
                port: Some(2222),
                key: root.path().join("key"),
            },
            roles: Vec::new(),
            metadata: Default::default(),
        };
        let mut policy = SshPolicy::new(root.path().join("known_hosts"), root.path().join("run"));
        policy.path = Some(
            std::env::join_paths([root.path(), Path::new("/usr/bin"), Path::new("/bin")]).unwrap(),
        );
        let control = policy.control_directory();
        let computer = Computer::new(config, policy).unwrap();
        Self {
            root,
            computer,
            control,
        }
    }
    fn scenario(&self, value: Value) {
        std::fs::write(
            self.root.path().join("scenario.json"),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
    }
    fn traces(&self) -> Vec<Value> {
        std::fs::read_to_string(self.root.path().join("trace.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
    fn options(&self) -> CallOptions {
        CallOptions::new(Duration::from_secs(5), 1024 * 1024)
    }
    fn artifact(&self) -> (AgentArtifact, Value) {
        let path = self.root.path().join("artifact");
        std::fs::write(&path, b"fixture binary bytes").unwrap();
        let hash = aac_core::sha256_hex(b"fixture binary bytes");
        let identity = Handshake {
            name: "aac-agent".into(),
            version: "0.1.0".into(),
            protocol: 1,
            target: "x86_64-unknown-linux-gnu".into(),
        };
        let artifact = AgentArtifact::load(path, hash.clone(), identity.clone()).unwrap();
        (
            artifact,
            json!({"mode":"shipping", "hash":hash, "handshake":identity}),
        )
    }
}

#[tokio::test]
async fn max1_ipv6_shipping_uses_one_endpoint_for_ssh_and_scp() {
    for host in ["2001:db8::1", "[2001:db8::1]"] {
        let fixture = Fixture::for_endpoint(OperatingSystem::Linux, host);
        let (artifact, scenario) = fixture.artifact();
        fixture.scenario(scenario);
        AgentClient::new(fixture.computer.clone(), artifact)
            .ensure(&fixture.options())
            .await
            .unwrap();
        let traces = fixture.traces();
        for trace in traces.iter().filter(|trace| trace["tool"] == "ssh") {
            let argv = trace["argv"].as_array().unwrap();
            let target = argv[argv.len() - 2].as_str().unwrap();
            assert_eq!(target, "[2001:db8::1]");
            let parsed = std::process::Command::new("/usr/bin/ssh")
                .args(["-G", "-F", "/dev/null"])
                .args(
                    argv[..argv.len() - 1]
                        .iter()
                        .map(|value| value.as_str().unwrap()),
                )
                .output()
                .unwrap();
            assert!(parsed.status.success());
            assert!(
                String::from_utf8(parsed.stdout)
                    .unwrap()
                    .lines()
                    .any(|line| line == "hostname 2001:db8::1"),
                "SSH parser selected a different IPv6 endpoint"
            );
        }
        let upload = traces.iter().find(|trace| trace["tool"] == "scp").unwrap();
        assert!(
            upload["argv"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()
                .as_str()
                .unwrap()
                .starts_with("fixture@[2001:db8::1]:")
        );
    }
}

#[tokio::test]
async fn max1_real_scp_parser_keeps_the_complete_ipv6_host() {
    let fixture = Fixture::for_endpoint(OperatingSystem::Linux, "2001:db8::1");
    let (artifact, scenario) = fixture.artifact();
    fixture.scenario(scenario);
    let recorder = r#"#!/usr/bin/python3
import json,sys
from pathlib import Path
(Path(__file__).parent/'scp-selected.json').write_text(json.dumps(sys.argv[1:]))
sys.exit(1)
"#;
    let wrapper = r#"#!/usr/bin/python3
import subprocess,sys
from pathlib import Path
root=Path(__file__).parent
args=sys.argv[1:]
i=args.index('-S')
(root/'scp-ssh.txt').write_text(args[i+1])
args[i+1]=str(root/'scp-recorder')
sys.exit(subprocess.run(['/usr/bin/scp',*args]).returncode)
"#;
    for (name, body) in [("scp", wrapper), ("scp-recorder", recorder)] {
        let path = fixture.root.path().join(name);
        aac_test_support::write_executable(&path, body, 0o700).unwrap();
    }
    let _ = AgentClient::new(fixture.computer.clone(), artifact)
        .ensure(&fixture.options())
        .await;
    let args: Vec<String> = serde_json::from_slice(
        &std::fs::read(fixture.root.path().join("scp-selected.json")).unwrap(),
    )
    .unwrap();
    assert!(
        args.iter().any(|arg| arg == "2001:db8::1"),
        "SCP selected a different host: {args:?}"
    );
    assert!(!args.iter().any(|arg| arg == "2001"));
    assert_eq!(
        std::fs::read_to_string(fixture.root.path().join("scp-ssh.txt")).unwrap(),
        fixture.root.path().join("ssh").to_string_lossy(),
        "scp must run the probed SSH file"
    );
}

#[test]
fn max1_unformattable_endpoint_literals_are_refused() {
    let root = tempfile::tempdir().unwrap();
    for host in [
        "alias:2222",
        "[fixture.invalid]",
        "[2001:db8::1]:22",
        "2001:db8::1]",
        "[[2001:db8::1]]",
        "fe80::1%eth0",
    ] {
        let config = ComputerConfig {
            id: ComputerId::new("fixture").unwrap(),
            label: "Fixture".into(),
            os: OperatingSystem::Linux,
            transport: TransportConfig::Ssh {
                host: host.into(),
                user: None,
                port: None,
                key: root.path().join("key"),
            },
            roles: Vec::new(),
            metadata: Default::default(),
        };
        assert!(
            matches!(Computer::new(config,SshPolicy::new(root.path().join("known_hosts"),root.path().join("run"))),Err(error) if error.cause==Cause::Refused)
        );
    }
}

#[tokio::test]
async fn ssh_policy_matches_the_design_for_short_and_scan_calls() {
    let policy = SshPolicy::new(
        "/fixture/data/ssh/known_hosts".into(),
        "/fixture/run".into(),
    );
    for scan in [false, true] {
        let mut args: Vec<String> = policy
            .argv(Path::new("/fixture/key with space"), scan)
            .await
            .unwrap()
            .into_iter()
            .map(|s| s.into_string().unwrap())
            .collect();
        let control = args.pop().unwrap();
        assert!(control.starts_with("ControlPath=/fixture/run/cm-"));
        assert!(control.ends_with("-%C"));
        assert_eq!(args.pop().unwrap(), "-o");
        let expected = vec![
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=5",
            "-o",
            "ConnectionAttempts=1",
            "-o",
            "ServerAliveInterval=5",
            "-o",
            "ServerAliveCountMax=6",
            "-o",
            "StrictHostKeyChecking=yes",
            "-o",
            "VerifyHostKeyDNS=no",
            "-o",
            "UpdateHostKeys=no",
            "-o",
            "ForwardAgent=no",
            "-o",
            "ForwardX11=no",
            "-o",
            "GlobalKnownHostsFile=none",
            "-o",
            "PermitLocalCommand=no",
            "-o",
            "ClearAllForwardings=yes",
            "-o",
            "UserKnownHostsFile=/fixture/data/ssh/known_hosts",
            "-o",
            "IdentitiesOnly=yes",
            "-i",
            "/fixture/key with space",
            "-o",
            "ControlMaster=auto",
            "-o",
            "ControlPersist=120",
            "-o",
            "KnownHostsCommand=none",
            "-o",
            "SetEnv=AAC_SSH_POLICY=1",
        ];
        assert_eq!(args, expected);
    }
    assert!(policy.argv(Path::new("relative"), false).await.is_err());
}

#[tokio::test]
async fn fake_path_records_argv_and_preserves_input_bytes() {
    let fixture = Fixture::new();
    let argv: Vec<OsString> = vec!["fixture-agent".into(), "quote ' ; $(data)".into()];
    let output = fixture
        .computer
        .execute(&argv, b"{\"fixture\":1}\n", &fixture.options())
        .await
        .unwrap();
    assert_eq!(output.stdout, b"{\"fixture\":1}\n");
    let trace = fixture.traces();
    let args = trace[0]["argv"].as_array().unwrap();
    assert!(args.iter().any(|v| v == "ControlMaster=auto"));
    assert!(args.iter().any(|v| v == "2222"));
    assert_eq!(args[args.len() - 2], "fixture.invalid");
    assert!(
        args.last()
            .unwrap()
            .as_str()
            .unwrap()
            .ends_with("'quote '\\'' ; $(data)'")
    );
}

#[tokio::test]
async fn timeout_cancel_and_output_cap_terminate_processes() {
    for mode in ["timeout", "cancel", "flood"] {
        let fixture = Fixture::new();
        fixture.scenario(json!({"mode":if mode == "flood" {"flood"} else {"sleep"},"seconds":5}));
        let mut options = fixture.options();
        options.output_cap = 1024;
        if mode == "timeout" {
            options.deadline = tokio::time::Instant::now() + Duration::from_secs(1);
        }
        let cancel = options.cancel.clone();
        let argv = ["fixture-agent".into()];
        let call = fixture.computer.execute(&argv, &[], &options);
        let cancellation = async {
            if mode == "cancel" {
                let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
                while !fixture
                    .traces()
                    .iter()
                    .any(|trace| trace["event"] == "start")
                {
                    assert!(
                        tokio::time::Instant::now() < deadline,
                        "the fake ssh never started"
                    );
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                cancel.cancel();
            }
        };
        let (result, ()) = tokio::join!(call, cancellation);
        assert!(
            matches!(result, Err(error) if error.cause == match mode { "timeout"=>Cause::Timeout,"cancel"=>Cause::Cancelled,_=>Cause::OutputTooLarge })
        );
        let starts: Vec<Value> = fixture
            .traces()
            .into_iter()
            .filter(|traced| traced["event"] == "start")
            .collect();
        assert!(
            !starts.is_empty(),
            "{mode}: the fake ssh wrote no start trace, so reaping was never checked"
        );
        for trace in &starts {
            let pid = trace["pid"].as_u64().unwrap();
            assert!(
                !Path::new(&format!("/proc/{pid}")).exists(),
                "child {pid} still exists"
            );
        }
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn remote_deadline_stops_the_child_and_grandchild_without_acknowledgement() {
    let fixture = Fixture::new();
    fixture.scenario(json!({"mode": "lost-ack"}));
    let program = r#"
from pathlib import Path
import os, signal, subprocess, sys, time

signal.signal(signal.SIGTERM, signal.SIG_IGN)
root, name = Path(sys.argv[1]), sys.argv[2]
if name == 'child':
    subprocess.Popen([sys.executable, '-c', sys.argv[3], str(root), 'grandchild'])
    subprocess.Popen([sys.executable, '-c', sys.argv[3], str(root), 'grouped'], preexec_fn=os.setpgrp)
    subprocess.Popen([sys.executable, '-c', sys.argv[3], str(root), 'detached'], start_new_session=True)
(root / (name + '-started')).touch()
time.sleep(3)
(root / (name + '-survived')).touch()
"#;
    let argv = [
        "python3".into(),
        "-c".into(),
        program.into(),
        fixture.root.path().as_os_str().into(),
        "child".into(),
        program.into(),
    ];
    let options = CallOptions::new(Duration::from_secs(2), 1024);
    let result = fixture.computer.execute(&argv, &[], &options).await;
    assert!(matches!(result, Err(error) if error.cause == Cause::Timeout));
    for name in ["child", "grandchild", "grouped", "detached"] {
        assert!(fixture.root.path().join(format!("{name}-started")).exists());
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    for name in ["child", "grandchild", "grouped", "detached"] {
        assert!(
            !fixture
                .root
                .path()
                .join(format!("{name}-survived"))
                .exists(),
            "remote {name} survived the deadline"
        );
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn controls_written_after_the_remote_command_closed_its_input_keep_its_output() {
    let fixture = Fixture::new();
    fixture.scenario(json!({"mode": "execute"}));
    let program = r#"
import os, sys, time
from pathlib import Path

gate = Path(sys.argv[1])
line = b''
while not line.endswith(b'\n'):
    part = os.read(0, 1)
    assert part
    line += part
os.write(1, line)
os.dup2(os.open(os.devnull, os.O_RDONLY), 0)
(gate / 'input-closed').touch()
until = time.monotonic() + 15
while not (gate / 'release').exists():
    assert time.monotonic() < until
    time.sleep(.01)
"#;
    let argv = [
        "python3".into(),
        "-c".into(),
        program.into(),
        fixture.root.path().as_os_str().into(),
    ];
    let (control, controls) = tokio::sync::mpsc::channel(2);
    let (output, _streamed) = tokio::sync::mpsc::channel(4);
    let options = fixture.options();
    let call = fixture.computer.execute_controlled(
        &argv,
        b"initial\n".to_vec().into(),
        &options,
        controls,
        output,
    );
    tokio::pin!(call);
    let input_closed = fixture.root.path().join("input-closed");
    tokio::select! {
        biased;
        ended = &mut call => panic!(
            "the call ended while its remote command was held: {:?}",
            ended.map(|output| output.code)
        ),
        _ = async {
            while !input_closed.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        } => {}
    }
    tokio::time::timeout(Duration::from_secs(5), async {
        while control.send(b"late\n".to_vec()).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the transport met the closed input while the remote command was alive");
    std::fs::write(fixture.root.path().join("release"), b"").unwrap();
    let output = call.await.unwrap();
    assert_eq!(output.code, Some(0));
    assert_eq!(output.stdout, b"initial\n");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn remote_watchdog_preserves_control_bytes_and_redirected_background_work() {
    let fixture = Fixture::new();
    fixture.scenario(json!({"mode": "execute"}));
    let program = r#"
from pathlib import Path
import signal, subprocess, sys, time

root = Path(sys.argv[1])
if len(sys.argv) == 2:
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
    (root / 'started').touch()
    time.sleep(1)
    (root / 'survived').touch()
    sys.exit(0)
subprocess.Popen([sys.executable, '-c', sys.argv[3], str(root)],
                 stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
until = time.monotonic() + 3
while not (root / 'started').exists():
    assert time.monotonic() < until
    time.sleep(.01)
sys.stderr.write(sys.argv[2])
sys.stdout.buffer.write(sys.stdin.buffer.read())
sys.exit(87)
"#;
    let arg = "quote ' ; $(data)";
    let argv = [
        "python3".into(),
        "-c".into(),
        program.into(),
        fixture.root.path().as_os_str().into(),
        arg.into(),
        program.into(),
    ];
    let (control, controls) = tokio::sync::mpsc::channel(2);
    let (output, mut captured) = tokio::sync::mpsc::channel(4);
    control.send(b"later\0bytes\n".to_vec()).await.unwrap();
    drop(control);
    let options = fixture.options();
    let result = fixture
        .computer
        .execute_controlled(
            &argv,
            b"initial\n".to_vec().into(),
            &options,
            controls,
            output,
        )
        .await
        .unwrap();
    assert_eq!(result.code, Some(87));
    assert_eq!(result.stderr, arg.as_bytes());
    assert_eq!(result.stdout, b"initial\nlater\0bytes\n");
    let mut streamed = Vec::new();
    while let Some(chunk) = captured.recv().await {
        streamed.extend(chunk);
    }
    assert_eq!(streamed, result.stdout);
    tokio::time::timeout(Duration::from_secs(3), async {
        while !fixture.root.path().join("survived").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("successful exit must preserve redirected background work");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn remote_startup_delay_does_not_extend_the_caller_deadline() {
    let fixture = Fixture::new();
    fixture
        .computer
        .execute(&["warmup".into()], &[], &fixture.options())
        .await
        .unwrap();
    fixture.scenario(json!({"mode": "lost-ack", "launchDelay": 1.0}));
    let marker = fixture.root.path().join("write");
    let argv = [
        "python3".into(),
        "-c".into(),
        "from pathlib import Path; import sys, time; p = Path(sys.argv[1]); p.with_suffix('.started').touch(); time.sleep(1.4); p.touch()".into(),
        marker.as_os_str().into(),
    ];
    let options = CallOptions::new(Duration::from_secs(2), 1024);
    let result = fixture.computer.execute(&argv, &[], &options).await;
    assert!(matches!(result, Err(error) if error.cause == Cause::Timeout));
    assert!(marker.with_extension("started").exists());
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(
        !marker.exists(),
        "remote command wrote after the caller deadline"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_remote_descendant_holding_an_output_pipe_stays_bound_to_the_deadline() {
    let fixture = Fixture::new();
    fixture.scenario(json!({"mode": "execute"}));
    let marker = fixture.root.path().join("write");
    let argv = [
        "python3".into(),
        "-c".into(),
        "import subprocess, sys; subprocess.Popen([sys.executable, '-c', sys.argv[1], sys.argv[2]]); sys.exit(42)".into(),
        "from pathlib import Path; import sys, time; p = Path(sys.argv[1]); p.with_suffix('.started').touch(); time.sleep(3); p.touch()".into(),
        marker.as_os_str().into(),
    ];
    let options = CallOptions::new(Duration::from_secs(2), 1024);
    let result = fixture.computer.execute(&argv, &[], &options).await;
    assert!(matches!(result, Err(error) if error.cause == Cause::Timeout));
    assert!(marker.with_extension("started").exists());
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(
        !marker.exists(),
        "the inherited stream kept remote work running"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_watchdog_that_wakes_after_the_deadline_still_stops_the_remote_command() {
    let fixture = Fixture::new();
    fixture.scenario(json!({"mode": "execute"}));
    let pids = fixture.root.path().join("pids");
    let argv = [
        "python3".into(),
        "-c".into(),
        "from pathlib import Path; import os, signal, sys, time; os.kill(os.getppid(), signal.SIGSTOP); Path(sys.argv[1]).write_text(f'{os.getppid()} {os.getpid()}'); time.sleep(30)".into(),
        pids.as_os_str().into(),
    ];
    let options = CallOptions::new(Duration::from_secs(3), 1024);
    let result = fixture.computer.execute(&argv, &[], &options).await;
    assert!(matches!(result, Err(error) if error.cause == Cause::Timeout));
    let pids = std::fs::read_to_string(pids).unwrap();
    let (watchdog, command) = pids.split_once(' ').unwrap();
    let command = Path::new("/proc").join(command);
    assert!(
        command.exists(),
        "the stopped watchdog cannot have ended the remote command yet"
    );
    let woken = std::process::Command::new("kill")
        .args(["-CONT", watchdog])
        .status()
        .unwrap();
    assert!(woken.success(), "the watchdog died with the local ssh");
    tokio::time::timeout(Duration::from_secs(10), async {
        while command.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the woken watchdog must stop the remote command");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn denying_remote_process_group_setup_cannot_kill_an_unrelated_sibling() {
    let fixture = Fixture::new();
    let relay = r#"
from pathlib import Path
import ctypes, errno, os, subprocess, sys

root = Path(sys.argv[2])
sibling = subprocess.Popen([sys.executable, '-c',
    'from pathlib import Path; import sys, time; time.sleep(1.6); Path(sys.argv[1]).touch()',
    str(root / 'sibling-finished')], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
seccomp = ctypes.CDLL('libseccomp.so.2')
seccomp.seccomp_init.argtypes = [ctypes.c_uint32]
seccomp.seccomp_init.restype = ctypes.c_void_p
seccomp.seccomp_syscall_resolve_name.argtypes = [ctypes.c_char_p]
seccomp.seccomp_rule_add.argtypes = [ctypes.c_void_p, ctypes.c_uint32, ctypes.c_int, ctypes.c_uint]
seccomp.seccomp_load.argtypes = [ctypes.c_void_p]
seccomp.seccomp_release.argtypes = [ctypes.c_void_p]

def deny_group_setup():
    policy = seccomp.seccomp_init(0x7fff0000)
    syscall_name = seccomp.seccomp_syscall_resolve_name(sys.argv[3].encode('ascii'))
    if not policy or syscall_name < 0 or seccomp.seccomp_rule_add(policy, 0x00050000 | errno.EPERM, syscall_name, 0) or seccomp.seccomp_load(policy):
        os._exit(126)
    seccomp.seccomp_release(policy)
    (root / 'group-filter-installed').touch()

result = subprocess.run(['/bin/sh', '-c', sys.argv[1]], preexec_fn=deny_group_setup, check=False)
sibling.wait()
sys.exit(result.returncode)
"#;
    fixture
        .computer
        .execute(&["warmup".into()], &[], &fixture.options())
        .await
        .unwrap();
    fixture.scenario(json!({"mode": "group-denied", "relay": relay}));
    let argv = ["/bin/sleep".into(), "3".into()];
    let options = CallOptions::new(Duration::from_secs(1), 1024);
    let _ = fixture.computer.execute(&argv, &[], &options).await;
    assert!(fixture.root.path().join("group-filter-installed").exists());
    tokio::time::timeout(Duration::from_secs(2), async {
        while !fixture.root.path().join("sibling-finished").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the unrelated sibling must finish when setpgid is denied");

    for denied in ["setsid", "prctl"] {
        let fixture = Fixture::new();
        fixture.scenario(json!({"mode": "group-denied", "relay": relay, "denied": denied}));
        let marker = fixture.root.path().join("unsupervised-command");
        let result = fixture
            .computer
            .execute(
                &["/usr/bin/touch".into(), marker.as_os_str().into()],
                &[],
                &fixture.options(),
            )
            .await;
        assert!(matches!(result, Err(error) if error.cause == Cause::SshUnreachable));
        assert!(fixture.root.path().join("group-filter-installed").exists());
        assert!(fixture.root.path().join("sibling-finished").exists());
        assert!(!marker.exists());
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn remote_supervisor_startup_failures_report_reason_and_open_breaker() {
    let sh_fixture = Fixture::new();
    sh_fixture.scenario(json!({"mode": "missing-python", "shell": "/bin/sh"}));
    let marker = sh_fixture.root.path().join("should-not-run");
    let argv: [OsString; 2] = ["/usr/bin/touch".into(), marker.as_os_str().into()];
    for _ in 0..3 {
        let err = sh_fixture
            .computer
            .execute(&argv, &[], &sh_fixture.options())
            .await
            .err()
            .unwrap();
        assert_eq!(err.cause, Cause::SshUnreachable);
        assert_eq!(
            err.detail.as_str(),
            "remote deadline supervisor did not start (no-python)"
        );
    }
    assert!(!marker.exists());
    assert_eq!(sh_fixture.traces().len(), 3);
    let opened = sh_fixture
        .computer
        .execute(&argv, &[], &sh_fixture.options())
        .await
        .err()
        .unwrap();
    assert_eq!(opened.cause, Cause::SshUnreachable);
    assert_eq!(opened.detail.as_str(), "transport circuit open");
    assert_eq!(sh_fixture.traces().len(), 3);

    if Path::new("/bin/bash").exists() {
        let bash_fixture = Fixture::new();
        bash_fixture.scenario(json!({"mode": "missing-python", "shell": "/bin/bash"}));
        let err = bash_fixture
            .computer
            .execute(&argv, &[], &bash_fixture.options())
            .await
            .err()
            .unwrap();
        assert_eq!(err.cause, Cause::SshUnreachable);
        assert_eq!(
            err.detail.as_str(),
            "remote deadline supervisor did not start (no-python)"
        );
    }

    let children_fixture = Fixture::new();
    children_fixture.scenario(json!({"mode": "missing-children"}));
    let err = children_fixture
        .computer
        .execute(&argv, &[], &children_fixture.options())
        .await
        .err()
        .unwrap();
    assert_eq!(err.cause, Cause::SshUnreachable);
    assert_eq!(
        err.detail.as_str(),
        "remote deadline supervisor did not start (no-children)"
    );
    assert!(!marker.exists());

    let prctl_relay = r#"
from pathlib import Path
import ctypes, errno, os, subprocess, sys

root = Path(sys.argv[2])
seccomp = ctypes.CDLL('libseccomp.so.2')
seccomp.seccomp_init.argtypes = [ctypes.c_uint32]
seccomp.seccomp_init.restype = ctypes.c_void_p
seccomp.seccomp_syscall_resolve_name.argtypes = [ctypes.c_char_p]
seccomp.seccomp_rule_add.argtypes = [ctypes.c_void_p, ctypes.c_uint32, ctypes.c_int, ctypes.c_uint]
seccomp.seccomp_load.argtypes = [ctypes.c_void_p]
seccomp.seccomp_release.argtypes = [ctypes.c_void_p]

def deny_prctl():
    policy = seccomp.seccomp_init(0x7fff0000)
    syscall_name = seccomp.seccomp_syscall_resolve_name(sys.argv[3].encode('ascii'))
    if not policy or syscall_name < 0 or seccomp.seccomp_rule_add(policy, 0x00050000 | errno.EPERM, syscall_name, 0) or seccomp.seccomp_load(policy):
        os._exit(126)
    seccomp.seccomp_release(policy)

result = subprocess.run(['/bin/sh', '-c', sys.argv[1]], preexec_fn=deny_prctl, check=False)
sys.exit(result.returncode)
"#;
    let subreaper_fixture = Fixture::new();
    subreaper_fixture
        .scenario(json!({"mode": "group-denied", "relay": prctl_relay, "denied": "prctl"}));
    let err = subreaper_fixture
        .computer
        .execute(&argv, &[], &subreaper_fixture.options())
        .await
        .err()
        .unwrap();
    assert_eq!(err.cause, Cause::SshUnreachable);
    assert_eq!(
        err.detail.as_str(),
        "remote deadline supervisor did not start (no-subreaper)"
    );
    assert!(!marker.exists());

    let script_no_python = Fixture::new();
    script_no_python
        .scenario(json!({"mode": "startup-exit", "code": 125, "stderr": "no-python\n"}));
    let err = script_no_python
        .computer
        .execute(&argv, &[], &script_no_python.options())
        .await
        .err()
        .unwrap();
    assert_eq!(err.cause, Cause::SshUnreachable);
    assert_eq!(
        err.detail.as_str(),
        "remote deadline supervisor did not start (no-python)"
    );

    let unrelated = Fixture::new();
    unrelated
        .scenario(json!({"mode": "startup-exit", "code": 127, "stderr": "permission denied\n"}));
    let err = unrelated
        .computer
        .execute(&argv, &[], &unrelated.options())
        .await
        .err()
        .unwrap();
    assert_eq!(err.cause, Cause::SshUnreachable);
    assert_eq!(
        err.detail.as_str(),
        "remote deadline supervisor did not start"
    );
}

#[tokio::test]
async fn clones_limit_a_computer_to_four_concurrent_channels() {
    let fixture = Fixture::new();
    fixture.scenario(json!({"mode":"gate"}));
    let mut calls = Vec::new();
    for _ in 0..12 {
        let computer = fixture.computer.clone();
        calls.push(tokio::spawn(async move {
            computer
                .execute(
                    &["fixture-agent".into()],
                    &[],
                    &CallOptions::new(Duration::from_secs(10), 1024),
                )
                .await
        }));
    }
    let started = |fixture: &Fixture| {
        std::fs::read_to_string(fixture.root.path().join("trace.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|trace| trace["event"] == "start")
            .count()
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let running = started(&fixture);
        assert!(
            running <= 4,
            "{running} channels started while four were held; the limit is 4"
        );
        if running == 4 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the four channels never started"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_eq!(
        started(&fixture),
        4,
        "a fifth channel started while four were held"
    );
    std::fs::write(fixture.root.path().join("gate-release"), b"go").unwrap();
    for call in calls {
        assert!(call.await.unwrap().is_ok());
    }
    let mut active = 0;
    let mut max = 0;
    for trace in fixture.traces() {
        if trace["event"] == "start" {
            active += 1;
            max = max.max(active);
        } else {
            active -= 1;
        }
    }
    assert_eq!(active, 0);
    assert!(max <= 4, "{max} channels ran at once; the limit is 4");
    assert_eq!(max, 4, "the four channels never overlapped");
}

#[tokio::test]
async fn three_transport_failures_open_the_breaker_then_allow_a_probe() {
    let fixture = Fixture::new();
    fixture.scenario(json!({"mode":"unreachable"}));
    for _ in 0..3 {
        assert!(
            matches!(fixture.computer.execute(&["fixture-agent".into()], &[], &fixture.options()).await, Err(error) if error.cause == Cause::SshUnreachable)
        );
    }
    assert_eq!(fixture.traces().len(), 3);
    assert!(
        fixture
            .computer
            .execute(&["fixture-agent".into()], &[], &fixture.options())
            .await
            .is_err()
    );
    assert_eq!(fixture.traces().len(), 3);
    fixture.scenario(json!({"mode":"ok"}));
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(31)).await;
    tokio::time::resume();
    assert!(
        fixture
            .computer
            .execute(&["fixture-agent".into()], &[], &fixture.options())
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn host_key_failure_is_classified_without_retaining_stderr() {
    let fixture = Fixture::new();
    fixture.scenario(json!({"mode":"host-key"}));
    assert!(
        matches!(fixture.computer.execute(&["fixture-agent".into()], &[], &fixture.options()).await, Err(error) if error.cause == Cause::HostKeyMismatch)
    );
}

#[tokio::test]
async fn missing_agent_uploads_once_then_checks_hash_and_handshake_each_time() {
    let fixture = Fixture::new();
    let (artifact, scenario) = fixture.artifact();
    fixture.scenario(scenario);
    let client = AgentClient::new(fixture.computer.clone(), artifact);
    client.ensure(&fixture.options()).await.unwrap();
    client.ensure(&fixture.options()).await.unwrap();
    let uploads = fixture
        .traces()
        .iter()
        .filter(|row| row["tool"] == "scp")
        .count();
    assert_eq!(uploads, 1);
    assert_eq!(
        std::fs::read(fixture.root.path().join("installed")).unwrap(),
        b"fixture binary bytes"
    );
    let request = Request {
        protocol: 1,
        verb: "health".into(),
        id: "fixture-1".into(),
        deadline_ms: 1000,
        args: json!({}),
    };
    let events = client.call(&request, &fixture.options()).await.unwrap();
    assert!(
        matches!(events.last(), Some(aac_protocol::Event::Result { id, .. }) if id == "fixture-1")
    );
}

#[tokio::test]
async fn corrupt_upload_does_not_replace_an_existing_agent_or_retry() {
    let fixture = Fixture::new();
    let (artifact, mut scenario) = fixture.artifact();
    scenario["corruptUpload"] = json!(true);
    fixture.scenario(scenario);
    std::fs::write(
        fixture.root.path().join("installed"),
        b"old retained binary",
    )
    .unwrap();
    let client = AgentClient::new(fixture.computer.clone(), artifact);
    assert!(client.ensure(&fixture.options()).await.is_err());
    assert_eq!(
        std::fs::read(fixture.root.path().join("installed")).unwrap(),
        b"old retained binary"
    );
    assert_eq!(
        fixture
            .traces()
            .iter()
            .filter(|row| row["tool"] == "scp")
            .count(),
        1
    );
}

#[tokio::test]
async fn scan_shipping_is_fake_only_uploads_once_and_keeps_discovery_frame_capacity() {
    let fixture = Fixture::new();
    let (artifact, mut scenario) = fixture.artifact();
    let value = json!({"version":2,"truncated":false,"kinds":{},"rows":[],"srows":[],"fixture":"x".repeat(1_100_000)});
    scenario["value"] = value.clone();
    fixture.scenario(scenario);
    let client = AgentClient::new(fixture.computer.clone(), artifact);
    let mut request = Request {
        protocol: 1,
        verb: "scan-usage".into(),
        id: "scan-fixture".into(),
        deadline_ms: 1000,
        args: json!({"kinds":["codex"],"minDateMs":0,"fingerprints":{},"fixture":"x".repeat(1_100_000)}),
    };
    let options = CallOptions::new(Duration::from_secs(5), 8 * 1024 * 1024);
    for _ in 0..2 {
        let events = client.call(&request, &options).await.unwrap();
        assert!(
            matches!(events.last(), Some(aac_protocol::Event::Result { value: actual, .. }) if actual == &value)
        );
    }
    assert_eq!(
        fixture
            .traces()
            .iter()
            .filter(|row| row["tool"] == "scp")
            .count(),
        1
    );
    request.verb = "health".into();
    assert_eq!(
        client.call(&request, &options).await.unwrap_err().cause,
        Cause::OutputTooLarge
    );
}

#[tokio::test]
async fn mem7_scan_arguments_are_sent_byte_for_byte_inside_the_envelope_and_let_go() {
    let fixture = Fixture::new();
    let (artifact, mut scenario) = fixture.artifact();
    scenario["recordStdin"] = json!(true);
    scenario["value"] = json!({"version": 2});
    fixture.scenario(scenario);
    let client = AgentClient::new(fixture.computer.clone(), artifact);
    let text = format!(
        r#"{{ "kinds":["codex"], "minDateMs":0e0, "fingerprints":{{"a\u00e9":{{"x":1.50}}}}, "fixture":"{}" }}"#,
        "x".repeat(200_000)
    );
    let args: StdinPart = std::sync::Arc::new(text.clone().into_bytes());
    let options = CallOptions::new(Duration::from_secs(5), 1024 * 1024);
    let (_input, controls) = tokio::sync::mpsc::channel(8);
    let (progress, _events) = tokio::sync::mpsc::channel(4);
    let terminal = client
        .call_controlled_args(
            "scan-usage",
            "g14-activity-1-ubuntu-codex",
            120_000,
            std::sync::Arc::clone(&args),
            &options,
            controls,
            progress,
        )
        .await
        .unwrap();
    assert!(matches!(terminal, RawTerminal::Result(value) if value == br#"{"version": 2}"#));
    let expected = format!(
        r#"{{"protocol":1,"verb":"scan-usage","id":"g14-activity-1-ubuntu-codex","deadlineMs":120000,"args":{text}}}"#
    ) + "\n";
    assert_eq!(
        std::fs::read(fixture.root.path().join("stdin.bin")).unwrap(),
        expected.into_bytes()
    );
    assert_eq!(
        std::sync::Arc::strong_count(&args),
        1,
        "the transport holds no share of the arguments after the call"
    );
    for (verb, id, text) in [
        ("scan-usage", "fixture", "[1]"),
        ("scan-usage", "fixture", "{\"a\":"),
        ("scan-usage", "bad id", "{}"),
        ("Scan", "fixture", "{}"),
    ] {
        let (_input, controls) = tokio::sync::mpsc::channel(8);
        let (progress, _events) = tokio::sync::mpsc::channel(4);
        let refused = client
            .call_controlled_args(
                verb,
                id,
                1000,
                std::sync::Arc::new(text.as_bytes().to_vec()),
                &options,
                controls,
                progress,
            )
            .await;
        assert!(
            matches!(refused, Err(ref failure) if failure.cause == Cause::Refused),
            "{verb} {id} {text}"
        );
    }
}

#[tokio::test]
async fn mem7_shared_stdin_parts_are_written_in_order() {
    let fixture = Fixture::new();
    let argv: Vec<OsString> = vec!["fixture-agent".into()];
    let first: StdinPart = std::sync::Arc::new(b"{\"fixture\":".to_vec());
    let stdin = Stdin::default()
        .part(std::sync::Arc::clone(&first))
        .part(std::sync::Arc::new(b"1}"))
        .part(std::sync::Arc::new(b"\n"));
    assert_eq!(stdin.len(), 14);
    let output = fixture
        .computer
        .execute_stdin(&argv, stdin, &fixture.options())
        .await
        .unwrap();
    assert_eq!(output.stdout, b"{\"fixture\":1}\n");
    assert_eq!(std::sync::Arc::strong_count(&first), 1);
}

#[tokio::test]
async fn every_handshake_dimension_is_checked() {
    for field in ["name", "version", "target", "protocol"] {
        let fixture = Fixture::new();
        let (artifact, mut scenario) = fixture.artifact();
        scenario["wrongHandshake"] = json!(field);
        fixture.scenario(scenario);
        let client = AgentClient::new(fixture.computer.clone(), artifact);
        assert!(
            matches!(client.ensure(&fixture.options()).await, Err(error) if error.cause == Cause::AgentMismatch)
        );
    }
}

#[tokio::test]
async fn windows_shipping_uses_the_reported_localappdata_path() {
    for local_app_data in ["R:\\redirected-cache", "R:\\redirected-cache-λ-"] {
        let fixture = Fixture::for_os(OperatingSystem::Windows);
        let (artifact, mut scenario) = fixture.artifact();
        let hash = scenario["hash"].as_str().unwrap().to_owned();
        scenario["localAppData"] = json!(local_app_data);
        fixture.scenario(scenario);
        let client = AgentClient::new(fixture.computer.clone(), artifact);
        client.ensure(&fixture.options()).await.unwrap();
        let traces = fixture.traces();
        let upload = traces.iter().find(|trace| trace["tool"] == "scp").unwrap();
        let target = upload["argv"].as_array().unwrap().last().unwrap();
        assert_eq!(
            target.as_str().unwrap(),
            format!(
                "fixture@fixture.invalid:{}/ai-account-center/bin/aac-agent-{hash}.part",
                local_app_data.replace('\\', "/")
            )
        );
    }
}

#[tokio::test]
async fn windows_shipping_refuses_a_part_path_it_did_not_derive() {
    let cases = [
        "http://attacker.invalid/aac-agent-HASH.part",
        "R:\\ai-account-center\\bin\\other.part",
        "R:\\ai-account-center\u{1}\\bin\\aac-agent-HASH.part",
    ];
    for case in cases {
        let fixture = Fixture::for_os(OperatingSystem::Windows);
        let (artifact, mut scenario) = fixture.artifact();
        let hash = scenario["hash"].as_str().unwrap().to_owned();
        scenario["partPath"] = json!(case.replace("HASH", &hash));
        fixture.scenario(scenario);
        let client = AgentClient::new(fixture.computer.clone(), artifact);
        let result = client.ensure(&fixture.options()).await;
        assert!(
            matches!(result, Err(ref error) if error.cause == Cause::AgentMismatch
                && error.detail.as_str() == "invalid agent cache upload path"),
            "{case}: {result:?}"
        );
        assert!(
            fixture.traces().iter().all(|trace| trace["tool"] != "scp"),
            "{case}: the upload ran with a path the transport did not derive"
        );
    }
}

#[tokio::test]
async fn agent_event_correlation_and_terminal_order_are_checked() {
    for invalid in ["wrongEventId", "duplicateTerminal"] {
        let fixture = Fixture::new();
        let (artifact, mut scenario) = fixture.artifact();
        scenario[invalid] = json!(true);
        fixture.scenario(scenario);
        let client = AgentClient::new(fixture.computer.clone(), artifact);
        let request = Request {
            protocol: 1,
            verb: "health".into(),
            id: "fixture-1".into(),
            deadline_ms: 1000,
            args: json!({}),
        };
        assert!(
            matches!(client.call(&request, &fixture.options()).await, Err(error) if error.cause == Cause::AgentMismatch)
        );
    }
}

#[tokio::test]
async fn dropping_a_call_reaps_its_process_and_releases_the_channel() {
    let fixture = Fixture::new();
    fixture.scenario(json!({"mode":"sleep"}));
    let computer = fixture.computer.clone();
    let call = tokio::spawn(async move {
        computer
            .execute(
                &["fixture-agent".into()],
                &[],
                &CallOptions::new(Duration::from_secs(5), 1024),
            )
            .await
    });
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while fixture.traces().is_empty() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "fake process did not start"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    call.abort();
    let _ = call.await;
    let pid = fixture.traces()[0]["pid"].as_u64().unwrap();
    while Path::new(&format!("/proc/{pid}")).exists() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "aborted child was not reaped"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    fixture.scenario(json!({"mode":"ok"}));
    assert!(
        fixture
            .computer
            .execute(&["fixture-agent".into()], &[], &fixture.options())
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn control_socket_directory_is_private_and_symlinks_are_refused() {
    let fixture = Fixture::new();
    fixture
        .computer
        .execute(&["fixture-agent".into()], &[], &fixture.options())
        .await
        .unwrap();
    let run = fixture.root.path().join("run");
    assert_eq!(
        std::fs::metadata(&run).unwrap().permissions().mode() & 0o777,
        0o700
    );
    std::fs::remove_dir(&run).unwrap();
    std::os::unix::fs::symlink(fixture.root.path(), &run).unwrap();
    assert!(
        matches!(fixture.computer.execute(&["fixture-agent".into()], &[], &fixture.options()).await, Err(error) if error.cause == Cause::Refused)
    );
}

#[tokio::test]
async fn regression_m4_option_paths_survive_openssh_parsing_or_are_refused() {
    let policy = SshPolicy::new("/fixture/known_hosts".into(), "/fixture/run".into());
    let output = std::process::Command::new("/usr/bin/ssh")
        .args(["-G", "-F", "/dev/null"])
        .args(
            policy
                .argv(Path::new("/fixture/key with space"), false)
                .await
                .unwrap(),
        )
        .arg("fixture.invalid")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "OpenSSH rejected valid pinned argv"
    );
    let config = String::from_utf8(output.stdout).unwrap();
    assert!(
        config
            .lines()
            .any(|line| line == "userknownhostsfile /fixture/known_hosts")
    );
    assert!(config.lines().any(|line| line == "stricthostkeychecking true" || line == "stricthostkeychecking yes"));
    for path in [
        "/fixture/with\"quote",
        "/fixture/with'quote",
        "/fixture/with\\escape",
        "/fixture/%h",
        "/fixture/${ENV}",
        "/fixture/~other",
    ] {
        for policy in [
            SshPolicy::new(path.into(), "/fixture/run".into()),
            SshPolicy::new("/fixture/known_hosts".into(), path.into()),
        ] {
            assert!(
                matches!(policy.argv(Path::new("/fixture/key"), false).await, Err(error) if error.cause == Cause::Refused),
                "unsupported OpenSSH option path must be refused"
            );
        }
    }
}

#[tokio::test]
async fn l5_openssh_option_paths_with_spaces_are_one_literal_path() {
    let policy = SshPolicy::new("/fixture/known hosts".into(), "/fixture/run space".into());
    let argv = policy
        .argv(Path::new("/fixture/key with space"), false)
        .await
        .unwrap();
    assert!(
        argv.windows(2)
            .any(|a| a[0] == "-o" && a[1] == "UpdateHostKeys=no")
    );
    let output = std::process::Command::new("/usr/bin/ssh")
        .args(["-G", "-F", "/dev/null"])
        .args(argv)
        .arg("fixture.invalid")
        .output()
        .unwrap();
    assert!(output.status.success());
    let config = String::from_utf8(output.stdout).unwrap();
    assert!(config.lines().any(|line| line == "updatehostkeys false"));
    assert!(
        config
            .lines()
            .any(|l| l == "userknownhostsfile /fixture/known hosts")
    );
    assert!(
        config
            .lines()
            .any(|l| l.starts_with("controlpath /fixture/run space/cm-"))
    );
}

#[tokio::test]
async fn l5_early_exit_keeps_87_instead_of_epipe_and_does_not_open_breaker() {
    let fixture = Fixture::for_os(if cfg!(target_os = "macos") {
        OperatingSystem::Mac
    } else {
        OperatingSystem::Linux
    });
    fixture.scenario(json!({"mode": "execute"}));
    for _ in 0..4 {
        let output = fixture
            .computer
            .execute(
                &["/bin/sh".into(), "-c".into(), "exit 87".into()],
                &vec![b'x'; 1024 * 1024],
                &fixture.options(),
            )
            .await
            .unwrap();
        assert_eq!(output.code, Some(87));
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn remote_child_exit_codes_are_distinct_from_supervisor_failures() {
    let fixture = Fixture::new();
    fixture.scenario(json!({"mode": "execute"}));
    for code in [124, 125] {
        let output = fixture
            .computer
            .execute(
                &[
                    "/bin/sh".into(),
                    "-c".into(),
                    format!("printf result >&2; exit {code}").into(),
                ],
                &[],
                &fixture.options(),
            )
            .await
            .unwrap();
        assert_eq!(output.code, Some(code));
        assert_eq!(output.stderr, b"result");
    }
    let missing = fixture
        .computer
        .execute(
            &[fixture.root.path().join("missing-binary").into_os_string()],
            &[],
            &fixture.options(),
        )
        .await
        .unwrap();
    assert_eq!(missing.code, Some(127));
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn remote_deadline_with_full_or_paced_stderr_returns_timeout_and_opens_breaker() {
    let fixture = Fixture::new();
    fixture
        .computer
        .execute(&["warmup".into()], &[], &fixture.options())
        .await
        .unwrap();
    fixture.scenario(json!({"mode": "stderr-relay", "readyDelay": 0.55, "drainPause": 0.70}));
    let full_pipe_argv = [
        "python3".into(),
        "-c".into(),
        "import sys, time; sys.stderr.buffer.write(b'E' * 98304); sys.stderr.buffer.flush(); time.sleep(5)".into(),
    ];
    for _ in 0..3 {
        let options = CallOptions::new(Duration::from_millis(1600), 256 * 1024);
        let result = fixture
            .computer
            .execute(&full_pipe_argv, &[], &options)
            .await;
        assert!(matches!(result, Err(error) if error.cause == Cause::Timeout));
    }
    let blocked = fixture
        .computer
        .execute(&["after-breaker".into()], &[], &fixture.options())
        .await;
    assert!(matches!(blocked, Err(error) if error.cause == Cause::SshUnreachable));

    let paced_argv = [
        "python3".into(),
        "-c".into(),
        "import sys, time\nchunk = b'X' * 4096\nwhile True:\n    sys.stderr.buffer.write(chunk)\n    sys.stderr.buffer.flush()\n    time.sleep(0.002)\n".into(),
    ];
    for _ in 0..3 {
        let fixture = Fixture::new();
        fixture
            .computer
            .execute(&["warmup".into()], &[], &fixture.options())
            .await
            .unwrap();
        fixture.scenario(json!({"mode": "stderr-relay", "readyDelay": 0.55, "chunkSize": 4096, "chunkDelay": 0.01}));
        let options = CallOptions::new(Duration::from_millis(1600), 1024 * 1024);
        let result = fixture.computer.execute(&paced_argv, &[], &options).await;
        assert!(matches!(result, Err(error) if error.cause == Cause::Timeout));
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn early_supervisor_signal_reports_ssh_unreachable_and_restores_stderr_blocking() {
    let fixture = Fixture::new();
    fixture
        .computer
        .execute(&["warmup".into()], &[], &fixture.options())
        .await
        .unwrap();
    fixture.scenario(json!({"mode": "signal-supervisor", "waitFor": "started"}));
    let started = fixture.root.path().join("started");
    let survived = fixture.root.path().join("survived");
    let argv = [
        "python3".into(),
        "-c".into(),
        "from pathlib import Path; import signal, sys, time; signal.signal(signal.SIGTERM, signal.SIG_IGN); Path(sys.argv[1]).touch(); time.sleep(1.2); Path(sys.argv[2]).touch()".into(),
        started.as_os_str().into(),
        survived.as_os_str().into(),
    ];
    let options = CallOptions::new(Duration::from_secs(4), 1024);
    let result = fixture.computer.execute(&argv, &[], &options).await;
    assert!(matches!(result, Err(error) if error.cause == Cause::SshUnreachable));
    assert!(started.exists());
    assert_eq!(
        std::fs::read_to_string(fixture.root.path().join("stderr-blocking-after")).unwrap(),
        "1"
    );
    tokio::time::sleep(Duration::from_millis(1400)).await;
    assert!(!survived.exists());
}

#[tokio::test]
async fn l5_second_call_reuses_a_verified_handshake() {
    let fixture = Fixture::new();
    let (artifact, scenario) = fixture.artifact();
    fixture.scenario(scenario);
    let client = AgentClient::new(fixture.computer.clone(), artifact);
    let request = Request {
        protocol: 1,
        verb: "health".into(),
        id: "reuse".into(),
        deadline_ms: 1000,
        args: json!({}),
    };
    client.call(&request, &fixture.options()).await.unwrap();
    client
        .clone()
        .call(&request, &fixture.options())
        .await
        .unwrap();
    let traces = fixture.traces();
    let probes = traces
        .iter()
        .filter(|t| {
            t["tool"] == "ssh"
                && t["argv"]
                    .as_array()
                    .unwrap()
                    .last()
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .contains("probe")
        })
        .count();
    assert_eq!(probes, 1, "one verified handshake per shared client");
}

#[tokio::test]
async fn l5_existing_only_never_prepares_uploads_or_changes_remote_cache() {
    for wrong in [false, true] {
        let fixture = Fixture::new();
        let (artifact, mut scenario) = fixture.artifact();
        let installed = fixture.root.path().join("installed");
        if wrong {
            std::fs::write(&installed, b"fixture binary bytes").unwrap();
            scenario["wrongHandshake"] = json!("version");
        }
        fixture.scenario(scenario.clone());
        let client = AgentClient::existing(fixture.computer.clone(), artifact);
        assert!(client.ensure(&fixture.options()).await.is_err());
        let traces = fixture.traces();
        assert_eq!(traces.len(), 1);
        assert_eq!(traces[0]["tool"], "ssh");
        assert!(!fixture.root.path().join("upload.part").exists());

        std::fs::write(installed, b"fixture binary bytes").unwrap();
        scenario["wrongHandshake"] = Value::Null;
        fixture.scenario(scenario);
        client.ensure(&fixture.options()).await.unwrap();
        client.ensure(&fixture.options()).await.unwrap();
        let traces = fixture.traces();
        assert_eq!(traces.len(), 2);
        assert!(traces.iter().all(|trace| trace["tool"] == "ssh"));
        assert!(!fixture.root.path().join("upload.part").exists());
    }
}

#[tokio::test]
async fn l5_powershell_smart_quotes_are_refused_before_ssh() {
    let fixture = Fixture::for_os(OperatingSystem::Windows);
    for quote in ['\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'] {
        let result = fixture
            .computer
            .execute(
                &["fixed".into(), format!("x{quote}; injected").into()],
                &[],
                &fixture.options(),
            )
            .await;
        assert!(matches!(result,Err(e) if e.cause==Cause::Refused));
    }
    assert!(fixture.traces().is_empty());
}

#[tokio::test]
async fn a_client_replaced_while_a_call_waits_for_a_channel_is_refused_not_launched() {
    let fixture = Fixture::new();
    fixture.scenario(json!({"mode":"sleep","seconds":1.5}));
    let call = |computer: Computer| {
        tokio::spawn(async move {
            computer
                .execute(
                    &["fixture-agent".into()],
                    &[],
                    &CallOptions::new(Duration::from_secs(10), 1024),
                )
                .await
        })
    };
    let busy: Vec<_> = (0..4).map(|_| call(fixture.computer.clone())).collect();
    while fixture
        .traces()
        .iter()
        .filter(|t| t["event"] == "start")
        .count()
        < 4
    {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let waiting = call(fixture.computer.clone());
    tokio::time::sleep(Duration::from_millis(300)).await;
    let staging = fixture.root.path().join("ssh.next");
    aac_test_support::write_executable(&staging, "#!/usr/bin/python3\nfrom pathlib import Path\nPath(__file__).with_name('replacement-ran').write_text('x')\n", 0o700)
    .unwrap();
    std::fs::rename(&staging, fixture.root.path().join("ssh")).unwrap();
    for call in busy {
        assert!(call.await.unwrap().is_ok());
    }
    let refused = waiting.await.unwrap().err().unwrap();
    assert_eq!(refused.cause, Cause::Refused);
    assert!(!fixture.root.path().join("replacement-ran").exists());
}

#[tokio::test]
async fn s3_scan_and_short_share_one_mux_per_host() {
    let policy = SshPolicy::new("/fixture/kh".into(), "/fixture/run".into());
    let make = |policy: SshPolicy, scan: bool| async move {
        let args: Vec<String> = policy
            .argv(Path::new("/fixture/key"), scan)
            .await
            .unwrap()
            .into_iter()
            .map(|s| s.into_string().unwrap())
            .collect();
        let cp = args
            .iter()
            .find(|s| s.starts_with("ControlPath="))
            .unwrap()
            .clone();
        let keepalive = args
            .iter()
            .find(|s| s.starts_with("ServerAliveCountMax="))
            .unwrap()
            .clone();
        (cp, keepalive, args)
    };
    let (cp_scan, ka_scan, args_scan) = make(policy.clone(), true).await;
    let (cp_short, ka_short, args_short) = make(policy, false).await;
    assert_eq!(ka_scan, "ServerAliveCountMax=6");
    assert_eq!(ka_short, "ServerAliveCountMax=6");
    assert_eq!(cp_scan, cp_short, "one mux per host, not two");
    for args in [&args_scan, &args_short] {
        assert!(args.iter().any(|a| a == "ControlPersist=120"));
        assert!(args.iter().any(|a| a == "ControlMaster=auto"));
    }
}

fn age_control_socket(path: &Path) {
    let status = Command::new("touch")
        .args(["-m", "-t", "200001010000"])
        .arg(path)
        .status()
        .unwrap();
    assert!(status.success(), "could not backdate {}", path.display());
}

async fn wait_until_listener_closed(path: &Path) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        if std::os::unix::net::UnixStream::connect(path).is_err() {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the closed listener at {} still accepted a connect",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn s3_stale_cm_sockets_are_purged_and_live_kept() {
    let dir = tempfile::tempdir().unwrap();
    let live_path = dir.path().join("cm-live-aaaa-%C");
    let _live = std::os::unix::net::UnixListener::bind(&live_path).unwrap();

    let stale_path = dir.path().join("cm-stale-bbbb-%C");
    {
        let l = std::os::unix::net::UnixListener::bind(&stale_path).unwrap();
        drop(l);
    }
    assert!(stale_path.exists());
    wait_until_listener_closed(&stale_path).await;
    age_control_socket(&stale_path);

    let fresh_path = dir.path().join("cm-fresh-cccc-%C");
    {
        let l = std::os::unix::net::UnixListener::bind(&fresh_path).unwrap();
        drop(l);
    }
    assert!(fresh_path.exists());

    let other = dir.path().join("not-a-mux");
    std::fs::write(&other, b"x").unwrap();

    SshPolicy::cleanup_stale_sockets(dir.path());

    assert!(live_path.exists(), "live master socket was purged");
    assert!(
        !stale_path.exists(),
        "stale cm-* socket survived startup purge"
    );
    assert!(
        fresh_path.exists(),
        "fresh cm-* (mid-creation) must survive the 2 s guard"
    );
    assert!(other.exists());
}

#[tokio::test]
async fn the_listener_wait_outlives_a_duplicate_that_closes_late() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cm-late-dd-%C");
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let held = listener.try_clone().unwrap();
    drop(listener);
    let closer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        drop(held);
    });
    assert!(
        std::os::unix::net::UnixStream::connect(&path).is_ok(),
        "a duplicate listener still answers, so one immediate connect passes here"
    );
    wait_until_listener_closed(&path).await;
    closer.join().unwrap();
    assert!(std::os::unix::net::UnixStream::connect(&path).is_err());
}

#[tokio::test]
async fn close_foreign_masters_exits_live_and_purges_dead() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("calls.log");
    let ssh = dir.path().join("ssh");
    aac_test_support::write_executable(
        &ssh,
        format!("#!/bin/sh\necho \"$*\" >> '{}'\nexit 0\n", log.display()),
        0o700,
    )
    .unwrap();

    let live_path = dir.path().join("cm-live-aaaa-%C");
    let _live = std::os::unix::net::UnixListener::bind(&live_path).unwrap();
    let dead_path = dir.path().join("cm-dead-bbbb-%C");
    {
        let l = std::os::unix::net::UnixListener::bind(&dead_path).unwrap();
        drop(l);
    }
    assert!(dead_path.exists());
    wait_until_listener_closed(&dead_path).await;
    age_control_socket(&live_path);
    age_control_socket(&dead_path);
    let fresh_path = dir.path().join("cm-fresh-cccc-%C");
    {
        let l = std::os::unix::net::UnixListener::bind(&fresh_path).unwrap();
        drop(l);
    }
    let not_socket = dir.path().join("cm-notasocket");
    std::fs::write(&not_socket, b"x").unwrap();
    let other = dir.path().join("not-a-mux");
    std::fs::write(&other, b"x").unwrap();

    SshPolicy::close_foreign_masters(dir.path(), &ssh, None);

    assert!(!live_path.exists(), "live foreign master socket survived");
    assert!(!dead_path.exists(), "dead cm-* socket survived");
    assert!(fresh_path.exists(), "fresh cm-* removed");
    assert!(not_socket.exists());
    assert!(other.exists());
    let calls = std::fs::read_to_string(&log).unwrap();
    assert_eq!(
        calls.lines().count(),
        1,
        "only the live master is asked to exit: {calls}"
    );
    assert!(
        calls.contains(&format!("-S {} -O exit", live_path.display())),
        "exit argv: {calls}"
    );
}

#[test]
fn close_foreign_masters_is_best_effort() {
    let dir = tempfile::tempdir().unwrap();
    let fresh = dir.path().join("cm-3333333333333333-fresh");
    drop(std::os::unix::net::UnixListener::bind(&fresh).unwrap());
    let regular = dir.path().join("cm-not-a-socket");
    std::fs::write(&regular, b"x").unwrap();
    let other = dir.path().join("not-a-mux");
    let _listener = std::os::unix::net::UnixListener::bind(&other).unwrap();
    let ssh = dir.path().join("missing-ssh");

    SshPolicy::close_foreign_masters(dir.path(), &ssh, None);
    SshPolicy::close_foreign_masters(dir.path(), Path::new("/nonexistent-ssh"), None);
    SshPolicy::close_foreign_masters(&regular, &ssh, None);

    assert!(fresh.exists(), "a master inside the 2 s window was removed");
    assert!(regular.exists(), "a non-socket cm-* entry was removed");
    assert!(other.exists(), "a non-master socket was removed");
}
