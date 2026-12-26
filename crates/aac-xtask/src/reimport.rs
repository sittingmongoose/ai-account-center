//! `aac-xtask reimport-hours`: re-read one tool's source logs for a chosen UTC hour range
//! and add only missing per-message records to the store (never deleting, clearing, lowering,
//! or overwriting stored records or hour cells).
//!
//! Hour cells remain authoritative from the live path; re-read hour totals are compared against
//! stored totals and reported per hour (`higher`, `lower`, `missing_in_store`,
//! `missing_in_reread`). Same-key message conflicts keep the stored record and are counted in
//! the report. `--dry-run` previews from a read-only snapshot without writing or taking the
//! writer lock.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use aac_store::claude_copies::{Copies, HISTORY_OWNERS, LIVE_OWNERS, Owners};
use aac_store::collect::{self, Price, Pricing, PricingResolution, Rates};
use aac_store::scan_row::{Interner, ScanMessage, ScanRow};
use aac_store::{activity, analytics_cache, contract, ops, report};
use serde_json::{Value, json};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const USAGE: &str = "Usage: aac-xtask reimport-hours --computer <id> --tool <kind> \
--from <ISO hour> --to <ISO hour> [--ccs-home <dir>] [--store <dir>] [--dry-run] \
[--answer <file>] [--scan-bin <path>] [--home <dir>]\n\
Hours are UTC hour starts (2026-11-01T00:00:00Z), both ends included. Additive only: adds \
missing per-message records and reports conflicts and per-hour cell differences without \
changing stored cells or messages. Use a scan with messages for --answer. Otherwise run \
aac-usage-scan ($AAC_USAGE_SCAN, else PATH) against --home (default: this process's home). \
The store defaults to <ccs-home>/store (ccs-home: $CCS_HOME). \
Stop the dashboard before applying additions. A dry run opens the store read-only.";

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

impl Options {
    fn to_end_ms(&self) -> u64 {
        self.to_ms.saturating_add(contract::HOUR_MS)
    }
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

struct Pricer {
    resolver: Mutex<aac_views::pricing::Resolver>,
    resolved: Mutex<HashMap<(String, Option<String>), PricingResolution>>,
}

fn price_of(pricing: &aac_views::pricing::Pricing) -> Price {
    pricing.holdings().clone().map(|rates| Rates {
        input: rates.input_per_million,
        output: rates.output_per_million,
        cache_creation: rates.cache_creation_per_million,
        cache_read: rates.cache_read_per_million,
    })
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
        let price = price_of(&resolution.pricing);
        let found = PricingResolution {
            price,
            source: resolution.source.as_str().to_string(),
        };
        self.resolved
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key, found.clone());
        found
    }
}

fn scan_answer(o: &Options) -> Result<Value> {
    if let Some(path) = &o.answer {
        return Ok(serde_json::from_slice(&std::fs::read(path)?)?);
    }
    scan(
        o,
        json!({
            "kinds": [&o.tool],
            "minDateMs": o.from_ms,
            "messagesBeforeMs": o.to_end_ms(),
            "messages": true,
            "cwd": true,
            "deadlineMs": 120_000,
            "presence": true,
        }),
    )
}

fn claude_sessions(o: &Options, answer: &Value) -> Result<Value> {
    let listed = |answer: &Value| answer["kinds"]["claude"]["fingerprints"].clone();
    let sessions = listed(answer);
    if o.answer.is_some() || sessions.as_object().is_some_and(|list| !list.is_empty()) {
        return Ok(sessions);
    }
    let answer = scan(
        o,
        json!({
            "kinds": ["claude"],
            "minDateMs": o.from_ms,
            "deadlineMs": 120_000,
            "presence": true,
        }),
    )?;
    Ok(listed(&answer))
}

fn scan(o: &Options, mut request: Value) -> Result<Value> {
    let bin = o
        .scan_bin
        .clone()
        .or_else(|| std::env::var_os("AAC_USAGE_SCAN").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("aac-usage-scan"));
    let cache = tempfile::tempdir()?;
    let run_scan = |request: &Value| -> Result<std::process::Output> {
        let mut cmd = std::process::Command::new(&bin);
        cmd.stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .env("CCS_HOME", cache.path());
        if let Some(home) = &o.home {
            cmd.env(if cfg!(windows) { "USERPROFILE" } else { "HOME" }, home);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("cannot run the usage scanner {}: {e}", bin.display()))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(request.to_string().as_bytes())?;
        }
        Ok(child.wait_with_output()?)
    };
    let mut output = run_scan(&request)?;
    if output.status.code() == Some(1)
        && output.stderr.trim_ascii() == b"aac-usage-scan: request has unknown fields"
    {
        request
            .as_object_mut()
            .expect("scanner request object")
            .shift_remove("messagesBeforeMs");
        output = run_scan(&request)?;
    }
    std::io::stderr().write_all(&output.stderr)?;
    if !output.status.success() {
        return Err(format!("the usage scanner exited with {}", output.status).into());
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn copies_counted_elsewhere(
    store: &Path,
    computer: &str,
    prints: &Value,
    files_with_usage: impl Iterator<Item = Arc<str>>,
) -> Result<HashSet<Arc<str>>> {
    let sessions: HashMap<&str, (&str, bool)> = prints
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(file, print)| {
            let name = print["claudeName"]
                .as_str()
                .filter(|name| !name.is_empty())?;
            Some((file.as_str(), (name, print["claudeMirror"].as_bool()?)))
        })
        .collect();
    let mut copies: Vec<(Arc<str>, &str)> = Vec::new();
    for file in files_with_usage.collect::<HashSet<_>>() {
        let (name, copied) = *sessions.get(&*file).ok_or(
            "the scan does not say which Claude sessions are copies from another computer; run it again",
        )?;
        if copied {
            copies.push((file, name));
        }
    }
    if copies.is_empty() {
        return Ok(HashSet::new());
    }
    let saved = |key| -> Result<Owners> {
        let bytes = analytics_cache::read_only(store, key).map_err(|e| e.to_string())?;
        Ok(match bytes {
            Some(bytes) => serde_json::from_slice(&bytes)?,
            None => Owners::new(),
        })
    };
    let (live, history) = (saved(LIVE_OWNERS)?, saved(HISTORY_OWNERS)?);
    let mut rule = Copies::among(
        live.values()
            .chain([computer])
            .map(str::to_owned)
            .collect::<HashSet<_>>(),
    );
    rule.whole_answer_from(computer);
    rule.observe(
        computer,
        sessions.values().copied(),
        copies.iter().map(|(_, name)| *name),
    );
    let owners = rule.owners(&live, &history);
    Ok(copies
        .into_iter()
        .filter(|(_, name)| !rule.counts_here(&owners, computer, name))
        .map(|(file, _)| file)
        .collect())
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

    let answer = scan_answer(&o)?;
    if answer["version"] != 2 || answer["reader"]["name"] != "aac-usage-scan" {
        return Err("the scan answer is not an aac-usage-scan v2 answer".into());
    }
    if answer["truncated"] == true || answer["messagesCut"] == true {
        let detail = if o.from_ms == o.to_ms {
            "cannot verify coverage of the requested hour"
        } else {
            "narrow the range and run again"
        };
        return Err(format!("the scan was cut short (truncated or messagesCut): {detail}").into());
    }
    if answer["kinds"][&o.tool]["state"]
        .as_str()
        .is_none_or(str::is_empty)
    {
        return Err(format!("the scan answer holds no read for {}", o.tool).into());
    }
    if !answer["messages"].is_array() {
        return Err(
            "the scan answer holds no messages array (run the scanner with messages: true)".into(),
        );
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
    let to_end_ms = o.to_end_ms();
    let elsewhere = if o.tool == "claude" {
        let rows = rows_all.iter().chain(&srows_all).map(|row| &row.file);
        let files = rows
            .chain(msgs_all.iter().map(|msg| &msg.file))
            .filter(|file| !file.is_empty())
            .cloned();
        copies_counted_elsewhere(
            &store_dir,
            &o.computer,
            &claude_sessions(&o, &answer)?,
            files,
        )?
    } else {
        HashSet::new()
    };
    let rows: Vec<_> = rows_all
        .iter()
        .filter(|row| &*row.kind == o.tool.as_str() && !row.file.is_empty())
        .filter(|row| !elsewhere.contains(&row.file))
        .collect();
    let srows: Vec<&ScanRow> = srows_all
        .iter()
        .filter(|row| &*row.kind == o.tool.as_str() && !elsewhere.contains(&row.file))
        .collect();
    let (copied, msgs): (Vec<&ScanMessage>, Vec<&ScanMessage>) = msgs_all
        .iter()
        .filter(|msg| {
            &*msg.kind == o.tool.as_str()
                && !msg.file.is_empty()
                && msg.at.is_some_and(|at| {
                    at >= 0 && (at as u64) >= o.from_ms && (at as u64) < to_end_ms
                })
        })
        .partition(|msg| elsewhere.contains(&msg.file));

    let pricing = Pricer {
        resolver: Mutex::new(aac_views::pricing::Resolver::new(&ccs_home)),
        resolved: Mutex::new(HashMap::new()),
    };
    let mut worker = collect::worker_from_rows(&rows, &srows, &o.computer, now, &pricing);
    let (list, future) = collect::report_messages(&msgs, now, &pricing);
    if list.len() > contract::MAX_MESSAGES {
        return Err("the scan has more messages than a report can hold; narrow the range".into());
    }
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
        complete: false,
        unreadable_records: unreadable,
        cause: Some("reimport"),
        now,
    });
    let reports = report::contract_reports(&[value])?;
    let report = reports
        .into_iter()
        .next()
        .ok_or("the re-read shaped no report")?;

    let preview = activity::preview_reimport_hours(&store_dir, &report, from_h, to_h)
        .map_err(|e| e.to_string())?;
    let result = if o.dry_run {
        preview
    } else if preview.messages_added == 0 {
        let mut noop = preview;
        noop.dry_run = false;
        noop
    } else {
        let engine = ops::open_engine(&store_dir.to_string_lossy(), None, None).map_err(|e| {
            format!(
                "cannot open the store at {} for writing (is the dashboard running?): {e}",
                store_dir.display()
            )
        })?;
        let result = activity::reimport_hours(&engine, &report, from_h, to_h, false);
        let closed = engine.close();
        let result = result.map_err(|e| e.to_string())?;
        closed.map_err(|e| e.to_string())?;
        result
    };
    let skipped = if result.messages_skipped_without_cells > 0 {
        format!(
            ", skipped_no_cells {}",
            result.messages_skipped_without_cells
        )
    } else {
        String::new()
    };
    println!(
        "{} {} hours {}..={} ({}): cells {} (tokens {}, unchanged), messages {} -> {} (added {}, unchanged {}, conflicts {}{})",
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
        result.before.tokens,
        result.before.messages,
        result.after.messages,
        result.messages_added,
        result.messages_unchanged,
        result.message_conflicts,
        skipped,
    );
    if !o.dry_run {
        println!(
            "messages added {}, unchanged {}, conflicts {}{}; events {}",
            result.messages_added,
            result.messages_unchanged,
            result.message_conflicts,
            skipped,
            result.events
        );
    }
    if !copied.is_empty() {
        println!(
            "messages of copied sessions left out, counted on another computer: {}",
            copied.len()
        );
    }
    if result.hour_diffs.is_empty() {
        println!("hour cell differences: none");
    } else {
        println!("hour cell differences: {}", result.hour_diffs.len());
        for diff in &result.hour_diffs {
            let hour_iso = aac_store::usage::iso(i64::from(diff.hour) * contract::HOUR_MS as i64);
            println!(
                "  {} {}: stored {} cells ({} tokens), re-read {} cells ({} tokens)",
                hour_iso,
                diff.kind.as_str(),
                diff.stored_cells,
                diff.stored_tokens,
                diff.reread_cells,
                diff.reread_tokens,
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_price_reimport_files_keeps_every_moment_it_holds_from() {
        let root = tempfile::tempdir().expect("tempdir");
        let mut resolver = aac_views::pricing::Resolver::over(root.path().join("no-cache.json"));
        let resolution = resolver.get_model_pricing_with_source("gemini-3.8-flash", None, None);
        let price = price_of(&resolution.pricing);
        let december = aac_num::ecma::parse_instant("2026-12-01T00:00:00Z").expect("an instant");
        let january = aac_num::ecma::parse_instant("2027-01-02T00:00:00Z").expect("an instant");
        assert_eq!(
            price.at(december).input,
            0.75,
            "December keeps the December price"
        );
        assert_eq!(
            price.at(january).input,
            1.5,
            "January keeps the January price"
        );
    }
}
