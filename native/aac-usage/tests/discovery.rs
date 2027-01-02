use aac_usage::discover::{self, Env};
use aac_usage::protocol::{self, Request};
use serde_json::{Map, Value, json};
use std::fs;
use std::path::{Path, PathBuf};

const AT: &str = "2026-10-01T15:05:00Z";

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn codex_rollout(session: &str, input: u64) -> String {
    [
        json!({"timestamp": AT, "type": "session_meta", "payload": {"id": session, "model_provider": "openai", "cwd": "/home/u/proj"}}),
        json!({"timestamp": AT, "type": "turn_context", "payload": {"model": "gpt-6.1-sol"}}),
        json!({"timestamp": AT, "type": "event_msg", "payload": {"type": "token_count", "info": {
            "total_token_usage": {"input_tokens": input, "cached_input_tokens": 0, "output_tokens": 10},
            "last_token_usage": {"input_tokens": input, "cached_input_tokens": 0, "output_tokens": 10}}}}),
    ]
    .iter()
    .map(|v| v.to_string())
    .collect::<Vec<_>>()
    .join("\n")
        + "\n"
}

fn claude_line(id: &str, session: &str, cwd: &str) -> String {
    json!({"type": "assistant", "timestamp": AT, "sessionId": session, "cwd": cwd, "requestId": format!("r-{id}"),
        "message": {"id": id, "model": "claude-opus-5-5", "usage": {"input_tokens": 100, "output_tokens": 20}}})
    .to_string()
        + "\n"
}

fn request(kinds: &[&str]) -> Request {
    protocol::parse_request(
        json!({"kinds": kinds, "minDateMs": 1_790_000_000_000u64, "deadlineMs": 60_000})
            .to_string()
            .as_bytes(),
    )
    .unwrap()
}

fn env(home: &Path) -> Env {
    Env::from([
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        ("PATH".to_string(), String::new()),
    ])
}

fn events(answer: &Value, kind: &str) -> u64 {
    answer["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["k"] == kind)
        .map(|r| r["n"].as_u64().unwrap())
        .sum()
}

fn origins(answer: &Value, kind: &str) -> Vec<(String, u64)> {
    let mut list: Vec<(String, u64)> = answer["discovery"]["kinds"][kind]["roots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["origin"].as_str().unwrap().to_string(),
                r["counts"]["filesFound"].as_u64().unwrap(),
            )
        })
        .collect();
    list.sort();
    list
}

#[test]
fn installs_refreshes_and_logs_without_usage_never_move_freshness() {
    use std::io::Write;
    use std::time::{Duration, UNIX_EPOCH};

    let at = aac_usage::util::iso_ms(AT).unwrap();
    let set_mtime = |path: &Path, millis: i64| {
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_millis(millis as u64)))
            .unwrap();
    };
    for (kind, log_dir, filename, auth, settings, line) in [
        (
            "claude",
            "projects/project",
            "fixture.jsonl",
            ".credentials.json",
            "settings.json",
            claude_line("m1", "s1", "/home/u/proj"),
        ),
        (
            "codex",
            "sessions/2026/10/01",
            "rollout-2026-10-01T15-00-00-fixture.jsonl",
            "auth.json",
            "config.toml",
            codex_rollout("s1", 100),
        ),
    ] {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let tool_home = h.join(format!(".{kind}"));
        let log = tool_home.join(log_dir).join(filename);
        write(&log, &line);
        set_mtime(&log, at);

        for name in [auth, settings, "token.json"] {
            let file = tool_home.join(name);
            write(&file, "{}");
            let replacement = file.with_extension("tmp");
            write(&replacement, "{\"fixture\":true}");
            fs::rename(replacement, file).unwrap();
        }

        let scan = || protocol::scan(&request(&[kind]), h, &env(h));
        let idle = scan();
        assert_eq!(events(&idle, kind), 1, "{kind}");
        assert_eq!(
            idle["discovery"]["kinds"][kind]["freshness"],
            json!({"state":"current","newestDataMs":at,"newestActivityMs":at,"activityComplete":true}),
            "{kind}",
        );

        fs::OpenOptions::new()
            .append(true)
            .open(&log)
            .unwrap()
            .write_all(b"{}\n")
            .unwrap();
        let grown_at = at + 3_600_000;
        set_mtime(&log, grown_at);
        let grown = scan();
        assert_eq!(
            grown["discovery"]["kinds"][kind]["freshness"],
            json!({"state":"current","newestDataMs":at,"newestActivityMs":at,"activityComplete":true}),
            "{kind}",
        );

        let new = log.with_file_name("rollout-2026-10-01T17-00-00-new.jsonl");
        write(&new, "{}\n");
        let new_at = grown_at + 3_600_000;
        set_mtime(&new, new_at);
        let added = scan();
        assert_eq!(events(&added, kind), 1, "{kind}");
        if kind == "codex" {
            assert_eq!(
                added["discovery"]["kinds"][kind]["freshness"],
                json!({"state":"unknown","newestDataMs":at,"newestActivityMs":at,"activityComplete":false}),
                "{kind}",
            );
        } else {
            assert_eq!(
                added["discovery"]["kinds"][kind]["freshness"],
                json!({"state":"current","newestDataMs":at,"newestActivityMs":at,"activityComplete":true}),
                "{kind}",
            );
        }
    }
}

#[test]
fn codex_reads_archived_sessions_of_every_home() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write(
        &h.join(".codex/sessions/2026/10/01/rollout-2026-10-01T15-00-00-aaaaaaaa-0000-0000-0000-000000000001.jsonl"),
        &codex_rollout("s1", 100),
    );
    write(
        &h.join(".codex/archived_sessions/rollout-2026-10-01T15-00-00-aaaaaaaa-0000-0000-0000-000000000002.jsonl"),
        &codex_rollout("s2", 200),
    );
    let answer = protocol::scan(&request(&["codex"]), h, &env(h));
    assert_eq!(events(&answer, "codex"), 2);
    assert_eq!(
        origins(&answer, "codex"),
        vec![("default".into(), 1), ("default".into(), 1)]
    );
}

#[test]
fn signature_homes_are_found_by_what_they_hold_not_their_name() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write(&h.join(".codex-lean-b/config.toml"), "");
    write(
        &h.join(
            ".codex-lean-b/archived_sessions/rollout-2026-10-01T15-00-00-bbbbbbbb-0000-0000-0000-000000000001.jsonl",
        ),
        &codex_rollout("lean-1", 300),
    );
    write(&h.join("codex-work/auth.json"), "{}");
    write(
        &h.join(
            "codex-work/sessions/2026/10/01/rollout-2026-10-01T15-00-00-bbbbbbbb-0000-0000-0000-000000000002.jsonl",
        ),
        &codex_rollout("lean-2", 300),
    );
    write(&h.join(".claude-relogin/settings.json"), "{}");
    write(&h.join(".claude-relogin/shell-snapshots/snapshot.sh"), "");
    write(&h.join(".qoder/settings.json"), "{}");
    write(&h.join(".qoder/session-env/x"), "");
    write(
        &h.join(".qoder/projects/p/q.jsonl"),
        &claude_line("q1", "q", "/home/u/p"),
    );
    write(&h.join(".qwen/settings.json"), "{}");
    write(&h.join(".qwen/todos/x.json"), "{}");
    write(
        &h.join(".qwen/projects/p/w.jsonl"),
        &claude_line("w1", "w", "/home/u/p"),
    );
    write(
        &h.join(".claude-relogin/projects/p/a.jsonl"),
        &claude_line("m1", "c1", "/home/u/p"),
    );
    write(&h.join(".muse-like/sessions/x.jsonl"), &codex_rollout("no", 1));
    write(&h.join("node_modules/config.toml"), "");
    write(
        &h.join("node_modules/sessions/rollout-2026-10-01T15-00-00-cccccccc-0000-0000-0000-000000000001.jsonl"),
        &codex_rollout("nm", 1),
    );
    write(&h.join("PM-Experiments/config.toml"), "");
    write(
        &h.join("PM-Experiments/sessions/rollout-2026-10-01T15-00-00-cccccccc-0000-0000-0000-000000000002.jsonl"),
        &codex_rollout("pm", 1),
    );
    let (codex, claude, limit) = discover::signature_homes(h);
    assert!(limit.is_none());
    let names = |list: &[PathBuf]| {
        list.iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&codex), vec![".codex-lean-b", "codex-work"]);
    assert_eq!(names(&claude), vec![".claude-relogin"]);
    let answer = protocol::scan(&request(&["codex", "claude"]), h, &env(h));
    assert_eq!(events(&answer, "codex"), 2);
    assert_eq!(events(&answer, "claude"), 1);
    assert!(origins(&answer, "codex").contains(&("signature".into(), 1)));
}

#[cfg(unix)]
#[test]
fn unix_symlinks_a_signature_home_linked_out_of_home_is_never_entered() {
    let home = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    write(&outside.path().join("config.toml"), "");
    write(
        &outside
            .path()
            .join("sessions/rollout-2026-10-01T15-00-00-dddddddd-0000-0000-0000-000000000001.jsonl"),
        &codex_rollout("out", 1),
    );
    std::os::unix::fs::symlink(outside.path(), home.path().join(".codex-mount")).unwrap();
    assert!(discover::signature_homes(home.path()).0.is_empty());
}

#[test]
fn t3_instance_homes_come_from_settings_whatever_their_folder() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write(
        &h.join(".t3/userdata/settings.json"),
        &json!({"providerInstances": {
            "claude_x": {"driver": "claudeAgent", "enabled": false, "config": {"homePath": "~/work/claude-x"}},
            "codex_y": {"driver": "codex", "config": {"homePath": "~/.codex", "shadowHomePath": "~/shadows/y"}},
            "omp": {"driver": "acpRegistry", "config": {"commandPath": "/usr/local/bin/omp", "commandArgs": ["--mode", "acp", "--session-dir", "~/omp-runs"]}},
        }})
        .to_string(),
    );
    write(
        &h.join("work/claude-x/projects/p/a.jsonl"),
        &claude_line("m1", "c1", "/w"),
    );
    write(
        &h.join("shadows/y/sessions/rollout-2026-10-01T15-00-00-eeeeeeee-0000-0000-0000-000000000001.jsonl"),
        &codex_rollout("t3", 5),
    );
    write(&h.join("omp-runs/2026-10-01T15-00_uuid.jsonl"), &(json!({"type": "message", "timestamp": AT, "message": {"role": "assistant", "model": "m", "usage": {"input": 1, "output": 2, "cacheRead": 0, "cacheWrite": 0}}}).to_string() + "\n"));
    let answer = protocol::scan(&request(&["claude", "codex", "omp"]), h, &env(h));
    assert_eq!(events(&answer, "claude"), 1);
    assert_eq!(events(&answer, "codex"), 1);
    assert_eq!(events(&answer, "omp"), 1);
    assert!(origins(&answer, "omp").contains(&("tool_config".into(), 1)));
    let instances = discover::t3_instances(h);
    assert!(!discover::installed_signals(h, &env(h), "claude", &instances).contains(&"t3_instance"));
    assert!(discover::installed_signals(h, &env(h), "codex", &instances).contains(&"t3_instance"));
}

#[test]
fn env_vars_add_their_homes_beside_the_defaults() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write(&h.join("alt-claude/projects/p/a.jsonl"), &claude_line("m1", "c1", "/w"));
    write(&h.join(".claude/projects/p/b.jsonl"), &claude_line("m2", "c2", "/w"));
    write(
        &h.join("alt-codex/sessions/rollout-2026-10-01T15-00-00-ffffffff-0000-0000-0000-000000000001.jsonl"),
        &codex_rollout("e1", 5),
    );
    write(&h.join("xdg/claude/projects/p/c.jsonl"), &claude_line("m3", "c3", "/w"));
    let mut e = env(h);
    e.insert(
        "CLAUDE_CONFIG_DIR".into(),
        h.join("alt-claude").to_string_lossy().into_owned(),
    );
    e.insert("CODEX_HOME".into(), h.join("alt-codex").to_string_lossy().into_owned());
    e.insert("XDG_CONFIG_HOME".into(), h.join("xdg").to_string_lossy().into_owned());
    let answer = protocol::scan(&request(&["claude", "codex"]), h, &e);
    assert_eq!(events(&answer, "claude"), 3);
    assert_eq!(events(&answer, "codex"), 1);
    assert!(origins(&answer, "codex").contains(&("env".into(), 1)));
}

#[test]
fn aac_profile_homes_are_read() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write(
        &h.join(
            ".ccs/codex-instances/work/sessions/rollout-2026-10-01T15-00-00-abababab-0000-0000-0000-000000000001.jsonl",
        ),
        &codex_rollout("ccs", 5),
    );
    write(
        &h.join(".ccs/instances/acct/projects/p/a.jsonl"),
        &claude_line("m1", "c1", "/w"),
    );
    let answer = protocol::scan(&request(&["claude", "codex"]), h, &env(h));
    assert_eq!(events(&answer, "codex"), 1);
    assert_eq!(events(&answer, "claude"), 1);
    assert!(origins(&answer, "codex").contains(&("ccs_instance".into(), 1)));
}

#[test]
fn a_copy_in_another_home_counts_once() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let name = "rollout-2026-10-01T15-00-00-12121212-0000-0000-0000-000000000001.jsonl";
    write(&h.join(".codex/sessions").join(name), &codex_rollout("same", 7));
    write(&h.join(".codex-lean/config.toml"), "");
    write(
        &h.join(".codex-lean/archived_sessions").join(name),
        &codex_rollout("same", 7),
    );
    let answer = protocol::scan(&request(&["codex"]), h, &env(h));
    assert_eq!(events(&answer, "codex"), 1);
}

#[test]
fn installed_without_logs_is_told_apart_from_not_installed() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    fs::create_dir_all(h.join(".claude")).unwrap();
    let answer = protocol::scan(&request(&["claude", "codex"]), h, &env(h));
    assert_eq!(answer["kinds"]["claude"]["state"], "not_installed");
    assert_eq!(answer["discovery"]["kinds"]["claude"]["installed"], true);
    assert_eq!(answer["discovery"]["kinds"]["claude"]["signals"], json!(["home"]));
    assert_eq!(answer["discovery"]["kinds"]["codex"]["installed"], false);
}

#[test]
fn tools_without_a_reader_are_reported_where_present() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write(&h.join(".cursor/projects/p/sdk-agent-store/x/agents/a/store.db"), "");
    write(
        &h.join(".gemini/tmp/proj/chats/session-2026-10-01T15-00-ab.jsonl"),
        "{}\n",
    );
    write(&h.join(".local/share/opencode/storage/message/s/m.json"), "{}");
    write(
        &h.join(".t3/userdata/settings.json"),
        &json!({"providerInstances": {"fx": {"driver": "fx", "config": {}}}}).to_string(),
    );
    let mut r = request(&["claude"]);
    r.presence = true;
    let answer = protocol::scan(&r, h, &env(h));
    let tools = &answer["discovery"]["tools"];
    assert_eq!(tools["cursor"]["cause"], "no_local_usage_records");
    assert_eq!(tools["cursor"]["counts"]["filesFound"], 1);
    assert_eq!(tools["gemini-cli"]["counts"]["filesFound"], 1);
    assert_eq!(tools["opencode"]["counts"]["filesFound"], 1);
    assert_eq!(tools["fx"]["signals"], json!(["t3_instance"]));
    assert!(tools.get("kimi").is_none() && tools.get("grok").is_none() && tools.get("pi").is_none());
}

#[test]
fn another_profile_beside_home_is_never_read() {
    let parent = tempfile::tempdir().unwrap();
    let mine = parent.path().join("me");
    let theirs = parent.path().join("someone");
    write(
        &theirs.join(".codex/sessions/rollout-2026-10-01T15-00-00-34343434-0000-0000-0000-000000000001.jsonl"),
        &codex_rollout("theirs", 9),
    );
    fs::create_dir_all(&mine).unwrap();
    let answer = protocol::scan(&request(&["codex"]), &mine, &env(&mine));
    assert_eq!(events(&answer, "codex"), 0);
    assert_eq!(answer["kinds"]["codex"]["state"], "not_installed");
}

#[test]
fn roots_travel_as_digests_never_paths() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write(&h.join(".codex-secret-project/config.toml"), "");
    write(
        &h.join(
            ".codex-secret-project/sessions/rollout-2026-10-01T15-00-00-56565656-0000-0000-0000-000000000001.jsonl",
        ),
        &codex_rollout("x", 1),
    );
    let mut r = request(&["codex"]);
    r.presence = true;
    let text = protocol::scan(&r, h, &env(h)).to_string();
    assert!(!text.contains("secret-project"));
    assert!(!text.contains(&h.to_string_lossy().into_owned()));
    let id = discover::root_id("codex", "signature", &h.join(".codex-secret-project/sessions"), h);
    assert_eq!(id.len(), 16);
    assert_eq!(
        discover::tilde(&h.join("a/b"), h),
        format!("~{}a{}b", std::path::MAIN_SEPARATOR, std::path::MAIN_SEPARATOR)
    );
}

#[test]
fn sessions_carry_their_full_hash_and_reported_cwd_unless_capture_is_off() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let cwd = h.join("code/proj").to_string_lossy().into_owned();
    write(
        &h.join(".claude/projects/p/a.jsonl"),
        &claude_line("m1", "sess-1", &cwd),
    );
    let answer = protocol::scan(&request(&["claude"]), h, &env(h));
    let key = aac_usage::util::session_key("claude", Some("sess-1")).unwrap();
    let entry = &answer["sessions"][&key];
    assert_eq!(
        entry["hash"],
        aac_usage::util::session_hash("claude", Some("sess-1")).unwrap()
    );
    assert_eq!(
        entry["cwd"]["path"],
        format!("~{}code{}proj", std::path::MAIN_SEPARATOR, std::path::MAIN_SEPARATOR)
    );
    assert_eq!(entry["cwd"]["identitySource"], "inferred_cwd");
    assert_eq!(entry["cwd"]["confidence"], "inferred");
    assert!(!answer.to_string().contains("sess-1"));
    let mut off = request(&["claude"]);
    off.cwd = false;
    assert_eq!(protocol::scan(&off, h, &env(h))["sessions"][&key]["cwd"], Value::Null);
}

#[test]
fn messages_are_sent_once_per_line_across_scans() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let file = h.join(".claude/projects/p/a.jsonl");
    write(&file, &claude_line("m1", "s", "/w"));
    let scan = |prints: &Map<String, Value>| {
        let mut r = request(&["claude"]);
        r.messages = true;
        r.fingerprints = prints.clone();
        protocol::scan(&r, h, &env(h))
    };
    let first = scan(&Map::new());
    assert_eq!(first["messages"].as_array().unwrap().len(), 1);
    let prints = Map::from_iter([("claude".to_string(), first["kinds"]["claude"]["fingerprints"].clone())]);
    assert_eq!(scan(&prints)["messages"].as_array().unwrap().len(), 0);
    fs::write(&file, claude_line("m1", "s", "/w") + &claude_line("m2", "s", "/w")).unwrap();
    let appended = scan(&prints);
    assert_eq!(appended["messages"].as_array().unwrap().len(), 1);
    assert_eq!(events(&appended, "claude"), 2);
}

#[test]
fn requests_with_unknown_fields_or_records_mode_are_refused() {
    assert!(protocol::parse_request(br#"{"kinds":["codex"],"minDateMs":0,"paths":["/"]}"#).is_err());
    assert!(protocol::parse_request(br#"{"kinds":["codex"],"minDateMs":0,"zcodeRecords":true}"#).is_err());
    assert!(protocol::parse_request(br#"{"kinds":["gemini-cli"],"minDateMs":0}"#).is_err());
    let version = protocol::version_json();
    assert_eq!(version["name"], "aac-usage-scan");
    assert_eq!(version["protocol"], protocol::PROTOCOL);
}

#[test]
fn a_transcript_past_260_characters_is_read() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write(&h.join(".claude-t3/acct/settings.json"), "{}");
    let mut file = h.join(".claude-t3/acct/projects");
    for part in 0..3 {
        file = file.join(format!(
            "C--Users-x-{part}-{}",
            "very-long-project-folder-name-".repeat(4)
        ));
    }
    let file = file.join("ad66e34b-f9d0-4c32-89b2-2cc98c95b583.jsonl");
    assert!(file.components().all(|c| c.as_os_str().len() < 255));
    assert!(file.to_string_lossy().len() > 300);
    write(&file, &claude_line("m-long", "long", "/w"));
    let answer = protocol::scan(&request(&["claude"]), h, &env(h));
    assert_eq!(events(&answer, "claude"), 1);
}

#[test]
fn plain_files_in_home_do_not_count_against_the_signature_folder_limit() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    for n in 0..600 {
        fs::write(h.join(format!("000-plain-{n:04}.txt")), "x").unwrap();
    }
    write(&h.join("z-claude-home/.claude.json"), "{}");
    write(
        &h.join("z-claude-home/projects/p/a.jsonl"),
        &claude_line("m-plain-1", "c-plain", "/home/u/p"),
    );
    write(&h.join("z-codex-home/config.toml"), "");
    write(
        &h.join("z-codex-home/sessions/rollout-2026-10-01T15-00-00-11111111-0000-0000-0000-000000000001.jsonl"),
        &codex_rollout("plain-codex", 150),
    );
    #[cfg(unix)]
    {
        let outside = tempfile::tempdir().unwrap();
        write(&outside.path().join("config.toml"), "");
        write(
            &outside
                .path()
                .join("sessions/rollout-2026-10-01T15-00-00-22222222-0000-0000-0000-000000000002.jsonl"),
            &codex_rollout("outside-codex", 99),
        );
        std::os::unix::fs::symlink(outside.path(), h.join("000-ext-link")).unwrap();
        std::os::unix::fs::symlink(h.join("000-plain-0000.txt"), h.join("000-file-link")).unwrap();
        write(&h.join("nested/inner-codex/config.toml"), "");
        write(
            &h.join(
                "nested/inner-codex/sessions/rollout-2026-10-01T15-00-00-33333333-0000-0000-0000-000000000003.jsonl",
            ),
            &codex_rollout("linked-codex", 175),
        );
        std::os::unix::fs::symlink(h.join("nested/inner-codex"), h.join("z-linked-codex")).unwrap();
    }
    let (codex, claude, limit) = discover::signature_homes(h);
    assert_eq!(limit, None, "plain files must not trigger the folder limit");
    assert!(codex.contains(&h.join("z-codex-home")), "{codex:?}");
    #[cfg(unix)]
    assert!(codex.contains(&h.join("z-linked-codex")), "{codex:?}");
    assert_eq!(claude, vec![h.join("z-claude-home")]);

    let answer = protocol::scan(&request(&["claude", "codex"]), h, &env(h));
    for kind in ["claude", "codex"] {
        assert_eq!(answer["kinds"][kind]["state"], "ok", "{kind}: {answer}");
        assert!(answer["kinds"][kind].get("partial").is_none(), "{kind}: {answer}");
        assert!(answer["kinds"][kind].get("searchLimit").is_none(), "{kind}: {answer}");
        assert_eq!(
            answer["discovery"]["kinds"][kind]["freshness"]["activityComplete"], true,
            "{kind}: {answer}"
        );
    }
    assert_eq!(events(&answer, "claude"), 1);
    #[cfg(unix)]
    assert_eq!(events(&answer, "codex"), 2);
    #[cfg(not(unix))]
    assert_eq!(events(&answer, "codex"), 1);
}

#[cfg(unix)]
#[test]
fn an_in_home_link_under_a_symlinked_ancestor_is_still_a_home() {
    let real = tempfile::tempdir().unwrap();
    let alias = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(real.path(), alias.path().join("home")).unwrap();
    let h = alias.path().join("home");
    write(&h.join("nest/codex-ish/config.toml"), "");
    write(
        &h.join("nest/codex-ish/sessions/rollout-2026-10-01T15-00-00-44444444-0000-0000-0000-000000000004.jsonl"),
        &codex_rollout("alias-codex", 175),
    );
    std::os::unix::fs::symlink(h.join("nest/codex-ish"), h.join("linked-codex")).unwrap();
    let (codex, claude, limit) = discover::signature_homes(&h);
    assert_eq!(limit, None);
    assert_eq!(codex, vec![h.join("linked-codex")], "the link points inside the home");
    assert!(claude.is_empty());
}

#[cfg(unix)]
fn rev2_alias_home() -> (tempfile::TempDir, tempfile::TempDir, PathBuf, PathBuf) {
    let real = tempfile::tempdir().unwrap();
    let alias = tempfile::tempdir().unwrap();
    let true_home = fs::canonicalize(real.path()).unwrap();
    std::os::unix::fs::symlink(&true_home, alias.path().join("home")).unwrap();
    let h = alias.path().join("home");
    write(&h.join("nest/codex-ish/config.toml"), "");
    write(
        &h.join("nest/codex-ish/sessions/rollout-2026-10-01T15-00-00-44444444-0000-0000-0000-000000000004.jsonl"),
        &codex_rollout("alias-codex", 175),
    );
    (real, alias, h, true_home)
}

#[cfg(unix)]
#[test]
fn rev2_a_link_written_by_the_real_name_of_the_home_is_inside_it() {
    let (_real, _alias, h, true_home) = rev2_alias_home();
    std::os::unix::fs::symlink(true_home.join("nest/codex-ish"), h.join("linked-codex")).unwrap();
    let (codex, _, _) = discover::signature_homes(&h);
    println!("REV2 real spelling: {codex:?}");
    assert_eq!(
        codex,
        vec![h.join("linked-codex")],
        "a link inside the home is inside the home"
    );
}

#[cfg(unix)]
#[test]
fn rev2_a_link_written_by_the_other_name_is_inside_a_home_given_by_its_real_name() {
    let (_real, _alias, h, true_home) = rev2_alias_home();
    std::os::unix::fs::symlink(h.join("nest/codex-ish"), h.join("linked-codex")).unwrap();
    let found = aac_usage::fsx::link_inside(&true_home.join("linked-codex"), &true_home);
    println!("REV2 other spelling: {found:?}");
    assert_eq!(found, Some(true_home.join("nest/codex-ish")));
}

#[cfg(unix)]
#[test]
fn rev2_a_relative_link_is_inside_a_home_behind_a_link_and_counts_once() {
    let (_real, _alias, h, true_home) = rev2_alias_home();
    std::os::unix::fs::symlink("nest/codex-ish", h.join("linked-codex")).unwrap();
    std::os::unix::fs::symlink(h.join("nest/codex-ish"), h.join("linked-again")).unwrap();
    let answer = protocol::scan(&request(&["codex"]), &h, &env(&h));
    println!("REV2 counted {} for {true_home:?}", events(&answer, "codex"));
    assert_eq!(events(&answer, "codex"), 1, "{answer}");
}

#[cfg(unix)]
#[test]
fn rev2_a_link_that_leaves_a_home_behind_a_link_is_not_read() {
    let (_real, alias, h, _true_home) = rev2_alias_home();
    let outside = alias.path().join("home-beside");
    write(&outside.join("config.toml"), "");
    write(
        &outside.join("sessions/rollout-2026-10-01T15-00-00-55555555-0000-0000-0000-000000000005.jsonl"),
        &codex_rollout("outside-codex", 99),
    );
    std::os::unix::fs::symlink(&outside, h.join("leaves-codex")).unwrap();
    std::os::unix::fs::symlink(&outside, h.join("nest/hop")).unwrap();
    std::os::unix::fs::symlink(h.join("nest/hop"), h.join("leaves-by-a-hop")).unwrap();
    let (codex, _, _) = discover::signature_homes(&h);
    assert_eq!(
        codex,
        vec![h.join("nest/codex-ish")],
        "the home inside is read and the three links that leave it are not"
    );
}

#[test]
fn more_than_512_folders_still_hit_the_signature_limit() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    #[cfg(unix)]
    let (plain_dirs, expected_total) = {
        let outside = tempfile::tempdir().unwrap();
        for n in 0..10 {
            std::os::unix::fs::symlink(outside.path(), h.join(format!("ext-link-{n:02}"))).unwrap();
        }
        fs::write(h.join("plain.txt"), "x").unwrap();
        for n in 0..10 {
            std::os::unix::fs::symlink(h.join("plain.txt"), h.join(format!("file-link-{n:02}"))).unwrap();
        }
        let target = h.join("dir-0000");
        fs::create_dir(&target).unwrap();
        for n in 0..5 {
            std::os::unix::fs::symlink(&target, h.join(format!("in-link-{n:02}"))).unwrap();
        }
        (510usize, 515usize)
    };
    #[cfg(not(unix))]
    let (plain_dirs, expected_total) = (515usize, 515usize);
    for n in 0..plain_dirs {
        fs::create_dir_all(h.join(format!("dir-{n:04}"))).unwrap();
    }
    let (_, _, limit) = discover::signature_homes(h);
    assert_eq!(limit, Some((discover::SIGNATURE_MAX_CHILDREN, expected_total)));
    let answer = protocol::scan(&request(&["codex"]), h, &env(h));
    assert_eq!(answer["kinds"]["codex"]["partial"], true, "{answer}");
    assert_eq!(
        answer["kinds"]["codex"]["searchLimit"],
        json!({"read": discover::SIGNATURE_MAX_CHILDREN, "found": expected_total}),
        "{answer}"
    );
    assert_eq!(
        answer["discovery"]["kinds"]["codex"]["freshness"]["activityComplete"], false,
        "{answer}"
    );
}

#[test]
fn a_cursor_with_no_chats_at_all_says_its_listing_was_whole() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    fs::create_dir_all(h.join(".cursor")).unwrap();
    let mut r = request(&["claude"]);
    r.presence = true;
    let tools = &protocol::scan(&r, h, &env(h))["discovery"]["tools"];
    assert_eq!(tools["cursor"]["installed"], true);
    assert_eq!(tools["cursor"]["counts"]["filesFound"], 0);
    assert_eq!(tools["cursor"]["listingWhole"], true, "{tools:?}");
}

#[test]
fn a_cursor_listing_cut_by_the_budget_is_not_a_whole_listing() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    fs::create_dir_all(h.join(".cursor/chats")).unwrap();
    let tools = discover::presence(h, &env(h), &[], std::time::Duration::ZERO);
    assert_eq!(tools["cursor"]["installed"], true);
    assert_eq!(tools["cursor"]["partial"], true);
    assert_ne!(tools["cursor"]["listingWhole"], true, "{tools:?}");
}

#[cfg(unix)]
#[test]
fn a_linked_cursor_chat_folder_is_not_a_whole_listing() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let elsewhere = tempfile::tempdir().unwrap();
    fs::create_dir_all(h.join(".cursor")).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), h.join(".cursor/chats")).unwrap();
    let mut r = request(&["claude"]);
    r.presence = true;
    let tools = &protocol::scan(&r, h, &env(h))["discovery"]["tools"];
    assert_eq!(tools["cursor"]["counts"]["filesFound"], 0);
    assert_ne!(tools["cursor"]["listingWhole"], true, "{tools:?}");
}

#[test]
fn a_cursor_chat_folder_that_is_no_folder_is_not_a_whole_listing() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    write(&h.join(".cursor/chats"), "");
    let tools = discover::presence(h, &env(h), &[], std::time::Duration::from_secs(3));
    assert_eq!(tools["cursor"]["installed"], true);
    assert_eq!(tools["cursor"]["counts"]["filesFound"], 0);
    assert_ne!(tools["cursor"]["listingWhole"], true, "{tools:?}");
}

#[cfg(unix)]
#[test]
fn a_cursor_home_nobody_may_look_into_is_not_a_whole_listing() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    fs::create_dir_all(h.join(".cursor/chats")).unwrap();
    fs::set_permissions(h.join(".cursor"), fs::Permissions::from_mode(0o000)).unwrap();
    let hidden = fs::metadata(h.join(".cursor/chats")).is_err();
    let tools = discover::presence(h, &env(h), &[], std::time::Duration::from_secs(3));
    fs::set_permissions(h.join(".cursor"), fs::Permissions::from_mode(0o700)).unwrap();
    println!("RESULT hidden-from-this-user {hidden}");
    assert_eq!(tools["cursor"]["installed"], true);
    assert_eq!(tools["cursor"]["listingWhole"] == true, !hidden, "{tools:?}");
}

#[ignore = "10,000 files: one lane, before and after"]
#[test]
fn ten_thousand_files_hold_the_presence_walk() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    fs::create_dir_all(h.join(".cursor")).unwrap();
    for n in 0..10_000u32 {
        write(&h.join(format!(".cursor/projects/p{}/x{n}.db", n % 64)), "");
    }
    let started = std::time::Instant::now();
    let tools = discover::presence(h, &env(h), &[], std::time::Duration::from_secs(3));
    let spent = started.elapsed();
    let peak = fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|text| text.lines().find(|line| line.starts_with("VmHWM")).map(str::to_string))
        .unwrap_or_default();
    println!("RESULT 10k-files {spent:?} {} peak {peak}", tools["cursor"]["counts"]);
    assert_eq!(tools["cursor"]["counts"]["filesFound"], 0);
}

fn cursor_presence(home: &Path) -> Value {
    discover::presence(home, &env(home), &[], std::time::Duration::from_secs(3))
        .get("cursor")
        .cloned()
        .unwrap_or(Value::Null)
}

fn app_data(home: &Path) -> std::path::PathBuf {
    if cfg!(windows) {
        home.join("AppData/Roaming")
    } else if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        home.join(".config")
    }
}

#[test]
fn every_place_cursor_keeps_a_chat_counts_with_its_newest_time() {
    let day = std::time::Duration::from_secs(86_400);
    let newest = std::time::UNIX_EPOCH + day * 20_000;
    for place in [
        ".cursor/chats/p/c/store.db",
        ".cursor/chats/p/c/store.db-wal",
        ".cursor/acp-sessions/s/store.db",
        ".cursor/acp-sessions/s/store.db-wal",
        ".cursor/projects/p/agent-transcripts/one.jsonl",
        ".cursor/projects/p/agent-transcripts/one/one.jsonl",
        ".cursor/projects/p/agent-transcripts/one.txt",
        "APP/Cursor/User/globalStorage/state.vscdb",
        "APP/Cursor/User/globalStorage/state.vscdb-wal",
    ] {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let file = match place.strip_prefix("APP/") {
            Some(rest) => app_data(h).join(rest),
            None => h.join(place),
        };
        let older = h.join(".cursor/chats/old/c/store.db");
        for (path, at) in [(&older, newest - day), (&file, newest)] {
            write(path, "");
            fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(at)
                .unwrap();
        }
        let tool = cursor_presence(h);
        assert_eq!(tool["counts"]["filesFound"], 2, "{place}: {tool}");
        assert_eq!(tool["counts"]["newestMtime"], 20_000u64 * 86_400_000, "{place}: {tool}");
        assert_eq!(tool["listingWhole"], true, "{place}: {tool}");
    }
    let home = tempfile::tempdir().unwrap();
    write(&home.path().join(".cursor/projects/p/mcps/readme.md"), "");
    write(&app_data(home.path()).join("Cursor/User/settings.json"), "{}");
    let tool = cursor_presence(home.path());
    assert_eq!(tool["counts"]["filesFound"], 0, "{tool}");
    assert_eq!(tool["listingWhole"], true, "{tool}");
}

#[test]
fn a_folder_the_walk_steps_over_is_named_without_calling_the_listing_cut() {
    let home = tempfile::tempdir().unwrap();
    write(&home.path().join(".cursor/chats/test/c/store.db"), "");
    let tool = cursor_presence(home.path());
    assert_eq!(tool["counts"]["filesFound"], 0, "{tool}");
    assert_ne!(tool["listingWhole"], true, "{tool}");
    assert_ne!(tool["partial"], true, "{tool}");
}

#[cfg(unix)]
#[test]
fn a_link_hides_what_it_leads_to_unless_the_whole_cursor_home_is_behind_it() {
    let away = tempfile::tempdir().unwrap();
    write(&away.path().join("chats/p/c/store.db"), "");
    let link = |to: &Path, at: &Path| {
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(to, at).unwrap();
    };
    for (at, to, files, whole) in [
        (".cursor", away.path().to_path_buf(), 1, true),
        (".cursor", away.path().join("missing-drive"), 0, false),
        (".cursor/chats/p", away.path().join("chats/p"), 0, false),
        (
            ".cursor/chats/p/c/store.db",
            away.path().join("chats/p/c/store.db"),
            0,
            false,
        ),
    ] {
        let home = tempfile::tempdir().unwrap();
        fs::create_dir_all(app_data(home.path()).join("Cursor")).unwrap();
        link(&to, &home.path().join(at));
        let tool = cursor_presence(home.path());
        assert_eq!(tool["counts"]["filesFound"], files, "{at}: {tool}");
        assert_eq!(tool["listingWhole"] == true, whole, "{at}: {tool}");
        assert_ne!(tool["partial"], true, "{at}: {tool}");
    }
}
