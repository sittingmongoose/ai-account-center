use super::{
    CommandOutput, Context, Platform, Process, ProcessTable, Shared, UpdateFailure, attempt,
    shared,
    tests::{FakeSystem, host},
    updater,
    vibe::{PYPI, PYPI_MAX, PYPI_TIMEOUT},
};
#[cfg(windows)]
use super::{processes, vibe};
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
        let system = FakeSystem::answering(move |spec| {
            let said = |text: String| Ok(CommandOutput { stdout: text });
            let words: Vec<String> = spec.argv[1..]
                .iter()
                .map(|word| word.to_string_lossy().into_owned())
                .collect();
            let words = words.join(" ");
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
                "--color never tool list" => state.0.clone().map(|text| CommandOutput {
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
                    error.map_or_else(|| said(String::new()), Err)
                }
                other => panic!("uv was asked for {other:?}"),
            }
        });
        *system.fetched.lock().expect("fetched") = Some(self.pypi);
        *system.process_table.lock().expect("processes") = self.running.map(|programs| {
            ProcessTable::new(
                (1..)
                    .zip(programs)
                    .map(|(pid, exe)| Process {
                        pid,
                        exe: exe.to_string_lossy().into_owned(),
                        ..Default::default()
                    })
                    .collect(),
            )
        });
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
        let changes = system
            .runs
            .lock()
            .expect("runs")
            .iter()
            .map(|argv| {
                argv[1..]
                    .iter()
                    .map(|word| word.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .filter(|words| words == UPGRADE || words == PYTHON)
            .collect();
        let fetches = system.fetches.lock().expect("fetches").clone();
        let places = system.places.lock().expect("places").clone();
        Ran {
            row,
            changes,
            fetches,
            places,
        }
    }
}

struct Ran {
    row: Value,
    changes: Vec<String>,
    fetches: Vec<(String, u64, u64)>,
    places: Vec<PathBuf>,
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
        let replaced: Vec<PathBuf> = PROGRAMS
            .map(|name| rig.bin(name))
            .into_iter()
            .chain([rig.home().join("uv-tools").join("mistral-vibe")])
            .collect();
        let ran = rig.run().await;
        for place in &replaced {
            assert!(ran.places.contains(place), "{place:?} {:?}", ran.places);
        }
        ran.is("action_required", "in_use", Some(OLD), Some(OLD));
        assert_eq!(ran.row["diagnostics"]["cause"], "in_use");
        ran.untouched();

        let mut rig = Rig::new(Platform::Ubuntu, OLD);
        rig.running = Ok(vec![running(&rig)]);
        rig.upgrades = vec![(None, list(NEW))];
        let ran = rig.run().await;
        ran.is("updated", "vibe_updated", Some(OLD), Some(NEW));
        assert!(ran.places.is_empty(), "{:?}", ran.places);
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
    const LOST: &str = "black v26.1.0\n- black\n";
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

        for no_tools_folder in [None, Some(UpdateFailure::failed())] {
            let mut rig = Rig::new(platform, OLD);
            rig.list = Ok(LOST);
            if no_tools_folder.is_none() {
                std::fs::remove_dir_all(rig.home().join("uv-tools")).expect("no uv tools");
            }
            rig.tools_dir = no_tools_folder;
            let ran = rig.run().await;
            ran.is("failed", "unsupported", None, None);
            ran.untouched();
        }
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
async fn a_link_to_uvs_vibe_is_uvs_own_copy() {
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
}

#[cfg(windows)]
#[tokio::test]
async fn the_windows_scan_returns_programs_from_the_places_it_is_given() {
    use std::process::Stdio;
    let root = tempfile::tempdir().expect("root");
    let system = PathBuf::from(std::env::var_os("SystemRoot").expect("system root"));
    let waits_for_input = system.join("System32").join("sort.exe");
    let bin = root.path().join("o'bin");
    let tools = root.path().join("tools");
    let programs = [bin.join("vibe-acp.exe"), tools.join("mistral-vibe")];
    for folder in [&bin, &programs[1]] {
        std::fs::create_dir_all(folder).expect("folder");
    }
    program(&programs[0]);
    let places: Vec<PathBuf> = programs
        .iter()
        .flat_map(|place| vibe::spellings(place))
        .collect();
    let mut children = Vec::new();
    for (folder, name, held) in [
        (bin.clone(), "vibe-acp.exe", true),
        (
            tools.join("mistral-vibe").join("Scripts"),
            "python.exe",
            true,
        ),
        (tools.join("mistral-vibe").join("Lib"), "renamed.exe", true),
        (bin, "vibe-notes.exe", false),
        (tools.join("mistral-vibe-notes"), "python.exe", false),
        (tools.join("black").join("Scripts"), "python.exe", false),
    ] {
        std::fs::create_dir_all(&folder).expect("folder");
        let program = folder.join(name);
        std::fs::copy(&waits_for_input, &program).expect("program");
        let child = tokio::process::Command::new(&program)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("start the program");
        children.push((program, child, held));
    }
    let scan = |places: Vec<PathBuf>| async move {
        processes::native_scan(Platform::Windows, &places)
            .await
            .expect("scan")
    };
    let told = scan(places.clone()).await;
    let untold = scan(Vec::new()).await;
    for (program, child, held) in &mut children {
        assert!(
            child.try_wait().expect("state").is_none(),
            "{program:?} ended"
        );
        let pid = child.id().expect("pid");
        let alone = |table: &ProcessTable| {
            let items = table.items.iter().filter(|item| item.pid == pid);
            ProcessTable::new(items.cloned().collect())
        };
        assert_eq!(
            vibe::runs_from(&alone(&told), &places),
            *held,
            "{program:?}"
        );
        assert!(alone(&untold).items.is_empty(), "{program:?}");
        child.kill().await.expect("stop the program");
    }
    let stopped = scan(places.clone()).await;
    assert!(!vibe::runs_from(&stopped, &places));
}
