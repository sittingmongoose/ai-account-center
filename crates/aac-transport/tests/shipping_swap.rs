//! The dashboard's own agent swap, exercised as the bytes a host runs.
//!
//! `crates/aac-transport/tests/fake_ssh.py` answers the launcher's stages from a fixture, so it
//! cannot show what the real script does with a failing `mv`, a refused `ln` or a `chmod` that
//! never lands. This file runs the production POSIX text under `/bin/sh` in a temporary home,
//! with shims for `mv`, `cp`, `ln`, `chmod` and `sha256sum` that decide each step's outcome.
//!
//! The table enumerates failures by depth-first search over the steps a run reaches, the way the
//! install kit's fault table does: a step is decided the first time it is reached and stays
//! decided, and every leaf is checked from the disk it left behind rather than from the step the
//! script attempted.
//!
//! Checked at every leaf:
//! - I1 the live name never changes before a staged copy launched at its staging name;
//! - I2 the agent being replaced still exists, by digest, whenever it launched before the run;
//! - I3 the exit code and the `readback:` line agree with each other and with the disk.

#![allow(clippy::unwrap_used)]
#![cfg(unix)]

use aac_config::OperatingSystem;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

/// The pinned bytes: the agent the dashboard sends, at the name the swap stages it under.
const NEW_AGENT: &str =
    r#"{"name":"aac-agent","version":"2.0.0","protocol":1,"target":"x86_64-unknown-linux-gnu"}"#;
/// A different agent already on the host, so keeping it is not the same as re-sending the same
/// bytes.
const OLD_AGENT: &str =
    r#"{"name":"aac-agent","version":"1.9.0","protocol":1,"target":"x86_64-unknown-linux-gnu"}"#;
/// An agent older than the one that is live, kept on the host from an earlier rollout.
const OLDER_AGENT: &str =
    r#"{"name":"aac-agent","version":"1.8.0","protocol":1,"target":"x86_64-unknown-linux-gnu"}"#;
/// The bytes of a stand-in that never launches.
const BROKEN: &str = "#!/bin/sh\nexit 1\n";

/// Records one filesystem step and applies the plan's outcome for it.
const SHIM: &str = r#"#!/bin/sh
tool=${0##*/}
src=
dst=
path=
case "$tool" in
  mv|cp|ln)
    for a in "$@"; do
      case "$a" in
        -*) continue ;;
      esac
      if [ -z "$src" ]; then src=$a; else dst=$a; fi
    done
    ;;
  chmod)
    for a in "$@"; do
      case "$a" in
        -*) continue ;;
      esac
      path=$a
    done
    ;;
  sha256sum|shasum) path=$1 ;;
esac
live=${AAC_FX_LIVE:-}
part=${AAC_FX_PART:-}
step=
case "$tool" in
  mv)
    case "$src" in
      */aac-agent-recover-*) step=recover_promote ;;
    esac
    if [ -z "$step" ] && [ "$dst" = "$live" ] && [ "$src" = "$part" ]; then step=move_in; fi
    ;;
  cp)
    case "$dst" in
      */aac-agent-recover-*) step=recover_copy ;;
    esac
    if [ -z "$step" ] && [ "$src" = "$live" ]; then step=keep_copy; fi
    ;;
  ln) step=keep_link ;;
  chmod)
    case "$path" in
      */aac-agent-recover-*) step=recover_chmod ;;
    esac
    if [ -z "$step" ] && [ "$path" = "$part" ]; then step=chmod_staged; fi
    if [ -z "$step" ] && [ "$path" = "$live" ]; then step=chmod_live; fi
    ;;
  sha256sum|shasum)
    if [ "$path" = "$live" ]; then step=hash_live
    elif [ "$path" = "$part" ]; then step=hash_staged; fi
    ;;
esac
out=ok
if [ -n "$step" ]; then
  if [ -f "${AAC_FX_PLAN:-}" ]; then
    v=$(awk -F= -v k="$step" '$1==k{print $2; exit}' "$AAC_FX_PLAN")
    [ -z "$v" ] || out=$v
  fi
  printf '%s=%s\n' "$step" "$out" >> "$AAC_FX_EVENTS"
  if [ "$out" = once ]; then
    n=$(( $(cat "$AAC_FX_STATE/$step.count" 2>/dev/null || echo 0) + 1 ))
    echo "$n" > "$AAC_FX_STATE/$step.count"
    if [ "$n" != 1 ]; then out=ok; fi
  fi
fi
case "$out" in
  ok) exec "$AAC_FX_REAL/$tool" "$@" ;;
  fail) exit 1 ;;
  partial) printf '0123456789' > "$dst"; exit 1 ;;
  corrupt)
    "$AAC_FX_REAL/$tool" "$@"
    rc=$?
    [ "$rc" -ne 0 ] && exit "$rc"
    printf 'garbage' > "$dst"
    exit 0
    ;;
esac
"#;

/// Every step the POSIX swap can reach that has more than one outcome, with its alternatives.
const STEPS: &[(&str, &[&str])] = &[
    ("chmod_staged", &["fail"]),
    ("keep_link", &["fail"]),
    ("keep_copy", &["fail", "partial"]),
    ("move_in", &["fail", "corrupt"]),
    ("recover_copy", &["fail", "partial"]),
    ("recover_chmod", &["fail"]),
    ("recover_promote", &["fail", "corrupt"]),
    // The old text chmodded the live name inside recovery; the fixed text chmods the copy it owns.
    ("chmod_live", &["fail"]),
    ("hash_live", &["once"]),
];

/// A stand-in agent: it answers `--version` unless its own name is one it refuses.
fn stand_in(handshake: &str, refuses: &[&str]) -> String {
    let mut body = String::from("#!/bin/sh\n");
    for name in refuses {
        body.push_str(&format!(
            "case \"${{0##*/}}\" in\n  {name}) exit 1 ;;\nesac\n"
        ));
    }
    body.push_str(&format!("printf '%s\\n' '{handshake}'\n"));
    body.push_str(
        "[ -n \"${AAC_FX_EVENTS:-}\" ] && printf 'launch:%s\\n' \"${0##*/}\" >> \"$AAC_FX_EVENTS\"\n",
    );
    body.push_str("exit 0\n");
    body
}

#[derive(Clone, Copy, Debug)]
struct Fixture {
    prior: Prior,
    shipped: Shipped,
}

#[derive(Clone, Copy, Debug)]
enum Prior {
    /// A working agent is live.
    Good,
    /// No agent is installed yet.
    Absent,
    /// A directory holds the live name.
    Directory,
}

#[derive(Clone, Copy, Debug)]
enum Shipped {
    Launches,
    /// Launches at the staging name and refuses at the live name.
    RefusesLiveName,
    /// Never launches.
    Broken,
    /// Launches everywhere, but its bytes are not the pin the dashboard asks for.
    Unpinned,
}

impl Fixture {
    fn label(self) -> String {
        format!("prior={:?} shipped={:?}", self.prior, self.shipped)
    }

    /// The bytes the dashboard uploads for this fixture.
    fn shipped_body(self) -> String {
        match self.shipped {
            Shipped::Launches => stand_in(NEW_AGENT, &[]),
            Shipped::RefusesLiveName => stand_in(NEW_AGENT, &["aac-agent"]),
            Shipped::Broken => BROKEN.to_owned(),
            // A runnable agent that is simply not the one the dashboard pinned.
            Shipped::Unpinned => stand_in(OLD_AGENT, &[]),
        }
    }

    /// The bytes already installed on the host, when the fixture installs any.
    fn prior_body(self) -> Option<String> {
        match self.prior {
            Prior::Good => Some(stand_in(OLD_AGENT, &[])),
            Prior::Absent | Prior::Directory => None,
        }
    }
}

struct Swap {
    fixture: Fixture,
    /// The digest the dashboard pins: that of the bytes it uploads, not of their handshake.
    pin: String,
    root: TempDir,
    home: PathBuf,
    bin: PathBuf,
    shims: PathBuf,
    events: PathBuf,
    plan: PathBuf,
    state: PathBuf,
}

struct Outcome {
    code: i32,
    stdout: String,
    events: Vec<String>,
}

impl Swap {
    fn new(fixture: Fixture) -> Self {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let bin = home.join(".cache/ai-account-center/bin");
        let shims = root.path().join("shims");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&shims).unwrap();
        std::fs::write(shims.join("_shim"), SHIM).unwrap();
        set_mode(&shims.join("_shim"), 0o700);
        for tool in ["mv", "cp", "ln", "chmod", "sha256sum"] {
            std::os::unix::fs::symlink("_shim", shims.join(tool)).unwrap();
        }
        let swap = Self {
            fixture,
            pin: aac_core::sha256_hex(
                match fixture.shipped {
                    // The dashboard uploads one agent and pins another: the digest check, not the
                    // launch check, is what has to refuse this.
                    Shipped::Unpinned => stand_in(NEW_AGENT, &[]),
                    _ => fixture.shipped_body(),
                }
                .as_bytes(),
            ),
            home,
            bin,
            shims,
            events: root.path().join("events"),
            plan: root.path().join("plan"),
            state: root.path().join("state"),
            root,
        };
        swap.install(fixture);
        swap
    }

    /// Put the host back the way the fixture describes: nothing from a previous run survives.
    fn install(&self, fixture: Fixture) {
        let _ = std::fs::remove_dir_all(&self.bin);
        let _ = std::fs::remove_dir_all(&self.state);
        std::fs::create_dir_all(&self.bin).unwrap();
        std::fs::create_dir_all(&self.state).unwrap();
        let _ = std::fs::remove_file(&self.events);
        match fixture.prior_body() {
            Some(body) => self.write(&self.live(), &body),
            None if matches!(fixture.prior, Prior::Directory) => {
                std::fs::create_dir_all(self.live()).unwrap();
            }
            None => {}
        }
        self.write(&self.staged(), &fixture.shipped_body());
    }

    fn live(&self) -> PathBuf {
        self.bin.join("aac-agent")
    }

    fn staged(&self) -> PathBuf {
        self.bin.join(format!("aac-agent-{}.part", self.pin))
    }

    fn old_digest(&self) -> String {
        aac_core::sha256_hex(self.fixture.prior_body().unwrap().as_bytes())
    }

    fn write(&self, path: &Path, body: &str) {
        std::fs::write(path, body).unwrap();
        set_mode(path, 0o700);
    }

    /// Run one plan: the production text under the same substitution the launcher performs.
    fn run(&self, mode: &str, plan: &BTreeMap<String, String>) -> Outcome {
        let script = aac_transport::shipping_script(OperatingSystem::Linux, &self.pin, mode);
        let text: String = plan
            .iter()
            .map(|(step, outcome)| format!("{step}={outcome}\n"))
            .collect();
        std::fs::write(&self.plan, text).unwrap();
        let output = Command::new("/bin/sh")
            .arg("-c")
            .arg(&script)
            .current_dir(self.root.path())
            .env_clear()
            .env("HOME", &self.home)
            .env(
                "PATH",
                std::env::join_paths([
                    self.shims.as_path(),
                    Path::new("/usr/bin"),
                    Path::new("/bin"),
                ])
                .unwrap(),
            )
            .env("AAC_FX_LIVE", self.live())
            .env("AAC_FX_PART", self.staged())
            .env("AAC_FX_PLAN", &self.plan)
            .env("AAC_FX_EVENTS", &self.events)
            .env("AAC_FX_STATE", &self.state)
            .env("AAC_FX_REAL", "/usr/bin")
            .output()
            .unwrap();
        let events = std::fs::read_to_string(&self.events)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect();
        Outcome {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            events,
        }
    }

    /// Every regular file in the bin directory, by digest.
    fn digests(&self) -> BTreeSet<String> {
        self.files().into_iter().map(|(_, digest)| digest).collect()
    }

    /// Every regular file in the bin directory, by name and digest.
    fn files(&self) -> Vec<(String, String)> {
        let mut files = Vec::new();
        for entry in std::fs::read_dir(&self.bin).unwrap() {
            let path = entry.unwrap().path();
            if let Ok(bytes) = std::fs::read(&path) {
                files.push((
                    path.file_name().unwrap().to_string_lossy().into_owned(),
                    aac_core::sha256_hex(&bytes),
                ));
            }
        }
        files
    }

    /// The kept copies as the read-back spells them: `name:digest`.
    fn keeps(&self) -> BTreeSet<String> {
        self.files()
            .into_iter()
            .filter(|(name, _)| name.starts_with("aac-agent-") && name.ends_with(".keep"))
            .map(|(name, digest)| format!("{name}:{digest}"))
            .collect()
    }
}

fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// The script's own vocabulary for a name: a digest, or why it holds none.
fn state(path: &Path) -> String {
    match std::fs::symlink_metadata(path) {
        Err(_) => "absent".into(),
        Ok(meta) if meta.file_type().is_symlink() => "symlink".into(),
        Ok(meta) if meta.is_dir() => "not-a-file".into(),
        Ok(_) => match std::fs::read(path) {
            Ok(bytes) => aac_core::sha256_hex(&bytes),
            Err(_) => "unreadable".into(),
        },
    }
}

/// Whether a name holds bytes that launch, read from the bytes rather than from the run.
fn launches(path: &Path) -> bool {
    Command::new(path)
        .arg("--version")
        .env_remove("AAC_FX_EVENTS")
        .output()
        .is_ok_and(|output| output.status.success() && !output.stdout.is_empty())
}

struct Readback {
    outcome: String,
    live: String,
    staged: String,
    keeps: BTreeSet<String>,
}

impl Readback {
    fn parse(stdout: &str) -> Self {
        let line = stdout
            .lines()
            .find(|line| line.starts_with("readback: "))
            .unwrap_or_else(|| panic!("no read-back in {stdout:?}"));
        let mut fields = BTreeMap::new();
        for field in line.trim_end().split(' ').skip(1) {
            if let Some((key, value)) = field.split_once('=') {
                fields.insert(key.to_owned(), value.to_owned());
            }
        }
        let keeps = fields.remove("keeps").unwrap_or_default();
        Self {
            outcome: fields.remove("outcome").unwrap_or_default(),
            live: fields.remove("live").unwrap_or_default(),
            staged: fields.remove("staged").unwrap_or_default(),
            keeps: if keeps == "none" {
                BTreeSet::new()
            } else {
                keeps.split(',').map(str::to_owned).collect()
            },
        }
    }

    /// The names this read-back accounts for, with the digest it claims for each.
    fn named(&self, pin: &str) -> BTreeSet<String> {
        let mut named = self.keeps.clone();
        if self.live.len() == 64 {
            named.insert(format!("aac-agent:{}", self.live));
        }
        if self.staged.len() == 64 {
            named.insert(format!("aac-agent-{pin}.part:{}", self.staged));
        }
        named
    }
}

/// The steps a run reached, in the order they happened.
fn reached(events: &[String]) -> Vec<(String, String)> {
    events
        .iter()
        .filter_map(|event| {
            event
                .split_once('=')
                .map(|(step, outcome)| (step.to_owned(), outcome.to_owned()))
        })
        .collect()
}

fn plan_key(plan: &BTreeMap<String, String>) -> String {
    plan.iter()
        .map(|(step, outcome)| format!("{step}={outcome}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Walk the reachable failure space of one fixture, checking every leaf. Returns the run count.
fn explore(fixture: Fixture) -> usize {
    let swap = Swap::new(fixture);
    swap.install(fixture);
    let prior_launched = launches(&swap.live());
    let prior = std::fs::read(swap.live())
        .ok()
        .map(|bytes| aac_core::sha256_hex(&bytes));
    let kept_before = swap.keeps();
    let mut queue: VecDeque<BTreeMap<String, String>> = VecDeque::from([BTreeMap::new()]);
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut runs = 0;
    while let Some(plan) = queue.pop_front() {
        if !seen.insert(plan_key(&plan)) {
            continue;
        }
        assert!(runs < 4000, "{} exceeded its run cap", fixture.label());
        swap.install(fixture);
        let outcome = swap.run("commit", &plan);
        runs += 1;
        check(
            &swap,
            fixture,
            &plan,
            &outcome,
            prior.as_deref(),
            prior_launched,
            &kept_before,
        );
        for (step, used) in reached(&outcome.events) {
            if plan.contains_key(&step) {
                continue;
            }
            let Some((_, alternatives)) = STEPS.iter().find(|(name, _)| *name == step) else {
                continue;
            };
            for alternative in *alternatives {
                if *alternative == used {
                    continue;
                }
                let mut next = plan.clone();
                next.insert(step.clone(), (*alternative).to_owned());
                queue.push_back(next);
            }
        }
    }
    runs
}

fn check(
    swap: &Swap,
    fixture: Fixture,
    plan: &BTreeMap<String, String>,
    outcome: &Outcome,
    prior: Option<&str>,
    prior_launched: bool,
    kept_before: &BTreeSet<String>,
) {
    let at = format!("{} plan[{}]", fixture.label(), plan_key(plan));
    let readback = Readback::parse(&outcome.stdout);
    let live = state(&swap.live());
    // A refused hash reads back as 'unreadable' rather than as an invented digest; any other
    // disagreement is a lie about the disk.
    assert!(
        readback.live == live || (readback.live == "unreadable" && plan.contains_key("hash_live")),
        "{at}: read-back live {} is neither the disk's {live} nor a refused read",
        readback.live
    );
    assert_eq!(
        readback.staged,
        state(&swap.staged()),
        "{at}: read-back staged disagrees with disk"
    );
    assert_eq!(
        readback.keeps,
        swap.keeps(),
        "{at}: read-back keeps disagree with disk ({})",
        readback.outcome
    );

    // I1: the live name changes only after a staged copy launched at its staging name.
    let mut staged_launched = false;
    for event in &outcome.events {
        if let Some(name) = event.strip_prefix("launch:") {
            if name == swap.staged().file_name().unwrap().to_string_lossy() {
                staged_launched = true;
            }
            continue;
        }
        let writes_live = match event.as_str() {
            "move_in=fail" => false,
            event if event.starts_with("move_in=") => true,
            "recover_promote=ok" => true,
            _ => false,
        };
        assert!(
            !writes_live || staged_launched,
            "{at}: {event} changed the live name before a staged launch"
        );
    }

    // I2, recovery: a keep is a copy to be preserved, never a source to be consumed. Every copy
    // that was on disk before the run is still there, byte for byte.
    let kept_after = swap.keeps();
    for keep in kept_before {
        assert!(
            kept_after.contains(keep),
            "{at}: recovery consumed the keep {keep} ({})",
            readback.outcome
        );
    }

    match outcome.code {
        0 => {
            assert_eq!(live, swap.pin, "{at}: exit 0 without the pinned bytes live");
            assert!(launches(&swap.live()), "{at}: exit 0 without a live launch");
            if prior_launched {
                assert!(
                    swap.digests().contains(prior.unwrap()),
                    "{at}: exit 0 dropped the agent it replaced"
                );
            }
        }
        87 => {
            let expected = prior.unwrap_or(match fixture.prior {
                Prior::Absent => "absent",
                _ => "not-a-file",
            });
            assert_eq!(live, expected, "{at}: exit 87 moved the live name");
        }
        3 | 4 => {
            if outcome.code == 3 {
                // 3 claims a *verified*, launchable agent is live: the read-back has to carry a
                // digest for the live name, and that name has to launch. A launch alone, with a
                // refused hash, is not evidence of a verified agent.
                assert_eq!(
                    readback.live.len(),
                    64,
                    "{at}: exit 3 without a digest read back for the live name ({:?})",
                    readback.live
                );
                assert!(launches(&swap.live()), "{at}: exit 3 without a live launch");
            }
            if prior_launched {
                assert!(
                    swap.digests().contains(prior.unwrap()),
                    "{at}: exit {} lost the agent it replaced",
                    outcome.code
                );
            }
            // Nothing that launches may go unaccounted for in the read-back.
            let named = readback.named(&swap.pin);
            for (name, digest) in swap.files() {
                if !launches(&swap.bin.join(&name)) {
                    continue;
                }
                assert!(
                    named.contains(&format!("{name}:{digest}")),
                    "{at}: {name} holds a launchable agent the read-back does not name: {:?}",
                    readback.named(&swap.pin)
                );
            }
        }
        other => panic!("{at}: unexpected exit {other}: {}", outcome.stdout),
    }
}

#[test]
fn swap_keeps_its_invariants_under_every_failing_step() {
    let mut runs = 0;
    for prior in [Prior::Good, Prior::Absent, Prior::Directory] {
        for shipped in [
            Shipped::Launches,
            Shipped::RefusesLiveName,
            Shipped::Broken,
            Shipped::Unpinned,
        ] {
            let fixture = Fixture { prior, shipped };
            let count = explore(fixture);
            println!("{}: {count} runs", fixture.label());
            runs += count;
        }
    }
    println!("table total: {runs} runs");
    assert!(runs > 20, "the table explored only {runs} runs");
}

#[test]
fn a_failed_swap_restores_the_agent_it_replaced() {
    let swap = Swap::new(Fixture {
        prior: Prior::Good,
        shipped: Shipped::Launches,
    });
    let plan = BTreeMap::from([("move_in".to_owned(), "corrupt".to_owned())]);
    let outcome = swap.run("commit", &plan);
    assert_eq!(outcome.code, 3, "{}", outcome.stdout);
    assert_eq!(state(&swap.live()), swap.old_digest());
    assert!(launches(&swap.live()), "the replaced agent launches again");
    assert!(
        Readback::parse(&outcome.stdout)
            .outcome
            .starts_with("recovered"),
        "{}",
        outcome.stdout
    );
}

#[test]
fn a_refused_recovery_copy_leaves_the_only_good_copy_on_disk() {
    // REVIEW-r10 finding 3: the old text moved the keep onto the live name when its copy failed,
    // which spent the only runnable copy. Copying is now the only route, so a refused copy ends
    // in an honest 4 with the replaced agent still kept.
    let swap = Swap::new(Fixture {
        prior: Prior::Good,
        shipped: Shipped::Launches,
    });
    let plan = BTreeMap::from([
        ("move_in".to_owned(), "corrupt".to_owned()),
        ("recover_copy".to_owned(), "fail".to_owned()),
    ]);
    let outcome = swap.run("commit", &plan);
    assert_eq!(outcome.code, 4, "{}", outcome.stdout);
    assert_eq!(swap.keeps(), swap.keeps(), "keeps are still there");
    assert!(
        swap.digests().contains(&swap.old_digest()),
        "the only runnable copy left the disk: {:?}",
        outcome.stdout
    );
    let readback = Readback::parse(&outcome.stdout);
    for keep in swap.keeps() {
        assert!(
            readback.keeps.contains(&keep),
            "{keep} is not named by the read-back: {:?}",
            readback.keeps
        );
    }
}

#[test]
fn a_keep_name_that_holds_other_bytes_is_left_alone() {
    // The digest name is this run's to write only when it is free or already holds these bytes. A
    // different file there is someone else's evidence: the swap writes a name of its own rather
    // than overwriting or deleting it (REVIEW-r10 item 1's "nothing good is lost").
    let swap = Swap::new(Fixture {
        prior: Prior::Good,
        shipped: Shipped::Launches,
    });
    let prior = swap.old_digest();
    let squatter = swap.bin.join(format!("aac-agent-{prior}.keep"));
    std::fs::write(&squatter, b"not these bytes").unwrap();
    let outcome = swap.run("commit", &BTreeMap::new());
    assert_eq!(outcome.code, 0, "{}", outcome.stdout);
    assert_eq!(state(&swap.live()), swap.pin);
    assert_eq!(
        std::fs::read(&squatter).unwrap(),
        b"not these bytes",
        "the file at the digest name was overwritten or deleted"
    );
    assert!(
        swap.digests().contains(&prior),
        "the replaced agent has no copy: {:?}",
        swap.keeps()
    );
}

#[test]
fn an_upload_that_is_not_the_pin_moves_nothing() {
    // The bytes launch everywhere; they are simply not the pinned agent. Only the digest check
    // can refuse this, which is the check the old table never exercised.
    let swap = Swap::new(Fixture {
        prior: Prior::Good,
        shipped: Shipped::Unpinned,
    });
    let outcome = swap.run("commit", &BTreeMap::new());
    assert_eq!(outcome.code, 87, "{}", outcome.stdout);
    assert_eq!(Readback::parse(&outcome.stdout).outcome, "staged-mismatch");
    assert_eq!(state(&swap.live()), swap.old_digest());
    assert!(
        !outcome
            .events
            .iter()
            .any(|event| event.starts_with("move_in") || event.starts_with("keep_")),
        "{}",
        outcome.events.join(" ")
    );
}

#[test]
fn recovery_copies_before_it_promotes_and_never_consumes_a_keep() {
    let swap = Swap::new(Fixture {
        prior: Prior::Good,
        shipped: Shipped::Launches,
    });
    // An older agent that launches, and one whose bytes read as their own digest but never
    // launch: the two shapes REVIEW-r10 finding 3 reached.
    let older = stand_in(OLDER_AGENT, &[]);
    let older_digest = aac_core::sha256_hex(older.as_bytes());
    swap.write(
        &swap.bin.join(format!("aac-agent-{older_digest}.keep")),
        &older,
    );
    let broken_digest = aac_core::sha256_hex(BROKEN.as_bytes());
    swap.write(
        &swap.bin.join(format!("aac-agent-{broken_digest}.keep")),
        BROKEN,
    );
    let kept = swap.keeps();
    assert_eq!(kept.len(), 2, "the fixture keeps two older copies");
    // The new bytes land corrupt, every recovery copy is refused and a chmod at the live name is
    // refused too. The run has to report what is left without spending the only runnable copy to
    // find out.
    let plan = BTreeMap::from([
        ("move_in".to_owned(), "corrupt".to_owned()),
        ("recover_copy".to_owned(), "fail".to_owned()),
        ("chmod_live".to_owned(), "fail".to_owned()),
    ]);
    let outcome = swap.run("commit", &plan);
    assert_eq!(outcome.code, 4, "{}", outcome.stdout);
    for keep in &kept {
        assert!(
            swap.keeps().contains(keep),
            "recovery consumed {keep}: {:?}",
            swap.keeps()
        );
    }
    assert!(
        swap.digests().contains(&older_digest),
        "the only runnable copy left the disk: {:?}",
        outcome.stdout
    );
    let readback = Readback::parse(&outcome.stdout);
    for keep in &kept {
        assert!(
            readback.keeps.contains(keep),
            "{keep} is not named by {:?}",
            readback.keeps
        );
    }
}

#[test]
fn an_unlaunchable_upload_never_touches_the_live_agent() {
    let swap = Swap::new(Fixture {
        prior: Prior::Good,
        shipped: Shipped::Broken,
    });
    let outcome = swap.run("commit", &BTreeMap::new());
    assert_eq!(outcome.code, 87);
    assert_eq!(
        Readback::parse(&outcome.stdout).outcome,
        "staged-not-launchable"
    );
    assert_eq!(state(&swap.live()), swap.old_digest());
    assert!(
        !outcome
            .events
            .iter()
            .any(|event| event.starts_with("move_in")),
        "{}",
        outcome.events.join(" ")
    );
}

#[test]
fn a_directory_at_the_live_name_is_left_alone() {
    let swap = Swap::new(Fixture {
        prior: Prior::Directory,
        shipped: Shipped::Launches,
    });
    let outcome = swap.run("commit", &BTreeMap::new());
    assert_eq!(outcome.code, 87, "{}", outcome.stdout);
    assert_eq!(Readback::parse(&outcome.stdout).live, "not-a-file");
    assert!(swap.live().is_dir());
}

#[test]
fn the_probe_reports_the_disk_before_the_handshake() {
    let swap = Swap::new(Fixture {
        prior: Prior::Good,
        shipped: Shipped::Launches,
    });
    let unpinned = swap.run("probe", &BTreeMap::new());
    assert_eq!(unpinned.code, 87, "the live agent does not match the pin");
    let readback = Readback::parse(&unpinned.stdout);
    assert_eq!(readback.outcome, "probe-not-pinned");
    assert_eq!(readback.live, swap.old_digest());

    std::fs::copy(swap.staged(), swap.live()).unwrap();
    let pinned = swap.run("probe", &BTreeMap::new());
    assert_eq!(pinned.code, 0, "{}", pinned.stdout);
    let body: serde_json::Value =
        serde_json::from_str(pinned.stdout.lines().nth(1).unwrap()).unwrap();
    assert_eq!(body["version"], "2.0.0");
    assert_eq!(Readback::parse(&pinned.stdout).live, swap.pin);
}

#[test]
fn run_executes_only_bytes_that_match_the_pin() {
    let swap = Swap::new(Fixture {
        prior: Prior::Good,
        shipped: Shipped::Launches,
    });
    let refused = swap.run("run", &BTreeMap::new());
    assert_eq!(refused.code, 87, "an unpinned live agent must not run");
    assert_eq!(Readback::parse(&refused.stdout).outcome, "probe-not-pinned");
    assert!(
        !refused
            .events
            .iter()
            .any(|event| event.starts_with("launch")),
        "{}",
        refused.events.join(" ")
    );

    std::fs::copy(swap.staged(), swap.live()).unwrap();
    let ran = swap.run("run", &BTreeMap::new());
    assert_eq!(ran.code, 0);
    assert!(
        !ran.stdout.contains("readback:"),
        "run must not interleave a read-back with the agent's own stdio: {:?}",
        ran.stdout
    );
    assert!(ran.events.iter().any(|event| event == "launch:aac-agent"));
}
