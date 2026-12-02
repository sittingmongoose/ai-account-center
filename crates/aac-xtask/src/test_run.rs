//! Bun test bucket runner (`aac-xtask test fast|slow|all`), ported from
//! `scripts/run-test-bucket.js`. Selection, slow forcing, chunking, file-count
//! verification and the fast-file budget keep the JS runner's exact rules; Bun
//! stays the test runtime because the suites are TypeScript.

use std::collections::BTreeSet;
use std::error::Error;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const CANDIDATE_ROOTS: [&str; 3] = ["tests/unit", "tests/integration", "tests/npm"];
const FAST_FILE_BUDGET_MS: f64 = 1500.0;
const WINDOWS_COMMAND_LINE_CAP: usize = 7500;
const NODE_CLEANUP_TEST: &str = "tests/unit/shared/test-environment-cleanup.test.ts";

// Add a `.ts` test to `slowTests` when ANY of these apply:
//   1. It spawns a child process (CLI, bun test, node, gh, etc.).
//   2. It binds a port, starts a server, or talks to localhost.
//   3. It reads a real file from `dist/` or the repo root at runtime.
//   4. It waits on a timer > 500ms or a filesystem watcher.
//   5. A single run consistently takes > 1500ms on reference hardware.
// Tests that literally reference `dist/` in source are auto-forced slow by
// `reads_built_dist`. This list is the manual catch-all for `.ts` tests that
// meet the criteria above without the literal `dist/` string.
const SLOW_TESTS: &[&str] = &[
    "tests/unit/docker/dockerfile-lifecycle-scripts.test.ts",
    "tests/unit/docker/docker-hygiene.test.ts",
    // Reads package.json at the repo root.
    "tests/unit/foundation/npm-rust-files.test.ts",
    // Runs the memory measurement process and its fixture phases. (Deleted with
    // its script by dec02-aac-js-perf; selection below drops missing files.)
    "tests/unit/scripts/memory-budget.test.ts",
    "tests/unit/scripts/pre-commit.test.ts",
    // Spawns a node copy of tests/spec/inventory.mjs outside a checkout.
    "tests/unit/spec/inventory-needs-git.test.ts",
    // Spawns a bun child to prove the fixture home reaches it.
    "tests/unit/spec/m6-rust-fixture-home.test.ts",
    // Starts the device fixture proxy and a stub dashboard on loopback (TOOL-ISSUES row 38).
    "tests/unit/web-dashboard/device-fixture-proxy.test.ts",
    // Starts the native store server on loopback and reads the built store module (criteria 2-3):
    // in the mixed fast bucket it measured 1516ms against the 1500ms budget at release 59's gate.
    "tests/unit/web-server/status/status-store-off.test.ts",
    // Starts the native history store listener on loopback (criterion 2): in the mixed fast
    // bucket it measured 1505ms against the 1500ms budget at release 60's assembly checks.
    "tests/unit/store/store-native-routes.test.ts",
];

// CommonJS-heavy JS suites stay slow by default because many of them mutate
// module cache or process state. Opt them into `test:fast` only after they are
// proven stable in the mixed fast bucket.
const FAST_JS_TESTS: &[&str] = &[];

// Suites with sticky global mocks or strict wall-clock fixtures run alone; none remain today.
const ISOLATED_TESTS: &[&str] = &[];

fn is_test_file(name: &str) -> bool {
    // JS: /(\.test\.(c|m)?[jt]s|\.spec\.(c|m)?[jt]s|-test\.(c|m)?[jt]s)$/
    for marker in [".test.", ".spec.", "-test."] {
        if let Some(ext) = name.rsplit(marker).next()
            && name.contains(marker)
            && matches!(ext, "js" | "ts" | "cjs" | "cts" | "mjs" | "mts")
            && name.ends_with(&format!("{marker}{ext}"))
        {
            return true;
        }
    }
    false
}

fn collect_files(root: &Path, dir: &Path, files: &mut Vec<String>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let full = entry.path();
        if entry.file_type()?.is_dir() {
            collect_files(root, &full, files)?;
        } else if is_test_file(&entry.file_name().to_string_lossy()) {
            let rel = full
                .strip_prefix(root)?
                .to_string_lossy()
                .replace('\\', "/");
            files.push(rel);
        }
    }
    Ok(())
}

/// Every discovered test file under the candidate roots, sorted.
pub fn discovered_tests(root: &Path) -> Result<Vec<String>> {
    let mut files = Vec::new();
    for rel in CANDIDATE_ROOTS {
        collect_files(root, &root.join(rel), &mut files)?;
    }
    files.sort();
    Ok(files)
}

fn reads_built_dist(root: &Path, relative: &str) -> Result<bool> {
    Ok(fs::read_to_string(root.join(relative))?.contains("dist/"))
}

fn is_js_file(file: &str) -> bool {
    let ext = file.rsplit('.').next().unwrap_or("");
    matches!(ext, "js" | "cjs" | "mjs")
}

/// Whether `file` is forced into the slow bucket regardless of the manual list.
pub fn should_force_slow(root: &Path, file: &str) -> Result<bool> {
    if file.starts_with("tests/npm/") {
        return Ok(true);
    }
    if is_js_file(file) && !FAST_JS_TESTS.contains(&file) {
        return Ok(true);
    }
    reads_built_dist(root, file)
}

fn uses_bun_test_runner(root: &Path, relative: &str) -> Result<bool> {
    let source = fs::read_to_string(root.join(relative))?;
    if source.contains("bun:test") {
        return Ok(true);
    }
    // JS: /(^|[^\w.])(?:describe|it)\s*\(/m
    // The workspace regex has no unicode-perl, so classes are spelled out.
    let re = regex::Regex::new(r"(?m)(^|[^A-Za-z0-9_.])(describe|it)[ \t\r\n]*[(]")?;
    Ok(re.is_match(&source))
}

/// The full slow set: the manual list plus every force-slow discovered file.
/// Manual entries naming a file that is no longer on disk are dropped, so a
/// bucket never selects a missing path (a sibling bundle may delete the
/// suite, as dec02-aac-js-perf did with memory-budget.test.ts).
pub fn slow_set(root: &Path) -> Result<BTreeSet<String>> {
    let discovered = discovered_tests(root)?;
    let mut set: BTreeSet<String> = SLOW_TESTS
        .iter()
        .map(|s| (*s).to_owned())
        .filter(|s| discovered.contains(s))
        .collect();
    for file in discovered {
        if should_force_slow(root, &file)? {
            set.insert(file);
        }
    }
    Ok(set)
}

/// Files selected for bucket `name` (`slow` or anything else for fast).
pub fn select_bucket(root: &Path, name: &str) -> Result<Vec<String>> {
    let slow = slow_set(root)?;
    if name == "slow" {
        Ok(slow.into_iter().collect())
    } else {
        Ok(discovered_tests(root)?
            .into_iter()
            .filter(|f| !slow.contains(f))
            .collect())
    }
}

fn to_bun_test_path(relative: &str) -> String {
    if relative.starts_with("./")
        || relative.starts_with("../")
        || Path::new(relative).is_absolute()
    {
        relative.to_owned()
    } else {
        format!("./{relative}")
    }
}

// On Windows `bun` is spawned through cmd.exe, which caps a command line at
// 8191 characters; a large shared group overflows that cap and cmd refuses to
// run any of it (tool-issue 56). Split the test paths into chunks whose quoted
// command line stays well under the cap. Other platforms never spawn through
// a shell, so the group never splits there and keeps its single-run output.
fn command_line_limit_chars() -> f64 {
    if cfg!(windows) {
        WINDOWS_COMMAND_LINE_CAP as f64
    } else {
        f64::INFINITY
    }
}

fn chunk_by_command_line_length(paths: &[String], max_chars: f64) -> Vec<Vec<String>> {
    let mut chunks = Vec::new();
    let mut current: Vec<String> = Vec::new();
    let mut length = 0usize;
    for test_path in paths {
        // './' prefix (to_bun_test_path), one separator space and two quotes.
        let cost = test_path.len() + 5;
        if !current.is_empty() && (length + cost) as f64 > max_chars {
            chunks.push(std::mem::take(&mut current));
            length = 0;
        }
        current.push(test_path.clone());
        length += cost;
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

/// Bun argv for `selected` in bucket `name`.
pub fn bun_args(name: &str, selected: &[String]) -> Vec<String> {
    let test_paths: Vec<String> = selected.iter().map(|p| to_bun_test_path(p)).collect();
    // Slow bucket forces sequential execution because it spawns subprocesses,
    // binds ports, and touches shared state - parallelism causes flakes.
    // Fast bucket keeps bun's default parallelism for speed.
    if name == "slow" {
        let mut args = vec!["test".to_owned(), "--max-concurrency=1".to_owned()];
        args.extend(test_paths);
        args
    } else {
        let mut args = vec!["test".to_owned()];
        args.extend(test_paths);
        args
    }
}

struct BunRun {
    label: String,
    selected: Vec<String>,
    bun_args: Vec<String>,
    quiet_on_pass: bool,
}

fn bun_runs(root: &Path, name: &str, selected: &[String]) -> Result<Vec<BunRun>> {
    let mut shared = Vec::new();
    let mut isolated = Vec::new();
    for file in selected {
        // JS: shouldRunIsolated = isolatedTests.has(file) || !usesBunTestRunner(file)
        if ISOLATED_TESTS.contains(&file.as_str()) || !uses_bun_test_runner(root, file)? {
            isolated.push(file.clone());
        } else {
            shared.push(file.clone());
        }
    }
    let mut runs = Vec::new();
    // Chunked labels (`shared 2/7`) only appear where a shell command-line cap forced a
    // split; an unsplit group keeps the plain `shared` run and its exact previous output.
    let chunks = chunk_by_command_line_length(&shared, command_line_limit_chars());
    for (index, chunk) in chunks.iter().enumerate() {
        runs.push(BunRun {
            label: if chunks.len() == 1 {
                "shared".to_owned()
            } else {
                format!("shared {}/{}", index + 1, chunks.len())
            },
            bun_args: bun_args(name, chunk),
            selected: chunk.clone(),
            quiet_on_pass: false,
        });
    }
    for file in isolated {
        runs.push(BunRun {
            label: file.clone(),
            bun_args: bun_args(name, std::slice::from_ref(&file)),
            selected: vec![file],
            quiet_on_pass: true,
        });
    }
    Ok(runs)
}

fn strip_ansi(value: &str) -> String {
    let re = regex::Regex::new("\u{1b}\\[[0-9;]*m").expect("ansi pattern");
    re.replace_all(value, "").into_owned()
}

/// File count from Bun's `Ran N tests across M files` summary, colors removed.
pub fn parse_bun_file_count(output: &str) -> Option<u64> {
    let re = regex::Regex::new(r"(?i)Ran[ \t\r\n]+[0-9]+[ \t\r\n]+tests?[ \t\r\n]+across[ \t\r\n]+([0-9]+)[ \t\r\n]+files?")
        .ok()?;
    re.captures(&strip_ansi(output))?
        .get(1)?
        .as_str()
        .parse()
        .ok()
}

/// Check Bun's reported file count against the bucket's selection.
pub fn verify_reported_file_count(
    selected_count: usize,
    output: &str,
) -> std::result::Result<(), String> {
    let Some(reported) = parse_bun_file_count(output) else {
        return Err("[X] Could not find Bun test file count in output.".to_owned());
    };
    if reported != selected_count as u64 {
        return Err(format!(
            "[X] Bun ran {reported} files, but the bucket selected {selected_count} files. Check test path arguments for filter/path ambiguity."
        ));
    }
    Ok(())
}

fn should_verify_run_file_count(root: &Path, run: &BunRun) -> Result<bool> {
    for file in &run.selected {
        if !uses_bun_test_runner(root, file)? {
            return Ok(false);
        }
    }
    Ok(true)
}

// dist/build-info.json is the last step of every build (deploy-lineage record-build, the
// tail of build:server) and ships in the CI dist artifact, so its presence means dist/
// is built. (dist/ccs.js was the pre-TS1 marker; the src-free build never produces it,
// and checking for it made every CI test job rebuild - and fail on the absent wasm-pack.)
fn needs_slow_bucket_build(dist_dir: &Path) -> bool {
    !dist_dir.join("build-info.json").exists()
}

fn bun_command() -> Command {
    // Windows resolves the `bun.cmd` shim only through cmd.exe.
    #[cfg(windows)]
    {
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "bun"]);
        cmd
    }
    #[cfg(not(windows))]
    {
        Command::new("bun")
    }
}

fn ensure_build_for_slow_bucket(root: &Path) -> Result<i32> {
    if !needs_slow_bucket_build(&root.join("dist")) {
        return Ok(0);
    }
    if crate::system_hostname() == "ubuntuserver"
        || std::env::var("AAC_NO_LOCAL_RUST_BUILD").as_deref() == Ok("1")
    {
        eprintln!(
            "[X] The slow bucket needs dist/build-info.json. Build dist on a Rust build host and copy it here."
        );
        return Ok(1);
    }
    let status = bun_command()
        .args(["run", "build"])
        .current_dir(root)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()?;
    Ok(status.code().unwrap_or(1))
}

// Bun prints each failed test twice (where it ran and in its closing recap); list it once.
fn list_failed_tests(output: &str) -> Vec<String> {
    let mut seen = Vec::new();
    for line in strip_ansi(output).lines() {
        if line.starts_with("(fail) ") && !seen.contains(&line.to_owned()) {
            seen.push(line.to_owned());
        }
    }
    seen
}

// Describe why a Bun run failed, in one line. A run that a signal stopped has
// no exit code; say so instead of reporting a bare exit code 1.
fn describe_run_failure(
    run: &BunRun,
    error: Option<&str>,
    signal: Option<&str>,
    exit_code: i32,
) -> String {
    let what = if run.selected.len() == 1 {
        run.selected[0].clone()
    } else {
        format!("{} ({} files)", run.label, run.selected.len())
    };
    if let Some(message) = error {
        return format!("[X] Bun run '{what}' could not run: {message}");
    }
    if let Some(signal) = signal {
        return format!("[X] Bun run '{what}' was stopped by signal {signal} before it finished.");
    }
    format!("[X] Bun run '{what}' failed with exit code {exit_code}.")
}

fn fast_file_budget_failure(selected: &[String], junit: &str) -> Option<String> {
    // Bun's outer testsuite records the time for the whole source file. Nested
    // suites and test cases cover only part of that time.
    let suite_re = regex::Regex::new(r#"(?m)^ {2}<testsuite( [^>]+)>"#).ok()?;
    let file_re = regex::Regex::new(r#"(?:^|[ \t])file="([^"]+)""#).ok()?;
    let time_re =
        regex::Regex::new(r#"(?i)(?:^|[ \t])time="([0-9]+(?:[.][0-9]+)?(?:e[+-]?[0-9]+)?)""#)
            .ok()?;
    let mut times: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
    for caps in suite_re.captures_iter(junit) {
        let attrs = &caps[1];
        let file = file_re
            .captures(attrs)
            .map(|c| c[1].replace('\\', "/").trim_start_matches("./").to_owned());
        let seconds = time_re
            .captures(attrs)
            .and_then(|c| c[1].parse::<f64>().ok());
        match (file, seconds) {
            (Some(file), Some(seconds)) if !times.contains_key(&file) => {
                times.insert(file, seconds * 1000.0);
            }
            (Some(file), _) => {
                return Some(format!(
                    "[X] Bun reported an invalid or duplicate duration for '{file}'."
                ));
            }
            _ => {}
        }
    }
    let mut problems = Vec::new();
    for file in selected {
        match times.get(file) {
            None => problems.push(format!("Bun did not report a duration for '{file}'.")),
            Some(ms) if *ms > FAST_FILE_BUDGET_MS => problems.push(format!(
                "'{file}' took {:.0}ms (fast file budget: {:.0}ms). Move it to the slow bucket or shorten it.",
                ms, FAST_FILE_BUDGET_MS
            )),
            _ => {}
        }
    }
    if problems.is_empty() {
        None
    } else {
        Some(
            problems
                .iter()
                .map(|m| format!("[X] {m}"))
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }
}

struct RunFailure {
    summary: String,
    failed_tests: Vec<String>,
}

fn write_all_flush(stream: &mut impl Write, bytes: &[u8]) {
    if !bytes.is_empty() {
        let _ = stream.write_all(bytes);
        let _ = stream.flush();
    }
}

fn run_bun_test(
    root: &Path,
    name: &str,
    run: &BunRun,
    failures: &mut Vec<RunFailure>,
) -> Result<i32> {
    let mut command = bun_command();
    command.current_dir(root);
    if run.selected.iter().any(|file| file == NODE_CLEANUP_TEST) {
        // A PATH shim can bootstrap Node each time it starts. Resolve the real
        // executable before Bun times the cleanup suite's exit and signal tests.
        let node = Command::new("node")
            .args(["-p", "process.execPath"])
            .current_dir(root)
            .output()
            .map_err(|err| {
                format!("Could not resolve the Node executable for {NODE_CLEANUP_TEST}: {err}")
            })?;
        let executable = std::str::from_utf8(&node.stdout)?.trim();
        if !node.status.success() || !Path::new(executable).is_absolute() {
            return Err(
                format!("Could not resolve the Node executable for {NODE_CLEANUP_TEST}.").into(),
            );
        }
        command.env("AAC_TEST_NODE_BINARY", executable);
    }

    let verify_file_count = should_verify_run_file_count(root, run)?;
    let timed = name == "fast" && verify_file_count;
    let report_dir = if timed {
        let dir = root.join(format!(".aac-fast-files-{}", std::process::id()));
        fs::create_dir_all(&dir)?;
        Some(dir)
    } else {
        None
    };
    let timing_file: Option<PathBuf> = report_dir.as_ref().map(|d| d.join("junit.xml"));
    let mut args = run.bun_args.clone();
    if let Some(file) = &timing_file {
        args.push("--reporter=junit".to_owned());
        args.push(format!(
            "--reporter-outfile={}",
            file.strip_prefix(root)?.to_string_lossy()
        ));
    }
    let started = Instant::now();
    let output = command
        .args(&args)
        .env("AAC_XTASK_BINARY", std::env::current_exe()?)
        .output();
    let mut timing_failure: Option<String> = None;
    if let Ok(out) = &output
        && out.status.success()
        && name == "fast"
    {
        if let Some(file) = &timing_file {
            let xml = fs::read_to_string(file).unwrap_or_default();
            timing_failure = fast_file_budget_failure(&run.selected, &xml);
        } else {
            // A standalone validation file already has its own Bun process.
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            if ms > FAST_FILE_BUDGET_MS {
                timing_failure = Some(format!(
                    "[X] '{}' took {:.0}ms (fast file budget: {:.0}ms).",
                    run.label, ms, FAST_FILE_BUDGET_MS
                ));
            }
        }
    }
    if let Some(dir) = &report_dir {
        let _ = fs::remove_dir_all(dir);
    }
    let out = match output {
        Ok(out) => out,
        Err(err) => {
            let message = describe_run_failure(run, Some(&err.to_string()), None, 1);
            eprintln!("{message}");
            failures.push(RunFailure {
                summary: message,
                failed_tests: vec![],
            });
            return Ok(1);
        }
    };
    let stdout_text = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr_text = String::from_utf8_lossy(&out.stderr).into_owned();
    let combined = format!("{stdout_text}\n{stderr_text}");
    let fail = |message: String, failures: &mut Vec<RunFailure>| -> i32 {
        write_all_flush(&mut std::io::stdout(), &out.stdout);
        write_all_flush(&mut std::io::stderr(), &out.stderr);
        eprintln!("{message}");
        failures.push(RunFailure {
            failed_tests: list_failed_tests(&combined),
            summary: message,
        });
        out.status.code().filter(|c| *c != 0).unwrap_or(1)
    };
    if !out.status.success() {
        #[cfg(unix)]
        let signal = {
            use std::os::unix::process::ExitStatusExt;
            out.status.signal().map(|s| s.to_string())
        };
        #[cfg(not(unix))]
        let signal: Option<String> = None;
        let exit_code = out.status.code().unwrap_or(1);
        let message = describe_run_failure(run, None, signal.as_deref(), exit_code);
        // fail() recomputes the code; keep signal exits at 1 like the JS runner.
        let code = fail(message, failures);
        return Ok(if out.status.code().is_some() { code } else { 1 });
    }
    if verify_file_count
        && let Err(message) = verify_reported_file_count(run.selected.len(), &combined)
    {
        fail(message, failures);
        return Ok(1);
    }
    if let Some(message) = timing_failure {
        fail(message, failures);
        return Ok(1);
    }
    if run.quiet_on_pass {
        println!("[OK] {}", run.label);
    } else {
        write_all_flush(&mut std::io::stdout(), &out.stdout);
        write_all_flush(&mut std::io::stderr(), &out.stderr);
    }
    Ok(0)
}

fn run_bucket(root: &Path, name: &str) -> Result<i32> {
    let selected = select_bucket(root, name)?;
    if selected.is_empty() {
        eprintln!("[X] No tests matched the '{name}' bucket.");
        return Ok(1);
    }
    if name == "slow" {
        let build_status = ensure_build_for_slow_bucket(root)?;
        if build_status != 0 {
            return Ok(build_status);
        }
    }
    let runs = bun_runs(root, name, &selected)?;
    let isolated_count = runs.iter().filter(|r| r.quiet_on_pass).count();
    if isolated_count > 0 {
        println!("[i] Running {isolated_count} test file(s) in isolated Bun processes.");
    }
    let mut failures = Vec::new();
    let mut exit_code = 0;
    for run in &runs {
        let status = run_bun_test(root, name, run, &mut failures)?;
        if status != 0 {
            exit_code = status;
        }
    }
    if exit_code == 0 {
        println!(
            "[OK] Bucket '{name}' ran {} selected test files.",
            selected.len()
        );
    } else {
        // Repeat every failure at the very end, so it is the last thing in a long CI log.
        let mut lines = vec![format!("[X] Bucket '{name}' failed:")];
        for failure in &failures {
            lines.push(format!("    {}", failure.summary));
            for failed_test in &failure.failed_tests {
                lines.push(format!("      {failed_test}"));
            }
        }
        eprintln!("{}", lines.join("\n"));
    }
    Ok(exit_code)
}

/// Run `aac-xtask test <fast|slow|all> [--list]`.
pub fn run(root: &Path, args: &[String]) -> Result<()> {
    let bucket = args.first().map(String::as_str);
    if !matches!(bucket, Some("fast" | "slow" | "all")) {
        eprintln!("[X] Usage: aac-xtask test <fast|slow|all> [--list]");
        return Err(Box::new(crate::SilentExit(1)));
    }
    let bucket = bucket.expect("checked");
    if args.iter().any(|a| a == "--list") {
        let names: &[&str] = if bucket == "all" {
            &["fast", "slow"]
        } else {
            &[bucket]
        };
        for name in names {
            for file in select_bucket(root, name)? {
                println!("{file}");
            }
        }
        return Ok(());
    }
    let code = if bucket == "all" {
        let mut exit_code = 0;
        for name in ["fast", "slow"] {
            let status = run_bucket(root, name)?;
            if status != 0 {
                exit_code = status;
            }
        }
        exit_code
    } else {
        run_bucket(root, bucket)?
    };
    if code != 0 {
        return Err(Box::new(crate::SilentExit(code)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_tree() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("fixture");
        let root = dir.path().to_path_buf();
        for (rel, body) in [
            ("tests/unit/a.test.ts", "import { test } from 'bun:test';\n"),
            (
                "tests/unit/b.test.js",
                "const { test } = require('bun:test');\n",
            ),
            (
                "tests/unit/disty.test.ts",
                "import { test } from 'bun:test';\n// reads dist/x\n",
            ),
            (
                "tests/unit/foundation/npm-rust-files.test.ts",
                "import { test } from 'bun:test';\n",
            ),
            (
                "tests/unit/standalone.js",
                "console.log('standalone fixture');\n",
            ),
            (
                "tests/npm/cli.test.js",
                "const { test } = require('bun:test');\n",
            ),
            (
                "tests/integration/deep/c.test.ts",
                "import { test } from 'bun:test';\n",
            ),
        ] {
            let path = root.join(rel);
            fs::create_dir_all(path.parent().expect("parent")).expect("fixture");
            fs::write(path, body).expect("fixture");
        }
        (dir, root)
    }

    #[test]
    fn discovers_only_test_files_under_candidate_roots() {
        let (_dir, root) = fixture_tree();
        let found = discovered_tests(&root).expect("discover");
        assert!(found.contains(&"tests/unit/a.test.ts".to_owned()));
        assert!(found.contains(&"tests/integration/deep/c.test.ts".to_owned()));
        // standalone.js is not a *.test.* file, so it is never discovered.
        assert!(!found.contains(&"tests/unit/standalone.js".to_owned()));
        assert!(found.iter().all(|f| f.starts_with("tests/")));
    }

    #[test]
    fn forces_npm_js_and_dist_readers_slow() {
        let (_dir, root) = fixture_tree();
        assert!(should_force_slow(&root, "tests/npm/cli.test.js").expect("force"));
        assert!(should_force_slow(&root, "tests/unit/b.test.js").expect("force"));
        assert!(should_force_slow(&root, "tests/unit/disty.test.ts").expect("force"));
        assert!(!should_force_slow(&root, "tests/unit/a.test.ts").expect("force"));
        let slow = slow_set(&root).expect("slow set");
        assert!(slow.contains("tests/unit/foundation/npm-rust-files.test.ts"));
        let fast = select_bucket(&root, "fast").expect("fast");
        assert_eq!(
            fast,
            vec![
                "tests/integration/deep/c.test.ts".to_owned(),
                "tests/unit/a.test.ts".to_owned()
            ]
        );
    }

    #[test]
    fn bun_args_match_the_js_runner() {
        assert_eq!(
            bun_args(
                "fast",
                &[
                    "tests/unit/example.test.ts".into(),
                    "tests/integration/example.test.ts".into()
                ]
            ),
            [
                "test",
                "./tests/unit/example.test.ts",
                "./tests/integration/example.test.ts"
            ]
        );
        assert_eq!(
            bun_args("slow", &["tests/integration/example.test.ts".into()]),
            [
                "test",
                "--max-concurrency=1",
                "./tests/integration/example.test.ts"
            ]
        );
    }

    #[test]
    fn parses_and_verifies_bun_file_counts() {
        assert_eq!(
            parse_bun_file_count("\u{1b}[32mRan 2559 tests across 272 files\u{1b}[0m"),
            Some(272)
        );
        let err = verify_reported_file_count(364, "Ran 2559 tests across 272 files")
            .expect_err("mismatch");
        assert!(err.contains("Bun ran 272 files"), "{err}");
        assert!(verify_reported_file_count(272, "Ran 2559 tests across 272 files").is_ok());
        assert!(verify_reported_file_count(1, "no summary").is_err());
    }

    #[test]
    fn chunks_only_past_the_command_line_cap() {
        let paths: Vec<String> = (0..100)
            .map(|i| format!("./tests/unit/web-server/some-quite-long-suite-name-{i}.test.ts"))
            .collect();
        let chunks = chunk_by_command_line_length(&paths, 400.0);
        assert!(chunks.len() > 1);
        assert_eq!(chunks.concat(), paths);
        let three = vec![
            "./tests/unit/a.test.ts".to_owned(),
            "./tests/unit/b.test.ts".into(),
            "./tests/unit/c.test.ts".into(),
        ];
        assert_eq!(
            chunk_by_command_line_length(&three, 400.0),
            vec![three.clone()]
        );
        let long = format!("./tests/unit/{}.test.ts", "x".repeat(120));
        assert_eq!(
            chunk_by_command_line_length(
                &["./tests/unit/a.test.ts".to_owned(), long.clone()],
                40.0
            ),
            vec![vec!["./tests/unit/a.test.ts".to_owned()], vec![long]]
        );
    }

    #[test]
    fn lists_failed_tests_once_each() {
        let output = "(pass) one\n(fail) two > breaks [2.00ms]\n(fail) three\n(fail) two > breaks [2.00ms]\n";
        assert_eq!(
            list_failed_tests(output),
            ["(fail) two > breaks [2.00ms]", "(fail) three"]
        );
    }

    #[test]
    fn describes_signal_and_spawn_failures() {
        let run = BunRun {
            label: "shared".into(),
            selected: vec!["a.test.ts".into(), "b.test.ts".into()],
            bun_args: vec![],
            quiet_on_pass: false,
        };
        assert_eq!(
            describe_run_failure(&run, None, Some("9"), 1),
            "[X] Bun run 'shared (2 files)' was stopped by signal 9 before it finished."
        );
        assert_eq!(
            describe_run_failure(&run, None, None, 3),
            "[X] Bun run 'shared (2 files)' failed with exit code 3."
        );
        assert_eq!(
            describe_run_failure(&run, Some("spawn bun ENOBUFS"), None, 1),
            "[X] Bun run 'shared (2 files)' could not run: spawn bun ENOBUFS"
        );
    }

    #[test]
    fn slow_build_decision_uses_build_info_never_the_retired_marker() {
        let dir = tempfile::tempdir().expect("fixture");
        let dist = dir.path().join("dist");
        assert!(needs_slow_bucket_build(&dist));
        fs::create_dir_all(&dist).expect("fixture");
        fs::write(dist.join("ccs.js"), "").expect("fixture");
        assert!(needs_slow_bucket_build(&dist));
        fs::write(dist.join("build-info.json"), "{}").expect("fixture");
        assert!(!needs_slow_bucket_build(&dist));
    }

    #[test]
    fn fast_budget_flags_a_slow_outer_suite() {
        let file = "tests/unit/a.test.ts".to_owned();
        let xml = format!(
            "<testsuites>\n  <testsuite file=\"{file}\" time=\"2.2\">\n    <testsuite file=\"{file}\" time=\"0.01\"/>\n  </testsuite>\n</testsuites>\n"
        );
        let failure =
            fast_file_budget_failure(std::slice::from_ref(&file), &xml).expect("over budget");
        assert!(
            failure.contains("took 2200ms (fast file budget: 1500ms)"),
            "{failure}"
        );
        let ok_xml = format!(
            "<testsuites>\n  <testsuite file=\"{file}\" time=\"0.2\">\n  </testsuite>\n</testsuites>\n"
        );
        assert!(fast_file_budget_failure(std::slice::from_ref(&file), &ok_xml).is_none());
    }

    #[test]
    fn selection_never_names_a_missing_file() {
        // On any tree (including one where a sibling change deleted a declared
        // slow suite), every selected path must exist on disk.
        let root = crate::find_repo_root().expect("repo root");
        for bucket in ["fast", "slow"] {
            for rel in select_bucket(&root, bucket).expect("selection") {
                assert!(
                    root.join(&rel).is_file(),
                    "bucket {bucket} selects missing file: {rel}"
                );
            }
        }
        // Manual entries that do exist stay slow if declared.
        let slow = slow_set(&root).expect("slow set");
        for rel in SLOW_TESTS.iter().chain(ISOLATED_TESTS) {
            if root.join(rel).is_file() {
                assert!(
                    slow.contains(*rel),
                    "declared slow test not in slow set: {rel}"
                );
            }
        }
    }
}
