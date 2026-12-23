use super::*;
use crate::log::Log;
use std::collections::hash_map::Entry;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_creation: u64,
    pub cache_read: u64,
    pub requests: u64,
}

impl Usage {
    pub fn of_row(row: &CellEv) -> Usage {
        Usage {
            input: row.i,
            output: row.o,
            cache_creation: row.cw,
            cache_read: row.cr,
            requests: row.ev.unwrap_or(0),
        }
    }

    pub fn of_record(record: &MsgEv) -> Usage {
        Usage {
            input: record.i,
            output: record.o,
            cache_creation: record.cw,
            cache_read: record.cr,
            requests: 1,
        }
    }

    pub fn tokens(&self) -> u64 {
        self.input + self.output + self.cache_creation + self.cache_read
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gap {
    pub computer: String,
    pub tool: String,
    pub shown: Option<CellEv>,
    pub recorded: Option<CellEv>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceDay {
    pub day: u32,
    pub computer: String,
    pub tool: String,
    pub shown: Vec<CellEv>,
    pub recorded: Vec<CellEv>,
}

type RowName<'a> = (u32, Option<&'a str>, &'a str, &'a str, Option<&'a str>, Option<&'a str>);

fn row_name(row: &CellEv) -> RowName<'_> {
    (
        row.h,
        row.s.as_deref(),
        &row.r,
        &row.m,
        row.e.as_deref(),
        row.a.as_deref(),
    )
}

impl SourceDay {
    pub fn gaps(&self) -> Vec<Gap> {
        let mut sides: BTreeMap<RowName<'_>, (Option<&CellEv>, Option<&CellEv>)> = BTreeMap::new();
        for row in &self.shown {
            sides.entry(row_name(row)).or_default().0 = Some(row);
        }
        for row in &self.recorded {
            sides.entry(row_name(row)).or_default().1 = Some(row);
        }
        let usage = |row: Option<&CellEv>| row.map(Usage::of_row).unwrap_or_default();
        sides
            .into_values()
            .filter(|(shown, recorded)| usage(*shown) != usage(*recorded))
            .map(|(shown, recorded)| Gap {
                computer: self.computer.clone(),
                tool: self.tool.clone(),
                shown: shown.cloned(),
                recorded: recorded.cloned(),
            })
            .collect()
    }
}

#[derive(Default)]
pub struct RecordNames {
    sources: HashMap<(String, String), u32>,
    records: HashMap<(u32, [u8; 8]), RecordName>,
}

struct RecordName {
    observed_at: u64,
    at: u64,
    session: [u8; 8],
    later_sessions: Vec<[u8; 8]>,
    last_observed_at: u64,
    last_counts: [u64; 4],
    recounted: bool,
    lowered: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filed {
    pub at: u64,
    pub session: Option<String>,
    pub later_sessions: Vec<String>,
    pub recounted: bool,
    pub lowered: bool,
}

impl RecordNames {
    pub fn read(logs: &[&Log]) -> Result<RecordNames> {
        let mut names = RecordNames::default();
        for log in logs {
            log.read_after(None, |event| names.note(&event))?;
        }
        Ok(names)
    }

    fn note(&mut self, event: &Event) -> Result<()> {
        let batches = match event.event_type.as_str() {
            "activity.messages" => vec![serde_json::from_value::<MsgsEv>(msgpack::to_json(&event.payload))?],
            "activity.day_closed" => serde_json::from_value::<DayClosedEv>(msgpack::to_json(&event.payload))?.msgs,
            _ => return Ok(()),
        };
        for batch in batches {
            let next = self.sources.len() as u32;
            let source = *self.sources.entry((batch.c, batch.t)).or_insert(next);
            for record in &batch.put {
                self.note_record(source, event.observed_at_ms, record);
            }
        }
        Ok(())
    }

    fn note_record(&mut self, source: u32, observed_at: u64, record: &MsgEv) {
        let session = session_bytes(record.s.as_deref());
        let counts = [record.i, record.o, record.cw, record.cr];
        match self.records.entry((source, session_bytes(Some(&record.k)))) {
            Entry::Vacant(slot) => {
                slot.insert(RecordName {
                    observed_at,
                    at: record.at,
                    session,
                    later_sessions: Vec::new(),
                    last_observed_at: observed_at,
                    last_counts: counts,
                    recounted: false,
                    lowered: false,
                });
            }
            Entry::Occupied(mut slot) => slot.get_mut().read_again(observed_at, record.at, session, counts),
        }
    }

    fn record(&self, computer: &str, tool: &str, key: &[u8; 8]) -> Option<&RecordName> {
        let source = self.sources.get(&(computer.to_owned(), tool.to_owned()))?;
        self.records.get(&(*source, *key))
    }

    pub fn filed(&self, computer: &str, tool: &str, record: &MsgEv) -> Filed {
        match self.record(computer, tool, &session_bytes(Some(&record.k))) {
            Some(name) => Filed {
                at: name.at,
                session: session_hex(&name.session),
                later_sessions: name.later_sessions.iter().filter_map(session_hex).collect(),
                recounted: name.recounted,
                lowered: name.lowered,
            },
            None => Filed {
                at: record.at,
                session: record.s.clone(),
                later_sessions: Vec::new(),
                recounted: false,
                lowered: false,
            },
        }
    }
}

impl RecordName {
    fn read_again(&mut self, observed_at: u64, at: u64, session: [u8; 8], counts: [u64; 4]) {
        let held = (self.last_observed_at, self.last_counts);
        let read = (observed_at, counts);
        let (earlier, later) = if observed_at < self.last_observed_at {
            (read, held)
        } else {
            (held, read)
        };
        self.recounted |= earlier.1 != later.1;
        self.lowered |= later.1.iter().sum::<u64>() < earlier.1.iter().sum::<u64>();
        (self.last_observed_at, self.last_counts) = later;
        let other = if observed_at < self.observed_at {
            self.observed_at = observed_at;
            self.at = at;
            std::mem::replace(&mut self.session, session)
        } else {
            session
        };
        self.later_sessions.retain(|known| *known != self.session);
        if other != self.session && !self.later_sessions.contains(&other) {
            self.later_sessions.push(other);
        }
    }
}

struct RowWords {
    known: HashMap<(u8, u32), u32>,
    unseen: Vec<String>,
}

impl RowWords {
    fn new() -> RowWords {
        RowWords {
            known: HashMap::new(),
            unseen: Vec::new(),
        }
    }

    fn row_id(
        &mut self,
        dict: &impl ReadableTable<&'static [u8], &'static [u8]>,
        reversed: &impl ReadableTable<&'static [u8], u32>,
        (record_kind, row_kind): (u8, u8),
        id: u32,
    ) -> Result<u32> {
        if id == 0 {
            return Ok(0);
        }
        if let Some(found) = self.known.get(&(record_kind, id)) {
            return Ok(*found);
        }
        let Some(text) = dict
            .get(Key::new().u8(record_kind).u32(id).as_slice())?
            .map(|text| String::from_utf8_lossy(text.value()).into_owned())
        else {
            fail!("corrupt", "activity dictionary id {record_kind}:{id} is missing");
        };
        let found = match db::lookup_id(reversed, row_kind, &text)? {
            Some(found) => found,
            None => {
                self.unseen.push(text);
                u32::MAX - (self.unseen.len() as u32 - 1)
            }
        };
        self.known.insert((record_kind, id), found);
        Ok(found)
    }

    fn unseen(&self, id: u32) -> Option<&str> {
        self.unseen.get((u32::MAX - id) as usize).map(String::as_str)
    }
}

fn add_known(total: &mut Option<u64>, value: Option<u64>) {
    if let Some(value) = value {
        *total = Some(total.unwrap_or(0) + value);
    }
}

fn sum_records(
    hour: u8,
    records: &[MsgRec],
    mut row_ids: impl FnMut(&MsgRec) -> Result<[u32; 4]>,
) -> Result<BTreeMap<CellId, Cell>> {
    let mut rows: BTreeMap<CellId, Cell> = BTreeMap::new();
    for record in records {
        let [route, model, effort, account] = row_ids(record)?;
        let row = rows
            .entry((hour, record.session, route, model, effort, account))
            .or_insert_with(|| Cell {
                hour,
                session: record.session,
                route,
                model,
                effort,
                account,
                i: 0,
                o: 0,
                cw: 0,
                cr: 0,
                reasoning: None,
                logged: None,
                cost: None,
                fallback: None,
                events: Some(0),
                quality: 0,
            });
        row.i += record.i;
        row.o += record.o;
        row.cw += record.cw;
        row.cr += record.cr;
        add_known(&mut row.reasoning, record.reasoning);
        add_known(&mut row.logged, record.logged);
        add_known(&mut row.cost, record.cost);
        add_known(&mut row.fallback, record.fallback);
        add_known(&mut row.events, Some(1));
    }
    Ok(rows)
}

fn source_keys(
    hours: &impl ReadableTable<&'static [u8], &'static [u8]>,
    messages: &impl ReadableTable<&'static [u8], &'static [u8]>,
    day: u32,
) -> Result<BTreeSet<(u32, u32)>> {
    let first = Key::new().u32(day);
    let last = Key::new().u32(day).u32(u32::MAX).u32(u32::MAX).u8(u8::MAX);
    let mut keys = BTreeSet::new();
    for item in hours.range(first.as_slice()..=last.as_slice())? {
        let (key, _) = item?;
        keys.insert((db::be_u32(key.value(), 4), db::be_u32(key.value(), 8)));
    }
    for item in messages.range(first.as_slice()..=last.as_slice())? {
        let (key, _) = item?;
        keys.insert((db::be_u32(key.value(), 4), db::be_u32(key.value(), 8)));
    }
    Ok(keys)
}

pub fn each_source_day(
    db: &impl ReadableDatabase,
    days: std::ops::RangeInclusive<u32>,
    renamed: Option<&RecordNames>,
    mut visit: impl FnMut(SourceDay) -> Result<()>,
) -> Result<()> {
    let read = db.begin_read()?;
    let dict = read.open_table(ACT_DICT)?;
    let reversed = read.open_table(ACT_DICT_REV)?;
    let hours = read.open_table(ACT_HOUR)?;
    let messages = read.open_table(ACT_MSG)?;
    let mut names = Names::new(&dict);
    let mut words = RowWords::new();
    for day in days {
        for (c, t) in source_keys(&hours, &messages, day)? {
            let (computer, tool) = (names.get(K_COMPUTER, c)?, names.get(K_TOOL, t)?);
            let mut recorded = Vec::new();
            for hour in 0..24u8 {
                let Some(block) = messages.get(msg_key(day, c, t, hour).as_slice())? else {
                    continue;
                };
                let mut records = decode_msgs(block.value())?;
                if let Some(renamed) = renamed {
                    for record in &mut records {
                        if let Some(name) = renamed.record(&computer, &tool, &record.key) {
                            record.session = name.session;
                        }
                    }
                }
                let rows = sum_records(hour, &records, |record| {
                    let mut id = |kinds, id| words.row_id(&dict, &reversed, kinds, id);
                    Ok([
                        id((K_MSG_ROUTE, K_ROUTE), record.route)?,
                        id((K_MSG_MODEL, K_MODEL), record.model)?,
                        id((K_MSG_EFFORT, K_EFFORT), record.effort)?,
                        id((K_MSG_ACCOUNT, K_ACCOUNT), record.account)?,
                    ])
                })?;
                recorded.extend(rows.into_values());
            }
            let shown = hours
                .get(day_key(day, c, t).as_slice())?
                .map(|rows| decode_cells(rows.value()))
                .transpose()?
                .unwrap_or_default();
            let mut text = |kind: u8, id: u32| match words.unseen(id) {
                Some(word) => Ok(Some(word.to_owned())),
                None if id == 0 => Ok(None),
                None => names.get(kind, id).map(Some),
            };
            let mut named = |rows: &[Cell]| -> Result<Vec<CellEv>> {
                rows.iter().map(|row| ev_from_cell(&mut text, day, row)).collect()
            };
            visit(SourceDay {
                day,
                shown: named(&shown)?,
                recorded: named(&recorded)?,
                computer,
                tool,
            })?;
        }
    }
    Ok(())
}

pub fn rows_unlike_records(db: &impl ReadableDatabase, days: std::ops::RangeInclusive<u32>) -> Result<Vec<Gap>> {
    let mut gaps = Vec::new();
    each_source_day(db, days, None, |source| {
        gaps.extend(source.gaps());
        Ok(())
    })?;
    Ok(gaps)
}

pub fn day_records(db: &impl ReadableDatabase, day: u32, computer: &str, tool: &str) -> Result<Vec<MsgEv>> {
    let read = db.begin_read()?;
    let reversed = read.open_table(ACT_DICT_REV)?;
    let (Some(c), Some(t)) = (
        db::lookup_id(&reversed, K_COMPUTER, computer)?,
        db::lookup_id(&reversed, K_TOOL, tool)?,
    ) else {
        return Ok(Vec::new());
    };
    let dict = read.open_table(ACT_DICT)?;
    let mut names = Names::new(&dict);
    let mut text = |kind, id| names.opt(kind, id);
    let messages = read.open_table(ACT_MSG)?;
    let mut records = Vec::new();
    for item in messages.range(msg_key(day, c, t, 0).as_slice()..=msg_key(day, c, t, 23).as_slice())? {
        let (key, block) = item?;
        for record in decode_msgs(block.value())? {
            records.push(ev_from_msg(&mut text, day, key.value()[12], &record)?);
        }
    }
    Ok(records)
}

pub fn complete_from(db: &impl ReadableDatabase) -> Result<BTreeMap<(String, String), u32>> {
    let mut first_recorded: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    {
        let read = db.begin_read()?;
        for item in read.open_table(ACT_MSG)?.iter()? {
            let (key, _) = item?;
            let source = (db::be_u32(key.value(), 4), db::be_u32(key.value(), 8));
            first_recorded.entry(source).or_insert(db::be_u32(key.value(), 0));
        }
    }
    let days: BTreeSet<u32> = first_recorded.values().copied().collect();
    let mut complete = BTreeMap::new();
    for day in days {
        each_source_day(db, day..=day, None, |source| {
            let name = (source.computer.clone(), source.tool.clone());
            if source.recorded.is_empty() || complete.contains_key(&name) {
                return Ok(());
            }
            let from = if every_hour_is_recorded(&source) { day } else { day + 1 };
            complete.insert(name, from);
            Ok(())
        })?;
    }
    Ok(complete)
}

fn every_hour_is_recorded(source: &SourceDay) -> bool {
    let mut left: BTreeMap<u32, (u64, u64)> = BTreeMap::new();
    for row in &source.recorded {
        let usage = Usage::of_row(row);
        let hour = left.entry(row.h).or_default();
        hour.0 += usage.requests;
        hour.1 += usage.tokens();
    }
    let mut shown: BTreeMap<u32, (u64, u64)> = BTreeMap::new();
    for row in &source.shown {
        let usage = Usage::of_row(row);
        let hour = shown.entry(row.h).or_default();
        hour.0 += usage.requests;
        hour.1 += usage.tokens();
    }
    shown.into_iter().all(|(hour, (requests, tokens))| {
        left.get(&hour)
            .is_some_and(|recorded| recorded.0 >= requests && recorded.1 >= tokens)
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub computer: String,
    pub tool: String,
    pub read_at: u64,
    pub messages: u64,
}

pub fn noted_refusals(db: &impl ReadableDatabase) -> Result<Vec<Refusal>> {
    let read = db.begin_read()?;
    let dict = read.open_table(ACT_DICT)?;
    let mut names = Names::new(&dict);
    let mut noted = Vec::new();
    for item in read.open_table(ACT_SCAN)?.iter()? {
        let (key, row) = item?;
        let row: ReadRow = db::unpack(row.value())?;
        if let Some(messages) = row.counts.and_then(|counts| counts.future_dated) {
            noted.push(Refusal {
                computer: names.get(K_COMPUTER, db::be_u32(key.value(), 0))?,
                tool: names.get(K_TOOL, db::be_u32(key.value(), 4))?,
                read_at: row.at,
                messages,
            });
        }
    }
    Ok(noted)
}

pub fn last_closed_day(db: &impl ReadableDatabase) -> Result<Option<u32>> {
    closed_through(&db.begin_read()?.open_table(ACT_DAY_CLOSED)?)
}

pub fn hour_days(db: &impl ReadableDatabase) -> Result<Option<(u32, u32)>> {
    let read = db.begin_read()?;
    let (hours, messages) = (read.open_table(ACT_HOUR)?, read.open_table(ACT_MSG)?);
    let mut days = Vec::new();
    for table in [&hours, &messages] {
        for item in [table.first()?, table.last()?].into_iter().flatten() {
            days.push(db::be_u32(item.0.value(), 0));
        }
    }
    Ok(days
        .iter()
        .min()
        .zip(days.iter().max())
        .map(|(first, last)| (*first, *last)))
}

pub fn listed_sessions(db: &impl ReadableDatabase) -> Result<Vec<(String, SessEv)>> {
    let read = db.begin_read()?;
    let dict = read.open_table(ACT_DICT)?;
    let mut names = Names::new(&dict);
    let mut listed = Vec::new();
    for item in read.open_table(ACT_SESSION)?.iter()? {
        let (key, row) = item?;
        let tool = names.get(K_TOOL, db::be_u32(key.value(), 0))?;
        let session: [u8; 8] = key.value()[4..12].try_into().unwrap();
        let row: SessionRow = db::unpack(row.value())?;
        let mut text = |kind, id| names.opt(kind, id);
        listed.push((tool, session_ev(&mut text, &session, &row)?));
    }
    Ok(listed)
}
