//! Exercise the compiled bucket runner with disposable suites and a fake Bun.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

const BUN_SUITE: &str = "import { test } from 'bun:test';";

struct Workspace(tempfile::TempDir);

impl Workspace {
    fn new() -> Self {
        let workspace = Self(tempfile::tempdir().expect("temporary workspace"));
        workspace.write("Cargo.toml", "[workspace]\n");
        workspace.write("config/tables/providers.json", "{}");
        for dir in ["tests/unit", "tests/integration", "tests/npm", "home"] {
            fs::create_dir_all(workspace.root().join(dir)).expect("create workspace directory");
        }
        workspace
    }

    fn root(&self) -> &Path {
        self.0.path()
    }

    fn write(&self, file: &str, contents: &str) {
        let path = self.root().join(file);
        fs::create_dir_all(path.parent().expect("fixture path has a parent"))
            .expect("create fixture directory");
        fs::write(path, contents).expect("write workspace fixture");
    }

    fn fake_bun(&self, script: &str) {
        let path = self.root().join("bin");
        fs::create_dir_all(&path).expect("fixture bin");
        aac_test_support::write_executable(
            path.join("bun"),
            format!("#!/bin/sh\nset -eu\n{script}"),
            0o700,
        )
        .expect("make fixture Bun executable");
    }

    fn command(&self, bucket: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_aac-xtask"));
        command
            .args(["test", bucket])
            .current_dir(self.root())
            .env_clear()
            .env(
                "PATH",
                format!("{}/bin:/usr/bin:/bin", self.root().display()),
            )
            .env("HOME", self.root().join("home"))
            .env("CCS_HOME", self.root().join("home"));
        command
    }

    fn calls(&self) -> String {
        fs::read_to_string(self.root().join("calls")).expect("read fixture Bun calls")
    }
}

fn assert_success(result: &Output) {
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn resolves_node_before_starting_the_cleanup_suite() {
    let workspace = Workspace::new();
    workspace.write(
        "tests/unit/shared/test-environment-cleanup.test.ts",
        BUN_SUITE,
    );
    let bin = workspace.root().join("bin");
    fs::create_dir_all(&bin).expect("fixture bin");
    aac_test_support::write_executable(
        bin.join("node"),
        "#!/bin/sh\nset -eu\ntest \"$*\" = '-p process.execPath'\necho node >> calls\necho /fixture/runtime/node\n",
        0o700,
    )
    .expect("make fixture Node launcher executable");
    workspace.fake_bun(
        r#"
test "$AAC_TEST_NODE_BINARY" = /fixture/runtime/node
echo bun >> calls
for arg in "$@"; do
  case "$arg" in
    --reporter-outfile=*)
      cat > "${arg#*=}" <<'XML'
<testsuites>
  <testsuite file="tests/unit/shared/test-environment-cleanup.test.ts" time="0.05">
  </testsuite>
</testsuites>
XML
      echo "Ran 1 test across 1 file"
      exit 0
      ;;
  esac
done
exit 42
"#,
    );

    let result = workspace.command("fast").output().expect("run fast bucket");
    assert_success(&result);
    assert_eq!(workspace.calls(), "node\nbun\n");
}

#[test]
fn reports_the_cleanup_suite_when_node_is_missing() {
    let workspace = Workspace::new();
    workspace.write(
        "tests/unit/shared/test-environment-cleanup.test.ts",
        BUN_SUITE,
    );
    workspace.fake_bun("exit 42");

    let result = workspace
        .command("fast")
        .env("PATH", workspace.root().join("bin"))
        .output()
        .expect("run fast bucket");

    assert!(!result.status.success());
    let stderr = String::from_utf8(result.stderr).expect("UTF-8 stderr");
    assert!(
        stderr.contains(
            "Could not resolve the Node executable for tests/unit/shared/test-environment-cleanup.test.ts"
        ),
        "{stderr}"
    );
}

#[test]
fn groups_suites_and_runs_standalone_without_a_file_count() {
    let workspace = Workspace::new();
    for file in ["tests/npm/first.test.ts", "tests/npm/second.test.ts"] {
        workspace.write(file, BUN_SUITE);
    }
    workspace.write("tests/npm/validate.test.js", "console.log('validate');");
    workspace.write("dist/build-info.json", "{}");
    workspace.fake_bun(
        r#"
printf '%s\n' "$*" >> calls
if [ "$3" = "./tests/npm/validate.test.js" ]; then
  echo "standalone child output"
else
  echo "Ran 2 tests across 2 files"
fi
"#,
    );
    let result = workspace.command("slow").output().expect("run slow bucket");

    assert_success(&result);
    assert_eq!(
        workspace.calls(),
        concat!(
            "test --max-concurrency=1 ./tests/npm/first.test.ts ./tests/npm/second.test.ts\n",
            "test --max-concurrency=1 ./tests/npm/validate.test.js\n",
        )
    );
    let stdout = String::from_utf8(result.stdout).expect("UTF-8 stdout");
    assert!(stdout.contains("[OK] tests/npm/validate.test.js"));
    assert!(!stdout.contains("standalone child output"));
    assert!(stdout.contains("[OK] Bucket 'slow' ran 3 selected test files."));
}

#[test]
fn returns_failure_when_a_passing_fast_file_exceeds_its_budget() {
    let workspace = Workspace::new();
    workspace.write("tests/unit/budget.test.ts", BUN_SUITE);
    workspace.fake_bun(
        r#"
for arg in "$@"; do
  case "$arg" in
    --reporter-outfile=*)
      cat > "${arg#*=}" <<'XML'
<testsuites>
  <testsuite file="tests/unit/budget.test.ts" time="2.2">
    <testsuite file="tests/unit/budget.test.ts" time="0.01"/>
  </testsuite>
</testsuites>
XML
      echo "Ran 1 test across 1 file"
      exit 0
      ;;
  esac
done
exit 42
"#,
    );
    let result = workspace.command("fast").output().expect("run fast bucket");

    assert_eq!(result.status.code(), Some(1));
    let stdout = String::from_utf8(result.stdout).expect("UTF-8 stdout");
    assert!(stdout.contains("Ran 1 test across 1 file"));
    let stderr = String::from_utf8(result.stderr).expect("UTF-8 stderr");
    assert!(stderr.contains("'tests/unit/budget.test.ts' took 2200ms (fast file budget: 1500ms)"));
}

#[test]
fn prints_complete_piped_output_before_the_final_failure_recap() {
    let workspace = Workspace::new();
    workspace.write("tests/unit/failure.test.ts", BUN_SUITE);
    workspace.fake_bun(
        r#"
awk 'BEGIN { for (i=0; i<100000; ++i) print "stdout line" }'
echo "stdout end marker"
awk 'BEGIN { for (i=0; i<100000; ++i) print "stderr line" }' >&2
printf '\033[31m(fail)\033[0m fixture > late failure [1.00ms]\n' >&2
echo "(fail) fixture > late failure [1.00ms]" >&2
exit 1
"#,
    );
    let result = workspace.command("fast").output().expect("run fast bucket");

    assert_eq!(result.status.code(), Some(1));
    let stdout = String::from_utf8(result.stdout).expect("UTF-8 stdout");
    let expected = "stdout line\n".repeat(100_000) + "stdout end marker\n";
    assert_eq!(stdout.len(), expected.len());
    assert!(stdout == expected, "piped stdout differs");
    let stderr = String::from_utf8(result.stderr).expect("UTF-8 stderr");
    let expected = "stderr line\n".repeat(100_000)
        + "\x1b[31m(fail)\x1b[0m fixture > late failure [1.00ms]\n"
        + "(fail) fixture > late failure [1.00ms]\n"
        + "[X] Bun run 'tests/unit/failure.test.ts' failed with exit code 1.\n"
        + "[X] Bucket 'fast' failed:\n"
        + "    [X] Bun run 'tests/unit/failure.test.ts' failed with exit code 1.\n"
        + "      (fail) fixture > late failure [1.00ms]\n";
    assert_eq!(stderr.len(), expected.len());
    assert!(
        stderr == expected,
        "piped stderr or its final recap differs"
    );
}

#[test]
fn a_no_build_host_requires_existing_dist_and_passes_the_prebuilt_runner_to_bun() {
    let workspace = Workspace::new();
    workspace.write("tests/npm/suite.test.ts", BUN_SUITE);
    workspace.fake_bun(
        r#"
printf '%s\n' "$*" >> calls
test "$AAC_XTASK_BINARY" = "$EXPECTED_XTASK"
test "$*" = 'test --max-concurrency=1 ./tests/npm/suite.test.ts'
test -f dist/build-info.json
echo "Ran 1 test across 1 file"
"#,
    );
    let run = || {
        workspace
            .command("slow")
            .env("AAC_NO_LOCAL_RUST_BUILD", "1")
            .env("EXPECTED_XTASK", env!("CARGO_BIN_EXE_aac-xtask"))
            .output()
            .expect("run slow bucket")
    };

    let missing = run();
    assert_eq!(missing.status.code(), Some(1));
    assert!(!workspace.root().join("calls").exists(), "Bun was started");
    assert!(String::from_utf8_lossy(&missing.stderr).contains("needs dist/build-info.json"));

    workspace.write("dist/build-info.json", "{}");
    assert_success(&run());
    assert_eq!(
        workspace.calls(),
        "test --max-concurrency=1 ./tests/npm/suite.test.ts\n"
    );
}
