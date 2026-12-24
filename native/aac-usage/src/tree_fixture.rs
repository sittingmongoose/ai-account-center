use std::fs;
use std::path::{Path, PathBuf};

pub const LOG_STAMP: &str = "2026-06-15T12:00:00.000Z";
pub const LOG_MS: i64 = 1_781_524_800_000;
const GOLDEN: u64 = 0x9e37_79b9_7f4a_7c15;

pub struct Drawn {
    pub features: Vec<&'static str>,
    pub placed: Vec<(&'static str, PathBuf, i64)>,
}

impl Drawn {
    fn new() -> Self {
        Self {
            features: Vec::new(),
            placed: Vec::new(),
        }
    }

    fn feature(&mut self, name: &'static str) {
        self.features.push(name);
    }

    fn place(&mut self, role: &'static str, path: PathBuf) {
        self.placed.push((role, path, 0));
    }

    fn place_log(&mut self, role: &'static str, path: PathBuf, tokens: i64) {
        self.placed.push((role, path, tokens));
    }
}

fn mix(value: u64) -> u64 {
    let mut next = value.wrapping_add(GOLDEN);
    next = (next ^ (next >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    next = (next ^ (next >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    next ^ (next >> 31)
}

fn drawn(seed: u64, slot: u64) -> u64 {
    mix(seed ^ slot.wrapping_mul(GOLDEN))
}

fn chance(seed: u64, slot: u64) -> bool {
    drawn(seed, slot) & 1 == 1
}

fn pick(seed: u64, slot: u64, count: usize) -> usize {
    (drawn(seed, slot) % count as u64) as usize
}

fn codex_text(session: &str, model: &str, stamp: &str) -> String {
    codex_text_with(session, model, stamp, 100)
}

fn codex_text_with(session: &str, model: &str, stamp: &str, tokens: i64) -> String {
    let lines = [
        format!(
            "{{\"timestamp\":\"{stamp}\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"{session}\",\"model_provider\":\"openai\",\"cwd\":\"/home/fixture/project\"}}}}"
        ),
        format!("{{\"timestamp\":\"{stamp}\",\"type\":\"turn_context\",\"payload\":{{\"model\":\"{model}\"}}}}"),
        format!(
            "{{\"timestamp\":\"{stamp}\",\"type\":\"event_msg\",\"payload\":{{\"type\":\"token_count\",\"info\":{{\"total_token_usage\":{{\"input_tokens\":{tokens},\"output_tokens\":10}},\"last_token_usage\":{{\"input_tokens\":{tokens},\"output_tokens\":10}}}}}}}}"
        ),
    ];
    lines.join("\n") + "\n"
}

fn codex_no_header(model: &str, stamp: &str) -> String {
    format!("{{\"timestamp\":\"{stamp}\",\"type\":\"turn_context\",\"payload\":{{\"model\":\"{model}\"}}}}\n")
}

fn claude_text(session: &str, stamp: &str, tokens: i64) -> String {
    format!(
        "{{\"type\":\"assistant\",\"timestamp\":\"{stamp}\",\"sessionId\":\"{session}\",\"requestId\":\"req-{session}\",\"message\":{{\"id\":\"msg-{session}\",\"role\":\"assistant\",\"model\":\"claude-opus-5-6\",\"usage\":{{\"input_tokens\":{tokens},\"output_tokens\":5}}}}}}\n"
    )
}

fn omp_text(id: &str, tokens: i64) -> String {
    format!(
        "{{\"type\":\"message\",\"id\":\"{id}\",\"timestamp\":{LOG_MS},\"message\":{{\"role\":\"assistant\",\"model\":\"fixture-model\",\"provider\":\"fixture-provider\",\"usage\":{{\"input\":{tokens},\"output\":10,\"cacheRead\":0,\"cacheWrite\":0}}}}}}\n"
    )
}

fn session_name(stem: &str) -> String {
    format!("2026-06-15T12-00-00_{stem}.jsonl")
}

fn rollout_name(stem: &str) -> String {
    format!("rollout-2026-06-15T12-00-00-{stem}.jsonl")
}

struct Tree {
    home: PathBuf,
    drawn: Drawn,
    tokens: i64,
}

impl Tree {
    fn dir(&mut self, relative: &str) -> PathBuf {
        let path = self.home.join(relative);
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn put(&mut self, relative: &str, text: &str) -> PathBuf {
        let path = self.home.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, text).unwrap();
        path
    }

    fn tokens(&mut self) -> i64 {
        self.tokens += 1;
        100 + self.tokens
    }

    fn codex(&mut self, role: &'static str, relative_dir: &str, stem: &str) -> PathBuf {
        let tokens = self.tokens();
        let text = codex_text_with(stem, "gpt-6.1-sol", LOG_STAMP, tokens);
        let path = self.put(&format!("{relative_dir}/{}", rollout_name(stem)), &text);
        self.drawn.place_log(role, path.clone(), tokens);
        path
    }

    fn claude(&mut self, role: &'static str, relative_dir: &str, stem: &str) -> PathBuf {
        let tokens = self.tokens();
        let text = claude_text(stem, LOG_STAMP, tokens);
        let path = self.put(&format!("{relative_dir}/{stem}.jsonl"), &text);
        self.drawn.place_log(role, path.clone(), tokens);
        path
    }

    fn omp(&mut self, role: &'static str, relative_dir: &str, stem: &str) -> PathBuf {
        let tokens = self.tokens();
        let text = omp_text(stem, tokens);
        let path = self.put(&format!("{relative_dir}/{}", session_name(stem)), &text);
        self.drawn.place_log(role, path.clone(), tokens);
        path
    }
}

#[cfg(unix)]
fn link(target: &Path, at: &Path) -> bool {
    std::os::unix::fs::symlink(target, at).is_ok()
}

#[cfg(windows)]
fn link(target: &Path, at: &Path) -> bool {
    std::os::windows::fs::symlink_dir(target, at)
        .or_else(|_| std::os::windows::fs::symlink_file(target, at))
        .is_ok()
}

#[cfg(unix)]
pub fn deny(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o000));
}

#[cfg(not(unix))]
pub fn deny(_path: &Path) {}

#[cfg(unix)]
pub fn allow(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mode = if path.is_dir() { 0o755 } else { 0o644 };
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
}

#[cfg(not(unix))]
pub fn allow(_path: &Path) {}

#[cfg(unix)]
pub fn restore(home: &Path) {
    let mut pending = vec![home.to_path_buf()];
    while let Some(folder) = pending.pop() {
        allow(&folder);
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            allow(&path);
            if path.is_dir() && !path.is_symlink() {
                pending.push(path);
            }
        }
    }
}

#[cfg(not(unix))]
pub fn restore(_home: &Path) {}

#[cfg(not(target_os = "linux"))]
fn invalid_name(_index: u64) -> Option<std::ffi::OsString> {
    None
}

#[cfg(target_os = "linux")]
fn invalid_name(index: u64) -> Option<std::ffi::OsString> {
    use std::os::unix::ffi::OsStringExt;
    Some(std::ffi::OsString::from_vec(vec![
        b'r',
        b'u',
        b'n',
        0x80 + index as u8,
        b'-',
        0xff,
    ]))
}

fn deep_chain(tree: &mut Tree, levels: usize, leaf: &str) -> PathBuf {
    let mut relative = String::from("PM-Experiments");
    for level in 1..levels {
        relative.push_str(&format!("/a{level}"));
    }
    let path = tree.dir(&relative);
    path.join(leaf)
}

pub fn make(home: &Path, seed: u64) -> Drawn {
    let mut tree = Tree {
        home: home.to_path_buf(),
        drawn: Drawn::new(),
        tokens: 0,
    };
    fs::create_dir_all(home).unwrap();
    tree.dir(".codex/sessions/2026/06/15");
    tree.codex("own_codex", ".codex/sessions/2026/06/15", "own");
    tree.put(".codex/config.toml", "model = \"gpt-6.1-sol\"\n");
    tree.dir(".claude/projects");
    tree.claude("own_claude", ".claude/projects/-home-fixture-project", "claude-own");
    tree.dir("PM-Experiments");

    tree.omp(
        "experiment_omp",
        "PM-Experiments/2026-06-14-run/omp/agent/sessions/-home-fixture-project",
        "run",
    );
    if chance(seed, 1) {
        tree.drawn.feature("experiment_codex");
        tree.codex(
            "experiment_codex",
            "PM-Experiments/2026-06-14-run/codex/sessions/2026/06/15",
            "lab",
        );
    }
    if chance(seed, 2) {
        tree.drawn.feature("experiment_claude");
        tree.claude(
            "experiment_claude",
            "PM-Experiments/2026-06-14-run/claude/projects/-home",
            "lab-claude",
        );
    }
    if chance(seed, 3) {
        tree.drawn.feature("sandbox_marker");
        let folder = tree.dir("PM-Experiments/marked/inner");
        fs::write(folder.join(".aac-synthetic"), "").unwrap();
    }
    if chance(seed, 4) {
        tree.drawn.feature("sandbox_md");
        let folder = tree.dir("PM-Experiments/marked-md/work");
        fs::write(folder.join("SANDBOX.md"), "# sandbox\n").unwrap();
    }
    if chance(seed, 5) {
        tree.drawn.feature("sandbox_manifest");
        let folder = tree.dir("PM-Experiments/manifest/box");
        fs::write(folder.join("MANIFEST.json"), "{\"trees\":{}}\n").unwrap();
        tree.drawn.place("sandbox_manifest", folder);
    }
    if chance(seed, 6) {
        tree.drawn.feature("manifest_plain");
        let folder = tree.dir("PM-Experiments/manifest-plain/box");
        fs::write(folder.join("MANIFEST.json"), "{\"other\":true}\n").unwrap();
        tree.drawn.place("manifest_plain", folder);
    }
    for (slot, feature, levels) in [
        (7u64, "deep_sessions_12", 12usize),
        (8, "deep_sessions_13", 13),
        (9, "deep_sessions_11", 11),
    ] {
        if !chance(seed, slot) {
            continue;
        }
        tree.drawn.feature(feature);
        let sessions = deep_chain(&mut tree, levels, "sessions");
        tree.drawn.place(feature, sessions.clone());
        let stem = format!("deep{levels}");
        tree.omp(
            feature,
            &format!(
                "{}/-home-fixture-proj",
                sessions.strip_prefix(home).unwrap().to_string_lossy()
            ),
            &stem,
        );
    }
    if chance(seed, 10) {
        tree.drawn.feature("deep_plain_15");
        let folder = deep_chain(&mut tree, 15, "work");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("notes.txt"), "nothing\n").unwrap();
    }
    if chance(seed, 11) {
        tree.drawn.feature("sessions_direct_log");
        let sessions = tree.dir("PM-Experiments/direct/omp/agent/sessions");
        tree.omp(
            "sessions_direct_log",
            sessions.strip_prefix(home).unwrap().to_string_lossy().as_ref(),
            "direct",
        );
    }
    if chance(seed, 12) {
        tree.drawn.feature("checkout_dir");
        let repo = tree.dir("PM-Experiments/checkout-dir/source");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::write(repo.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        tree.codex(
            "checkout_dir",
            "PM-Experiments/checkout-dir/source/lab/codex/sessions",
            "in-checkout",
        );
    }
    if chance(seed, 13) {
        tree.drawn.feature("checkout_file");
        let repo = tree.dir("PM-Experiments/checkout-file/source");
        fs::write(repo.join(".git"), "gitdir: /elsewhere/.git/worktrees/w\n").unwrap();
        tree.codex(
            "checkout_file",
            "PM-Experiments/checkout-file/source/lab/codex/sessions",
            "in-worktree",
        );
    }
    if chance(seed, 14) {
        tree.drawn.feature("checkout_link");
        let repo = tree.dir("PM-Experiments/checkout-link/source");
        let holder = tree.dir("PM-Experiments/checkout-link/holder");
        if link(&holder, &repo.join(".git")) {
            tree.codex(
                "checkout_link",
                "PM-Experiments/checkout-link/source/lab/codex/sessions",
                "linked-git",
            );
        }
    }
    if chance(seed, 15) {
        tree.drawn.feature("checkout_dangling");
        let repo = tree.dir("PM-Experiments/checkout-dangling/source");
        let holder = home.join("PM-Experiments/checkout-dangling/absent");
        if link(&holder, &repo.join(".git")) {
            tree.codex(
                "checkout_dangling",
                "PM-Experiments/checkout-dangling/source/lab/codex/sessions",
                "dangling-git",
            );
        }
    }
    if chance(seed, 16) {
        tree.drawn.feature("checkout_sealed_inside");
        let repo = tree.dir("PM-Experiments/checkout-sealed/source");
        fs::create_dir_all(repo.join(".git")).unwrap();
        let data = repo.join("data");
        fs::create_dir_all(&data).unwrap();
        deny(&data);
        tree.codex(
            "checkout_sealed_inside",
            "PM-Experiments/checkout-sealed/seen/codex/sessions",
            "sealed-neighbour",
        );
    }
    if chance(seed, 17) {
        tree.drawn.feature("sealed_folder");
        let sealed = tree.dir("PM-Experiments/sealed/closed");
        deny(&sealed);
        tree.codex(
            "sealed_folder",
            "PM-Experiments/sealed/open/codex/sessions",
            "near-sealed",
        );
    }
    if chance(seed, 18) {
        tree.drawn.feature("sealed_kind");
        let kind = tree.dir("PM-Experiments/sealed-kind/deep/codex");
        deny(&kind);
        tree.codex(
            "sealed_kind",
            "PM-Experiments/sealed-kind-beside/codex/sessions",
            "beside-sealed",
        );
    }
    if chance(seed, 19) {
        tree.drawn.feature("empty_rollout_alone");
        let day = tree.dir(".codex/sessions/2026/06/14");
        fs::write(day.join("rollout-2026-06-14T00-00-00-empty.jsonl"), "").unwrap();
        tree.drawn.place("empty_alone_day", day);
    }
    if chance(seed, 20) {
        tree.drawn.feature("no_header_rollout");
        let path = tree.put(
            ".codex/sessions/2026/06/15/rollout-2026-06-15T12-00-00-noheader.jsonl",
            &codex_no_header("gpt-6.1-sol", LOG_STAMP),
        );
        tree.drawn.place("no_header", path);
    }
    if chance(seed, 21) {
        tree.drawn.feature("packed_rollout");
        let tokens = tree.tokens();
        let text = codex_text_with("packed", "gpt-6.1-sol", LOG_STAMP, tokens);
        let packed = zstd::encode_all(text.as_bytes(), 3).unwrap();
        let relative = ".codex/sessions/2026/06/15/rollout-2026-06-15T12-00-00-packed.jsonl.zst";
        let path = home.join(relative);
        fs::write(&path, packed).unwrap();
        tree.drawn.place_log("packed_rollout", path, tokens);
    }
    if chance(seed, 22) {
        tree.drawn.feature("skipped_names");
        for name in ["target", "node_modules", "tests", "fixtures", "dist"] {
            tree.codex(
                "skipped_names",
                &format!("PM-Experiments/skipped/{name}/codex/sessions"),
                name,
            );
        }
        tree.codex(
            "skipped_names",
            ".codex/sessions/2026/06/15/target/codex/sessions",
            "skipped-own",
        );
    }
    if chance(seed, 23) {
        tree.drawn.feature("personal_names");
        for name in ["Documents", "Library", "OneDrive - Contoso"] {
            tree.codex(
                "personal_names",
                &format!("PM-Experiments/personal/{name}/codex/sessions"),
                "personal",
            );
        }
    }
    if chance(seed, 24) {
        tree.drawn.feature("dot_folder");
        tree.codex("dot_folder", "PM-Experiments/dotted/.hidden/codex/sessions", "hidden");
        tree.codex("dot_folder", "PM-Experiments/dotted/seen/codex/sessions", "dotted-seen");
    }
    if chance(seed, 25) {
        tree.drawn.feature("link_inside");
        let target = tree.dir("PM-Experiments/links/real");
        tree.codex("link_inside", "PM-Experiments/links/real/codex/sessions", "link-target");
        if link(&target, &home.join("PM-Experiments/links/alias")) {
            tree.drawn.place("link_inside", home.join("PM-Experiments/links/alias"));
        }
    }
    if chance(seed, 26) {
        tree.drawn.feature("link_outside");
        let away = home.join("elsewhere/share");
        fs::create_dir_all(&away).unwrap();
        let tokens = tree.tokens();
        let text = codex_text_with("away", "gpt-6.1-sol", LOG_STAMP, tokens);
        fs::write(away.join("rollout-away.jsonl"), text).unwrap();
        tree.drawn
            .place_log("link_outside", away.join("rollout-away.jsonl"), tokens);
        if link(&away, &home.join("PM-Experiments/links/outside")) {
            tree.drawn
                .place("link_outside", home.join("PM-Experiments/links/outside"));
        }
    }
    if chance(seed, 27) {
        tree.drawn.feature("link_dangling");
        if link(&home.join("absent-folder"), &home.join("PM-Experiments/links/dangling")) {
            tree.drawn
                .place("link_dangling", home.join("PM-Experiments/links/dangling"));
        }
    }
    if chance(seed, 28) {
        tree.drawn.feature("link_file");
        let log = home.join(".codex/sessions/2026/06/15/rollout-2026-06-15T12-00-00-own.jsonl");
        if link(&log, &home.join("PM-Experiments/links/log-link.jsonl")) {
            tree.drawn
                .place("link_file", home.join("PM-Experiments/links/log-link.jsonl"));
        }
    }
    if chance(seed, 29) {
        tree.drawn.feature("sealed_log");
        let path = tree.codex("sealed_log", "PM-Experiments/sealed-log/codex/sessions", "sealed-log");
        deny(&path);
    }
    if chance(seed, 30)
        && let Some(name) = invalid_name(drawn(seed, 30) % 90)
    {
        tree.drawn.feature("invalid_name");
        let folder = home.join("PM-Experiments").join(&name);
        fs::create_dir_all(&folder).unwrap();
        let inside = folder.join("codex/sessions");
        fs::create_dir_all(&inside).unwrap();
        let tokens = tree.tokens();
        let path = inside.join(rollout_name("odd"));
        fs::write(&path, codex_text_with("odd", "gpt-6.1-sol", LOG_STAMP, tokens)).unwrap();
        tree.drawn.place_log("invalid_name", path, tokens);
        tree.drawn.place("invalid_name_folder", folder);
    }
    if chance(seed, 31) {
        tree.drawn.feature("omp_root");
        tree.omp("omp_root", ".omp/agent/sessions/-home-fixture-project", "home-omp");
    }
    if chance(seed, 32) {
        tree.drawn.feature("omp_profiles");
        tree.omp(
            "omp_profiles",
            ".omp/profiles/work/agent/sessions/-home-fixture-project",
            "profile-omp",
        );
    }
    if chance(seed, 33) {
        tree.drawn.feature("lab_codex");
        tree.codex("lab_codex", "lab/codex/sessions", "lab-signature");
    }
    if chance(seed, 34) {
        tree.drawn.feature("lab_claude");
        tree.claude("lab_claude", "lab/claude/projects/-home", "lab-claude-signature");
    }
    if chance(seed, 35) {
        tree.drawn.feature("home_git");
        fs::create_dir_all(home.join(".git")).unwrap();
        fs::write(home.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    }
    if chance(seed, 36) {
        tree.drawn.feature("experiments_git");
        fs::create_dir_all(home.join("PM-Experiments/.git")).unwrap();
        fs::write(home.join("PM-Experiments/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
    }
    if chance(seed, 37) {
        tree.drawn.feature("empty_file");
        tree.put("PM-Experiments/notes/empty.txt", "");
    }
    if chance(seed, 38) {
        tree.drawn.feature("sessions_beside_run");
        tree.omp(
            "sessions_beside",
            "PM-Experiments/beside/omp/agent/sessions/sub/-home",
            "beside",
        );
    }
    if chance(seed, 40) {
        tree.drawn.feature("second_hour");
        let tokens = tree.tokens();
        let text = codex_text_with("earlier", "gpt-6.1-sol", "2026-06-15T09:00:00.000Z", tokens);
        let path = tree.put(
            ".codex/sessions/2026/06/15/rollout-2026-06-15T09-00-00-earlier.jsonl",
            &text,
        );
        tree.drawn.place_log("second_hour", path, tokens);
    }
    if chance(seed, 41) {
        tree.drawn.feature("appendable");
        tree.codex("appendable", ".codex/sessions/2026/06/15", "append");
    }
    if chance(seed, 42) {
        tree.drawn.feature("flapping_share");
        let parent = tree.dir("PM-Experiments/flap/p/q");
        let share = parent.join("share");
        for index in 0..40 {
            fs::create_dir_all(share.join(format!("run-{index:03}/work/deeper"))).unwrap();
        }
        let tokens = tree.tokens();
        let log = share.join("run-000/work").join(session_name("flap"));
        fs::write(&log, omp_text("flap", tokens)).unwrap();
        tree.drawn.place_log("flapping_share", log, tokens);
        tree.drawn.place("flapping_share", share);
        tree.omp("flapping_share", "PM-Experiments/flap/p/q/other", "flap-other");
    }
    if chance(seed, 39) {
        tree.drawn.feature("experiments_linked");
        let real = tree.dir("PM-Experiments-real");
        fs::create_dir_all(real.join("omp/agent/sessions/-home")).unwrap();
        let tokens = tree.tokens();
        let log = real.join("omp/agent/sessions/-home").join(session_name("linked"));
        fs::write(&log, omp_text("linked", tokens)).unwrap();
        tree.drawn.place_log("experiments_linked", log, tokens);
    }
    if chance(seed, 43) {
        tree.drawn.feature("checkout_blocked_kind");
        let repo = tree.dir("PM-Experiments/checkout-blocked");
        fs::create_dir_all(repo.join(".git")).unwrap();
        let kind = tree.dir("PM-Experiments/checkout-blocked/codex");
        deny(&kind);
        tree.drawn.place("checkout_blocked_kind", kind);
    }
    if chance(seed, 44) {
        tree.drawn.feature("root_behind_door");
        let sessions = tree.dir("PM-Experiments/door/codex/sessions");
        let tokens = tree.tokens();
        let log = sessions.join(rollout_name("door"));
        fs::write(&log, codex_text_with("door", "gpt-6.1-sol", LOG_STAMP, tokens)).unwrap();
        tree.drawn.place_log("root_behind_door", log, tokens);
    }
    fs::create_dir_all(home.join("PM-Experiments/perm/inner")).unwrap();
    tree.drawn
}

pub fn bulk(home: &Path, count: usize) {
    let day = home.join(".codex/sessions/2026/06/15");
    fs::create_dir_all(&day).unwrap();
    for index in 0..count {
        let name = format!("bulk{index}");
        let tokens = 1000 + i64::try_from(index).unwrap_or(0);
        fs::write(
            day.join(rollout_name(&name)),
            codex_text_with(&name, "gpt-6.1-sol", LOG_STAMP, tokens),
        )
        .unwrap();
    }
}

pub fn mutate(home: &Path, seed: u64, pass: u32, kind: &str) -> Vec<String> {
    if kind == "quiet" {
        return vec!["nothing".to_string()];
    }
    let mut changes = Vec::new();
    let slot = 100 + u64::from(pass) * 7;
    let choice = pick(seed, slot, 13);
    let target = format!("PM-Experiments/change-{pass}/run");
    match choice {
        0 => {
            let path = home.join(&target).join("omp/agent/sessions/-home");
            fs::create_dir_all(&path).unwrap();
            fs::write(
                path.join(session_name(&format!("add{pass}"))),
                omp_text(&format!("add{pass}"), 400 + i64::from(pass)),
            )
            .unwrap();
            changes.push(format!("add {target}"));
        }
        1 => {
            let day = home.join(".codex/sessions/2026/06/15");
            let path = day.join(rollout_name(&format!("gone{pass}")));
            if path.exists() {
                fs::remove_file(&path).unwrap();
            } else {
                let tokens = 420 + i64::from(pass);
                fs::write(
                    &path,
                    codex_text_with(&format!("gone{pass}"), "gpt-6.1-sol", LOG_STAMP, tokens),
                )
                .unwrap();
            }
            changes.push(format!("toggle {}", path.display()));
        }
        2 => {
            let source = home.join(&target).join("omp/agent/sessions/-home");
            fs::create_dir_all(&source).unwrap();
            fs::write(
                source.join(session_name(&format!("rename{pass}"))),
                omp_text(&format!("rename{pass}"), 440 + i64::from(pass)),
            )
            .unwrap();
            let renamed = home.join(format!("PM-Experiments/renamed-{pass}"));
            let _ = fs::remove_dir_all(&renamed);
            fs::rename(home.join(&target), &renamed).unwrap();
            changes.push(format!("rename {target}"));
        }
        3 => {
            let source = home.join(&target).join("codex/sessions");
            fs::create_dir_all(&source).unwrap();
            fs::write(
                source.join(rollout_name(&format!("move{pass}"))),
                codex_text_with(&format!("move{pass}"), "gpt-6.1-sol", LOG_STAMP, 460 + i64::from(pass)),
            )
            .unwrap();
            let destination = home.join("PM-Experiments/moved-to");
            fs::create_dir_all(&destination).unwrap();
            let _ = fs::remove_dir_all(destination.join("carried"));
            fs::rename(home.join(&target), destination.join("carried")).unwrap();
            changes.push(format!("move {target}"));
        }
        4 => {
            let log = home.join(".codex/sessions/2026/06/15/rollout-2026-06-15T12-00-00-own.jsonl");
            let current = fs::read_to_string(&log).unwrap();
            let next = if current.contains("\"id\":\"own\"") {
                current.replace("\"id\":\"own\"", "\"id\":\"0wn\"")
            } else {
                current.replace("\"id\":\"0wn\"", "\"id\":\"own\"")
            };
            fs::write(&log, next).unwrap();
            changes.push("replace same size".to_string());
        }
        5 => {
            let folder = home.join(&target);
            fs::create_dir_all(&folder).unwrap();
            let when = fs::metadata(&folder).unwrap().modified().unwrap();
            fs::write(folder.join("late.txt"), "late\n").unwrap();
            put_back_modified_time(&folder, when);
            changes.push(format!("restore mtime of {target}"));
        }
        6 => {
            let folder = home.join("PM-Experiments/perm");
            fs::create_dir_all(folder.join("inner")).unwrap();
            if pass < 4 && drawn(seed, slot + 1) & 1 == 1 {
                deny(&folder);
                changes.push("deny PM-Experiments/perm".to_string());
            } else {
                allow(&folder);
                changes.push("allow PM-Experiments/perm".to_string());
            }
        }
        7 => {
            let repo = home.join(&target);
            fs::create_dir_all(&repo).unwrap();
            let marker = repo.join(".git");
            if marker.exists() {
                fs::remove_dir_all(&marker).unwrap();
                changes.push(format!("unmake checkout {target}"));
            } else {
                fs::create_dir_all(&marker).unwrap();
                fs::write(marker.join("HEAD"), "ref: refs/heads/main\n").unwrap();
                changes.push(format!("make checkout {target}"));
            }
        }
        8 => {
            let folder = home.join(&target);
            fs::create_dir_all(folder.join("one")).unwrap();
            fs::create_dir_all(folder.join("two")).unwrap();
            fs::write(
                folder.join("one").join(session_name(&format!("two-changes{pass}"))),
                omp_text("two", 480 + i64::from(pass)),
            )
            .unwrap();
            fs::write(folder.join("two").join("note.txt"), "x\n").unwrap();
            changes.push(format!("two changes in {target}"));
        }
        9 => {
            let share = home.join("PM-Experiments/flap/p/q/share");
            if share.exists() {
                if pass < 4 && drawn(seed, slot + 2) & 1 == 1 {
                    deny(&share);
                    changes.push("deny share".to_string());
                } else {
                    allow(&share);
                    changes.push("allow share".to_string());
                }
            } else {
                changes.push("nothing".to_string());
            }
            let folder = home.join("PM-Experiments/flap/p/q");
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join(format!("note-{pass}")), "x\n").unwrap();
        }
        11 => {
            let log = home.join(".codex/sessions/2026/06/15/rollout-2026-06-15T12-00-00-own.jsonl");
            let mut text = fs::read_to_string(&log).unwrap();
            text.push_str(&codex_text_with(
                "grown",
                "gpt-6.1-sol",
                LOG_STAMP,
                900 + i64::from(pass),
            ));
            fs::write(&log, text).unwrap();
            changes.push("grow the own log".to_string());
        }
        12 => {
            let share = home.join("PM-Experiments/flap/p/q/share");
            fs::create_dir_all(share.join("run-new/deeper")).unwrap();
            allow(&share);
            let tokens = 920 + i64::from(pass);
            let log = share.join("run-new/deeper").join(session_name(&format!("back{pass}")));
            fs::write(&log, omp_text(&format!("back{pass}"), tokens)).unwrap();
            changes.push("the share comes back with a log".to_string());
        }
        _ => {
            changes.push("nothing".to_string());
        }
    }
    if pass == 2 && home.join("PM-Experiments/door").is_dir() {
        deny(&home.join("PM-Experiments/door"));
        changes.push("deny PM-Experiments/door".to_string());
    }
    if pass == 4 {
        allow(&home.join("PM-Experiments/perm"));
        allow(&home.join("PM-Experiments/flap/p/q/share"));
        allow(&home.join("PM-Experiments/door"));
    }
    changes
}

#[cfg(unix)]
fn put_back_modified_time(folder: &Path, when: std::time::SystemTime) {
    if let Ok(file) = fs::File::open(folder) {
        let _ = file.set_modified(when);
    }
}

#[cfg(windows)]
fn put_back_modified_time(folder: &Path, when: std::time::SystemTime) {
    use std::os::windows::fs::OpenOptionsExt;
    let opened = fs::OpenOptions::new()
        .access_mode(0x0100)
        .custom_flags(0x0200_0000)
        .open(folder);
    if let Ok(file) = opened {
        let _ = file.set_modified(when);
    }
}

#[cfg(not(any(unix, windows)))]
fn put_back_modified_time(_folder: &Path, _when: std::time::SystemTime) {}
