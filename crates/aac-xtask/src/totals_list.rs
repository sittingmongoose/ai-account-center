mod causes;

use crate::reimport::Pricer;
use aac_store::activity::totals::{self, RecordNames, SourceDay};
use aac_store::activity::{CellEv, MsgEv};
use aac_store::collect::{self, Pricing as _, PricingResolution, Rates};
use aac_store::engine::{Engine, LogId, civil_from_days};
use aac_store::{contract, ops};
use aac_views::pricing::Source;
use causes::{Amount, Cause, Counts, Explained, Group, Place, Request};
use serde_json::{Value, json};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::error::Error;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn stored<T>(answer: aac_store::error::Result<T>) -> Result<T> {
    answer.map_err(|error| error.to_string().into())
}

const USAGE: &str = "Usage: aac-xtask totals-list --store <copy of a store> --out <folder> \
[--from <YYYY-MM-DD>] [--to <YYYY-MM-DD>] [--ccs-home <dir>]\n\
Compares the totals Analytics shows with the totals its records give, per day, computer, tool, \
model and session, and names the cause of every difference. Opening a store writes to it: give \
a restored copy, never the live one. The days run from the first day a tool's records are \
complete on a computer to the last closed day. --ccs-home holds the price cache. Writes \
differences.jsonl, sessions.jsonl and summary.txt into --out, whatever has no cause first. \
Ends with 1 when a difference has no cause.";

const DAY_MS: u64 = 24 * contract::HOUR_MS;
const SLOW_PASS_HOURS: u64 = 2;

struct Options {
    store: PathBuf,
    out: PathBuf,
    ccs_home: PathBuf,
    from: Option<u32>,
    to: Option<u32>,
}

fn parse(args: &[String]) -> Result<Options> {
    let mut values: HashMap<&str, &str> = HashMap::new();
    for pair in args.chunks(2) {
        let [flag, value] = pair else {
            return Err(USAGE.into());
        };
        if !["--store", "--out", "--from", "--to", "--ccs-home"].contains(&flag.as_str()) {
            return Err(format!("unknown argument {flag}\n{USAGE}").into());
        }
        values.insert(flag, value);
    }
    let day = |flag: &str| -> Result<Option<u32>> {
        values
            .get(flag)
            .map(|text| {
                contract::parse_iso(&format!("{text}T00:00:00Z"))
                    .map(|at| (at / DAY_MS) as u32)
                    .ok_or_else(|| format!("{flag} is not a date").into())
            })
            .transpose()
    };
    let path = |flag: &str| values.get(flag).map(PathBuf::from);
    let store = path("--store").ok_or(USAGE)?;
    Ok(Options {
        ccs_home: path("--ccs-home")
            .or_else(|| store.parent().map(Path::to_path_buf))
            .ok_or(USAGE)?,
        out: path("--out").ok_or(USAGE)?,
        from: day("--from")?,
        to: day("--to")?,
        store,
    })
}

fn date(day: u32) -> String {
    let (year, month, day) = civil_from_days(i64::from(day));
    format!("{year:04}-{month:02}-{day:02}")
}

fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

struct Prices<'a> {
    pricer: &'a Pricer,
    known: BTreeMap<(String, String), PricingResolution>,
}

impl Prices<'_> {
    fn of(&mut self, route: &str, model: &str) -> &PricingResolution {
        self.known
            .entry((route.to_owned(), model.to_owned()))
            .or_insert_with(|| {
                let route = Some(route).filter(|route| !route.is_empty());
                self.pricer.resolve(model, route)
            })
    }

    fn rates(&mut self, route: &str, model: &str) -> Rates {
        self.of(route, model).rates
    }

    fn sources(&self) -> BTreeMap<String, BTreeSet<String>> {
        let mut sources: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for ((_, model), price) in &self.known {
            sources
                .entry(price.source.clone())
                .or_default()
                .insert(model.clone());
        }
        sources
    }
}

fn nano(tokens: [u64; 4], rates: Rates) -> i64 {
    (collect::listed(tokens.map(|value| value as f64), rates) * 1e9).round() as i64
}

fn shown_amount(row: &CellEv, rates: Rates) -> Amount {
    let tokens = [row.i, row.o, row.cw, row.cr];
    let logged = row.ln.map_or(0, signed);
    let listed = if logged > 0 {
        logged
    } else {
        nano(tokens, rates)
    };
    Amount {
        counts: Counts {
            requests: signed(row.ev.unwrap_or(0)),
            tokens: tokens.map(signed),
        },
        logged,
        cost: row.cn.map_or(listed, signed),
    }
}

fn recorded_amount(record: &MsgEv, rates: Rates) -> Amount {
    let tokens = [record.i, record.o, record.cw, record.cr];
    let logged = record.ln.map_or(0, signed);
    Amount {
        counts: Counts {
            requests: 1,
            tokens: tokens.map(signed),
        },
        logged,
        cost: if logged > 0 {
            logged
        } else {
            nano(tokens, rates)
        },
    }
}

type GroupName = (u32, String, String, Option<String>, Option<String>);
type LineName = (u32, String, String, String, String);

#[derive(Default)]
struct Line {
    before: Amount,
    after: Amount,
    causes: BTreeMap<Cause, Amount>,
}

impl Line {
    fn add(&mut self, told: &Explained) {
        self.before.add(told.before);
        self.after.add(told.after);
        for (cause, amount) in &told.parts {
            self.causes.entry(*cause).or_default().add(*amount);
        }
    }

    fn stops(&self) -> bool {
        self.causes.keys().any(|cause| cause.stops())
    }

    fn change(&self) -> u64 {
        self.before.cost.abs_diff(self.after.cost)
    }

    fn value(&self) -> Value {
        json!({
            "before": amount_value(&self.before),
            "after": amount_value(&self.after),
            "causes": self.causes.iter().map(|(cause, amount)| {
                let mut value = amount_value(amount);
                value["cause"] = json!(cause.text());
                value
            }).collect::<Vec<_>>(),
        })
    }
}

fn amount_value(amount: &Amount) -> Value {
    json!({
        "requests": amount.counts.requests,
        "tokens": amount.counts.total_tokens(),
        "usd": amount.cost as f64 / 1e9,
    })
}

#[derive(Default)]
struct SessionLine {
    listed: i64,
    before: i64,
    after: i64,
    unknown: bool,
    copied: bool,
}

#[derive(Default)]
struct LaterReadings {
    recounted: usize,
    lowered: usize,
    moved: usize,
}

#[derive(Default)]
struct Report {
    lines: BTreeMap<LineName, Line>,
    sessions: BTreeMap<(String, String), SessionLine>,
    twins: BTreeMap<String, usize>,
    readings: BTreeMap<String, LaterReadings>,
    marked_rows: BTreeMap<String, usize>,
    prices: BTreeMap<String, BTreeSet<String>>,
}

struct Comparison<'a> {
    db: &'a aac_store::engine::Db<'a>,
    names: &'a RecordNames,
    from: &'a BTreeMap<(String, String), u32>,
    refusals: &'a [totals::Refusal],
    prices: Prices<'a>,
    report: Report,
}

impl Comparison<'_> {
    fn is_recorded(&self, source: &SourceDay) -> bool {
        self.from
            .get(&(source.computer.clone(), source.tool.clone()))
            .is_some_and(|from| *from <= source.day)
    }

    fn session(&mut self, tool: &str, session: &str) -> &mut SessionLine {
        self.report
            .sessions
            .entry((tool.to_owned(), session.to_owned()))
            .or_default()
    }

    fn note_session_rows(&mut self, source: &SourceDay, recorded: bool) {
        for row in &source.shown {
            let tokens = signed(row.i + row.o + row.cw + row.cr);
            let line = self.session(&source.tool, row.s.as_deref().unwrap_or_default());
            line.before += tokens;
            line.after += if recorded { 0 } else { tokens };
        }
        for row in source.recorded.iter().filter(|_| recorded) {
            let tokens = signed(row.i + row.o + row.cw + row.cr);
            self.session(&source.tool, row.s.as_deref().unwrap_or_default())
                .after += tokens;
        }
    }

    fn noted_refusals(&self, computer: &str, tool: &str, hour: u32) -> u64 {
        let start = u64::from(hour) * contract::HOUR_MS;
        let reach =
            start.saturating_sub(SLOW_PASS_HOURS * contract::HOUR_MS)..start + contract::HOUR_MS;
        self.refusals
            .iter()
            .filter(|noted| {
                noted.computer == computer && noted.tool == tool && reach.contains(&noted.read_at)
            })
            .map(|noted| noted.messages)
            .sum()
    }

    fn compare(&mut self, day: u32, tool: &str, sources: &[SourceDay]) -> Result<()> {
        let mut groups: BTreeMap<GroupName, Group> = BTreeMap::new();
        for source in sources {
            for row in &source.shown {
                let name = (
                    row.h,
                    row.r.clone(),
                    row.m.clone(),
                    row.e.clone(),
                    row.a.clone(),
                );
                let rates = self.prices.rates(&row.r, &row.m);
                let place = Place {
                    computer: source.computer.clone(),
                    session: row.s.clone().unwrap_or_default(),
                };
                let group = groups.entry(name).or_default();
                group
                    .before
                    .entry(place)
                    .or_default()
                    .add(shown_amount(row, rates));
                if row.q != 0 {
                    *self.report.marked_rows.entry(tool.to_owned()).or_default() += 1;
                }
            }
            let (computer, tool) = (&source.computer, &source.tool);
            for record in stored(totals::day_records(&**self.db, day, computer, tool))? {
                let name = (
                    (record.at / contract::HOUR_MS) as u32,
                    record.r.clone(),
                    record.m.clone(),
                    record.e.clone(),
                    record.a.clone(),
                );
                let rates = self.prices.rates(&record.r, &record.m);
                let filed = self.names.filed(computer, tool, &record);
                let readings = self.report.readings.entry(tool.clone()).or_default();
                readings.moved +=
                    usize::from(filed.at / contract::HOUR_MS != record.at / contract::HOUR_MS);
                readings.recounted += usize::from(filed.recounted);
                readings.lowered += usize::from(filed.lowered);
                groups.entry(name).or_default().requests.push(Request {
                    place: Place {
                        computer: computer.clone(),
                        session: filed.session.unwrap_or_default(),
                    },
                    later_sessions: filed.later_sessions,
                    recounted: filed.recounted,
                    at: record.at,
                    amount: recorded_amount(&record, rates),
                    key: record.k,
                });
            }
        }
        let mut refused: BTreeMap<u32, BTreeMap<String, u64>> = BTreeMap::new();
        let mut explained: BTreeMap<String, Vec<(String, Place, Explained)>> = BTreeMap::new();
        for ((hour, route, model, _, _), mut group) in groups {
            let rates = self.prices.rates(&route, &model);
            group.nano_per_token = [
                rates.input,
                rates.output,
                rates.cache_creation,
                rates.cache_read,
            ]
            .map(|per_million| per_million * 1e3);
            let left = refused.entry(hour).or_insert_with(|| {
                sources
                    .iter()
                    .map(|source| {
                        let noted = self.noted_refusals(&source.computer, tool, hour);
                        (source.computer.clone(), noted)
                    })
                    .collect()
            });
            *self.report.twins.entry(tool.to_owned()).or_default() += group.twins();
            for (place, told) in group.explain(left) {
                explained.entry(place.computer.clone()).or_default().push((
                    model.clone(),
                    place,
                    told,
                ));
            }
        }
        for mut told_there in explained.into_values() {
            let mut places: Vec<_> = told_there.iter_mut().map(|(_, _, told)| told).collect();
            causes::pair_moved_requests(&mut places);
            for (model, place, told) in told_there {
                let session = self.session(tool, &place.session);
                for (cause, _) in &told.parts {
                    session.unknown |= cause.stops();
                    session.copied |= *cause == Cause::Copied;
                }
                let line = (day, place.computer, tool.to_owned(), model, place.session);
                self.report.lines.entry(line).or_default().add(&told);
            }
        }
        Ok(())
    }
}

fn compare_store(engine: &Engine, options: &Options) -> Result<Report> {
    let names = {
        let logs = stored(engine.lock_logs())?;
        stored(RecordNames::read(&[
            logs.peek(LogId::Readings),
            logs.peek(LogId::Ledger),
        ]))?
    };
    let pricer = Pricer::new(&options.ccs_home);
    let mut outcome: Result<Report> = Ok(Report::default());
    stored(engine.with_db(|db| {
        outcome = compare_days(db, &names, &pricer, options);
        Ok(())
    }))?;
    outcome
}

fn compare_days(
    db: &aac_store::engine::Db<'_>,
    names: &RecordNames,
    pricer: &Pricer,
    options: &Options,
) -> Result<Report> {
    let from = stored(totals::complete_from(&**db))?;
    let refusals = stored(totals::noted_refusals(&**db))?;
    let Some((first, last)) = stored(totals::hour_days(&**db))? else {
        return Err("the store holds no usage".into());
    };
    let listed_from = options.from.unwrap_or(first);
    let listed_to = match options.to {
        Some(day) => day,
        None => stored(totals::last_closed_day(&**db))?
            .ok_or("the store has no closed day; give --to")?,
    };
    let mut comparison = Comparison {
        db,
        names,
        from: &from,
        refusals: &refusals,
        prices: Prices {
            pricer,
            known: BTreeMap::new(),
        },
        report: Report::default(),
    };
    for day in first..=last {
        let mut by_tool: BTreeMap<String, Vec<SourceDay>> = BTreeMap::new();
        stored(totals::each_source_day(
            &**db,
            day..=day,
            Some(names),
            |source| {
                by_tool.entry(source.tool.clone()).or_default().push(source);
                Ok(())
            },
        ))?;
        for (tool, sources) in by_tool {
            let mut recorded = Vec::new();
            for source in sources {
                let is_recorded = comparison.is_recorded(&source);
                comparison.note_session_rows(&source, is_recorded);
                if is_recorded {
                    recorded.push(source);
                }
            }
            if (listed_from..=listed_to).contains(&day) {
                comparison.compare(day, &tool, &recorded)?;
            }
        }
    }
    for (tool, session) in stored(totals::listed_sessions(&**db))? {
        let tokens: u64 = session
            .p
            .iter()
            .map(|part| part.i + part.o + part.cw + part.cr)
            .sum();
        comparison.session(&tool, &session.k).listed = signed(tokens);
    }
    comparison.report.prices = comparison.prices.sources();
    Ok(comparison.report)
}

fn write_lines(path: &Path, lines: impl Iterator<Item = Value>) -> Result<()> {
    let mut text = String::new();
    for line in lines {
        writeln!(text, "{line}")?;
    }
    Ok(std::fs::write(path, text)?)
}

fn usd(nano: i64) -> String {
    format!("${:.2}", nano as f64 / 1e9)
}

impl Report {
    fn write(&self, out: &Path) -> Result<bool> {
        std::fs::create_dir_all(out)?;
        let mut changed: Vec<(&LineName, &Line)> = self
            .lines
            .iter()
            .filter(|(_, line)| !line.causes.is_empty())
            .collect();
        changed.sort_by_key(|(name, line)| (!line.stops(), Reverse(line.change()), *name));
        write_lines(
            &out.join("differences.jsonl"),
            changed
                .iter()
                .map(|((day, computer, tool, model, session), line)| {
                    let mut value = json!({"day": date(*day), "computer": computer, "tool": tool,
                    "model": model, "session": session});
                    if let (Some(value), Value::Object(told)) =
                        (value.as_object_mut(), line.value())
                    {
                        value.extend(told);
                    }
                    value
                }),
        )?;
        let mut sessions: Vec<_> = self
            .sessions
            .iter()
            .filter(|((_, session), line)| !session.is_empty() && line.listed != line.after)
            .collect();
        sessions.sort_by_key(|(name, line)| {
            (
                !line.unknown,
                Reverse(line.listed.abs_diff(line.after)),
                *name,
            )
        });
        write_lines(
            &out.join("sessions.jsonl"),
            sessions.iter().map(|((tool, session), line)| {
                json!({"tool": tool, "session": session, "listedTokens": line.listed,
                    "hourTokens": line.before, "tokens": line.after,
                    "onlyCopy": line.is_only_a_copy(), "causes": line.causes()})
            }),
        )?;
        let summary = self.summary()?;
        std::fs::write(out.join("summary.txt"), &summary)?;
        print!("{summary}");
        Ok(changed.iter().all(|(_, line)| !line.stops()))
    }

    fn summary(&self) -> Result<String> {
        let mut text = String::new();
        let mut tools: BTreeMap<&str, Line> = BTreeMap::new();
        for ((_, _, tool, _, _), line) in &self.lines {
            let total = tools.entry(tool).or_default();
            total.before.add(line.before);
            total.after.add(line.after);
            for (cause, amount) in &line.causes {
                total.causes.entry(*cause).or_default().add(*amount);
            }
        }
        let days: BTreeSet<u32> = self.lines.keys().map(|name| name.0).collect();
        if let (Some(first), Some(last)) = (days.first(), days.last()) {
            writeln!(text, "Days {} to {}", date(*first), date(*last))?;
        }
        let without = self.lines.values().filter(|line| line.stops()).count();
        writeln!(text, "Differences without a cause: {without}")?;
        let priced = |source: Source| self.prices.get(source.as_str());
        writeln!(
            text,
            "Models priced from the price cache: {}, from the built-in list: {}",
            priced(Source::ModelsDev).map_or(0, BTreeSet::len),
            priced(Source::Builtin).map_or(0, BTreeSet::len),
        )?;
        for model in priced(Source::Fallback).into_iter().flatten() {
            writeln!(text, "Model without a price, at the stand-in: {model}")?;
        }
        for (tool, line) in &tools {
            writeln!(
                text,
                "{tool}: requests {} -> {}, tokens {} -> {}, cost {} -> {}",
                line.before.counts.requests,
                line.after.counts.requests,
                line.before.counts.total_tokens(),
                line.after.counts.total_tokens(),
                usd(line.before.cost),
                usd(line.after.cost),
            )?;
            for (cause, amount) in &line.causes {
                writeln!(
                    text,
                    "  {}: requests {:+}, tokens {:+}, cost {}",
                    cause.text(),
                    -amount.counts.requests,
                    -amount.counts.total_tokens(),
                    usd(-amount.cost),
                )?;
            }
            if let Some(twins) = self.twins.get(*tool).filter(|twins| **twins > 0) {
                writeln!(
                    text,
                    "  records alike in time and counts under two ids: {twins}"
                )?;
            }
            if let Some(readings) = self.readings.get(*tool) {
                writeln!(
                    text,
                    "  records a later reading gave other counts: {}, smaller ones: {}, another hour: {}",
                    readings.recounted, readings.lowered, readings.moved
                )?;
            }
            if let Some(marked) = self.marked_rows.get(*tool) {
                writeln!(
                    text,
                    "  rows with a quality mark, which records do not carry: {marked}"
                )?;
            }
        }
        let only_copies = self
            .sessions
            .values()
            .filter(|line| line.is_only_a_copy())
            .count();
        writeln!(text, "Sessions that are only a copy: {only_copies}")?;
        Ok(text)
    }
}

impl SessionLine {
    fn is_only_a_copy(&self) -> bool {
        self.after == 0 && self.before > 0 && self.copied && !self.unknown
    }

    fn causes(&self) -> Vec<&'static str> {
        let mut causes = Vec::new();
        if self.unknown {
            causes.push(Cause::Unknown.text());
        }
        match self.listed.cmp(&self.before) {
            std::cmp::Ordering::Greater => {
                causes.push("the list kept a larger reading than the hours hold")
            }
            std::cmp::Ordering::Less => {
                causes.push("the list was behind the hours of the same session")
            }
            std::cmp::Ordering::Equal => {}
        }
        if self.before != self.after && !self.unknown {
            causes.push("its hours changed, see differences.jsonl");
        }
        causes
    }
}

pub(crate) fn run(args: &[String]) -> Result<()> {
    let options = parse(args)?;
    let store = options.store.to_str().ok_or("--store is not UTF-8")?;
    let engine = ops::open_engine(store, None, None)
        .map_err(|error| format!("cannot open the store copy: {error}"))?;
    let report = compare_store(&engine, &options);
    stored(engine.close())?;
    if report?.write(&options.out)? {
        Ok(())
    } else {
        Err(Box::new(crate::SilentExit(1)))
    }
}
