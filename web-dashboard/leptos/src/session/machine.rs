//! The frame's sign-in state machine, ported from `public/frame-session.mjs`. Every state, word and guard that the JS
//! module decided is here, as plain Rust: the transitions are synchronous and take the server's answer as an argument,
//! so the whole machine runs on the host (its tests are frame-session.test.mjs's, by name). The wasm half in
//! `mod.rs` only makes the calls and hands their answers in; the clock, the display clock, storage and the view's
//! sink are injected.

#[cfg(test)]
use std::cell::RefCell;
#[cfg(test)]
use std::collections::BTreeMap;
use std::rc::Rc;

use serde_json::{Value, json};

use super::SessionView;
use super::words::{self, Banner, Strength as WordStrength, Transport};

/// One key's value in the browser's storage.
pub type Reader = Rc<dyn Fn(&str) -> Option<String>>;
pub type Writer = Rc<dyn Fn(&str, &str)>;
pub type Remover = Rc<dyn Fn(&str)>;

/// The browser's own storage (localStorage), as the sign-in reads and writes it.
#[derive(Clone)]
pub struct Store {
    get: Reader,
    set: Writer,
    remove: Remover,
}

impl Store {
    /// A storage made of its three calls (the browser's own, in `mod.rs`).
    pub fn new(get: Reader, set: Writer, remove: Remover) -> Store {
        Store { get, set, remove }
    }

    /// A storage in memory, with the map it writes to (tests).
    #[cfg(test)]
    pub fn memory() -> (Store, Rc<RefCell<BTreeMap<String, String>>>) {
        let data: Rc<RefCell<BTreeMap<String, String>>> = Rc::new(RefCell::new(BTreeMap::new()));
        let (g, s, r) = (data.clone(), data.clone(), data.clone());
        let store = Store {
            get: Rc::new(move |key: &str| g.borrow().get(key).cloned()),
            set: Rc::new(move |key: &str, value: &str| {
                s.borrow_mut().insert(key.to_string(), value.to_string());
            }),
            remove: Rc::new(move |key: &str| {
                r.borrow_mut().remove(key);
            }),
        };
        (store, data)
    }

    /// No storage at all (a private window that refuses it): reads find nothing, writes are dropped.
    pub fn none() -> Store {
        Store {
            get: Rc::new(|_| None),
            set: Rc::new(|_, _| {}),
            remove: Rc::new(|_| {}),
        }
    }
}

/// What the machine is given from outside: the clock, the display clock and storage.
#[derive(Clone)]
pub struct Env {
    pub now: Rc<dyn Fn() -> f64>,
    /// "3:05 PM" for a moment, in the device's own words.
    pub clock: Rc<dyn Fn(f64) -> String>,
    pub store: Store,
    /// Every view the machine publishes.
    pub publish: Rc<dyn Fn(&SessionView)>,
}

/// The fields a transition may set on the view it publishes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extras {
    pub message: Option<String>,
    pub message_sub: Option<String>,
    pub notice: bool,
    pub field: Option<String>,
    pub banner_title: Option<String>,
    pub banner_body: Option<String>,
    pub banner_strong: Option<String>,
    pub retry_seconds: Option<f64>,
    pub offline_title: Option<String>,
    pub offline_strong: Option<String>,
    pub offline_body: Option<String>,
    pub offline_meta: Option<String>,
    pub strength: Option<WordStrength>,
    pub fresh: bool,
}

/// A refused request: the status, the payload and the limiter headers, which the words need.
#[derive(Clone, Debug, Default)]
pub struct Refused {
    pub status: Option<u16>,
    pub network: bool,
    pub payload: Option<Value>,
    pub headers: Vec<(String, String)>,
}

impl Refused {
    pub fn code(&self) -> Option<&str> {
        self.payload.as_ref()?.get("code")?.as_str()
    }

    fn error_text(&self) -> String {
        self.payload
            .as_ref()
            .and_then(|p| p.get("error"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    }

    fn payload_u32(&self, key: &str) -> Option<u32> {
        let n = self.payload.as_ref()?.get(key)?.as_f64()?;
        (n >= 0.0 && n.fract() == 0.0 && n <= u32::MAX as f64).then_some(n as u32)
    }

    fn payload_seconds(&self, key: &str) -> Option<u32> {
        let n = self.payload.as_ref()?.get(key)?.as_f64()?;
        (n.is_finite() && n > 0.0).then_some(n.ceil() as u32)
    }

    /// Tries left: the answer's `triesLeft`, else the limiter's RateLimit-Remaining header.
    pub fn tries_left(&self) -> Option<u32> {
        self.payload_u32("triesLeft")
            .or_else(|| words::tries_left(&self.headers))
    }
}

/// An HTTP date (Retry-After's other form) as a moment. The page reads it with the browser's own Date; the host
/// tests have no Date and the parser finds nothing, so no word invents one.
#[cfg(target_arch = "wasm32")]
fn parse_date(text: &str) -> Option<f64> {
    let at = js_sys::Date::parse(text);
    at.is_finite().then_some(at)
}

#[cfg(not(target_arch = "wasm32"))]
fn parse_date(_: &str) -> Option<f64> {
    None
}

/// The outcome of Sign out: `ok` false keeps this browser signed in, and `failure` says why. On success `page` is the
/// signed-out page to show (the caller re-reads the check before drawing it, so its note is the current one).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SignOut {
    pub ok: bool,
    pub failure: Option<Banner>,
    pub page: Option<Extras>,
}

pub struct Core {
    env: Env,
    host: String,
    transport: Transport,
    pub view: SessionView,
    setup_form: bool,
    code_required: bool,
    auth_check: Option<Value>,
    username: String,
    pub busy: bool,
    pub checking: bool,
    nonce: u64,
    session_hours: i64,
}

impl Core {
    pub fn new(env: Env, host: String, transport: Transport) -> Core {
        let session_hours = (env.store.get)(words::LIFETIME_KEY)
            .and_then(|v| v.parse::<i64>().ok())
            .filter(|h| *h > 0)
            .unwrap_or(0);
        let view = SessionView {
            state: "loading".into(),
            host: host.clone(),
            ..Default::default()
        };
        Core {
            env,
            host,
            transport,
            view,
            setup_form: false,
            code_required: false,
            auth_check: None,
            username: String::new(),
            busy: false,
            checking: false,
            nonce: 0,
            session_hours,
        }
    }

    // ---------------------------------------------------------------- publishing
    /// One view, built from the state right now: the transport note follows the latest check, as the JS module's did.
    fn publish(&mut self, signed_in: bool, state: &str, extra: Extras) {
        let note = words::transport_note(self.transport, self.auth_check.as_ref());
        let view = SessionView {
            signed_in,
            state: state.to_string(),
            host: self.host.clone(),
            username: self.username.clone(),
            transport_note: Some(note.to_string()),
            session_hours: Some(self.session_hours as f64),
            setup_form: self.setup_form,
            code_required: self.code_required,
            busy: self.busy,
            nonce: self.nonce,
            message: extra.message,
            message_sub: extra.message_sub,
            notice: extra.notice,
            field: extra.field,
            banner_title: extra.banner_title,
            banner_body: extra.banner_body,
            banner_strong: extra.banner_strong,
            retry_seconds: extra.retry_seconds,
            offline_title: extra.offline_title,
            offline_strong: extra.offline_strong,
            offline_body: extra.offline_body,
            offline_meta: extra.offline_meta,
            strength: extra.strength.map(|s| super::Strength {
                pct: s.pct,
                word: s.word,
                hint: s.hint,
                matches: s.matches,
            }),
            fresh: extra.fresh,
        };
        self.view = view.clone();
        (self.env.publish)(&view);
    }

    /// The note under the form as it is now (a sign-out re-checks it, so a trust change shows at once).
    pub fn transport_note(&self) -> String {
        words::transport_note(self.transport, self.auth_check.as_ref()).to_string()
    }

    pub fn auth_check(&self) -> Option<&Value> {
        self.auth_check.as_ref()
    }

    /// The check's answer, kept for the dashboard controller and the note.
    pub fn set_auth_check(&mut self, check: Option<Value>) {
        self.auth_check = check;
    }

    fn now(&self) -> f64 {
        (self.env.now)()
    }

    // ---------------------------------------------------------------- storage
    fn remember_sign_in(&mut self) {
        let now = self.now() as i64;
        (self.env.store.set)(words::SESSION_KEY, &now.to_string());
        (self.env.store.set)(words::SEEN_KEY, &now.to_string());
    }

    fn forget_sign_in(&mut self) {
        for key in [
            words::SESSION_KEY,
            words::SEEN_KEY,
            words::ANALYTICS_SAVED_KEY,
        ] {
            (self.env.store.remove)(key);
        }
    }

    fn last_seen(&self) -> Option<f64> {
        let read = |key: &str| {
            (self.env.store.get)(key)
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|n| n.is_finite() && *n > 0.0)
        };
        read(words::SEEN_KEY).or_else(|| read(words::SESSION_KEY))
    }

    /// How long a remembered sign-in lasts, from the server's lifetime in hours.
    pub(super) fn learn_session_hours(&mut self, hours: i64) {
        if hours <= 0 {
            return;
        }
        self.session_hours = hours;
        (self.env.store.set)(words::LIFETIME_KEY, &hours.to_string());
    }

    // ---------------------------------------------------------------- the launch check
    /// Starts a check; false when one is already out.
    pub fn begin_check(&mut self) -> bool {
        if self.checking {
            return false;
        }
        self.checking = true;
        true
    }

    /// GET /api/auth/setup: the remembered lifetime and whether the setup form exists.
    pub fn apply_setup(&mut self, setup: Option<Value>) {
        let Some(setup) = setup else {
            return;
        };
        if let Some(hours) = setup.get("sessionTimeoutHours").and_then(Value::as_u64) {
            self.learn_session_hours(hours as i64);
        }
        self.setup_form = setup
            .get("setupCodeRequired")
            .is_some_and(|v| v.is_boolean());
        self.code_required = setup.get("setupCodeRequired").and_then(Value::as_bool) == Some(true);
    }

    /// GET /api/auth/check's answer: signed in, setup, an ended session, or nobody yet.
    pub fn answer_check(&mut self, result: Result<Value, Refused>) {
        self.checking = false;
        match result {
            Ok(status) => {
                self.username = status
                    .get("username")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                self.auth_check = Some(status.clone());
                if status.get("authenticated").and_then(Value::as_bool) == Some(true)
                    || status.get("authRequired").and_then(Value::as_bool) == Some(false)
                {
                    self.publish(true, "default", Extras::default());
                } else if status.get("accessMode").and_then(Value::as_str) == Some("setup") {
                    self.show_setup(Extras::default());
                } else if status.get("signedOutReason").and_then(Value::as_str) == Some("revoked") {
                    self.ended(Some("revoked"));
                } else {
                    let reason =
                        words::ended_reason(self.last_seen(), self.session_hours, self.now());
                    match reason {
                        Some(reason) => self.ended(Some(reason)),
                        None => self.publish(false, "default", Extras::default()),
                    }
                }
            }
            Err(error) => {
                if error.network || error.status.is_some_and(|s| s >= 500) {
                    self.go_offline();
                } else {
                    self.publish(
                        false,
                        "default",
                        Extras {
                            message: Some(
                                "Unable to connect to AI Account Center. Try refreshing this page."
                                    .into(),
                            ),
                            ..Default::default()
                        },
                    );
                }
            }
        }
    }

    /// Check again, without the launch: only a signed-out, idle page asks.
    pub fn recheck_needed(&self) -> bool {
        !self.view.signed_in && !self.busy
    }

    // ---------------------------------------------------------------- the states
    /// The first-run form, or the command to set sign-in up on the server.
    pub fn show_setup(&mut self, extra: Extras) {
        if self.setup_form {
            let mut strength = words::strength("");
            if let Some(given) = extra.strength.clone() {
                strength = given;
            }
            self.publish(
                false,
                "setup",
                Extras {
                    strength: Some(strength),
                    ..extra
                },
            );
        } else {
            self.publish(
                false,
                "setup",
                Extras {
                    banner_title: Some("Set up sign-in on the server".into()),
                    banner_body: Some(
                        "Run ai-account-center dashboard auth setup on the dashboard host, then check again here."
                            .into(),
                    ),
                    ..extra
                },
            );
        }
    }

    fn go_offline(&mut self) {
        let words = words::offline_view(&self.host, self.now(), &*self.env.clock);
        self.publish(
            false,
            "offline",
            Extras {
                message: Some(
                    "Unable to connect to AI Account Center. Try refreshing this page.".into(),
                ),
                offline_title: Some(words.title),
                offline_strong: Some(words.strong),
                offline_body: Some(words.body),
                offline_meta: Some(words.meta),
                ..Default::default()
            },
        );
    }

    /// The signed-out page after a sign-out or an ended session. The caller re-reads the check afterwards and
    /// publishes again if the transport note changed (`mod.rs`).
    pub fn show_signed_out(&mut self, state: &str, extra: Extras) {
        self.publish(false, state, extra);
    }

    /// The server no longer knows this browser's session: say whether it ran out, ended early or was revoked.
    pub fn ended(&mut self, reason: Option<&str>) {
        let extras = self.ended_parts(reason);
        self.show_signed_out("expired", extras);
    }

    /// The signed-out page's fields, for a caller that re-reads the check before drawing it.
    pub fn signed_out_parts(&mut self) -> Extras {
        self.forget_sign_in();
        Extras {
            notice: true,
            message: Some("Signed out.".into()),
            ..Default::default()
        }
    }

    /// The ended session's fields (the banner and the forgotten marks), for the same re-check.
    pub fn ended_parts(&mut self, reason: Option<&str>) -> Extras {
        let reason = match reason {
            Some(r) => r.to_string(),
            None => words::ended_reason(self.last_seen(), self.session_hours, self.now())
                .unwrap_or("ended")
                .to_string(),
        };
        self.forget_sign_in();
        let banner = words::expired_banner(&reason, self.session_hours);
        Extras {
            banner_title: Some(banner.title),
            banner_body: Some(banner.body),
            ..Default::default()
        }
    }

    /// The limited state's countdown ran out.
    pub fn limit_over(&mut self) {
        if !self.view.signed_in && !self.busy && self.view.state == "limited" {
            self.publish(
                false,
                "default",
                Extras {
                    notice: true,
                    message: Some("Sign-in is open again.".into()),
                    ..Default::default()
                },
            );
        }
    }

    // ---------------------------------------------------------------- sign in
    /// Starts a sign-in; the body to POST, or None (empty fields are said here, and nothing is sent).
    pub fn begin_sign_in(&mut self, user: &str, password: &str, remember: bool) -> Option<Value> {
        if self.busy {
            return None;
        }
        if user.is_empty() || password.is_empty() {
            self.nonce += 1;
            self.publish(
                false,
                "default",
                Extras {
                    message: Some("Enter your username and password.".into()),
                    ..Default::default()
                },
            );
            return None;
        }
        self.busy = true;
        self.publish(false, "connecting", Extras::default());
        Some(json!({ "username": user, "password": password, "rememberMe": remember }))
    }

    fn retry_from(&self, error: &Refused) -> Option<u32> {
        error
            .payload_seconds("retryAfterSeconds")
            .or_else(|| words::retry_seconds(&error.headers, self.now(), &parse_date))
    }

    /// POST /api/auth/login's answer.
    pub fn answer_sign_in(&mut self, user: &str, result: Result<Value, Refused>) {
        match result {
            Ok(answer) => {
                let name = answer
                    .get("username")
                    .and_then(Value::as_str)
                    .unwrap_or(user)
                    .to_string();
                self.signed_in(&name);
            }
            Err(error) => {
                self.busy = false;
                self.nonce += 1;
                let window = words::limit_window_minutes(&error.headers);
                match error.status {
                    Some(429) => {
                        let limit = words::limited_view(
                            self.retry_from(&error),
                            self.now(),
                            &*self.env.clock,
                        );
                        self.publish(
                            false,
                            "limited",
                            Extras {
                                banner_title: Some(limit.title),
                                banner_body: Some(limit.body),
                                banner_strong: Some(limit.until),
                                retry_seconds: Some(limit.seconds as f64),
                                ..Default::default()
                            },
                        );
                    }
                    Some(401) => {
                        let sub = words::tries_line(error.tries_left(), window);
                        self.publish(
                            false,
                            "wrong",
                            Extras {
                                message: Some("Username or password isn't right.".into()),
                                message_sub: Some(sub),
                                ..Default::default()
                            },
                        );
                    }
                    Some(400) if error.error_text().to_lowercase().contains("not configured") => {
                        self.show_setup(Extras::default());
                    }
                    _ if error.network || error.status.is_some_and(|s| s >= 500) => {
                        self.go_offline()
                    }
                    _ => self.publish(
                        false,
                        "default",
                        Extras {
                            message: Some(words::login_failure(error.status, error.network).into()),
                            ..Default::default()
                        },
                    ),
                }
            }
        }
    }

    fn signed_in(&mut self, name: &str) {
        self.username = name.to_string();
        self.remember_sign_in();
        self.busy = false;
        self.publish(false, "success", Extras::default());
        // `fresh`: signed in through the form just now, so the frame may reopen the tab this device showed last.
        self.publish(
            true,
            "default",
            Extras {
                fresh: true,
                ..Default::default()
            },
        );
    }

    // ---------------------------------------------------------------- the setup form
    /// Starts the first-run sign-in; the body to POST, or None (the form says what is missing).
    pub fn begin_create_sign_in(
        &mut self,
        user: &str,
        password: &str,
        confirm: &str,
        code: &str,
    ) -> Option<Value> {
        if self.busy || !self.setup_form {
            return None;
        }
        if let Some((field, message)) =
            words::validate_setup(user, password, confirm, code, self.code_required)
        {
            self.nonce += 1;
            let mut strength = words::strength(password);
            strength.matches = !confirm.is_empty() && confirm == password;
            self.show_setup(Extras {
                field: Some(field.into()),
                message: Some(message),
                strength: Some(strength),
                ..Default::default()
            });
            return None;
        }
        self.busy = true;
        self.show_setup(Extras::default());
        let mut body = json!({ "username": user.trim(), "password": password });
        if self.code_required {
            body["setupCode"] = Value::String(code.trim().to_string());
        }
        Some(body)
    }

    /// POST /api/auth/setup's answer. True when the sign-in already exists: the caller then runs the check.
    pub fn answer_create_sign_in(&mut self, user: &str, result: Result<Value, Refused>) -> bool {
        match result {
            Ok(answer) => {
                let name = answer
                    .get("username")
                    .and_then(Value::as_str)
                    .unwrap_or(user)
                    .trim()
                    .to_string();
                self.signed_in(&name);
                false
            }
            Err(error) => {
                self.busy = false;
                self.nonce += 1;
                if error.code() == Some("already_configured") {
                    return true;
                }
                let (field, message) = words::setup_failure(
                    error.status,
                    error.code(),
                    error.payload_u32("triesLeft"),
                    error
                        .payload
                        .as_ref()
                        .and_then(|p| p.get("reason"))
                        .and_then(Value::as_str),
                    self.auth_check.as_ref(),
                );
                self.show_setup(Extras {
                    field: (!field.is_empty()).then(|| field.to_string()),
                    message: Some(message),
                    ..Default::default()
                });
                false
            }
        }
    }

    /// The setup form's live strength line while the password is typed.
    pub fn typing(&mut self, password: &str, confirm: &str) {
        if self.view.state != "setup" || !self.setup_form {
            return;
        }
        let mut strength = words::strength(password);
        strength.matches = !confirm.is_empty() && confirm == password;
        self.view.strength = Some(super::Strength {
            pct: strength.pct,
            word: strength.word,
            hint: strength.hint,
            matches: strength.matches,
        });
        let view = self.view.clone();
        (self.env.publish)(&view);
    }

    // ---------------------------------------------------------------- sign out
    /// Starts Sign out; false when a save or an Open runs (Sign out is never held by one).
    pub fn begin_logout(&mut self) -> bool {
        !self.busy
    }

    /// POST /api/auth/logout's answer.
    pub fn answer_logout(&mut self, result: Result<Value, Refused>) -> SignOut {
        match result {
            Ok(_) => SignOut {
                ok: true,
                failure: None,
                page: Some(self.signed_out_parts()),
            },
            // a session another browser already signed out is signed out here too
            Err(error) if error.code() == Some("session_revoked") => SignOut {
                ok: true,
                failure: None,
                page: Some(self.signed_out_parts()),
            },
            Err(error) => SignOut {
                ok: false,
                failure: Some(words::sign_out_failure(
                    error.network,
                    error.status,
                    error.code(),
                )),
                page: None,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: f64 = 1_700_000_000_000.0;

    struct Harness {
        core: Core,
        views: Rc<RefCell<Vec<SessionView>>>,
        store: Rc<RefCell<BTreeMap<String, String>>>,
    }

    impl Harness {
        fn new() -> Harness {
            let (store, data) = Store::memory();
            let views: Rc<RefCell<Vec<SessionView>>> = Rc::new(RefCell::new(Vec::new()));
            let sink = views.clone();
            let env = Env {
                now: Rc::new(|| NOW),
                clock: Rc::new(|_| "3:05 PM".into()),
                store,
                publish: Rc::new(move |view| sink.borrow_mut().push(view.clone())),
            };
            Harness {
                core: Core::new(env, "aac.lan:3000".into(), Transport::Http),
                views,
                store: data,
            }
        }

        fn last(&self) -> SessionView {
            self.views.borrow().last().cloned().expect("a view")
        }

        fn launch(&mut self, setup: Value, check: Value) {
            assert!(self.core.begin_check());
            self.core.apply_setup(Some(setup));
            self.core.answer_check(Ok(check));
        }
    }

    fn setup_form() -> Value {
        json!({"configured": true, "sessionTimeoutHours": 720, "setupCodeRequired": false})
    }

    fn headers(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    fn refusal(status: u16, payload: Value, limit: &[(&str, &str)]) -> Refused {
        Refused {
            status: Some(status),
            payload: Some(payload),
            headers: headers(limit),
            ..Default::default()
        }
    }

    #[test]
    fn a_signed_in_browser_goes_straight_to_the_frame() {
        let mut h = Harness::new();
        h.launch(
            setup_form(),
            json!({"authenticated": true, "username": "labadmin"}),
        );
        let view = h.last();
        assert!(view.signed_in);
        assert_eq!(view.username, "labadmin");
        assert_eq!(view.host, "aac.lan:3000");
        assert!(
            !view.fresh,
            "a session the browser already had is not a fresh sign-in"
        );
        // the lifetime is remembered for the next sign-in page
        assert_eq!(
            h.store
                .borrow()
                .get(words::LIFETIME_KEY)
                .map(String::as_str),
            Some("720")
        );
    }

    #[test]
    fn the_right_password_signs_in_with_the_same_call_and_remembers_the_sign_in() {
        let mut h = Harness::new();
        h.launch(setup_form(), json!({"authenticated": false}));
        let body = h
            .core
            .begin_sign_in("labadmin", "Lab-Correct-Horse-Battery-9", true)
            .expect("the body");
        assert_eq!(
            body,
            json!({"username": "labadmin", "password": "Lab-Correct-Horse-Battery-9", "rememberMe": true})
        );
        assert_eq!(h.last().state, "connecting");
        h.core
            .answer_sign_in("labadmin", Ok(json!({"username": "labadmin"})));
        assert!(h.last().signed_in);
        assert!(h.last().fresh, "a sign-in through the form is fresh");
        assert!(h.store.borrow().contains_key(words::SESSION_KEY));
        assert!(h.store.borrow().contains_key(words::SEEN_KEY));
    }

    #[test]
    fn an_empty_form_says_what_is_missing_without_calling_the_server() {
        let mut h = Harness::new();
        h.launch(setup_form(), json!({"authenticated": false}));
        assert!(h.core.begin_sign_in("labadmin", "", true).is_none());
        assert_eq!(
            h.last().message.as_deref(),
            Some("Enter your username and password.")
        );
        assert!(!h.core.busy);
    }

    #[test]
    fn a_wrong_password_says_so_with_the_tries_left() {
        let mut h = Harness::new();
        h.launch(setup_form(), json!({"authenticated": false}));
        assert!(h.core.begin_sign_in("labadmin", "not-it", true).is_some());
        h.core.answer_sign_in(
            "labadmin",
            Err(refusal(
                401,
                json!({"error": "Invalid credentials", "code": "wrong_password"}),
                &[
                    ("RateLimit-Remaining", "3"),
                    ("RateLimit-Policy", "5;w=900"),
                ],
            )),
        );
        let view = h.last();
        assert_eq!(view.state, "wrong");
        assert!(!view.signed_in);
        assert_eq!(
            view.message.as_deref(),
            Some("Username or password isn't right.")
        );
        assert!(view.message_sub.as_deref().unwrap_or("").contains('3'));
    }

    /// auth-view.test.mjs "the sign-in page reads tries and the pause from the answer, falling back to the limiter
    /// headers" (`triesFrom`, `retryFrom`).
    #[test]
    fn tries_and_the_pause_come_from_the_answer_then_the_limiter_headers() {
        let h = Harness::new();
        let wrong = refusal(
            401,
            json!({"code": "invalid_credentials", "triesLeft": 3}),
            &[("RateLimit-Remaining", "4")],
        );
        assert_eq!(wrong.tries_left(), Some(3));
        let bare = refusal(401, json!({}), &[("RateLimit-Remaining", "2")]);
        assert_eq!(bare.tries_left(), Some(2));
        let nothing = Refused {
            status: Some(401),
            ..Default::default()
        };
        assert_eq!(nothing.tries_left(), None);
        let paused = refusal(
            429,
            json!({"code": "rate_limited", "retryAfterSeconds": 812.4}),
            &[("Retry-After", "900")],
        );
        assert_eq!(h.core.retry_from(&paused), Some(813));
        let header_only = refusal(429, json!({}), &[("Retry-After", "900")]);
        assert_eq!(h.core.retry_from(&header_only), Some(900));
        assert_eq!(h.core.retry_from(&nothing), None);
    }

    /// auth-view.test.mjs "a session that ended is told apart from one that ran out" (`rememberSignIn`,
    /// `rememberSeen`, `lastSeenAt`, `forgetSignIn`): the session is measured from its last use, and signing out takes
    /// the session's marks and the Analytics answers it kept out of this browser.
    #[test]
    fn a_session_is_measured_from_its_last_use_and_sign_out_forgets_its_marks() {
        const H: f64 = 3_600_000.0;
        let mut h = Harness::new();
        assert_eq!(h.core.last_seen(), None);
        h.core.remember_sign_in();
        assert_eq!(h.core.last_seen(), Some(NOW));
        // Signed in eight days ago and used an hour ago: it ended early, it did not run out.
        let signed_in = ((NOW - 8.0 * 24.0 * H) as i64).to_string();
        let seen = ((NOW - H) as i64).to_string();
        h.store
            .borrow_mut()
            .insert(words::SESSION_KEY.into(), signed_in.clone());
        h.store.borrow_mut().insert(words::SEEN_KEY.into(), seen);
        assert_eq!(h.core.last_seen(), Some(NOW - H));
        assert_eq!(
            words::ended_reason(h.core.last_seen(), 168, NOW),
            Some("ended")
        );
        // Without a use on record the sign-in time stands in for it.
        h.store.borrow_mut().remove(words::SEEN_KEY);
        assert_eq!(h.core.last_seen(), Some(NOW - 8.0 * 24.0 * H));
        assert_eq!(
            words::ended_reason(h.core.last_seen(), 168, NOW),
            Some("expired")
        );
        // A mark that is not a time is no session.
        h.store
            .borrow_mut()
            .insert(words::SESSION_KEY.into(), "soon".into());
        assert_eq!(h.core.last_seen(), None);
        h.store
            .borrow_mut()
            .insert(words::SESSION_KEY.into(), signed_in);
        h.store
            .borrow_mut()
            .insert(words::ANALYTICS_SAVED_KEY.into(), "{}".into());
        h.store
            .borrow_mut()
            .insert(words::LIFETIME_KEY.into(), "720".into());
        h.core.forget_sign_in();
        assert_eq!(h.core.last_seen(), None);
        let kept = h.store.borrow();
        assert!(kept.get(words::SESSION_KEY).is_none());
        assert!(kept.get(words::SEEN_KEY).is_none());
        assert!(kept.get(words::ANALYTICS_SAVED_KEY).is_none());
        // Signing out keeps the lifetime: the next sign-in page still knows how long a session lasts.
        assert_eq!(
            kept.get(words::LIFETIME_KEY).map(String::as_str),
            Some("720")
        );
    }

    /// auth-view.test.mjs "the sign-in page keeps the session lifetime learned while signed in, and never guesses one"
    /// (`rememberSessionHours`, `rememberedSessionHours`).
    #[test]
    fn the_lifetime_learned_while_signed_in_is_kept_and_never_guessed() {
        let with = |stored: Option<&str>| {
            let (store, data) = Store::memory();
            if let Some(stored) = stored {
                data.borrow_mut()
                    .insert(words::LIFETIME_KEY.into(), stored.into());
            }
            let env = Env {
                now: Rc::new(|| NOW),
                clock: Rc::new(|_| "3:05 PM".into()),
                store,
                publish: Rc::new(|_| {}),
            };
            (Core::new(env, "aac.lan:3000".into(), Transport::Http), data)
        };
        // Never learned means unknown, not 7 days; nonsense on record is unknown too.
        for stored in [None, Some("0"), Some("-5"), Some("1.5"), Some("week")] {
            assert_eq!(with(stored).0.session_hours, 0, "{stored:?}");
        }
        assert_eq!(with(Some("720")).0.session_hours, 720);
        // A Settings change while signed in replaces it; nonsense is ignored.
        let (mut core, data) = with(Some("720"));
        core.learn_session_hours(2160);
        core.learn_session_hours(0);
        core.learn_session_hours(-5);
        assert_eq!(core.session_hours, 2160);
        assert_eq!(
            data.borrow().get(words::LIFETIME_KEY).map(String::as_str),
            Some("2160")
        );
        // Storage that refuses everything (a private window) is not an error: the lifetime is unknown.
        let env = Env {
            now: Rc::new(|| NOW),
            clock: Rc::new(|_| "3:05 PM".into()),
            store: Store::none(),
            publish: Rc::new(|_| {}),
        };
        let mut core = Core::new(env, "aac.lan:3000".into(), Transport::Http);
        core.remember_sign_in();
        core.learn_session_hours(720);
        assert_eq!(core.last_seen(), None);
        core.forget_sign_in();
        assert_eq!(core.last_seen(), None);
    }

    #[test]
    fn too_many_tries_pauses_sign_in_with_a_countdown_and_it_reopens_when_it_ends() {
        let mut h = Harness::new();
        h.launch(setup_form(), json!({"authenticated": false}));
        assert!(h.core.begin_sign_in("labadmin", "not-it", true).is_some());
        h.core.answer_sign_in(
            "labadmin",
            Err(refusal(
                429,
                json!({"error": "Too many attempts"}),
                &[("Retry-After", "120")],
            )),
        );
        let view = h.last();
        assert_eq!(view.state, "limited");
        assert_eq!(view.retry_seconds, Some(120.0));
        assert!(view.banner_title.is_some());
        h.core.limit_over();
        assert_eq!(h.last().state, "default");
        assert_eq!(h.last().message.as_deref(), Some("Sign-in is open again."));
        assert!(h.last().notice);
    }

    #[test]
    fn first_run_shows_the_setup_form_and_creates_the_sign_in_with_the_same_call() {
        let mut h = Harness::new();
        h.launch(
            setup_form(),
            json!({"authenticated": false, "accessMode": "setup"}),
        );
        assert_eq!(h.last().state, "setup");
        assert!(h.last().setup_form);
        h.core.typing("short", "");
        assert_eq!(h.last().strength.as_ref().unwrap().word, "Too short");
        assert!(
            h.core
                .begin_create_sign_in("labadmin", "Lab-Correct-Horse-Battery-9", "nope", "")
                .is_none()
        );
        assert_eq!(h.last().state, "setup");
        assert!(h.last().message.is_some(), "a mismatch is named");
        let body = h
            .core
            .begin_create_sign_in(
                "labadmin",
                "Lab-Correct-Horse-Battery-9",
                "Lab-Correct-Horse-Battery-9",
                "",
            )
            .expect("the body");
        assert_eq!(
            body,
            json!({"username": "labadmin", "password": "Lab-Correct-Horse-Battery-9"})
        );
        assert!(
            !h.core
                .answer_create_sign_in("labadmin", Ok(json!({"username": "labadmin"})))
        );
        assert!(h.last().signed_in);
    }

    #[test]
    fn an_old_server_without_the_setup_form_shows_the_command_and_a_recheck_asks_again() {
        let mut h = Harness::new();
        h.launch(
            json!({}),
            json!({"authenticated": false, "accessMode": "setup"}),
        );
        assert_eq!(h.last().state, "setup");
        assert!(!h.last().setup_form);
        assert!(
            h.last()
                .banner_body
                .as_deref()
                .unwrap_or("")
                .contains("ai-account-center dashboard auth setup")
        );
        assert!(h.core.recheck_needed());
    }

    #[test]
    fn a_revoked_session_says_it_was_revoked() {
        let mut h = Harness::new();
        h.launch(
            setup_form(),
            json!({"authenticated": false, "signedOutReason": "revoked"}),
        );
        assert_eq!(h.last().state, "expired");
        assert!(h.last().banner_title.is_some());
    }

    #[test]
    fn a_session_the_server_no_longer_knows_says_it_ended_from_the_time_it_was_last_seen() {
        let mut h = Harness::new();
        h.launch(
            setup_form(),
            json!({"authenticated": true, "username": "labadmin"}),
        );
        assert!(h.last().signed_in);
        h.core.ended(None);
        assert!(!h.last().signed_in);
        assert_eq!(h.last().state, "expired");
        assert!(h.last().banner_title.is_some() && h.last().banner_body.is_some());
        assert!(h.store.borrow().get(words::SESSION_KEY).is_none());
    }

    #[test]
    fn signing_out_makes_the_same_call_and_shows_the_signed_out_page() {
        let mut h = Harness::new();
        h.launch(
            setup_form(),
            json!({"authenticated": true, "username": "labadmin"}),
        );
        assert!(h.core.begin_logout());
        let result = h.core.answer_logout(Ok(json!({"success": true})));
        assert!(result.ok);
        let page = result.page.expect("the signed-out page");
        h.core.show_signed_out("default", page);
        assert!(!h.last().signed_in);
        assert_eq!(h.last().message.as_deref(), Some("Signed out."));
        assert!(h.last().notice);
    }

    #[test]
    fn a_failed_sign_out_keeps_the_browser_signed_in_and_says_why() {
        let mut h = Harness::new();
        h.launch(
            setup_form(),
            json!({"authenticated": true, "username": "labadmin"}),
        );
        assert!(h.core.begin_logout());
        let result = h.core.answer_logout(Err(refusal(500, Value::Null, &[])));
        assert!(!result.ok);
        assert!(result.page.is_none());
        assert!(result.failure.as_ref().is_some_and(|f| !f.title.is_empty()));
        assert!(h.last().signed_in);
        assert_eq!(
            result.failure.unwrap().body,
            "Sign-out failed on the dashboard. Try again."
        );
    }

    #[test]
    fn no_answer_at_launch_is_the_offline_page() {
        let mut h = Harness::new();
        assert!(h.core.begin_check());
        h.core.apply_setup(None);
        h.core.answer_check(Err(Refused {
            network: true,
            ..Default::default()
        }));
        let view = h.last();
        assert_eq!(view.state, "offline");
        assert!(view.offline_title.is_some());
        assert!(
            view.offline_meta
                .as_deref()
                .unwrap_or("")
                .contains("every 15 s")
        );
    }

    #[test]
    fn a_server_error_on_the_launch_check_is_the_offline_card_not_the_sign_in_form() {
        let mut h = Harness::new();
        assert!(h.core.begin_check());
        h.core.answer_check(Err(refusal(502, Value::Null, &[])));
        assert_eq!(h.last().state, "offline");
        assert!(!h.last().signed_in);
    }

    #[test]
    fn the_dashboard_signing_out_inside_the_frame_shows_the_same_signed_out_page() {
        let mut h = Harness::new();
        h.launch(
            setup_form(),
            json!({"authenticated": true, "username": "labadmin"}),
        );
        let extras = h.core.signed_out_parts();
        h.core.show_signed_out("default", extras);
        assert!(!h.last().signed_in);
        assert_eq!(h.last().message.as_deref(), Some("Signed out."));
    }

    #[test]
    fn after_trust_is_turned_off_the_signed_out_page_says_so_from_the_latest_check() {
        let mut h = Harness::new();
        let trusted = json!({"authenticated": true, "trustedLocalNetwork": true, "connection": {"trusted": true}});
        h.launch(setup_form(), trusted);
        assert!(
            h.core
                .transport_note()
                .starts_with("Local network trusted.")
        );
        // trust turned off in another browser (or by Turn off here), then Sign out's fresh check
        h.core
            .set_auth_check(Some(json!({"trustedLocalNetwork": false})));
        assert!(h.core.begin_logout());
        let page = h.core.answer_logout(Ok(json!({"success": true}))).page;
        h.core.show_signed_out("default", page.expect("the page"));
        let view = h.last();
        assert_eq!((view.signed_in, view.state.as_str()), (false, "default"));
        assert_eq!(view.message.as_deref(), Some("Signed out."));
        assert!(
            view.transport_note
                .as_deref()
                .unwrap_or("")
                .contains("local network trust is off")
        );
    }

    #[test]
    fn a_sign_in_that_already_happened_is_never_asked_for_again_by_a_recheck() {
        let mut h = Harness::new();
        h.launch(
            setup_form(),
            json!({"authenticated": true, "username": "labadmin"}),
        );
        assert!(!h.core.recheck_needed());
        let extras = h.core.signed_out_parts();
        h.core.show_signed_out("default", extras);
        assert!(h.core.recheck_needed());
        // a check already out is not started twice
        assert!(h.core.begin_check());
        assert!(!h.core.begin_check());
    }
}
