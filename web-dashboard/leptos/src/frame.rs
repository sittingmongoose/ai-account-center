use crate::Page;
use crate::dash::{self, DashCtx};
use crate::home::HomePage;
use crate::refreshing::{self, Refreshing};
use crate::session::{self, SessionView};
use crate::ui::*;
use crate::{accounts, analytics, details, live, scoreboard, status};
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::Closure;

#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub id: u64,
    pub kind: String,
    pub title: String,
    pub body: String,
}

#[derive(Clone, Copy)]
pub struct FrameCtx {
    pub route: RwSignal<Page>,
    infos: RwSignal<Vec<(Page, u64, ChromeInfo)>>,
    next_info: RwSignal<u64>,
    pub menu_open: RwSignal<bool>,
    pub new_build: RwSignal<String>,
    pub dismissed_build: RwSignal<String>,
    pub dismissed_until: RwSignal<f64>,
    pub toasts: RwSignal<Vec<Toast>>,
    pub username: RwSignal<String>,
    next_toast: RwSignal<u64>,
    pub dash: DashCtx,
    pub theme: RwSignal<String>,
    ready: RwSignal<u8>,
    refreshing: RwSignal<Refreshing>,
}

fn push_history(path: &str, replace: bool) {
    let Ok(history) = window().history() else {
        return;
    };
    let location = window().location();
    let hash = if replace {
        location.hash().unwrap_or_default()
    } else {
        String::new()
    };
    let url = crate::frame_url(path, &location.search().unwrap_or_default(), &hash);
    let _ = if replace {
        history.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&url))
    } else {
        history.push_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&url))
    };
}

pub(crate) fn mark_ready_when(page: Page, drawn: impl Fn() -> bool + 'static) {
    let Some(ctx) = use_context::<FrameCtx>() else {
        return;
    };
    Effect::new(move |done: Option<bool>| {
        if done == Some(true) {
            return true;
        }
        if drawn() {
            ctx.mark_ready(page);
            return true;
        }
        false
    });
}

fn follow_boot(ctx: FrameCtx, view: RwSignal<SessionView>) {
    let waited = RwSignal::new(false);
    let _ = set_timeout(
        move || {
            let _ = waited.try_set(true);
        },
        std::time::Duration::from_millis(crate::ui::splash::BOOT_DATA_WAIT_MS),
    );
    Effect::new(move |done: Option<bool>| {
        if done == Some(true) {
            return true;
        }
        let (signed_in, loading) = view.with(|v| (v.signed_in, v.state == "loading"));
        let wait = if signed_in {
            !ctx.is_ready(ctx.route.get()) && !waited.get()
        } else {
            loading
        };
        if wait {
            return false;
        }
        crate::ui::splash::dismiss_boot(crate::ui::motion_on());
        true
    });
}

impl FrameCtx {
    fn new(initial: Page) -> Self {
        FrameCtx {
            route: RwSignal::new(initial),
            infos: RwSignal::new(Vec::new()),
            next_info: RwSignal::new(0),
            menu_open: RwSignal::new(false),
            new_build: RwSignal::new(String::new()),
            dismissed_build: RwSignal::new(String::new()),
            dismissed_until: RwSignal::new(0.0),
            toasts: RwSignal::new(Vec::new()),
            username: RwSignal::new(String::new()),
            next_toast: RwSignal::new(0),
            dash: DashCtx::new(),
            theme: RwSignal::new("auto".into()),
            ready: RwSignal::new(0),
            refreshing: RwSignal::new(Refreshing::default()),
        }
    }

    pub fn mark_ready(&self, page: Page) {
        let bit = 1u8 << page as u8;
        if self.ready.try_with_untracked(|r| r & bit == 0) == Some(true) {
            self.ready.update(|r| *r |= bit);
        }
    }

    pub fn is_ready(&self, page: Page) -> bool {
        self.ready.with(|r| r & (1u8 << page as u8) != 0)
    }

    pub fn go(&self, page: Page) {
        self.menu_open.set(false);
        if self.route.get_untracked() == page {
            return;
        }
        push_history(page.path(), false);
        self.show(page);
    }

    fn show(&self, page: Page) {
        self.route.set(page);
        crate::set_active(page);
        window().scroll_to_with_x_and_y(0.0, 0.0);
        remember_page(page);
    }

    pub fn register(&self, page: Page, info: ChromeInfo) -> u64 {
        let id = self.next_info.get_untracked() + 1;
        self.next_info.set(id);
        self.infos.update(|all| {
            all.retain(|(p, _, _)| *p != page);
            all.push((page, id, info));
        });
        id
    }

    pub fn unregister(&self, page: Page, id: u64) {
        self.infos
            .try_update_untracked(|all| all.retain(|(p, i, _)| !(*p == page && *i == id)));
    }

    pub fn info(&self) -> Option<ChromeInfo> {
        let page = self.route.get();
        self.infos.with(|all| {
            all.iter()
                .find(|(p, _, _)| *p == page)
                .map(|(_, _, info)| *info)
        })
    }

    pub fn refresh(&self) {
        let Some(done) = refreshing::press(self.refreshing) else {
            return;
        };
        if self.route.get_untracked().reads_dashboard() {
            self.dash.command_then("refresh", Some(done));
        } else if let Some(info) = self.infos.with_untracked(|all| {
            let page = self.route.get_untracked();
            all.iter()
                .find(|(p, _, _)| *p == page)
                .map(|(_, _, info)| *info)
        }) {
            info.refresh.run(done);
        } else {
            done.finished();
        }
    }

    pub fn is_refreshing(&self) -> bool {
        self.refreshing.with(|r| r.on())
    }

    pub fn update_apps(&self) {
        self.go(Page::Accounts);
        self.dash.command("update-apps");
    }

    pub fn set_theme(&self, mode: &str) {
        apply_theme(mode);
        self.theme.set(mode.to_string());
    }

    pub fn sign_out(&self) {
        if self.dash.sign_out().is_none() {
            session::sign_out(*self);
        }
    }

    pub fn toast(&self, kind: &str, title: &str, body: &str, ms: i32) {
        let id = self.next_toast.get_untracked() + 1;
        self.next_toast.set(id);
        self.toasts.update(|all| {
            all.push(Toast {
                id,
                kind: kind.into(),
                title: title.into(),
                body: body.into(),
            });
            if all.len() > 4 {
                all.remove(0);
            }
        });
        let toasts = self.toasts;
        let dismiss =
            Closure::once_into_js(move || toasts.update(|all| all.retain(|t| t.id != id)));
        let _ = window().set_timeout_with_callback_and_timeout_and_arguments_0(
            dismiss.unchecked_ref(),
            ms.max(2000),
        );
    }
}

const LAST_PAGE_KEY: &str = "aac-last-page";

pub(crate) fn reopen_target(fresh: bool, on: Page, stored: Option<&str>) -> Option<Page> {
    if !fresh || on != Page::Home {
        return None;
    }
    Page::from_id(stored?).filter(|p| *p != Page::Home)
}

pub(crate) fn landing_page(fresh: bool, on: Page, stored: Option<&str>) -> Page {
    reopen_target(fresh, on, stored).unwrap_or(on)
}

fn remember_page(page: Page) {
    if let Some(s) = window().local_storage().ok().flatten() {
        let _ = s.set_item(LAST_PAGE_KEY, page.id());
    }
}

fn reopen_last_page(ctx: FrameCtx, view: RwSignal<SessionView>) {
    Effect::new(move |done: Option<bool>| {
        let (signed_in, fresh) = view.with(|v| (v.signed_in, v.fresh));
        if !signed_in {
            return false;
        }
        if done == Some(true) {
            return true;
        }
        let stored = window()
            .local_storage()
            .ok()
            .flatten()
            .and_then(|s| s.get_item(LAST_PAGE_KEY).ok().flatten());
        let on = ctx.route.get_untracked();
        match landing_page(fresh, on, stored.as_deref()) {
            page if page != on => ctx.go(page),
            page => remember_page(page),
        }
        true
    });
}

fn follow_history(ctx: FrameCtx) {
    let handler = Closure::<dyn Fn()>::new(move || {
        if crate::overlay_history::popped() {
            ctx.dash.back();
            return;
        }
        let location = window().location();
        let page = crate::page_from_location(
            &location.pathname().unwrap_or_default(),
            &location.search().unwrap_or_default(),
        );
        if page != ctx.route.get_untracked() {
            ctx.show(page);
        }
    });
    let _ = window().add_event_listener_with_callback("popstate", handler.as_ref().unchecked_ref());
    handler.forget();
}

fn warm_offline_copies() {
    let navigator = window().navigator();
    let workers = js_sys::Reflect::get(&navigator, &"serviceWorker".into())
        .unwrap_or(wasm_bindgen::JsValue::UNDEFINED);
    if workers.is_undefined() {
        return;
    }
    let options = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&options, &"scope".into(), &"/".into());
    let _ = js_sys::Reflect::set(&options, &"updateViaCache".into(), &"none".into());
    if let Ok(register) = js_sys::Reflect::get(&workers, &"register".into())
        && let Some(register) = register.dyn_ref::<js_sys::Function>()
        && let Some(promise) = register
            .call2(&workers, &"/sw.js".into(), &options.into())
            .ok()
            .and_then(|p| p.dyn_into::<js_sys::Promise>().ok())
    {
        leptos::task::spawn_local(async move {
            let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
        });
    }
    let warm = Closure::once_into_js(move || {
        if !window().navigator().on_line() {
            return;
        }
        let _ = window().fetch_with_str("/");
        for page in Page::ALL {
            let _ = window().fetch_with_str(page.path());
        }
    });
    let _ =
        window().set_timeout_with_callback_and_timeout_and_arguments_0(warm.unchecked_ref(), 4000);
}

pub fn build_id(html_or_href: &str) -> Option<String> {
    html_or_href.split("/pkg/").skip(1).find_map(|path| {
        let (id, file) = path.split_once('/')?;
        let name = file.split(['"', '\'', '?', '#', ' ', '>']).next()?;
        (name == "aac_web.js"
            && !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .then(|| id.to_string())
    })
}

fn page_version(html: &str) -> Option<(String, String)> {
    let runtime = build_id(html)?;
    let version = html
        .split_once(r#"data-aac-page=""#)
        .and_then(|(_, tail)| tail.split_once('"'))
        .map(|(hash, _)| hash)
        .filter(|hash| hash.len() == 12 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(|hash| format!("{runtime}-{hash}"))
        .unwrap_or_else(|| runtime.clone());
    Some((runtime, version))
}

pub(crate) fn runtime_paths(served: &str) -> [String; 2] {
    [
        format!("/pkg/{served}/aac_web.js"),
        format!("/pkg/{served}/aac_web_bg.wasm"),
    ]
}

fn warm_runtime(served: &str) {
    for path in runtime_paths(served) {
        let _ = window().fetch_with_str(&path);
    }
}

pub(crate) fn should_offer(served: &str, dismissed: &str, dismissed_until: f64, now: f64) -> bool {
    served != dismissed || now >= dismissed_until
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BuildAction {
    HandOver,
    Announce,
    Silent,
}

pub(crate) fn build_action(
    state: WorkerState,
    resumed: bool,
    busy: bool,
    handing_over: bool,
    update_failed: bool,
) -> BuildAction {
    if handing_over {
        BuildAction::Silent
    } else if update_failed {
        BuildAction::Announce
    } else if state.ready() && resumed && !busy {
        BuildAction::HandOver
    } else if state.ready() || state == WorkerState::Installing {
        BuildAction::Announce
    } else {
        BuildAction::Silent
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkerState {
    Unmanaged,
    Waiting,
    Replaced,
    Installing,
    Current,
}

impl WorkerState {
    pub(crate) fn ready(self) -> bool {
        matches!(
            self,
            WorkerState::Unmanaged | WorkerState::Waiting | WorkerState::Replaced
        )
    }
}

pub(crate) fn worker_state(
    registered: bool,
    waiting: bool,
    replaced: bool,
    installing: bool,
) -> WorkerState {
    if !registered {
        WorkerState::Unmanaged
    } else if waiting {
        WorkerState::Waiting
    } else if replaced {
        WorkerState::Replaced
    } else if installing {
        WorkerState::Installing
    } else {
        WorkerState::Current
    }
}

const INSTALL_WAIT_MS: u32 = 30_000;
const TAKEOVER_WAIT_MS: u32 = 10_000;

thread_local! {
    static CONTROLLER_CHANGES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static REPLACED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static HANDING_OVER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn workers() -> Option<web_sys::ServiceWorkerContainer> {
    js_sys::Reflect::get(&window().navigator(), &"serviceWorker".into())
        .ok()
        .and_then(|w| w.dyn_into::<web_sys::ServiceWorkerContainer>().ok())
}

async fn registration() -> Option<web_sys::ServiceWorkerRegistration> {
    let container = workers()?;
    wasm_bindgen_futures::JsFuture::from(container.get_registration())
        .await
        .ok()
        .and_then(|r| r.dyn_into::<web_sys::ServiceWorkerRegistration>().ok())
}

fn state_of(registration: Option<&web_sys::ServiceWorkerRegistration>) -> WorkerState {
    match registration {
        None => worker_state(false, false, false, false),
        Some(r) => worker_state(
            true,
            r.waiting().is_some(),
            REPLACED.with(|c| c.get()),
            r.installing().is_some(),
        ),
    }
}

async fn sleep(ms: u32) {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        let _ = window().set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms as i32);
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

async fn prepare(
    wait_ms: u32,
) -> (
    WorkerState,
    Option<web_sys::ServiceWorkerRegistration>,
    bool,
) {
    let registration = registration().await;
    let state = state_of(registration.as_ref());
    let Some(r) = registration else {
        return (state, None, false);
    };
    if state.ready() {
        return (state, Some(r), false);
    }
    let mut failed = false;
    if state == WorkerState::Current {
        match r.update() {
            Ok(promise) => {
                if wasm_bindgen_futures::JsFuture::from(promise).await.is_err() {
                    failed = true;
                }
            }
            Err(_) => failed = true,
        }
    }
    let mut waited = 0;
    loop {
        let state = state_of(Some(&r));
        if state.ready() || waited >= wait_ms {
            return (state, Some(r), failed);
        }
        sleep(250).await;
        waited += 250;
    }
}

async fn active_copy_serves(served: &str) -> bool {
    let Ok(caches) = window().caches() else {
        return false;
    };
    let Ok(names) = wasm_bindgen_futures::JsFuture::from(caches.keys()).await else {
        return false;
    };
    let Ok(names) = names.dyn_into::<js_sys::Array>() else {
        return false;
    };
    for name in names.iter() {
        let Ok(name) = name.as_string().ok_or(()) else {
            continue;
        };
        let Ok(cache) = wasm_bindgen_futures::JsFuture::from(caches.open(&name)).await else {
            continue;
        };
        let Ok(cache) = cache.dyn_into::<web_sys::Cache>() else {
            continue;
        };
        let Ok(response) = wasm_bindgen_futures::JsFuture::from(cache.match_with_str("/")).await
        else {
            continue;
        };
        if response.is_undefined() || response.is_null() {
            continue;
        }
        let Ok(response) = response.dyn_into::<web_sys::Response>() else {
            continue;
        };
        let Ok(promise) = response.text() else {
            continue;
        };
        if let Ok(text) = wasm_bindgen_futures::JsFuture::from(promise).await
            && let Some(text) = text.as_string()
            && page_version(&text).is_some_and(|(_, held)| held == served)
        {
            return true;
        }
    }
    false
}

pub(crate) fn hand_over_reloads(state: WorkerState, active_newer: bool) -> bool {
    match state {
        WorkerState::Waiting | WorkerState::Replaced | WorkerState::Unmanaged => true,
        WorkerState::Current => active_newer,
        WorkerState::Installing => false,
    }
}

fn still_offered(ctx: FrameCtx, served: &str) -> bool {
    let until = ctx.dismissed_until.get_untracked();
    ctx.dismissed_build
        .with_untracked(|dismissed| should_offer(served, dismissed, until, js_sys::Date::now()))
}

async fn hand_over(ctx: FrameCtx, served: &str) {
    if HANDING_OVER.with(|h| h.replace(true)) {
        return;
    }
    let (state, registration, _) = prepare(INSTALL_WAIT_MS).await;
    let waiting = registration
        .as_ref()
        .and_then(|r| r.waiting())
        .filter(|_| state == WorkerState::Waiting);
    let taken = if let Some(waiting) = waiting.filter(|_| still_offered(ctx, served)) {
        let seen = CONTROLLER_CHANGES.with(|c| c.get());
        let message = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&message, &"type".into(), &"activate-now".into());
        if let Some(active) = registration.as_ref().and_then(|r| r.active()) {
            let _ = active.post_message(&message);
        }
        if waiting.post_message(&message).is_ok() {
            let mut waited = 0;
            while CONTROLLER_CHANGES.with(|c| c.get()) == seen
                && waited < TAKEOVER_WAIT_MS
                && still_offered(ctx, served)
            {
                sleep(100).await;
                waited += 100;
            }
        }
        true
    } else {
        let active_newer = state == WorkerState::Current && active_copy_serves(served).await;
        hand_over_reloads(state, active_newer)
    };
    if !taken || !still_offered(ctx, served) || window().location().reload().is_err() {
        HANDING_OVER.with(|h| h.set(false));
    }
}

fn watch_workers(on_change: std::rc::Rc<dyn Fn(bool)>) {
    let Some(container) = workers() else { return };
    let first_claim = std::cell::Cell::new(container.controller().is_none());
    let changed = Closure::<dyn Fn()>::new(move || {
        CONTROLLER_CHANGES.with(|c| c.set(c.get() + 1));
        if first_claim.replace(false) {
            return;
        }
        REPLACED.with(|r| r.set(true));
        if !HANDING_OVER.with(|h| h.get()) {
            on_change(false);
        }
    });
    let _ = container
        .add_event_listener_with_callback("controllerchange", changed.as_ref().unchecked_ref());
    changed.forget();
}

fn watch_build(ctx: FrameCtx) {
    let running = document()
        .query_selector("link[rel=\"modulepreload\"]")
        .ok()
        .flatten()
        .and_then(|link| page_version(&link.outer_html()))
        .map(|(_, version)| version);
    let Some(running) = running else { return };
    let check = std::rc::Rc::new(move |resumed: bool| {
        if !window().navigator().on_line() {
            return;
        }
        let running = running.clone();
        leptos::task::spawn_local(async move {
            let init = web_sys::RequestInit::new();
            init.set_cache(web_sys::RequestCache::NoStore);
            init.set_credentials(web_sys::RequestCredentials::SameOrigin);
            let path = window()
                .location()
                .pathname()
                .unwrap_or_else(|_| "/app/home".into());
            let Ok(response) = wasm_bindgen_futures::JsFuture::from(
                window().fetch_with_str_and_init(&path, &init),
            )
            .await
            .and_then(|r| r.dyn_into::<web_sys::Response>()) else {
                return;
            };
            if !response.ok() {
                return;
            }
            let Some(text) = response
                .text()
                .ok()
                .map(wasm_bindgen_futures::JsFuture::from)
            else {
                return;
            };
            let Some(html) = text.await.ok().and_then(|t| t.as_string()) else {
                return;
            };
            match page_version(&html) {
                Some((runtime, served)) if served != running => {
                    if !still_offered(ctx, &served) {
                        return;
                    }
                    let (state, _, update_failed) = prepare(INSTALL_WAIT_MS).await;
                    let failed = update_failed
                        || (state == WorkerState::Current && active_copy_serves(&served).await);
                    if !still_offered(ctx, &served) {
                        return;
                    }
                    match build_action(
                        state,
                        resumed,
                        crate::ui::device::typing() || crate::ui::device::scene_open(),
                        HANDING_OVER.with(|h| h.get()),
                        failed,
                    ) {
                        BuildAction::HandOver => hand_over(ctx, &served).await,
                        BuildAction::Announce => {
                            warm_runtime(&runtime);
                            ctx.new_build.set(served);
                        }
                        BuildAction::Silent => {}
                    }
                }
                _ => {}
            }
        });
    });
    {
        let check = check.clone();
        let on_show = Closure::<dyn Fn()>::new(move || {
            if document().visibility_state() == web_sys::VisibilityState::Visible {
                check(true);
            }
        });
        let _ = document()
            .add_event_listener_with_callback("visibilitychange", on_show.as_ref().unchecked_ref());
        on_show.forget();
    }
    {
        let check = check.clone();
        let online = Closure::<dyn Fn()>::new(move || check(true));
        let _ =
            window().add_event_listener_with_callback("online", online.as_ref().unchecked_ref());
        online.forget();
    }
    watch_workers(check.clone());
    let poll_check = check.clone();
    let poll = Closure::<dyn Fn()>::new(move || {
        if document().visibility_state() == web_sys::VisibilityState::Visible {
            poll_check(false);
        }
    });
    let _ = window().set_interval_with_callback_and_timeout_and_arguments_0(
        poll.as_ref().unchecked_ref(),
        600_000,
    );
    poll.forget();
    {
        let check = check.clone();
        let start = Closure::once_into_js(move || check(false));
        let _ = window()
            .set_timeout_with_callback_and_timeout_and_arguments_0(start.unchecked_ref(), 4000);
    }
}

pub(crate) fn dash_line_live(line: &analytics::feed::ChromeLine, page: Page) -> bool {
    let more = if page == Page::Accounts {
        &line.status_more_every_row
    } else {
        &line.status_more
    };
    more == "live"
}

#[component]
pub fn Frame(initial: Page) -> impl IntoView {
    let _ = js_sys::Reflect::set(&window(), &"__aacFrame".into(), &true.into());
    crate::set_theme(&stored_theme());
    let ctx = FrameCtx::new(initial);
    ctx.theme.set(stored_theme());
    provide_context(ctx);
    provide_context(ctx.dash);
    push_history(initial.path(), true);
    let view_signal = session::start().view;
    Effect::new(move |_| {
        let name = view_signal.with(|v| v.username.clone());
        ctx.username.set(name);
    });
    let line = Memo::new(move |_| {
        ctx.dash
            .chrome
            .with(|j| serde_json::from_str::<analytics::feed::ChromeLine>(j).unwrap_or_default())
    });
    let dash_info = |page: Page| ChromeInfo {
        updated: Signal::derive(move || line.with(|l| l.status_strong.clone())),
        live: Signal::derive(move || line.with(|l| dash_line_live(l, page))),
        summary: Signal::derive(Vec::new),
        strip: None,
        refresh: Callback::new(move |done| ctx.dash.command_then("refresh", Some(done))),
        lead: Some(Signal::derive(move || {
            let lead = line.with(|l| l.status_lead.clone());
            if lead.is_empty() {
                "Updated".into()
            } else {
                lead
            }
        })),
    };
    for page in [Page::Home, Page::Accounts] {
        ctx.register(page, dash_info(page));
    }
    reopen_last_page(ctx, view_signal);
    follow_boot(ctx, view_signal);
    follow_history(ctx);
    warm_offline_copies();
    watch_build(ctx);
    let close_menu = window_event_listener(leptos::ev::click, move |_| ctx.menu_open.set(false));
    on_cleanup(move || close_menu.remove());
    let signed_in = Memo::new(move |_| view_signal.with(|v: &SessionView| v.signed_in));
    Effect::new(move |_| {
        if !signed_in.get() {
            ctx.refreshing.update(|r| r.cancel());
        }
    });
    let checking = Memo::new(move |_| view_signal.with(|v: &SessionView| v.state == "loading"));
    let signed_out = move || {
        if checking.get() {
            (!crate::ui::splash::boot_shown())
                .then(|| view! { <Splash/> })
                .into_any()
        } else {
            view! { <session::SignIn/> }.into_any()
        }
    };
    view! {
        <Show when=move || signed_in.get() fallback=move || view! { {signed_out} }>
            <FrameShell ctx=ctx>
                <HomeRoute ctx=ctx/>
                <StatusRoute ctx=ctx/>
                <ScoreboardRoute ctx=ctx/>
                <AnalyticsRoute ctx=ctx/>
                <AccountsRoute ctx=ctx/>
                <DashHost ctx=ctx/>
                <details::DetailsOverlay ctx=ctx/>
            </FrameShell>
            <crate::media::ViewerOverlay/>
        </Show>
        <Toasts ctx=ctx/>
        <Show when=move || !ctx.new_build.get().is_empty()>
            <div class="new-build" role="status">
                <span>"New version"</span>
                <button class="btn primary sm" on:click=move |_| {
                    let served = ctx.new_build.get_untracked();
                    leptos::task::spawn_local(async move { hand_over(ctx, &served).await });
                }>"Reload"</button>
                <button class="icon-btn bare" aria-label="Later" on:click=move |_| {
                    ctx.dismissed_build.set(ctx.new_build.get_untracked());
                    ctx.dismissed_until
                        .set(js_sys::Date::now() + 3_600_000.0);
                    ctx.new_build.set(String::new());
                }><Icon name="close"/></button>
            </div>
        </Show>
    }
}

#[component]
fn HomeRoute(ctx: FrameCtx) -> impl IntoView {
    let seen = Memo::new(move |prev: Option<&bool>| {
        prev.copied().unwrap_or(false) || ctx.route.get() == Page::Home
    });
    view! {
        <div class="route" hidden=move || ctx.route.get() != Page::Home>
            {move || seen.get().then(|| view! { <HomePage/> })}
        </div>
    }
}

#[component]
fn StatusRoute(ctx: FrameCtx) -> impl IntoView {
    let seen = Memo::new(move |prev: Option<&bool>| {
        prev.copied().unwrap_or(false) || ctx.route.get() == Page::Status
    });
    view! {
        <div class="route" hidden=move || ctx.route.get() != Page::Status>
            {move || seen.get().then(|| {
                let live = live::start();
                provide_context(live);
                Effect::new(move |_| {
                    if live.error.with(|e| matches!(e, Some(crate::api::FetchError::SignedOut))) {
                        session::dashboard_signed_out("expired", None);
                    }
                });
                view! { <status::StatusPage embedded=false/> }
            })}
        </div>
    }
}

#[component]
fn ScoreboardRoute(ctx: FrameCtx) -> impl IntoView {
    let seen = Memo::new(move |prev: Option<&bool>| {
        prev.copied().unwrap_or(false) || ctx.route.get() == Page::Scoreboard
    });
    view! {
        <div class="route" hidden=move || ctx.route.get() != Page::Scoreboard>
            {move || seen.get().then(|| view! { <scoreboard::ScoreboardPage embedded=false/> })}
        </div>
    }
}

#[component]
fn AccountsRoute(ctx: FrameCtx) -> impl IntoView {
    let seen = Memo::new(move |prev: Option<&bool>| {
        prev.copied().unwrap_or(false) || ctx.route.get() == Page::Accounts
    });
    view! {
        <div class="route" hidden=move || ctx.route.get() != Page::Accounts>
            {move || seen.get().then(|| view! { <accounts::AccountsPage ctx=ctx/> })}
        </div>
    }
}

#[component]
fn AnalyticsRoute(ctx: FrameCtx) -> impl IntoView {
    let seen = Memo::new(move |prev: Option<&bool>| {
        prev.copied().unwrap_or(false) || ctx.route.get() == Page::Analytics
    });
    let scenes = crate::hologram::home_scenes();
    let read = Memo::new(move |prev: Option<&bool>| {
        prev.copied().unwrap_or(false) || seen.get() || scenes.get()
    });
    view! {
        <div class="route" hidden=move || ctx.route.get() != Page::Analytics>
            {move || read.get().then(|| {
                let shown = Signal::derive(move || ctx.route.get() == Page::Analytics || scenes.get());
                let feed = analytics::feed::start(shown, |reason: String| {
                    session::dashboard_signed_out("expired", (!reason.is_empty()).then_some(reason.as_str()));
                });
                provide_context(feed);
                crate::hologram::share_usage(feed);
                let line = feed.chrome_line();
                let id = ctx.register(Page::Analytics, ChromeInfo {
                    updated: Signal::derive(move || line.with(|l| l.status_strong.clone())),
                    live: Signal::derive(move || line.with(|l| l.status_more == "live")),
                    summary: Signal::derive(Vec::new),
                    strip: None,
                    refresh: Callback::new(move |done| {
                        feed.refresh_then(done);
                    }),
                    lead: Some(Signal::derive(move || {
                        let lead = line.with(|l| l.status_lead.clone());
                        if lead.is_empty() { "Updated".into() } else { lead }
                    })),
                });
                on_cleanup(move || ctx.unregister(Page::Analytics, id));
                move || seen.get().then(|| view! { <analytics::AnalyticsPage/> })
            })}
        </div>
    }
}

#[component]
fn DashHost(ctx: FrameCtx) -> impl IntoView {
    let seen = Memo::new(move |prev: Option<&bool>| {
        prev.copied().unwrap_or(false) || ctx.route.get().reads_dashboard()
    });
    move || {
        seen.get().then(|| {
            let route = Signal::derive(move || ctx.route.get());
            dash::start(ctx.dash, route, move |note| match note {
                dash::Note::Toast(kind, title, body, ms) => ctx.toast(&kind, &title, &body, ms),
                dash::Note::SignedOut(state, reason) => {
                    session::dashboard_signed_out(&state, reason.as_deref())
                }
            });
        })
    }
}

#[component]
fn Toasts(ctx: FrameCtx) -> impl IntoView {
    view! {
        <div class="toasts" role="status" aria-live="polite">
            {move || ctx.toasts.get().into_iter().map(|t| {
                let id = t.id;
                view! {
                    <div class="toast" data-kind=t.kind.clone()>
                        <div class="toast-text">
                            <b data-tone=match t.kind.as_str() { "err" => Some("crit"), "ok" => Some("good"), _ => None }>{t.title}</b>
                            {(!t.body.is_empty()).then(|| view! { <span>{t.body}</span> })}
                        </div>
                        <button class="icon-btn bare" aria-label="Dismiss" on:click=move |_| ctx.toasts.update(|all| all.retain(|x| x.id != id))><Icon name="close"/></button>
                    </div>
                }
            }).collect_view()}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accounts_reads_every_rows_freshness_and_home_reads_its_shown_rows() {
        let line: analytics::feed::ChromeLine = serde_json::from_str(
            r#"{"statusLead":"Updated","statusStrong":"just now","statusMore":"live","statusMoreEveryRow":"cached readings"}"#,
        )
        .expect("the controller's chrome line");
        assert!(dash_line_live(&line, Page::Home));
        assert!(!dash_line_live(&line, Page::Accounts));
        let all_live: analytics::feed::ChromeLine = serde_json::from_str(
            r#"{"statusLead":"Updated","statusStrong":"just now","statusMore":"live","statusMoreEveryRow":"live"}"#,
        )
        .expect("the controller's chrome line");
        assert!(dash_line_live(&all_live, Page::Accounts));
    }

    fn info() -> ChromeInfo {
        ChromeInfo {
            updated: Signal::derive(String::new),
            live: Signal::derive(|| true),
            summary: Signal::derive(Vec::new),
            strip: None,
            refresh: Callback::new(|_| {}),
            lead: None,
        }
    }

    #[test]
    fn a_fresh_sign_in_on_home_reopens_the_last_tab() {
        assert_eq!(
            reopen_target(true, Page::Home, Some("analytics")),
            Some(Page::Analytics)
        );
        assert_eq!(
            reopen_target(true, Page::Home, Some("scoreboard")),
            Some(Page::Scoreboard)
        );
        assert_eq!(reopen_target(true, Page::Home, None), None);
        assert_eq!(reopen_target(true, Page::Home, Some("home")), None);
        assert_eq!(reopen_target(true, Page::Home, Some("settings")), None);
        assert_eq!(reopen_target(false, Page::Home, Some("analytics")), None);
        assert_eq!(reopen_target(true, Page::Status, Some("analytics")), None);
    }

    #[test]
    fn a_signed_in_frame_remembers_the_tab_it_lands_on() {
        assert_eq!(
            landing_page(false, Page::Accounts, Some("home")),
            Page::Accounts
        );
        assert_eq!(landing_page(false, Page::Status, None), Page::Status);
        assert_eq!(
            landing_page(true, Page::Home, Some("accounts")),
            Page::Accounts
        );
        assert_eq!(
            landing_page(false, Page::Home, Some("accounts")),
            Page::Home
        );
        assert_eq!(landing_page(true, Page::Home, None), Page::Home);
    }

    #[test]
    fn later_remembers_the_dismissed_build() {
        assert!(should_offer("newbuild01", "", 0.0, 100.0));
        assert!(!should_offer("newbuild01", "newbuild01", 200.0, 100.0));
        assert!(should_offer("newbuild01", "newbuild01", 200.0, 200.0));
        assert!(should_offer("newer00001", "newbuild01", 200.0, 100.0));
    }

    #[test]
    fn the_notice_waits_for_a_worker_that_can_serve_the_new_build() {
        assert_eq!(
            worker_state(false, false, false, false),
            WorkerState::Unmanaged
        );
        assert_eq!(worker_state(true, true, false, false), WorkerState::Waiting);
        assert_eq!(worker_state(true, true, true, true), WorkerState::Waiting);
        assert_eq!(worker_state(true, false, true, true), WorkerState::Replaced);
        assert_eq!(
            worker_state(true, false, false, true),
            WorkerState::Installing
        );
        assert_eq!(
            worker_state(true, false, false, false),
            WorkerState::Current
        );
        assert!(WorkerState::Unmanaged.ready());
        assert!(WorkerState::Waiting.ready());
        assert!(WorkerState::Replaced.ready());
        assert!(!WorkerState::Installing.ready());
        assert!(!WorkerState::Current.ready());
    }

    #[test]
    fn a_slow_worker_announces_and_a_refused_worker_stays_silent() {
        assert_eq!(
            build_action(WorkerState::Waiting, true, false, false, false),
            BuildAction::HandOver
        );
        assert_eq!(
            build_action(WorkerState::Current, true, false, false, false),
            BuildAction::Silent
        );
        assert_eq!(
            build_action(WorkerState::Installing, true, false, false, false),
            BuildAction::Announce
        );
        assert_eq!(
            build_action(WorkerState::Waiting, false, false, false, false),
            BuildAction::Announce
        );
        assert_eq!(
            build_action(WorkerState::Waiting, true, true, false, false),
            BuildAction::Announce
        );
        assert_eq!(
            build_action(WorkerState::Waiting, true, false, true, false),
            BuildAction::Silent
        );
    }

    #[test]
    fn an_active_or_failed_current_worker_still_tells_the_user() {
        assert_eq!(
            build_action(WorkerState::Current, true, false, false, true),
            BuildAction::Announce
        );
        assert_eq!(
            build_action(WorkerState::Current, false, false, false, true),
            BuildAction::Announce
        );
        assert_eq!(
            build_action(WorkerState::Current, true, false, false, false),
            BuildAction::Silent
        );
    }

    #[test]
    fn a_hand_over_reloads_whenever_the_controlling_copy_is_already_new() {
        assert!(hand_over_reloads(WorkerState::Replaced, false));
        assert!(hand_over_reloads(WorkerState::Current, true));
        assert!(hand_over_reloads(WorkerState::Waiting, true));
        assert!(hand_over_reloads(WorkerState::Unmanaged, false));
        assert!(!hand_over_reloads(WorkerState::Current, false));
        assert!(!hand_over_reloads(WorkerState::Installing, true));
        assert!(!hand_over_reloads(WorkerState::Installing, false));
    }

    #[test]
    fn warming_a_new_build_caches_its_runtime() {
        assert_eq!(
            runtime_paths("deadbeefcafe"),
            [
                "/pkg/deadbeefcafe/aac_web.js".to_string(),
                "/pkg/deadbeefcafe/aac_web_bg.wasm".to_string()
            ]
        );
    }

    #[test]
    fn a_page_only_release_is_offered_without_changing_the_runtime_address() {
        let old = r#"<link rel="modulepreload" href="/pkg/c965f1a909c2/aac_web.js" data-aac-page="deaa12345678" />"#;
        let new = old.replace("deaa12345678", "a365ac8099bf");
        let (runtime, running) = page_version(old).unwrap();
        let (warm, served) = page_version(&new).unwrap();
        assert_eq!(runtime, warm);
        assert_ne!(running, served);
        assert!(should_offer(&served, &running, 100.0, 0.0));
        assert!(!should_offer(&served, &served, 100.0, 0.0));
        let legacy = page_version("/pkg/c965f1a909c2/aac_web.js").unwrap();
        assert_eq!(legacy.0, legacy.1);
    }

    #[test]
    fn the_runtime_version_ignores_earlier_assets_on_the_same_page() {
        let assets = r#"<meta name="aac-landscape-recordings" content='["/pkg/195b59a74928/score-skyline.mp3","/pkg/faf416037bae/field-skyline.mp3"]'><link href="/pkg/087345115641/aac_web.js.map">"#;
        let link = r#"<link rel="modulepreload" href="/pkg/1689300d6da1/aac_web.js" data-aac-page="2eaacf2b6c65">"#;
        let running = page_version(link).unwrap();
        let page = format!("{assets}{link}");
        assert_eq!(page_version(&page), Some(running.clone()));
        assert_eq!(page_version(assets), None);
        let (warm, next) = page_version(&page.replace("2eaacf2b6c65", "37789789faba")).unwrap();
        assert_eq!(warm, running.0);
        assert!(should_offer(&next, &running.1, 100.0, 0.0));
        assert!(!should_offer(&next, &next, 100.0, 0.0));
    }

    #[test]
    fn the_build_is_read_from_the_runtime_address() {
        assert_eq!(
            build_id("/pkg/5b71f6820ff9/aac_web.js").as_deref(),
            Some("5b71f6820ff9")
        );
        let page = r#"<link rel="modulepreload" href="/pkg/c965f1a909c2/aac_web.js" />"#;
        assert_eq!(build_id(page).as_deref(), Some("c965f1a909c2"));
        assert_eq!(build_id("/app/home"), None);
        assert_eq!(build_id("/pkg//aac_web.js"), None);
        assert_eq!(build_id("/pkg/a\"b/x"), None);
    }

    #[test]
    fn an_unmounted_page_takes_back_its_words_but_not_a_newer_ones() {
        let owner = Owner::new();
        owner.set();
        let ctx = FrameCtx::new(Page::Status);
        let old = ctx.register(Page::Status, info());
        let new = ctx.register(Page::Status, info());
        ctx.unregister(Page::Status, old);
        assert!(ctx.info().is_some());
        ctx.unregister(Page::Status, new);
        assert!(ctx.info().is_none());
    }
}
