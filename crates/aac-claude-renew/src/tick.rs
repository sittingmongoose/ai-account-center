//! One renewal run: read every computer's sign-ins, check earlier renewals held, renew what is
//! due, keep each account's claude.ai browser session alive, and publish.

use crate::browser::{Authorize, Browser, SignInByMail, Waits};
use crate::config::{Config, Host, Os};
use crate::hostcmd::{self, Scan};
use crate::localread::{LocalRead, Native};
use crate::plan::{self, Due, Reading, SignIn, Verification};
use crate::remote::Remote;
use crate::state::State;
use crate::step3::Step3;
use crate::{HOUR_MS, scrub};
use std::time::Duration;

/// What a run needs from its surroundings.
pub struct Deps<'a> {
    /// Runs scripts on the computers.
    pub remote: &'a dyn Remote,
    /// The clock (ms).
    pub now: &'a dyn Fn() -> i64,
    /// A log line (already free of secrets; it is scrubbed again).
    pub log: &'a dyn Fn(&str),
    /// Browser waits (tests shorten them).
    pub waits: Waits,
    /// This computer's files, when its sign-ins may be read without the CLI
    /// ([`crate::localread`]); `None` reads every computer with the CLI.
    pub local: Option<&'a LocalRead>,
}

impl Deps<'_> {
    fn say(&self, line: &str) {
        (self.log)(&scrub(line));
    }
}

/// How long a computer's scan may take.
const SCAN_SECS: u64 = 240;
/// How long the login prompt may take to print its link.
const LINK_SECS: u64 = 90;
/// How long the login may take after the code went in.
const FINISH_SECS: u64 = 150;
/// How often a browser session's end is read.
const SESSION_CHECK_MS: i64 = 6 * HOUR_MS;

/// Reads one computer: this Linux computer from its files when they settle every profile
/// ([`crate::localread`]), otherwise with `claude auth status --json` per profile.
pub fn scan_host(cfg: &Config, deps: &Deps, host: &Host) -> Result<Scan, String> {
    if host.ssh.is_none()
        && host.os == Os::Linux
        && let Some(local) = deps.local
    {
        match local.scan(host, &cfg.ignore_profiles, (deps.now)()) {
            Native::Scan(scan) => return Ok(scan),
            Native::NoClaude => return Err("claude_not_found".into()),
            Native::Cli(why) => deps.say(&format!(
                "{}: reading its sign-ins with the CLI ({why})",
                host.name
            )),
        }
    }
    let script = hostcmd::scan(host, &cfg.ignore_profiles);
    let out = deps
        .remote
        .run(host, &script, b"", Duration::from_secs(SCAN_SECS))
        .map_err(|e| e.word().to_owned())?;
    if out.stdout.contains("AACNOCLAUDE") {
        return Err("claude_not_found".into());
    }
    if out.code != Some(0) && !out.stdout.contains("AACROW") {
        return Err(format!("exit_{}", out.code.unwrap_or(-1)));
    }
    Ok(hostcmd::parse_scan(&host.name, &out.stdout))
}

fn remember(st: &mut State, reading: &Reading, now: i64) {
    let p = st.profiles.entry(reading.key()).or_default();
    p.email.clone_from(&reading.email);
    p.state = Some(reading.state.word().into());
    p.dir = Some(reading.dir.clone());
    p.default = reading.default;
    p.ends_at = reading.ends_at;
    p.read_at = Some(now);
}

/// Reads every computer; returns each reachable one's scan.
pub fn scan_all(cfg: &Config, st: &mut State, deps: &Deps) -> Vec<(Host, Scan)> {
    let mut out = vec![];
    for host in &cfg.hosts {
        let now = (deps.now)();
        match scan_host(cfg, deps, host) {
            Ok(scan) => {
                for r in &scan.readings {
                    remember(st, r, now);
                }
                let h = st.hosts.entry(host.name.clone()).or_default();
                h.read_at = Some(now);
                h.error = None;
                out.push((host.clone(), scan));
            }
            Err(word) => {
                deps.say(&format!(
                    "{}: could not read its sign-ins ({word})",
                    host.name
                ));
                st.hosts.entry(host.name.clone()).or_default().error = Some(word);
            }
        }
    }
    out
}

/// Renews one sign-in through the CLI's own login and the account's plain Chrome profile.
/// Returns `renewed`, `signed_out`, `waiting_for_you` or a failure word; on `renewed` the state
/// is updated with the new end.
pub fn renew_one(
    cfg: &Config,
    st: &mut State,
    deps: &Deps,
    host: &Host,
    claude: &str,
    reading: &Reading,
    reason: Due,
) -> String {
    let Some(email) = reading.email.clone() else {
        return "no_email".into();
    };
    let Some(browser_host) = cfg.host(&cfg.browser_host) else {
        return "no_browser_host".into();
    };
    let Some(script) = hostcmd::login(host, claude, &reading.dir, reading.default) else {
        return "unsafe_profile".into();
    };
    let mut session = match deps.remote.start(host, &script, false) {
        Ok(s) => s,
        Err(e) => return format!("login_{}", e.word()),
    };
    let mut url = None;
    let start = std::time::Instant::now();
    while url.is_none() && start.elapsed() < Duration::from_secs(LINK_SECS) {
        if !session.read(Duration::from_millis(500)) {
            break;
        }
        url = hostcmd::login_url(&session.text());
    }
    let Some(link) = url else {
        return "no_login_link".into();
    };
    let mut browser = Browser::new(
        deps.remote,
        browser_host,
        &cfg.profiles_dir,
        &cfg.agent_desktop,
    );
    browser.waits = deps.waits;
    // `authorize` takes the dashboard clock in milliseconds and converts for Mail.app (R20-4).
    let outcome = browser.authorize(&email, &link, deps.now);
    drop(link);
    match outcome {
        Authorize::Code(code) => {
            let sent = session.write_line(&code).is_ok();
            drop(code);
            if !sent {
                return "code_not_sent".into();
            }
            session.close_input();
            let rc = session.wait(Duration::from_secs(FINISH_SECS));
            if !hostcmd::login_succeeded(&session.text(), rc) {
                return "login_failed".into();
            }
        }
        Authorize::SignedOut => return "signed_out".into(),
        Authorize::Check => return "waiting_for_you".into(),
        Authorize::WrongAccount(who) => {
            let now = (deps.now)();
            st.need_person(
                &email,
                "wrong_account",
                &format!(
                    "The Chrome profile kept for {email} on the Mac is signed in as {}. Sign it in to claude.ai as {email}.",
                    who.as_deref().unwrap_or("another account")
                ),
                now,
            );
            return "wrong_account".into();
        }
        Authorize::Failed(word) => return format!("browser_{word}"),
    }
    drop(session);
    // Proof by reading back: the saved end must have moved later, on the same account.
    let after = match scan_host(cfg, deps, host) {
        Ok(scan) => scan
            .readings
            .into_iter()
            .find(|r| r.profile == reading.profile),
        Err(_) => None,
    };
    let Some(after) = after else {
        return "profile_missing_after".into();
    };
    if after.email.is_some() && after.email != reading.email {
        return "wrong_account_saved".into();
    }
    let moved = after.state == SignIn::Ok
        && after.ends_at.unwrap_or(0) > reading.ends_at.unwrap_or(0) + 60_000;
    if !moved {
        return "end_not_moved".into();
    }
    let now = (deps.now)();
    remember(st, &after, now);
    let saved = st.profiles.entry(reading.key()).or_default();
    plan::note_renewed(
        saved,
        now,
        reading.ends_at,
        after.ends_at.unwrap_or(0),
        Config::ms(cfg.verify_after_hours),
        reason,
    );
    st.clear_need(&email);
    st.event(now, "renewed", Some(&reading.key()), Some(&email), None);
    deps.say(&format!(
        "{}: renewed; the sign-in now ends {}",
        reading.key(),
        after.ends_at.map(hostcmd::iso).unwrap_or_default()
    ));
    "renewed".into()
}

/// What one run did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// `host/profile` and its result word, for each attempted sign-in.
    pub outcomes: Vec<(String, String)>,
}

/// One full run. `only` limits it to one `host/profile`; `force` renews that one even when it is
/// not due; `dry_run` plans without renewing.
pub fn tick(
    cfg: &Config,
    st: &mut State,
    deps: &Deps,
    only: Option<(&str, &str)>,
    force: bool,
    dry_run: bool,
) -> Report {
    // Each account's profile keys before this run's readings overwrite the saved owners: a
    // profile that reads back with no account (its status printed nothing) still belongs to
    // its account for the stale-warning check (R24 M1).
    let mut before: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for (key, saved) in &st.profiles {
        if let Some(email) = &saved.email {
            before.entry(email.clone()).or_default().push(key.clone());
        }
    }
    let scans = scan_all(cfg, st, deps);
    let now = (deps.now)();
    clear_stale_renewal_warnings(cfg, st, deps, &scans, &before, now);
    let renewed_here = renewal_set(cfg, &scans);
    // Later readings of earlier renewals.
    for (_, scan) in &scans {
        for r in &scan.readings {
            let saved = st.profiles.entry(r.key()).or_default();
            if plan::verify(saved, r, now) == Verification::Reverted {
                let key = r.key();
                st.event(now, "reverted", Some(&key), r.email.as_deref(), None);
                if renewed_here.as_ref().is_none_or(|keys| keys.contains(&key)) {
                    deps.say(&format!(
                        "{key}: the renewed sign-in went back; renewing again"
                    ));
                }
            }
        }
    }
    let skip: std::collections::HashSet<&str> = cfg.skip.iter().map(String::as_str).collect();
    let within = Config::ms(cfg.renew_within_hours);
    if let Some(keys) = &renewed_here {
        deps.say(&match &cfg.step3 {
            // A name the settings do not know renews nothing: say so, never pause silently.
            Step3::RenewOnly(host) if cfg.host(host).is_none() => format!(
                "step 3: the logins switch names {host}, which is not a computer in these settings; no sign-in is renewed until it is fixed or restored"
            ),
            Step3::RenewOnly(host) => format!(
                "step 3: renewing only {host}'s sign-ins, one per account ({} kept)",
                keys.len()
            ),
            _ => "step 3: the logins switch cannot be read; no sign-in is renewed".to_owned(),
        });
    }
    let mut cut: Vec<(String, String)> = vec![];
    let mut due: Vec<(Host, String, Reading, Due)> = vec![];
    for (host, scan) in &scans {
        let Some(claude) = scan.claude.clone() else {
            continue;
        };
        for r in &scan.readings {
            if let Some((h, p)) = only
                && (h != host.name || p != r.profile)
            {
                continue;
            }
            if let Some(keys) = &renewed_here
                && !keys.contains(&r.key())
            {
                // Step 3: this computer runs on a static token (or the switch is unreadable);
                // a forced request says so instead of making a full sign-in there again.
                if only.is_some() {
                    cut.push((r.key(), "not_renewed_step3".into()));
                }
                continue;
            }
            let saved = st.profiles.get(&r.key()).cloned().unwrap_or_default();
            let reason = if force && only.is_some() && r.email.is_some() {
                Some(Due::Requested)
            } else {
                plan::due(r, &saved, within, now)
            };
            let Some(reason) = reason else {
                continue;
            };
            if reason != Due::Requested
                && (skip.contains(r.key().as_str()) || !plan::may_try(&saved, now))
            {
                continue;
            }
            due.push((host.clone(), claude.clone(), r.clone(), reason));
        }
    }
    due.sort_by(|a, b| (a.2.email.as_deref(), &a.0.name).cmp(&(b.2.email.as_deref(), &b.0.name)));
    let mut report = Report { outcomes: cut };
    if !due.is_empty() {
        deps.say(&format!(
            "renewing {} sign-in(s): {}",
            due.len(),
            due.iter()
                .map(|d| format!("{} ({})", d.2.key(), d.3.word()))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if dry_run {
        report
            .outcomes
            .extend(due.iter().map(|d| (d.2.key(), "planned".to_owned())));
        return report;
    }
    let mut blocked: std::collections::HashSet<String> = std::collections::HashSet::new();
    let backoff = Config::ms(cfg.captcha_backoff_hours);
    for (host, claude, reading, reason) in due {
        let key = reading.key();
        let email = reading.email.clone().unwrap_or_default();
        if blocked.contains(&email) {
            let saved = st.profiles.entry(key.clone()).or_default();
            plan::note_captcha_wait(saved, (deps.now)(), backoff, reading.ends_at);
            report.outcomes.push((key, "waiting_for_you".into()));
            continue;
        }
        deps.say(&format!("{key}: renewing ({})", reason.word()));
        let mut result = renew_one(cfg, st, deps, &host, &claude, &reading, reason);
        if result == "signed_out" {
            result = match sign_in_profile(cfg, st, deps, &email) {
                SignInByMail::SignedIn => {
                    renew_one(cfg, st, deps, &host, &claude, &reading, reason)
                }
                SignInByMail::Check => "waiting_for_you".into(),
                SignInByMail::Failed(word) => format!("signin_{word}"),
            };
        }
        let now = (deps.now)();
        match result.as_str() {
            "renewed" => {}
            "waiting_for_you" => {
                blocked.insert(email.clone());
                st.need_person(
                    &email,
                    "captcha",
                    &format!("Solve the check in the Chrome window for {email} on the Mac; renewal carries on by itself after."),
                    now,
                );
                let saved = st.profiles.entry(key.clone()).or_default();
                plan::note_captcha_wait(saved, now, backoff, reading.ends_at);
            }
            word => {
                let saved = st.profiles.entry(key.clone()).or_default();
                plan::note_failure(saved, now, word);
                let failures = saved.failures;
                st.event(now, "renew_failed", Some(&key), Some(&email), Some(word));
                deps.say(&format!("{key}: renewal failed ({word})"));
                if failures >= 3 && reading.ends_at.unwrap_or(0) - now < 24 * HOUR_MS {
                    st.need_person(
                        &email,
                        "renewal_failing",
                        &hand_sign_in(cfg, &key, &email, word),
                        now,
                    );
                }
            }
        }
        report.outcomes.push((key, result));
    }
    if only.is_none() {
        keep_sessions(cfg, st, deps, &blocked);
    }
    st.last_tick_at = Some((deps.now)());
    report
}

/// A hand sign-in can make an account healthy again without the robot renewing anything, so
/// the warning an earlier failing run left would otherwise stay until the next due renewal
/// weeks later. When every known profile of the account was read this run and read ok with
/// its end outside the renewal window, that warning is stale. "Known" counts the owners from
/// before the scan (`before`) as well as after it: a reading with no account (its status
/// printed nothing) overwrites the saved owner, and the profile must not drop out of the
/// account's set that way (R24 M1).
fn clear_stale_renewal_warnings(
    cfg: &Config,
    st: &mut State,
    deps: &Deps,
    scans: &[(Host, Scan)],
    before: &std::collections::BTreeMap<String, Vec<String>>,
    now: i64,
) {
    let within = Config::ms(cfg.renew_within_hours);
    let mut read: std::collections::BTreeMap<String, Vec<&Reading>> =
        std::collections::BTreeMap::new();
    for (_, scan) in scans {
        for r in &scan.readings {
            if let Some(email) = &r.email {
                read.entry(email.clone()).or_default().push(r);
            }
        }
    }
    let mut clear = vec![];
    for (email, acc) in &st.accounts {
        if acc.needs.as_deref() != Some("renewal_failing") {
            continue;
        }
        let Some(readings) = read.get(email) else {
            continue;
        };
        let seen: std::collections::HashSet<String> = readings.iter().map(|r| r.key()).collect();
        let mut known: std::collections::HashSet<&str> = st
            .profiles
            .iter()
            .filter(|(_, p)| p.email.as_deref() == Some(email.as_str()))
            .map(|(key, _)| key.as_str())
            .collect();
        if let Some(keys) = before.get(email) {
            known.extend(keys.iter().map(String::as_str));
        }
        let known: Vec<&str> = known.into_iter().collect();
        let every_read = !known.is_empty() && known.iter().all(|key| seen.contains(*key));
        let healthy = readings
            .iter()
            .all(|r| r.state == SignIn::Ok && r.ends_at.is_some_and(|end| end - now >= within));
        if every_read && healthy {
            clear.push(email.clone());
        }
    }
    for email in clear {
        st.clear_need(&email);
        deps.say(&format!(
            "{email}: every sign-in reads healthy again; the renewal warning is cleared"
        ));
    }
}

/// What to do by hand when a sign-in keeps failing: sign in on the browser computer's own
/// Chrome profile for this account. The renewal's command-line binary is not installed on a
/// served install (only the dashboard is), so its name is never the hand path.
fn hand_sign_in(cfg: &Config, key: &str, email: &str, word: &str) -> String {
    format!(
        "Renewing {key} keeps failing ({word}). Sign in to claude.ai as {email} by hand in its Chrome profile on {browser} (`open -na 'Google Chrome' --args --user-data-dir=\"{profiles}/{email}\"` there).",
        browser = cfg.browser_host,
        profiles = cfg.profiles_dir,
    )
}

/// Step 3: the `host/profile` keys of these scans that may be renewed (`None`: every one).
fn renewal_set(cfg: &Config, scans: &[(Host, Scan)]) -> Option<std::collections::HashSet<String>> {
    crate::step3::renewed(
        &cfg.step3,
        scans.iter().flat_map(|(_, scan)| {
            scan.readings
                .iter()
                .map(|r| (r.host.as_str(), r.profile.as_str(), r.email.as_deref()))
        }),
    )
}

/// Signs an account's plain profile in to claude.ai by mail.
pub fn sign_in_profile(cfg: &Config, st: &mut State, deps: &Deps, email: &str) -> SignInByMail {
    let Some(browser_host) = cfg.host(&cfg.browser_host) else {
        return SignInByMail::Failed("no_browser_host");
    };
    let now = (deps.now)();
    let acc = st.accounts.entry(email.to_owned()).or_default();
    // One link per account per 50 minutes: a person may still be finishing the last one.
    if acc.link_requested_at.is_some_and(|t| now - t < 50 * 60_000) {
        return SignInByMail::Failed("link_recently_requested");
    }
    acc.link_requested_at = Some(now);
    deps.say("its Chrome profile is signed out of claude.ai; asking for a sign-in link");
    let mut browser = Browser::new(
        deps.remote,
        browser_host,
        &cfg.profiles_dir,
        &cfg.agent_desktop,
    );
    browser.waits = deps.waits;
    let clock = deps.now;
    let result = browser.sign_in_by_mail(email, || clock() / 1000);
    let now = (deps.now)();
    match &result {
        SignInByMail::SignedIn => {
            st.clear_need(email);
            st.event(now, "browser_signed_in", None, Some(email), None);
            deps.say("Chrome profile signed in to claude.ai again");
        }
        SignInByMail::Check => {}
        SignInByMail::Failed(word) => {
            st.need_person(
                email,
                "browser_signin_failed",
                &format!(
                    "Sign in to claude.ai as {email} in its Chrome profile on the Mac ({word})."
                ),
                now,
            );
        }
    }
    result
}

/// Reads each account's browser session end every 6 hours and opens claude.ai once a day so the
/// session keeps sliding.
pub fn keep_sessions(
    cfg: &Config,
    st: &mut State,
    deps: &Deps,
    skip: &std::collections::HashSet<String>,
) {
    let Some(browser_host) = cfg.host(&cfg.browser_host) else {
        return;
    };
    let mut browser = Browser::new(
        deps.remote,
        browser_host,
        &cfg.profiles_dir,
        &cfg.agent_desktop,
    );
    browser.waits = deps.waits;
    let emails: std::collections::BTreeSet<String> = st
        .profiles
        .values()
        .filter_map(|p| p.email.clone())
        .collect();
    for email in emails {
        if skip.contains(&email) {
            continue;
        }
        let now = (deps.now)();
        let acc = st.accounts.entry(email.clone()).or_default();
        let visit_due = acc
            .visited_at
            .is_none_or(|t| now - t >= Config::ms(cfg.visit_every_hours));
        let check_due = acc
            .session_checked_at
            .is_none_or(|t| now - t >= SESSION_CHECK_MS);
        if !visit_due && !check_due {
            continue;
        }
        if visit_due {
            let (before, after) = browser.visit(&email);
            let acc = st.accounts.entry(email.clone()).or_default();
            acc.session_ends_at = after;
            acc.session_checked_at = Some(now);
            if before.is_some() {
                acc.visited_at = Some(now);
                acc.visit_extends = Some(after.unwrap_or(0) > before.unwrap_or(0));
            }
        } else {
            let end = browser.session_end(&email);
            let acc = st.accounts.entry(email.clone()).or_default();
            acc.session_ends_at = end;
            acc.session_checked_at = Some(now);
        }
        // A hand sign-in shows up here first: a session ending in the future means the
        // profile is signed in again, so the browser warning an earlier failed mail
        // sign-in left is stale.
        let stale = {
            let acc = st.accounts.entry(email.clone()).or_default();
            acc.needs.as_deref() == Some("browser_signin_failed")
                && acc.session_ends_at.is_some_and(|end| end > now)
        };
        if stale {
            st.clear_need(&email);
            deps.say(&format!(
                "{email}: its Chrome profile reads signed in again; the browser sign-in warning is cleared"
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::{Output, RemoteError, Script, Session};
    use std::sync::{Arc, Mutex};

    const NOW: i64 = 1_800_000_000_000;
    const CODE: &str = "abcdefghijABCDEFGHIJ1234#abcdefghijABCDEFGHIJ1234";

    #[derive(Default)]
    struct World {
        renewed: bool,
        /// The browser shows no Authorize button, so every renewal fails there.
        fail_browser: bool,
        browser_placeholder: bool,
        /// A second profile of the same account on the Windows computer.
        twin: bool,
        /// Authorize was pressed: the window now shows the manual redirect page.
        browser_pressed: bool,
        /// The twin profile ends inside the renewal window while the other does not.
        twin_due: bool,
        /// The twin profile's status prints nothing (the scan script's failure row).
        twin_unreadable: bool,
        /// The browser profile holds no claude.ai session cookie.
        no_session: bool,
        code_seen: Option<String>,
        logins: u32,
        presses: u32,
    }

    struct Fake(Arc<Mutex<World>>);

    fn status(ends: i64) -> String {
        format!(
            r#"{{"loggedIn":true,"authMethod":"claude.ai","loginExpiresAt":"{}","email":"p@x.party"}}"#,
            hostcmd::iso(ends)
        )
    }

    impl Remote for Fake {
        fn run(
            &self,
            host: &Host,
            script: &Script,
            _: &[u8],
            _: Duration,
        ) -> Result<Output, RemoteError> {
            let ok = |s: String| {
                Ok(Output {
                    code: Some(0),
                    stdout: s,
                })
            };
            let w = self.0.lock().expect("lock");
            let text = match script {
                Script::Sh(s) | Script::Cmd(s) | Script::Pwsh(s) => s.clone(),
            };
            if text.contains("auth status --json") {
                if host.name != "windows" {
                    return ok("AACCLAUDE\t/u/claude\n".into());
                }
                let ends = if w.renewed {
                    NOW + 30 * 24 * HOUR_MS
                } else {
                    NOW + 3 * HOUR_MS
                };
                let twin = if w.twin {
                    let twin_status = if w.twin_unreadable {
                        String::new()
                    } else {
                        let twin_ends = if w.twin_due { NOW + 3 * HOUR_MS } else { ends };
                        status(twin_ends)
                    };
                    format!("AACROW\taaa\tC:\\Users\\s\\.claude-t3\\aaa\t0\t{twin_status}\n")
                } else {
                    String::new()
                };
                return ok(format!(
                    "AACCLAUDE\tC:\\Users\\s\\.local\\bin\\claude.exe\nAACROW\tparty\tC:\\Users\\s\\.claude-t3\\party\t0\t{}\n{twin}",
                    status(ends)
                ));
            }
            drop(w);
            if text.contains("open -g -na") {
                if text.contains("if [ yes = yes ]") {
                    self.0.lock().expect("lock").browser_placeholder = true;
                    return ok("AACOPENED open.Fix001\n".into());
                }
                return ok("AACOPENED\n".into());
            }
            if text.contains("AACNAVIGATE") {
                let mut w = self.0.lock().expect("lock");
                w.browser_placeholder = false;
                w.browser_pressed = false;
                return ok("AACNAVIGATE\n".into());
            }
            if text.contains("AAC_AX_EOF") {
                let (placeholder, pressed) = {
                    let w = self.0.lock().expect("lock");
                    (w.browser_placeholder, w.browser_pressed)
                };
                return ok(if placeholder {
                    "file:///fixture/.ccs/claude-renew/run/open.Fix001.html".into()
                } else if pressed {
                    // Pressing Authorize sends the window to Claude Code's manual
                    // redirect page, which is the page that shows the code.
                    "https://platform.claude.com/oauth/code/callback?code=abcdefghijABCDEFGHIJ1234&state=s".into()
                } else {
                    "https://claude.com/cai/oauth/authorize?code=true&state=s".into()
                });
            }
            if text.contains("ps -axo") {
                return ok("77\n".into());
            }
            if text.contains("list-windows") {
                return ok(r#"{"data":[{"id":"w-1","pid":77,"accessible":true,"bounds":{"width":900.0}}]}"#.into());
            }
            if text.contains("--name 'Authorize'") {
                if self.0.lock().expect("lock").fail_browser {
                    return ok(r#"{"data":{"matches":[]}}"#.into());
                }
                return ok(
                    r#"{"data":{"matches":[{"name":"Authorize","ref_id":"@a:e1"}]}}"#.into(),
                );
            }
            if text.contains("--role statictext") {
                return ok(
                    r#"{"data":{"matches":[{"name":"Logged in as ","ref_id":null},{"name":"p@x.party","ref_id":null}]}}"#
                        .into(),
                );
            }
            if text.contains("click '@a:e1'") {
                let mut w = self.0.lock().expect("lock");
                w.presses += 1;
                w.browser_pressed = true;
                return ok(r#"{"ok":true}"#.into());
            }
            if text.contains("snapshot --window-id w-1") {
                return ok(format!("{{\"value\":\"{CODE}\"}}"));
            }
            if text.contains("sqlite3") {
                if self.0.lock().expect("lock").no_session {
                    return ok(String::new());
                }
                return ok(format!(
                    "{}\n",
                    (NOW + 20 * 24 * HOUR_MS + 11_644_473_600_000) * 1000
                ));
            }
            ok(String::new())
        }

        fn start(
            &self,
            host: &Host,
            script: &Script,
            tty: bool,
        ) -> Result<Box<dyn Session>, RemoteError> {
            assert!(!tty);
            assert_eq!(host.name, "windows");
            let Script::Cmd(line) = script else {
                panic!("windows login runs through cmd");
            };
            assert!(line.contains("auth login --claudeai"));
            self.0.lock().expect("lock").logins += 1;
            Ok(Box::new(FakeLogin {
                world: self.0.clone(),
                text: "Opening browser to sign in…\nIf the browser didn't open, visit:\nhttps://claude.com/cai/oauth/authorize?code=true&state=s\nPaste code here if prompted > ".into(),
            }))
        }
    }

    struct FakeLogin {
        world: Arc<Mutex<World>>,
        text: String,
    }

    impl Session for FakeLogin {
        fn write_line(&mut self, line: &str) -> std::io::Result<()> {
            let mut w = self.world.lock().expect("lock");
            w.code_seen = Some(line.to_owned());
            if line == CODE {
                w.renewed = true;
                self.text.push_str("Login successful.\n");
            }
            Ok(())
        }
        fn close_input(&mut self) {}
        fn read(&mut self, _: Duration) -> bool {
            true
        }
        fn text(&self) -> String {
            self.text.clone()
        }
        fn wait(&mut self, _: Duration) -> Option<i32> {
            Some(0)
        }
    }

    fn cfg() -> Config {
        Config::parse(
            r#"{"hosts":[{"name":"mac","os":"mac","ssh":"test-mac"},{"name":"windows","os":"windows","ssh":"test-windows"}]}"#,
        )
        .expect("cfg")
    }

    fn fast() -> Waits {
        Waits {
            poll: Duration::from_millis(1),
            page: Duration::from_millis(300),
            check_grace: Duration::from_millis(50),
            code: Duration::from_millis(300),
            mail: Duration::from_millis(50),
        }
    }

    #[test]
    fn a_due_sign_in_is_renewed_and_read_back() {
        let world = Arc::new(Mutex::new(World::default()));
        let fake = Fake(world.clone());
        let lines = Mutex::new(vec![]);
        let log = |l: &str| lines.lock().expect("lock").push(l.to_owned());
        let now = || NOW;
        let deps = Deps {
            remote: &fake,
            now: &now,
            log: &log,
            waits: fast(),
            local: None,
        };
        let mut st = State::default();
        let report = tick(&cfg(), &mut st, &deps, None, false, false);
        assert_eq!(
            report.outcomes,
            vec![("windows/party".to_owned(), "renewed".to_owned())]
        );
        let w = world.lock().expect("lock");
        assert_eq!((w.logins, w.presses), (1, 1));
        assert_eq!(w.code_seen.as_deref(), Some(CODE));
        let saved = &st.profiles["windows/party"];
        assert_eq!(saved.ends_at, Some(NOW + 30 * 24 * HOUR_MS));
        assert_eq!(saved.previous_end, Some(NOW + 3 * HOUR_MS));
        assert_eq!(saved.last_result.as_deref(), Some("renewed"));
        assert_eq!(saved.verify, vec![NOW + 9 * HOUR_MS, NOW + 12 * HOUR_MS]);
        let logged = lines.lock().expect("lock").join("\n");
        assert!(!logged.contains(CODE), "the code never reaches the log");
        assert!(!logged.contains("https://"), "links never reach the log");
        assert!(logged.contains("windows/party: renewed"));
        assert_eq!(
            st.accounts["p@x.party"].session_ends_at,
            Some(NOW + 20 * 24 * HOUR_MS)
        );
    }

    #[test]
    fn a_failing_renewal_names_a_hand_sign_in_the_install_can_run() {
        // The live install serves the dashboard only: `aac-claude-renew` is not on its PATH, so
        // the by-hand advice must be the browser profile's own Chrome on the browser computer.
        let world = Arc::new(Mutex::new(World {
            fail_browser: true,
            ..World::default()
        }));
        let fake = Fake(world.clone());
        let log = |_: &str| {};
        let now = || NOW;
        let deps = Deps {
            remote: &fake,
            now: &now,
            log: &log,
            waits: fast(),
            local: None,
        };
        let mut st = State::default();
        for _ in 0..3 {
            tick(
                &cfg(),
                &mut st,
                &deps,
                Some(("windows", "party")),
                true,
                false,
            );
        }
        let acc = &st.accounts["p@x.party"];
        assert_eq!(acc.needs.as_deref(), Some("renewal_failing"));
        let how = acc.needs_how.as_deref().expect("the hand path");
        assert!(how.contains("--user-data-dir"), "{how}");
        assert!(
            how.contains("/p@x.party"),
            "the profile folder is named: {how}"
        );
        assert!(how.contains(" on mac "), "the browser computer: {how}");
        assert!(
            !how.contains("aac-claude-renew"),
            "the served install has no such command: {how}"
        );
    }

    #[test]
    fn not_due_means_no_login_and_dry_run_only_plans() {
        let world = Arc::new(Mutex::new(World {
            renewed: true,
            ..World::default()
        }));
        let fake = Fake(world.clone());
        let log = |_: &str| {};
        let now = || NOW;
        let deps = Deps {
            remote: &fake,
            now: &now,
            log: &log,
            waits: fast(),
            local: None,
        };
        let mut st = State::default();
        assert_eq!(
            tick(&cfg(), &mut st, &deps, None, false, false),
            Report::default()
        );
        assert_eq!(world.lock().expect("lock").logins, 0);
        let planned = tick(
            &cfg(),
            &mut st,
            &deps,
            Some(("windows", "party")),
            true,
            true,
        );
        assert_eq!(
            planned.outcomes,
            vec![("windows/party".to_owned(), "planned".to_owned())]
        );
        assert_eq!(world.lock().expect("lock").logins, 0);
    }

    fn run_with(step3: Step3, twin: bool, only: Option<(&str, &str)>) -> (Report, u32) {
        let world = Arc::new(Mutex::new(World {
            twin,
            ..World::default()
        }));
        let fake = Fake(world.clone());
        let log = |_: &str| {};
        let now = || NOW;
        let deps = Deps {
            remote: &fake,
            now: &now,
            log: &log,
            waits: fast(),
            local: None,
        };
        let mut config = cfg();
        config.step3 = step3;
        let mut st = State::default();
        let report = tick(&config, &mut st, &deps, only, only.is_some(), false);
        let logins = world.lock().expect("lock").logins;
        (report, logins)
    }

    /// Step 3: only the renewal computer's sign-ins are renewed; a due sign-in on another
    /// computer (now on a static token) gets no login, even when asked for by name.
    #[test]
    fn step3_renews_only_the_renewal_computer() {
        let (report, logins) = run_with(Step3::RenewOnly("mac".into()), false, None);
        assert_eq!((report, logins), (Report::default(), 0));
        let (report, logins) = run_with(
            Step3::RenewOnly("mac".into()),
            false,
            Some(("windows", "party")),
        );
        assert_eq!(logins, 0);
        assert_eq!(
            report.outcomes,
            vec![("windows/party".to_owned(), "not_renewed_step3".to_owned())]
        );
        let (_, paused) = run_with(Step3::Paused, false, None);
        assert_eq!(paused, 0, "an unreadable switch renews nothing");
    }

    /// Step 3: one full sign-in per account on the renewal computer; without the switch, both
    /// profiles of the account are renewed as before.
    #[test]
    fn step3_renews_one_sign_in_per_account() {
        let (before, logins) = run_with(Step3::Off, true, None);
        assert_eq!(logins, 2, "{before:?}");
        let (report, logins) = run_with(Step3::RenewOnly("windows".into()), true, None);
        assert_eq!(logins, 1);
        assert_eq!(
            report.outcomes,
            vec![("windows/aaa".to_owned(), "renewed".to_owned())]
        );
    }

    #[test]
    fn the_scheduled_log_keeps_no_address_even_from_an_old_log() {
        // R21-1: the production logger, a real scheduled tick and a log an earlier release
        // wrote with an ordinary address (one-letter final label).
        let dir = tempfile::tempdir().expect("dir");
        std::fs::write(
            dir.path().join("renew.log"),
            "2026-01-01T00:00:00 old-worker@mx.a: renewing (logged_out)\n",
        )
        .expect("seed");
        let log = crate::service::logger(dir.path(), false);
        let world = Arc::new(Mutex::new(World {
            fail_browser: true,
            ..World::default()
        }));
        let fake = Fake(world);
        let now = || NOW;
        let deps = Deps {
            remote: &fake,
            now: &now,
            log: &log,
            waits: fast(),
            local: None,
        };
        let mut config = cfg();
        config.step3 = Step3::RenewOnly("windows".into());
        let mut st = state_with_a_reverted_renewal();
        tick(&config, &mut st, &deps, None, false, false);
        let text = std::fs::read_to_string(dir.path().join("renew.log")).expect("renew.log");
        assert!(!text.contains("p@x.party"), "{text}");
        assert!(!text.contains("old-worker@mx.a"), "{text}");
        assert!(text.contains("renewing"), "{text}");
    }

    fn state_with_a_reverted_renewal() -> State {
        let mut st = State::default();
        st.profiles.insert(
            "windows/party".into(),
            crate::state::ProfileState {
                last_renew_at: Some(NOW - HOUR_MS),
                expect_end: Some(NOW + 30 * 24 * HOUR_MS),
                verify: vec![NOW + HOUR_MS],
                ..crate::state::ProfileState::default()
            },
        );
        st
    }

    fn reverted_log(step3: Step3) -> String {
        let world = Arc::new(Mutex::new(World::default()));
        let fake = Fake(world);
        let lines = Mutex::new(vec![]);
        let log = |l: &str| lines.lock().expect("lock").push(l.to_owned());
        let now = || NOW;
        let deps = Deps {
            remote: &fake,
            now: &now,
            log: &log,
            waits: fast(),
            local: None,
        };
        let mut config = cfg();
        config.step3 = step3;
        let mut st = state_with_a_reverted_renewal();
        tick(&config, &mut st, &deps, None, false, true);
        lines.lock().expect("lock").join("\n")
    }

    #[test]
    fn step3_does_not_announce_a_reverted_sign_in_outside_the_renewal_set() {
        const MESSAGE: &str = "the renewed sign-in went back; renewing again";
        let cut = reverted_log(Step3::RenewOnly("mac".into()));
        assert!(!cut.contains(MESSAGE), "{cut}");
        let kept = reverted_log(Step3::RenewOnly("windows".into()));
        assert!(kept.contains(MESSAGE), "{kept}");
    }

    /// Step 3, review low 2: a switch naming a computer these settings do not know renews nothing,
    /// and the log says so in words (never a bare "0 kept").
    #[test]
    fn step3_says_when_the_renewal_computer_is_not_configured() {
        let world = Arc::new(Mutex::new(World {
            twin: true,
            ..World::default()
        }));
        let fake = Fake(world.clone());
        let lines = Mutex::new(vec![]);
        let log = |l: &str| lines.lock().expect("lock").push(l.to_owned());
        let now = || NOW;
        let deps = Deps {
            remote: &fake,
            now: &now,
            log: &log,
            waits: fast(),
            local: None,
        };
        let mut config = cfg();
        config.step3 = Step3::RenewOnly("nas9".into());
        let mut st = State::default();
        tick(&config, &mut st, &deps, None, false, false);
        assert_eq!(world.lock().expect("lock").logins, 0);
        let logged = lines.lock().expect("lock").join("\n");
        assert!(
            logged.contains(
                "the logins switch names nas9, which is not a computer in these settings"
            ),
            "{logged}"
        );
    }

    /// One tick over a state already carrying this warning, as an earlier failing run left it.
    fn state_after_tick(world: World, need: &str, only: Option<(&str, &str)>) -> (State, u32) {
        let world = Arc::new(Mutex::new(world));
        let fake = Fake(world.clone());
        let log = |_: &str| {};
        let now = || NOW;
        let deps = Deps {
            remote: &fake,
            now: &now,
            log: &log,
            waits: fast(),
            local: None,
        };
        let mut st = State::default();
        st.need_person("p@x.party", need, "by hand", NOW - HOUR_MS);
        tick(&cfg(), &mut st, &deps, only, false, false);
        let logins = world.lock().expect("lock").logins;
        (st, logins)
    }

    #[test]
    fn a_stale_renewal_warning_clears_when_every_sign_in_reads_healthy() {
        // The person signed in by hand: both profiles of the account now read ok with their
        // end far outside the renewal window, so nothing is due and the robot renews nothing.
        // The warning must still go. `only` keeps keep_sessions out of this run, so only the
        // readings can clear it.
        let (st, logins) = state_after_tick(
            World {
                renewed: true,
                twin: true,
                ..World::default()
            },
            "renewal_failing",
            Some(("windows", "party")),
        );
        assert_eq!(logins, 0);
        assert_eq!(st.accounts["p@x.party"].needs, None);
        assert_eq!(st.accounts["p@x.party"].needs_how, None);
    }

    #[test]
    fn a_renewal_warning_stays_while_one_sign_in_is_inside_the_window() {
        // One profile reads healthy, the other still ends inside the renewal window: not
        // every sign-in of the account is healthy, so the warning stays.
        let (st, logins) = state_after_tick(
            World {
                renewed: true,
                twin: true,
                twin_due: true,
                ..World::default()
            },
            "renewal_failing",
            Some(("windows", "party")),
        );
        assert_eq!(logins, 0);
        assert_eq!(
            st.accounts["p@x.party"].needs.as_deref(),
            Some("renewal_failing")
        );
    }

    #[test]
    fn a_renewal_warning_stays_when_the_failing_profile_reads_unreadable() {
        // R24 M1: the failing twin's `claude auth status --json` prints nothing this run, so
        // its row carries no account. The reading overwrites the saved owner, and the profile
        // must still count as this account's: it was not read ok, so the warning stays. R25 M1:
        // that must still hold on the NEXT run, after the erased address went through
        // state.json - the account a profile belongs to is sticky across address-less readings.
        let world = Arc::new(Mutex::new(World {
            renewed: true,
            twin: true,
            twin_unreadable: true,
            ..World::default()
        }));
        let fake = Fake(world.clone());
        let log = |_: &str| {};
        let now = || NOW;
        let deps = Deps {
            remote: &fake,
            now: &now,
            log: &log,
            waits: fast(),
            local: None,
        };
        // The state an earlier failing run left: both profiles belong to the account.
        let mut st = State::default();
        st.need_person("p@x.party", "renewal_failing", "by hand", NOW - HOUR_MS);
        for key in ["windows/party", "windows/aaa"] {
            st.profiles.insert(
                key.into(),
                crate::state::ProfileState {
                    email: Some("p@x.party".into()),
                    failures: 3,
                    ..crate::state::ProfileState::default()
                },
            );
        }
        tick(
            &cfg(),
            &mut st,
            &deps,
            Some(("windows", "party")),
            false,
            false,
        );
        assert_eq!(world.lock().expect("lock").logins, 0);
        assert_eq!(
            st.profiles["windows/aaa"].state.as_deref(),
            Some("not_signed_in"),
            "the unreadable row is this run's reading of the twin"
        );
        assert_eq!(
            st.accounts["p@x.party"].needs.as_deref(),
            Some("renewal_failing"),
            "the failing profile was not read ok this run"
        );
        // The state this run saved, loaded back as the next scheduled run loads it, then the
        // twin reads unreadable again: the warning must still stand (R25 M1's repro).
        let saved = serde_json::to_string(&st).expect("the state saves as state.json does");
        let mut st: State = serde_json::from_str(&saved).expect("the saved state loads");
        tick(
            &cfg(),
            &mut st,
            &deps,
            Some(("windows", "party")),
            false,
            false,
        );
        assert_eq!(world.lock().expect("lock").logins, 0);
        assert_eq!(
            st.profiles["windows/aaa"].state.as_deref(),
            Some("not_signed_in"),
            "the twin still reads unreadable on the second run"
        );
        assert_eq!(
            st.accounts["p@x.party"].needs.as_deref(),
            Some("renewal_failing"),
            "second tick: the twin still reads unreadable"
        );
    }

    #[test]
    fn a_state_file_without_an_owner_loads_and_keeps_its_warning() {
        // R25 M1 migration: a state.json written before the sticky owner existed names each
        // profile's account only by its last-read address. It must load, and the account must
        // survive the twin's unreadable readings from then on.
        let world = Arc::new(Mutex::new(World {
            renewed: true,
            twin: true,
            twin_unreadable: true,
            ..World::default()
        }));
        let fake = Fake(world.clone());
        let log = |_: &str| {};
        let now = || NOW;
        let deps = Deps {
            remote: &fake,
            now: &now,
            log: &log,
            waits: fast(),
            local: None,
        };
        let old = format!(
            r#"{{"version":1,"profiles":{{
                "windows/party":{{"email":"p@x.party","failures":3}},
                "windows/aaa":{{"email":"p@x.party","failures":3}}
            }},"accounts":{{
                "p@x.party":{{"needs":"renewal_failing","needsHow":"by hand","needsSince":{}}}
            }}}}"#,
            NOW - HOUR_MS
        );
        let mut st: State =
            serde_json::from_str(&old).expect("a state file without an owner loads");
        assert_eq!(
            st.profiles["windows/aaa"].email.as_deref(),
            Some("p@x.party"),
            "the old file's addresses load"
        );
        for run in 1..=2 {
            tick(
                &cfg(),
                &mut st,
                &deps,
                Some(("windows", "party")),
                false,
                false,
            );
            assert_eq!(
                st.accounts["p@x.party"].needs.as_deref(),
                Some("renewal_failing"),
                "run {run}: the twin still reads unreadable"
            );
            let saved = serde_json::to_string(&st).expect("the state saves");
            st = serde_json::from_str(&saved).expect("the saved state loads");
        }
        assert_eq!(world.lock().expect("lock").logins, 0);
    }

    #[test]
    fn a_stale_browser_sign_in_warning_clears_when_the_session_reads_valid() {
        // The person signed the Chrome profile in by hand: keep_sessions reads a session
        // ending in the future, so the browser warning goes even though the robot's own
        // mail sign-in never ran.
        let (st, logins) = state_after_tick(
            World {
                renewed: true,
                ..World::default()
            },
            "browser_signin_failed",
            None,
        );
        assert_eq!(logins, 0);
        assert_eq!(
            st.accounts["p@x.party"].session_ends_at,
            Some(NOW + 20 * 24 * HOUR_MS)
        );
        assert_eq!(st.accounts["p@x.party"].needs, None);
    }

    #[test]
    fn a_browser_sign_in_warning_stays_without_a_valid_session() {
        let (st, _) = state_after_tick(
            World {
                renewed: true,
                no_session: true,
                ..World::default()
            },
            "browser_signin_failed",
            None,
        );
        assert_eq!(st.accounts["p@x.party"].session_ends_at, None);
        assert_eq!(
            st.accounts["p@x.party"].needs.as_deref(),
            Some("browser_signin_failed")
        );
    }
}
