use crate::api::*;
use serde::Deserialize;
use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Stage {
    #[serde(deserialize_with = "nullable")]
    pub label: String,
    #[serde(deserialize_with = "nullable")]
    pub state: String,
    pub by: Option<String>,
    pub round: Option<u32>,
    pub of: Option<u32>,
    pub note: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ReportedMedia {
    #[serde(deserialize_with = "nullable")]
    pub kind: String,
    pub path: Option<String>,
    pub url: Option<String>,
    pub poster: Option<String>,
    pub caption: Option<String>,
    pub label: Option<String>,
    pub seconds: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OlderVersion {
    #[serde(deserialize_with = "nullable")]
    pub version: String,
    pub updated_at: Option<String>,
    pub path: Option<String>,
    pub url: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Deliverable {
    #[serde(deserialize_with = "nullable")]
    pub id: String,
    #[serde(deserialize_with = "nullable")]
    pub name: String,
    #[serde(deserialize_with = "nullable")]
    pub kind: String,
    pub state: Option<String>,
    #[serde(rename = "for")]
    pub for_whom: Option<String>,
    pub want: Option<String>,
    pub main: Option<bool>,
    #[serde(deserialize_with = "nullable")]
    pub version: String,
    pub updated_at: Option<String>,
    pub supersedes: Option<String>,
    pub path: Option<String>,
    pub url: Option<String>,
    pub note: Option<String>,
    pub unlocks: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub media: Vec<ReportedMedia>,
    #[serde(deserialize_with = "nullable")]
    pub versions: Vec<OlderVersion>,
    #[serde(deserialize_with = "nullable")]
    pub cards: Vec<String>,
    pub ready_at: Option<String>,
}

impl Deliverable {
    pub fn is_ready_for_owner(&self) -> bool {
        self.for_whom.as_deref() == Some("owner") && self.state.as_deref() == Some("ready")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Blocker {
    pub kind: Option<String>,
    pub waiting_on: Option<String>,
    pub what: Option<String>,
    pub text: Option<String>,
    pub short: Option<String>,
    pub since: Option<String>,
    pub until: Option<String>,
}

impl Blocker {
    pub fn who(&self) -> &str {
        self.kind
            .as_deref()
            .or(self.waiting_on.as_deref())
            .unwrap_or("")
    }
    pub fn words(&self) -> String {
        self.short
            .clone()
            .or_else(|| self.what.clone())
            .or_else(|| self.text.clone())
            .unwrap_or_default()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Progress {
    pub done: Option<u32>,
    pub total: Option<u32>,
    pub unit: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reported {
    pub title: Option<String>,
    pub now: Option<String>,
    pub next: Option<String>,
    pub goal: Option<String>,
    pub more: Option<String>,
    pub stages: Vec<Stage>,
    pub deliverables: Vec<Deliverable>,
    pub readme_questions: bool,
    pub progress: Option<Progress>,
    pub state: Option<String>,
    pub writer: Option<String>,
    pub blockers: Vec<Blocker>,
    pub blocked_on: Option<Blocker>,
}

fn field<T: for<'de> Deserialize<'de>>(v: &Value, key: &str) -> Option<T> {
    v.get(key)
        .filter(|x| !x.is_null())
        .and_then(|x| serde_json::from_value(x.clone()).ok())
}

fn rows<T: for<'de> Deserialize<'de>>(v: &Value, key: &str) -> Vec<T> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| serde_json::from_value(x.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

fn text_of(v: &Value, key: &str) -> Option<String> {
    field::<String>(v, key).filter(|s| !s.trim().is_empty())
}

pub fn reported(u: &PinnedUpdate) -> Reported {
    let Some(v) = u.reported.as_ref() else {
        return Reported::default();
    };
    Reported {
        title: text_of(v, "title"),
        now: text_of(v, "now"),
        next: text_of(v, "next"),
        goal: text_of(v, "goal"),
        more: text_of(v, "more"),
        stages: rows(v, "stages"),
        deliverables: rows(v, "deliverables"),
        readme_questions: field::<bool>(v, "readmeQuestions").unwrap_or(false),
        progress: field(v, "progress"),
        state: text_of(v, "state"),
        writer: text_of(v, "writer"),
        blockers: rows(v, "blockers"),
        blocked_on: field(v, "blockedOn"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Word {
    WaitingOnYou,
    Waiting,
    Working,
    Blocked,
    Done,
    Quiet,
    NotRead,
    NotReporting,
}

impl Word {
    pub fn text(self) -> &'static str {
        match self {
            Word::WaitingOnYou => "Waiting on you",
            Word::Waiting => "Waiting",
            Word::Working => "Working",
            Word::Blocked => "Blocked",
            Word::Done => "Done",
            Word::Quiet => "Quiet",
            Word::NotRead => "Report not read",
            Word::NotReporting => "Not reporting",
        }
    }
    pub fn tone(self) -> Option<&'static str> {
        match self {
            Word::WaitingOnYou | Word::Blocked => Some("warn"),
            Word::Done => Some("good"),
            Word::Quiet | Word::NotRead | Word::NotReporting => Some("mute"),
            _ => None,
        }
    }
    pub fn group(self) -> &'static str {
        match self {
            Word::WaitingOnYou => "Needs you",
            Word::Waiting => "Waiting",
            Word::Working => "Working",
            Word::Blocked => "Blocked",
            Word::Done => "Done",
            Word::Quiet => "Quiet",
            Word::NotRead => "Report not read",
            Word::NotReporting => "Not reporting",
        }
    }
}

pub fn open_cards_for<'a>(r: &Reported, open: &'a [Card]) -> Vec<&'a Card> {
    open.iter()
        .filter(|c| {
            matches!(c.kind.as_str(), "" | "question" | "action" | "judgement")
                && (r.writer.as_deref().is_some_and(|w| w == c.writer)
                    || r.deliverables.iter().any(|d| d.cards.contains(&c.id)))
        })
        .collect()
}

pub fn state_word(u: &PinnedUpdate, r: &Reported, cards: usize) -> Word {
    match u.display_state.as_deref() {
        Some("needsYou") => return Word::WaitingOnYou,
        Some("blocked") => return Word::Blocked,
        Some("waiting") => return Word::Waiting,
        Some("working") => return Word::Working,
        Some("done") => return Word::Done,
        Some("quiet") => return Word::Quiet,
        Some("notRead") => return Word::NotRead,
        Some("notReporting") => return Word::NotReporting,
        _ => {}
    }
    if cards > 0 {
        return Word::WaitingOnYou;
    }
    match (u.report_state.as_str(), r.state.as_deref()) {
        ("notRead", _) => Word::NotRead,
        ("none", _) => Word::NotReporting,
        ("stale", _) => Word::Quiet,
        (_, Some("waiting" | "paused")) => Word::Waiting,
        (_, Some("blocked")) => Word::Blocked,
        (_, Some("done")) => Word::Done,
        _ => Word::Working,
    }
}

pub fn cut(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        return text.to_string();
    }
    let head: String = text.chars().take(max).collect();
    let at = head
        .rfind(' ')
        .filter(|&i| i > max / 2)
        .unwrap_or(head.len());
    format!("{}…", head[..at].trim_end_matches([',', ';', ':', ' ']))
}

pub fn first_sentence(text: &str, max: usize) -> String {
    let t = text.trim();
    let end = t.find(". ").map(|i| i + 1).unwrap_or(t.len());
    cut(&t[..end], max)
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

pub fn stage_line(stages: &[Stage]) -> Option<(String, usize, usize)> {
    let shown: Vec<&Stage> = stages.iter().filter(|s| s.state != "skipped").collect();
    if shown.len() < 2 {
        return None;
    }
    let at = shown
        .iter()
        .position(|s| s.state == "now")
        .or_else(|| shown.iter().position(|s| s.state != "done"))?;
    let s = shown[at];
    let mut text = s.label.clone();
    if let Some(round) = s.round {
        text.push_str(&match s.of {
            Some(of) => format!(", round {round} of {of}"),
            None => format!(", round {round}"),
        });
    }
    Some((text, at + 1, shown.len()))
}

pub fn stage_tone(s: &Stage) -> &'static str {
    match (s.state.as_str(), s.by.as_deref()) {
        ("done", _) => "done",
        ("now", _) => "now",
        ("waiting", Some("owner")) => "you",
        ("waiting", _) => "wait",
        _ => "next",
    }
}

pub fn stage_state_words(s: &Stage) -> &'static str {
    match (s.state.as_str(), s.by.as_deref()) {
        ("done", _) => "done",
        ("now", _) => "now",
        ("waiting", Some("owner")) => "waits on you",
        ("waiting", _) => "waiting",
        _ => "to come",
    }
}

pub fn who_words(kind: &str) -> &'static str {
    match kind {
        "owner" => "You",
        "agent" => "An agent",
        "review" => "A review",
        "lock" => "The landing lock",
        "resource" => "A machine",
        "quota" => "Quota",
        _ => "Something else",
    }
}

pub fn kind_words(kind: &str) -> &'static str {
    match kind {
        "concept" => "Concept",
        "report" => "Report",
        "document" => "Document",
        "build" => "Build",
        "decisions" => "Decisions",
        "video" | "recording" => "Video",
        "screenshots" => "Screenshots",
        _ => "Other",
    }
}

pub fn share_relative(path: &str, allow_media: bool) -> Option<String> {
    let p = path.replace('\\', "/");
    let rest = ["/mnt/Cursor/", "/Volumes/Cursor/", "//TRUENAS/Cursor/"]
        .iter()
        .find_map(|prefix| p.strip_prefix(prefix))?;
    if rest
        .split('/')
        .any(|seg| seg.is_empty() || seg.starts_with('.'))
        || rest.contains(':')
        || rest.contains('%')
    {
        return None;
    }
    let parts: Vec<&str> = rest.split('/').collect();
    let ok = (parts[0] == "share" && parts.len() > 1)
        || (allow_media
            && parts.len() > 5
            && parts[0] == "agent-reports"
            && parts[1] == "v1"
            && parts[2] == "writers"
            && parts[4] == "media");
    ok.then(|| rest.to_string())
}

pub fn route_href(relative: &str) -> String {
    format!("/api/status/deliverable?path={}", js_encode(relative))
}

fn js_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub enum Opener {
    Route(String),
    Link(String),
    CopyPath(String),
    Nothing,
}

pub fn opener(path: Option<&str>, url: Option<&str>) -> Opener {
    if let Some(u) = url.filter(|u| u.starts_with("https://")) {
        return Opener::Link(u.to_string());
    }
    match path.filter(|p| !p.trim().is_empty()) {
        Some(p) => match share_relative(p, false) {
            Some(rel) => Opener::Route(route_href(&rel)),
            None => Opener::CopyPath(p.to_string()),
        },
        None => Opener::Nothing,
    }
}

pub fn ordered(list: &[Deliverable]) -> Vec<Deliverable> {
    let mut out = list.to_vec();
    out.sort_by(|a, b| {
        let key = |d: &Deliverable| {
            (
                !d.main.unwrap_or(false),
                d.for_whom.as_deref() != Some("owner"),
            )
        };
        key(a)
            .cmp(&key(b))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
    });
    let mut seen = false;
    for d in &mut out {
        if d.main == Some(true) {
            if seen {
                d.main = Some(false);
            }
            seen = true;
        }
    }
    out
}

pub type Opened = Vec<(String, f64)>;

#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    New,
    NewSince(String),
    Opened(f64),
}

pub fn mark(version: &str, opened: &Opened) -> Mark {
    if let Some((_, at)) = opened.iter().find(|(v, _)| v == version) {
        return Mark::Opened(*at);
    }
    match opened
        .iter()
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
    {
        Some((v, _)) => Mark::NewSince(v.clone()),
        None => Mark::New,
    }
}

pub const GROUPS: [&str; 7] = [
    "Blocked",
    "Working",
    "In review",
    "Waiting",
    "State not recognised",
    "Not started",
    "Done",
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaskRow {
    pub id: String,
    pub title: String,
    pub note: Option<String>,
    pub time: Option<PinnedTime>,
    pub needs_you: Option<String>,
    pub odd_state: Option<String>,
    pub done_at: Option<String>,
    pub wait: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaskGroup {
    pub label: &'static str,
    pub warn: bool,
    pub rows: Vec<TaskRow>,
}

impl TaskGroup {
    pub fn folds(&self) -> bool {
        self.rows.len() > 6 || (self.label == "Done" && self.rows.len() > 3)
    }
}

const KNOWN: [&str; 7] = [
    "todo", "working", "review", "waiting", "blocked", "done", "dropped",
];

fn canonical_state(state: &str) -> &str {
    match state {
        "fixing" => "review",
        "landing" | "ready" => "working",
        "landed" => "done",
        "queued" => "todo",
        "superseded" => "dropped",
        _ => state,
    }
}

pub fn split_odd(title: &str) -> (String, Option<String>) {
    if let Some(open) = title.rfind(" (state not recognised: ")
        && title.ends_with(')')
    {
        let state = &title[open + " (state not recognised: ".len()..title.len() - 1];
        return (title[..open].to_string(), Some(state.to_string()));
    }
    (title.to_string(), None)
}

fn group_of(state: &str) -> &'static str {
    match state {
        "blocked" => "Blocked",
        "waiting" => "Waiting",
        "working" => "Working",
        "todo" => "Not started",
        "review" => "In review",
        "done" => "Done",
        _ => "State not recognised",
    }
}

pub fn board_for<'a>(u: &PinnedUpdate, projects: &'a [Project]) -> Option<&'a Stream> {
    let pin: Vec<(&str, String)> = u
        .left
        .iter()
        .chain(u.done.iter())
        .map(|i| (i.id.as_str(), split_odd(&i.title).0))
        .collect();
    if pin.is_empty() {
        return None;
    }
    let mut hits = projects.iter().flat_map(|p| p.streams.iter()).filter(|s| {
        let items: Vec<&Item> = s
            .items
            .iter()
            .filter(|i| canonical_state(&i.state) != "dropped")
            .collect();
        items.len() == pin.len()
            && pin
                .iter()
                .all(|(id, title)| items.iter().any(|i| i.id == *id && i.title == *title))
    });
    let first = hits.next()?;
    hits.next().is_none().then_some(first)
}

fn task_note(item: &PinnedItem, closed: bool) -> Option<String> {
    let outcome = item
        .outcome
        .as_ref()
        .filter(|text| closed && !text.is_empty());
    outcome
        .or(item.note.as_ref())
        .filter(|text| !text.is_empty())
        .cloned()
}

pub fn task_groups(u: &PinnedUpdate, board: Option<&Stream>) -> Vec<TaskGroup> {
    let mut groups: Vec<TaskGroup> = Vec::new();
    let mut push =
        |label: &'static str, row: TaskRow| match groups.iter_mut().find(|g| g.label == label) {
            Some(g) => g.rows.push(row),
            None => groups.push(TaskGroup {
                label,
                warn: label == "State not recognised",
                rows: vec![row],
            }),
        };
    let all_stated = !u.left.is_empty() || !u.done.is_empty();
    if all_stated
        && u.left
            .iter()
            .chain(u.done.iter())
            .all(|i| i.state.is_some())
    {
        for item in u.left.iter().chain(u.done.iter()) {
            let state = canonical_state(item.state.as_deref().unwrap_or_default());
            if state == "dropped" {
                continue;
            }
            let (title, _) = split_odd(&item.title);
            push(
                group_of(state),
                TaskRow {
                    id: item.id.clone(),
                    title: cut(&title, 60),
                    note: task_note(item, state == "done"),
                    time: item.time.clone(),
                    needs_you: item.needs_you.clone(),
                    odd_state: (!KNOWN.contains(&state)).then(|| state.to_string()),
                    done_at: item.done_at.clone(),
                    wait: (state != "done").then(|| row_wait(u, &item.id)).flatten(),
                },
            );
        }
    } else if let Some(board) = board {
        let by_id = |id: &str| board.items.iter().find(|i| i.id == id);
        for item in u.left.iter().chain(u.done.iter()) {
            let Some(it) = by_id(&item.id) else { continue };
            let state = canonical_state(&it.state);
            if state == "dropped" {
                continue;
            }
            let label = group_of(state);
            let odd = (!KNOWN.contains(&state)).then(|| state.to_string());
            push(
                label,
                TaskRow {
                    id: item.id.clone(),
                    title: cut(&it.title, 60),
                    note: task_note(item, state == "done"),
                    time: item.time.clone(),
                    needs_you: item.needs_you.clone(),
                    odd_state: odd,
                    done_at: item.done_at.clone(),
                    wait: (state != "done").then(|| row_wait(u, &item.id)).flatten(),
                },
            );
        }
    } else {
        for item in &u.left {
            let (title, odd) = split_odd(&item.title);
            let label = if odd.is_some() {
                "State not recognised"
            } else {
                "Left"
            };
            push(
                label,
                TaskRow {
                    id: item.id.clone(),
                    title: cut(&title, 60),
                    note: task_note(item, false),
                    time: item.time.clone(),
                    needs_you: item.needs_you.clone(),
                    odd_state: odd,
                    done_at: None,
                    wait: row_wait(u, &item.id),
                },
            );
        }
        for item in &u.done {
            push(
                "Done",
                TaskRow {
                    id: item.id.clone(),
                    title: cut(&split_odd(&item.title).0, 60),
                    note: task_note(item, true),
                    time: item.time.clone(),
                    needs_you: item.needs_you.clone(),
                    odd_state: None,
                    done_at: item.done_at.clone(),
                    wait: None,
                },
            );
        }
    }
    let order = |l: &str| {
        GROUPS
            .iter()
            .position(|g| *g == l)
            .unwrap_or(if l == "Left" { 1 } else { 9 })
    };
    groups.sort_by_key(|g| order(g.label));
    groups
}

pub fn wait_words(w: &PinnedWait) -> String {
    w.short
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| w.text.clone())
}

pub fn other_wait_head(w: &PinnedWait) -> String {
    let who = w.who.as_deref().unwrap_or_else(|| match w.on.as_str() {
        "unknown" => "Blocked",
        "owner" => "Reported wait",
        on => who_words(on),
    });
    match w.task.as_deref().filter(|t| !t.is_empty()) {
        Some(task) => format!("{who} ({task})"),
        None => who.to_string(),
    }
}

pub fn short_age(seconds: i64) -> String {
    let s = seconds.max(0);
    if s < 45 {
        "just now".into()
    } else if s < 3_600 {
        format!("{} min", ((s + 30) / 60).max(1))
    } else if s < 86_400 {
        let (h, m) = (s / 3_600, (s % 3_600) / 60);
        if m == 0 || h >= 6 {
            format!("{h} h")
        } else {
            format!("{h} h {m} min")
        }
    } else {
        format!("{} d", s / 86_400)
    }
}

pub fn ago(seconds: i64) -> String {
    match short_age(seconds) {
        n if n == "just now" => n,
        n => format!("{n} ago"),
    }
}

pub const TWO_AGES_AFTER_SECONDS: i64 = 600;

pub fn two_ages(u: &PinnedUpdate) -> Option<(i64, i64)> {
    let human = u.status_updated.as_ref()?.age_seconds?;
    let beat = u.heartbeat.as_ref()?.age_seconds?;
    let said = u.reported.as_ref().is_some_and(|r| r["saidAt"].is_string());
    (said || human - beat > TWO_AGES_AFTER_SECONDS).then_some((human, beat))
}

pub fn update_age(seconds: i64) -> String {
    if (3_600..172_800).contains(&seconds) {
        format!("{} h", seconds / 3_600)
    } else {
        short_age(seconds)
    }
}

pub fn update_ago(seconds: i64) -> String {
    match update_age(seconds) {
        n if n == "just now" => n,
        n => format!("{n} ago"),
    }
}

pub fn two_ages_words(human: i64, beat: i64) -> String {
    format!(
        "updated {} · active {}",
        update_ago(human),
        update_ago(beat)
    )
}

pub fn roster_age(u: &PinnedUpdate) -> Option<(String, bool)> {
    match two_ages(u) {
        Some((human, _)) => Some((update_age(human), human > 6 * 3_600)),
        None => u
            .updated
            .as_ref()
            .and_then(|x| x.age_seconds)
            .map(|a| (short_age(a), false)),
    }
}

pub fn active_words(seconds: i64) -> String {
    format!("active {}", update_age(seconds))
}

pub fn roster_active(u: &PinnedUpdate) -> Option<String> {
    two_ages(u)
        .filter(|(human, beat)| update_age(*human) != update_age(*beat))
        .map(|(_, beat)| active_words(beat))
}

pub fn loop_lines(u: &PinnedUpdate) -> Option<(String, String)> {
    if u.looping.answer != "yes" {
        return None;
    }
    let text = u.looping.text.trim();
    let text = text.strip_prefix("Yes.").unwrap_or(text).trim();
    let full = if text.is_empty() {
        "Looping.".to_string()
    } else {
        format!("Looping: {text}")
    };
    let shared = u.board.as_ref().is_some_and(|b| b.shared);
    let task = u
        .looping
        .task
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty());
    let short = match (shared, task, u.looping.rounds) {
        (true, Some(task), Some(rounds)) => format!(
            "Looping (shared board): {task} has gone back for fixes {} without a passing review.",
            plural(rounds as usize, "time", "times")
        ),
        (true, Some(task), None) => format!("Looping (shared board): {task}."),
        _ => full.clone(),
    };
    Some((cut(&short, 72), full))
}

pub fn quiet_last(u: &PinnedUpdate, elapsed: i64) -> Option<String> {
    if let Some(s) = u.summary.as_ref().filter(|s| !s.trim().is_empty()) {
        return Some(format!("The last one said: {}", s.trim()));
    }
    let now = u.now.as_ref().map(|n| n.trim()).filter(|n| !n.is_empty())?;
    let age = u
        .heartbeat
        .as_ref()
        .and_then(|h| h.age_seconds)
        .or_else(|| u.updated.as_ref().and_then(|x| x.age_seconds));
    Some(match age {
        Some(a) => format!("Its last doing line, {}: {now}", ago(a + elapsed)),
        None => format!("Its last doing line: {now}"),
    })
}

pub fn shared_board_words(u: &PinnedUpdate) -> Option<String> {
    let b = u.board.as_ref().filter(|b| b.shared)?;
    let stream = b
        .stream_label
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| b.stream.clone());
    Some(format!("Shared {stream} board, kept by {}", b.writer))
}

pub fn things(n: usize) -> String {
    plural(n, "thing to open", "things to open")
}

pub fn group_key(label: &str) -> Option<(&'static str, &'static str)> {
    Some(match label {
        "Blocked" => ("blocked", "blocked"),
        "Working" => ("working", "working"),
        "In review" => ("review", "in review"),
        "Waiting" => ("waiting", "waiting"),
        "State not recognised" => ("unknown", "state not recognised"),
        "Not started" => ("todo", "not started"),
        "Left" => ("left", "not done"),
        _ => return None,
    })
}

pub fn work_counts(groups: &[TaskGroup]) -> Vec<(&'static str, usize, &'static str)> {
    groups
        .iter()
        .filter(|g| !g.rows.is_empty())
        .filter_map(|g| group_key(g.label).map(|(key, words)| (key, g.rows.len(), words)))
        .collect()
}

pub fn counts_words(counts: &[(&'static str, usize, &'static str)]) -> String {
    counts
        .iter()
        .map(|(_, n, words)| format!("{n} {words}"))
        .collect::<Vec<_>>()
        .join(" · ")
}

pub fn row_wait(u: &PinnedUpdate, id: &str) -> Option<String> {
    let w = u.waits.iter().find(|w| w.task.as_deref() == Some(id))?;
    let words = wait_words(w);
    let who = w
        .who
        .clone()
        .filter(|who| !who.trim().is_empty())
        .or_else(|| match w.on.as_str() {
            "unknown" | "" => None,
            on => Some(who_words(on).to_string()),
        });
    Some(match who {
        Some(who) if !words.trim().is_empty() => format!("{who}: {}", words.trim()),
        Some(who) => who,
        None => words,
    })
    .filter(|text| !text.trim().is_empty())
}

pub fn est_day(ms: f64) -> i64 {
    ((ms - 18_000_000.0) / 86_400_000.0).floor() as i64
}

pub fn est_hm(ms: f64) -> String {
    let minutes = ((ms - 18_000_000.0) / 60_000.0).floor() as i64;
    let of_day = minutes.rem_euclid(1_440);
    let (h, m) = (of_day / 60, of_day % 60);
    let half = if h < 12 { "AM" } else { "PM" };
    let h12 = if h % 12 == 0 { 12 } else { h % 12 };
    if m == 0 {
        format!("{h12} {half}")
    } else {
        format!("{h12}:{m:02} {half}")
    }
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

pub fn day_number(day: &str) -> Option<i64> {
    let mut parts = day.trim().splitn(3, '-');
    let y = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let d: i64 = parts.next()?.parse().ok()?;
    ((1..=12).contains(&m) && (1..=31).contains(&d)).then(|| days_from_civil(y, m, d))
}

pub fn day_label(day: i64, today: i64) -> String {
    match day - today {
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        _ => {
            const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
            const MONTHS: [&str; 12] = [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ];
            let (_, m, d) = civil_from_days(day);
            format!(
                "{} {} {d}",
                DAYS[(day + 4).rem_euclid(7) as usize],
                MONTHS[(m - 1) as usize]
            )
        }
    }
}

pub fn finished_today(
    rows: &[TaskRow],
    now_ms: f64,
    parse: impl Fn(&str) -> Option<f64>,
) -> (Vec<TaskRow>, Vec<TaskRow>) {
    let today = est_day(now_ms);
    let mut todays: Vec<(f64, TaskRow)> = Vec::new();
    let mut earlier = Vec::new();
    for row in rows {
        match row.done_at.as_deref().and_then(&parse) {
            Some(at) if est_day(at) == today => todays.push((at, row.clone())),
            _ => earlier.push(row.clone()),
        }
    }
    todays.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    (todays.into_iter().map(|(_, row)| row).collect(), earlier)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NextStep {
    pub id: String,
    pub title: String,
    pub next: Option<String>,
    pub time: Option<PinnedTime>,
    pub at_ms: Option<f64>,
    pub day: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ComingItem {
    pub id: String,
    pub title: String,
    pub next: String,
    pub when: String,
    pub late: bool,
    pub words: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ComingDay {
    pub label: String,
    pub items: Vec<ComingItem>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Coming {
    pub days: Vec<ComingDay>,
    pub untimed: usize,
}

pub fn legacy_day(at_ms: f64) -> Option<i64> {
    let ms = at_ms as i64;
    let hour = (ms - 18_000_000).div_euclid(3_600_000).rem_euclid(24);
    (ms.rem_euclid(3_600_000) == 3_599_000 && matches!(hour, 22 | 23)).then(|| est_day(at_ms))
}

pub fn coming_up(steps: &[NextStep], now_ms: f64) -> Coming {
    let today = est_day(now_ms);
    let mut placed: Vec<(i64, u8, f64, ComingItem)> = Vec::new();
    let mut untimed = 0;
    for s in steps {
        let Some(next) = s.next.clone().filter(|n| !n.trim().is_empty()) else {
            untimed += 1;
            continue;
        };
        let late = s.time.as_ref().is_some_and(|t| t.late);
        let words = s
            .time
            .as_ref()
            .map(|t| t.text.trim().to_string())
            .unwrap_or_default();
        let item = |fallback: String| {
            let when = if words.is_empty() {
                fallback
            } else {
                words.clone()
            };
            let when = when
                .strip_prefix("late, was due ")
                .map(str::to_string)
                .unwrap_or(when);
            ComingItem {
                id: s.id.clone(),
                title: s.title.clone(),
                next: next.clone(),
                when,
                late,
                words: words.clone(),
            }
        };
        match (s.day, s.at_ms) {
            _ if late => placed.push((today, 0, s.at_ms.unwrap_or(0.0), item(String::new()))),
            (Some(day), _) => placed.push((day.max(today), 2, 0.0, item(String::new()))),
            (None, Some(at)) => placed.push((est_day(at).max(today), 1, at, item(est_hm(at)))),
            (None, None) => untimed += 1,
        }
    }
    placed.sort_by(|a, b| {
        (a.0, a.1)
            .cmp(&(b.0, b.1))
            .then(a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))
    });
    let mut days: Vec<(i64, ComingDay)> = Vec::new();
    for (day, _, _, item) in placed {
        match days.last_mut() {
            Some((d, group)) if *d == day => group.items.push(item),
            _ => days.push((
                day,
                ComingDay {
                    label: day_label(day, today),
                    items: vec![item],
                },
            )),
        }
    }
    Coming {
        days: days.into_iter().map(|(_, d)| d).collect(),
        untimed,
    }
}

pub fn untimed_words(n: usize) -> String {
    if n == 1 {
        "1 thread gives no time".into()
    } else {
        format!("{n} threads give no time")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn update(reported: Value) -> PinnedUpdate {
        PinnedUpdate {
            report_state: "fresh".into(),
            reported: Some(reported),
            ..Default::default()
        }
    }

    #[test]
    fn a_report_without_v2_fields_reads_as_nothing_reported() {
        let u = PinnedUpdate {
            report_state: "fresh".into(),
            ..Default::default()
        };
        let r = reported(&u);
        assert_eq!(r, Reported::default());
        assert_eq!(state_word(&u, &r, 0), Word::Working);
    }

    #[test]
    fn one_bad_row_drops_only_that_row() {
        let u = update(json!({
            "stages": [{"label": "Study", "state": "done"}, {"label": 5}, {"label": "Land", "state": "next"}],
            "deliverables": [{"id": "a", "name": "A", "kind": "concept", "version": "v1"}, "nonsense"]
        }));
        let r = reported(&u);
        assert_eq!(r.stages.len(), 2);
        assert_eq!(r.deliverables.len(), 1);
    }

    #[test]
    fn state_words_follow_the_rules_order() {
        let ready = update(
            json!({"deliverables": [{"id": "a", "name": "A", "kind": "concept", "version": "v1", "for": "owner", "state": "ready"}], "state": "working"}),
        );
        assert_eq!(state_word(&ready, &reported(&ready), 0), Word::Working);
        let card = update(json!({"state": "working"}));
        assert_eq!(state_word(&card, &reported(&card), 2), Word::WaitingOnYou);
        let mut waiting = update(json!({"state": "working"}));
        waiting.blocked.text = "Waiting on an agent: B lands".into();
        assert_eq!(state_word(&waiting, &reported(&waiting), 0), Word::Working);
        for (s, w) in [
            ("working", Word::Working),
            ("idle", Word::Working),
            ("done", Word::Done),
        ] {
            let u = update(json!({ "state": s }));
            assert_eq!(state_word(&u, &reported(&u), 0), w);
        }
        let mut unread = update(json!({}));
        unread.report_state = "notRead".into();
        assert_eq!(state_word(&unread, &reported(&unread), 0), Word::NotRead);
        unread.display_state = Some("notRead".into());
        assert_eq!(state_word(&unread, &reported(&unread), 0), Word::NotRead);
        let mut stale = update(json!({}));
        stale.report_state = "stale".into();
        assert_eq!(state_word(&stale, &reported(&stale), 3), Word::WaitingOnYou);
    }

    #[test]
    fn the_stage_line_counts_without_skipped_steps() {
        let stages: Vec<Stage> = serde_json::from_value(json!([
            {"label": "Study", "state": "done"}, {"label": "Old", "state": "skipped"},
            {"label": "Build", "state": "done"}, {"label": "Reviews", "state": "now", "round": 2},
            {"label": "Your look", "state": "waiting", "by": "owner"}, {"label": "Max reviews", "state": "next"},
            {"label": "Land", "state": "next"}
        ]))
        .unwrap();
        assert_eq!(
            stage_line(&stages),
            Some(("Reviews, round 2".to_string(), 3, 6))
        );
        assert_eq!(stage_tone(&stages[4]), "you");
        assert!(stage_line(&stages[..1]).is_none());
    }

    #[test]
    fn only_share_paths_open_through_the_route() {
        assert_eq!(
            share_relative("/mnt/Cursor/share/aac/round2/concept c2.html", false).as_deref(),
            Some("share/aac/round2/concept c2.html")
        );
        assert_eq!(
            share_relative("\\\\TRUENAS\\Cursor\\share\\x.md", false).as_deref(),
            Some("share/x.md")
        );
        assert!(share_relative("/Volumes/Cursor/share/../etc/passwd", false).is_none());
        assert!(share_relative("/home/me/state.json", false).is_none());
        assert!(
            share_relative(
                "/mnt/Cursor/agent-reports/v1/writers/vm.a/media/x.png",
                false
            )
            .is_none()
        );
        assert!(
            share_relative(
                "/mnt/Cursor/agent-reports/v1/writers/vm.a/media/x.png",
                true
            )
            .is_some()
        );
        assert_eq!(
            route_href("share/a b/c.html"),
            "/api/status/deliverable?path=share%2Fa%20b%2Fc.html"
        );
        assert_eq!(
            opener(Some("/home/me/lead-state.md"), None),
            Opener::CopyPath("/home/me/lead-state.md".into())
        );
        assert!(matches!(
            opener(None, Some("https://x.test/a")),
            Opener::Link(_)
        ));
        assert_eq!(opener(None, Some("javascript:alert(1)")), Opener::Nothing);
    }

    #[test]
    fn marks_say_new_new_since_or_opened() {
        assert_eq!(mark("v2", &vec![]), Mark::New);
        assert_eq!(
            mark("v2", &vec![("v1".into(), 5.0)]),
            Mark::NewSince("v1".into())
        );
        assert_eq!(
            mark("v2", &vec![("v1".into(), 5.0), ("v2".into(), 9.0)]),
            Mark::Opened(9.0)
        );
    }

    #[test]
    fn one_unknown_task_state_marks_one_row_and_the_list_still_shows() {
        let u = PinnedUpdate {
            left: vec![
                PinnedItem {
                    id: "a".into(),
                    title: "Sweep".into(),
                    ..Default::default()
                },
                PinnedItem {
                    id: "b".into(),
                    title: "Second review (state not recognised: shelved)".into(),
                    ..Default::default()
                },
            ],
            done: vec![PinnedItem {
                id: "c".into(),
                title: "Study".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let plain = task_groups(&u, None);
        assert_eq!(
            plain
                .iter()
                .map(|g| (g.label, g.rows.len()))
                .collect::<Vec<_>>(),
            vec![("Left", 1), ("State not recognised", 1), ("Done", 1)]
        );
        assert_eq!(plain[1].rows[0].odd_state.as_deref(), Some("shelved"));
        let stream = Stream {
            items: vec![
                Item {
                    id: "a".into(),
                    title: "Sweep".into(),
                    state: "working".into(),
                    ..Default::default()
                },
                Item {
                    id: "b".into(),
                    title: "Second review".into(),
                    state: "shelved".into(),
                    ..Default::default()
                },
                Item {
                    id: "c".into(),
                    title: "Study".into(),
                    state: "done".into(),
                    ..Default::default()
                },
                Item {
                    id: "d".into(),
                    title: "Gone".into(),
                    state: "dropped".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let projects = vec![Project {
            streams: vec![stream],
            ..Default::default()
        }];
        let board = board_for(&u, &projects);
        assert!(board.is_some());
        let grouped = task_groups(&u, board);
        assert_eq!(
            grouped.iter().map(|g| g.label).collect::<Vec<_>>(),
            vec!["Working", "State not recognised", "Done"]
        );
        let twice = vec![projects[0].clone(), projects[0].clone()];
        assert!(board_for(&u, &twice).is_none());
    }

    #[test]
    fn the_servers_own_item_states_group_without_a_board() {
        let item = |id: &str, state: &str| PinnedItem {
            id: id.into(),
            title: format!("Task {id}"),
            state: Some(state.into()),
            ..Default::default()
        };
        let u = PinnedUpdate {
            left: vec![
                item("a", "working"),
                item("b", "queued"),
                item("c", "review"),
                item("d", "todo"),
            ],
            done: vec![item("e", "landed")],
            ..Default::default()
        };
        let groups = task_groups(&u, None);
        assert_eq!(
            groups.iter().map(|g| g.label).collect::<Vec<_>>(),
            vec!["Working", "In review", "Not started", "Done"]
        );
        assert!(groups[2].rows.iter().all(|row| row.odd_state.is_none()));
        let r = Reported {
            writer: Some("vm.a".into()),
            ..Default::default()
        };
        let cards = vec![
            Card {
                id: "1".into(),
                writer: "vm.a".into(),
                ..Default::default()
            },
            Card {
                id: "2".into(),
                writer: "vm.b".into(),
                ..Default::default()
            },
        ];
        assert_eq!(open_cards_for(&r, &cards).len(), 1);
    }

    #[test]
    fn big_groups_fold() {
        let g = TaskGroup {
            label: "In review",
            warn: false,
            rows: vec![TaskRow::default(); 7],
        };
        assert!(g.folds());
        let d = TaskGroup {
            label: "Done",
            warn: false,
            rows: vec![TaskRow::default(); 4],
        };
        assert!(d.folds());
        let s = TaskGroup {
            label: "Not started",
            warn: false,
            rows: vec![TaskRow::default(); 6],
        };
        assert!(!s.folds());
    }

    #[test]
    fn cuts_at_a_whole_word() {
        assert_eq!(cut("short", 60), "short");
        let long = "Review of today's Settings: what is wrong, the duplicates and the dead buttons";
        let c = cut(long, 60);
        assert!(c.chars().count() <= 61 && c.ends_with('…') && !c.contains("dupli…"));
        assert_eq!(first_sentence("One. Two.", 140), "One.");
    }

    #[test]
    fn main_comes_first_and_only_once() {
        let list: Vec<Deliverable> = serde_json::from_value(json!([
            {"id": "a", "name": "A", "kind": "report", "version": "v1", "updatedAt": "2026-11-11T10:00:00Z"},
            {"id": "b", "name": "B", "kind": "concept", "version": "v1", "main": true},
            {"id": "c", "name": "C", "kind": "concept", "version": "v1", "main": true, "for": "owner"}
        ]))
        .unwrap();
        let o = ordered(&list);
        assert_eq!(
            o.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(),
            ["c", "b", "a"]
        );
        assert_eq!(o.iter().filter(|d| d.main == Some(true)).count(), 1);
    }

    fn mixed_waits() -> PinnedUpdate {
        serde_json::from_value(json!({
            "id": "t1", "title": "Settings managers", "machine": "vm", "reportState": "fresh",
            "blocked": { "text": "Waiting on you: Open the preview and answer card SM-0; Answers to WL1 to WL5. Blocked: Browsers reserved (waiting on resource).", "waitingOnYou": true },
            "looping": { "answer": "no", "text": "No." },
            "waits": [
                { "on": "owner", "text": "Open the preview and answer card SM-0", "from": "thread", "since": "2026-11-11T16:54:51Z" },
                { "on": "resource", "text": "Browsers on the VM and Nas1 are reserved.", "task": "SWEEP", "from": "tasks", "since": "2026-11-11T18:21:07Z" },
                { "on": "owner", "text": "Answers to WL1 to WL5.", "task": "WORK-LANES", "from": "tasks" },
                { "on": "review", "text": "Second reviewer pass.", "task": "PAGE-FRAME", "from": "tasks" },
                { "on": "agent", "text": "The fix worker's rebuild.", "short": "Rebuild", "task": "GLM-FIXES", "from": "tasks" },
                { "on": "unknown", "text": "Blocked; the report does not say on what.", "task": "LAND", "from": "tasks" },
                "a row this page cannot read"
            ],
            "statusUpdated": { "text": "Updated 1 day ago", "at": "2026-11-11T18:21:12Z", "ageSeconds": 126000 },
            "heartbeat": { "text": "Active 2 min ago", "at": "2026-11-13T05:30:00Z", "ageSeconds": 120 },
            "now": "The review said READY; the press test waits for the browsers.",
            "summary": "The review said READY; the press test waits for the browsers."
        }))
        .unwrap()
    }

    #[test]
    fn waits_on_others_show_beside_an_owner_wait() {
        let u = mixed_waits();
        assert_eq!(u.waits.len(), 6);
        let others: Vec<(String, String)> = u
            .waits
            .iter()
            .map(|w| (other_wait_head(w), wait_words(w)))
            .collect();
        assert_eq!(
            others,
            [
                (
                    "Reported wait".into(),
                    "Open the preview and answer card SM-0".into()
                ),
                (
                    "A machine (SWEEP)".to_string(),
                    "Browsers on the VM and Nas1 are reserved.".to_string()
                ),
                (
                    "Reported wait (WORK-LANES)".into(),
                    "Answers to WL1 to WL5.".into()
                ),
                (
                    "A review (PAGE-FRAME)".into(),
                    "Second reviewer pass.".into()
                ),
                ("An agent (GLM-FIXES)".into(), "Rebuild".into()),
                (
                    "Blocked (LAND)".into(),
                    "Blocked; the report does not say on what.".into()
                ),
            ]
        );
    }

    #[test]
    fn an_old_summary_keeps_its_own_age_beside_a_fresh_heartbeat() {
        let u = mixed_waits();
        assert_eq!(two_ages(&u), Some((126_000, 120)));
        assert_eq!(
            two_ages_words(126_000, 120),
            "updated 35 h ago · active 2 min ago"
        );
        assert_eq!(
            two_ages_words(35 * 3600, 30),
            "updated 35 h ago · active just now"
        );
        assert_eq!(
            two_ages_words(36 * 3600, 35 * 3600),
            "updated 36 h ago · active 35 h ago"
        );
        let mut same = u.clone();
        same.heartbeat.as_mut().unwrap().age_seconds = Some(126_000 - 30);
        assert_eq!(two_ages(&same), None);
        assert_eq!(roster_age(&u), Some(("35 h".to_string(), true)));
        assert_eq!(format!("as of {}", update_ago(126_000)), "as of 35 h ago");
        assert_eq!(update_age(3 * 86_400), "3 d");
        let mut thread_only = u;
        thread_only.status_updated = None;
        assert_eq!(two_ages(&thread_only), None);
        assert_eq!(roster_age(&thread_only), None);
    }

    #[test]
    fn a_quiet_thread_without_a_summary_shows_its_last_doing_line_with_its_age() {
        let mut u: PinnedUpdate = serde_json::from_value(json!({
            "id": "scout", "title": "Scout", "machine": "vm", "reportState": "stale",
            "staleNote": "No status update for 2 days. If it is finished, unpin it in T3.",
            "now": "Reading the wonderer's notes for batch 3.",
            "heartbeat": { "text": "Active 2 days ago", "at": "2026-11-11T05:00:00Z", "ageSeconds": 172800 },
            "updated": { "text": "Updated 2 days ago", "at": "2026-11-11T05:00:00Z", "ageSeconds": 172800 }
        }))
        .unwrap();
        assert_eq!(
            quiet_last(&u, 0).as_deref(),
            Some("Its last doing line, 2 d ago: Reading the wonderer's notes for batch 3.")
        );
        u.summary = Some("Batch 2 done.".into());
        assert_eq!(
            quiet_last(&u, 0).as_deref(),
            Some("The last one said: Batch 2 done.")
        );
        u.summary = None;
        u.now = None;
        assert_eq!(quiet_last(&u, 0), None);
    }

    #[test]
    fn a_shared_stream_board_names_its_owner() {
        let mut u: PinnedUpdate = serde_json::from_value(json!({
            "id": "split", "title": "Split v3", "machine": "vm", "reportState": "fresh",
            "board": { "writer": "vm.projects-lead", "project": "puppet-master", "stream": "P", "streamLabel": "Projects", "shared": true }
        }))
        .unwrap();
        assert_eq!(
            shared_board_words(&u).as_deref(),
            Some("Shared Projects board, kept by vm.projects-lead")
        );
        u.board.as_mut().unwrap().shared = false;
        assert_eq!(shared_board_words(&u), None);
    }

    #[test]
    fn the_roster_corner_keeps_the_active_age_beside_an_older_summary() {
        let u: PinnedUpdate = serde_json::from_value(json!({
            "id": "pm7", "title": "Build PMConcept7", "machine": "vm", "reportState": "fresh",
            "updated": { "text": "Updated 20 min ago", "at": "2026-11-13T13:32:25Z", "ageSeconds": 1200 },
            "statusUpdated": { "text": "Updated 2 hours ago", "at": "2026-11-13T11:45:55Z", "ageSeconds": 7620 },
            "heartbeat": { "text": "Active 20 min ago", "at": "2026-11-13T13:32:25Z", "ageSeconds": 1200 }
        }))
        .unwrap();
        assert_eq!(roster_age(&u), Some(("2 h".to_string(), false)));
        assert_eq!(roster_active(&u).as_deref(), Some("active 20 min"));
        assert_eq!(active_words(30), "active just now");
        assert_eq!(active_words(45 * 3600 + 120), "active 45 h");
        assert_eq!(active_words(3840), "active 1 h");
        assert_eq!(update_age(83 * 60), "1 h");
        let mut close = u.clone();
        close.status_updated.as_mut().unwrap().age_seconds = Some(165_000);
        close.heartbeat.as_mut().unwrap().age_seconds = Some(162_400);
        assert_eq!(roster_age(&close), Some(("45 h".to_string(), true)));
        assert_eq!(roster_active(&close), None);
        let mut same = u.clone();
        same.status_updated.as_mut().unwrap().age_seconds = Some(1260);
        assert_eq!(roster_active(&same), None);
        assert_eq!(roster_age(&same), Some(("20 min".to_string(), false)));
    }

    #[test]
    fn a_shared_board_loop_keeps_its_task_and_rounds_in_the_roster_line() {
        let mut u: PinnedUpdate = serde_json::from_value(json!({
            "id": "split", "title": "Improve Project Management Page Readability", "machine": "vm", "reportState": "fresh",
            "looping": { "answer": "yes", "task": "P-BATCH2", "rounds": 4,
                "text": "Yes. On the shared P board kept by vm.claude-projects-refresh, P-BATCH2 has gone back for fixes 4 times without a passing review." },
            "board": { "writer": "vm.claude-projects-refresh", "project": "puppet-master", "stream": "P", "shared": true }
        }))
        .unwrap();
        let (short, full) = loop_lines(&u).unwrap();
        assert_eq!(
            short,
            "Looping (shared board): P-BATCH2 has gone back for fixes 4 times…"
        );
        assert!(short.chars().count() <= 73, "{short}");
        assert_eq!(
            full,
            "Looping: On the shared P board kept by vm.claude-projects-refresh, P-BATCH2 has gone back for fixes 4 times without a passing review."
        );
        u.board.as_mut().unwrap().shared = false;
        u.looping.text =
            "Yes. P-BATCH2 has gone back for fixes 4 times without a passing review.".into();
        assert_eq!(
            loop_lines(&u).unwrap().0,
            "Looping: P-BATCH2 has gone back for fixes 4 times without a passing…"
        );
        u.board.as_mut().unwrap().shared = true;
        u.looping.task = None;
        assert!(loop_lines(&u).unwrap().0.starts_with("Looping: P-BATCH2"));
        u.looping.answer = "no".into();
        assert_eq!(loop_lines(&u), None);
    }

    fn row(id: &str, done_at: Option<&str>) -> TaskRow {
        TaskRow {
            id: id.into(),
            title: format!("Task {id}"),
            done_at: done_at.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn open_rows_count_by_state_in_the_sheets_order() {
        let item = |id: &str, state: &str| PinnedItem {
            id: id.into(),
            title: format!("Task {id}"),
            state: Some(state.into()),
            ..Default::default()
        };
        let u = PinnedUpdate {
            left: vec![
                item("a", "waiting"),
                item("b", "working"),
                item("c", "queued"),
                item("d", "landing"),
                item("e", "blocked"),
            ],
            done: vec![item("f", "done")],
            ..Default::default()
        };
        let groups = task_groups(&u, None);
        assert_eq!(
            groups.iter().map(|g| g.label).collect::<Vec<_>>(),
            ["Blocked", "Working", "Waiting", "Not started", "Done"]
        );
        let counts = work_counts(&groups);
        assert_eq!(
            counts_words(&counts),
            "1 blocked · 2 working · 1 waiting · 1 not started"
        );
        assert_eq!(
            counts.iter().map(|c| c.0).collect::<Vec<_>>(),
            ["blocked", "working", "waiting", "todo"]
        );
        assert!(work_counts(&[]).is_empty());
    }

    #[test]
    fn a_row_shows_what_it_waits_on_by_name() {
        let u: PinnedUpdate = serde_json::from_value(json!({
            "waits": [
                { "on": "agent", "who": "Event Authority", "text": "Its harness steps.", "short": "its harness steps", "task": "P-RESEAL", "from": "tasks" },
                { "on": "resource", "text": "Browsers are reserved.", "task": "SWEEP", "from": "tasks" },
                { "on": "unknown", "text": "Blocked; the report does not say on what.", "task": "LAND", "from": "tasks" },
                { "on": "owner", "text": "Answer card SM-0", "from": "thread" }
            ]
        }))
        .unwrap();
        assert_eq!(
            row_wait(&u, "P-RESEAL").as_deref(),
            Some("Event Authority: its harness steps")
        );
        assert_eq!(
            row_wait(&u, "SWEEP").as_deref(),
            Some("A machine: Browsers are reserved.")
        );
        assert_eq!(
            row_wait(&u, "LAND").as_deref(),
            Some("Blocked; the report does not say on what.")
        );
        assert_eq!(row_wait(&u, "OTHER"), None);
    }

    #[test]
    fn times_and_days_read_in_est() {
        let seven_pm = 1_795_046_400_000.0;
        assert_eq!(est_hm(seven_pm), "7 PM");
        assert_eq!(
            est_hm(seven_pm + 9.0 * 3_600_000.0 + 1_800_000.0),
            "4:30 AM"
        );
        assert_eq!(est_hm(seven_pm - 7.0 * 3_600_000.0), "12 PM");
        let today = est_day(seven_pm);
        assert_eq!(day_number("2026-11-18"), Some(today));
        assert_eq!(day_label(today, today), "Today");
        assert_eq!(day_label(today + 1, today), "Tomorrow");
        assert_eq!(day_label(today + 2, today), "Fri Nov 20");
        assert_eq!(day_number("2026-13-01"), None);
        assert_eq!(day_number("soon"), None);
    }

    #[test]
    fn only_rows_finished_today_are_todays_newest_first() {
        let now = 1_795_046_400_000.0;
        let parse = |iso: &str| match iso {
            "noon" => Some(now - 7.0 * 3_600_000.0),
            "ten" => Some(now - 9.0 * 3_600_000.0),
            "last-night" => Some(now - 20.0 * 3_600_000.0),
            _ => None,
        };
        let rows = vec![
            row("a", Some("ten")),
            row("b", Some("last-night")),
            row("c", Some("noon")),
            row("d", None),
        ];
        let (today, earlier) = finished_today(&rows, now, parse);
        assert_eq!(
            today.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["c", "a"]
        );
        assert_eq!(
            earlier.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["b", "d"]
        );
    }

    #[test]
    fn coming_up_orders_next_steps_by_time_and_counts_the_untimed() {
        let now = 1_795_046_400_000.0 - 5.0 * 3_600_000.0;
        let hour = 3_600_000.0;
        let step = |id: &str, at: Option<f64>, day: Option<i64>, text: &str, late: bool| NextStep {
            id: id.into(),
            title: format!("Thread {id}"),
            next: Some(format!("Next of {id}")),
            time: Some(PinnedTime {
                text: text.into(),
                late,
            }),
            at_ms: at,
            day,
        };
        let today = est_day(now);
        let steps = vec![
            step("seven", Some(now + 5.0 * hour), None, "7 PM", false),
            step("half-four", Some(now + 2.5 * hour), None, "4:30 PM", false),
            step("thu", Some(now + 19.5 * hour), None, "Thu 9:30 AM", false),
            step("by-fri", None, Some(today + 2), "by Fri", false),
            step("late", Some(now - hour), None, "late, was due 1 PM", true),
            step("after", None, None, "after the merge lands", false),
            NextStep {
                id: "silent".into(),
                ..Default::default()
            },
        ];
        let c = coming_up(&steps, now);
        type Day = (String, Vec<(String, String, bool)>);
        let drawn: Vec<Day> = c
            .days
            .iter()
            .map(|d| {
                (
                    d.label.clone(),
                    d.items
                        .iter()
                        .map(|i| (i.id.clone(), i.when.clone(), i.late))
                        .collect(),
                )
            })
            .collect();
        assert_eq!(
            drawn,
            vec![
                (
                    "Today".to_string(),
                    vec![
                        ("late".to_string(), "1 PM".to_string(), true),
                        ("half-four".to_string(), "4:30 PM".to_string(), false),
                        ("seven".to_string(), "7 PM".to_string(), false),
                    ]
                ),
                (
                    "Tomorrow".to_string(),
                    vec![("thu".to_string(), "Thu 9:30 AM".to_string(), false)]
                ),
                (
                    "Fri Nov 20".to_string(),
                    vec![("by-fri".to_string(), "by Fri".to_string(), false)]
                ),
            ]
        );
        assert_eq!(c.untimed, 2);
        assert_eq!(untimed_words(c.untimed), "2 threads give no time");
        assert_eq!(untimed_words(1), "1 thread gives no time");
        assert_eq!(coming_up(&[], now), Coming::default());
    }

    #[test]
    fn a_day_only_next_step_says_its_day_never_an_end_of_day_clock() {
        let report: Value = json!({
            "schema": "status@1", "writer": "vm.example", "seq": 7, "t3Thread": "t-1",
            "writtenAt": "2026-11-24T14:00:00Z", "saidAt": "2026-11-24T14:00:00Z",
            "summary": "Settings managers are in their second review.", "goal": "Settings managers land",
            "next": "Settings managers land on main", "nextBy": "2026-11-27T04:59:59Z", "nextByDay": "2026-11-26",
            "blockers": [], "looping": null
        });
        let now = 1_795_046_400_000.0 + 5.0 * 86_400_000.0 + 14.0 * 3_600_000.0;
        let next_by = 1_795_046_400_000.0 + 8.0 * 86_400_000.0 + 4.0 * 3_600_000.0 + 3_599_000.0;
        assert_eq!(report["nextBy"], "2026-11-27T04:59:59Z");
        let day = report["nextByDay"].as_str().and_then(day_number);
        let step = |id: &str, at: Option<f64>, day: Option<i64>, text: &str| NextStep {
            id: id.into(),
            title: format!("Thread {id}"),
            next: Some(format!("Next of {id}")),
            time: Some(PinnedTime {
                text: text.into(),
                late: false,
            }),
            at_ms: at,
            day,
        };
        let thu_ten = next_by - 14.0 * 3_600_000.0 + 1_000.0;
        let c = coming_up(
            &[
                step("by-thu", Some(next_by), day, "by Thu"),
                step("thu-ten", Some(thu_ten), None, "Thu 10 AM"),
            ],
            now,
        );
        assert_eq!(c.days.len(), 1, "{c:?}");
        assert_eq!(c.days[0].label, "Thu Nov 26");
        let items: Vec<(&str, &str)> = c.days[0]
            .items
            .iter()
            .map(|i| (i.id.as_str(), i.when.as_str()))
            .collect();
        assert_eq!(items, [("thu-ten", "Thu 10 AM"), ("by-thu", "by Thu")]);
    }

    #[test]
    fn an_older_end_of_day_instant_reads_as_its_day() {
        let thu_end = 1_795_046_400_000.0 + 8.0 * 86_400_000.0 + 4.0 * 3_600_000.0 + 3_599_000.0;
        assert_eq!(legacy_day(thu_end), day_number("2026-11-26"));
        assert_eq!(legacy_day(thu_end - 3_600_000.0), day_number("2026-11-26"));
        assert_eq!(
            legacy_day(thu_end - 2.0 * 3_600_000.0),
            None,
            "9:59:59 PM is a time"
        );
        assert_eq!(
            legacy_day(thu_end - 59_000.0),
            None,
            "11:59 PM sharp is a time"
        );
    }
}
