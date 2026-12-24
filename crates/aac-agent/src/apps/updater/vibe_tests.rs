use super::{
    CommandOutput, Context, Platform, Shared, UpdateFailure, attempt, shared,
    tests::{FakeSystem, host},
    updater,
    vibe::{PYPI, PYPI_MAX, PYPI_TIMEOUT},
};
#[cfg(windows)]
use super::{common::Native, tests::context, vibe};
use crate::apps::vibe::PROGRAMS;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::Instant;

const OLD: &str = "3.2.4";
const NEW: &str = "3.2.8";
const UPGRADE: &str = "--color never tool upgrade --python cpython-3.14+gil mistral-vibe";
const PYTHON: &str = "--color never python install cpython-3.14";
const LIST: &str = "--color never tool list";
const LOST: &str = "black v26.1.0\n- black\n";
const POWERSHELL: &str = "powershell.exe";
const FOREIGN: &str = r"C:\Private Tools\foreign.exe";

type Answer = Result<&'static str, UpdateFailure>;
type Break = fn(&mut Rig);

struct Rig {
    root: tempfile::TempDir,
    platform: Platform,
    path: Vec<PathBuf>,
    list: Answer,
    bin_dir: Option<UpdateFailure>,
    tools_dir: Option<UpdateFailure>,
    upgrades: Vec<(Option<UpdateFailure>, &'static str)>,
    upgrade_removes: Option<PathBuf>,
    python: Option<UpdateFailure>,
    versions: HashMap<PathBuf, &'static str>,
    pypi: Result<Vec<u8>, UpdateFailure>,
    running: Result<Vec<PathBuf>, UpdateFailure>,
}

fn program(path: &Path) {
    std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
    std::fs::write(path, path.to_string_lossy().as_bytes()).expect("program");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("mode");
    }
}

fn pypi(version: &str) -> Vec<u8> {
    json!({"info": {"name": "mistral-vibe", "version": version}})
        .to_string()
        .into_bytes()
}

fn no_python() -> UpdateFailure {
    UpdateFailure {
        output: "error: no Python 3.14 interpreter found".into(),
        exit_code: Some(2),
        ..UpdateFailure::failed()
    }
}

fn list(version: &str) -> &'static str {
    match version {
        OLD => "black v26.1.0\n- black\nmistral-vibe v3.2.4\n- vibe\n- vibe-acp\n",
        NEW => "mistral-vibe v3.2.8\n- vibe\n- vibe-acp\n- vibe-app-server\n",
        _ => "mistral-vibe v3.2.6\n- vibe\n- vibe-acp\n",
    }
}

impl Rig {
    fn new(platform: Platform, listed: &str) -> Self {
        let root = tempfile::tempdir().expect("root");
        let mut rig = Self {
            root,
            platform,
            path: Vec::new(),
            list: Ok(list(listed)),
            bin_dir: None,
            tools_dir: None,
            upgrades: Vec::new(),
            upgrade_removes: None,
            python: None,
            versions: HashMap::new(),
            pypi: Ok(pypi(NEW)),
            running: Ok(Vec::new()),
        };
        program(&rig.user_bin("uv"));
        for name in PROGRAMS {
            program(&rig.bin(name));
        }
        for name in ["python", "vibe-acp"] {
            program(&rig.tool(name));
        }
        rig.path = vec![rig.bin("vibe").parent().expect("bin").to_path_buf()];
        rig
    }

    fn without_uv_vibe(platform: Platform) -> Self {
        let mut rig = Self::new(platform, NEW);
        rig.list = Ok("black v26.1.0\n- black\nmistral-vibe-helper v3.2.8\n- helper\n");
        std::fs::remove_dir_all(rig.home().join("uv-bin")).expect("no uv programs");
        std::fs::remove_dir_all(rig.home().join("uv-tools")).expect("no uv tools");
        rig.path = Vec::new();
        rig
    }

    fn home(&self) -> PathBuf {
        self.root.path().join("home")
    }

    fn named(&self, folder: &Path, name: &str) -> PathBuf {
        folder.join(if self.platform == Platform::Windows {
            format!("{name}.exe")
        } else {
            name.to_owned()
        })
    }

    fn bin(&self, name: &str) -> PathBuf {
        self.named(&self.home().join("uv-bin"), name)
    }

    fn tool(&self, name: &str) -> PathBuf {
        let folder = self.home().join("uv-tools/mistral-vibe/Scripts");
        self.named(&folder, name)
    }

    fn user_bin(&self, name: &str) -> PathBuf {
        self.named(&self.home().join(".local/bin"), name)
    }

    fn t3_instance(&self, instance: Value) {
        let folder = self.home().join(".t3/userdata");
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(
            folder.join("settings.json"),
            json!({"providerInstances": {"one": instance}}).to_string(),
        )
        .expect("settings");
    }

    fn shown(&self, path: &Path) -> String {
        shared::display_path(&host(self.root.path(), self.platform), path)
    }

    async fn run(self) -> Ran {
        let uv = self.user_bin("uv");
        let bin = self.home().join("uv-bin");
        let tools = self.home().join("uv-tools");
        let state = Mutex::new((self.list, self.upgrades.into_iter()));
        let (bin_dir, tools_dir) = (self.bin_dir, self.tools_dir);
        let (python, versions) = (self.python, self.versions);
        let (running, removes) = (self.running, self.upgrade_removes);
        let system = FakeSystem::answering(move |spec| {
            let said = |text: String| Ok(CommandOutput { stdout: text });
            let words: Vec<String> = spec.argv[1..]
                .iter()
                .map(|word| word.to_string_lossy().into_owned())
                .collect();
            let words = words.join(" ");
            if spec.argv[0] == POWERSHELL {
                return running.clone().and_then(|programs| {
                    let mut lines = vec![FOREIGN.to_owned()];
                    lines.extend(programs.iter().map(|path| path.to_string_lossy().into()));
                    said(lines.join("\n"))
                });
            }
            if Path::new(&spec.argv[0]) != uv {
                assert_eq!(words, "--version", "{:?}", spec.argv);
                return versions
                    .get(Path::new(&spec.argv[0]))
                    .map(|version| CommandOutput {
                        stdout: format!("vibe {version}\n"),
                    })
                    .ok_or_else(UpdateFailure::failed);
            }
            let mut state = state.lock().expect("state");
            match words.as_str() {
                LIST => state.0.clone().map(|text| CommandOutput {
                    stdout: text.to_owned(),
                }),
                "--color never tool dir --bin" => match &bin_dir {
                    Some(error) => Err(error.clone()),
                    None => said(format!("{}\n", bin.display())),
                },
                "--color never tool dir" => match &tools_dir {
                    Some(error) => Err(error.clone()),
                    None => said(format!("{}\n", tools.display())),
                },
                PYTHON => python.clone().map_or_else(|| said(String::new()), Err),
                UPGRADE => {
                    let (error, listed) = state.1.next().expect("an upgrade the test planned");
                    state.0 = Ok(listed);
                    match &removes {
                        Some(path) if path.is_dir() => std::fs::remove_dir_all(path),
                        Some(path) => std::fs::remove_file(path),
                        None => Ok(()),
                    }
                    .expect("the upgrade removes it");
                    error.map_or_else(|| said(String::new()), Err)
                }
                other => panic!("uv was asked for {other:?}"),
            }
        });
        *system.fetched.lock().expect("fetched") = Some(self.pypi);
        let mut owner = Arc::into_inner(host(self.root.path(), self.platform)).expect("only owner");
        owner.path = self.path;
        let cx = Context::new(
            self.platform,
            Arc::new(owner),
            system.clone(),
            Arc::new(Shared::default()),
            Instant::now() + Duration::from_secs(120),
            self.root.path().join("stage"),
            self.root.path().join("state"),
            || false,
            |_| {},
        );
        let updater = updater("mistral-vibe").expect("Mistral Vibe has an updater");
        let row = attempt(updater, &cx).await.to_value();
        let runs: Vec<String> = system
            .runs
            .lock()
            .expect("runs")
            .iter()
            .map(|argv| {
                let words = argv[1..].iter().map(|word| word.to_string_lossy());
                words.collect::<Vec<_>>().join(" ")
            })
            .collect();
        let scans = system
            .runs
            .lock()
            .expect("runs")
            .iter()
            .filter(|argv| argv[0] == POWERSHELL)
            .count();
        let is_change = |words: &String| words == UPGRADE || words == PYTHON;
        if let Some(last) = runs.iter().rposition(is_change) {
            let lists = runs[last..].iter().filter(|words| *words == LIST).count();
            assert_eq!(lists, 1, "{runs:?}");
        }
        let changes = runs.into_iter().filter(is_change).collect();
        let fetches = system.fetches.lock().expect("fetches").clone();
        assert!(fetches.len() <= 1, "{fetches:?}");
        assert!(!row.to_string().contains("foreign.exe"), "{row}");
        Ran {
            row,
            changes,
            fetches,
            scans,
        }
    }
}

struct Ran {
    row: Value,
    changes: Vec<String>,
    fetches: Vec<(String, u64, u64)>,
    scans: usize,
}

impl Ran {
    fn is(&self, status: &str, code: &str, before: Option<&str>, after: Option<&str>) {
        assert_eq!(
            (
                self.row["status"].as_str(),
                self.row["messageCode"].as_str(),
                self.row["previousVersion"].as_str(),
                self.row["version"].as_str(),
            ),
            (Some(status), Some(code), before, after),
            "{}",
            self.row
        );
    }

    fn untouched(&self) {
        assert!(self.changes.is_empty(), "{:?}", self.changes);
        assert_eq!(self.row["updateAttempted"], false, "{}", self.row);
    }
}

#[tokio::test]
async fn an_older_vibe_updates_through_uv_and_the_newest_one_is_left_alone() {
    for platform in [Platform::Ubuntu, Platform::Mac, Platform::Windows] {
        let mut rig = Rig::new(platform, OLD);
        rig.upgrades = vec![(None, list(NEW))];
        let ran = rig.run().await;
        ran.is("updated", "vibe_updated", Some(OLD), Some(NEW));
        assert_eq!(ran.changes, [UPGRADE]);
        assert_eq!(
            ran.fetches,
            [(PYPI.to_owned(), PYPI_MAX, PYPI_TIMEOUT.as_secs())]
        );
        assert_eq!(ran.row["manager"], "uv");
        assert_eq!(ran.row["updateAttempted"], true);
        assert_eq!(ran.row["diagnostics"]["tool"], "uv");

        let ran = Rig::new(platform, NEW).run().await;
        ran.is("current", "current", Some(NEW), Some(NEW));
        ran.untouched();
        assert_eq!(
            ran.fetches,
            [(PYPI.to_owned(), PYPI_MAX, PYPI_TIMEOUT.as_secs())]
        );
    }
}

#[tokio::test]
async fn a_uv_that_exits_well_without_changing_the_version_is_not_an_update() {
    for (after, code, version) in [
        (list(OLD), "update_failed", Some(OLD)),
        (list("3.2.6"), "update_failed", Some("3.2.6")),
        (
            "mistral-vibe v3.1.9\n- vibe\n",
            "version_went_down",
            Some("3.1.9"),
        ),
        ("mistral-vibe vbanana\n- vibe\n", "version_unknown", None),
        ("black v26.1.0\n- black\n", "vibe_broken", None),
    ] {
        let mut rig = Rig::new(Platform::Ubuntu, OLD);
        rig.upgrades = vec![(None, after)];
        let ran = rig.run().await;
        ran.is("failed", code, Some(OLD), version);
        assert_eq!(ran.row["updateAttempted"], true);
    }
}

#[tokio::test]
async fn a_listed_version_without_its_program_is_not_named() {
    for (error, code) in [
        (None, "version_unknown"),
        (Some(UpdateFailure::new("timeout")), "timeout"),
    ] {
        let mut rig = Rig::new(Platform::Ubuntu, OLD);
        rig.upgrades = vec![(error, list(NEW))];
        rig.upgrade_removes = Some(rig.bin("vibe-acp"));
        let ran = rig.run().await;
        ran.is("failed", code, Some(OLD), None);
    }
}

#[tokio::test]
async fn without_an_answer_from_pypi_the_row_says_so_and_names_no_newest_version() {
    for answer in [
        Err(UpdateFailure::failed()),
        Err(UpdateFailure::new("timeout")),
        Ok(b"<html>".to_vec()),
        Ok(pypi("latest")),
        Ok(b"{\"info\":{}}".to_vec()),
    ] {
        let mut rig = Rig::new(Platform::Ubuntu, OLD);
        rig.pypi = answer.clone();
        rig.upgrades = vec![(None, list(OLD))];
        let ran = rig.run().await;
        ran.is("unknown", "vibe_newest_unknown", Some(OLD), Some(OLD));
        assert_eq!(ran.changes, [UPGRADE]);

        let mut rig = Rig::new(Platform::Ubuntu, OLD);
        rig.pypi = answer;
        rig.upgrades = vec![(None, list(NEW))];
        let ran = rig.run().await;
        ran.is("updated", "vibe_updated", Some(OLD), Some(NEW));
        assert_eq!(ran.row["diagnostics"]["notes"], json!(["pypi_unavailable"]));
    }
}

#[tokio::test]
async fn a_failed_upgrade_is_tried_once_more_after_installing_python() {
    let mut rig = Rig::new(Platform::Ubuntu, OLD);
    rig.upgrades = vec![(Some(no_python()), list(OLD)), (None, list(NEW))];
    let ran = rig.run().await;
    ran.is("updated", "vibe_updated", Some(OLD), Some(NEW));
    assert_eq!(ran.changes, [UPGRADE, PYTHON, UPGRADE]);

    let mut rig = Rig::new(Platform::Ubuntu, OLD);
    rig.upgrades = vec![
        (Some(no_python()), list(OLD)),
        (Some(no_python()), list(OLD)),
    ];
    let ran = rig.run().await;
    ran.is("failed", "update_failed", Some(OLD), Some(OLD));
    assert_eq!(ran.changes, [UPGRADE, PYTHON, UPGRADE]);
    assert_eq!(
        ran.row["diagnostics"]["output"],
        "error: no Python 3.14 interpreter found"
    );

    let mut rig = Rig::new(Platform::Ubuntu, OLD);
    rig.upgrades = vec![(Some(no_python()), list(OLD))];
    rig.python = Some(UpdateFailure {
        output: "error: offline".into(),
        ..UpdateFailure::failed()
    });
    let ran = rig.run().await;
    ran.is("failed", "update_failed", Some(OLD), Some(OLD));
    assert_eq!(ran.changes, [UPGRADE, PYTHON]);
    assert_eq!(
        ran.row["diagnostics"]["output"],
        "error: no Python 3.14 interpreter found"
    );
}

#[tokio::test]
async fn a_step_that_runs_out_of_time_ends_the_update_there() {
    let late = || UpdateFailure::new("timeout");
    let mut rig = Rig::new(Platform::Ubuntu, OLD);
    rig.upgrades = vec![(Some(late()), list(OLD))];
    let ran = rig.run().await;
    ran.is("failed", "timeout", Some(OLD), Some(OLD));
    assert_eq!(ran.changes, [UPGRADE]);

    let mut rig = Rig::new(Platform::Ubuntu, OLD);
    rig.upgrades = vec![(Some(no_python()), list(OLD))];
    rig.python = Some(late());
    let ran = rig.run().await;
    ran.is("failed", "timeout", Some(OLD), Some(OLD));
    assert_eq!(ran.changes, [UPGRADE, PYTHON]);

    let mut rig = Rig::new(Platform::Ubuntu, OLD);
    rig.list = Err(late());
    let ran = rig.run().await;
    ran.is("unknown", "check_timeout", None, None);
    ran.untouched();

    let mut rig = Rig::new(Platform::Ubuntu, OLD);
    rig.bin_dir = Some(late());
    let ran = rig.run().await;
    ran.is("unknown", "check_timeout", None, None);
    ran.untouched();
}

#[tokio::test]
async fn an_install_uv_cannot_describe_stays_unknown() {
    let cases: [(&str, Break); 4] = [
        ("uv_tool_list_failed", |rig| {
            rig.list = Err(UpdateFailure::failed());
        }),
        ("version_unparsed", |rig| {
            rig.list = Ok("mistral-vibe vbanana\n- vibe\n");
        }),
        ("uv_tool_dir_failed", |rig| {
            rig.bin_dir = Some(UpdateFailure::failed());
        }),
        ("vibe_acp_missing", |rig| {
            std::fs::remove_file(rig.bin("vibe-acp")).expect("no vibe-acp");
        }),
    ];
    for (reason, broken) in cases {
        let mut rig = Rig::new(Platform::Ubuntu, OLD);
        broken(&mut rig);
        let ran = rig.run().await;
        ran.is("unknown", "readiness_unknown", None, None);
        assert_eq!(ran.row["diagnostics"]["reason"], reason);
        ran.untouched();
    }
}

#[tokio::test]
async fn a_computer_without_vibe_gets_nothing_installed() {
    let ran = Rig::without_uv_vibe(Platform::Ubuntu).run().await;
    ran.is("not_installed", "not_installed", None, None);
    ran.untouched();

    let rig = Rig::without_uv_vibe(Platform::Ubuntu);
    std::fs::remove_file(rig.user_bin("uv")).expect("no uv");
    let ran = rig.run().await;
    ran.is("not_installed", "not_installed", None, None);
    ran.untouched();

    for with_uv in [true, false] {
        let mut rig = Rig::without_uv_vibe(Platform::Ubuntu);
        if !with_uv {
            std::fs::remove_file(rig.user_bin("uv")).expect("no uv");
        }
        let registry = rig.home().join(".t3/tools/mistral-vibe/3.2.1");
        program(&registry.join("vibe-acp"));
        rig.path = vec![registry];
        let ran = rig.run().await;
        ran.is("not_installed", "not_installed", None, None);
        ran.untouched();
    }
}

#[tokio::test]
async fn a_vibe_from_another_installer_is_named_and_left_alone() {
    for with_uv in [true, false] {
        for place in ["home/.local/bin", "system/opt/homebrew/bin"] {
            let mut rig = Rig::without_uv_vibe(Platform::Ubuntu);
            if !with_uv {
                std::fs::remove_file(rig.user_bin("uv")).expect("no uv");
            }
            let copy = rig.root.path().join(place).join("vibe");
            program(&copy);
            rig.path = vec![copy.parent().expect("folder").to_path_buf()];
            let shown = rig.shown(&copy);
            let ran = rig.run().await;
            ran.is("failed", "unsupported", None, None);
            assert_eq!(ran.row["diagnostics"]["owner"]["executable"], shown);
            ran.untouched();
        }
    }
}

#[tokio::test]
async fn an_older_vibe_ahead_on_path_needs_action() {
    for (version, first, status, code) in [
        (Some("3.2.0"), true, "action_required", "older_copy_first"),
        (None, true, "unknown", "readiness_unknown"),
        (Some(NEW), true, "current", "current"),
        (Some("3.2.0"), false, "current", "current"),
    ] {
        let mut rig = Rig::new(Platform::Ubuntu, NEW);
        let copy = rig.home().join("pip").join("vibe");
        program(&copy);
        rig.versions
            .extend(version.map(|version| (copy.clone(), version)));
        let folder = copy.parent().expect("folder").to_path_buf();
        rig.path.insert(if first { 0 } else { 1 }, folder);
        let shown = rig.shown(&copy);
        let ran = rig.run().await;
        ran.is(status, code, Some(NEW), Some(NEW));
        ran.untouched();
        assert_eq!(
            ran.row["strays"],
            json!([{"location": "other", "version": version, "shadows": first}])
        );
        let owner = &ran.row["diagnostics"]["owner"];
        assert_eq!(owner["firstOnPath"].as_str(), first.then_some(&*shown));
    }
}

#[tokio::test]
async fn a_program_from_the_files_uv_replaces_blocks_only_windows() {
    type Running = fn(&Rig) -> PathBuf;
    let programs: [Running; 6] = [
        |rig| rig.bin("vibe"),
        |rig| rig.bin("vibe-acp"),
        |rig| rig.bin("vibe-app-server"),
        |rig| rig.tool("python"),
        |rig| rig.tool("vibe-acp"),
        |rig| {
            let helper = rig.tool("python").with_file_name("helper.dat");
            program(&helper);
            helper
        },
    ];
    for running in programs {
        let mut rig = Rig::new(Platform::Windows, OLD);
        rig.running = Ok(vec![running(&rig)]);
        let ran = rig.run().await;
        assert_eq!(ran.scans, 1);
        ran.is("action_required", "in_use", Some(OLD), Some(OLD));
        assert_eq!(ran.row["diagnostics"]["cause"], "in_use");
        ran.untouched();

        let mut rig = Rig::new(Platform::Ubuntu, OLD);
        rig.running = Ok(vec![running(&rig)]);
        rig.upgrades = vec![(None, list(NEW))];
        let ran = rig.run().await;
        ran.is("updated", "vibe_updated", Some(OLD), Some(NEW));
        assert_eq!(ran.scans, 0);
    }

    let mut rig = Rig::new(Platform::Windows, OLD);
    rig.running = Ok(vec![
        rig.bin("claude"),
        rig.bin("uv"),
        rig.home().join("uv-tools/black/Scripts/python.exe"),
        rig.home()
            .join("uv-tools/mistral-vibe-notes/Scripts/python.exe"),
        rig.named(&rig.home().join(".t3/tools/mistral-vibe/3.2.1"), "vibe-acp"),
    ]);
    rig.upgrades = vec![(None, list(NEW))];
    let ran = rig.run().await;
    ran.is("updated", "vibe_updated", Some(OLD), Some(NEW));

    let mut rig = Rig::new(Platform::Windows, NEW);
    rig.running = Ok(vec![rig.bin("vibe-acp")]);
    let ran = rig.run().await;
    ran.is("current", "current", Some(NEW), Some(NEW));
    ran.untouched();

    let unseen: [Break; 2] = [
        |rig| rig.running = Err(UpdateFailure::failed()),
        |rig| rig.tools_dir = Some(UpdateFailure::failed()),
    ];
    for hide in unseen {
        let mut rig = Rig::new(Platform::Windows, OLD);
        hide(&mut rig);
        let ran = rig.run().await;
        ran.is("unknown", "readiness_unknown", Some(OLD), Some(OLD));
        ran.untouched();
    }
}

#[tokio::test]
async fn a_vibe_uv_lost_is_called_broken_in_that_run_and_the_next() {
    let stuck = || UpdateFailure {
        output: "error: failed to remove file: access is denied".into(),
        exit_code: Some(2),
        ..UpdateFailure::failed()
    };
    for platform in [Platform::Windows, Platform::Ubuntu] {
        let mut rig = Rig::new(platform, OLD);
        rig.upgrades = vec![(Some(stuck()), LOST), (Some(stuck()), LOST)];
        let ran = rig.run().await;
        ran.is("failed", "vibe_broken", Some(OLD), None);
        assert_eq!(ran.row["diagnostics"]["cause"], "installer_failed");
        assert_eq!(
            ran.row["diagnostics"]["output"],
            "error: failed to remove file: access is denied"
        );

        let mut rig = Rig::new(platform, OLD);
        rig.list = Ok(LOST);
        rig.path = vec![rig.bin("vibe").parent().expect("bin").to_path_buf()];
        let shown = rig.shown(&rig.home().join("uv-tools").join("mistral-vibe"));
        let ran = rig.run().await;
        ran.is("failed", "vibe_broken", None, None);
        assert_eq!(ran.row["diagnostics"]["owner"]["executable"], shown);
        ran.untouched();

        let mut rig = Rig::new(platform, OLD);
        rig.upgrades = vec![(Some(stuck()), list(OLD)), (Some(stuck()), list(OLD))];
        let ran = rig.run().await;
        ran.is("failed", "update_failed", Some(OLD), Some(OLD));

        let mut rig = Rig::new(platform, OLD);
        rig.list = Ok(LOST);
        std::fs::remove_dir_all(rig.home().join("uv-tools")).expect("no uv tools");
        let ran = rig.run().await;
        ran.is("failed", "unsupported", None, None);
        ran.untouched();
    }
}

#[tokio::test]
async fn a_copy_uv_cannot_place_is_not_called_one_from_elsewhere() {
    let hidden: [(Break, bool, &str, &str); 5] = [
        (|_| (), true, "failed", "vibe_broken"),
        (
            |rig| rig.bin_dir = Some(UpdateFailure::failed()),
            true,
            "unknown",
            "readiness_unknown",
        ),
        (
            |rig| rig.bin_dir = Some(UpdateFailure::failed()),
            false,
            "failed",
            "vibe_broken",
        ),
        (
            |rig| rig.tools_dir = Some(UpdateFailure::failed()),
            true,
            "unknown",
            "readiness_unknown",
        ),
        (
            |rig| {
                rig.tools_dir = Some(UpdateFailure::failed());
                std::fs::remove_dir_all(rig.home().join("uv-bin")).expect("no launchers");
            },
            false,
            "not_installed",
            "not_installed",
        ),
    ];
    for platform in [Platform::Windows, Platform::Ubuntu] {
        for (hide, starts, status, code) in &hidden {
            let mut rig = Rig::new(platform, OLD);
            rig.list = Ok(LOST);
            if *starts {
                rig.versions.insert(rig.bin("vibe"), OLD);
            }
            hide(&mut rig);
            let ran = rig.run().await;
            ran.is(status, code, None, None);
            if *status == "unknown" {
                assert_eq!(ran.row["diagnostics"]["reason"], "uv_tool_dir_failed");
                assert_eq!(ran.row["diagnostics"]["owner"]["manager"], "uv");
            }
            ran.untouched();
        }
    }
}

#[tokio::test]
async fn a_working_vibe_outside_uvs_folders_is_not_called_broken() {
    for platform in [Platform::Windows, Platform::Ubuntu] {
        for (works, code) in [(true, "unsupported"), (false, "vibe_broken")] {
            let mut rig = Rig::new(platform, OLD);
            rig.list = Ok(LOST);
            let copy = rig.named(&rig.root.path().join("system").join("brew"), "vibe");
            program(&copy);
            rig.path.push(copy.parent().expect("folder").to_path_buf());
            if works {
                rig.versions.insert(copy.clone(), OLD);
            }
            let named = if works {
                rig.shown(&copy)
            } else {
                rig.shown(&rig.home().join("uv-tools").join("mistral-vibe"))
            };
            let ran = rig.run().await;
            ran.is("failed", code, None, None);
            assert_eq!(ran.row["diagnostics"]["owner"]["executable"], named);
            ran.untouched();
        }

        for (left, code) in [(&["uv-bin"][..], "not_installed"), (&[][..], "failed")] {
            let mut rig = Rig::new(platform, OLD);
            rig.list = Ok(LOST);
            let tool = rig.home().join("uv-tools").join("mistral-vibe");
            std::fs::remove_dir_all(&tool).expect("no files");
            std::fs::create_dir_all(&tool).expect("an empty folder");
            for folder in left {
                std::fs::remove_dir_all(rig.home().join(folder)).expect("no launchers");
            }
            let ran = rig.run().await;
            let message = if left.is_empty() { "unsupported" } else { code };
            ran.is(code, message, None, None);
            ran.untouched();
        }

        let mut rig = Rig::new(platform, OLD);
        rig.upgrades = vec![(None, LOST)];
        rig.upgrade_removes = Some(rig.home().join("uv-tools").join("mistral-vibe"));
        let ran = rig.run().await;
        ran.is("failed", "version_unknown", Some(OLD), None);
    }
}

#[tokio::test]
async fn another_vibe_t3_runs_is_said_in_the_details_only() {
    let own = "own vibe-acp";
    let other = "other vibe-acp";
    for (instance, said) in [
        (json!({"config": {"agentId": "mistral-vibe"}}), "registry"),
        (
            json!({"config": {"source": "registry", "agentId": "mistral-vibe", "commandPath": other}}),
            other,
        ),
        (
            json!({"config": {"source": "local", "commandPath": other}}),
            other,
        ),
        (
            json!({"config": {"source": "registry", "agentId": "mistral-vibe", "commandPath": own}}),
            "",
        ),
        (
            json!({"config": {"source": "local", "commandPath": own}}),
            "",
        ),
        (
            json!({"config": {"source": "local", "commandPath": "vibe-acp"}}),
            "",
        ),
        (
            json!({"enabled": false, "config": {"agentId": "mistral-vibe"}}),
            "",
        ),
        (
            json!({"displayName": "Mistral Vibe notes", "config": {"agentId": "devin"}}),
            "",
        ),
    ] {
        let rig = Rig::new(Platform::Ubuntu, NEW);
        let copy = rig.home().join("elsewhere").join("vibe-acp");
        program(&copy);
        let mut instance = instance.clone();
        let command = instance["config"]["commandPath"]
            .as_str()
            .map(str::to_owned);
        if let Some(path) = match command.as_deref() {
            Some(word) if word == own => Some(rig.bin("vibe-acp")),
            Some(word) if word == other => Some(copy.clone()),
            _ => None,
        } {
            instance["config"]["commandPath"] = json!(path);
        }
        rig.t3_instance(instance.clone());
        let expected = match said {
            "" => None,
            "registry" => {
                Some(rig.shown(&rig.home().join(".t3").join("tools").join("mistral-vibe")))
            }
            _ => Some(rig.shown(&copy)),
        };
        let ran = rig.run().await;
        ran.is("current", "current", Some(NEW), Some(NEW));
        assert_eq!(
            ran.row["diagnostics"]["owner"]["t3Executable"].as_str(),
            expected.as_deref(),
            "{instance}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn unix_symlink_a_program_started_through_a_link_runs_from_uvs_files() {
    for (name, status, code, after) in [
        ("mistral-vibe", "action_required", "in_use", OLD),
        ("black", "updated", "vibe_updated", NEW),
    ] {
        let mut rig = Rig::new(Platform::Windows, OLD);
        let tool = rig.home().join("uv-tools").join(name);
        program(&tool.join("Scripts").join("python.exe"));
        let link = rig.home().join("short~1");
        std::os::unix::fs::symlink(&tool, &link).expect("link");
        rig.running = Ok(vec![link.join("Scripts").join("python.exe")]);
        rig.upgrades = vec![(None, list(NEW))];
        let ran = rig.run().await;
        ran.is(status, code, Some(OLD), Some(after));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn unix_symlink_a_link_to_uvs_vibe_is_uvs_own_copy() {
    let mut rig = Rig::new(Platform::Ubuntu, NEW);
    let links = rig.home().join("links");
    std::fs::create_dir_all(&links).expect("folder");
    for name in PROGRAMS {
        std::os::unix::fs::symlink(rig.bin(name), links.join(name)).expect("link");
    }
    rig.path.insert(0, links.clone());
    rig.t3_instance(json!({"config": {"source": "local", "commandPath": links.join("vibe-acp")}}));
    let ran = rig.run().await;
    ran.is("current", "current", Some(NEW), Some(NEW));
    assert!(ran.row["strays"].is_null(), "{}", ran.row);
    let owner = &ran.row["diagnostics"]["owner"];
    assert!(owner["t3Executable"].is_null(), "{owner}");
    assert!(owner["firstOnPath"].is_null(), "{owner}");

    let mut rig = Rig::new(Platform::Ubuntu, NEW);
    rig.list = Ok(LOST);
    let link = rig.home().join("links").join("vibe");
    std::fs::create_dir_all(rig.home().join("links")).expect("folder");
    std::os::unix::fs::symlink(rig.bin("vibe"), &link).expect("link");
    rig.path = vec![rig.home().join("links")];
    rig.versions.insert(link, NEW);
    let ran = rig.run().await;
    ran.is("failed", "vibe_broken", None, None);
}

#[cfg(windows)]
#[tokio::test]
async fn a_real_windows_program_is_found_however_it_was_started() {
    use std::process::Stdio;
    const ARGUMENT: &str = "/+7";
    let root = tempfile::tempdir().expect("root");
    let system = PathBuf::from(std::env::var_os("SystemRoot").expect("system root"));
    let waits_for_input = system.join("System32").join("sort.exe");
    let bin = root.path().join("o'bin [1]");
    let tools = root.path().join("tools");
    let vibe_tool = tools.join("mistral-vibe");
    for folder in [
        bin.clone(),
        vibe_tool.join("Scripts"),
        vibe_tool.join("Lib"),
        tools.join("mistral-vibe-notes"),
        tools.join("black").join("Scripts"),
    ] {
        std::fs::create_dir_all(folder).expect("folder");
    }
    let linked = root.path().join("linked");
    let made = std::process::Command::new(system.join("System32").join("cmd.exe"))
        .args(["/c", "mklink", "/J"])
        .args([&linked, &vibe_tool])
        .stdout(Stdio::null())
        .status()
        .expect("make a junction");
    assert!(made.success());
    let mut children = Vec::new();
    for (path, through, held) in [
        (bin.join("vibe-acp.exe"), None, true),
        (vibe_tool.join("Scripts").join("python.exe"), None, true),
        (
            vibe_tool.join("Lib").join("renamed.exe"),
            Some(linked.join("Lib").join("renamed.exe")),
            true,
        ),
        (bin.join("vibe-notes.exe"), None, false),
        (
            tools.join("mistral-vibe-notes").join("python.exe"),
            None,
            false,
        ),
        (
            tools.join("black").join("Scripts").join("python.exe"),
            None,
            false,
        ),
    ] {
        std::fs::copy(&waits_for_input, &path).expect("program");
        let long = vibe::spellings(&path)[1].clone();
        for started in [path, long].into_iter().chain(through) {
            let child = tokio::process::Command::new(&started)
                .arg(ARGUMENT)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .expect("start the program");
            children.push((started, child, held));
        }
    }
    let places: Vec<PathBuf> = [bin.join("vibe-acp.exe"), vibe_tool]
        .iter()
        .map(|place| PathBuf::from(place.to_string_lossy().replace('\\', "/")))
        .flat_map(|place| vibe::spellings(&place))
        .collect();
    let cx = context(root.path(), Platform::Windows, Arc::new(Native), false);
    let running = vibe::running_programs(&cx).await.expect("scan");
    assert!(vibe::runs_from(&running, &places));
    for (started, child, held) in &mut children {
        assert!(
            child.try_wait().expect("state").is_none(),
            "{started:?} ended"
        );
        let found: Vec<PathBuf> = running
            .iter()
            .filter(|program| {
                let same = |path: &Path| path.as_os_str().eq_ignore_ascii_case(&*started);
                same(program) || vibe::spellings(program)[1] == vibe::spellings(started)[1]
            })
            .cloned()
            .collect();
        assert!(!found.is_empty(), "{started:?} is not in {running:?}");
        for program in found {
            assert_eq!(
                vibe::runs_from(std::slice::from_ref(&program), &places),
                *held,
                "{program:?}"
            );
        }
    }
    let told = format!(
        "{running:?} {}",
        cx.record(|record| record.export(&json!({})))
    );
    assert!(!told.contains(ARGUMENT), "{told}");
    for (_, child, _) in &mut children {
        child.kill().await.expect("stop the program");
    }
    let stopped = vibe::running_programs(&cx).await.expect("scan");
    assert!(!vibe::runs_from(&stopped, &places));
}
