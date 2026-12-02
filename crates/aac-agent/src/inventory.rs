//! Machine probe and executable presence, with unknown readings kept null.
use aac_core::{Cause, Failure};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};
use tokio::io::AsyncReadExt;

pub(crate) fn parse(platform: &str, text: &str) -> Value {
    crate::proof::scope(|| parse_proven(platform, text))
}
fn parse_proven(platform: &str, text: &str) -> Value {
    if !["linux", "mac", "windows"].contains(&platform) || !crate::proof::ascii(text) {
        return crate::proof::fallback();
    }
    for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
        let key = crate::proof::strip(key);
        // Invalid Mac totals are unavailable. The unsigned integer parser checks them below.
        if platform == "mac" && key == "memTotalB" {
            continue;
        }
        if key == "cpu" {
            for n in crate::proof::words(value) {
                crate::proof::decimal(n);
            }
        } else if [
            "cores",
            "coreCount",
            "load",
            "memTotalKb",
            "memTotalB",
            "memAvailKb",
            "diskTotalKb",
            "diskTotalB",
            "diskFreeKb",
            "diskFreeB",
            "cpuLoad",
            "cpuPct",
        ]
        .contains(&key)
        {
            crate::proof::decimal(crate::proof::strip(value));
        }
    }
    let values: BTreeMap<_, _> = text
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (crate::proof::strip(k), crate::proof::strip(v)))
        .collect();
    let n = |key: &str| {
        values
            .get(key)
            .filter(|s| !s.is_empty())
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|n| n.is_finite() && *n >= 0.0)
    };
    let lines = |key: &str| {
        text.lines()
            .filter_map(|l| l.strip_prefix(key))
            .map(crate::proof::strip)
            .collect::<Vec<_>>()
    };
    let counts = lines("coreCount=");
    let cores = if counts.is_empty() {
        n("cores").filter(|n| *n != 0.0)
    } else {
        counts
            .iter()
            .map(|s| {
                if !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) {
                    s.parse::<f64>().ok().filter(|n| *n > 0.0)
                } else {
                    None
                }
            })
            .collect::<Option<Vec<_>>>()
            .map(aac_num::ecma::sum)
    };
    let unsigned = |key: &str| {
        values
            .get(key)
            .filter(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
            .and_then(|s| s.parse::<f64>().ok())
    };
    let total = if platform == "mac" {
        unsigned("memTotalB").filter(|n| *n <= 9_007_199_254_740_991.0)
    } else {
        n("memTotalKb")
            .map(|n| n * 1024.0)
            .or_else(|| n("memTotalB"))
    }
    .filter(|n| *n != 0.0);
    let avail = if platform == "mac" {
        let pct = unsigned("memAvailPct").filter(|n| *n <= 100.0);
        // 100% returns the total itself: the product rounds one byte past it at the safe-integer limit.
        total.zip(pct).map(|(total, pct)| {
            if pct == 100.0 {
                total
            } else {
                total * pct / 100.0
            }
        })
    } else {
        n("memAvailKb").map(|n| n * 1024.0)
    };
    let disk_total = n("diskTotalKb")
        .map(|n| n * 1024.0)
        .or_else(|| n("diskTotalB"));
    let disk_free = n("diskFreeKb")
        .map(|n| n * 1024.0)
        .or_else(|| n("diskFreeB"));
    if cores.is_none() && total.is_none() && disk_total.is_none() {
        return Value::Null;
    }
    let cpu = if platform == "linux" {
        values
            .get("cpu")
            .and_then(|s| {
                crate::proof::words(s)
                    .map(str::parse::<f64>)
                    .collect::<Result<Vec<_>, _>>()
                    .ok()
            })
            .filter(|v| v.len() >= 4 && v.iter().all(|n| n.is_finite()))
            .map(|v| {
                // status-collectors.ts linuxCpuTimes, operation for operation: a reduce from 0,
                // then `total - (idle + iowait)` (other groupings round fractional counters apart).
                let total = aac_num::ecma::sum(v.iter().take(8).copied());
                let idle = v[3] + v.get(4).copied().unwrap_or(0.0);
                json!({"busy":total - idle,"total":total})
            })
    } else {
        None
    };
    let loads = lines("cpuLoad=");
    let busy = if platform == "windows" && !loads.is_empty() {
        loads
            .iter()
            .map(|s| {
                if s.is_empty() {
                    None
                } else {
                    s.parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.0)
                }
            })
            .collect::<Option<Vec<_>>>()
            .map(|v| {
                aac_num::ecma::math_round(aac_num::ecma::sum(v.iter().copied()) / v.len() as f64)
                    .min(100.0)
            })
    } else {
        n("cpuPct")
            .and_then(|n| {
                if platform == "mac" {
                    cores.map(|c| n / c)
                } else {
                    Some(n)
                }
            })
            .map(|n| aac_num::ecma::math_round(n).min(100.0))
    };
    let disk = match (disk_total, disk_free) {
        (Some(t), Some(f)) if t > 0.0 => {
            let mount = values.get("mount").copied().unwrap_or("/");
            let mount = mount
                .chars()
                .map(|c| if c < ' ' || c == '\u{7f}' { ' ' } else { c })
                .collect::<String>();
            let mount = crate::proof::strip(&mount);
            let mount = if mount.is_empty() || aac_core::scrub(mount).as_str() != mount {
                "/".into()
            } else if mount.chars().count() > 80 {
                format!("{}...", mount.chars().take(79).collect::<String>())
            } else {
                mount.to_string()
            };
            json!({"mount":mount,"freeBytes":f,"totalBytes":t})
        }
        _ => Value::Null,
    };
    let mut row = json!({"cores":cores,"load1":n("load"),"busyPct":busy,"memAvailableBytes":avail,"memTotalBytes":total,"disk":disk,"cpuTimes":cpu});
    if row["disk"].is_null() {
        row["diskError"] = "The machine did not report its system disk.".into();
    }
    if total.is_none() || avail.is_none() {
        row["memoryError"] = "The machine did not report its memory.".into();
    }
    if if platform == "linux" {
        cpu.is_none()
    } else {
        busy.is_none()
    } {
        row["cpuError"] = "The machine did not report its CPU.".into();
    }
    row
}

pub(crate) async fn run(args: &Value) -> Result<Value, Failure> {
    // Batch only the parser fixture boundary; production still refuses all arguments.
    #[cfg(feature = "parity-fixtures")]
    if let Some(probes) = args["probes"].as_array() {
        if probes.len() > 256 {
            return Err(Failure::new(Cause::Refused, "fixture batch too large"));
        }
        return Ok(Value::Array(
            probes
                .iter()
                .map(|p| match (p["platform"].as_str(), p["probe"].as_str()) {
                    (Some(platform), Some(text)) => parse(platform, text),
                    _ => crate::proof::fallback(),
                })
                .collect(),
        ));
    }

    #[cfg(feature = "parity-fixtures")]
    if let (Some(platform), Some(probe)) = (args["platform"].as_str(), args["probe"].as_str()) {
        return Ok(parse(platform, probe));
    }
    if args.as_object().is_none_or(|o| !o.is_empty()) {
        return Err(Failure::new(Cause::Refused, "inventory takes no arguments"));
    }
    let platform = if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    };
    let script = match platform {
        "windows" => include_str!("probes/windows.txt"),
        "mac" => include_str!("probes/mac.txt"),
        _ => include_str!("probes/linux.txt"),
    };
    let mut command = if platform == "windows" {
        let mut c = tokio::process::Command::new("powershell.exe");
        c.args(["-NoProfile", "-NonInteractive", "-Command", script]);
        c
    } else {
        let mut c = tokio::process::Command::new("/bin/sh");
        c.args(["-c", script]);
        c
    };
    command
        .kill_on_drop(true)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut child = command
        .spawn()
        .map_err(|_| Failure::new(Cause::NotInstalled, "machine probe unavailable"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| Failure::new(Cause::Bug, "probe pipe unavailable"))?;
    let mut bytes = Vec::new();
    stdout.take(65537).read_to_end(&mut bytes).await?;
    // No helper stands behind this verb: unreadable probe output is a failure (G-02).
    if bytes.len() > 65536 {
        return Err(Failure::new(
            Cause::OutputTooLarge,
            "machine probe output too large",
        ));
    }
    let _ = child.wait().await?;
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return Err(Failure::new(
            Cause::Damaged,
            "machine probe output unreadable",
        ));
    };
    let sample = parse(platform, text);
    if sample == crate::proof::fallback() {
        return Err(Failure::new(
            Cause::Damaged,
            "machine probe output unreadable",
        ));
    }
    let mut tools = BTreeMap::new();
    for name in [
        "claude",
        "codex",
        "python3",
        "node",
        "bun",
        "ssh",
        "pm-mail",
        "browser-check",
        "simlock",
    ] {
        let present =
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).any(|p| {
                executable(&p.join(name))
                    || (cfg!(windows)
                        && ["exe", "cmd", "bat"]
                            .iter()
                            .any(|e| executable(&p.join(format!("{name}.{e}")))))
            });
        tools.insert(name, present);
    }
    Ok(json!({"schemaVersion":1,"machine":sample,"tools":tools}))
}
fn executable(path: &Path) -> bool {
    let Ok(m) = std::fs::metadata(path) else {
        return false;
    };
    if !m.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        m.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(test)]
mod tests {
    /// status-collectors.ts sums with `reduce((sum, v) => sum + v, 0)`, from +0, so a list of `-0` sums to +0 there
    /// (tests/spec/num/ecma.json `sums`). Rust's `Iterator::sum` starts from -0 and kept the -0 these readings had.
    #[test]
    fn sums_start_from_positive_zero_as_typescript_does() {
        let positive_zero =
            |v: &serde_json::Value| v.as_f64().is_some_and(|n| n == 0.0 && n.is_sign_positive());
        let windows = super::parse_proven(
            "windows",
            "coreCount=2\nmemTotalB=1\ncpuLoad=-0\ncpuLoad=-0\n",
        );
        assert!(positive_zero(&windows["busyPct"]), "{windows}");
    }

    #[test]
    fn mac_memory_uses_the_reported_percentage_and_ignores_page_counts() {
        let probe = "memTotalB=17179869184\npageSize=16384\npagesAvail=368894\n";
        let measured = super::parse("mac", &format!("{probe}memAvailPct=67\n"));
        assert_eq!(
            measured["memAvailableBytes"].as_f64(),
            Some(11_510_512_353.28)
        );
        assert!(measured.get("memoryError").is_none());

        let missing = super::parse("mac", probe);
        assert!(missing["memAvailableBytes"].is_null());
        assert_eq!(
            missing["memoryError"],
            "The machine did not report its memory."
        );
    }

    #[test]
    fn mac_memory_at_100_percent_returns_the_total_itself() {
        let limit = super::parse("mac", "memTotalB=9007199254740985\nmemAvailPct=100\n");
        assert_eq!(
            limit["memAvailableBytes"].as_f64(),
            Some(9_007_199_254_740_985.0)
        );
        assert_eq!(
            limit["memTotalBytes"].as_f64(),
            Some(9_007_199_254_740_985.0)
        );
        assert!(limit.get("memoryError").is_none());
        let whole = super::parse("mac", "memTotalB=17179869184\nmemAvailPct=100\n");
        assert_eq!(whole["memAvailableBytes"].as_f64(), Some(17_179_869_184.0));
    }

    #[test]
    fn mac_memory_empty_fields_keep_the_other_readings() {
        // The wire shapes the strict shell probe emits when a memory source fails.
        for probe in [
            "memTotalB=\nmemAvailPct=67\n",
            "memTotalB=17179869184\nmemAvailPct=\n",
        ] {
            let row = super::parse(
                "mac",
                &format!("cores=8\ncpuPct=32\ndiskTotalKb=10\ndiskFreeKb=5\n{probe}"),
            );
            assert!(row["memAvailableBytes"].is_null(), "{probe}");
            assert_eq!(row["memoryError"], "The machine did not report its memory.");
            assert_eq!(row["cores"].as_f64(), Some(8.0));
            assert_eq!(row["busyPct"].as_f64(), Some(4.0));
            assert!(row["disk"].is_object(), "{probe}");
        }
    }

    #[test]
    #[cfg_attr(windows, ignore = "the Mac shell probe runs /bin/sh")]
    fn mac_shell_probe_publishes_memory_only_from_clean_successful_sources() {
        // The checked-in probe runs with stubbed commands, never against a real Mac.
        let run = |memsize: &str, level: &str, pressure: &str| {
            let stubs = format!(
                concat!(
                    "sysctl() {{ case \"$2\" in hw.ncpu) printf '8\\n' ;; ",
                    "vm.loadavg) printf '{{ 1.50 1.50 1.50 }}\\n' ;; ",
                    "hw.memsize) {memsize} ;; kern.memorystatus_level) {level} ;; esac; }}; ",
                    "memory_pressure() {{ {pressure}; }}; ",
                    "ps() {{ printf '32\\n'; }}; ",
                    "df() {{ printf 'Filesystem 1024-blocks Used Available Capacity Mounted\\n",
                    "/dev/x 100 50 50 50%% /\\n'; }}; "
                ),
                memsize = memsize,
                level = level,
                pressure = pressure
            );
            let output = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(format!("{stubs}{}", include_str!("probes/mac.txt")))
                .output()
                .expect("the probe runs under /bin/sh");
            String::from_utf8(output.stdout).expect("the probe prints ASCII")
        };
        let unavailable = |out: &str| {
            let row = super::parse("mac", out);
            assert!(row["memAvailableBytes"].is_null(), "{out}");
            assert_eq!(row["memoryError"], "The machine did not report its memory.");
            // CPU and disk stand while memory is unavailable.
            assert_eq!(row["busyPct"].as_f64(), Some(4.0));
            assert!(row["disk"].is_object(), "{out}");
        };
        let good = "printf '17179869184\\n'";
        // M1: hw.memsize must exit 0 with exactly one clean decimal.
        for memsize in [
            "printf '17179869184\\n'; return 1",
            "printf '17179869184\\ninvalid\\n'",
            "printf 'bad\\nmemTotalB=2147483648\\n'",
            "printf ''",
            "printf 'N/A\\n'",
        ] {
            let out = run(memsize, "printf '67\\n'", "return 1");
            assert!(out.contains("memTotalB=\n"), "{out}");
            unavailable(&out);
        }
        // M2: memory_pressure must exit 0 with one unconflicted percentage.
        for pressure in [
            "printf 'System-wide memory free percentage: 67%%\\n'; return 1",
            "printf 'System-wide memory free percentage: 67%%\\nSystem-wide memory free percentage: 40%%\\n'",
            "printf ''",
            "printf 'System-wide memory free percentage: N/A%%\\n'",
        ] {
            let out = run(good, "return 1", pressure);
            assert!(out.contains("memAvailPct=\n"), "{out}");
            unavailable(&out);
        }
        // A CRLF right after the percent sign and an ordinary report keep their valid reading.
        for pressure in [
            "printf 'System-wide memory free percentage: 67%%\\r\\n'",
            "printf 'Pages free: 6344\\nSystem-wide memory free percentage: 67%%\\n'",
        ] {
            let out = run(good, "return 1", pressure);
            assert!(out.contains("memAvailPct=67\n"), "{out}");
            let row = super::parse("mac", &out);
            assert_eq!(row["memAvailableBytes"].as_f64(), Some(11_510_512_353.28));
            assert!(row.get("memoryError").is_none());
        }
        let out = run(good, "printf '67\\n'", "return 1");
        assert!(out.contains("memTotalB=17179869184\n"), "{out}");
        assert!(out.contains("memAvailPct=67\n"), "{out}");
    }
}
