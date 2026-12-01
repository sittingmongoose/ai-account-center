//! The frame's sign-in: a real HTML form, so password managers fill and save it. Every state and word is decided in
//! Rust (`machine.rs`, `words.rs`, ported from public/frame-session.mjs and auth-view.mjs); this file makes the server
//! calls, draws the view and hands back what was typed. `window.aacFrameSession` is installed here, from Rust, with the
//! calls the dashboard controller and the browser kit make (`authCheck`, `view`, `recheck`, `signOut`, `ended`,
//! `signedOutElsewhere`, `limitOver`); nothing of the sign-in is JavaScript any more.

mod machine;
mod words;

use crate::frame::FrameCtx;
use crate::ui::*;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::prelude::Closure;
use wasm_bindgen::{JsCast, JsValue};

/// A failed sign-out's words, for the frame's toast (`words.rs` `sign_out_failure`, account-actions.mjs
/// `signOutFailureText`). The frame asks; the words stay here.
#[allow(dead_code)] // exported to the page through the seam; the browser calls it, Rust does not
#[wasm_bindgen::prelude::wasm_bindgen(js_name = signOutFailure)]
pub fn sign_out_failure_json(network: bool, status: f64, code: &str) -> String {
    let status = (status.is_finite() && status > 0.0 && status < 65536.0).then_some(status as u16);
    let banner = words::sign_out_failure(network, status, Some(code));
    serde_json::json!({ "title": banner.title, "body": banner.body }).to_string()
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Strength {
    pub pct: f64,
    pub word: String,
    pub hint: String,
    pub matches: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionView {
    pub signed_in: bool,
    /// loading, default, connecting, wrong, limited, setup, expired, offline or success.
    pub state: String,
    pub host: String,
    pub username: String,
    pub transport_note: Option<String>,
    pub setup_form: bool,
    pub code_required: bool,
    pub busy: bool,
    pub nonce: u64,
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
    pub strength: Option<Strength>,
    /// Signed in through the form just now, not a session the browser already had.
    pub fresh: bool,
    /// How long a remembered sign-in lasts, in hours (0 or none: not known here).
    pub session_hours: Option<f64>,
}

/// The frame's sign-in session: the view on screen and the machine behind it.
#[derive(Clone)]
pub struct Session {
    pub view: RwSignal<SessionView>,
    core: Rc<RefCell<machine::Core>>,
}

thread_local! {
    /// The session this page started (one frame per window). The dashboard's sign-out and the pages that find the
    /// session gone speak to it.
    static CURRENT: RefCell<Option<Session>> = const { RefCell::new(None) };
}

fn current() -> Option<Session> {
    CURRENT.with(|c| c.borrow().clone())
}

/// Runs `f` with this window's session, or answers `none`. View closures call this instead of capturing `Session`:
/// Leptos' view handlers must be `Send + Sync`, and the machine's storage and sinks are the browser's own (`Rc`).
fn with_session<R>(none: R, f: impl FnOnce(&Session) -> R) -> R {
    match current() {
        Some(session) => f(&session),
        None => none,
    }
}

/// The browser's own storage, or none where it refuses one (a private window).
fn local_store() -> machine::Store {
    let storage = window().local_storage().ok().flatten();
    let Some(storage) = storage else {
        return machine::Store::none();
    };
    let (g, s, r) = (storage.clone(), storage.clone(), storage);
    machine::Store::new(
        Rc::new(move |key: &str| g.get_item(key).ok().flatten()),
        Rc::new(move |key: &str, value: &str| {
            let _ = s.set_item(key, value);
        }),
        Rc::new(move |key: &str| {
            let _ = r.remove_item(key);
        }),
    )
}

/// "3:05 PM" for a moment, as the limited and offline cards say it (Intl's en-US, hour and minute).
fn clock_words(at_ms: f64) -> String {
    let date = js_sys::Date::new(&JsValue::from_f64(at_ms));
    let options = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&options, &"hour".into(), &"numeric".into());
    let _ = js_sys::Reflect::set(&options, &"minute".into(), &"2-digit".into());
    date.to_locale_string("en-US", &options).into()
}

fn payload_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

fn json_value(value: &Value) -> JsValue {
    js_sys::JSON::parse(&value.to_string()).unwrap_or(JsValue::NULL)
}

/// A request's answer as the machine reads it: the payload, or the refusal with its status and limiter headers.
fn answer(
    reply: Result<crate::api::RawReply, crate::api::FetchError>,
) -> Result<Value, machine::Refused> {
    use crate::api::FetchError;
    match reply {
        Ok(reply) if (200..300).contains(&reply.status) => Ok(payload_of(&reply.text)),
        Ok(reply) => Err(machine::Refused {
            status: Some(reply.status),
            payload: Some(payload_of(&reply.text)),
            headers: reply.headers,
            network: false,
        }),
        Err(error) => Err(machine::Refused {
            status: match error {
                FetchError::Server(code) => Some(code),
                FetchError::SignedOut => Some(401),
                _ => None,
            },
            network: matches!(error, FetchError::Offline),
            payload: None,
            headers: Vec::new(),
        }),
    }
}

/// Starts the session: one launch check, and the calls the page and the controller make.
pub fn start() -> Session {
    let view = RwSignal::new(SessionView {
        state: "loading".into(),
        ..Default::default()
    });
    let publish: Rc<dyn Fn(&SessionView)> = Rc::new(move |next: &SessionView| {
        // Published from the machine's own transitions, never while an effect is running: no effect calls back
        // into the machine synchronously (the countdown and the offline retry are timers).
        view.set(next.clone());
    });
    let location = window().location();
    let host = location.host().unwrap_or_default();
    let transport = words::transport_of(
        &location.protocol().unwrap_or_default(),
        &location.hostname().unwrap_or_default(),
    );
    let env = machine::Env {
        now: Rc::new(js_sys::Date::now),
        clock: Rc::new(clock_words),
        store: local_store(),
        publish,
    };
    let core = Rc::new(RefCell::new(machine::Core::new(env, host, transport)));
    let session = Session { view, core };
    CURRENT.with(|c| *c.borrow_mut() = Some(session.clone()));
    session.clone().install();
    spawn_check(&session, None);
    session
}

/// The check the launch and Check again make: the setup read (its lifetime and whether the form exists), then
/// GET /api/auth/check. `done` runs once the answer is in (the kit's `recheck()` resolves only then).
fn spawn_check(session: &Session, done: Option<Rc<dyn Fn()>>) {
    if !session.core.borrow_mut().begin_check() {
        if let Some(done) = done {
            done();
        }
        return;
    }
    let session = session.clone();
    leptos::task::spawn_local(async move {
        let setup = crate::api::send_raw("GET", "/api/auth/setup", None)
            .await
            .ok()
            .map(|reply| payload_of(&reply.text));
        session.core.borrow_mut().apply_setup(setup);
        let checked = answer(crate::api::send_raw("GET", "/api/auth/check", None).await);
        session.core.borrow_mut().answer_check(checked);
        if let Some(done) = done {
            done();
        }
    });
}

/// GET /api/auth/check again, keeping the copy in hand when it cannot be read.
async fn refresh_check(session: &Session) {
    let Ok(reply) = crate::api::send_raw("GET", "/api/auth/check", None).await else {
        return;
    };
    if !(200..300).contains(&reply.status) {
        return;
    }
    let check = payload_of(&reply.text);
    if check.is_object() {
        session.core.borrow_mut().set_auth_check(Some(check));
    }
}

/// A signed-out page, drawn at once and again if the transport note changed with the check that follows it.
fn show_signed_out(session: &Session, state: &'static str, extras: machine::Extras) {
    let shown = session.core.borrow().transport_note();
    session
        .core
        .borrow_mut()
        .show_signed_out(state, extras.clone());
    let session = session.clone();
    leptos::task::spawn_local(async move {
        refresh_check(&session).await;
        let still = {
            let core = session.core.borrow();
            !core.view.signed_in && core.view.state == state
        };
        if still && session.core.borrow().transport_note() != shown {
            session.core.borrow_mut().show_signed_out(state, extras);
        }
    });
}

/// The dashboard controller (or a page's read) found the session gone: "expired" says why; "default" is its Sign out.
pub fn dashboard_signed_out(state: &str, reason: Option<&str>) {
    let Some(session) = current() else {
        return;
    };
    if !session.view.with_untracked(|v| v.signed_in) {
        return;
    }
    if state == "expired" {
        let reason = reason.filter(|r| matches!(*r, "ended" | "expired" | "revoked"));
        let extras = session.core.borrow_mut().ended_parts(reason);
        show_signed_out(&session, "expired", extras);
    } else {
        let extras = session.core.borrow_mut().signed_out_parts();
        show_signed_out(&session, "default", extras);
    }
}

/// Sign out from the frame (no dashboard controller started): a failure is a toast, and this browser stays signed in.
pub fn sign_out(ctx: FrameCtx) {
    let Some(session) = current() else {
        return;
    };
    if !session.core.borrow_mut().begin_logout() {
        return;
    }
    leptos::task::spawn_local(async move {
        let result =
            answer(crate::api::send_raw("POST", "/api/auth/logout", Some("{}".into())).await);
        let outcome = session.core.borrow_mut().answer_logout(result);
        match outcome.page {
            Some(page) => show_signed_out(&session, "default", page),
            None => {
                if let Some(failure) = outcome.failure {
                    ctx.toast("err", &failure.title, &failure.body, 6400);
                }
            }
        }
    });
}

impl Session {
    fn sign_in(&self, user: String, password: String, remember: bool) {
        let Some(body) = self
            .core
            .borrow_mut()
            .begin_sign_in(&user, &password, remember)
        else {
            return;
        };
        let session = self.clone();
        leptos::task::spawn_local(async move {
            let result = answer(
                crate::api::send_raw("POST", "/api/auth/login", Some(body.to_string())).await,
            );
            session.core.borrow_mut().answer_sign_in(&user, result);
        });
    }

    fn create_sign_in(&self, user: String, password: String, confirm: String, code: String) {
        let Some(body) = self
            .core
            .borrow_mut()
            .begin_create_sign_in(&user, &password, &confirm, &code)
        else {
            return;
        };
        let session = self.clone();
        leptos::task::spawn_local(async move {
            let result = answer(
                crate::api::send_raw("POST", "/api/auth/setup", Some(body.to_string())).await,
            );
            let configured = session
                .core
                .borrow_mut()
                .answer_create_sign_in(&user, result);
            // the sign-in already exists: ask again, as the JS module did
            if configured {
                spawn_check(&session, None);
            }
        });
    }

    fn typing(&self, password: &str, confirm: &str) {
        self.core.borrow_mut().typing(password, confirm);
    }

    fn limit_over(&self) {
        self.core.borrow_mut().limit_over();
    }

    /// Check again, without the launch: only a signed-out, idle page asks. `done` runs once the answer is in.
    fn recheck(&self, done: Option<Rc<dyn Fn()>>) {
        if self.core.borrow().recheck_needed() {
            spawn_check(self, done);
        } else if let Some(done) = done {
            done();
        }
    }

    fn ended(&self, reason: Option<&str>) {
        let extras = self.core.borrow_mut().ended_parts(reason);
        show_signed_out(self, "expired", extras);
    }

    fn signed_out_elsewhere(&self) {
        let extras = self.core.borrow_mut().signed_out_parts();
        show_signed_out(self, "default", extras);
    }

    fn view_json(&self) -> JsValue {
        json_value(&serde_json::to_value(self.core.borrow().view.clone()).unwrap_or_default())
    }

    fn auth_check_json(&self) -> JsValue {
        match self.core.borrow().auth_check() {
            Some(check) => json_value(check),
            None => JsValue::NULL,
        }
    }

    /// Sign out, as a promise the kit and the dashboard await: `{ ok, failure? }`.
    fn sign_out_promise(&self) -> js_sys::Promise {
        let session = self.clone();
        let resolve_with = move |outcome: machine::SignOut| {
            let object = js_sys::Object::new();
            let _ = js_sys::Reflect::set(&object, &"ok".into(), &outcome.ok.into());
            if let Some(failure) = outcome.failure {
                let f = js_sys::Object::new();
                let _ = js_sys::Reflect::set(&f, &"title".into(), &failure.title.into());
                let _ = js_sys::Reflect::set(&f, &"body".into(), &failure.body.into());
                let _ = js_sys::Reflect::set(&object, &"failure".into(), &f);
            }
            object.into()
        };
        js_sys::Promise::new(&mut move |resolve, _reject| {
            let session = session.clone();
            let resolve = resolve.clone();
            leptos::task::spawn_local(async move {
                if !session.core.borrow_mut().begin_logout() {
                    let _ =
                        resolve.call1(&JsValue::NULL, &resolve_with(machine::SignOut::default()));
                    return;
                }
                let result = answer(
                    crate::api::send_raw("POST", "/api/auth/logout", Some("{}".into())).await,
                );
                let outcome = session.core.borrow_mut().answer_logout(result);
                if let Some(page) = outcome.page.clone() {
                    show_signed_out(&session, "default", page);
                }
                let _ = resolve.call1(&JsValue::NULL, &resolve_with(outcome));
            });
        })
    }

    /// The object `index.html` used to install from public/frame-session.mjs, now made here.
    fn install(self) {
        let api = js_sys::Object::new();
        let set = |name: &str, value: JsValue| {
            let _ = js_sys::Reflect::set(&api, &name.into(), &value);
        };
        {
            let session = self.clone();
            set(
                "view",
                Closure::<dyn Fn() -> JsValue>::new(move || session.view_json()).into_js_value(),
            );
        }
        {
            let session = self.clone();
            set(
                "authCheck",
                Closure::<dyn Fn() -> JsValue>::new(move || session.auth_check_json())
                    .into_js_value(),
            );
        }
        {
            let session = self.clone();
            set(
                "recheck",
                Closure::<dyn Fn() -> js_sys::Promise>::new(move || {
                    let session = session.clone();
                    js_sys::Promise::new(&mut move |resolve, _reject| {
                        let session = session.clone();
                        let resolve = resolve.clone();
                        let done = Rc::new(move || {
                            let _ = resolve.call0(&JsValue::NULL);
                        });
                        session.recheck(Some(done));
                    })
                })
                .into_js_value(),
            );
        }
        {
            let session = self.clone();
            set(
                "signOut",
                Closure::<dyn Fn() -> js_sys::Promise>::new(move || session.sign_out_promise())
                    .into_js_value(),
            );
        }
        {
            let session = self.clone();
            set(
                "ended",
                Closure::<dyn Fn(Option<String>)>::new(move |reason: Option<String>| {
                    session.ended(reason.as_deref());
                })
                .into_js_value(),
            );
        }
        {
            let session = self.clone();
            set(
                "signedOutElsewhere",
                Closure::<dyn Fn()>::new(move || session.signed_out_elsewhere()).into_js_value(),
            );
        }
        {
            let session = self.clone();
            set(
                "limitOver",
                Closure::<dyn Fn()>::new(move || session.limit_over()).into_js_value(),
            );
        }
        let _ = js_sys::Reflect::set(&window(), &"aacFrameSession".into(), &api);
    }
}

/// The limited state's countdown: seconds left from the view's `retrySeconds`, counted down here and handed back
/// when it runs out (the session then reopens sign-in).
fn countdown(view: RwSignal<SessionView>) -> RwSignal<i64> {
    let left = RwSignal::new(0i64);
    Effect::new(move |_| {
        let (state, seconds, nonce) = view.with(|v| (v.state.clone(), v.retry_seconds, v.nonce));
        let _ = nonce;
        if state == "limited" {
            left.set(seconds.unwrap_or(0.0).ceil() as i64);
        }
    });
    let tick = Closure::<dyn Fn()>::new(move || {
        // the form may be gone (signed in): its signals are then disposed, and the timer stops below
        let Some(now) = left.try_get_untracked() else {
            return;
        };
        if now > 0 {
            left.set(now - 1);
            if now - 1 == 0
                && view
                    .try_with_untracked(|v| v.state == "limited")
                    .unwrap_or(false)
            {
                with_session((), |session| session.limit_over());
            }
        }
    });
    let timer = window()
        .set_interval_with_callback_and_timeout_and_arguments_0(tick.as_ref().unchecked_ref(), 1000)
        .ok();
    tick.forget();
    on_cleanup(move || {
        if let Some(id) = timer {
            window().clear_interval_with_handle(id);
        }
    });
    left
}

/// The offline card retries while it is shown and the page is visible (DESIGN-MOBILE.md 4.6).
fn offline_retry() {
    let retry = Closure::<dyn Fn()>::new(move || {
        let ask = with_session(false, |session| {
            let core = session.core.borrow();
            !core.view.signed_in && !core.busy && core.view.state == "offline" && !core.checking
        });
        if ask && document().visibility_state() != web_sys::VisibilityState::Hidden {
            with_session((), |session| session.recheck(None));
        }
    });
    let timer = window().set_interval_with_callback_and_timeout_and_arguments_0(
        retry.as_ref().unchecked_ref(),
        words::OFFLINE_RETRY_SECONDS as i32 * 1000,
    );
    retry.forget();
    on_cleanup(move || {
        if let Ok(id) = timer {
            window().clear_interval_with_handle(id);
        }
    });
}

fn clock(seconds: i64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// The title over the form (the classic sign-in's words): an ended session asks to sign in again.
pub(crate) fn title(state: &str, setting_up: bool) -> &'static str {
    if setting_up {
        "Set up sign-in"
    } else if state == "expired" {
        "Sign in again"
    } else {
        "Sign in"
    }
}

/// The line under the title: what the page is doing while it connects or opens, what setting up means, and otherwise
/// which dashboard this is.
pub(crate) fn subtitle(state: &str, setup_form: bool, host: &str) -> String {
    match state {
        "loading" => "Connecting to AI Account Center...".into(),
        "success" => "Opening your dashboard.".into(),
        "setup" if setup_form => {
            "No sign-in is set up yet. Choose the username and password for this dashboard; each \
            tray asks for them once."
                .into()
        }
        _ if host.is_empty() => "Your accounts and subscription usage".into(),
        _ => format!("Dashboard on {host}"),
    }
}

/// How long a remembered sign-in lasts, from the server's lifetime in hours; unknown here (0 or none) points at Settings.
pub(crate) fn session_line(hours: Option<f64>) -> String {
    let hours = hours
        .filter(|h| h.is_finite() && *h >= 1.0)
        .map(|h| h.round() as i64)
        .unwrap_or(0);
    match hours {
        0 => "Session length is set in the dashboard's Settings".into(),
        1 => "Sessions last 1 hour".into(),
        24 => "Sessions last 1 day".into(),
        8760 => "Sessions last 1 year".into(),
        h if h % 24 == 0 => format!("Sessions last {} days", h / 24),
        h => format!("Sessions last {h} hours"),
    }
}

/// What the form is doing while it waits on the server, said where its message goes.
pub(crate) fn checking_line(setting_up: bool) -> &'static str {
    if setting_up {
        "Creating the sign-in on the server."
    } else {
        "Checking with the server."
    }
}

fn form_value(form: &web_sys::HtmlFormElement, name: &str) -> String {
    web_sys::FormData::new_with_form(form)
        .ok()
        .and_then(|data| data.get(name).as_string())
        .unwrap_or_default()
}

/// The frame's sign-in page. The session is this window's own (`start()`), found through `CURRENT`: the component
/// holds no non-`Copy` prop, so the frame can draw it from any closure.
#[component]
pub fn SignIn() -> impl IntoView {
    let Some(session) = current() else {
        return view! { <div class="signin-page paper-grid"></div> }.into_any();
    };
    let view = session.view;
    let left = countdown(view);
    offline_retry();
    // "Remember me": the hint beside it says what the choice means
    let remember = RwSignal::new(true);
    let setup = Memo::new(move |_| view.with(|v| v.state == "setup" && v.setup_form));
    let setup_command = Memo::new(move |_| view.with(|v| v.state == "setup" && !v.setup_form));
    let limited = Memo::new(move |_| view.with(|v| v.state == "limited") && left.get() > 0);
    let offline = Memo::new(move |_| view.with(|v| v.state == "offline"));
    let busy = Memo::new(move |_| view.with(|v| v.busy || v.state == "connecting"));
    // The name the server last gave: a Memo, so the field is filled again only when it changes, never while typing.
    let known_user = Memo::new(move |_| view.with(|v| v.username.clone()));
    let on_submit = move |event: web_sys::SubmitEvent| {
        event.prevent_default();
        let Some(form) = event
            .target()
            .and_then(|t| t.dyn_into::<web_sys::HtmlFormElement>().ok())
        else {
            return;
        };
        let user = form_value(&form, "username");
        let password = form_value(&form, "password");
        if setup.get_untracked() {
            let confirm = form_value(&form, "password-confirm");
            let code = form_value(&form, "setup-code");
            with_session((), |session| {
                session.create_sign_in(user, password, confirm, code)
            });
        } else {
            let remember = web_sys::FormData::new_with_form(&form)
                .ok()
                .map(|d| d.has("remember-me"))
                .unwrap_or(true);
            with_session((), |session| session.sign_in(user, password, remember));
        }
    };
    let on_typing = move |event: web_sys::Event| {
        if !setup.get_untracked() {
            return;
        }
        let Some(form) = event
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
            .and_then(|el| el.closest("form").ok().flatten())
            .and_then(|f| f.dyn_into::<web_sys::HtmlFormElement>().ok())
        else {
            return;
        };
        let password = form_value(&form, "password");
        let confirm = form_value(&form, "password-confirm");
        with_session((), |session| session.typing(&password, &confirm));
    };
    // The keyboard's Next key: iOS submits a form on return whatever the key says, so Next moves to the next field
    // to fill, and only the last one (Go) signs in.
    let on_key = move |event: web_sys::KeyboardEvent| {
        if event.key() != "Enter" || event.is_composing() {
            return;
        }
        let Some(field) = event
            .target()
            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        else {
            return;
        };
        if field.get_attribute("enterkeyhint").as_deref() != Some("next") {
            return;
        }
        let Some(form) = field.closest("form").ok().flatten() else {
            return;
        };
        let name = field.get_attribute("name").unwrap_or_default();
        const ORDER: [&str; 4] = ["username", "password", "password-confirm", "setup-code"];
        let next = ORDER
            .iter()
            .skip_while(|n| **n != name)
            .skip(1)
            .find_map(|n| {
                form.query_selector(&format!("input[name='{n}']:not([disabled])"))
                    .ok()
                    .flatten()
            })
            .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok());
        if let Some(next) = next {
            event.prevent_default();
            let _ = next.focus();
        }
    };
    let recheck = move |_| with_session((), |session| session.recheck(None));
    view! {
        <div class="signin-page paper-grid">
            <form class="signin-card plate" method="post" action="/api/auth/login" autocomplete="on" on:submit=on_submit on:input=on_typing on:keydown=on_key>
                <div class="signin-brand"><Logo/><span class="brand-name">"AI Account Center"</span></div>
                <h1 class="signin-title">{move || view.with(|v| title(&v.state, setup.get() || setup_command.get()))}</h1>
                <p class="signin-host q3">{move || view.with(|v| subtitle(&v.state, v.setup_form, &v.host))}</p>
                {move || view.with(|v| (v.banner_title.clone(), v.banner_body.clone(), v.banner_strong.clone())).0.map(|title| {
                    let (_, body, strong) = view.with(|v| (v.banner_title.clone(), v.banner_body.clone(), v.banner_strong.clone()));
                    view! {
                        <div class="signin-banner" role="status">
                            <b data-tone=(view.with(|v| v.state != "setup")).then_some("warn")>{title}</b>
                            {body.map(|b| view! { <p>{b}</p> })}
                            {strong.map(|s| view! { <p class="q2"><b>{s}</b></p> })}
                        </div>
                    }
                })}
                <Show when=move || offline.get()>
                    <div class="signin-banner" role="status">
                        <b>{move || view.with(|v| v.offline_title.clone().unwrap_or_default())}</b>
                        <p><b>{move || view.with(|v| v.offline_strong.clone().unwrap_or_default())}</b>" "{move || view.with(|v| v.offline_body.clone().unwrap_or_default())}</p>
                        <p class="q3">{move || view.with(|v| v.offline_meta.clone().unwrap_or_default())}</p>
                    </div>
                </Show>
                <Show when=move || !setup_command.get() fallback=move || view! {
                    <button type="button" class="btn lg" on:click=recheck>"Check again"</button>
                }>
                    <label class="field">
                        <span>"Username"<Show when=move || setup.get()><span class="q3">" · letters, numbers, - and _"</span></Show></span>
                        <input name="username" type="text" autocomplete="username" autocapitalize="none" spellcheck="false" enterkeyhint="next"
                            prop:value=move || known_user.get() disabled=move || limited.get() || busy.get()/>
                    </label>
                    <label class="field">
                        <span>"Password"</span>
                        <input name="password" type="password" autocomplete=move || if setup.get() { "new-password" } else { "current-password" }
                            enterkeyhint=move || if setup.get() { "next" } else { "go" } disabled=move || limited.get() || busy.get()/>
                    </label>
                    <Show when=move || setup.get()>
                        <label class="field">
                            <span>"Confirm password"</span>
                            <input name="password-confirm" type="password" autocomplete="new-password" enterkeyhint="next"/>
                        </label>
                        {move || view.with(|v| v.strength.clone()).map(|s| view! {
                            <div class="strength">
                                <div class="track thin"><div class="fill" class:warn=s.pct < 60.0 style=format!("width:{:.0}%", s.pct.clamp(0.0, 100.0))></div></div>
                                <p class="q3">{(!s.word.is_empty()).then(|| view! { <b>{s.word.clone()}</b>" · " })}{s.hint.clone()}</p>
                            </div>
                        })}
                        <Show when=move || view.with(|v| v.code_required)>
                            <label class="field">
                                <span>"Setup code"<span class="q3">" · printed in the server's terminal"</span></span>
                                <input name="setup-code" type="text" autocomplete="one-time-code" autocapitalize="characters" spellcheck="false" enterkeyhint="go"
                                    placeholder="e.g. EXAM-PLE0"/>
                            </label>
                            <p class="signin-note q3">"Also saved on the server in ~/.ccs/auth/setup-code"</p>
                        </Show>
                    </Show>
                    <Show when=move || !setup.get()>
                        <label class="check"><input name="remember-me" type="checkbox" checked
                            on:change=move |e| remember.set(event_target_checked(&e))/>
                            <span class="check-text"><span>"Remember me on this device"</span>
                            <span class="check-sub">{move || if remember.get() { "Stays signed in" } else { "Signs out with the browser" }}</span></span></label>
                    </Show>
                    {move || (busy.get() && view.with(|v| v.message.is_none())).then(|| view! {
                        <p class="signin-message q3" role="status">{checking_line(setup.get())}</p>
                    })}
                    {move || view.with(|v| v.message.clone()).map(|m| {
                        let tone = view.with(|v| if v.notice { None } else if v.state == "wrong" { Some("crit") } else { Some("warn") });
                        let sub = view.with(|v| v.message_sub.clone());
                        view! { <p class="signin-message" role="alert"><span data-tone=tone>{m}</span>{sub.map(|s| view! { <span class="q3">{format!(" {s}")}</span> })}</p> }
                    })}
                    <button type="submit" class="btn primary lg" disabled=move || limited.get() || busy.get()>
                        {move || if limited.get() {
                            format!("Try again in {}", clock(left.get()))
                        } else if busy.get() && setup.get() {
                            "Creating sign-in...".to_string()
                        } else if busy.get() {
                            "Signing in...".to_string()
                        } else if setup.get() {
                            "Create sign-in".to_string()
                        } else {
                            "Sign in".to_string()
                        }}
                    </button>
                </Show>
                {move || view.with(|v| v.transport_note.clone()).filter(|n| !n.is_empty()).map(|n| view! { <p class="signin-note q3">{n}</p> })}
                <p class="signin-note q3">{move || session_line(view.with(|v| v.session_hours))}</p>
                <p class="signin-note q3">"The Mac and Windows trays stay signed in with their own device tokens"</p>
            </form>
        </div>
    }.into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_asks_to_set_up_or_to_sign_in_again() {
        assert_eq!(title("setup", true), "Set up sign-in");
        assert_eq!(title("expired", false), "Sign in again");
        for state in [
            "default",
            "wrong",
            "limited",
            "offline",
            "loading",
            "connecting",
        ] {
            assert_eq!(title(state, false), "Sign in");
        }
    }

    #[test]
    fn the_line_under_the_title_says_what_the_page_is_doing_or_which_dashboard_it_is() {
        assert_eq!(
            subtitle("loading", false, "aac.lan"),
            "Connecting to AI Account Center..."
        );
        assert_eq!(
            subtitle("success", false, "aac.lan"),
            "Opening your dashboard."
        );
        assert!(subtitle("setup", true, "aac.lan").starts_with("No sign-in is set up yet."));
        assert!(subtitle("setup", true, "aac.lan").ends_with("each tray asks for them once."));
        // the setup command (no form) and every other state name the dashboard
        assert_eq!(
            subtitle("setup", false, "aac.lan:3000"),
            "Dashboard on aac.lan:3000"
        );
        assert_eq!(
            subtitle("wrong", false, "aac.lan:3000"),
            "Dashboard on aac.lan:3000"
        );
        assert_eq!(
            subtitle("default", false, ""),
            "Your accounts and subscription usage"
        );
    }

    #[test]
    fn the_session_length_reads_in_the_largest_whole_unit() {
        assert_eq!(
            session_line(None),
            "Session length is set in the dashboard's Settings"
        );
        assert_eq!(
            session_line(Some(0.0)),
            "Session length is set in the dashboard's Settings"
        );
        assert_eq!(
            session_line(Some(f64::NAN)),
            "Session length is set in the dashboard's Settings"
        );
        assert_eq!(session_line(Some(1.0)), "Sessions last 1 hour");
        assert_eq!(session_line(Some(12.0)), "Sessions last 12 hours");
        assert_eq!(session_line(Some(24.0)), "Sessions last 1 day");
        assert_eq!(session_line(Some(720.0)), "Sessions last 30 days");
        assert_eq!(session_line(Some(8760.0)), "Sessions last 1 year");
        assert_eq!(session_line(Some(36.0)), "Sessions last 36 hours");
    }

    #[test]
    fn the_wait_says_what_the_server_is_doing() {
        assert_eq!(checking_line(true), "Creating the sign-in on the server.");
        assert_eq!(checking_line(false), "Checking with the server.");
    }

    #[test]
    fn the_view_reads_a_fresh_sign_in_and_the_session_length() {
        let v: SessionView = serde_json::from_str(
            r#"{"signedIn":true,"state":"default","fresh":true,"sessionHours":720}"#,
        )
        .unwrap();
        assert!(v.signed_in && v.fresh);
        assert_eq!(v.session_hours, Some(720.0));
        let old: SessionView =
            serde_json::from_str(r#"{"signedIn":true,"state":"default"}"#).unwrap();
        assert!(!old.fresh && old.session_hours.is_none());
    }

    #[test]
    fn the_view_the_controller_reads_is_the_page_s_own_json() {
        let v = SessionView {
            signed_in: true,
            state: "default".into(),
            username: "labadmin".into(),
            session_hours: Some(720.0),
            ..Default::default()
        };
        let text = serde_json::to_string(&v).unwrap();
        assert!(text.contains(r#""signedIn":true"#), "{text}");
        assert!(text.contains(r#""username":"labadmin""#), "{text}");
    }
}
