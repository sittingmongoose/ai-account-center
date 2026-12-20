#![cfg(test)]
use std::fs;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

const CLOCK_TICKS_PER_SECOND: u64 = 100;

pub(super) struct Caps {
    pub cpu_seconds: u64,
    pub idle: Duration,
    pub wall: Duration,
}

fn stat_cpu_ticks(stat: &str) -> Option<u64> {
    let (_, fields) = stat.rsplit_once(')')?;
    let fields: Vec<&str> = fields.split_whitespace().collect();
    let user = fields.get(11)?.parse::<u64>().ok()?;
    let system = fields.get(12)?.parse::<u64>().ok()?;
    user.checked_add(system)
}

pub(super) fn cpu_seconds(pid: u32) -> Option<f64> {
    cpu_ticks(pid).map(|ticks| ticks as f64 / CLOCK_TICKS_PER_SECOND as f64)
}

fn cpu_ticks(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat_cpu_ticks(&stat)
}

#[test]
fn cpu_ticks_read_the_user_and_system_fields_after_the_process_name() {
    assert_eq!(
        stat_cpu_ticks("123 (a) name) R 1 2 3 4 5 6 7 8 9 10 17 5 19"),
        Some(22)
    );
}

struct Guard(Option<Child>);

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub(super) fn run_alone(test: &str, marker: &str, caps: Caps) {
    let test = test
        .split_once("::")
        .expect("test module includes the crate name")
        .1;
    let scratch = tempfile::tempdir().expect("isolated child evidence");
    let evidence = scratch.path().join("passed");
    let mut guard = Guard(Some(
        Command::new(std::env::current_exe().expect("test binary"))
            .args(["--exact", test, "--nocapture"])
            .env(marker, &evidence)
            .spawn()
            .expect("start the isolated test"),
    ));
    let cap_ticks = caps.cpu_seconds * CLOCK_TICKS_PER_SECOND;
    let started = Instant::now();
    let first_cpu = cpu_ticks(guard.0.as_ref().expect("child").id()).unwrap_or(0);
    let mut last_cpu = first_cpu;
    let mut last_progress = Instant::now();
    loop {
        let child = guard.0.as_mut().expect("guard keeps the running child");
        if let Some(status) = child.try_wait().expect("poll the isolated test") {
            guard.0.take();
            assert!(status.success(), "isolated {test} failed: {status}");
            assert_eq!(
                fs::read(&evidence).expect("the isolated test actually ran"),
                b"passed"
            );
            return;
        }
        if let Some(ticks) = cpu_ticks(child.id()) {
            if ticks > last_cpu {
                last_cpu = ticks;
                last_progress = Instant::now();
            }
            let used = ticks.saturating_sub(first_cpu);
            assert!(
                used < cap_ticks,
                "isolated {test} used {:.1} CPU seconds over the {} CPU-second cap",
                used as f64 / CLOCK_TICKS_PER_SECOND as f64,
                caps.cpu_seconds
            );
        }
        assert!(
            last_progress.elapsed() < caps.idle,
            "isolated {test} made no CPU progress for {:?}",
            caps.idle
        );
        assert!(
            started.elapsed() < caps.wall,
            "isolated {test} did not finish in {:?}",
            caps.wall
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}
