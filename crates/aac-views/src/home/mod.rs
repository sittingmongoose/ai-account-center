//! Home: view-model.mjs `dashboardViewModel` (view model v3), built from the same three server reads the page makes
//! (GET /api/accounts/dashboard, /api/claude/desktop-profiles and /api/antigravity/profiles) and the page's own
//! context (its clock, display time zone, platform, refresh interval, user, host and format probe), carried in the
//! M3 presentation envelope with the display-zone clock and day words and the collation ranks it needs
//! (`src/web-server/views/home-context.ts` `homeReadInput`). No Claude Open is in progress: while one runs the page
//! draws its own view (the progress line lives only in the browser).

// The page builds these words ahead of the rows that call them (Details' groups, the frame's
// chrome line, the session's words): until those rows land, the wasm build has no consumer, so
// the dead-code lint would fire on every word. The server build uses them all, and the rows
// that follow remove this allowance as they add their caller.
#![cfg_attr(not(feature = "server"), allow(dead_code))]
mod antigravity;
pub mod details;
#[cfg(feature = "server")]
pub mod details_view;
#[cfg(feature = "server")]
pub mod fed;
pub mod memo;
#[cfg(feature = "server")]
mod server;
mod signins;
pub mod windows;

#[cfg(feature = "server")]
pub use server::{FedInput, build, build_fed, compose, compose_named};

use crate::js::*;
use aac_api::home::*;
use serde_json::{Map, Value};
use windows::{MeterOpts, Win};

pub(crate) type Acc<'a> = &'a Map<String, Value>;

const COMPUTERS_JSON: &str = include_str!("../../../../web-dashboard/public/computers.json");

/// The page's provider registry (view-model.mjs `PROVIDER_REGISTRY`: id, label, long label,
/// sign-in, multi) and its card providers (`CARD_PROVIDERS`) are the shared table's dashboard
/// rows (config/tables/providers.json `page`, `card`); tests/spec/tables.test.ts binds the page's
/// copies to the same table.
fn registry() -> impl Iterator<
    Item = (
        &'static aac_providers::Provider,
        &'static aac_providers::Page,
    ),
> {
    aac_providers::dashboard_providers().filter_map(|p| p.page.as_ref().map(|page| (p, page)))
}
const STALE_MS: i64 = 30 * 60_000;

/// What every part of the build shares: the formatters and the computer registry.
pub struct Ctx {
    /// en-US formatters in the display zone.
    pub fmt: Fmt,
    /// `computers.json` ids and labels, in file order.
    pub computers: Vec<(String, String)>,
    /// R1 (fed): this response's `updatedAt`, which the held generation leaves out (it is the request's clock).
    /// `None` reads the dashboard's own.
    pub updated_at: Option<String>,
    /// R1b (fed): the held generation's memo for this page zone and style; `None` computes everything.
    pub memo: Option<std::sync::Arc<memo::Memo>>,
    /// The served pages can omit individual quota readings outside the reading domain.
    pub(crate) partial_quota_numbers: bool,
}

fn duration(ms: i64) -> String {
    let m = ms.max(0) / 60_000;
    let (h, d) = (m / 60, m / 60 / 24);
    if d >= 1 {
        format!("{d}d {}h", h % 24)
    } else if h >= 1 {
        format!("{h}h {}m", m % 60)
    } else {
        format!("{}m", m.max(1))
    }
}

impl Ctx {
    /// A quota reading this build will format: while served, a reading outside `aac_num`'s reading domain is dropped
    /// alone (its meter keeps an honest unavailable) instead of declining the whole view.
    fn quota_number(&self, number: Option<f64>) -> Option<f64> {
        number.filter(|&n| !self.partial_quota_numbers || aac_num::view::reading_admitted(n))
    }

    fn quota_arithmetic_text(&self, number: f64) -> R<String> {
        if self.partial_quota_numbers {
            nf2_any(number)
        } else {
            self.nf2(number)
        }
    }

    /// `fmt.dateTime(t)`, kept in the memo (it reads only the page zone and style).
    pub fn date_time(&self, t: i64) -> R<String> {
        match &self.memo {
            Some(memo) => memo.text(memo::Key::DateTime(t), || self.fmt.date_time(t)),
            None => self.fmt.date_time(t),
        }
    }

    /// `nf2(x)`, kept in the memo.
    pub fn nf2(&self, x: f64) -> R<String> {
        match &self.memo {
            Some(memo) => memo.text(memo::Key::Nf2(x.to_bits()), || nf2(x)),
            None => nf2(x),
        }
    }

    /// view-model.mjs `relative` of a known time.
    pub fn relative_ms(&self, t: i64) -> String {
        let delta = self.fmt.now - t;
        if delta < 10_000 {
            "just now".into()
        } else {
            format!("{} ago", duration(delta))
        }
    }
    /// `relative(value, now)` of a text field (`''` when it does not parse).
    pub fn relative(&self, v: Option<&str>) -> R<String> {
        Ok(match v.map(parse_date).transpose()?.flatten() {
            Some(t) => self.relative_ms(t),
            None => String::new(),
        })
    }
    /// view-model.mjs `resetIn` of a known time.
    pub fn reset_in(&self, t: i64) -> String {
        let delta = t - self.fmt.now;
        if delta <= 0 {
            "reset due".into()
        } else {
            format!("resets in {}", duration(delta))
        }
    }
    /// view-model.mjs `platformLabel`.
    pub fn platform_label(&self, id: Option<&str>) -> R<String> {
        let Some(id) = id else {
            return Ok("Unknown".into());
        };
        lookup(&[], id)?;
        // `{ ...HOST_LABELS, linux: 'Linux' }`
        if id == "linux" {
            return Ok("Linux".into());
        }
        if let Some((_, label)) = self.computers.iter().find(|(k, _)| k == id)
            && !label.is_empty()
        {
            return Ok(label.clone());
        }
        if id.is_empty() {
            return Ok("Unknown".into());
        }
        title_word(id)
    }
    /// view-model.mjs `hostLabel`: the display-only `host`, else the platform (`??`, so an empty host stays).
    pub fn host_label(&self, account: Acc) -> R<String> {
        let host = str_field(account.get("host"))?;
        self.platform_label(match host {
            Some(h) => Some(h),
            None => str_field(account.get("platform"))?,
        })
    }
}

/// `run(value, strong, tone)`.
fn run(text: impl Into<String>, strong: bool, tone: &str) -> Run {
    Run {
        text: text.into(),
        strong,
        tone: Some(tone.into()),
    }
}
fn plain(text: impl Into<String>) -> Run {
    run(text, false, "")
}

/// view-model.mjs `wordsOf`.
fn words_of(runs: &[Run]) -> Vec<Run> {
    runs.iter()
        .flat_map(|r| {
            split_ws(&r.text)
                .into_iter()
                .map(|w| run(w, r.strong, r.tone.as_deref().unwrap_or("")))
                .collect::<Vec<_>>()
        })
        .collect()
}
fn runs_text(runs: &[Run]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}
fn no_foot() -> FootView {
    FootView::default()
}
fn joined(parts: &[String]) -> String {
    parts
        .iter()
        .filter(|p| !p.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(" · ")
}
fn plural(n: usize) -> &'static str {
    if n == 1 { "account" } else { "accounts" }
}

/// view-model.mjs `planLabel` (`provider` only matters for Cursor).
pub(crate) fn plan_label(plan: &str, provider: Option<&str>) -> R<String> {
    if provider == Some("cursor") {
        let x = [
            ("plus", "X Plus"),
            ("premium", "X Premium"),
            ("super", "X Super"),
            ("unified_ultra", "X Ultra"),
        ];
        let legacy = [
            ("free", "Free"),
            ("pro", "Pro"),
            ("pro_plus", "Pro+"),
            ("ultra", "Cursor Ultra"),
            ("team", "Team"),
            ("enterprise", "Enterprise"),
        ];
        return Ok(x
            .iter()
            .chain(legacy.iter())
            .find(|(k, _)| *k == plan)
            .map(|(_, v)| (*v).to_string())
            .unwrap_or_else(|| plan.to_string()));
    }
    if plan.is_empty() {
        return Ok(String::new());
    }
    if utf16_len(plan) <= 5 {
        title_word(plan)
    } else {
        Ok(plan.into())
    }
}

/// cursor-data.mjs `cursorPlanNote`.
fn cursor_plan_note(account: Acc) -> &'static str {
    let plan = text(account.get("plan"));
    if !is_str(account.get("provider"), "cursor")
        || !["plus", "premium", "super", "unified_ultra"].contains(&plan)
    {
        return "";
    }
    let pool = array(account.get("windows")).iter().find(|w| {
        matches!(get(Some(w), "key"), Some(Value::String(k)) if k.starts_with("grok-shared-"))
            && !is_str(get(Some(w), "kind"), "spend")
            && !is_str(get(Some(w), "kind"), "balance")
    });
    let weekly =
        matches!(get(pool, "windowMinutes"), Some(Value::Number(n)) if n.as_f64() == Some(10080.0));
    match (weekly, plan == "plus") {
        (true, true) => "Weekly Grok usage is shared across Cursor, Grok and X.",
        (false, true) => "Grok usage is shared across Cursor, Grok and X.",
        (true, false) => {
            "Weekly Grok and Composer usage is shared across Cursor, Grok and X. Other models use separately purchased top-ups."
        }
        (false, false) => {
            "Grok and Composer usage is shared across Cursor, Grok and X. Other models use separately purchased top-ups."
        }
    }
}

/// view-model.mjs `isMaxPlan`.
fn is_max_plan(account: Acc) -> R<bool> {
    if !is_str(account.get("provider"), "claude") {
        return Ok(false);
    }
    match account.get("planClass") {
        None | Some(Value::Null) => {}
        Some(v) => return Ok(is_str(Some(v), "max")),
    }
    let plan: Vec<char> = str_field(account.get("plan"))?
        .unwrap_or("")
        .chars()
        .map(|c| if c == '_' || c == '-' { ' ' } else { c })
        .collect();
    let end_or_ws = |at: usize| at == plan.len() || js_whitespace(plan[at]);
    Ok((0..plan.len()).any(|i| {
        if !ci_at(&plan, i, "max") || !(i == 0 || js_whitespace(plan[i - 1])) {
            return false;
        }
        let j = i + 3;
        if end_or_ws(j) {
            return true;
        }
        let mut k = j;
        while k < plan.len() && js_whitespace(plan[k]) {
            k += 1;
        }
        let digits = if ci_at(&plan, k, "5x") {
            2
        } else if ci_at(&plan, k, "20x") {
            3
        } else {
            return false;
        };
        end_or_ws(k + digits)
    }))
}

fn is_pro_plan(account: Acc) -> R<bool> {
    match account.get("planClass") {
        None | Some(Value::Null) => {
            let plan = str_field(account.get("plan"))?
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase()
                .replace(['_', '-'], " ");
            Ok(matches!(plan.as_str(), "pro" | "claude pro"))
        }
        Some(class) => Ok(is_str(Some(class), "pro")),
    }
}

/// view-model.mjs `claudeSignInNeeded`.
fn claude_sign_in_needed(account: Acc) -> String {
    let list = array(account.get("signInNeeded"));
    let has = |p: &str| list.iter().any(|v| is_str(Some(v), p));
    [("mac", "Mac"), ("windows", "Windows")]
        .iter()
        .filter(|(p, _)| has(p))
        .map(|(_, w)| *w)
        .collect::<Vec<_>>()
        .join(" and ")
}

/// `text(email) || text(label) || fallback`.
/// view-model.mjs `accountName`: the name the owner gave the account is the heading and its email
/// the line under it. A label that only repeats the email or the provider's name is no name; then
/// the heading stays the email, else the label. `ownerEmail` (typed where the provider reports
/// none) shows only without a provider email. Returns (heading, email line).
pub(crate) fn account_name(account: Acc, fallback: &str) -> (String, String) {
    let email = match text(account.get("email")) {
        "" => text(account.get("ownerEmail")),
        email => email,
    };
    let label = text(account.get("label"));
    let same =
        |a: &str, b: &str| !a.is_empty() && !b.is_empty() && a.to_lowercase() == b.to_lowercase();
    let named = !label.is_empty()
        && !same(label, email)
        && !same(label, text(account.get("providerLabel")));
    let heading = if named {
        label
    } else if !email.is_empty() {
        email
    } else if !label.is_empty() {
        label
    } else {
        fallback
    };
    (
        heading.into(),
        if named { email.into() } else { String::new() },
    )
}

/// `account.sampledAt || account.fetchedAt`.
fn sampled_at(account: Acc<'_>) -> R<Option<&str>> {
    Ok(match str_field(account.get("sampledAt"))? {
        Some(s) if !s.is_empty() => Some(s),
        _ => str_field(account.get("fetchedAt"))?,
    })
}

fn normal(account: Acc) -> bool {
    is_str(account.get("status"), "ok") || is_str(account.get("status"), "cached")
}

/// A cell for a window the account's reading lacks. Its words follow the read, never the row's display status (a
/// Claude row says "Sign-in needed on Mac" over a good read): "Not reported" only on a Live or Cached read, where
/// the provider sent nothing for the window; after a failed, refused or unknown read the window cannot be proven,
/// so "Unavailable" (phone UI fix round 2, 2026-12-02).
fn missing_cell(account: Acc) -> MeterView {
    MeterView {
        na_text: missing_words(account, "Not reported").into(),
        ..windows::empty_cell()
    }
}

/// `reported` on a Live or Cached read, else "Unavailable".
fn missing_words(account: Acc, reported: &'static str) -> &'static str {
    if normal(account) {
        reported
    } else {
        "Unavailable"
    }
}

/// Each provider section's age-or-status word. A reading that is not normal says why (its status) and, when the
/// reading itself carries a sample time, how old it is: a ten-minute-old failure and a twelve-hour-old one never
/// look alike. `fetchedAt` is when we last tried, not when the provider read, so it is never an age here.
fn age_or_status(cx: &Ctx, account: Acc) -> R<String> {
    if normal(account) {
        return cx.relative(sampled_at(account)?);
    }
    Ok(joined(&[
        windows::status_word(account)?.into(),
        cx.relative(str_field(account.get("sampledAt"))?)?,
    ]))
}

/// R1b: an account part kept in the memo when `account` is an account of the held generation, else computed.
fn kept_account(
    cx: &Ctx,
    account: Acc,
    part: memo::AccountPart,
    compute: impl FnOnce() -> R<String>,
) -> R<String> {
    match cx
        .memo
        .as_ref()
        .and_then(|memo| Some((memo, memo.account(account)?)))
    {
        Some((memo, a)) => memo.text(memo::Key::Account(part, a), compute),
        None => compute(),
    }
}

/// The account's visible windows under its own provider (`visibleWindows(account.provider, account)`), kept in the
/// memo by position for an account of the held generation.
fn visible_of<'a>(cx: &Ctx, account: Acc<'a>) -> R<Vec<Win<'a>>> {
    let compute = || windows::visible(str_field(account.get("provider"))?, account);
    let Some((memo, a)) = cx
        .memo
        .as_ref()
        .and_then(|memo| Some((memo, memo.account(account)?)))
    else {
        return compute();
    };
    let specs = memo.windows(memo::Key::Visible(a), || {
        compute().map(|ws| ws.iter().map(Win::spec).collect())
    })?;
    match windows::from_specs(account, &specs) {
        Some(ws) => Ok(ws),
        None => compute(),
    }
}
fn meters_of<'a>(cx: &Ctx, account: Acc<'a>) -> R<Vec<Win<'a>>> {
    Ok(visible_of(cx, account)?
        .into_iter()
        .filter(windows::is_meter)
        .collect())
}
/// [`meters_of`] and the remaining visible windows (the amounts), from one `visible` pass.
fn meters_and_amounts<'a>(cx: &Ctx, account: Acc<'a>) -> R<(Vec<Win<'a>>, Vec<Win<'a>>)> {
    Ok(visible_of(cx, account)?
        .into_iter()
        .partition(windows::is_meter))
}

fn meter(cx: &Ctx, account: Acc, w: Option<&Win>, label: &str) -> R<MeterView> {
    windows::meter_view(
        cx,
        account,
        w,
        MeterOpts {
            label,
            ..MeterOpts::default()
        },
    )
}

// ---------------------------------------------------------------- sections

fn five_of<'a>(meters: &[Win<'a>]) -> Option<Win<'a>> {
    meters
        .iter()
        .find(|w| {
            !windows::is_fable(w) && !windows::is_weekly_scoped(w) && windows::period(w) == "5h"
        })
        .copied()
}

fn claude_section(
    cx: &Ctx,
    data: &Value,
    accounts: &[Acc],
    profiles: &Value,
    platform: &str,
) -> R<SectionView> {
    let mut any_max = false;
    for a in accounts {
        any_max |= is_max_plan(a)?;
    }
    let by_account: Vec<Vec<Win>> = accounts
        .iter()
        .map(|a| meters_of(cx, a))
        .collect::<R<_>>()?;
    let has_five = by_account.iter().any(|m| five_of(m).is_some());
    let has_weekly = by_account
        .iter()
        .any(|m| m.iter().any(|w| w.key() == Some("seven_day")));
    let reports_fable = by_account
        .iter()
        .any(|m| m.iter().any(|w| windows::is_fable(w)));
    let mut scoped: Vec<&str> = Vec::new();
    for meters in &by_account {
        for w in meters {
            if windows::is_weekly_scoped(w)
                && !windows::is_fable(w)
                && let Some(k) = w.key()
                && !scoped.contains(&k)
            {
                scoped.push(k);
            }
        }
    }
    let mut columns = Vec::new();
    if has_five {
        columns.push(ColumnView {
            key: "five".into(),
            label: "5-hour".into(),
            short_label: String::new(),
        });
    }
    if has_weekly {
        columns.push(ColumnView {
            key: "weekly".into(),
            label: "Weekly".into(),
            short_label: String::new(),
        });
    }
    for key in &scoped {
        let sample = by_account.iter().flatten().find(|w| w.key() == Some(key));
        let label = match sample {
            Some(w) => windows::scoped_model_label(w)?,
            None => "Usage".into(),
        };
        columns.push(ColumnView {
            key: (*key).into(),
            label,
            short_label: String::new(),
        });
    }
    if any_max || reports_fable {
        columns.push(ColumnView {
            key: "seven_day_fable".into(),
            label: "Fable".into(),
            short_label: String::new(),
        });
    }
    columns.truncate(6);
    let profiles = array(Some(profiles));
    let mut rows = Vec::new();
    for (account, meters) in accounts.iter().zip(&by_account) {
        let five = five_of(meters);
        let weekly = meters
            .iter()
            .find(|w| w.key() == Some("seven_day"))
            .copied();
        let fable = meters.iter().find(|w| windows::is_fable(w)).copied();
        let cap = get(account.get("capabilities"), "claudeProfileId");
        let mut launcher = None;
        for p in profiles {
            if p.is_null() {
                return Err(Decline("shape"));
            }
            if strict_eq(get(Some(p), "id"), cap) {
                launcher = Some(p);
                break;
            }
        }
        let mut cells = Vec::new();
        for col in &columns {
            cells.push(match col.key.as_str() {
                "five" => match &five {
                    Some(w) => meter(cx, account, Some(w), "5-hour")?,
                    None => missing_cell(account),
                },
                "weekly" => match &weekly {
                    Some(w) => meter(cx, account, Some(w), "Weekly")?,
                    None => missing_cell(account),
                },
                "seven_day_fable" => match &fable {
                    Some(w) => meter(cx, account, Some(w), "Fable")?,
                    None if is_pro_plan(account)? => MeterView {
                        key: format!("{}|seven_day_fable", text(account.get("id"))),
                        label: "Fable".into(),
                        full_label: "Fable".into(),
                        na_text: "Not on plan".into(),
                        ..MeterView::default()
                    },
                    None if is_max_plan(account)? => windows::meter_view(
                        cx,
                        account,
                        None,
                        MeterOpts {
                            label: "Fable",
                            na_text: missing_words(account, "Not reported yet"),
                        },
                    )?,
                    None => missing_cell(account),
                },
                key => match meters.iter().find(|w| w.key() == Some(key)) {
                    Some(w) => meter(cx, account, Some(w), &col.label)?,
                    None => missing_cell(account),
                },
            });
        }
        let sign_in = claude_sign_in_needed(account);
        let renewal = signins::line(cx, data, account.get("email"))?;
        let plan = text(account.get("plan"));
        let middle = if !normal(account) && !sign_in.is_empty() {
            String::new()
        } else {
            age_or_status(cx, account)?
        };
        let signed = if sign_in.is_empty() {
            String::new()
        } else {
            format!("Sign-in needed on {sign_in}")
        };
        let mac = get(launcher, "mac");
        let win = get(launcher, "windows");
        rows.push(RowView {
            id: text(account.get("id")).into(),
            provider: "claude".into(),
            profile: str_field(cap)?.unwrap_or("").into(),
            email: account_name(account, "Account identity unavailable").0,
            sub_email: account_name(account, "").1,
            plan: plan.into(),
            meta: joined(&[plan_label(plan, None)?, middle, signed.clone(), renewal]),
            status: if signed.is_empty() {
                windows::status_word(account)?.into()
            } else {
                signed
            },
            note: text(account.get("message")).into(),
            platform: text(account.get("platform")).into(),
            setup: false,
            can_mac: truthy(get(mac, "canOpen")),
            can_windows: is_true(get(win, "canOpen"))
                || (platform == "windows" && truthy(get(win, "launchUri"))),
            amounts_line: String::new(),
            amounts_runs: Vec::new(),
            amounts_words: Vec::new(),
            cells,
        });
    }
    let needs = signins::needs_count(data, None)?;
    let mut meta_runs = vec![
        run(rows.len().to_string(), true, ""),
        plain(format!(" {} · desktop profiles", plural(rows.len()))),
    ];
    if needs > 0 {
        meta_runs.push(plain(" · "));
        meta_runs.push(run(
            format!(
                "{needs} sign-in {} you",
                if needs == 1 {
                    "step needs"
                } else {
                    "steps need"
                }
            ),
            true,
            "warn",
        ));
    }
    Ok(SectionView {
        id: "claude".into(),
        kind: "claude".into(),
        label: "Claude".into(),
        long_label: "Claude".into(),
        meta: runs_text(&meta_runs),
        meta_words: words_of(&meta_runs),
        meta_runs,
        foot: no_foot(),
        empty: "No Claude accounts are reported yet.".into(),
        columns,
        rows,
    })
}

/// view-model.mjs `codexAmountsRuns`.
fn codex_amounts(cx: &Ctx, account: Acc) -> R<Vec<Run>> {
    let ws = windows::visible(Some("codex"), account)?;
    let credits = ws
        .iter()
        .find(|w| {
            w.key() == Some("credits_balance")
                || (is_str(w.get("kind"), "balance") && is_str(w.get("unit"), "credits"))
        })
        .copied();
    let banked: Vec<Win> = ws
        .iter()
        .filter(|w| {
            let k: Vec<char> = w.text("key").chars().collect();
            ci_at(&k, 0, "banked") && {
                let at = if k.get(6).is_some_and(|c| *c == '_' || *c == '-') {
                    7
                } else {
                    6
                };
                ci_at(&k, at, "resets") || ci_at(&k, 6, "resets")
            }
        })
        .copied()
        .collect();
    let total = if !banked.is_empty()
        && banked
            .iter()
            .all(|w| finite(w.get("remaining")).is_some_and(|r| r >= 0.0))
    {
        Some(
            banked
                .iter()
                .fold(0.0, |t, w| t + finite(w.get("remaining")).unwrap_or(0.0)),
        )
    } else {
        None
    };
    let mut parts: Vec<Vec<Run>> = Vec::new();
    if let Some(c) = &credits {
        if is_false(c.get("enabled")) {
            parts.push(vec![plain("Credits off")]);
        } else if let Some(r) = finite(c.get("remaining")) {
            if cx.quota_number(Some(r)).is_some() {
                parts.push(vec![
                    run(if r >= 10000.0 { compact(r)? } else { nf2(r)? }, true, ""),
                    plain(" credits"),
                ]);
            } else {
                parts.push(vec![plain("Credits unavailable")]);
            }
        }
    }
    if let Some(t) = total {
        if banked
            .iter()
            .all(|w| cx.quota_number(finite(w.get("remaining"))).is_some())
        {
            parts.push(vec![
                run(cx.quota_arithmetic_text(t)?, true, ""),
                plain(" banked"),
            ]);
        } else {
            parts.push(vec![plain("Banked resets unavailable")]);
        }
    }
    let mut notes: Vec<String> = Vec::new();
    for w in credits.iter().chain(banked.iter()) {
        let note = windows::cache_provenance(cx, account, w)?;
        if !note.is_empty() && !notes.contains(&note) {
            notes.push(note);
        }
    }
    for note in notes {
        parts.push(vec![plain(note)]);
    }
    let mut out = Vec::new();
    for (i, part) in parts.into_iter().enumerate() {
        if i > 0 {
            out.push(plain(" · "));
        }
        out.extend(part);
    }
    Ok(out)
}

fn codex_section(cx: &Ctx, accounts: &[Acc]) -> R<SectionView> {
    let mut has_five = false;
    for a in accounts {
        has_five |= windows::visible(Some("codex"), a)?
            .iter()
            .any(|w| w.key() == Some("five_hour"));
    }
    let mut columns = Vec::new();
    if has_five {
        columns.push(ColumnView {
            key: "five".into(),
            label: "5-hour".into(),
            short_label: String::new(),
        });
    }
    columns.push(ColumnView {
        key: "weekly".into(),
        label: "Weekly".into(),
        short_label: String::new(),
    });
    let mut rows = Vec::new();
    for account in accounts {
        let ws = windows::visible(Some("codex"), account)?;
        let five = ws.iter().find(|w| w.key() == Some("five_hour"));
        let weekly = ws.iter().find(|w| w.key() == Some("seven_day"));
        let mut cells = Vec::new();
        if has_five {
            // A five-hour window the reading has, even one without a usable percentage (a failed or refused read of
            // it), keeps its meter, which says Unavailable; only a window the reading lacks is an empty cell.
            cells.push(match five {
                Some(w) => meter(cx, account, Some(w), "5-hour")?,
                None => missing_cell(account),
            });
        }
        let mut weekly_cell = meter(cx, account, weekly, "Weekly")?;
        if weekly.is_none() {
            weekly_cell.key = format!("{}|seven_day", text(account.get("id")));
            weekly_cell.value = None;
            weekly_cell.na_text = missing_words(account, "Not reported").into();
            weekly_cell.source = windows::source_line(cx, account, windows::status_word(account)?)?;
        }
        cells.push(weekly_cell);
        let amounts = codex_amounts(cx, account)?;
        let plan = text(account.get("plan"));
        rows.push(RowView {
            id: text(account.get("id")).into(),
            provider: "codex".into(),
            profile: str_field(get(account.get("capabilities"), "codexProfile"))?
                .unwrap_or("")
                .into(),
            email: account_name(account, "Account identity unavailable").0,
            sub_email: account_name(account, "").1,
            plan: plan.into(),
            meta: joined(&[
                plan_label(plan, None)?,
                cx.host_label(account)?,
                age_or_status(cx, account)?,
            ]),
            status: windows::status_word(account)?.into(),
            note: text(account.get("message")).into(),
            platform: kept_account(cx, account, memo::AccountPart::Platform, || {
                cx.host_label(account)
            })?,
            setup: false,
            can_mac: false,
            can_windows: false,
            amounts_line: runs_text(&amounts),
            amounts_words: words_of(&amounts),
            amounts_runs: amounts,
            cells,
        });
    }
    let n = rows.len();
    let meta_runs = vec![
        run(n.to_string(), true, ""),
        plain(format!(" {}", plural(n))),
    ];
    Ok(SectionView {
        id: "codex".into(),
        kind: "accounts".into(),
        label: "Codex".into(),
        long_label: "Codex".into(),
        meta: format!("{n} {}", plural(n)),
        meta_words: words_of(&meta_runs),
        meta_runs,
        foot: no_foot(),
        empty: "No Codex accounts are reported yet.".into(),
        columns,
        rows,
    })
}

fn antigravity_section(
    cx: &Ctx,
    every: &[Value],
    accounts: &[Acc],
    inventory: &Value,
) -> R<SectionView> {
    let native = antigravity::native(cx, every, Some(inventory))?;
    // Home shows only T3's (Antigravity CLI) pools; the app's stay in Details
    // (antigravity-data.mjs `antigravityHomeWindows`).
    let meters: Vec<Vec<Win>> = accounts
        .iter()
        .map(|a| {
            Ok(meters_of(cx, a)?
                .into_iter()
                .filter(|w| windows::antigravity_service(w.key()) == "cli")
                .collect())
        })
        .collect::<R<_>>()?;
    // antigravity-data.mjs `antigravityColumns`
    let flat: Vec<&Win> = meters.iter().flatten().collect();
    for w in &flat {
        if w.key().is_none() {
            return Err(Decline("shape"));
        }
    }
    let canonical = flat
        .iter()
        .any(|w| w.key().is_some_and(windows::antigravity_canonical));
    let mut cols: Vec<(String, String)> = if canonical {
        windows::antigravity_columns()
            .map(|(k, l)| (k.to_string(), l.to_string()))
            .collect()
    } else {
        Vec::new()
    };
    // Extra T3 pools (such as Gemini 4 Argon), in the order the accounts report them.
    for w in &flat {
        let key = w.key().unwrap_or("");
        if !cols.iter().any(|(k, _)| k == key) {
            cols.push((key.into(), windows::antigravity_window_label(w)));
        }
    }
    let mut columns = Vec::new();
    for (key, label) in &cols {
        let short = match flat.iter().find(|w| w.key() == Some(key.as_str())) {
            Some(w) => windows::short_window_label(Some("antigravity"), w)?,
            None => {
                let stand_in = serde_json::json!({ "key": key, "label": label });
                let Value::Object(m) = &stand_in else {
                    return Err(Decline("shape"));
                };
                let w = windows::stand_in(m);
                windows::short_window_label(Some("antigravity"), &w)?
            }
        };
        columns.push(ColumnView {
            key: key.clone(),
            label: label.clone(),
            short_label: short,
        });
    }
    let mut rows = Vec::new();
    for (account, own) in accounts.iter().zip(&meters) {
        let id = text(account.get("id"));
        let bound = native.accounts.iter().rev().find(|b| b.id == id);
        let no_quota_plan = antigravity::no_quota(account);
        let explains_no_quota = no_quota_plan && normal(account);
        let no_quota = if explains_no_quota {
            "No Antigravity quota on this plan"
        } else {
            ""
        };
        let mut cells = Vec::new();
        for col in &columns {
            if no_quota_plan {
                let cell = if explains_no_quota {
                    windows::empty_cell()
                } else {
                    MeterView {
                        na_text: missing_words(account, "Not reported").into(),
                        ..MeterView::default()
                    }
                };
                cells.push(cell);
                continue;
            }
            let w = own.iter().find(|w| w.key() == Some(col.key.as_str()));
            let na = match w {
                Some(_) => "Unavailable",
                None => antigravity::missing_window(account, &col.key)?,
            };
            let mut cell = windows::meter_view(
                cx,
                account,
                w,
                MeterOpts {
                    label: &col.label,
                    na_text: na,
                },
            )?;
            if w.is_none() {
                cell.key = format!("{id}|{}", col.key);
            }
            cells.push(cell);
        }
        let plan = text(account.get("plan"));
        let profile = match bound.map(|b| b.profile.as_str()) {
            Some(p) if !p.is_empty() => p.to_string(),
            _ => str_field(get(account.get("capabilities"), "antigravityProfileId"))?
                .unwrap_or("")
                .into(),
        };
        let quota_runs = if no_quota.is_empty() {
            Vec::new()
        } else {
            vec![plain(no_quota)]
        };
        rows.push(RowView {
            id: id.into(),
            provider: "antigravity".into(),
            profile,
            email: account_name(account, "Account identity unavailable").0,
            sub_email: account_name(account, "").1,
            plan: plan.into(),
            meta: joined(&[
                plan.to_string(),
                cx.host_label(account)?,
                age_or_status(cx, account)?,
            ]),
            status: match bound {
                Some(b) if !b.status.is_empty() => b.status.clone(),
                _ => windows::status_word(account)?.into(),
            },
            note: match bound {
                Some(b) if !b.note.is_empty() => b.note.clone(),
                _ => text(account.get("message")).into(),
            },
            platform: kept_account(cx, account, memo::AccountPart::Platform, || {
                cx.host_label(account)
            })?,
            setup: false,
            can_mac: false,
            can_windows: false,
            amounts_line: no_quota.into(),
            amounts_words: words_of(&quota_runs),
            amounts_runs: quota_runs,
            cells,
        });
    }
    let n = rows.len();
    let meta_runs = vec![
        plain("Google Antigravity CLI · "),
        run(n.to_string(), true, ""),
        plain(format!(" {}", plural(n))),
    ];
    Ok(SectionView {
        id: "antigravity".into(),
        kind: "accounts".into(),
        label: "Antigravity".into(),
        long_label: "Google Antigravity CLI".into(),
        meta: format!("Google Antigravity CLI · {n} {}", plural(n)),
        meta_words: words_of(&meta_runs),
        meta_runs,
        foot: no_foot(),
        empty: "No Antigravity accounts are reported yet.".into(),
        columns,
        rows,
    })
}

// ---------------------------------------------------------------- cards

/// `text(plan).replace(new RegExp('^' + escaped(label) + '\\s*', 'i'), '')` for the ASCII registry labels.
fn without_label<'p>(plan: &'p str, label: &str) -> &'p str {
    let c: Vec<char> = plan.chars().collect();
    if !ci_at(&c, 0, label) {
        return plan;
    }
    let n = label.chars().count();
    let skip = c[n..].iter().take_while(|ch| js_whitespace(**ch)).count();
    let bytes: usize = c[..n + skip].iter().map(|ch| ch.len_utf8()).sum();
    &plan[bytes..]
}

fn provider_cards(cx: &Ctx, accounts: &[Acc], hidden: &[&str]) -> R<Vec<CardView>> {
    let card_rows: Vec<&aac_providers::Provider> = aac_providers::card_providers().collect();
    let order = |p: &str| card_rows.iter().position(|c| c.id.as_str() == p);
    let mut list: Vec<(usize, Acc)> = accounts
        .iter()
        .filter_map(|a| {
            let p = text(a.get("provider"));
            order(p).filter(|_| !hidden.contains(&p)).map(|i| (i, *a))
        })
        .collect();
    let mut failed = None;
    list.sort_by(|(ia, a), (ib, b)| {
        ia.cmp(ib).then_with(
            || match cx.fmt.compare(text(a.get("id")), text(b.get("id"))) {
                Ok(o) => o,
                Err(d) => {
                    failed = Some(d);
                    std::cmp::Ordering::Equal
                }
            },
        )
    });
    if let Some(d) = failed {
        return Err(d);
    }
    let mut cards = Vec::new();
    for (index, account) in list {
        let provider = card_rows[index].id.as_str();
        let label = registry()
            .find(|(p, _)| p.id.as_str() == provider)
            .map_or("", |(p, _)| p.label);
        let (all_meters, amount_windows) = meters_and_amounts(cx, account)?;
        let meters = all_meters
            .iter()
            .take(3)
            .map(|w| windows::meter_view(cx, account, Some(w), MeterOpts::default()))
            .collect::<R<Vec<_>>>()?;
        let mut plan_expiry = None;
        for w in &all_meters {
            if truthy(w.get("planExpiry")) && valid_date(w.get("expiresAt"))?.is_some() {
                plan_expiry = Some(*w);
                break;
            }
        }
        let mut packs: Vec<Win> = Vec::new();
        for w in &amount_windows {
            if ci_contains(w.text("label"), "pack")
                && valid_date(w.get("expiresAt"))?.is_some()
                && !windows::rolled_up_packs(account, w)
            {
                packs.push(*w);
            }
        }
        let same_expiry = packs.len() > 1
            && packs
                .iter()
                .all(|w| strict_eq(w.get("expiresAt"), packs[0].get("expiresAt")));
        let sampled = sampled_at(account)?;
        let sampled_ms = sampled.map(parse_date).transpose()?.flatten();
        let stale = sampled_ms.is_some_and(|t| cx.fmt.now - t > STALE_MS);
        let status = windows::status_word(account)?;
        let plan = kept_account(cx, account, memo::AccountPart::Plan, || {
            plan_label(
                without_label(text(account.get("plan")), label),
                Some(provider),
            )
        })?;
        let source = joined(&[
            if is_str(account.get("status"), "cached") {
                format!("Cached · sampled {}", cx.relative(sampled)?)
            } else {
                status.into()
            },
            text(account.get("source")).into(),
        ]);
        let plan_note = kept_account(cx, account, memo::AccountPart::PlanNote, || {
            Ok(joined(&[
                cursor_plan_note(account).into(),
                match plan_expiry {
                    Some(w) => windows::exact(cx, w.get("expiresAt"), "Plan subscription ends ")?,
                    None => String::new(),
                },
            ]))
        })?;
        let packs_note = if same_expiry {
            windows::expiry_text(
                cx,
                packs[0].get("expiresAt"),
                &format!("All {} packs expire ", packs.len()),
            )?
        } else {
            String::new()
        };
        let message = text(account.get("message"));
        let mut amounts = Vec::new();
        for w in &amount_windows {
            let in_packs = packs.iter().any(|p| p.idx == w.idx);
            amounts.push(windows::amount_view(
                cx,
                account,
                w,
                same_expiry && in_packs,
            )?);
        }
        cards.push(CardView {
            id: text(account.get("id")).into(),
            provider: provider.into(),
            account_id: text(account.get("id")).into(),
            label: label.into(),
            identity: account_name(account, "Identity unavailable").0,
            identity_sub: account_name(account, "").1,
            plan,
            status: status.into(),
            source,
            flag: if !normal(account) {
                status.into()
            } else if stale {
                "Stale".into()
            } else {
                String::new()
            },
            sampled: match sampled_ms {
                Some(t) => format!("sampled {}", cx.relative_ms(t)),
                None => "never sampled".into(),
            },
            platform: kept_account(cx, account, memo::AccountPart::Platform, || {
                cx.host_label(account)
            })?,
            plan_note,
            packs_note,
            note: if !message.is_empty() {
                message.into()
            } else if meters.is_empty() {
                "Usage unavailable".into()
            } else {
                String::new()
            },
            meters,
            amounts,
        });
    }
    Ok(cards)
}

// ---------------------------------------------------------------- chrome

fn interval_label(seconds: u32) -> String {
    if seconds < 60 {
        format!("{seconds} s")
    } else if seconds.is_multiple_of(60) {
        format!("{} min", seconds / 60)
    } else {
        format!("{} min {} s", seconds / 60, seconds % 60)
    }
}

fn chrome(cx: &Ctx, data: &Value, every: &[Value], ctx: &HomeContext) -> R<ChromeView> {
    let cached = every
        .iter()
        .any(|a| is_str(get(Some(a), "status"), "cached"));
    let updated = match &cx.updated_at {
        Some(at) => parse_date(at)?,
        None => valid_date(data.get("updatedAt"))?,
    };
    let base = ChromeView {
        refreshing: false,
        username: ctx.username.clone(),
        host: ctx.host.clone(),
        ..ChromeView::default()
    };
    let Some(updated) = updated else {
        return Ok(ChromeView {
            status_lead: "Account data unavailable".into(),
            ..base
        });
    };
    let more = if cached { "cached readings" } else { "live" };
    Ok(ChromeView {
        status_lead: "Updated".into(),
        status_strong: cx.relative_ms(updated),
        status_more: more.into(),
        status_tip: format!(
            "Last refresh {} · {more} · every {}",
            cx.fmt.date_time(updated)?,
            interval_label(ctx.interval_seconds)
        ),
        ..base
    })
}

/// The frame header's line over Home and Accounts (`view-model.mjs chromeView`): the words the served Home view's
/// `chrome` carries, plus the one state a held generation never has, "Refreshing". Built from the page's own clock and
/// interval, so the page draws it without a second composer.
///
/// It reads no formatter facts: the three fields the frame draws are an age word ("just now", "2m ago"), `live` or
/// `cached readings`, and a count — none of them the zone or locale words `chrome`'s tooltip writes, which the frame
/// never shows (the JS line's `statusTip` had no reader). So unlike the served view's `chrome` it cannot decline.
pub fn chrome_view(
    now: i64,
    username: &str,
    host: &str,
    data: &Value,
    refreshing: bool,
) -> ChromeView {
    let accounts = data.get("accounts").and_then(Value::as_array);
    let base = ChromeView {
        username: username.into(),
        host: host.into(),
        ..ChromeView::default()
    };
    if refreshing {
        return ChromeView {
            status_lead: "Refreshing".into(),
            status_strong: accounts
                .map(|accounts| format!("{} accounts", accounts.len()))
                .unwrap_or_default(),
            status_more: String::new(),
            status_tip: "Asking every provider for fresh readings".into(),
            refreshing: true,
            ..base
        };
    }
    let Some(updated) = valid_date(data.get("updatedAt")).ok().flatten() else {
        return ChromeView {
            status_lead: "Account data unavailable".into(),
            ..base
        };
    };
    let delta = now - updated;
    let strong = if delta < 10_000 {
        "just now".to_string()
    } else {
        format!("{} ago", duration(delta))
    };
    let cached = accounts.is_some_and(|accounts| {
        accounts
            .iter()
            .any(|a| is_str(get(Some(a), "status"), "cached"))
    });
    let more = if cached { "cached readings" } else { "live" };
    ChromeView {
        status_lead: "Updated".into(),
        status_strong: strong,
        status_more: more.into(),
        // The frame shows no tooltip on this line (the JS `statusTip` had no reader), and the time word in it would
        // need the page's zone facts for nothing: empty rather than a sentence without its instant.
        status_tip: String::new(),
        ..base
    }
}

#[cfg(test)]
mod page_words_tests {
    use super::*;
    use std::sync::Arc;

    /// The page's path to the words: `Fmt::fed` takes the browser's zone and the clock as injected
    /// facts, so this runs off the browser and without `aac-status` (`--no-default-features`).
    #[test]
    fn fed_words_read_the_injected_clock_and_zone() {
        let zone = Zone::proven(0, aac_num::ecma::MAX_TIME, &[[0, 0]])
            .expect("a UTC zone over the whole time domain");
        let at = 1_767_225_600_000; // 2026-01-01T00:00:00Z
        let fmt = Fmt::fed(Arc::new(Ranks::new()), STYLES[0], zone, at);
        assert_eq!(
            fmt.clock(at).expect("a clock word for a proven instant"),
            "12:00 AM"
        );
        assert_eq!(
            fmt.date_time(at).expect("a day word for a proven instant"),
            "Jan 1, 12:00 AM"
        );
        assert!(fmt.valid(), "no clock word went missing");
    }

    fn dashboard(updated: &str, status: &str) -> Value {
        serde_json::json!({
            "schemaVersion": 1,
            "updatedAt": updated,
            "accounts": [{ "id": "claude:a", "provider": "claude", "status": status }],
        })
    }

    #[test]
    fn the_header_line_is_the_served_views_words() {
        let at = 1_767_225_600_000;
        let updated = "2026-01-01T00:00:00.000Z";
        let live = chrome_view(
            at + 3_000,
            "labadmin",
            "fixture",
            &dashboard(updated, "ok"),
            false,
        );
        assert_eq!(live.status_lead, "Updated");
        assert_eq!(live.status_strong, "just now");
        assert_eq!(live.status_more, "live");
        assert_eq!(
            live.status_tip, "",
            "the frame shows no tooltip on this line"
        );
        assert_eq!(live.username, "labadmin");
        assert_eq!(live.host, "fixture");

        let cached = chrome_view(at + 125_000, "", "", &dashboard(updated, "cached"), false);
        assert_eq!(cached.status_strong, "2m ago");
        assert_eq!(cached.status_more, "cached readings");
        assert!(!cached.refreshing);

        let missing = chrome_view(at, "", "", &serde_json::json!({}), false);
        assert_eq!(missing.status_lead, "Account data unavailable");
        assert_eq!(missing.status_strong, "");
    }

    #[test]
    fn a_refreshing_line_counts_only_a_real_accounts_answer() {
        let at = 1_767_225_600_000;
        for (data, count) in [
            (Value::Null, ""),
            (serde_json::json!({}), ""),
            (serde_json::json!({ "accounts": null }), ""),
            (serde_json::json!({ "accounts": [] }), "0 accounts"),
            (
                serde_json::json!({ "accounts": [{ "id": "a", "hidden": true }] }),
                "1 accounts",
            ),
        ] {
            let line = chrome_view(at, "", "", &data, true);
            assert!(line.refreshing);
            assert_eq!(line.status_lead, "Refreshing");
            assert_eq!(line.status_strong, count, "{data}");
            assert_eq!(line.status_more, "");
            assert_eq!(line.status_tip, "Asking every provider for fresh readings");
        }
    }
}
