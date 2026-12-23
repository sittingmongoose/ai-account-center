#![doc = "The parts of a Rust test binary, and the debug checks our own code is tested with."]

use std::cell::Cell;
use std::collections::BTreeSet;
use std::hint::black_box;
use std::process::{Command, Output};

const STARTS_THE_PARTS: [&str; 3] = [
    "the_parts_together_run_exactly_the_tests_of_the_whole",
    "a_failing_test_fails_its_part_and_no_other",
    "a_part_that_would_run_other_tests_too_is_refused",
];
const FAIL_FLAG: &str = "AAC_TEST_PART_FAILS";

fn this_test_binary() -> String {
    std::env::current_exe()
        .expect("this test binary")
        .to_string_lossy()
        .into_owned()
}

fn without_the_starters() -> Vec<&'static str> {
    let mut args = vec!["--exact"];
    for name in STARTS_THE_PARTS {
        args.extend(["--skip", name]);
    }
    args
}

fn run_part(part: &str, args: &[&str], failing: bool) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_aac-xtask"));
    command
        .args(["test-part", part, &this_test_binary()])
        .args(args)
        .env_remove(FAIL_FLAG);
    if failing {
        command.env(FAIL_FLAG, "1");
    }
    command.output().expect("aac-xtask runs")
}

fn tests_run(output: &Output) -> Vec<String> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.strip_prefix("test ")?.split_once(" ... "))
        .map(|(name, _)| name.to_owned())
        .collect()
}

fn whole() -> BTreeSet<String> {
    let output = Command::new(this_test_binary())
        .args(["--list", "--format", "terse"])
        .output()
        .expect("this test binary lists its tests");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.strip_suffix(": test"))
        .filter(|name| !STARTS_THE_PARTS.contains(name))
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_parts_together_run_exactly_the_tests_of_the_whole() {
    let args = without_the_starters();
    for parts in 1..=6 {
        let mut run = Vec::new();
        for number in 1..=parts {
            let output = run_part(&format!("{number}/{parts}"), &args, false);
            assert!(output.status.success(), "{number}/{parts}: {output:?}");
            run.extend(tests_run(&output));
        }
        let names: BTreeSet<String> = run.iter().cloned().collect();
        assert_eq!(names.len(), run.len(), "a test ran in two of {parts} parts");
        assert_eq!(names, whole(), "{parts} parts");
    }
}

#[test]
fn a_failing_test_fails_its_part_and_no_other() {
    let args = without_the_starters();
    let failed: Vec<bool> = (1..=3)
        .map(|number| {
            let output = run_part(&format!("{number}/3"), &args, true);
            let holds = tests_run(&output)
                .iter()
                .any(|name| name == "passes_unless_it_is_told_to_fail");
            assert_eq!(!output.status.success(), holds, "{number}/3: {output:?}");
            holds
        })
        .collect();
    assert_eq!(failed.iter().filter(|holds| **holds).count(), 1);
}

#[test]
fn a_part_that_would_run_other_tests_too_is_refused() {
    let output = run_part("1/1", &["--exact", "--no-such-option"], false);
    assert!(!output.status.success(), "{output:?}");
    assert_eq!(tests_run(&output), Vec::<String>::new());

    let output = run_part("1/0", &without_the_starters(), false);
    assert!(!output.status.success(), "{output:?}");
    assert_eq!(tests_run(&output), Vec::<String>::new());
}

#[test]
fn passes_unless_it_is_told_to_fail() {
    assert_eq!(std::env::var_os(FAIL_FLAG), None);
}

#[test]
fn our_own_code_is_tested_with_debug_assertions() {
    let checked = Cell::new(false);
    debug_assert!({
        checked.set(true);
        true
    });
    assert!(checked.get());
}

#[test]
fn our_own_code_is_tested_with_overflow_checks() {
    let overflow = std::panic::catch_unwind(|| black_box(i32::MAX) + black_box(1));
    assert!(overflow.is_err());
}
