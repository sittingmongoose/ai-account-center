use super::*;
use std::collections::{BTreeMap, BTreeSet};

const ORDERS: u64 = 240;
const STEPS: u64 = 9;
const INPUTS: [u64; 4] = [30, 12, 7, 12];
const PART_LINES: [u64; 7] = [1, 2, 3, 5, 8, 20, 50];
const PARTS_OF_ONE_SIZE: u64 = 4;
const LINES_OF_A_WHOLE_FILE: u64 = 60;
const MOST_PARTS: u64 = 300;
const SHOWN_ORDERS: usize = 4;
const TURN_MS: i64 = 8 * 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edit {
    NewTurn { input: u64 },
    CutAtALineEnd { turns: u64 },
    CutInALine,
    RemoveOneTurn { at: u64 },
    PutBack { reading: u64 },
    GiveEveryTurnTheSessionStart,
    ChangeTheSession,
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Reading {
    lines: Option<u64>,
    messages: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Step {
    edits: Vec<Edit>,
    reading: Reading,
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (mixed ^ (mixed >> 31)) % sides
    }

    fn edit(&mut self) -> Edit {
        match self.roll(20) {
            0..=5 => Edit::NewTurn {
                input: INPUTS[self.roll(INPUTS.len() as u64) as usize],
            },
            6..=8 => Edit::CutAtALineEnd {
                turns: self.roll(4),
            },
            9 => Edit::CutInALine,
            10..=11 => Edit::RemoveOneTurn { at: self.roll(8) },
            12..=15 => Edit::PutBack {
                reading: self.roll(8),
            },
            16..=17 => Edit::GiveEveryTurnTheSessionStart,
            18 => Edit::ChangeTheSession,
            _ => Edit::Delete,
        }
    }

    fn step(&mut self) -> Step {
        let edits = 1 + self.roll(5) / 3;
        Step {
            edits: (0..edits).map(|_| self.edit()).collect(),
            reading: Reading {
                lines: (self.roll(2) == 0)
                    .then(|| PART_LINES[self.roll(PART_LINES.len() as u64) as usize]),
                messages: self.roll(3) > 0,
            },
        }
    }

    fn order(seed: u64) -> Vec<Step> {
        let mut dice = Dice(seed.wrapping_mul(0x5851_f42d_4c95_7f2d));
        let first = Step {
            edits: (0..3)
                .map(|_| Edit::NewTurn {
                    input: INPUTS[dice.roll(INPUTS.len() as u64) as usize],
                })
                .collect(),
            reading: Reading {
                lines: None,
                messages: true,
            },
        };
        let later = 1 + dice.roll(STEPS);
        std::iter::once(first)
            .chain((0..later).map(|_| dice.step()))
            .collect()
    }
}

#[derive(Clone, Debug)]
struct Turn {
    input: u64,
    total: u64,
    after: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Line {
    turn: usize,
    at_session_start: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct File {
    lines: Vec<Line>,
    torn: Option<Line>,
    second_session: bool,
    deleted: bool,
}

#[derive(Default)]
struct Model {
    turns: Vec<Turn>,
    file: File,
    readings: Vec<File>,
    counted: BTreeMap<usize, usize>,
    in_the_file: BTreeSet<usize>,
}

impl Model {
    fn edit(&mut self, kind: &str, edit: Edit) {
        if let Edit::PutBack { reading } = edit {
            if !self.readings.is_empty() {
                let last = self.readings.len() - 1;
                self.file = self.readings[last - reading as usize % self.readings.len()].clone();
            }
            return;
        }
        if edit == Edit::Delete {
            self.file = File {
                deleted: true,
                ..File::default()
            };
            return;
        }
        self.file.deleted = false;
        self.file.torn = None;
        let lines = &mut self.file.lines;
        match edit {
            Edit::NewTurn { input } => {
                let after = lines.last().map(|line| line.turn);
                self.turns.push(Turn {
                    input,
                    total: input + after.map_or(0, |turn| self.turns[turn].total),
                    after,
                });
                lines.push(Line {
                    turn: self.turns.len() - 1,
                    at_session_start: false,
                });
            }
            Edit::CutAtALineEnd { turns } => {
                lines.truncate(lines.len().saturating_sub(1 + turns as usize));
            }
            Edit::CutInALine => self.file.torn = lines.pop(),
            Edit::RemoveOneTurn { at } => {
                let at = at as usize % lines.len().max(1);
                if lines
                    .get(at)
                    .is_some_and(|line| self.counted.contains_key(&line.turn))
                {
                    lines.remove(at);
                }
            }
            Edit::GiveEveryTurnTheSessionStart => {
                let read = lines
                    .iter()
                    .all(|line| self.counted.contains_key(&line.turn));
                if read && kind != "omp" {
                    for line in lines {
                        line.at_session_start = true;
                    }
                }
            }
            Edit::ChangeTheSession => self.file.second_session = !self.file.second_session,
            Edit::PutBack { .. } | Edit::Delete => {}
        }
    }

    fn inside_totals(&self) -> BTreeSet<usize> {
        let mut inside = BTreeSet::new();
        for pair in self.file.lines.windows(2) {
            let mut before = self.turns[pair[1].turn].after;
            while let Some(turn) = before.filter(|turn| *turn != pair[0].turn) {
                inside.insert(turn);
                before = self.turns[turn].after;
            }
        }
        inside
    }

    fn read(&mut self, kind: &str) {
        let mut shown: BTreeSet<usize> = self.file.lines.iter().map(|line| line.turn).collect();
        let new: Vec<usize> = self
            .file
            .lines
            .iter()
            .map(|line| line.turn)
            .filter(|turn| !self.counted.contains_key(turn))
            .collect();
        let holds_a_gap: BTreeSet<usize> = self
            .file
            .lines
            .windows(2)
            .filter(|pair| self.turns[pair[1].turn].after != Some(pair[0].turn))
            .map(|pair| pair[1].turn)
            .collect();
        if kind == "codex" {
            shown.extend(self.inside_totals());
        }
        let mut removed: Vec<usize> = self
            .in_the_file
            .iter()
            .copied()
            .filter(|turn| !shown.contains(turn))
            .collect();
        for turn in new {
            let input = self.turns[turn].input;
            let taken_for = removed
                .iter()
                .position(|gone| self.turns[*gone].input == input)
                .filter(|_| kind == "claude" || kind == "codex" && !holds_a_gap.contains(&turn));
            let counted_as = match taken_for {
                Some(at) => self.counted[&removed.remove(at)],
                None => turn,
            };
            self.counted.insert(turn, counted_as);
        }
        for turn in &shown {
            self.counted.entry(*turn).or_insert(*turn);
        }
        self.in_the_file = shown;
        self.readings.push(self.file.clone());
    }

    fn expected(&self) -> u64 {
        let counted: BTreeSet<usize> = self.counted.values().copied().collect();
        counted.iter().map(|turn| self.turns[*turn].input).sum()
    }
}

struct SessionFile<'a> {
    lab: &'a Lab,
    path: PathBuf,
    text: String,
}

const CLAUDE_SESSIONS: [&str; 2] = [
    "aaaaaaaa-0000-0000-0000-000000000001",
    "aaaaaaaa-0000-0000-0000-000000000002",
];

impl SessionFile<'_> {
    fn new(lab: &Lab) -> SessionFile<'_> {
        let path = match lab.kind {
            "codex" => lab.codex_path(CODEX_SESSION),
            "claude" => lab
                .dir(".claude/projects/-home-u-proj")
                .join(format!("{}.jsonl", CLAUDE_SESSIONS[0])),
            _ => omp_file(lab),
        };
        SessionFile {
            lab,
            path,
            text: String::new(),
        }
    }

    fn header(&self, second_session: bool) -> String {
        let lab = self.lab;
        match lab.kind {
            "codex" => {
                let parent = codex_meta(
                    lab,
                    "cccccccc-0000-0000-0000-000000000005",
                    "/home/u/p",
                    "legacy",
                );
                codex_meta(lab, CODEX_SESSION, "/home/u/p", "legacy")
                    + if second_session { parent.as_str() } else { "" }
            }
            "claude" => {
                json!({"type": "user", "timestamp": lab.iso(0), "cwd": "/home/u/proj",
                    "sessionId": CLAUDE_SESSIONS[usize::from(second_session)],
                    "message": {"role": "user", "content": "x"}})
                .to_string()
                    + "\n"
            }
            _ => {
                json!({"type": "session", "timestamp": lab.iso(0), "cwd": "/home/u/proj",
                    "id": format!("s-{}", usize::from(second_session))})
                .to_string()
                    + "\n"
            }
        }
    }

    fn line(&self, model: &Model, line: Line, second_session: bool) -> String {
        let lab = self.lab;
        let turn = &model.turns[line.turn];
        let id = format!("turn-{}", line.turn);
        let text = match lab.kind {
            "codex" => {
                codex_context(lab, 0) + &codex_token_line(lab, 0, turn.total, Some(turn.input))
            }
            "claude" => lab.claude(
                CLAUDE_SESSIONS[usize::from(second_session)],
                &id,
                turn.input,
                0,
            ),
            _ => lab.record(turn.input, &id, 0, 0),
        };
        if line.at_session_start {
            return text;
        }
        let at = lab.at + (line.turn as i64 + 1) * TURN_MS;
        text.replace(&lab.iso(0), &aac_num::ecma::to_iso_string(at).expect("iso"))
    }

    fn write(&mut self, model: &Model) {
        let file = &model.file;
        if file.deleted {
            if self.path.exists() {
                std::fs::remove_file(&self.path).expect("delete");
            }
            self.text.clear();
            return;
        }
        let mut text = self.header(file.second_session);
        for line in &file.lines {
            text += &self.line(model, *line, file.second_session);
        }
        if let Some(torn) = file.torn {
            let line = self.line(model, torn, file.second_session);
            text += &line[..line.len() - 20];
        }
        match text.strip_prefix(&self.text) {
            Some(rest) if !self.text.is_empty() => self.lab.append(&self.path, rest),
            _ => self.lab.write(&self.path, &text),
        }
        self.text = text;
    }

    fn read(&self, reading: Reading, torn: bool) {
        self.lab.messages.set(reading.messages);
        let first_lines = reading.lines.unwrap_or(LINES_OF_A_WHOLE_FILE);
        for part in 0.. {
            let lines = first_lines + part / PARTS_OF_ONE_SIZE;
            let whole = lines >= LINES_OF_A_WHOLE_FILE || part > 0 && self.lab.kind != "codex";
            let answer = self.lab.scan_lines(true, (!whole).then_some(lines));
            if !self.lab.unfinished(&answer) || whole && torn {
                return;
            }
            assert!(
                part < MOST_PARTS,
                "{reading:?} never ends: {}",
                answer["kinds"]
            );
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Totals {
    right: Vec<u64>,
    counted: Vec<u64>,
}

impl Totals {
    fn wrong(&self) -> bool {
        self.right != self.counted
    }
}

fn run(kind: &'static str, order: &[Step]) -> Totals {
    let lab = Lab::of(kind);
    let mut file = SessionFile::new(&lab);
    let mut model = Model::default();
    let mut totals = Totals {
        right: Vec::new(),
        counted: Vec::new(),
    };
    for step in order {
        for edit in &step.edits {
            model.edit(kind, *edit);
        }
        file.write(&model);
        file.read(step.reading, model.file.torn.is_some());
        model.read(kind);
        totals.right.push(model.expected());
        totals.counted.push(lab.total());
        if totals.wrong() {
            break;
        }
    }
    totals
}

fn simpler(order: &[Step]) -> Vec<Vec<Step>> {
    let whole = Reading {
        lines: None,
        messages: true,
    };
    let mut simpler = Vec::new();
    for at in 0..order.len() {
        let mut fewer = order.to_vec();
        fewer.remove(at);
        simpler.push(fewer);
        for edit in 0..order[at].edits.len() {
            let mut fewer = order.to_vec();
            fewer[at].edits.remove(edit);
            simpler.push(fewer);
        }
        if order[at].reading != whole {
            let mut plain = order.to_vec();
            plain[at].reading = whole;
            simpler.push(plain);
        }
    }
    simpler
}

fn shortest(kind: &'static str, mut order: Vec<Step>) -> (Vec<Step>, Totals) {
    let mut totals = run(kind, &order);
    order.truncate(totals.right.len());
    while let Some((fewer, wrong)) = simpler(&order)
        .into_iter()
        .map(|order| (run(kind, &order), order))
        .find(|(totals, _)| totals.wrong())
        .map(|(totals, order)| (order, totals))
    {
        order = fewer;
        order.truncate(wrong.right.len());
        totals = wrong;
    }
    (order, totals)
}

fn every_turn_ever_read_counts_once(kind: &'static str) {
    let started = std::time::Instant::now();
    let next = std::sync::atomic::AtomicU64::new(0);
    let wrong = std::sync::Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism().map_or(2, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if seed >= ORDERS {
                        return;
                    }
                    let order = Dice::order(seed);
                    if run(kind, &order).wrong() {
                        wrong.lock().expect("orders").push((seed, order));
                    }
                }
            });
        }
    });
    let mut wrong = wrong.into_inner().expect("orders");
    println!(
        "{kind}: {ORDERS} orders in {:.1} s, {} wrong",
        started.elapsed().as_secs_f64(),
        wrong.len()
    );
    wrong.sort_by_key(|(seed, order)| (order.len(), *seed));
    let mut shown: Vec<(Vec<Step>, Totals)> = std::thread::scope(|scope| {
        let shrinking: Vec<_> = wrong
            .iter()
            .take(SHOWN_ORDERS)
            .map(|(_, order)| scope.spawn(move || shortest(kind, order.clone())))
            .collect();
        shrinking
            .into_iter()
            .map(|order| order.join().expect("a shorter order"))
            .collect()
    });
    shown.sort_by_key(|(order, _)| {
        (
            order.iter().map(|step| step.edits.len()).sum::<usize>(),
            order.len(),
        )
    });
    let shown: Vec<String> = shown
        .iter()
        .map(|(order, totals)| {
            let steps: Vec<String> = order
                .iter()
                .map(|step| format!("  {:?}, read {:?}", step.edits, step.reading))
                .collect();
            format!("{totals:?} after\n{}", steps.join("\n"))
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "{kind}: {} of {ORDERS} orders count wrong, the shortest first:\n{}",
        wrong.len(),
        shown.join("\n")
    );
}

#[test]
fn every_codex_turn_ever_read_counts_once_in_any_order() {
    every_turn_ever_read_counts_once("codex");
}

#[test]
fn every_claude_turn_ever_read_counts_once_in_any_order() {
    every_turn_ever_read_counts_once("claude");
}

#[test]
fn every_omp_turn_ever_read_counts_once_in_any_order() {
    every_turn_ever_read_counts_once("omp");
}
