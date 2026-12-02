//! `aac-xtask reimport-hours`: re-read one tool's source logs for a chosen UTC hour range
//! and replace those hours (and their per-message records) in the store with the re-read.
//!
//! A collector fix (a dedupe change, a token split) otherwise reaches only the last 72
//! hours; older hours keep what was read then. This command runs the usage scanner over
//! the range, shapes its rows exactly as a live pass does (same pricing), and hands the
//! store a whole-hour replacement (`activity::reimport_hours`). `--dry-run` prints the
//! before/after totals and writes nothing. A range whose source logs are gone (the scan
//! finds no records in it, or no reader at all) is refused: replacing stored history with
//! nothing is never what a re-read means.

use std::collections::HashMap;
use std::error::Error;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Mutex;

use aac_store::collect::{self, Pricing, PricingResolution, Rates};
use aac_store::scan_row::{Interner, ScanMessage, ScanRow};
use aac_store::{activity, contract, ops, report};
use serde_json::{Value, json};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const USAGE: &str = "Usage: aac-xtask reimport-hours --computer <id> --tool <kind> \
--from <ISO hour> --to <ISO hour> [--ccs-home <dir>] [--store <dir>] [--dry-run] \
[--answer <file>] [--scan-bin <path>] [--home <dir>]\n\
Hours are UTC hour starts (2026-11-01T00:00:00Z), both ends included. Without --answer \
the aac-usage-scan binary is run ($AAC_USAGE_SCAN, else PATH) against --home (default: \
this process's home). The store defaults to <ccs-home>/store (ccs-home: $CCS_HOME). \
Stop the dashboard first: the store opens under its lock.";

struct Options {
    computer: String,
    tool: String,
    from_ms: u64,
    to_ms: u64,
    ccs_home: Option<PathBuf>,
    store: Option<PathBuf>,
    dry_run: bool,
    answer: Option<PathBuf>,
    scan_bin: Option<PathBuf>,
    home: Option<PathBuf>,
}

fn parse(args: &[String]) -> Result<Options> {
    let mut o = Options {
        computer: String::new(),
        tool: String::new(),
        from_ms: 0,
        to_ms: 0,
        ccs_home: None,
        store: None,
        dry_run: false,
        answer: None,
        scan_bin: None,
        home: None,
    };
    let (mut seen_from, mut seen_to) = (false, false);
    let mut i = 0;
    let value = |i: &mut usize, flag: &str| -> Result<String> {
        *i += 1;
        args.get(*i)
            .cloned()
            .ok_or_else(|| format!("{flag} needs a value").into())
    };
    while i < args.len() {
        match args[i].as_str() {
            "--computer" => o.computer = value(&mut i, "--computer")?,
            "--tool" => o.tool = value(&mut i, "--tool")?,
            "--ccs-home" => o.ccs_home = Some(PathBuf::from(value(&mut i, "--ccs-home")?)),
            "--store" => o.store = Some(PathBuf::from(value(&mut i, "--store")?)),
            "--answer" => o.answer = Some(PathBuf::from(value(&mut i, "--answer")?)),
            "--scan-bin" => o.scan_bin = Some(PathBuf::from(value(&mut i, "--scan-bin")?)),
            "--home" => o.home = Some(PathBuf::from(value(&mut i, "--home")?)),
            "--from" => {
                seen_from = true;
                let text = value(&mut i, "--from")?;
                o.from_ms = contract::parse_iso(&text)
                    .filter(|ms| ms % contract::HOUR_MS == 0)
                    .ok_or("--from is not a UTC hour start")?;
            }
            "--to" => {
                seen_to = true;
                let text = value(&mut i, "--to")?;
                o.to_ms = contract::parse_iso(&text)
                    .filter(|ms| ms % contract::HOUR_MS == 0)
                    .ok_or("--to is not a UTC hour start")?;
            }
            "--dry-run" => o.dry_run = true,
            "-h" | "--help" => return Err(USAGE.into()),
            other => return Err(format!("unknown argument {other}\n{USAGE}").into()),
        }
        i += 1;
    }
    if !contract::ident_ok(&o.computer) || !contract::ident_ok(&o.tool) || !seen_from || !seen_to {
        return Err(USAGE.into());
    }
    if o.from_ms > o.to_ms {
        return Err("--from is after --to".into());
    }
    Ok(o)
}

/// The live pass's pricing seam (`ResolverPricing` in aac-http): the models.dev resolver
/// over the registry cache the dashboard keeps fresh, memoized per run.
struct Pricer {
    resolver: Mutex<aac_views::pricing::Resolver>,
    resolved: Mutex<HashMap<(String, Option<String>), PricingResolution>>,
}

impl Pricing for Pricer {
    fn resolve(&self, model: &str, provider: Option<&str>) -> PricingResolution {
        let key = (model.to_owned(), provider.map(str::to_owned));
        if let Some(found) = self
            .resolved
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&key)
        {
            return found.clone();
        }
        let mut resolver = self.resolver.lock().unwrap_or_else(|p| p.into_inner());
        let resolution = resolver.get_model_pricing_with_source(model, provider, None);
        let rates = resolution.pricing.rates;
        let found = PricingResolution {
            rates: Rates {
                input: rates.input_per_million,
                output: rates.output_per_million,
                cache_creation: rates.cache_creation_per_million,
                cache_read: rates.cache_read_per_million,
            },
            source: resolution.source.as_str().to_string(),
        };
        self.resolved
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key, found.clone());
        found
    }
}

/// The scanner's answer bytes: a given file, or one scan of the tool's logs.
fn scan_answer(o: &Options) -> Result<Vec<u8>> {
    if let Some(path) = &o.answer {
        return Ok(std::fs::read(path)?);
    }
    let bin = o
        .scan_bin
        .clone()
        .or_else(|| std::env::var_os("AAC_USAGE_SCAN").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("aac-usage-scan"));
    let request = json!({
        "kinds": [&o.tool],
        "minDateMs": o.from_ms,
        "messages": true,
        "cwd": true,
        "deadlineMs": 120_000,
        "presence": true,
    });
    let mut cmd = std::process::Command::new(&bin);
    cmd.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped());
    if let Some(home) = &o.home {
        cmd.env("HOME", home);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot run the usage scanner {}: {e}", bin.display()))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(request.to_string().as_bytes())?;
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err(format!("the usage scanner exited with {}", output.status).into());
    }
    Ok(output.stdout)
}

/// Run `aac-xtask reimport-hours`.
pub fn run(args: &[String]) -> Result<()> {
    let o = parse(args)?;
    let ccs_home = o
        .ccs_home
        .clone()
        .or_else(|| std::env::var_os("CCS_HOME").map(PathBuf::from))
        .ok_or("--ccs-home (or $CCS_HOME) is required")?;
    let store_dir = o.store.clone().unwrap_or_else(|| ccs_home.join("store"));
    let from_h = (o.from_ms / contract::HOUR_MS) as u32;
    let to_h = (o.to_ms / contract::HOUR_MS) as u32;
    let now = aac_store::engine::now_ms() as i64;

    let bytes = scan_answer(&o)?;
    let answer: Value = serde_json::from_slice(&bytes)?;
    if answer["version"] != 2 || answer["reader"]["name"] != "aac-usage-scan" {
        return Err("the scan answer is not an aac-usage-scan v2 answer".into());
    }
    if answer["truncated"] == true || answer["messagesCut"] == true {
        return Err(
            "the scan was cut short (truncated or messagesCut): narrow the range and run again"
                .into(),
        );
    }
    let state = answer["kinds"][&o.tool]["state"].as_str().unwrap_or("");
    if state.is_empty() {
        return Err(format!("the scan answer holds no read for {}", o.tool).into());
    }

    let mut interner = Interner::default();
    let typed = |rows: &Value, interner: &mut Interner| -> Vec<ScanRow> {
        rows.as_array()
            .map(|list| {
                list.iter()
                    .map(|row| ScanRow::from_value(row, interner))
                    .collect()
            })
            .unwrap_or_default()
    };
    let rows_all = typed(&answer["rows"], &mut interner);
    let srows_all = typed(&answer["srows"], &mut interner);
    let msgs_all: Vec<ScanMessage> = answer["messages"]
        .as_array()
        .map(|list| {
            list.iter()
                .map(|msg| ScanMessage::from_value(msg, &mut interner))
                .collect()
        })
        .unwrap_or_default();
    let rows: Vec<&ScanRow> = rows_all
        .iter()
        .filter(|row| &*row.kind == o.tool.as_str())
        .collect();
    let srows: Vec<&ScanRow> = srows_all
        .iter()
        .filter(|row| &*row.kind == o.tool.as_str())
        .collect();
    let msgs: Vec<&ScanMessage> = msgs_all
        .iter()
        .filter(|msg| &*msg.kind == o.tool.as_str())
        .collect();

    // What of the re-read falls in the chosen range? Nothing at all means the source logs
    // are gone (or never held this range): refuse rather than erase stored history.
    let in_range_rows = rows.iter().filter(|row| {
        row.hour
            .as_deref()
            .and_then(|hour| contract::parse_iso(&format!("{}:00Z", hour.replace(' ', "T"))))
            .is_some_and(|ms| (o.from_ms..=o.to_ms).contains(&ms))
    });
    let in_range_msgs = msgs.iter().filter(|msg| {
        msg.at.is_some_and(|at| {
            at >= 0 && (o.from_ms..o.to_ms + contract::HOUR_MS).contains(&(at as u64))
        })
    });
    if state == "not_installed" || (in_range_rows.count() == 0 && in_range_msgs.count() == 0) {
        return Err(format!(
            "no {} source records in the chosen range (scan state {state}): the logs are gone \
             or hold nothing there; stored hours are left as they are",
            o.tool
        )
        .into());
    }

    let pricing = Pricer {
        resolver: Mutex::new(aac_views::pricing::Resolver::new(&ccs_home)),
        resolved: Mutex::new(HashMap::new()),
    };
    let mut worker = collect::worker_from_rows(&rows, &srows, &o.computer, now, &pricing);
    let (list, future) = collect::report_messages(&msgs, now, &pricing);
    if !list.is_empty() {
        worker["reportMessages"] = Value::Array(list);
    }
    if future > 0 {
        let total = worker["futureDated"].as_u64().unwrap_or(0) + future;
        worker["futureDated"] = json!(total);
    }
    let unreadable = answer["kinds"][&o.tool]["unreadableRecords"].as_u64();
    let value = report::rows_report(&report::RowsReportArgs {
        computer: &o.computer,
        tool: &o.tool,
        data: &[worker],
        kind: "backfill",
        read_at: now,
        complete: state == "ok",
        unreadable_records: unreadable,
        cause: Some("reimport"),
        now,
    });
    let reports = report::contract_reports(&[value])?;
    let report = reports
        .into_iter()
        .next()
        .ok_or("the re-read shaped no report")?;

    let engine = ops::open_engine(&store_dir.to_string_lossy(), None, None).map_err(|e| {
        format!(
            "cannot open the store at {} (is the dashboard running?): {e}",
            store_dir.display()
        )
    })?;
    let result = activity::reimport_hours(&engine, &report, from_h, to_h, o.dry_run)
        .map_err(|e| e.to_string())?;
    println!(
        "{} {} hours {}..={} ({}): cells {} -> {}, tokens {} -> {}, messages {} -> {}",
        if o.dry_run {
            "would re-import"
        } else {
            "re-imported"
        },
        o.tool,
        from_h,
        to_h,
        o.computer,
        result.before.cells,
        result.after.cells,
        result.before.tokens,
        result.after.tokens,
        result.before.messages,
        result.after.messages,
    );
    if !o.dry_run {
        println!(
            "cells put {}, deleted {}; messages kept {}; hours cleared {}; events {}",
            result.put, result.deleted, result.messages, result.cleared_hours, result.events
        );
    }
    let _ = engine.close();
    Ok(())
}
