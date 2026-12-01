use super::*;
#[test]
fn chromium_duplicates_terminator_and_empty_values() {
    let args = [
        "ChatGPT",
        " --type=renderer ",
        "-type=",
        "--user-data-dir=Work One",
        "--",
        "--type=ignored",
    ]
    .map(String::from);
    let got = chromium_switches(&args);
    assert_eq!(got.get("type").map(String::as_str), Some(""));
    assert_eq!(
        got.get("user-data-dir").map(String::as_str),
        Some("Work One")
    );
}

fn process(pid: u32, args: &[&str]) -> Process {
    Process {
        pid,
        ppid: 1,
        start_time: format!("tick-{pid}"),
        state: "S".into(),
        args: args.iter().map(|s| (*s).into()).collect(),
        exe: "/opt/codex".into(),
        cwd: "/work".into(),
        env: BTreeMap::from([("HOME".into(), "/fixture".into())]),
        unit: None,
    }
}
fn daemon(pid: u32) -> Process {
    process(pid, &["codex", "app-server", "--listen", "unix://"])
}
fn desktop(pid: u32) -> Process {
    Process {
        exe: "/usr/lib/chatgpt/ChatGPT".into(),
        args: vec!["ChatGPT".into()],
        env: BTreeMap::from([
            ("HOME".into(), "/fixture".into()),
            ("DISPLAY".into(), ":4".into()),
        ]),
        ..process(pid, &[])
    }
}
#[test]
fn desktop_rewritten_children_and_node_mode() {
    let mut p = desktop(10);
    assert!(p.desktop());
    p.args = vec!["ChatGPT --type=renderer --user-data-dir=Work One".into()];
    assert!(!p.desktop());
    assert_eq!(chromium_switches(&p.argv())["user-data-dir"], "Work One");
    p.args = vec!["ChatGPT -- --type=renderer".into()];
    assert!(p.desktop());
    p.env.insert("ELECTRON_RUN_AS_NODE".into(), "0".into());
    assert!(!p.desktop());
}
#[test]
#[cfg_attr(windows, ignore = "the Linux Codex runtime joins POSIX folders")]
fn desktop_recovers_child_display_and_relative_folder_before_terminator() {
    let mut p = desktop(10);
    p.env.clear();
    p.args.push("--".into());
    let mut child = process(11, &["codex", "app-server", "--user-data-dir=Work One"]);
    child.ppid = 10;
    child.cwd = "/other".into();
    child.env.insert("DISPLAY".into(), ":9".into());
    child.env.insert("CODEX_SECRET".into(), "private".into());
    let launch = desktop_launcher(&p, &[p.clone(), child], Path::new("/fixture")).expect("recover");
    assert_eq!(launch.env["DISPLAY"], ":9");
    assert!(!launch.env.contains_key("CODEX_SECRET"));
    assert_eq!(
        launch.args,
        vec!["ChatGPT", "--user-data-dir=/other/Work One", "--"]
    );
    assert!(desktop_launcher(&p, &[p.clone()], Path::new("/fixture")).is_err());
}
#[test]
fn identities_homes_and_cgroups() {
    let mut p = daemon(1);
    let original = p.fingerprint();
    p.env.insert("TOKEN".into(), "not hashed".into());
    assert_eq!(p.fingerprint(), original);
    p.args.push("--new".into());
    assert_ne!(p.fingerprint(), original);
    p.env
        .insert("CODEX_HOME".into(), "../fixture/.codex".into());
    assert!(p.on_home(Path::new("/fixture/.codex")));
    let mut reused = p.clone();
    reused.start_time = "later".into();
    assert!(!p.same(&reused));
    assert_eq!(
        systemd_unit_of("0::/user.slice/app.slice/aac.service\n"),
        Some("aac.service".into())
    );
    assert_eq!(systemd_unit_of("1:cpu:/other.service"), None);
}

#[test]
fn systemd_launch_units_follow_wrapped_and_detached_processes() {
    for (shape, cgroup, expected) in [
        ("direct", "0::/user.slice/aac-launch-fixture.service", true),
        (
            "wrapper",
            "0::/user.slice/aac-launch-fixture.service/wrapper",
            true,
        ),
        (
            "double fork",
            "0::/user.slice/aac-launch-fixture.service/payload/children",
            true,
        ),
        (
            "legacy",
            "9:name=systemd:/user.slice/aac-launch-fixture.service/payload",
            true,
        ),
        ("unrelated", "0::/user.slice/ordinary.service", false),
        (
            "similar name",
            "0::/user.slice/not-aac-launch-fixture.service",
            false,
        ),
        (
            "non-systemd controller",
            "9:cpu:/user.slice/aac-launch-fixture.service",
            false,
        ),
    ] {
        assert_eq!(
            systemd_unit_of(cgroup).as_deref() == Some("aac-launch-fixture.service"),
            expected,
            "{shape}",
        );
    }
}

#[derive(Clone, Copy, Default)]
enum DesktopLaunch {
    #[default]
    Direct,
    Wrapper {
        start: &'static str,
    },
    Detached,
    Service(&'static str),
    Unattributed,
}

const FIXTURE_UNIT: &str = "aac-launch-fixture";

struct Fake {
    all: Vec<Process>,
    time: u64,
    busy: bool,
    signals: Vec<u32>,
    fail_signal: Option<u32>,
    desktop_launch: DesktopLaunch,
    surviving_child: Option<u32>,
    locked: bool,
    launched: usize,
}
impl Fake {
    fn new(all: Vec<Process>) -> Self {
        Self {
            all,
            time: 0,
            busy: false,
            signals: vec![],
            fail_signal: None,
            desktop_launch: DesktopLaunch::Direct,
            surviving_child: None,
            locked: false,
            launched: 0,
        }
    }
}
impl Backend for Fake {
    async fn scan(&mut self) -> Result<Vec<Process>> {
        Ok(self.all.clone())
    }
    async fn lock(&mut self) -> Result<()> {
        self.locked = true;
        Ok(())
    }
    async fn release(&mut self) {
        self.locked = false;
    }
    async fn assert_idle(&mut self, _: &[Process]) -> Result<()> {
        if self.busy { Err(Error::Busy) } else { Ok(()) }
    }
    async fn signal(&mut self, p: &Process, _: bool) -> Result<()> {
        if self.fail_signal == Some(p.pid) {
            self.fail_signal = None;
            return Err(Error::RestartFailed);
        }
        self.signals.push(p.pid);
        let children = descendants(p, &self.all);
        self.all
            .retain(|n| self.surviving_child == Some(n.pid) || !children.iter().any(|c| c.same(n)));
        Ok(())
    }
    async fn launch(&mut self, p: &Process, is_desktop: bool) -> Result<Launch> {
        assert!(!self.locked);
        self.launched += 1;
        let mut p = p.clone();
        p.pid += 100;
        p.start_time = "102".into();
        let mut launch = Launch {
            identity: Some(Identity {
                pid: p.pid,
                start_time: p.start_time.clone(),
            }),
            unit: None,
        };
        if is_desktop {
            p.ppid = 1;
            match self.desktop_launch {
                DesktopLaunch::Direct => {}
                DesktopLaunch::Wrapper { start } => {
                    let mut wrapper = process(p.pid + 2, &["wrapper"]);
                    wrapper.exe = "/bin/sh".into();
                    wrapper.start_time = start.into();
                    p.ppid = wrapper.pid;
                    launch.identity = Some(Identity {
                        pid: wrapper.pid,
                        start_time: wrapper.start_time.clone(),
                    });
                    self.all.push(wrapper);
                }
                DesktopLaunch::Detached => {
                    launch.identity = None;
                    launch.unit = Some(FIXTURE_UNIT.into());
                    p.env.insert(RESTART_TAG.into(), FIXTURE_UNIT.into());
                }
                DesktopLaunch::Service(cgroup) => {
                    launch.identity = None;
                    launch.unit = Some(FIXTURE_UNIT.into());
                    p.unit = systemd_unit_of(cgroup);
                }
                DesktopLaunch::Unattributed => {
                    launch.identity = None;
                    launch.unit = Some(FIXTURE_UNIT.into());
                    p.env.insert(RESTART_TAG.into(), "another-launch".into());
                }
            }
            let mut child = process(p.pid + 1, &["codex", "app-server"]);
            child.ppid = p.pid;
            self.all.push(child);
        }
        self.all.push(p);
        Ok(launch)
    }
    async fn verify_daemon(&mut self, _: &Process) -> Result<()> {
        if self.all.iter().any(Process::daemon) {
            Ok(())
        } else {
            Err(Error::RestartFailed)
        }
    }
    async fn remove_socket(&mut self) -> Result<()> {
        Ok(())
    }
    fn now(&self) -> u64 {
        self.time
    }
    async fn sleep(&mut self, d: std::time::Duration) {
        self.time += d.as_millis() as u64;
    }
}
fn runtime(all: Vec<Process>) -> Runtime<Fake> {
    Runtime::new("/fixture/.codex".into(), "/fixture".into(), Fake::new(all))
}
#[tokio::test]
async fn busy_and_hook_failure_never_signal() {
    let mut r = runtime(vec![daemon(10)]);
    r.backend.busy = true;
    assert_eq!(r.stop(|_| Ok(())).await, Err(Error::Busy));
    assert!(r.backend.signals.is_empty());
    assert!(!r.backend.locked);
    r.backend.busy = false;
    assert_eq!(
        r.stop(|_| Err(Error::RestartFailed)).await,
        Err(Error::RestartFailed)
    );
    assert!(r.backend.signals.is_empty());
}
#[tokio::test]
async fn stop_start_records_obligations_and_verifies_own_launch() {
    let d = desktop(20);
    let mut child = process(21, &["codex", "app-server"]);
    child.ppid = 20;
    let mut r = runtime(vec![daemon(10), d, child]);
    let mut hook = false;
    r.stop(|p| {
        assert_eq!(
            p,
            RestartPlan {
                daemon: true,
                desktops: 1
            }
        );
        hook = true;
        Ok(())
    })
    .await
    .expect("stop");
    assert!(hook);
    assert!(r.backend.locked);
    assert_eq!(
        r.retired_plan().await.expect("retired"),
        RestartPlan {
            daemon: true,
            desktops: 1
        }
    );
    r.start().await.expect("start");
    assert!(!r.backend.locked);
    assert_eq!(r.backend.launched, 2);
    assert_eq!(r.retired_plan().await.expect("retired").desktops, 0);
    assert!(r.verify_running_daemon().await.expect("verify").is_some());
    assert!(r.restart_state().await.expect("state").daemon.is_some());
}
#[tokio::test]
async fn unowned_stdio_refused_owned_browser_allowed_and_fresh_cli_ignored() {
    let mut r = runtime(vec![daemon(10), process(30, &["codex", "app-server"])]);
    assert_eq!(r.stop(|_| Ok(())).await, Err(Error::Busy));
    assert!(r.backend.signals.is_empty());
    let mut helper = process(12, &["codex", "app-server", "stdio://"]);
    helper.ppid = 11;
    let mut node = process(11, &["node_repl"]);
    node.exe = "/usr/lib/chatgpt/resources/cua_node/bin/node_repl".into();
    node.ppid = 10;
    let mut r = runtime(vec![
        daemon(10),
        node,
        helper,
        process(30, &["codex", "resume"]),
    ]);
    r.stop(|_| Ok(())).await.expect("owned");
    assert!(r.backend.all.iter().any(|p| p.pid == 30));
}
#[tokio::test]
async fn restart_readiness_requires_an_attributed_desktop_and_its_server() {
    for (name, shape, expected) in [
        ("direct", DesktopLaunch::Direct, Ok(())),
        ("wrapper", DesktopLaunch::Wrapper { start: "101" }, Ok(())),
        (
            "child older than the claimed wrapper",
            DesktopLaunch::Wrapper { start: "103" },
            Err(Error::RestartFailed),
        ),
        ("double fork", DesktopLaunch::Detached, Ok(())),
        (
            "nested service",
            DesktopLaunch::Service(
                "0::/user.slice/aac-launch-fixture.service/payload/helpers.service",
            ),
            Ok(()),
        ),
        (
            "v1 systemd hierarchy",
            DesktopLaunch::Service(
                "0::/
9:name=systemd:/user.slice/aac-launch-fixture.service/payload",
            ),
            Ok(()),
        ),
        (
            "other launch in the same slice",
            DesktopLaunch::Service("0::/user.slice/aac-launch-other.service/payload"),
            Err(Error::RestartFailed),
        ),
        (
            "unattributed",
            DesktopLaunch::Unattributed,
            Err(Error::RestartFailed),
        ),
    ] {
        let mut child = process(21, &["codex", "app-server"]);
        child.ppid = 20;
        let mut r = runtime(vec![desktop(20), child]);
        r.backend.desktop_launch = shape;
        r.stop(|_| Ok(())).await.expect("stop");
        assert_eq!(r.start().await, expected, "{name}");
        assert_eq!(
            r.retired_plan().await.expect("retired").desktops,
            usize::from(expected.is_err()),
            "{name}"
        );
    }
}

#[tokio::test]
async fn surviving_unrelated_desktop_child_never_receives_a_signal() {
    let mut server = process(21, &["codex", "app-server"]);
    server.ppid = 20;
    let mut unrelated = process(22, &["sleep", "100"]);
    unrelated.exe = "/bin/sleep".into();
    unrelated.ppid = 20;
    let mut r = runtime(vec![desktop(20), server, unrelated]);
    r.backend.surviving_child = Some(22);
    // The unrelated child is not this install's process: it is never signalled, and it does not
    // hold the restart open (REVIEW-r15b M2).
    r.stop(|_| Ok(())).await.expect("stop");
    assert_eq!(r.backend.signals, [20]);
    assert!(r.backend.all.iter().any(|p| p.pid == 22));
    r.start().await.expect("start");
    assert!(r.restart_state().await.expect("state").daemon.is_none());
    assert!(r.backend.all.iter().any(Process::desktop));
}

#[tokio::test]
async fn a_same_executable_child_on_another_home_is_never_signalled() {
    // Another instance's Codex child runs the same installed executable under its own home.
    let mut other = process(22, &["codex", "app-server", "--listen", "unix://"]);
    other.ppid = 20;
    other
        .env
        .insert("CODEX_HOME".into(), "/other/.codex".into());
    let mut server = process(21, &["codex", "app-server"]);
    server.ppid = 20;
    let mut r = runtime(vec![desktop(20), server, other]);
    r.backend.surviving_child = Some(22);
    r.stop(|_| Ok(())).await.expect("stop");
    assert!(
        !r.backend.signals.contains(&22),
        "another home's Codex child was signalled: {:?}",
        r.backend.signals
    );
    assert!(r.backend.all.iter().any(|p| p.pid == 22));
    r.start().await.expect("start");
    assert!(r.backend.all.iter().any(Process::desktop));
}

#[test]
fn owned_targets_need_the_update_home_and_the_instance_role() {
    let home = Path::new("/fixture/.codex");
    let root = desktop(20);
    let mut app_server = process(21, &["codex", "app-server"]);
    app_server.ppid = 20;
    let mut helper = desktop(23);
    helper.ppid = 20;
    helper.args = vec!["ChatGPT --type=renderer".into()];
    let mut other_home = process(22, &["codex", "app-server"]);
    other_home.ppid = 20;
    other_home
        .env
        .insert("CODEX_HOME".into(), "/other/.codex".into());
    let mut renderer_other_home = desktop(24);
    renderer_other_home.ppid = 20;
    renderer_other_home.args = vec!["ChatGPT --type=renderer".into()];
    renderer_other_home
        .env
        .insert("CODEX_HOME".into(), "/other/.codex".into());
    let mut sleep = process(25, &["sleep", "100"]);
    sleep.exe = "/bin/sleep".into();
    sleep.ppid = 20;
    let all = vec![
        root.clone(),
        app_server,
        other_home,
        helper,
        renderer_other_home,
        sleep,
    ];
    let pids: Vec<u32> = super::runtime::owned_targets(home, &[root], &all)
        .iter()
        .map(|p| p.pid)
        .collect();
    assert_eq!(pids, [20, 21, 23]);
}
#[tokio::test]
async fn partial_stop_restores_closed_desktop_and_releases_locks() {
    let mut child = process(21, &["codex", "app-server"]);
    child.ppid = 20;
    let mut r = runtime(vec![daemon(10), desktop(20), child]);
    r.backend.fail_signal = Some(10);
    assert_eq!(r.stop(|_| Ok(())).await, Err(Error::RestartFailed));
    assert!(!r.backend.locked);
    assert!(r.backend.all.iter().any(Process::desktop));
}
#[cfg(target_os = "linux")]
#[test]
fn rollout_last_lifecycle_and_large_incomplete_tail() {
    use std::io::Write;
    let mut file = tempfile::tempfile().expect("temp");
    file.write_all(b"{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\"}}\n")
        .expect("write");
    assert_eq!(rollout_lifecycle(&mut file), Ok("busy"));
    file.write_all(b"{\"type\":\"event_msg\",\"payload\":{\"type\":\"turn_aborted\"}}\ntruncated")
        .expect("write");
    assert_eq!(rollout_lifecycle(&mut file), Ok("idle"));
    let mut file = tempfile::tempfile().expect("temp");
    file.write_all(&vec![b'x'; 1024 * 1024 + 1]).expect("tail");
    assert_eq!(rollout_lifecycle(&mut file), Ok("unknown"));
}

#[test]
fn generated_typescript_oracle_matches_all_512_cases() {
    let table: serde_json::Value =
        serde_json::from_str(include_str!("oracle.json")).expect("oracle");
    let cases = table["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), 512);
    for (i, c) in cases.iter().enumerate() {
        let args: Vec<String> = serde_json::from_value(c["args"].clone()).expect("args");
        let switches: BTreeMap<String, String> =
            serde_json::from_value(c["switches"].clone()).expect("switches");
        let env = serde_json::from_value(c["env"].clone()).expect("env");
        let p = Process {
            args: args.clone(),
            exe: "/usr/lib/chatgpt/ChatGPT".into(),
            env,
            ..process(10, &[])
        };
        assert_eq!(chromium_switches(&args), switches, "case {i}");
        assert_eq!(
            p.desktop(),
            c["desktop"].as_bool().expect("desktop"),
            "case {i}"
        );
        assert_eq!(
            p.fingerprint(),
            c["fingerprint"].as_str().expect("fingerprint"),
            "case {i}"
        );
    }
}
