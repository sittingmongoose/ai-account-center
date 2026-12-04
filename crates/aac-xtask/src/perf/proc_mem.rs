//! Linux `/proc` memory and process-tree samplers (the retired `scripts/perf/memory-budget.mjs`).

use super::base_fixtures::to_fixed_num;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::time::Duration;

/// Parsed counters from `/proc/<pid>/smaps_rollup` or `/proc/<pid>/status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcMemory {
    /// Resident set size in KiB.
    pub rss_kib: u64,
    /// Proportional set size in KiB (`None` when unavailable).
    pub pss_kib: Option<u64>,
    /// Anonymous PSS in KiB (`None` when unavailable).
    pub pss_anon_kib: Option<u64>,
    /// File-backed PSS in KiB (`None` when unavailable).
    pub pss_file_kib: Option<u64>,
    /// Swap usage in KiB.
    pub swap_kib: u64,
    /// True only when PSS came from `smaps_rollup`.
    pub pss_available: bool,
}

/// Parsed parent PID and thread count from `/proc/<pid>/stat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcStat {
    /// Parent process ID.
    pub ppid: i32,
    /// Thread count.
    pub threads: u64,
}

/// One point-in-time process-tree memory sample.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MemorySample {
    /// Elapsed seconds relative to poll start (`-1.0` during startup).
    pub t_sec: f64,
    /// Server RSS in KiB.
    #[serde(rename = "serverRssKiB")]
    pub server_rss_kib: u64,
    /// Server PSS in KiB (`None` when unavailable).
    #[serde(rename = "serverPssKiB")]
    pub server_pss_kib: Option<u64>,
    /// Server anonymous PSS in KiB (`None` when unavailable).
    #[serde(rename = "serverAnonKiB")]
    pub server_anon_kib: Option<u64>,
    /// Server file-backed PSS in KiB (`None` when unavailable).
    #[serde(rename = "serverFileKiB")]
    pub server_file_kib: Option<u64>,
    /// Server swap in KiB.
    #[serde(rename = "serverSwapKiB")]
    pub server_swap_kib: u64,
    /// Whether both server and children had valid PSS.
    pub pss_available: bool,
    /// Whether the server had valid PSS.
    pub server_pss_available: bool,
    /// Server thread count.
    pub threads: u64,
    /// Descendant process count.
    pub children_count: usize,
    /// Sum of descendant RSS in KiB.
    #[serde(rename = "childrenRssKiB")]
    pub children_rss_kib: u64,
    /// Sum of descendant PSS in KiB (`None` if any child lacked PSS).
    #[serde(rename = "childrenPssKiB")]
    pub children_pss_kib: Option<u64>,
    /// Server + children RSS in KiB.
    #[serde(rename = "totalRssKiB")]
    pub total_rss_kib: u64,
    /// Server + children PSS in KiB (`None` if total PSS unavailable).
    #[serde(rename = "totalPssKiB")]
    pub total_pss_kib: Option<u64>,
}

fn parse_leading_u64(text: &str) -> Option<u64> {
    let trimmed = text.trim();
    let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse::<u64>().ok()
}

/// Parse `/proc/<pid>/smaps_rollup` text into KiB counters.
pub fn parse_smaps_rollup(text: &str) -> ProcMemory {
    let mut rss_kib = 0_u64;
    let mut pss_kib = 0_u64;
    let mut pss_anon_kib = 0_u64;
    let mut pss_file_kib = 0_u64;
    let mut swap_kib = 0_u64;

    for line in text.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let Some(val) = parse_leading_u64(rest) else {
            continue;
        };
        match key.trim() {
            "Rss" => rss_kib = val,
            "Pss" => pss_kib = val,
            "Pss_Anon" => pss_anon_kib = val,
            "Pss_File" => pss_file_kib = val,
            "Swap" => swap_kib = val,
            _ => {}
        }
    }

    ProcMemory {
        rss_kib,
        pss_kib: Some(pss_kib),
        pss_anon_kib: Some(pss_anon_kib),
        pss_file_kib: Some(pss_file_kib),
        swap_kib,
        pss_available: true,
    }
}

/// Fallback parser for `/proc/<pid>/status` when `smaps_rollup` is unreadable.
///
/// PSS apportions shared mappings; `VmRSS` is not PSS. Marks PSS unavailable rather
/// than reporting RSS as PSS (which would falsely fail a valid PSS budget).
pub fn parse_proc_status_rss(text: &str) -> ProcMemory {
    let mut rss_kib = 0_u64;
    let mut swap_kib = 0_u64;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            rss_kib = parse_leading_u64(rest).unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("VmSwap:") {
            swap_kib = parse_leading_u64(rest).unwrap_or(0);
        }
    }
    ProcMemory {
        rss_kib,
        pss_kib: None,
        pss_anon_kib: None,
        pss_file_kib: None,
        swap_kib,
        pss_available: false,
    }
}

/// Extract the process state character (e.g. `S`, `R`, `Z`, `X`) from `/proc/<pid>/stat`.
pub fn read_proc_stat_state(text: &str) -> Option<&str> {
    let close = text.rfind(')')?;
    let rest = text.get(close + 2..)?.trim();
    rest.split_whitespace().next()
}

/// Parse `/proc/<pid>/stat` text for parent PID and thread count.
pub fn parse_proc_stat(text: &str) -> Option<ProcStat> {
    let close = text.rfind(')')?;
    let rest = text.get(close + 2..)?.trim();
    let fields: Vec<&str> = rest.split_whitespace().collect();
    if fields.len() < 18 {
        return None;
    }
    let ppid = fields[1].parse::<i32>().ok()?;
    let threads = fields[17].parse::<u64>().unwrap_or(1);
    Some(ProcStat { ppid, threads })
}

/// Walk a `pid -> ppid` map from `root_pid` and return every descendant PID.
pub fn collect_descendants(root_pid: i32, parent_by_pid: &BTreeMap<i32, i32>) -> Vec<i32> {
    let mut kids_by_parent: BTreeMap<i32, Vec<i32>> = BTreeMap::new();
    for (&pid, &ppid) in parent_by_pid {
        kids_by_parent.entry(ppid).or_default().push(pid);
    }
    let mut found = Vec::new();
    let mut stack = vec![root_pid];
    let mut visited = HashSet::new();
    visited.insert(root_pid);
    while let Some(current) = stack.pop() {
        if let Some(children) = kids_by_parent.get(&current) {
            for &child in children {
                if visited.insert(child) {
                    found.push(child);
                    stack.push(child);
                }
            }
        }
    }
    found
}

/// Check whether a process is alive and not a zombie/dead process on Linux.
pub fn is_pid_alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    #[cfg(unix)]
    {
        if nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_err() {
            return false;
        }
    }
    let Ok(stat_text) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    !matches!(read_proc_stat_state(&stat_text), Some("Z" | "X"))
}

fn read_proc_memory(pid: i32) -> Option<ProcMemory> {
    if let Ok(text) = fs::read_to_string(format!("/proc/{pid}/smaps_rollup")) {
        return Some(parse_smaps_rollup(&text));
    }
    if let Ok(text) = fs::read_to_string(format!("/proc/{pid}/status")) {
        return Some(parse_proc_status_rss(&text));
    }
    None
}

fn list_proc_parents() -> BTreeMap<i32, i32> {
    let mut parent_by_pid = BTreeMap::new();
    let Ok(entries) = fs::read_dir("/proc") else {
        return parent_by_pid;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(pid) = name_str.parse::<i32>() else {
            continue;
        };
        if let Ok(stat_text) = fs::read_to_string(format!("/proc/{pid}/stat"))
            && let Some(parsed) = parse_proc_stat(&stat_text)
        {
            parent_by_pid.insert(pid, parsed.ppid);
        }
    }
    parent_by_pid
}

/// Sample the server process and all descendant processes from `/proc`.
pub fn sample_process_tree(root_pid: i32, elapsed_sec: f64) -> Option<MemorySample> {
    let root_stat_text = fs::read_to_string(format!("/proc/{root_pid}/stat")).ok()?;
    if matches!(read_proc_stat_state(&root_stat_text), Some("Z" | "X")) {
        return None;
    }
    let root_stat = parse_proc_stat(&root_stat_text);
    let server = read_proc_memory(root_pid)?;
    let parent_by_pid = list_proc_parents();
    let kids = collect_descendants(root_pid, &parent_by_pid);
    let mut children_rss_kib = 0_u64;
    let mut children_pss_kib = 0_u64;
    let mut children_pss_available = true;
    for kid in &kids {
        let Some(mem) = read_proc_memory(*kid) else {
            continue;
        };
        children_rss_kib += mem.rss_kib;
        if !mem.pss_available || mem.pss_kib.is_none() {
            children_pss_available = false;
        } else if let Some(pss) = mem.pss_kib {
            children_pss_kib += pss;
        }
    }
    let server_pss_available = server.pss_available && server.pss_kib.is_some();
    let total_pss_available = server_pss_available && children_pss_available;
    Some(MemorySample {
        t_sec: to_fixed_num(elapsed_sec, 2),
        server_rss_kib: server.rss_kib,
        server_pss_kib: if server_pss_available {
            server.pss_kib
        } else {
            None
        },
        server_anon_kib: if server_pss_available {
            server.pss_anon_kib
        } else {
            None
        },
        server_file_kib: if server_pss_available {
            server.pss_file_kib
        } else {
            None
        },
        server_swap_kib: server.swap_kib,
        pss_available: total_pss_available,
        server_pss_available,
        threads: root_stat.map(|s| s.threads).unwrap_or(1),
        children_count: kids.len(),
        children_rss_kib,
        children_pss_kib: if children_pss_available {
            Some(children_pss_kib)
        } else {
            None
        },
        total_rss_kib: server.rss_kib + children_rss_kib,
        total_pss_kib: if total_pss_available {
            server.pss_kib.map(|p| p + children_pss_kib)
        } else {
            None
        },
    })
}

pub(crate) const PEAK_POLL_INTERVAL: Duration = Duration::from_millis(50);

const PF_FORKNOEXEC: u64 = 0x0000_0040;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProcStatusPeak {
    pub(crate) hwm_kib: Option<u64>,
    pub(crate) rss_kib: u64,
}

pub(crate) fn parse_proc_status_peak(text: &str) -> ProcStatusPeak {
    let mut hwm_kib = None;
    let mut rss_kib = 0_u64;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            hwm_kib = parse_leading_u64(rest);
        } else if let Some(rest) = line.strip_prefix("VmRSS:") {
            rss_kib = parse_leading_u64(rest).unwrap_or(0);
        }
    }
    ProcStatusPeak { hwm_kib, rss_kib }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProcIdentity {
    pub(crate) start_ticks: u64,
    pub(crate) has_own_image: bool,
}

pub(crate) fn parse_proc_identity(text: &str) -> Option<ProcIdentity> {
    let close = text.rfind(')')?;
    let rest = text.get(close + 2..)?.trim();
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let flags = fields.get(6)?.parse::<u64>().ok()?;
    let start_ticks = fields.get(19)?.parse::<u64>().ok()?;
    Some(ProcIdentity {
        start_ticks,
        has_own_image: flags & PF_FORKNOEXEC == 0,
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PeakReadings {
    pub(crate) server_hwm_kib: Option<u64>,
    /// The children peak is the larger of one poll's live helper `VmRSS` sum and the largest
    /// `VmHWM` among the helpers alive in that poll: a spike shorter than the poll interval is
    /// caught by a live helper's high-water mark, and a helper that has already exited adds
    /// nothing to a later poll. The total peak adds that same poll's children value to the
    /// dashboard's own `VmRSS`, so peaks that never overlapped are never added together. The
    /// largest helper `VmHWM` seen while a helper was alive is also reported on its own.
    pub(crate) children_peak_rss_kib: u64,
    pub(crate) total_peak_rss_kib: u64,
    pub(crate) largest_helper_hwm_kib: u64,
    pub(crate) max_children: usize,
    pub(crate) helpers_seen: usize,
    pub(crate) polls: u64,
}

#[derive(Debug)]
pub(crate) struct PeakTracker {
    root_pid: i32,
    helper_hwm_kib: BTreeMap<(i32, u64), u64>,
    readings: PeakReadings,
}

impl PeakTracker {
    pub(crate) fn new(root_pid: i32) -> Self {
        Self {
            root_pid,
            helper_hwm_kib: BTreeMap::new(),
            readings: PeakReadings::default(),
        }
    }

    pub(crate) fn poll(&mut self) {
        let root = self.root_pid;
        let Ok(root_stat) = fs::read_to_string(format!("/proc/{root}/stat")) else {
            return;
        };
        if matches!(read_proc_stat_state(&root_stat), Some("Z" | "X")) {
            return;
        }
        let Ok(root_status) = fs::read_to_string(format!("/proc/{root}/status")) else {
            return;
        };
        let server = parse_proc_status_peak(&root_status);
        if let Some(hwm) = server.hwm_kib {
            self.readings.server_hwm_kib = Some(self.readings.server_hwm_kib.unwrap_or(0).max(hwm));
        }
        let mut live_helpers = 0_usize;
        let mut helpers_rss_kib = 0_u64;
        let mut live_largest_hwm_kib = 0_u64;
        for kid in list_descendants(root) {
            let Some(identity) = fs::read_to_string(format!("/proc/{kid}/stat"))
                .ok()
                .and_then(|text| parse_proc_identity(&text))
            else {
                continue;
            };
            let Ok(status) = fs::read_to_string(format!("/proc/{kid}/status")) else {
                continue;
            };
            live_helpers += 1;
            let reading = parse_proc_status_peak(&status);
            let own_peak_kib = if identity.has_own_image {
                reading.hwm_kib.unwrap_or(0).max(reading.rss_kib)
            } else {
                0
            };
            let recorded = self
                .helper_hwm_kib
                .entry((kid, identity.start_ticks))
                .or_insert(0);
            *recorded = (*recorded).max(own_peak_kib);
            live_largest_hwm_kib = live_largest_hwm_kib.max(*recorded);
            if identity.has_own_image {
                helpers_rss_kib += reading.rss_kib;
            }
        }
        let children_peak_kib = helpers_rss_kib.max(live_largest_hwm_kib);
        let r = &mut self.readings;
        r.polls += 1;
        r.helpers_seen = self.helper_hwm_kib.len();
        r.max_children = r.max_children.max(live_helpers);
        r.largest_helper_hwm_kib = r.largest_helper_hwm_kib.max(live_largest_hwm_kib);
        r.children_peak_rss_kib = r.children_peak_rss_kib.max(children_peak_kib);
        r.total_peak_rss_kib = r.total_peak_rss_kib.max(server.rss_kib + children_peak_kib);
    }

    pub(crate) fn readings(&self) -> PeakReadings {
        self.readings.clone()
    }
}

fn read_task_children(pid: i32) -> Option<Vec<i32>> {
    let tasks = fs::read_dir(format!("/proc/{pid}/task")).ok()?;
    let mut any_children_file = false;
    let mut kids = Vec::new();
    for task in tasks.flatten() {
        if let Ok(text) = fs::read_to_string(task.path().join("children")) {
            any_children_file = true;
            kids.extend(
                text.split_whitespace()
                    .filter_map(|t| t.parse::<i32>().ok()),
            );
        }
    }
    any_children_file.then_some(kids)
}

fn list_descendants(root_pid: i32) -> Vec<i32> {
    let Some(first) = read_task_children(root_pid) else {
        return collect_descendants(root_pid, &list_proc_parents());
    };
    let mut visited = HashSet::from([root_pid]);
    let mut found = Vec::new();
    let mut stack = first;
    while let Some(pid) = stack.pop() {
        if !visited.insert(pid) {
            continue;
        }
        found.push(pid);
        stack.extend(read_task_children(pid).unwrap_or_default());
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_peak_reads_the_high_water_mark_and_current_rss() {
        let text = "Name:\tdash\nVmPeak:\t  900000 kB\nVmHWM:\t  424653 kB\nVmRSS:\t   57890 kB\n";
        assert_eq!(
            parse_proc_status_peak(text),
            ProcStatusPeak {
                hwm_kib: Some(424_653),
                rss_kib: 57_890
            }
        );
        assert_eq!(parse_proc_status_peak("State:\tZ (zombie)\n").hwm_kib, None);
    }

    #[test]
    fn identity_tells_a_child_that_has_not_exec_d_from_one_with_its_own_image() {
        let forked = "4242 (ai account) S 4000 4242 4242 0 -1 4194368 10 0 0 0 0 0 0 0 20 0 1 0 987654 1000 10";
        let executed = "4243 (nvidia-smi) S 4000 4243 4243 0 -1 4194304 10 0 0 0 0 0 0 0 20 0 1 0 987655 1000 10";
        assert_eq!(
            parse_proc_identity(forked),
            Some(ProcIdentity {
                start_ticks: 987_654,
                has_own_image: false
            })
        );
        assert_eq!(
            parse_proc_identity(executed),
            Some(ProcIdentity {
                start_ticks: 987_655,
                has_own_image: true
            })
        );
        assert_eq!(parse_proc_identity("4244 (short) S 1"), None);
    }

    #[cfg(target_os = "linux")]
    const TURNS_HELPER_PY: &str = "\
import sys
import time

delay = float(sys.argv[1])
hold = float(sys.argv[2])
mib = int(sys.argv[3])
time.sleep(delay)
blob = bytearray(mib * 1024 * 1024)
for offset in range(0, len(blob), 4096):
    blob[offset] = 1
time.sleep(hold)
del blob
time.sleep(0.35)
";

    #[cfg(target_os = "linux")]
    #[test]
    fn tracker_sums_helper_rss_from_one_poll_not_helper_lifetime_peaks() {
        const HOLD_MIB: u64 = 96;
        const SLACK_KIB: u64 = 48 * 1024;
        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("turns.py");
        std::fs::write(&script, TURNS_HELPER_PY).expect("write helper");
        let quoted = format!("'{}'", script.display());
        let mut root = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!(
                "python3 {quoted} 0.0 0.6 {HOLD_MIB} & python3 {quoted} 0.7 0.6 {HOLD_MIB} & wait"
            ))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn helper wrapper");
        let root_pid = i32::try_from(root.id()).expect("pid fits i32");
        let mut tracker = PeakTracker::new(root_pid);
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while std::time::Instant::now() < deadline {
            tracker.poll();
            if !is_pid_alive(root_pid) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = root.kill();
        let _ = root.wait();
        let readings = tracker.readings();
        let hold_kib = HOLD_MIB * 1024;
        assert!(
            readings.helpers_seen >= 2,
            "both helpers polled: {readings:?}"
        );
        assert!(
            readings.children_peak_rss_kib >= hold_kib,
            "the {HOLD_MIB} MiB hold must show up: {readings:?}"
        );
        assert!(
            readings.largest_helper_hwm_kib >= hold_kib,
            "each helper's own VmHWM stays a separate reading: {readings:?}"
        );
        assert!(
            readings.largest_helper_hwm_kib <= readings.children_peak_rss_kib + SLACK_KIB,
            "one helper at a time holds what both hold in turn: {readings:?}"
        );
        assert!(
            readings.children_peak_rss_kib <= hold_kib + SLACK_KIB,
            "the helpers hold in turn, so the children peak is one hold plus interpreter pages: {readings:?}"
        );
        assert!(
            readings.total_peak_rss_kib >= readings.children_peak_rss_kib,
            "the total includes the children: {readings:?}"
        );
        assert!(
            readings.total_peak_rss_kib <= readings.children_peak_rss_kib + SLACK_KIB,
            "the total is the wrapper plus the same simultaneous children: {readings:?}"
        );
    }

    #[cfg(target_os = "linux")]
    const SPIKE_HELPER_PY: &str = "\
import sys
import time

mib = int(sys.argv[1])
hold = float(sys.argv[2])
blob = bytearray(mib * 1024 * 1024)
for offset in range(0, len(blob), 4096):
    blob[offset] = 1
time.sleep(hold)
del blob
time.sleep(1.2)
";

    #[cfg(target_os = "linux")]
    #[test]
    fn tracker_gates_a_helper_spike_shorter_than_one_poll() {
        const SPIKE_MIB: u64 = 64;
        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("spike.py");
        std::fs::write(&script, SPIKE_HELPER_PY).expect("write helper");
        let quoted = format!("'{}'", script.display());
        let mut root = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!("python3 {quoted} {SPIKE_MIB} 0.3 & wait"))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn helper wrapper");
        let root_pid = i32::try_from(root.id()).expect("pid fits i32");
        std::thread::sleep(Duration::from_millis(1000));
        let mut tracker = PeakTracker::new(root_pid);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            tracker.poll();
            if !is_pid_alive(root_pid) {
                break;
            }
            std::thread::sleep(Duration::from_millis(90));
        }
        let _ = root.kill();
        let _ = root.wait();
        let readings = tracker.readings();
        let spike_kib = SPIKE_MIB * 1024;
        assert!(
            readings.helpers_seen >= 1,
            "the helper was polled: {readings:?}"
        );
        assert!(
            readings.largest_helper_hwm_kib >= spike_kib,
            "the helper's own high-water mark holds the spike: {readings:?}"
        );
        assert!(
            readings.children_peak_rss_kib >= spike_kib,
            "a spike shorter than one poll must still reach the gated children peak: {readings:?}"
        );
    }

    #[cfg(target_os = "linux")]
    const HOLD_HELPER_PY: &str = "\
import sys
import time

mib = int(sys.argv[1])
hold = float(sys.argv[2])
blob = bytearray(mib * 1024 * 1024)
for offset in range(0, len(blob), 4096):
    blob[offset] = 1
time.sleep(hold)
";

    #[cfg(target_os = "linux")]
    const HELPER_THEN_ROOT_HOLD_PY: &str = "\
import subprocess
import sys
import time

mib = int(sys.argv[1])
hold = float(sys.argv[2])
subprocess.run([sys.executable, sys.argv[3], str(mib), str(hold)], check=True)
blob = bytearray(mib * 1024 * 1024)
for offset in range(0, len(blob), 4096):
    blob[offset] = 1
time.sleep(hold)
";

    #[cfg(target_os = "linux")]
    #[test]
    fn tracker_keeps_an_exited_helper_peak_out_of_a_later_server_peak() {
        const HOLD_MIB: u64 = 96;
        const SLACK_KIB: u64 = 48 * 1024;
        let dir = tempfile::tempdir().expect("tempdir");
        let helper = dir.path().join("hold.py");
        let root_py = dir.path().join("hold_then_hold.py");
        std::fs::write(&helper, HOLD_HELPER_PY).expect("write helper");
        std::fs::write(&root_py, HELPER_THEN_ROOT_HOLD_PY).expect("write root");
        let mut root = std::process::Command::new("python3")
            .arg(&root_py)
            .arg(HOLD_MIB.to_string())
            .arg("0.6")
            .arg(&helper)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn root");
        let root_pid = i32::try_from(root.id()).expect("pid fits i32");
        let mut tracker = PeakTracker::new(root_pid);
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while std::time::Instant::now() < deadline {
            tracker.poll();
            if !is_pid_alive(root_pid) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = root.kill();
        let _ = root.wait();
        let readings = tracker.readings();
        let hold_kib = HOLD_MIB * 1024;
        assert!(
            readings.helpers_seen >= 1,
            "the helper was polled while it held: {readings:?}"
        );
        assert!(
            readings.largest_helper_hwm_kib >= hold_kib,
            "the exited helper's own peak stays a reading: {readings:?}"
        );
        assert!(
            readings.children_peak_rss_kib >= hold_kib,
            "its hold reached the children peak while it was live: {readings:?}"
        );
        assert!(
            readings.server_hwm_kib.is_some_and(|kib| kib >= hold_kib),
            "the root holds its own later peak: {readings:?}"
        );
        assert!(
            readings.total_peak_rss_kib <= hold_kib + SLACK_KIB,
            "the total never adds an exited helper's peak to the root's own later peak: {readings:?}"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn tracker_keeps_a_helper_peak_after_the_helper_exits() {
        let mut helper = std::process::Command::new("sleep")
            .arg("2")
            .spawn()
            .expect("spawn sleep helper");
        let root = i32::try_from(std::process::id()).expect("pid fits i32");
        let mut tracker = PeakTracker::new(root);
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while tracker.readings().helpers_seen == 0 && std::time::Instant::now() < deadline {
            tracker.poll();
            std::thread::sleep(Duration::from_millis(20));
        }
        let seen = tracker.readings();
        let _ = helper.kill();
        let _ = helper.wait();
        tracker.poll();
        let after = tracker.readings();
        assert!(seen.helpers_seen >= 1, "{seen:?}");
        assert!(seen.children_peak_rss_kib > 0, "{seen:?}");
        assert!(after.server_hwm_kib.is_some_and(|kib| kib > 0), "{after:?}");
        assert!(after.children_peak_rss_kib >= seen.children_peak_rss_kib);
        assert!(after.total_peak_rss_kib >= after.children_peak_rss_kib);
        assert!(after.polls > seen.polls);
    }
}
