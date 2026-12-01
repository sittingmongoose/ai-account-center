//! One `/ws` connection for the frame, shared by the pages that need hints: the Status page's `status-changed`
//! re-read, the reset channel's `reset-claims-changed` invalidation (the module `reset-live.mjs` used to install from
//! `index.html`), and the dashboard's `accounts-changed` re-read (the socket `frame-dashboard.mjs` opened itself until
//! row 40 of the port).
//!
//! The connection starts with the first subscriber and stops with the last, so a page nobody watches opens nothing.
//! Its rules, all of them held here in plain Rust and testable off the browser:
//!
//! - a hint is `{type, id}`; only the three kinds above are dispatched, anything else is ignored;
//! - a reset hint's id is remembered, at most the newest 128, so a hint seen twice (the socket and a peer tab, or a
//!   peer's storage echo) notifies once;
//! - a socket hint is relayed to the other tabs (`BroadcastChannel`, then `localStorage`), a peer's is not;
//! - every reconnect first asks `GET /api/auth/check`: a `wsAllowed: false` answer (signed out, or a connection the
//!   upgrade refuses) stops the retries instead of logging a failed upgrade every second; an unreadable answer backs
//!   off (1 s doubling to 30 s) and asks again;
//! - `focus`, `online`, the shell's `aac-shown` and `visibilitychange` re-notify the reset listeners, as the JS module
//!   did, so a tab that wakes reads again.

use crate::api::send;
use leptos::prelude::{document, window};
use leptos::task::spawn_local;
use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::rc::Rc;
use wasm_bindgen::prelude::Closure;
use wasm_bindgen::{JsCast, JsValue};

/// The Status page's hint kind.
pub const STATUS: &str = "status-changed";
/// The reset channel's hint kind.
pub const RESETS: &str = "reset-claims-changed";
/// The dashboard's hint kind: accounts were written (a key saved in another browser, a visibility save, a collection).
pub const ACCOUNTS: &str = "accounts-changed";
/// The cross-tab relay's `BroadcastChannel` and `localStorage` key.
const BUS_KEY: &str = "aac-reset-claims-changed";
/// The reset channel's de-dupe bound: the newest ids remembered.
const SEEN_MAX: usize = 128;

/// What a received hint was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Received {
    /// Not one of the two kinds (or unreadable).
    Ignored,
    /// A `status-changed` hint.
    Status,
    /// A `reset-claims-changed` hint: relaying it to the peers is the caller's decision.
    Reset,
    /// An `accounts-changed` hint: the dashboard reads its accounts again.
    Accounts,
}

/// One subscribed callback and the kind it reads.
struct Listener {
    id: u64,
    kind: &'static str,
    call: Rc<dyn Fn()>,
}

/// The channel's rules, in plain data: subscribers by kind, the id de-dupe, and the next id.
#[derive(Default)]
pub(crate) struct Core {
    next: u64,
    serial: u64,
    seen: VecDeque<String>,
    ids: HashSet<String>,
    listeners: Vec<Listener>,
}

impl Core {
    /// Add a listener to `kind`; returns its id and how many listeners the channel holds.
    fn subscribe(&mut self, kind: &'static str, listener: Rc<dyn Fn()>) -> (u64, usize) {
        self.next = self.next.wrapping_add(1);
        self.listeners.push(Listener {
            id: self.next,
            kind,
            call: listener,
        });
        (self.next, self.listeners.len())
    }

    /// Remove one listener; returns how many are left.
    fn unsubscribe(&mut self, id: u64) -> usize {
        self.listeners.retain(|at| at.id != id);
        self.listeners.len()
    }

    /// Notify one kind's listeners. A listener may subscribe or unsubscribe while this runs: the clones make that
    /// safe (the JS `Set` iteration it replaces had the same shape).
    fn notify(&self, kind: &str) {
        let calls: Vec<Rc<dyn Fn()>> = self
            .listeners
            .iter()
            .filter(|at| at.kind == kind)
            .map(|at| at.call.clone())
            .collect();
        for call in calls {
            call();
        }
    }

    /// The socket opened: anything on screen reads again, through any hint it missed. The dashboard's listeners hear
    /// it only on a re-open, as the JS socket it replaced did (its first read is already under way when it connects).
    fn notify_open(&self, again: bool) {
        self.notify(STATUS);
        self.notify(RESETS);
        if again {
            self.notify(ACCOUNTS);
        }
    }

    /// Remember one hint id; `false` when it was already seen.
    fn remember(&mut self, id: &str) -> bool {
        if !self.ids.insert(id.to_string()) {
            return false;
        }
        self.seen.push_back(id.to_string());
        while self.seen.len() > SEEN_MAX {
            if let Some(old) = self.seen.pop_front() {
                self.ids.remove(&old);
            }
        }
        true
    }

    /// A fresh hint id: the clock, this channel's serial and a per-page random salt, so two tabs publishing in the
    /// same millisecond still differ.
    fn next_id(&mut self, now: i64, salt: &str) -> String {
        self.serial += 1;
        format!("{now}:{}-{salt}", self.serial)
    }

    /// A hint's text: dispatch it by kind, and remember a reset hint's id.
    fn receive(&mut self, text: &str) -> Received {
        let Ok(serde_json::Value::Object(hint)) = serde_json::from_str::<serde_json::Value>(text)
        else {
            return Received::Ignored;
        };
        let kind = match hint.get("type") {
            Some(serde_json::Value::String(kind)) => kind.as_str(),
            _ => return Received::Ignored,
        };
        match kind {
            STATUS => {
                self.notify(STATUS);
                Received::Status
            }
            RESETS => {
                let id = match hint.get("id") {
                    Some(serde_json::Value::String(id)) => id.clone(),
                    // A hint with no id is still a hint: it gets one nobody else can repeat.
                    _ => format!("anon:{}", self.next_id(0, "hint")),
                };
                if !self.remember(&id) {
                    return Received::Ignored;
                }
                self.notify(RESETS);
                Received::Reset
            }
            ACCOUNTS => {
                self.notify(ACCOUNTS);
                Received::Accounts
            }
            _ => Received::Ignored,
        }
    }
}

/// One page's channel: the core plus the socket, the peer relay and the retry chain.
#[derive(Clone)]
pub struct Hints {
    state: Rc<State>,
}

/// A browser listener held until `stop` removes it.
struct Owned {
    target: web_sys::EventTarget,
    event: &'static str,
    closure: Closure<dyn FnMut(web_sys::Event)>,
}

/// A socket or channel handler, held while its object may call it.
type Handler = Option<Closure<dyn FnMut(web_sys::MessageEvent)>>;

struct State {
    core: RefCell<Core>,
    socket: RefCell<Option<web_sys::WebSocket>>,
    channel: RefCell<Option<web_sys::BroadcastChannel>>,
    listeners: RefCell<Vec<Owned>>,
    on_message: RefCell<Handler>,
    on_broadcast: RefCell<Handler>,
    on_open: RefCell<Option<Closure<dyn FnMut()>>>,
    on_close: RefCell<Option<Closure<dyn FnMut()>>>,
    retry: Cell<Option<i32>>,
    retry_run: RefCell<Option<Closure<dyn FnMut()>>>,
    delay: Cell<u32>,
    generation: Cell<u64>,
    running: Cell<bool>,
    /// `/api/auth/check` said this connection may not open `/ws`: no more attempts until a new start.
    blocked: Cell<bool>,
    /// This page's socket has opened once (a re-open re-reads the dashboard's accounts).
    opened: Cell<bool>,
}

thread_local! {
    static HINTS: RefCell<Option<Hints>> = const { RefCell::new(None) };
}

fn shared() -> Hints {
    HINTS.with(|hints| {
        let mut hints = hints.borrow_mut();
        hints
            .get_or_insert_with(|| Hints {
                state: Rc::new(State {
                    core: RefCell::new(Core::default()),
                    socket: RefCell::new(None),
                    channel: RefCell::new(None),
                    listeners: RefCell::new(Vec::new()),
                    on_message: RefCell::new(None),
                    on_broadcast: RefCell::new(None),
                    on_open: RefCell::new(None),
                    on_close: RefCell::new(None),
                    retry: Cell::new(None),
                    retry_run: RefCell::new(None),
                    delay: Cell::new(1_000),
                    generation: Cell::new(0),
                    running: Cell::new(false),
                    blocked: Cell::new(false),
                    opened: Cell::new(false),
                }),
            })
            .clone()
    })
}

/// A page's subscription. Dropping it removes the listener, and the connection stops with the last one.
pub struct Subscription {
    state: Rc<State>,
    id: u64,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let left = self.state.core.borrow_mut().unsubscribe(self.id);
        if left == 0 {
            stop(&self.state);
        }
    }
}

/// Subscribe to one hint kind; the first subscriber starts the connection.
pub fn subscribe(kind: &'static str, listener: impl Fn() + 'static) -> Subscription {
    let hints = shared();
    let state = hints.state.clone();
    let (id, count) = state.core.borrow_mut().subscribe(kind, Rc::new(listener));
    if count == 1 {
        start(&state);
    }
    Subscription { state, id }
}

/// Send a reset hint to the other tabs (`BroadcastChannel`, then `localStorage`). The sender's own listeners are not
/// notified: the page that claims a reset redraws from the server's answer.
pub fn publish() {
    let hints = shared();
    let state = hints.state.clone();
    let mut core = state.core.borrow_mut();
    let id = core.next_id(
        js_sys::Date::now() as i64,
        &format!("{}", js_sys::Math::random()),
    );
    core.remember(&id);
    drop(core);
    let hint = serde_json::json!({ "type": RESETS, "id": id }).to_string();
    relay(&state, &hint);
}

/// Start the connection: the peer relay, the wake-up listeners, and the first check-gated attempt.
fn start(state: &Rc<State>) {
    state.running.set(true);
    state.blocked.set(false);
    state.generation.set(state.generation.get() + 1);
    state.delay.set(1_000);
    let target = target_of(&window());
    listen(state, &target, "focus");
    listen(state, &target, "online");
    listen(state, &target, crate::SHOWN_EVENT);
    let target = target_of(&document());
    listen(state, &target, "visibilitychange");
    listen_storage(state);
    if let Ok(channel) = web_sys::BroadcastChannel::new(BUS_KEY) {
        let me = state.clone();
        let closure = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(
            move |event: web_sys::MessageEvent| {
                if let Some(text) = hint_text(&event.data()) {
                    // A peer's hint is not relayed again (its own publish already did).
                    me.core.borrow_mut().receive(&text);
                }
            },
        );
        channel.set_onmessage(Some(closure.as_ref().unchecked_ref()));
        *state.on_broadcast.borrow_mut() = Some(closure);
        *state.channel.borrow_mut() = Some(channel);
    }
    resume(state);
}

/// The state's listeners, removed at stop.
fn listen(state: &Rc<State>, target: &web_sys::EventTarget, event: &'static str) {
    let me = state.clone();
    let closure = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
        me.core.borrow().notify(RESETS);
    });
    let _ = target.add_event_listener_with_callback(event, closure.as_ref().unchecked_ref());
    state.listeners.borrow_mut().push(Owned {
        target: target.clone(),
        event,
        closure,
    });
}

/// A window or document as the event target it also is (the same JS object, typed for `add_event_listener`).
fn target_of<T: JsCast>(value: &T) -> web_sys::EventTarget {
    let target: &web_sys::EventTarget = value.unchecked_ref();
    target.clone()
}

/// `storage` (the relay's fallback). An unreadable value still means "something changed": the reset listeners read.
fn listen_storage(state: &Rc<State>) {
    let target = target_of(&window());
    let me = state.clone();
    let closure = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
        let Ok(event) = event.dyn_into::<web_sys::StorageEvent>() else {
            return;
        };
        if event.key().as_deref() != Some(BUS_KEY) {
            return;
        }
        match event.new_value() {
            Some(text) if me.core.borrow_mut().receive(&text) == Received::Reset => {}
            Some(_) => {}
            None => me.core.borrow().notify(RESETS),
        }
    });
    let _ = target.add_event_listener_with_callback("storage", closure.as_ref().unchecked_ref());
    state.listeners.borrow_mut().push(Owned {
        target,
        event: "storage",
        closure,
    });
}

/// Stop the connection and the listeners; the subscribers are already gone.
fn stop(state: &Rc<State>) {
    state.running.set(false);
    state.generation.set(state.generation.get() + 1);
    state.delay.set(1_000);
    state.blocked.set(false);
    if let Some(handle) = state.retry.take() {
        window().clear_timeout_with_handle(handle);
    }
    state.retry_run.borrow_mut().take();
    if let Some(socket) = state.socket.borrow_mut().take() {
        socket.set_onopen(None);
        socket.set_onmessage(None);
        socket.set_onclose(None);
        let _ = socket.close();
    }
    state.on_open.borrow_mut().take();
    state.on_message.borrow_mut().take();
    state.on_close.borrow_mut().take();
    if let Some(channel) = state.channel.borrow_mut().take() {
        channel.set_onmessage(None);
        channel.close();
    }
    state.on_broadcast.borrow_mut().take();
    for held in state.listeners.borrow_mut().drain(..) {
        let _ = held
            .target
            .remove_event_listener_with_callback(held.event, held.closure.as_ref().unchecked_ref());
    }
}

/// Ask `/api/auth/check` before every attempt: a refused upgrade must not be retried (and logged) forever.
fn resume(state: &Rc<State>) {
    if !state.running.get() || state.blocked.get() {
        return;
    }
    let generation = state.generation.get();
    let me = state.clone();
    spawn_local(async move {
        let answer = match send("GET", "/api/auth/check", None).await {
            Ok((200, text)) => serde_json::from_str::<serde_json::Value>(&text).ok(),
            _ => None,
        };
        if !me.running.get() || me.generation.get() != generation {
            return;
        }
        match resume_decision(answer.as_ref()) {
            Resume::Connect => connect(&me),
            Resume::Blocked => me.blocked.set(true),
            Resume::Retry => retry(&me),
        }
    });
}

/// What `/api/auth/check`'s answer means. Only an explicit `wsAllowed: false` is a definitive refusal (signed
/// out, or an upgrade the server refuses); a body that is not that answer at all — a proxy's error page, a
/// truncated read — backs off and asks again instead of leaving the page on a socket it never reopens.
#[derive(Debug, PartialEq, Eq)]
enum Resume {
    Connect,
    Blocked,
    Retry,
}

fn resume_decision(answer: Option<&serde_json::Value>) -> Resume {
    match answer.and_then(|value| value.get("wsAllowed")) {
        Some(serde_json::Value::Bool(true)) => Resume::Connect,
        Some(serde_json::Value::Bool(false)) => Resume::Blocked,
        _ => Resume::Retry,
    }
}

/// Try again after the backoff delay (1 s doubling to 30 s).
fn retry(state: &Rc<State>) {
    if !state.running.get() || state.blocked.get() {
        return;
    }
    if let Some(handle) = state.retry.take() {
        window().clear_timeout_with_handle(handle);
    }
    let delay = state.delay.get();
    state.delay.set((delay * 2).min(30_000));
    let me = state.clone();
    let closure = Closure::<dyn FnMut()>::new(move || resume(&me));
    let handle = window().set_timeout_with_callback_and_timeout_and_arguments_0(
        closure.as_ref().unchecked_ref(),
        delay as i32,
    );
    if let Ok(handle) = handle {
        state.retry.set(Some(handle));
    }
    *state.retry_run.borrow_mut() = Some(closure);
}

/// Open the socket and wire its three answers.
fn connect(state: &Rc<State>) {
    if !state.running.get() || state.blocked.get() {
        return;
    }
    // One attempt at a time: an answer that arrives while a retry is armed replaces it.
    if let Some(handle) = state.retry.take() {
        window().clear_timeout_with_handle(handle);
    }
    state.retry_run.borrow_mut().take();
    let location = window().location();
    let scheme = if location.protocol().unwrap_or_default() == "https:" {
        "wss"
    } else {
        "ws"
    };
    let host = location.host().unwrap_or_default();
    let Ok(socket) = web_sys::WebSocket::new(&format!("{scheme}://{host}/ws")) else {
        retry(state);
        return;
    };

    let me = state.clone();
    let on_open = Closure::<dyn FnMut()>::new(move || {
        me.delay.set(1_000);
        let again = me.opened.get();
        me.opened.set(true);
        // The connection (re)opened: anything on screen reads again, through any missed hint.
        me.core.borrow().notify_open(again);
    });
    socket.set_onopen(Some(on_open.as_ref().unchecked_ref()));

    let me = state.clone();
    let on_message =
        Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
            let Some(text) = hint_text(&event.data()) else {
                return;
            };
            let received = me.core.borrow_mut().receive(&text);
            if received == Received::Reset {
                // A hint from the server goes to the other tabs; their pages, and this one, then read again.
                relay(&me, &text);
            }
        });
    socket.set_onmessage(Some(on_message.as_ref().unchecked_ref()));

    let me = state.clone();
    let on_close = Closure::<dyn FnMut()>::new(move || {
        // A closed connection means the server may have sent something this page missed.
        let generation = me.generation.get();
        me.core.borrow().notify(RESETS);
        // A listener may stop and subscribe again inside notify(): that start owns the next socket, and this
        // close must not arm a second retry for a connection that no longer exists (cl-reset-live-retry-L).
        if me.running.get() && me.generation.get() == generation && !me.blocked.get() {
            retry(&me);
        }
    });
    socket.set_onclose(Some(on_close.as_ref().unchecked_ref()));

    *state.on_open.borrow_mut() = Some(on_open);
    *state.on_message.borrow_mut() = Some(on_message);
    *state.on_close.borrow_mut() = Some(on_close);
    if let Some(previous) = state.socket.borrow_mut().replace(socket) {
        // Its own close must not arm a second retry.
        previous.set_onclose(None);
        previous.set_onopen(None);
        previous.set_onmessage(None);
        let _ = previous.close();
    }
}

/// `{type, id}` as text, from a string or from an already-parsed peer value.
fn hint_text(value: &JsValue) -> Option<String> {
    if let Some(text) = value.as_string() {
        return Some(text);
    }
    js_sys::JSON::stringify(value).ok().map(String::from)
}

/// The hint to the other tabs: `BroadcastChannel` first, `localStorage` as the fallback.
fn relay(state: &Rc<State>, text: &str) {
    if let Some(channel) = state.channel.borrow().as_ref() {
        let _ = channel.post_message(&JsValue::from_str(text));
    }
    if let Some(storage) = window().local_storage().ok().flatten() {
        let _ = storage.set_item(BUS_KEY, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::Cell;

    fn counted() -> (Rc<Cell<u32>>, Rc<dyn Fn()>) {
        let count = Rc::new(Cell::new(0));
        let seen = count.clone();
        (count, Rc::new(move || seen.set(seen.get() + 1)))
    }

    #[test]
    fn only_an_explicit_refusal_stops_the_resume_retries() {
        // cl-reset-live-retry-L: a 200 body that is not the auth check's answer (a proxy's error page, a
        // truncated read) used to be read as a definitive sign-out and left the page with no socket.
        assert_eq!(resume_decision(None), Resume::Retry);
        assert_eq!(resume_decision(Some(&json!({}))), Resume::Retry);
        assert_eq!(
            resume_decision(Some(&json!({"authenticated": true}))),
            Resume::Retry
        );
        assert_eq!(
            resume_decision(Some(&json!({"wsAllowed": "yes"}))),
            Resume::Retry
        );
        assert_eq!(
            resume_decision(Some(&json!({"authenticated": true, "wsAllowed": true}))),
            Resume::Connect
        );
        assert_eq!(
            resume_decision(Some(&json!({"authenticated": false, "wsAllowed": false}))),
            Resume::Blocked
        );
    }

    #[test]
    fn a_hint_is_dispatched_by_its_type() {
        let mut core = Core::default();
        let (status, on_status) = counted();
        let (resets, on_reset) = counted();
        let (accounts, on_accounts) = counted();
        core.subscribe(STATUS, on_status);
        core.subscribe(RESETS, on_reset);
        core.subscribe(ACCOUNTS, on_accounts);
        assert_eq!(
            core.receive("{\"type\":\"status-changed\"}"),
            Received::Status
        );
        assert_eq!((status.get(), resets.get()), (1, 0));
        assert_eq!(
            core.receive("{\"type\":\"reset-claims-changed\",\"id\":\"a\"}"),
            Received::Reset
        );
        assert_eq!((status.get(), resets.get()), (1, 1));
        // The dashboard's hint reads its accounts again; it is not relayed to the other tabs (only a reset is).
        assert_eq!(
            core.receive("{\"type\":\"accounts-changed\"}"),
            Received::Accounts
        );
        assert_eq!((accounts.get(), status.get(), resets.get()), (1, 1, 1));
        // Everything else is ignored, including unreadable text and a bare string.
        for text in [
            "{\"type\":\"hello\"}",
            "not json",
            "\"status-changed\"",
            "{\"id\":\"b\"}",
        ] {
            assert_eq!(core.receive(text), Received::Ignored, "{text}");
        }
        assert_eq!((status.get(), resets.get(), accounts.get()), (1, 1, 1));
    }

    #[test]
    fn a_socket_opens_and_reopens_the_reads_it_holds() {
        let mut core = Core::default();
        let (status, on_status) = counted();
        let (resets, on_reset) = counted();
        let (accounts, on_accounts) = counted();
        core.subscribe(STATUS, on_status);
        core.subscribe(RESETS, on_reset);
        core.subscribe(ACCOUNTS, on_accounts);
        // The first open: the page's own first read is already under way, so the dashboard is not told (the JS
        // socket it replaced skipped it too); Status and the reset channel read again as they always did.
        core.notify_open(false);
        assert_eq!((status.get(), resets.get(), accounts.get()), (1, 1, 0));
        // A re-open: anything on screen reads again, through any hint it missed — the dashboard too.
        core.notify_open(true);
        assert_eq!((status.get(), resets.get(), accounts.get()), (2, 2, 1));
    }

    #[test]
    fn a_repeated_id_notifies_once_and_the_128_newest_are_remembered() {
        let mut core = Core::default();
        let (resets, on_reset) = counted();
        core.subscribe(RESETS, on_reset);
        let hint = "{\"type\":\"reset-claims-changed\",\"id\":\"same\"}";
        assert_eq!(core.receive(hint), Received::Reset);
        assert_eq!(core.receive(hint), Received::Ignored);
        assert_eq!(resets.get(), 1);
        // A hint with no id still notifies (it cannot be de-duplicated, so it is given a private id).
        assert_eq!(
            core.receive("{\"type\":\"reset-claims-changed\"}"),
            Received::Reset
        );
        assert_eq!(
            core.receive("{\"type\":\"reset-claims-changed\"}"),
            Received::Reset
        );
        assert_eq!(resets.get(), 3);
        // The 129th distinct id evicts the first, which then notifies again.
        for n in 0..128 {
            core.receive(&format!(
                "{{\"type\":\"reset-claims-changed\",\"id\":\"id-{n}\"}}"
            ));
        }
        assert_eq!(resets.get(), 131);
        core.receive(hint);
        assert_eq!(resets.get(), 132);
    }

    #[test]
    fn the_last_listener_stops_the_count_and_others_stay() {
        let mut core = Core::default();
        let (_, on_status) = counted();
        let (_, on_reset) = counted();
        let (status_id, count) = core.subscribe(STATUS, on_status);
        assert_eq!(count, 1);
        let (reset_id, count) = core.subscribe(RESETS, on_reset);
        assert_eq!(count, 2);
        assert_eq!(core.unsubscribe(status_id), 1);
        assert_eq!(core.unsubscribe(reset_id), 0);
        assert_eq!(core.unsubscribe(reset_id), 0);
    }

    #[test]
    fn a_new_id_is_the_clock_the_serial_and_a_salt() {
        let mut core = Core::default();
        let a = core.next_id(1_794_408_420_000, "0.5");
        let b = core.next_id(1_794_408_420_000, "0.5");
        assert_ne!(a, b);
        assert_eq!(a, "1794408420000:1-0.5");
        assert_eq!(b, "1794408420000:2-0.5");
        // Two tabs quoting the same clock and serial differ by the salt.
        let mut other = Core::default();
        assert_ne!(other.next_id(1_794_408_420_000, "0.7"), a);
    }

    #[test]
    fn a_published_id_is_remembered_so_its_own_echo_is_ignored() {
        let mut core = Core::default();
        let (resets, on_reset) = counted();
        core.subscribe(RESETS, on_reset);
        let id = core.next_id(1, "salt");
        assert!(core.remember(&id));
        assert!(!core.remember(&id));
        // The peer tab gets its own copy of the hint: this page already saw it.
        assert_eq!(
            core.receive(&format!(
                "{{\"type\":\"reset-claims-changed\",\"id\":{id:?}}}"
            )),
            Received::Ignored
        );
        assert_eq!(resets.get(), 0);
    }
}
