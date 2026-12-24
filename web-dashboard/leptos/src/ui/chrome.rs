use super::controls::Spinner;
use super::icons::{Icon, Logo};
use super::iphone_app;
use super::parts::runs_view;
use crate::Page;
use crate::api::{Run, Strip};
use crate::frame::FrameCtx;
use crate::refreshing::Done;
use leptos::prelude::*;

#[derive(Clone, Copy)]
pub struct ChromeInfo {
    pub updated: Signal<String>,
    pub live: Signal<bool>,
    pub summary: Signal<Vec<Run>>,
    pub strip: Option<Signal<Option<Strip>>>,
    pub refresh: Callback<Done>,
    pub lead: Option<Signal<String>>,
}

pub fn stored_theme() -> String {
    let storage = window().local_storage().ok().flatten();
    let read = |key: &str| {
        storage
            .as_ref()
            .and_then(|s| s.get_item(key).ok().flatten())
    };
    theme_from(
        read("aac-theme").as_deref(),
        read("ccs-slint-theme").as_deref(),
    )
}

pub(crate) fn theme_from(current: Option<&str>, legacy: Option<&str>) -> String {
    match current {
        Some(t @ ("light" | "dark")) => t.into(),
        Some(_) => "auto".into(),
        None => legacy
            .filter(|t| matches!(*t, "light" | "dark"))
            .unwrap_or("auto")
            .into(),
    }
}

#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct UpdatePill {
    pub running: bool,
    pub done: bool,
    pub count: u32,
    pub total: u32,
    pub tip: String,
}

#[derive(Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct UpdateSlot {
    job: Option<serde_json::Value>,
    done: bool,
}

impl UpdatePill {
    fn read(json: &str) -> Self {
        let Ok(slot) = serde_json::from_str::<UpdateSlot>(json) else {
            return UpdatePill::default();
        };
        let words = crate::accounts::update::update_words(slot.job.as_ref(), slot.done);
        UpdatePill {
            running: words.running,
            done: words.done,
            count: words.count,
            total: words.total,
            tip: words.tip,
        }
    }

    pub(crate) fn label(&self) -> String {
        if self.running && self.total > 0 {
            format!("Updating {} of {}", self.count, self.total)
        } else if self.running {
            format!("Updating {}", self.count)
        } else if self.done {
            "Apps updated".into()
        } else {
            "Update apps".into()
        }
    }

    pub(crate) fn icon(&self) -> &'static str {
        if self.done && !self.running {
            "check"
        } else {
            "download"
        }
    }

    pub(crate) fn tip(&self) -> String {
        if self.tip.is_empty() {
            self.label()
        } else {
            self.tip.clone()
        }
    }
}

fn update_icon(pill: Memo<UpdatePill>) -> impl IntoView {
    move || {
        if pill.with(|p| p.running) {
            view! { <Spinner/> }.into_any()
        } else {
            view! { <Icon name=pill.with(|p| p.icon())/> }.into_any()
        }
    }
}

fn update_pill(ctx: FrameCtx) -> Memo<UpdatePill> {
    Memo::new(move |_| ctx.dash.update.with(|j| UpdatePill::read(j)))
}

pub fn apply_theme(mode: &str) {
    if let Some(s) = window().local_storage().ok().flatten() {
        let _ = s.set_item("aac-theme", mode);
    }
    crate::set_theme(mode);
}

#[component]
fn RefreshButton(ctx: FrameCtx) -> impl IntoView {
    let pressed = RwSignal::new(false);
    let busy = move || ctx.is_refreshing();
    let label = move || refresh_label(busy());
    let release = move || pressed.set(false);
    view! {
        <button class="icon-btn refresh-btn" class:pressed=move || pressed.get() class:refreshing=busy
            aria-busy=move || busy().then_some("true") aria-label=label title=label
            on:pointerdown=move |e: web_sys::PointerEvent| if e.is_primary() && e.button() <= 0 { pressed.set(true) }
            on:pointerup=move |_| release()
            on:pointercancel=move |_| release()
            on:pointerleave=move |_| release()
            on:blur=move |_| release()
            on:click=move |_| ctx.refresh()><Icon name="refresh"/></button>
    }
}

pub(crate) fn refresh_label(busy: bool) -> &'static str {
    if busy { "Refreshing" } else { "Refresh" }
}

pub(crate) fn status_parts(
    lead: &str,
    updated: &str,
    live: bool,
) -> Option<(String, String, &'static str)> {
    if updated.is_empty() {
        return (lead != "Updated").then(|| (lead.to_string(), String::new(), ""));
    }
    Some((
        lead.to_string(),
        updated.to_string(),
        if live { " · live" } else { " · old reading" },
    ))
}

pub(crate) fn status_sentence(lead: &str, updated: &str, live: bool) -> String {
    match status_parts(lead, updated, live) {
        Some((lead, updated, suffix)) => format!("{lead} {updated}{suffix}").trim().to_string(),
        None => String::new(),
    }
}

fn status_words(ctx: FrameCtx) -> impl IntoView {
    view! {
        <span class="status-line" title=move || {
            let Some(info) = ctx.info() else { return String::new() };
            let lead = info.lead.map(|l| l.get()).unwrap_or_else(|| "Updated".into());
            status_sentence(&lead, &info.updated.get(), info.live.get())
        }>
            {move || {
                let Some(info) = ctx.info() else { return ().into_any() };
                let lead = info.lead.map(|l| l.get()).unwrap_or_else(|| "Updated".into());
                match status_parts(&lead, &info.updated.get(), info.live.get()) {
                    Some((lead, updated, suffix)) if !updated.is_empty() => {
                        view! { {lead}" "<b>{updated}</b>{suffix} }.into_any()
                    }
                    Some((lead, _, _)) => view! { {lead} }.into_any(),
                    None => view! { "" }.into_any(),
                }
            }}
        </span>
    }
}

fn rail_freshness(ctx: FrameCtx) -> impl IntoView {
    move || {
        let info = ctx.info()?;
        let updated = info.updated.get();
        let lead = info
            .lead
            .map(|l| l.get())
            .unwrap_or_else(|| "Updated".into());
        if updated.is_empty() && lead == "Updated" {
            return None;
        }
        let live = info.live.get();
        let (state, word) = rail_fresh_words(&lead, live);
        let sentence = if updated.is_empty() {
            lead.clone()
        } else {
            format!(
                "{lead} {updated}{}",
                if live { " · live" } else { " · old reading" }
            )
        };
        Some(view! {
            <div class="rail-fresh" data-state=state role="status" aria-label=sentence.clone() title=sentence>
                <span class="rf-w"><i class="rf-dot" aria-hidden="true"></i>{word}</span>
                {(!updated.is_empty()).then(|| view! { <span class="rf-t tnum">{updated.clone()}</span> })}
                {(state == "off" && !updated.is_empty() && !live).then(|| view! { <span>"old reading"</span> })}
            </div>
        })
    }
}

pub(crate) fn band_words(lead: &str, updated: &str, live: bool) -> String {
    if updated.is_empty() {
        return "reading".to_string();
    }
    format!(
        "{} {updated}{}",
        if lead == "Offline" {
            "offline"
        } else {
            "updated"
        },
        if live { " · live" } else { " · old reading" }
    )
}

pub(crate) fn rail_fresh_words(lead: &str, live: bool) -> (&'static str, String) {
    match (lead, live) {
        ("Updated", true) => ("live", "live".into()),
        ("Updated", false) => ("old", "old reading".into()),
        ("Refreshing", _) => ("busy", "Refreshing".into()),
        (other, _) => {
            let last = other.split_whitespace().last().unwrap_or("");
            let mut word: String = last.chars().take(1).flat_map(char::to_uppercase).collect();
            word.extend(last.chars().skip(1));
            ("off", word)
        }
    }
}

fn tab_links(ctx: FrameCtx) -> impl IntoView {
    Page::ALL
        .into_iter()
        .map(|page| {
            view! {
                <a href=page.path() class:on=move || ctx.route.get() == page
                    aria-current=move || (ctx.route.get() == page).then_some("page")
                    on:click=move |e: web_sys::MouseEvent| {
                        if e.button() == 0 && !e.meta_key() && !e.ctrl_key() && !e.shift_key() && !e.alt_key() {
                            e.prevent_default();
                            ctx.go(page);
                        }
                    }>
                    <Icon name=page.icon()/>{page.label()}
                </a>
            }
        })
        .collect_view()
}

fn tools(ctx: FrameCtx) -> impl IntoView {
    let pill = update_pill(ctx);
    view! {
        <crate::hologram::Entry ctx=ctx/>
        <RefreshButton ctx=ctx/>
        <button class="icon-btn" class:upd-run=move || pill.with(|p| p.running)
            aria-label=move || pill.with(|p| p.label()) title=move || pill.with(|p| p.tip())
            on:click=move |_| ctx.update_apps()>{update_icon(pill)}</button>
        <button class="icon-btn" aria-label="Account" title="Account" aria-haspopup="menu"
            aria-expanded=move || ctx.menu_open.get().to_string()
            on:click=move |e: web_sys::MouseEvent| { e.stop_propagation(); ctx.menu_open.update(|o| *o = !*o); }>
            <Icon name="user"/>
        </button>
    }
}

fn theme_icon(mode: &str) -> &'static str {
    match mode {
        "light" => "sun",
        "dark" => "moon",
        _ => "monitor",
    }
}

pub(crate) fn menu_escapes(key: &str, open: bool) -> bool {
    key == "Escape" && open
}

#[component]
fn AccountMenu(ctx: FrameCtx) -> impl IntoView {
    let theme = ctx.theme;
    let pick = move |mode: &'static str| {
        ctx.set_theme(mode);
    };
    let esc = window_event_listener(leptos::ev::keydown, move |e| {
        if menu_escapes(&e.key(), ctx.menu_open.get_untracked()) {
            ctx.menu_open.set(false);
        }
    });
    on_cleanup(move || esc.remove());
    view! {
        <Show when=move || ctx.menu_open.get()>
            <div class="menu-scrim" on:click=move |_| ctx.menu_open.set(false)></div>
            <div class="acct-menu" role="menu" on:click=|e: web_sys::MouseEvent| e.stop_propagation()>
                <p class="menu-head">{move || {
                    let name = ctx.username.get();
                    if name.is_empty() { "Signed in".to_string() } else { format!("Signed in as {name}") }
                }}</p>
                <div class="menu-row">
                    <span class="q3">"Theme"</span>
                    <div class="seg">
                        {["auto", "light", "dark"].into_iter().map(|mode| view! {
                            <button class:on=move || theme.get() == mode aria-pressed=move || (theme.get() == mode).to_string() on:click=move |_| pick(mode)>
                                <Icon name=theme_icon(mode)/>{match mode { "light" => "Light", "dark" => "Dark", _ => "Auto" }}
                            </button>
                        }).collect_view()}
                    </div>
                </div>
                <button class="menu-item" role="menuitem" on:click=move |_| { ctx.menu_open.set(false); ctx.go(Page::Accounts); }>"Accounts & Settings"</button>
                <button class="menu-item" role="menuitem" on:click=move |_| { let _ = window().location().reload(); }>"Reload app"<span class="q3">" · get the newest version"</span></button>
                <button class="menu-item" role="menuitem" on:click=move |_| {
                    ctx.menu_open.set(false);
                    let _ = window().alert_with_message(&super::device::device_report());
                }>"Device info"<span class="q3">" · for layout reports"</span></button>
                {iphone_app::holds_this_page().then(|| view! {
                    <button class="menu-item" role="menuitem" on:click=move |_| { ctx.menu_open.set(false); iphone_app::change_address(); }>
                        "Change address"<span class="q3">{format!(" · now {}", window().location().host().unwrap_or_default())}</span>
                    </button>
                })}
                <button class="menu-item" role="menuitem" on:click=move |_| { ctx.menu_open.set(false); ctx.sign_out(); }>"Sign out"</button>
            </div>
        </Show>
    }
}

#[component]
pub fn FrameShell(ctx: FrameCtx, children: Children) -> impl IntoView {
    crate::hologram::provide_mode(ctx);
    let theme = ctx.theme;
    let cycle = move |_| {
        let next = match theme.get_untracked().as_str() {
            "auto" => "light",
            "light" => "dark",
            _ => "auto",
        };
        ctx.set_theme(next);
    };
    let pill = update_pill(ctx);
    view! {
        <div class="shell">
            <header class="chrome">
                <div class="chrome-in">
                    <a class="brand" href=Page::Home.path() on:click=move |e: web_sys::MouseEvent| { e.prevent_default(); ctx.go(Page::Home); }>
                        <Logo/><span class="brand-name">"AI Account Center"</span>
                    </a>
                    <nav class="nav">{tab_links(ctx)}</nav>
                    <div class="chrome-right">
                        {status_words(ctx)}
                        <crate::hologram::Entry ctx=ctx/>
                        <RefreshButton ctx=ctx/>
                        <button class="upd-btn" class:upd-run=move || pill.with(|p| p.running) title=move || pill.with(|p| p.tip())
                            on:click=move |_| ctx.update_apps()>{update_icon(pill)}<span class="tnum">{move || pill.with(|p| p.label())}</span></button>
                        <span class="chrome-sep"></span>
                        <button class="select-btn" aria-label="Theme" on:click=cycle>
                            {move || view! { <Icon name=theme_icon(&theme.get())/> }}<Icon name="chev-down" class="chev"/>
                        </button>
                        <button class="select-btn" aria-label="Account" aria-haspopup="menu"
                            on:click=move |e: web_sys::MouseEvent| { e.stop_propagation(); ctx.menu_open.update(|o| *o = !*o); }>
                            <Icon name="user"/><Icon name="chev-down" class="chev"/>
                        </button>
                    </div>
                </div>
            </header>
            <header class="topbar">
                <div class="topbar-in">
                    <Logo/>
                    <div><div class="t-title">{move || ctx.route.get().label()}</div><div class="t-sub">{status_words(ctx)}</div></div>
                    <div class="tools">{tools(ctx)}</div>
                </div>
            </header>
            <header class="band-head">
                <div class="band-info">
                    <div class="bi1"><b>{move || ctx.route.get().title()}</b>" · "{move || {
                        let Some(info) = ctx.info() else { return "reading".to_string() };
                        let lead = info.lead.map(|l| l.get()).unwrap_or_else(|| "Updated".into());
                        band_words(&lead, &info.updated.get(), info.live.get())
                    }}</div>
                    {move || {
                        let info = ctx.info()?;
                        Some(match info.strip.and_then(|s| s.get()) {
                            Some(strip) => view! { <div class="bi2 bs">{crate::summary::band_line(&strip)}</div> }.into_any(),
                            None => view! { <div class="bi2">{runs_view(info.summary.get())}</div> }.into_any(),
                        })
                    }}
                </div>
                <div class="band-tabs">
                    <nav class="band-nav">{tab_links(ctx)}</nav>
                    <div class="band-tools">{tools(ctx)}</div>
                </div>
            </header>
            <main class="content paper-grid">{children()}</main>
            <nav class="tabbar">{tab_links(ctx)}</nav>
            <nav class="rail">
                {tab_links(ctx)}
                <div class="rail-tools">{rail_freshness(ctx)}{tools(ctx)}</div>
            </nav>
            <AccountMenu ctx=ctx/>
        </div>
    }
}

#[component]
pub fn PageShell(
    page: Page,
    embedded: bool,
    info: ChromeInfo,
    children: Children,
) -> impl IntoView {
    if embedded {
        return view! { <div class="shell"><main class="content">{children()}</main></div> }
            .into_any();
    }
    if let Some(ctx) = use_context::<FrameCtx>() {
        let id = ctx.register(page, info);
        on_cleanup(move || ctx.unregister(page, id));
    }
    children().into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_band_names_the_offline_state_beside_the_retained_age() {
        assert_eq!(
            band_words("Offline", "just now", false),
            "offline just now · old reading"
        );
        assert_eq!(
            band_words("Updated", "just now", true),
            "updated just now · live"
        );
        assert_eq!(
            band_words("Updated", "2m ago", false),
            "updated 2m ago · old reading"
        );
        assert_eq!(band_words("Updated", "", true), "reading");
        assert_eq!(
            band_words("Refreshing", "2 accounts", false),
            "updated 2 accounts · old reading"
        );
    }

    #[test]
    fn the_rail_says_what_the_header_says() {
        assert_eq!(
            rail_fresh_words("Updated", true),
            ("live", "live".to_string())
        );
        assert_eq!(
            rail_fresh_words("Updated", false),
            ("old", "old reading".to_string())
        );
        assert_eq!(
            rail_fresh_words("Offline", true),
            ("off", "Offline".to_string())
        );
        assert_eq!(
            rail_fresh_words("Refreshing", true),
            ("busy", "Refreshing".to_string())
        );
        assert_eq!(
            rail_fresh_words("Account data unavailable", false),
            ("off", "Unavailable".to_string())
        );
        assert_eq!(rail_fresh_words("", false), ("off", String::new()));
    }

    #[test]
    fn the_theme_reads_the_older_builds_key_only_without_a_current_one() {
        assert_eq!(theme_from(Some("dark"), Some("light")), "dark");
        assert_eq!(theme_from(Some("auto"), Some("dark")), "auto");
        assert_eq!(theme_from(Some("bogus"), Some("dark")), "auto");
        assert_eq!(theme_from(None, Some("dark")), "dark");
        assert_eq!(theme_from(None, Some("light")), "light");
        assert_eq!(theme_from(None, Some("auto")), "auto");
        assert_eq!(theme_from(None, None), "auto");
    }

    #[test]
    fn update_apps_counts_the_job_the_page_pushes() {
        let idle = UpdatePill::read("");
        assert_eq!(
            (idle.label().as_str(), idle.icon(), idle.tip().as_str()),
            ("Update apps", "download", "Update apps")
        );
        let running = UpdatePill::read(
            r#"{"job":{"state":"running","expectedResults":21,"hosts":{"mac":{"state":"running"}},
                "results":[{"status":"updated"},{"status":"current"},{"status":"failed"}]},"done":false}"#,
        );
        assert_eq!(running.label(), "Updating 3 of 21");
        assert_eq!(
            running.tip(),
            "Updating apps on Mac · running apps may restart"
        );
        let no_total =
            UpdatePill::read(r#"{"job":{"state":"running","results":[{},{},{},{}]},"done":false}"#);
        assert_eq!(no_total.label(), "Updating 4 of 84");
        let done = UpdatePill::read(r#"{"job":{"state":"completed","results":[]},"done":true}"#);
        assert_eq!(
            (done.label().as_str(), done.icon()),
            ("Apps updated", "check")
        );
        assert_eq!(UpdatePill::read("not json"), UpdatePill::default());
    }

    #[test]
    fn the_line_says_in_its_title_the_words_it_shows() {
        assert_eq!(
            status_sentence("Refreshing", "23h 59m ago", false),
            "Refreshing 23h 59m ago · old reading"
        );
        assert_eq!(
            status_sentence("Offline", "23h 59m ago", true),
            "Offline 23h 59m ago · live"
        );
        assert_eq!(status_sentence("Offline", "", false), "Offline");
        assert_eq!(status_sentence("Updated", "", false), "");
        assert_eq!(status_parts("Updated", "", false), None);
        assert_eq!(
            status_parts("Updated", "2m ago", true),
            Some(("Updated".to_string(), "2m ago".to_string(), " · live"))
        );
    }

    #[test]
    fn refresh_says_refreshing_while_it_runs() {
        assert_eq!(refresh_label(false), "Refresh");
        assert_eq!(refresh_label(true), "Refreshing");
    }

    #[test]
    fn escape_closes_an_open_menu() {
        assert!(menu_escapes("Escape", true));
        assert!(!menu_escapes("Escape", false));
        assert!(!menu_escapes("Enter", true));
    }
}
