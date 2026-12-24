use std::error::Error;
use std::process::{Command, Stdio};

use sha2::{Digest, Sha256};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const USAGE: &str = "Usage: aac-xtask test-part <part>/<parts> <test binary> [libtest args...]";
const COMMAND_LINE_CAP: usize = if cfg!(windows) { 24_000 } else { 1_000_000 };

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Part {
    number: u64,
    parts: u64,
}

impl Part {
    pub(crate) const WHOLE: Self = Self {
        number: 1,
        parts: 1,
    };

    pub(crate) fn parse(text: &str) -> Result<Self> {
        let parsed = text.split_once('/').and_then(|(number, parts)| {
            Some(Self {
                number: number.parse().ok()?,
                parts: parts.parse().ok()?,
            })
        });
        parsed
            .filter(|part| (1..=part.parts).contains(&part.number))
            .ok_or_else(|| format!("{text:?} is not a part such as 1/2").into())
    }

    pub(crate) fn holds(self, test: &str) -> bool {
        let digest = Sha256::digest(test.as_bytes());
        let (head, _) = digest.split_at(size_of::<u64>());
        let drawn = head
            .iter()
            .fold(0_u64, |value, byte| value << 8 | u64::from(*byte));
        drawn % self.parts + 1 == self.number
    }
}

fn runs_within(cap: usize, tests: &[String]) -> Vec<&[String]> {
    let mut runs = Vec::new();
    let mut rest = tests;
    while !rest.is_empty() {
        let mut length = 0;
        let fitting = rest
            .iter()
            .take_while(|test| {
                length += test.len() + 1;
                length <= cap
            })
            .count();
        let (run, after) = rest.split_at(fitting.max(1));
        runs.push(run);
        rest = after;
    }
    runs
}

fn test_binary(program: &str, args: &[String]) -> Command {
    let mut command = Command::new(program);
    command.args(args);
    for (name, _) in std::env::vars_os() {
        let text = name.to_string_lossy();
        if text.starts_with("CARGO_TARGET_") && text.ends_with("_RUNNER") {
            command.env_remove(&name);
        }
    }
    command
}

fn listed_tests(program: &str, args: &[String]) -> Result<Vec<String>> {
    let output = test_binary(program, args)
        .args(["--list", "--format", "terse"])
        .stderr(Stdio::inherit())
        .output()?;
    if !output.status.success() {
        return Err(format!("{program} could not list its tests ({})", output.status).into());
    }
    String::from_utf8(output.stdout)?
        .lines()
        .map(|line| {
            line.strip_suffix(": test")
                .map(str::to_owned)
                .ok_or_else(|| format!("{program} listed {line:?}, which is not a test").into())
        })
        .collect()
}

pub fn run(args: &[String]) -> Result<()> {
    let [part, program, given @ ..] = args else {
        return Err(USAGE.into());
    };
    let part = Part::parse(part)?;
    let whole = listed_tests(program, given)?;
    let mine: Vec<String> = whole
        .iter()
        .filter(|test| part.holds(test))
        .cloned()
        .collect();
    println!(
        "part {}/{}: {} of {} tests",
        part.number,
        part.parts,
        mine.len(),
        whole.len()
    );
    let mut exact = given.to_vec();
    if !exact.iter().any(|arg| arg == "--exact") {
        exact.push("--exact".to_owned());
    }
    let mut first_failure = None;
    for tests in runs_within(COMMAND_LINE_CAP, &mine) {
        let chosen = [exact.as_slice(), tests].concat();
        if listed_tests(program, &chosen)? != tests {
            return Err(format!("{program} would not run exactly the tests of this part").into());
        }
        let status = test_binary(program, &chosen).status()?;
        if !status.success() && first_failure.is_none() {
            first_failure = Some(status.code().unwrap_or(1));
        }
    }
    first_failure.map_or(Ok(()), |code| Err(Box::new(crate::SilentExit(code)).into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_test_belongs_to_exactly_one_part_whatever_else_is_listed() {
        for parts in 1..=5 {
            for index in 0..500 {
                let name = format!("module_{}::a_test_number_{index}", index % 7);
                let holders = (1..=parts)
                    .filter(|number| {
                        Part {
                            number: *number,
                            parts,
                        }
                        .holds(&name)
                    })
                    .count();
                assert_eq!(holders, 1, "{name} in {parts} parts");
            }
        }
    }

    #[test]
    fn the_whole_holds_every_test() {
        assert!((0..500).all(|index| Part::WHOLE.holds(&format!("test_{index}"))));
    }

    #[test]
    fn a_list_too_long_for_one_command_line_is_run_in_several_and_loses_nothing() {
        let tests: Vec<String> = (0..100).map(|index| format!("test_{index:03}")).collect();
        for (cap, runs) in [(900, 1), (899, 2), (90, 10), (9, 100), (1, 100)] {
            let cut = runs_within(cap, &tests);
            assert_eq!(cut.len(), runs, "{cap}");
            assert_eq!(cut.concat(), tests, "{cap}");
        }
        assert!(runs_within(900, &[]).is_empty());
    }

    #[test]
    fn a_part_outside_the_whole_is_refused() {
        assert_eq!(
            Part::parse("2/3").expect("a part"),
            Part {
                number: 2,
                parts: 3
            }
        );
        for wrong in ["0/2", "3/2", "1/0", "1", "", "a/b", "-1/2", "1/2/3"] {
            assert!(Part::parse(wrong).is_err(), "{wrong:?}");
        }
    }
}
