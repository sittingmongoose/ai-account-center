//! The browser step on the browser computer (the Mac), driven over ssh.
//!
//! Each account has its own plain, persistent Chrome profile (`<profilesDir>/<email>`), started
//! like any Chrome with `open -g -na "Google Chrome"`: no `--remote-debugging-port`, no
//! automation flags, so `navigator.webdriver` stays false and claude.ai's checks pass the way
//! they do for a person. Pages open through a private redirect file, so no link reaches a command
//! line. The page is read and pressed through macOS accessibility (`agent-desktop`): AXPress is a
//! trusted click and needs no focus, and the window stays in the background.
//!
//! Accessibility is granted to ssh sessions on the Mac and denied to launchd jobs, so this runs
//! over ssh. Mail.app is read inside the desktop session instead ([`crate::hostcmd::desktop`]).

use crate::config::{Host, safe_email};
use crate::remote::{Remote, Script, sh_quote};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

static CODE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"[A-Za-z0-9_-]{20,}#[A-Za-z0-9_-]{20,}").expect("static regex")
});
static MAGIC: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r#"https://claude\.ai/magic-link#[^"'\s<>]+"#).expect("static regex")
});
static CHECK: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"(?i)verify you are human|performing security verification|just a moment\.\.\.|hcaptcha|i am human")
        .expect("static regex")
});
static WINDOW_ID: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^w-\d{1,12}$").expect("static regex"));
static REF: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^@[A-Za-z0-9]{1,40}:e\d{1,6}$").expect("static regex"));

const CHROME_DOCUMENT: &str = include_str!("chrome_document.py");
const ANOTHER_ACCOUNT: &str = "Use another account";
static REDIRECT_SLOT: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^open\.[A-Za-z0-9]{6}$").expect("static regex"));

#[derive(Clone, Debug, PartialEq, Eq)]
struct FlowWindow {
    pid: u32,
    id: String,
}

struct FlowElement {
    window: FlowWindow,
    element: Element,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Login,
    Authorize,
    /// Claude Code's manual redirect page: where the window lands after Authorize, and the
    /// page that shows the code.
    Code,
    MagicLink,
    Other,
}

/// Whether this is Claude Code's manual redirect page (`MANUAL_REDIRECT_URL` in the CLI; the
/// console host is its older name). The match is exact, so a look-alike host never counts.
/// This only classifies a page the bound window already shows; it never makes a link
/// [`openable`].
fn code_page(url: &str) -> bool {
    [
        "https://platform.claude.com",
        "https://console.anthropic.com",
    ]
    .iter()
    .any(|host| {
        url.strip_prefix(host)
            .and_then(|rest| rest.strip_prefix("/oauth/code/callback"))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['?', '#', '/']))
    })
}

fn flow_page(url: &str) -> Option<Page> {
    if code_page(url) {
        return Some(Page::Code);
    }
    if !openable(url) {
        return None;
    }
    let (_, path) = url.strip_prefix("https://")?.split_once('/')?;
    Some(match path.split(['?', '#']).next()? {
        "oauth/authorize" | "cai/oauth/authorize" => Page::Authorize,
        "magic-link" | "magic-link/" => Page::MagicLink,
        p if p.split('/').any(|seg| seg == "login") => Page::Login,
        _ => Page::Other,
    })
}

/// What the authorize step produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Authorize {
    /// The one-use code the page showed (kept in memory only).
    Code(String),
    /// The profile is signed out of claude.ai.
    SignedOut,
    /// The profile is signed in as another account.
    WrongAccount(Option<String>),
    /// A check only a person may pass is on screen; the window stays open for them.
    Check,
    /// Something else went wrong (a fixed word).
    Failed(&'static str),
}

/// What signing a profile in by mail produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignInByMail {
    /// The profile is signed in to claude.ai now.
    SignedIn,
    /// A check only a person may pass is on screen.
    Check,
    /// Something else went wrong (a fixed word).
    Failed(&'static str),
}

/// One page element found through accessibility.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Element {
    /// Its ref for a later action.
    pub reference: String,
    /// Its accessible name.
    pub name: String,
}

/// The waits, shortened in tests.
#[derive(Clone, Copy, Debug)]
pub struct Waits {
    /// Between polls.
    pub poll: Duration,
    /// For the Authorize page to appear.
    pub page: Duration,
    /// For a check to pass by itself before it counts as needing a person.
    pub check_grace: Duration,
    /// For the code page after pressing Authorize.
    pub code: Duration,
    /// For the sign-in mail.
    pub mail: Duration,
}

impl Default for Waits {
    fn default() -> Self {
        Waits {
            poll: Duration::from_millis(1500),
            page: Duration::from_secs(60),
            check_grace: Duration::from_secs(60),
            code: Duration::from_secs(120),
            mail: Duration::from_secs(360),
        }
    }
}

/// Parses `agent-desktop list-windows` for one Chrome process: its usable windows.
pub fn parse_windows(json: &str, pid: u32) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
        return vec![];
    };
    value["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|w| {
            w["pid"].as_u64() == Some(u64::from(pid))
                && w["accessible"].as_bool() == Some(true)
                && w["bounds"]["width"].as_f64().unwrap_or(0.0) > 300.0
        })
        .filter_map(|w| w["id"].as_str())
        .filter(|id| WINDOW_ID.is_match(id))
        .map(str::to_owned)
        .collect()
}

/// Parses `agent-desktop find`: the matches.
pub fn parse_find(json: &str) -> Vec<Element> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
        return vec![];
    };
    value["data"]["matches"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let reference = m["ref_id"].as_str().filter(|r| REF.is_match(r))?;
            Some(Element {
                reference: reference.to_owned(),
                name: m["name"].as_str().unwrap_or("").to_owned(),
            })
        })
        .collect()
}

/// Parses `agent-desktop find` for text: every match's name. Static text has no ref (it cannot
/// be acted on), so it must not be filtered by one.
pub fn parse_names(json: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
        return vec![];
    };
    value["data"]["matches"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["name"].as_str())
        .map(str::to_owned)
        .collect()
}

/// The account the authorize page says is signed in ("Logged in as <email>").
pub fn signed_in_as(texts: &[String]) -> Option<String> {
    let joined = texts.join(" ");
    let after = joined.split_once("Logged in as")?.1;
    after
        .split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| ".,;:()".contains(c))
                .to_lowercase()
        })
        .find(|w| w.contains('@'))
}

/// The one-use code in a page snapshot.
pub fn code_in(snapshot: &str) -> Option<String> {
    CODE.find(snapshot).map(|m| m.as_str().to_owned())
}

/// The sign-in link in a mail's source (quoted-printable undone).
pub fn magic_link(source: &str) -> Option<String> {
    let flat = source
        .replace("=\r\n", "")
        .replace("=\n", "")
        .replace("=3D", "=")
        .replace("=3d", "=");
    MAGIC.find(&flat).map(|m| m.as_str().replace("&amp;", "&"))
}

/// Whether page text shows a check only a person may pass.
pub fn shows_check(texts: &[String]) -> bool {
    texts.iter().any(|t| CHECK.is_match(t))
}

fn is_email_choice(name: &str) -> bool {
    name.to_lowercase().contains("email") && !name.contains('@')
}

/// A link that may be opened in a profile: claude.ai pages only, nothing that could escape the
/// redirect file's attribute.
pub fn openable(url: &str) -> bool {
    (url.starts_with("https://claude.ai/") || url.starts_with("https://claude.com/"))
        && url.len() < 8192
        && !url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || "\"'<>\\`".contains(c))
}

/// Chrome's cookie time (microseconds since 1601) as Unix milliseconds.
pub fn chrome_time_ms(value: i64) -> Option<i64> {
    (value > 0).then(|| value / 1000 - 11_644_473_600_000)
}

const MAIL_SCRIPT: &str = r#"on run argv
  set toAddr to item 1 of argv
  set cutoff to (date "Thursday, January 1, 1970 at 12:00:00 AM") + ((item 2 of argv) as integer) + (time to GMT)
  tell application "Mail"
    check for new mail
    set best to missing value
    repeat with m in (messages of inbox whose date received > cutoff and sender contains "anthropic")
      if (address of to recipients of m as string) contains toAddr then
        if best is missing value then
          set best to m
        else if date received of m > date received of best then
          set best to m
        end if
      end if
    end repeat
    if best is missing value then return ""
    return source of best
  end tell
end run"#;

/// The browser computer.
pub struct Browser<'a> {
    remote: &'a dyn Remote,
    host: &'a Host,
    profiles: String,
    agent_desktop: String,
    /// The waits.
    pub waits: Waits,
}

impl<'a> Browser<'a> {
    /// A browser driver for this computer and settings.
    pub fn new(
        remote: &'a dyn Remote,
        host: &'a Host,
        profiles_dir: &str,
        agent_desktop: &str,
    ) -> Self {
        let profiles = match profiles_dir.strip_prefix("~/") {
            Some(rest) => format!("\"$HOME\"/{}", sh_quote(rest)),
            None => sh_quote(profiles_dir),
        };
        Browser {
            remote,
            host,
            profiles,
            agent_desktop: sh_quote(agent_desktop),
            waits: Waits::default(),
        }
    }

    fn sh(&self, script: String, stdin: &[u8], secs: u64) -> Option<String> {
        self.remote
            .run(
                self.host,
                &Script::Sh(script),
                stdin,
                Duration::from_secs(secs),
            )
            .ok()
            .filter(|out| out.code == Some(0))
            .map(|out| out.stdout)
    }

    fn profile(&self, email: &str) -> String {
        format!("{}/{}", self.profiles, sh_quote(email))
    }

    /// Opens a claude.ai page in the account's profile (starting its Chrome when needed).
    pub fn open(&self, email: &str, url: &str) -> bool {
        self.launch(email, url, false)
            .is_some_and(|answer| answer == "AACOPENED")
    }

    fn launch(&self, email: &str, url: &str, bind: bool) -> Option<String> {
        if !safe_email(email) || !openable(url) {
            return None;
        }
        let script = format!(
            r#"umask 077
P={profiles}; D={profile}; R="$HOME/.ccs/claude-renew/run"
mkdir -p "$D" "$R" && chmod 700 "$P" "$R" || exit 90
find "$R" -maxdepth 1 -name 'open.*' -mmin +10 -exec rm -f {{}} + 2>/dev/null
f=$(mktemp "$R/open.XXXXXX") || exit 90
IFS= read -r u
case "$u" in https://claude.ai/*|https://claude.com/*) ;; *) rm -f "$f"; exit 93 ;; esac
slot=${{f##*/}}
mv "$f" "$f.html" || exit 90
f="$f.html"
if [ {bind} = yes ]; then
  printf '<!doctype html><title>Preparing renewal</title><meta http-equiv="refresh" content="1">' > "$f" || exit 90
  next="$f.next"
else
  next=$f
fi
printf '<!doctype html><meta http-equiv="refresh" content="0;url=%s">' "$u" > "$next" || exit 90
open -g -na 'Google Chrome' --args --user-data-dir="$D" --no-first-run --no-default-browser-check --new-window "file://$f" || exit 94
( sleep 90; rm -f "$f" "$f.next" ) </dev/null >/dev/null 2>&1 &
if [ {bind} = yes ]; then printf 'AACOPENED %s\n' "$slot"; else echo AACOPENED; fi
"#,
            profiles = self.profiles,
            profile = self.profile(email),
            bind = if bind { "yes" } else { "no" },
        );
        let mut input = url.as_bytes().to_vec();
        input.push(b'\n');
        self.sh(script, &input, 30)
            .map(|answer| answer.trim().to_owned())
    }

    /// Identify the window displaying this launch's private placeholder before releasing
    /// the redirect. A restored, pre-existing or concurrently opened tab cannot claim it.
    fn open_flow(&self, email: &str, url: &str) -> Result<FlowWindow, &'static str> {
        let answer = self.launch(email, url, true).ok_or("browser_open_failed")?;
        let slot = answer
            .strip_prefix("AACOPENED ")
            .filter(|slot| REDIRECT_SLOT.is_match(slot))
            .ok_or("browser_open_failed")?;
        let filename = format!("{slot}.html");
        let start = Instant::now();
        while start.elapsed() < self.waits.page {
            self.sleep();
            let (Some(pid), ids) = self.windows(email) else {
                continue;
            };
            let mut matches = ids.into_iter().filter_map(|id| {
                let window = FlowWindow { pid, id };
                let location = self.location(&window)?;
                let (_, leaf) = location
                    .strip_prefix("file:///")?
                    .rsplit_once("/.ccs/claude-renew/run/")?;
                (leaf == filename).then_some(window)
            });
            if let Some(window) = matches.next() {
                if matches.next().is_some() {
                    return Err("browser_window_unproved");
                }
                let script = format!(
                    r#"R="$HOME/.ccs/claude-renew/run"
mv "$R/{filename}.next" "$R/{filename}" && echo AACNAVIGATE
"#
                );
                return self
                    .sh(script, b"", 20)
                    .filter(|out| out.trim() == "AACNAVIGATE")
                    .map(|_| window)
                    .ok_or("browser_open_failed");
            }
        }
        Err("browser_window_unproved")
    }

    fn location(&self, window: &FlowWindow) -> Option<String> {
        let pid = window.pid;
        let id = window.id.strip_prefix("w-")?.parse::<u32>().ok()?;
        let script = format!(
            "exec /usr/bin/python3 - {pid} {id} <<'AAC_AX_EOF'\n{CHROME_DOCUMENT}\nAAC_AX_EOF\n"
        );
        self.sh(script, b"", 15)
            .map(|out| out.trim().to_owned())
            .filter(|out| !out.is_empty())
    }

    fn page(&self, window: &FlowWindow) -> Option<Page> {
        flow_page(&self.location(window)?)
    }

    fn pid_script(&self, email: &str) -> String {
        format!(
            r#"D={profile}
ps -axo pid=,command= | awk -v d="--user-data-dir=$D " 'index($0" ", d) && $0 !~ /--type=/ && /Google Chrome/ {{print $1; exit}}'
"#,
            profile = self.profile(email)
        )
    }

    /// The account's Chrome main process, if it runs.
    pub fn pid(&self, email: &str) -> Option<u32> {
        self.sh(self.pid_script(email), b"", 20)?
            .lines()
            .find_map(|l| l.trim().parse().ok())
    }

    /// The account's usable Chrome windows.
    pub fn windows(&self, email: &str) -> (Option<u32>, Vec<String>) {
        let Some(pid) = self.pid(email) else {
            return (None, vec![]);
        };
        let list = self
            .sh(format!("{} list-windows", self.agent_desktop), b"", 30)
            .unwrap_or_default();
        (Some(pid), parse_windows(&list, pid))
    }

    /// Elements with this role and exact name in a window.
    fn find(&self, window: &FlowWindow, role: &str, name: Option<&str>) -> Vec<FlowElement> {
        let id = &window.id;
        if !WINDOW_ID.is_match(id) || !role.bytes().all(|b| b.is_ascii_lowercase()) {
            return vec![];
        }
        let mut cmd = format!("{} find --window-id {id} --role {role}", self.agent_desktop);
        if let Some(name) = name {
            if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b' ') {
                return vec![];
            }
            cmd.push_str(&format!(" --name {} --exact", sh_quote(name)));
        }
        self.sh(cmd, b"", 40)
            .map(|out| {
                parse_find(&out)
                    .into_iter()
                    .map(|element| FlowElement {
                        window: window.clone(),
                        element,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The window's visible text.
    fn texts(&self, window: &str) -> Vec<String> {
        if !WINDOW_ID.is_match(window) {
            return vec![];
        }
        self.sh(
            format!(
                "{} find --window-id {window} --role statictext",
                self.agent_desktop
            ),
            b"",
            40,
        )
        .map(|out| parse_names(&out))
        .unwrap_or_default()
    }

    /// Presses an element (AXPress).
    fn press(&self, page: Page, target: &FlowElement) -> bool {
        let reference = &target.element.reference;
        self.page(&target.window) == Some(page)
            && REF.is_match(reference)
            && self
                .sh(
                    format!("{} click {}", self.agent_desktop, sh_quote(reference)),
                    b"",
                    40,
                )
                .is_some_and(|out| out.contains("\"ok\":true"))
    }

    /// Sets a text field's value (the account email only).
    fn set_email(&self, target: &FlowElement, email: &str) -> bool {
        let reference = &target.element.reference;
        self.page(&target.window) == Some(Page::Login)
            && REF.is_match(reference)
            && safe_email(email)
            && self
                .sh(
                    format!(
                        "{} set-value {} {}",
                        self.agent_desktop,
                        sh_quote(reference),
                        sh_quote(email)
                    ),
                    b"",
                    40,
                )
                .is_some_and(|out| out.contains("\"ok\":true"))
    }

    /// A unique email-labelled field on the login page. A Chrome toolbar or an
    /// unknown field is insufficient evidence for sending the address.
    fn email_field(&self, window: &FlowWindow) -> Option<FlowElement> {
        let mut fields = self
            .find(window, "textfield", None)
            .into_iter()
            .filter(|f| f.element.name.to_lowercase().contains("email"));
        let field = fields.next()?;
        fields.next().is_none().then_some(field)
    }

    /// The button that offers the email sign-in ("Continue with email" and its variants), pressed
    /// when the page shows no box yet.
    fn email_button(&self, window: &FlowWindow) -> Option<FlowElement> {
        let mut buttons = self
            .find(window, "button", None)
            .into_iter()
            .filter(|b| is_email_choice(&b.element.name));
        let button = buttons.next()?;
        buttons.next().is_none().then_some(button)
    }

    fn another_account(&self, window: &FlowWindow) -> Option<FlowElement> {
        let mut buttons = self
            .find(window, "button", Some(ANOTHER_ACCOUNT))
            .into_iter();
        let button = buttons.next()?;
        buttons.next().is_none().then_some(button)
    }

    fn snapshot_code(&self, window: &str) -> Option<String> {
        if !WINDOW_ID.is_match(window) {
            return None;
        }
        let out = self.sh(
            format!("{} snapshot --window-id {window}", self.agent_desktop),
            b"",
            40,
        )?;
        code_in(&out)
    }

    /// Quits the account's Chrome (cookies stay on disk).
    pub fn quit(&self, email: &str) {
        if let Some(pid) = self.pid(email) {
            let _ = self.sh(format!("kill -TERM {pid}; sleep 3"), b"", 20);
        }
    }

    /// When the account's claude.ai browser session ends: the session cookie's expiry, read from
    /// the profile's cookie store (its name and expiry only, never its value).
    pub fn session_end(&self, email: &str) -> Option<i64> {
        if !safe_email(email) {
            return None;
        }
        let script = format!(
            r#"D={profile}
[ -f "$D/Default/Cookies" ] || exit 0
sqlite3 "file:$D/Default/Cookies?immutable=1" "select max(expires_utc) from cookies where host_key like '%claude.ai' and name='sessionKey'"
"#,
            profile = self.profile(email)
        );
        let out = self.sh(script, b"", 20)?;
        out.trim().parse::<i64>().ok().and_then(chrome_time_ms)
    }

    fn sleep(&self) {
        std::thread::sleep(self.waits.poll);
    }

    /// Opens the authorize link in the account's profile, checks the page names this account,
    /// presses Authorize and reads the code the page shows.
    ///
    /// The link often lands on claude.ai's own login page (`?reauth=1&from=logout&returnTo=…`),
    /// which is the page a person signs in on: its email sign-in is done here, in that same
    /// window, and the link is then opened again so the authorize step can finish. A profile
    /// that is already signed in can still be sent through that page, so the login page is never
    /// taken as "signed out" on its own: only a sign-in that went through and still left the
    /// login page on screen is.
    pub fn authorize(&self, email: &str, url: &str, now_ms: impl Fn() -> i64) -> Authorize {
        let mail_secs = || now_ms() / 1000;
        let mut window = match self.open_flow(email, url) {
            Ok(window) => window,
            Err(reason) => return Authorize::Failed(reason),
        };
        let mut start = Instant::now();
        let mut check_since: Option<Instant> = None;
        let mut asked_by_mail = false;
        let mut login_page = false;
        let mut button = None;
        while start.elapsed() < self.waits.page {
            self.sleep();
            let Some(page) = self.page(&window) else {
                continue;
            };
            login_page = page == Page::Login;
            let check_now = shows_check(&self.texts(&window.id));
            if check_now {
                let since = *check_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= self.waits.check_grace {
                    return Authorize::Check;
                }
                continue;
            }
            check_since = None;
            if page == Page::Authorize {
                button = self
                    .find(&window, "button", Some("Authorize"))
                    .into_iter()
                    .next();
                if button.is_some() {
                    break;
                }
            }
            if login_page
                && !asked_by_mail
                && (self.email_field(&window).is_some() || self.email_button(&window).is_some())
            {
                asked_by_mail = true;
                match self.sign_in_by_mail_here(email, &window, &mail_secs) {
                    SignInByMail::SignedIn => {
                        window = match self.open_flow(email, url) {
                            Ok(window) => window,
                            Err(reason) => return Authorize::Failed(reason),
                        };
                        start = Instant::now();
                    }
                    SignInByMail::Check => return Authorize::Check,
                    SignInByMail::Failed(word) => return Authorize::Failed(word),
                }
            }
        }
        let Some(button) = button else {
            self.quit(email);
            return if check_since.is_some() {
                Authorize::Check
            } else if asked_by_mail && login_page {
                Authorize::SignedOut
            } else {
                Authorize::Failed("no_authorize_button")
            };
        };
        let mut who = signed_in_as(&self.texts(&window.id));
        let start = Instant::now();
        while who.is_none() && start.elapsed() < self.waits.page.min(Duration::from_secs(15)) {
            self.sleep();
            who = signed_in_as(&self.texts(&window.id));
        }
        if who.as_deref() != Some(email) {
            self.quit(email);
            return Authorize::WrongAccount(who);
        }
        if !self.press(Page::Authorize, &button) {
            self.quit(email);
            return Authorize::Failed("press_failed");
        }
        let start = Instant::now();
        let mut check_since: Option<Instant> = None;
        while start.elapsed() < self.waits.code {
            self.sleep();
            let Some(page) = self.page(&window) else {
                continue;
            };
            if shows_check(&self.texts(&window.id)) {
                let since = *check_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= self.waits.check_grace {
                    return Authorize::Check;
                }
                continue;
            }
            check_since = None;
            if matches!(page, Page::Code | Page::Authorize | Page::Other)
                && let Some(code) = self.snapshot_code(&window.id)
            {
                self.quit(email);
                return Authorize::Code(code);
            }
        }
        if check_since.is_some() {
            return Authorize::Check;
        }
        self.quit(email);
        Authorize::Failed("no_code")
    }

    /// The newest claude.ai sign-in mail's link for this account since `since_secs`, read from
    /// Mail.app inside the desktop session.
    pub fn mail_link(&self, email: &str, since_secs: i64) -> Option<String> {
        if !safe_email(email) {
            return None;
        }
        let inner = format!(
            "exec osascript - {} {} <<'AAC_MAIL_EOF'\n{MAIL_SCRIPT}\nAAC_MAIL_EOF\n",
            sh_quote(email),
            since_secs
        );
        let script = crate::hostcmd::desktop_as(&inner, 150, crate::hostcmd::Parent::Python3);
        let out = self
            .remote
            .run(self.host, &script, b"", Duration::from_secs(180))
            .ok()?;
        magic_link(&out.stdout)
    }

    /// Signs a signed-out profile in to claude.ai: enters the email, asks for the sign-in mail,
    /// reads its link from Mail.app and opens it. A check that does not pass by itself is left on
    /// screen for a person.
    pub fn sign_in_by_mail(&self, email: &str, now_secs: impl Fn() -> i64) -> SignInByMail {
        match self.open_flow(email, "https://claude.ai/login") {
            Ok(window) => self.sign_in_by_mail_here(email, &window, &now_secs),
            Err(reason) => SignInByMail::Failed(reason),
        }
    }

    /// Sign in on the authorize link's own login page, where the email box appears.
    fn sign_in_by_mail_here(
        &self,
        email: &str,
        window: &FlowWindow,
        now_secs: &dyn Fn() -> i64,
    ) -> SignInByMail {
        let start = Instant::now();
        let mut asked = false;
        let mut saw_login = false;
        let mut saw_field = false;
        let mut refused = false;
        let mut pressed = false;
        let mut left_chooser = false;
        let mut check_since: Option<Instant> = None;
        while start.elapsed() < self.waits.page && !asked {
            self.sleep();
            let Some(page) = self.page(window) else {
                continue;
            };
            if shows_check(&self.texts(&window.id)) {
                let since = *check_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= self.waits.check_grace {
                    return SignInByMail::Check;
                }
                continue;
            }
            check_since = None;
            if page == Page::Authorize && !self.find(window, "button", Some("Authorize")).is_empty()
            {
                return SignInByMail::SignedIn;
            }
            if page != Page::Login {
                continue;
            }
            saw_login = true;
            let field = self.email_field(window);
            let button = self.email_button(window);
            saw_field |= field.is_some();
            match (field, button) {
                (Some(field), Some(button)) => {
                    if self.set_email(&field, email) {
                        if !self.press(Page::Login, &button) {
                            let reason = if self.page(window) == Some(Page::Login) {
                                "email_submit_failed"
                            } else {
                                "browser_window_unproved"
                            };
                            self.quit(email);
                            return SignInByMail::Failed(reason);
                        }
                        asked = true;
                    } else {
                        refused = true;
                    }
                }
                (None, Some(choice)) if !pressed => {
                    pressed = self.press(Page::Login, &choice);
                }
                (None, None) if !left_chooser => {
                    if let Some(another) = self.another_account(window) {
                        left_chooser = self.press(Page::Login, &another);
                    }
                }
                _ => {}
            }
        }
        if !asked {
            if check_since.is_some() {
                return SignInByMail::Check;
            }
            self.quit(email);
            return SignInByMail::Failed(if !saw_login {
                "no_login_page"
            } else if saw_field {
                if refused {
                    "email_not_set"
                } else {
                    "no_continue_button"
                }
            } else {
                "no_email_box"
            });
        }
        let since = now_secs() - 30;
        let start = Instant::now();
        let mut link = None;
        while link.is_none() && start.elapsed() < self.waits.mail {
            std::thread::sleep(self.waits.poll * 4);
            link = self.mail_link(email, since);
        }
        let Some(link) = link else {
            self.quit(email);
            return SignInByMail::Failed("mail_link_missing");
        };
        let window = match self.open_flow(email, &link) {
            Ok(window) => window,
            Err(reason) => {
                self.quit(email);
                return SignInByMail::Failed(reason);
            }
        };
        drop(link);
        let start = Instant::now();
        let mut check_since: Option<Instant> = None;
        while start.elapsed() < self.waits.page {
            self.sleep();
            let Some(page) = self.page(&window) else {
                continue;
            };
            if shows_check(&self.texts(&window.id)) {
                let since = *check_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= self.waits.check_grace {
                    return SignInByMail::Check;
                }
                continue;
            }
            check_since = None;
            if matches!(page, Page::Authorize | Page::Other)
                && start.elapsed() > self.waits.poll * 4
            {
                self.quit(email);
                return SignInByMail::SignedIn;
            }
        }
        if check_since.is_some() {
            return SignInByMail::Check;
        }
        self.quit(email);
        SignInByMail::Failed("not_signed_in_after_link")
    }

    /// Opens claude.ai briefly so the account's browser session keeps sliding; returns the
    /// session's end before and after.
    pub fn visit(&self, email: &str) -> (Option<i64>, Option<i64>) {
        let before = self.session_end(email);
        if before.is_none() || !self.open(email, "https://claude.ai/new") {
            return (before, before);
        }
        std::thread::sleep(self.waits.poll * 6);
        self.quit(email);
        (before, self.session_end(email))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Os;
    use crate::remote::{Output, RemoteError, Session};
    use std::sync::Mutex;

    #[test]
    fn parsers() {
        let windows = r#"{"ok":true,"data":[
          {"id":"w-1","pid":7,"accessible":true,"bounds":{"width":1200.0}},
          {"id":"w-2","pid":7,"accessible":false,"bounds":{"width":1710.0}},
          {"id":"w-3","pid":7,"accessible":true,"bounds":{"width":1.0}},
          {"id":"w-4","pid":8,"accessible":true,"bounds":{"width":1200.0}},
          {"id":"w-5; rm","pid":7,"accessible":true,"bounds":{"width":1200.0}}]}"#;
        assert_eq!(parse_windows(windows, 7), vec!["w-1".to_owned()]);
        let found = r#"{"ok":true,"data":{"matches":[{"name":"Authorize","ref_id":"@abc123:e1"},{"name":"x","ref_id":"bad ref"}]}}"#;
        assert_eq!(
            parse_find(found),
            vec![Element {
                reference: "@abc123:e1".into(),
                name: "Authorize".into()
            }]
        );
        assert_eq!(
            signed_in_as(&[
                "Claude Code would like to connect".into(),
                "Logged in as".into(),
                "Owner@X.party.".into()
            ]),
            Some("owner@x.party".into())
        );
        assert_eq!(signed_in_as(&["nothing".into()]), None);
        let texts = r#"{"ok":true,"data":{"matches":[{"name":"Logged in as ","ref_id":null,"role":"statictext"},{"name":"A@b.com","role":"statictext"}]}}"#;
        assert_eq!(
            parse_names(texts),
            vec!["Logged in as ".to_owned(), "A@b.com".to_owned()]
        );
        assert_eq!(signed_in_as(&parse_names(texts)), Some("a@b.com".into()));
        let code = "abcdefghijABCDEFGHIJ_-12#abcdefghijABCDEFGHIJ_-12";
        assert_eq!(
            code_in(&format!("{{\"value\":\"{code}\"}}")).as_deref(),
            Some(code)
        );
        assert_eq!(
            magic_link("x <a href=3D\"https://claude.ai/magic-link#tok=\nen123&amp;x=1\">")
                .as_deref(),
            Some("https://claude.ai/magic-link#token123&x=1")
        );
        assert!(shows_check(&[
            "Verify you are human by completing the action below.".into()
        ]));
        assert!(!shows_check(&["Logged in as a@b.com".into()]));
        assert!(openable(
            "https://claude.com/cai/oauth/authorize?code=true&x=1"
        ));
        assert!(!openable("https://claude.ai/x\"><script>"));
        assert!(!openable("file:///etc/passwd"));
        assert_eq!(
            chrome_time_ms(13_440_000_000_000_000),
            Some(13_440_000_000_000 - 11_644_473_600_000)
        );
    }

    #[test]
    fn flow_pages_include_the_code_callback_and_login_under_any_path() {
        assert_eq!(flow_page(CALLBACK), Some(Page::Code));
        assert_eq!(
            flow_page("https://platform.claude.com/oauth/code/callback"),
            Some(Page::Code)
        );
        assert_eq!(
            flow_page("https://console.anthropic.com/oauth/code/callback?code=x&state=s"),
            Some(Page::Code)
        );
        assert_eq!(
            flow_page("https://platform.claude.com.evil.example/oauth/code/callback"),
            None
        );
        assert_eq!(
            flow_page("https://platform.claude.com/oauth/code/callback.evil"),
            None
        );
        assert_eq!(
            flow_page("http://platform.claude.com/oauth/code/callback"),
            None
        );
        assert!(!openable(CALLBACK));
        assert_eq!(flow_page(URL), Some(Page::Authorize));
        assert_eq!(
            flow_page("https://claude.ai/login?reauth=1"),
            Some(Page::Login)
        );
        assert_eq!(
            flow_page("https://claude.ai/cai/login?reauth=1"),
            Some(Page::Login)
        );
        assert_eq!(flow_page("https://claude.ai/login-help"), Some(Page::Other));
        assert_eq!(flow_page("https://claude.ai.example.invalid/login"), None);
        assert_eq!(flow_page("https://claude.ai/new"), Some(Page::Other));
    }

    /// A fake browser computer: answers each script by what it asks for.
    struct Fake {
        log: Mutex<Vec<String>>,
        stage: Mutex<u32>,
        page_email: &'static str,
        signed_out: bool,
        /// Text reads before the account line shows (it renders after the button).
        late_lines: Mutex<u32>,
    }

    impl Remote for Fake {
        fn run(
            &self,
            _: &Host,
            script: &Script,
            stdin: &[u8],
            _: Duration,
        ) -> Result<Output, RemoteError> {
            let Script::Sh(s) = script else {
                return Err(RemoteError::Spawn);
            };
            let ok = |stdout: &str| {
                Ok(Output {
                    code: Some(0),
                    stdout: stdout.into(),
                })
            };
            let mut stage = self.stage.lock().expect("lock");
            if s.contains("open -g -na 'Google Chrome'") {
                assert!(s.contains("--user-data-dir=\"$D\""));
                assert!(
                    !s.contains("remote-debugging"),
                    "never start Chrome with remote debugging"
                );
                assert!(
                    !s.contains("oauth/authorize"),
                    "the link travels on stdin, not in the script"
                );
                self.log
                    .lock()
                    .expect("lock")
                    .push(format!("open {}", String::from_utf8_lossy(stdin).trim()));
                *stage = 2;
                return ok("AACOPENED open.Fix001\n");
            }
            if s.contains("AACNAVIGATE") {
                *stage = 0;
                return ok("AACNAVIGATE\n");
            }
            if s.contains("AAC_AX_EOF") {
                return ok(if *stage == 2 {
                    PLACEHOLDER
                } else if *stage == 1 {
                    CALLBACK
                } else if self.signed_out {
                    "https://claude.ai/login?reauth=1"
                } else {
                    URL
                });
            }
            if s.contains("ps -axo") {
                return ok("4242\n");
            }
            if s.contains("list-windows") {
                return ok(
                    r#"{"ok":true,"data":[{"id":"w-9","pid":4242,"accessible":true,"bounds":{"width":1100.0}}]}"#,
                );
            }
            if s.contains("find --window-id w-9 --role button --name 'Authorize'") {
                return if *stage == 0 && !self.signed_out {
                    ok(r#"{"ok":true,"data":{"matches":[{"name":"Authorize","ref_id":"@s1:e4"}]}}"#)
                } else {
                    ok(r#"{"ok":true,"data":{"matches":[]}}"#)
                };
            }
            if s.contains("--name 'Continue with email'") {
                return if self.signed_out {
                    ok(
                        r#"{"ok":true,"data":{"matches":[{"name":"Continue with email","ref_id":"@s1:e5"}]}}"#,
                    )
                } else {
                    ok(r#"{"ok":true,"data":{"matches":[]}}"#)
                };
            }
            if s.contains("--role statictext") {
                let mut late = self.late_lines.lock().expect("lock");
                if *late > 0 {
                    *late -= 1;
                    return ok(
                        r#"{"ok":true,"data":{"matches":[{"name":"Claude Code","ref_id":null}]}}"#,
                    );
                }
                return ok(&format!(
                    r#"{{"ok":true,"data":{{"matches":[{{"name":"Logged in as ","ref_id":null}},{{"name":"{}","ref_id":null}}]}}}}"#,
                    self.page_email
                ));
            }
            if s.contains("click '@s1:e4'") {
                *stage = 1;
                self.log.lock().expect("lock").push("press".into());
                return ok(r#"{"ok":true}"#);
            }
            if s.contains("snapshot --window-id w-9") {
                return ok(if *stage == 1 {
                    r#"{"value":"abcdefghijABCDEFGHIJ1234#abcdefghijABCDEFGHIJ1234"}"#
                } else {
                    "{}"
                });
            }
            if s.contains("kill -TERM 4242") {
                self.log.lock().expect("lock").push("quit".into());
                return ok("");
            }
            ok("")
        }
        fn start(&self, _: &Host, _: &Script, _: bool) -> Result<Box<dyn Session>, RemoteError> {
            Err(RemoteError::Spawn)
        }
    }

    fn mac() -> Host {
        Host {
            name: "mac".into(),
            os: Os::Mac,
            ssh: Some("test-mac".into()),
            claude: None,
        }
    }

    fn fast(b: &mut Browser) {
        b.waits = Waits {
            poll: Duration::from_millis(1),
            page: Duration::from_millis(200),
            check_grace: Duration::from_millis(50),
            code: Duration::from_millis(200),
            mail: Duration::from_millis(50),
        };
    }

    const URL: &str = "https://claude.com/cai/oauth/authorize?code=true&state=s";
    /// Where the window lands after Authorize: Claude Code's manual redirect page
    /// (`MANUAL_REDIRECT_URL` in the installed CLI), the page that shows the code.
    const CALLBACK: &str =
        "https://platform.claude.com/oauth/code/callback?code=abcdefghijABCDEFGHIJ1234&state=s";
    const PLACEHOLDER: &str = "file:///fixture/.ccs/claude-renew/run/open.Fix001.html";

    #[test]
    fn authorize_presses_and_reads_the_code_for_the_right_account() {
        let fake = Fake {
            log: Mutex::new(vec![]),
            stage: Mutex::new(0),
            page_email: "a@b.com",
            signed_out: false,
            late_lines: Mutex::new(0),
        };
        let host = mac();
        let mut b = Browser::new(
            &fake,
            &host,
            "~/.ccs/claude-signin/chrome-plain",
            "/opt/homebrew/bin/agent-desktop",
        );
        fast(&mut b);
        assert_eq!(
            b.authorize("a@b.com", URL, || 0),
            Authorize::Code("abcdefghijABCDEFGHIJ1234#abcdefghijABCDEFGHIJ1234".into())
        );
        let log = fake.log.lock().expect("lock").clone();
        assert_eq!(
            log,
            vec![format!("open {URL}"), "press".into(), "quit".into()]
        );
    }

    #[test]
    fn authorize_refuses_another_account() {
        let host = mac();
        let wrong = Fake {
            log: Mutex::new(vec![]),
            stage: Mutex::new(0),
            page_email: "other@b.com",
            signed_out: false,
            late_lines: Mutex::new(0),
        };
        let mut b = Browser::new(&wrong, &host, "~/p", "/ad");
        fast(&mut b);
        assert_eq!(
            b.authorize("a@b.com", URL, || 0),
            Authorize::WrongAccount(Some("other@b.com".into()))
        );
        assert!(
            !wrong
                .log
                .lock()
                .expect("lock")
                .contains(&"press".to_owned())
        );
        assert_eq!(
            b.authorize("a@b.com", "https://evil.example/x", || 0),
            Authorize::Failed("browser_open_failed")
        );
    }

    /// A fake computer showing one modelled claude.ai sign-in page: its text fields and buttons by
    /// accessible name, what pressing a button reveals (a page that asks "Continue with email"
    /// before it shows the field), and whether the page refuses a value.
    struct Login {
        log: Mutex<Vec<String>>,
        fields: Mutex<Vec<&'static str>>,
        buttons: Mutex<Vec<&'static str>>,
        /// The press that reveals the field: the button's name and the fields it shows.
        reveal: Option<(&'static str, Vec<&'static str>)>,
        reveal_buttons: Option<Vec<&'static str>>,
        lands_on: Option<&'static str>,
        refuse_set: bool,
        /// Whether the mailed link signed this profile in (the app answers on the flow page).
        signed_in: Mutex<bool>,
        /// A flow page that still asks to sign in after the mail link signed the profile in.
        flow_still_login: bool,
        other_login_window: bool,
        pending_url: Mutex<Option<String>>,
        page: Mutex<String>,
        foreign_after_fill: bool,
        /// The mailed link's window never shows its placeholder, so it cannot be proved.
        fail_link_open: bool,
    }

    impl Login {
        fn new(
            fields: Vec<&'static str>,
            buttons: Vec<&'static str>,
            reveal: Option<(&'static str, Vec<&'static str>)>,
        ) -> Self {
            Login {
                log: Mutex::new(vec![]),
                fields: Mutex::new(fields),
                buttons: Mutex::new(buttons),
                reveal,
                reveal_buttons: None,
                lands_on: None,
                refuse_set: false,
                signed_in: Mutex::new(false),
                flow_still_login: false,
                other_login_window: false,
                fail_link_open: false,
                pending_url: Mutex::new(None),
                page: Mutex::new(String::new()),
                foreign_after_fill: false,
            }
        }

        fn logged(&self) -> Vec<String> {
            self.log.lock().expect("lock").clone()
        }
    }

    /// The `--name '<name>' --exact` a `find` asked for, if any.
    fn asked_name(script: &str) -> Option<&str> {
        script
            .split("--name '")
            .nth(1)
            .and_then(|rest| rest.split('\'').next())
    }

    /// `agent-desktop find`'s answer for the names, in order, each with a ref for pressing.
    fn matches(names: &[&'static str]) -> String {
        let items: Vec<String> = names
            .iter()
            .enumerate()
            .map(|(i, name)| format!(r#"{{"name":"{name}","ref_id":"@s1:e{}"}}"#, i + 1))
            .collect();
        format!(
            r#"{{"ok":true,"data":{{"matches":[{}]}}}}"#,
            items.join(",")
        )
    }

    impl Remote for Login {
        fn run(
            &self,
            _: &Host,
            script: &Script,
            stdin: &[u8],
            _: Duration,
        ) -> Result<Output, RemoteError> {
            let Script::Sh(s) = script else {
                return Err(RemoteError::Spawn);
            };
            let ok = |stdout: &str| {
                Ok(Output {
                    code: Some(0),
                    stdout: stdout.into(),
                })
            };
            if s.contains("open -g -na 'Google Chrome'") {
                let url = String::from_utf8_lossy(stdin).trim().to_owned();
                self.log.lock().expect("lock").push(format!("open {url}"));
                *self.pending_url.lock().expect("lock") = Some(url);
                return ok("AACOPENED open.Fix001\n");
            }
            if s.contains("AACNAVIGATE") {
                let url = self
                    .pending_url
                    .lock()
                    .expect("lock")
                    .take()
                    .expect("launched");
                let mut page = self.page.lock().expect("lock");
                if url.contains("magic-link") {
                    *self.signed_in.lock().expect("lock") = true;
                    self.fields.lock().expect("lock").clear();
                    self.buttons.lock().expect("lock").clear();
                    *page = "https://claude.ai/new".into();
                } else if url.contains("oauth/authorize") && *self.signed_in.lock().expect("lock") {
                    *self.fields.lock().expect("lock") = vec![];
                    if self.flow_still_login {
                        *self.buttons.lock().expect("lock") = vec!["Continue with email"];
                        *page = "https://claude.ai/login?reauth=1".into();
                    } else {
                        *self.buttons.lock().expect("lock") = vec!["Authorize"];
                        *page = url;
                    }
                } else {
                    *page = self
                        .lands_on
                        .unwrap_or("https://claude.ai/login?reauth=1")
                        .into();
                }
                return ok("AACNAVIGATE\n");
            }
            if s.contains("AAC_AX_EOF") {
                let pending = self.pending_url.lock().expect("lock").clone();
                return if self.other_login_window && s.contains(" - 4242 10 ") {
                    ok("https://claude.ai/login")
                } else if pending.is_some()
                    && !(self.fail_link_open
                        && pending.as_deref().is_some_and(|u| u.contains("magic-link")))
                {
                    ok(PLACEHOLDER)
                } else {
                    ok(&self.page.lock().expect("lock"))
                };
            }
            if s.contains("ps -axo") {
                return ok("4242\n");
            }
            if self.other_login_window && s.contains("list-windows") {
                return ok(r#"{"ok":true,"data":[
                    {"id":"w-9","pid":4242,"accessible":true,"bounds":{"width":1100}},
                    {"id":"w-10","pid":4242,"accessible":true,"bounds":{"width":1100}}
                ]}"#);
            }
            if self.other_login_window && s.contains("--window-id w-9") {
                return if s.contains("--role statictext") {
                    ok(&matches(&["Verify you are human"]))
                } else {
                    ok(&matches(&[]))
                };
            }
            if self.other_login_window && s.contains("AAC_MAIL_EOF") {
                return ok("");
            }
            if s.contains("list-windows") {
                return ok(
                    r#"{"ok":true,"data":[{"id":"w-9","pid":4242,"accessible":true,"bounds":{"width":1100.0}}]}"#,
                );
            }
            if s.contains("AAC_MAIL_EOF") {
                let since: i64 = s
                    .split("exec osascript - ")
                    .nth(1)
                    .and_then(|rest| rest.split(' ').nth(1))
                    .and_then(|n| n.trim().parse().ok())
                    .unwrap_or(0);
                if since > 4_000_000_000 {
                    return ok("");
                }
                return ok("<a href=3D\"https://claude.ai/magic-link#token123\">sign in</a>\n");
            }
            if s.contains("--role textfield") {
                let fields = self.fields.lock().expect("lock").clone();
                let wanted = asked_name(s);
                let shown: Vec<&'static str> = fields
                    .into_iter()
                    .filter(|f| wanted.is_none_or(|w| w == *f))
                    .collect();
                return ok(&matches(&shown));
            }
            if s.contains("--role button") {
                let buttons = self.buttons.lock().expect("lock").clone();
                let wanted = asked_name(s);
                let shown: Vec<String> = buttons
                    .into_iter()
                    .enumerate()
                    .filter(|(_, b)| wanted.is_none_or(|w| w == *b))
                    .map(|(i, name)| format!(r#"{{"name":"{name}","ref_id":"@s1:e{}"}}"#, i + 1))
                    .collect();
                return ok(&format!(
                    r#"{{"ok":true,"data":{{"matches":[{}]}}}}"#,
                    shown.join(",")
                ));
            }
            if s.contains("--role statictext") {
                return if *self.signed_in.lock().expect("lock") {
                    ok(&matches(&["Logged in as ", "a@b.com"]))
                } else {
                    ok(&matches(&["Sign in to Claude"]))
                };
            }
            if let Some(rest) = s.split("click '@s1:e").nth(1) {
                let index: usize = rest
                    .split('\'')
                    .next()
                    .and_then(|n| n.parse().ok())
                    .expect("a ref this fake handed out");
                let pressed = {
                    let buttons = self.buttons.lock().expect("lock");
                    buttons[index - 1]
                };
                self.log
                    .lock()
                    .expect("lock")
                    .push(format!("press {pressed}"));
                if let Some((reveals, fields)) = &self.reveal
                    && *reveals == pressed
                {
                    *self.fields.lock().expect("lock") = fields.clone();
                    if let Some(buttons) = &self.reveal_buttons {
                        *self.buttons.lock().expect("lock") = buttons.clone();
                    }
                }
                if pressed == "Authorize" {
                    *self.page.lock().expect("lock") = CALLBACK.into();
                }
                return ok(r#"{"ok":true}"#);
            }
            if s.contains("set-value") {
                if self.refuse_set {
                    return ok(r#"{"ok":false}"#);
                }
                self.log.lock().expect("lock").push("set-value".into());
                if self.foreign_after_fill {
                    *self.page.lock().expect("lock") =
                        "https://claude.ai.example.invalid/login".into();
                }
                return ok(r#"{"ok":true}"#);
            }
            if s.contains("snapshot") {
                return if *self.signed_in.lock().expect("lock") {
                    ok(r#"{"value":"abcdefghijABCDEFGHIJ1234#abcdefghijABCDEFGHIJ1234"}"#)
                } else {
                    ok("{}")
                };
            }
            if s.contains("kill -TERM 4242") {
                self.log.lock().expect("lock").push("quit".into());
                return ok("");
            }
            ok("")
        }
        fn start(&self, _: &Host, _: &Script, _: bool) -> Result<Box<dyn Session>, RemoteError> {
            Err(RemoteError::Spawn)
        }
    }

    fn login_browser(fake: &Login) -> Browser<'_> {
        let host = Box::leak(Box::new(mac()));
        let mut b = Browser::new(fake, host, "~/.ccs/claude-signin/chrome-plain", "/ad");
        fast(&mut b);
        b
    }

    #[test]
    fn sign_in_by_mail_fills_a_field_whose_name_is_not_exactly_email() {
        let fake = Login::new(
            vec!["Email address"],
            vec!["Continue with Google", "Continue with email"],
            None,
        );
        let b = login_browser(&fake);
        assert_eq!(b.sign_in_by_mail("a@b.com", || 0), SignInByMail::SignedIn);
        let log = fake.logged();
        assert!(log.contains(&"set-value".to_owned()), "{log:?}");
        assert!(
            log.contains(&"press Continue with email".to_owned()),
            "{log:?}"
        );
        assert_eq!(log.last(), Some(&"quit".to_owned()));
    }

    #[test]
    fn sign_in_by_mail_asks_the_page_to_show_the_email_field() {
        let fake = Login::new(
            vec![],
            vec!["Continue with Google", "Continue with email"],
            Some(("Continue with email", vec!["Email"])),
        );
        let b = login_browser(&fake);
        assert_eq!(b.sign_in_by_mail("a@b.com", || 0), SignInByMail::SignedIn);
        let log = fake.logged();
        let pressed = log
            .iter()
            .position(|l| l == "press Continue with email")
            .expect("the choice is pressed");
        let filled = log
            .iter()
            .position(|l| l == "set-value")
            .expect("the field is filled");
        assert!(pressed < filled, "press first, then fill: {log:?}");
    }

    fn fixture_view(view: &str) -> (Vec<&'static str>, Vec<&'static str>) {
        let page: serde_json::Value = serde_json::from_str(include_str!(
            "../tests/fixtures/claude-login-page-2026-12-03.json"
        ))
        .expect("fixture json");
        let names = |role: &str| -> Vec<&'static str> {
            page["views"][view]["accessible"][role]
                .as_array()
                .expect("fixture role")
                .iter()
                .map(|name| {
                    &*Box::leak(
                        name.as_str()
                            .expect("fixture name")
                            .to_owned()
                            .into_boxed_str(),
                    )
                })
                .collect()
        };
        (names("textfield"), names("button"))
    }

    fn account_chooser_login() -> Login {
        let (fields, buttons) = fixture_view("account_chooser");
        let (after_fields, after_buttons) = fixture_view("after_use_another_account");
        let mut fake = Login::new(fields, buttons, Some(("Use another account", after_fields)));
        fake.reveal_buttons = Some(after_buttons);
        fake
    }

    #[test]
    fn sign_in_by_mail_fills_the_current_fresh_login_page() {
        let (fields, buttons) = fixture_view("fresh_profile");
        let fake = Login::new(fields, buttons, None);
        let b = login_browser(&fake);
        assert_eq!(b.sign_in_by_mail("a@b.com", || 0), SignInByMail::SignedIn);
        let log = fake.logged();
        assert!(log.contains(&"set-value".to_owned()), "{log:?}");
        assert!(
            log.contains(&"press Continue with email".to_owned()),
            "{log:?}"
        );
    }

    #[test]
    fn sign_in_by_mail_leaves_the_account_chooser_through_use_another_account() {
        let fake = account_chooser_login();
        let b = login_browser(&fake);
        assert_eq!(b.sign_in_by_mail("a@b.com", || 0), SignInByMail::SignedIn);
        let log = fake.logged();
        let left = log
            .iter()
            .position(|l| l == "press Use another account")
            .expect("the chooser is left");
        let filled = log
            .iter()
            .position(|l| l == "set-value")
            .expect("the field is filled");
        assert!(left < filled, "{log:?}");
        assert!(
            log.iter()
                .filter(|l| l.starts_with("press "))
                .all(|l| l == "press Use another account" || l == "press Continue with email"),
            "{log:?}"
        );
    }

    #[test]
    fn sign_in_by_mail_never_takes_an_account_row_for_the_email_choice() {
        let fake = account_chooser_login();
        *fake.buttons.lock().expect("lock") = vec![
            "Use another account",
            "Fixture Person myemail@example.invalid",
            "Remove myemail@example.invalid from this device",
        ];
        let b = login_browser(&fake);
        assert_eq!(b.sign_in_by_mail("a@b.com", || 0), SignInByMail::SignedIn);
        let log = fake.logged();
        assert!(!log.iter().any(|l| l.contains("myemail@")), "{log:?}");
    }

    #[test]
    fn sign_in_by_mail_names_a_chooser_that_never_shows_the_box() {
        let mut fake = account_chooser_login();
        fake.reveal = None;
        let b = login_browser(&fake);
        assert_eq!(
            b.sign_in_by_mail("a@b.com", || 0),
            SignInByMail::Failed("no_email_box")
        );
        let log = fake.logged();
        assert_eq!(
            log.iter()
                .filter(|l| *l == "press Use another account")
                .count(),
            1,
            "{log:?}"
        );
    }

    #[test]
    fn sign_in_by_mail_says_the_login_page_never_showed() {
        let (fields, buttons) = fixture_view("fresh_profile");
        let mut fake = Login::new(fields, buttons, None);
        fake.lands_on = Some("https://claude.ai/new");
        let b = login_browser(&fake);
        assert_eq!(
            b.sign_in_by_mail("a@b.com", || 0),
            SignInByMail::Failed("no_login_page")
        );
        assert!(!fake.logged().contains(&"set-value".to_owned()));
    }

    #[test]
    fn sign_in_by_mail_says_which_step_was_missing() {
        let fake = Login::new(vec!["Email"], vec![], None);
        let b = login_browser(&fake);
        assert_eq!(
            b.sign_in_by_mail("a@b.com", || 0),
            SignInByMail::Failed("no_continue_button")
        );

        let fake = Login::new(vec![], vec!["Continue with Google"], None);
        let b = login_browser(&fake);
        assert_eq!(
            b.sign_in_by_mail("a@b.com", || 0),
            SignInByMail::Failed("no_email_box")
        );

        let mut fake = Login::new(vec!["Email"], vec!["Continue with email"], None);
        fake.refuse_set = true;
        let b = login_browser(&fake);
        assert_eq!(
            b.sign_in_by_mail("a@b.com", || 0),
            SignInByMail::Failed("email_not_set")
        );
    }

    #[test]
    fn authorize_signs_the_flow_page_in_by_mail_then_presses_authorize() {
        let fake = Login::new(
            vec![],
            vec!["Continue with Google", "Continue with email"],
            Some(("Continue with email", vec!["Email"])),
        );
        let b = login_browser(&fake);
        assert_eq!(
            b.authorize("a@b.com", URL, || 0),
            Authorize::Code("abcdefghijABCDEFGHIJ1234#abcdefghijABCDEFGHIJ1234".into())
        );
        let log = fake.logged();
        let asked = log
            .iter()
            .position(|l| l == "press Continue with email")
            .expect("the email choice is pressed on the flow page");
        let filled = log
            .iter()
            .position(|l| l == "set-value")
            .expect("the address is entered on the flow page");
        let linked = log
            .iter()
            .position(|l| l.contains("magic-link"))
            .expect("the mailed link is opened");
        assert_eq!(
            log.iter().filter(|l| *l == &format!("open {URL}")).count(),
            2,
            "the flow link is opened again: {log:?}"
        );
        let again = log
            .iter()
            .rposition(|l| *l == format!("open {URL}"))
            .expect("the flow link is opened again");
        let pressed = log
            .iter()
            .position(|l| l == "press Authorize")
            .expect("Authorize is pressed");
        assert!(
            asked < filled && filled < linked && linked < again && again < pressed,
            "{log:?}"
        );
    }

    #[test]
    fn authorize_never_fills_another_windows_email_field_during_a_check() {
        let mut fake = Login::new(vec!["Email"], vec!["Continue with email"], None);
        fake.other_login_window = true;
        let browser = login_browser(&fake);

        assert_eq!(
            browser.authorize("a@example.invalid", URL, || 0),
            Authorize::Check
        );
        let actions = fake.logged();
        assert!(
            !actions
                .iter()
                .any(|action| action == "set-value" || action.starts_with("press "))
        );
    }

    #[test]
    fn mail_submit_rechecks_the_bound_documents_origin_after_filling() {
        let mut fake = Login::new(vec!["Email"], vec!["Continue with email"], None);
        fake.foreign_after_fill = true;
        let browser = login_browser(&fake);

        assert_eq!(
            browser.sign_in_by_mail("a@example.invalid", || 0),
            SignInByMail::Failed("browser_window_unproved")
        );
        let actions = fake.logged();
        assert!(actions.iter().any(|action| action == "set-value"));
        assert!(!actions.iter().any(|action| action.starts_with("press ")));
        assert_eq!(actions.last(), Some(&"quit".to_owned()), "{actions:?}");
    }

    #[test]
    fn mail_sign_in_quits_chrome_when_the_mailed_link_cannot_be_shown() {
        let mut fake = Login::new(vec!["Email"], vec!["Continue with email"], None);
        fake.fail_link_open = true;
        let browser = login_browser(&fake);

        assert_eq!(
            browser.sign_in_by_mail("a@example.invalid", || 0),
            SignInByMail::Failed("browser_window_unproved")
        );
        let actions = fake.logged();
        assert!(
            actions.iter().any(|action| action == "set-value"),
            "{actions:?}"
        );
        assert_eq!(actions.last(), Some(&"quit".to_owned()), "{actions:?}");
    }

    #[test]
    fn authorize_searches_the_mail_with_a_seconds_clock() {
        let fake = Login::new(
            vec![],
            vec!["Continue with email"],
            Some(("Continue with email", vec!["Email"])),
        );
        let b = login_browser(&fake);
        assert_eq!(
            b.authorize("a@b.com", URL, || 1_700_000_000_000),
            Authorize::Code("abcdefghijABCDEFGHIJ1234#abcdefghijABCDEFGHIJ1234".into())
        );
    }

    #[test]
    fn authorize_reports_signed_out_when_the_sign_in_leaves_the_login_page() {
        let mut fake = Login::new(
            vec![],
            vec!["Continue with email"],
            Some(("Continue with email", vec!["Email"])),
        );
        fake.flow_still_login = true;
        let b = login_browser(&fake);
        assert_eq!(b.authorize("a@b.com", URL, || 0), Authorize::SignedOut);
        let log = fake.logged();
        assert!(log.contains(&"set-value".to_owned()), "{log:?}");
        assert!(!log.iter().any(|l| l == "press Authorize"), "{log:?}");
    }

    #[test]
    fn authorize_waits_for_the_account_line_that_renders_after_the_button() {
        let fake = Fake {
            log: Mutex::new(vec![]),
            stage: Mutex::new(0),
            page_email: "a@b.com",
            signed_out: false,
            late_lines: Mutex::new(3),
        };
        let host = mac();
        let mut b = Browser::new(&fake, &host, "~/p", "/ad");
        fast(&mut b);
        assert_eq!(
            b.authorize("a@b.com", URL, || 0),
            Authorize::Code("abcdefghijABCDEFGHIJ1234#abcdefghijABCDEFGHIJ1234".into())
        );
    }
}
