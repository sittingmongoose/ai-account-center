//! The app frame's chrome (PLAN step 4): the desktop header, the phone's top and tab bars, the Duo's status-strip rail,
//! or its status-band head with a tab row. Which one shows is `html[data-chrome]` (device.rs). With `?embed=1` a page is
//! the content only (`PageShell`; the retired Slint shell drew the chrome around it).

use super::controls::Spinner;
use super::icons::{Icon, Logo};
use super::parts::runs_view;
use crate::Page;
use crate::api::{Run, Strip};
use crate::frame::FrameCtx;
use crate::refreshing::Done;
use leptos::prelude::*;

/// What the chrome says about the page on screen: its age and health, and a one-line summary for the status band.
#[derive(Clone, Copy)]
pub struct ChromeInfo {
    /// "1m ago"; empty until the first reading.
    pub updated: Signal<String>,
    /// False while the last read failed (or the readings are cached).
    pub live: Signal<bool>,
    pub summary: Signal<Vec<Run>>,
    /// The page's summary counts, drawn in the status band in place of `summary` when the page has them (Status).
    pub strip: Option<Signal<Option<Strip>>>,
    /// The header's Refresh on this tab: reads again, and tells `Done` once that read has finished (refreshing.rs).
    pub refresh: Callback<Done>,
    /// The status line's first word when it isn't "Updated" ("Refreshing", "Account data unavailable").
    pub lead: Option<Signal<String>>,
}

/// The theme setting the frame and the dashboard share (`aac-theme`: auto, light or dark). A device that last chose
/// one in a build before `aac-theme` kept only light or dark under `ccs-slint-theme`, which still counts.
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

/// The theme from the stored setting, or the older builds' light or dark when there is none.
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

/// The header's Update apps, from the dashboard's `update` view: the job the frame read and whether this press saw it
/// finish. The words come from `update::update_words`, so the page no longer builds them; while a job runs it counts
/// the results ("Updating 3 of 21") beside a spinner, it shows a check for 2 s when the job ends, and its tip says what
/// the last run did. Empty (the plain button) until the dashboard controller has loaded.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct UpdatePill {
    pub running: bool,
    pub done: bool,
    pub count: u32,
    pub total: u32,
    pub tip: String,
}

/// The `update` slot the frame pushes: the job as the server sent it, and whether the press saw it finish.
#[derive(Default, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct UpdateSlot {
    job: Option<serde_json::Value>,
    done: bool,
}

impl UpdatePill {
    /// The button's words for the slot the frame pushes; an empty or unreadable slot is the plain button (nothing
    /// has been read yet), so the tip stays the label until the controller has answered once.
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

    /// The tip: the view's own sentence, or the label while there is none.
    pub(crate) fn tip(&self) -> String {
        if self.tip.is_empty() {
            self.label()
        } else {
            self.tip.clone()
        }
    }
}

/// The Update apps button's icon: a spinner while a job runs, a check just after it ends, else the arrow.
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

/// Saves and applies a theme; the frame tells the dashboard's iframe too.
pub fn apply_theme(mode: &str) {
    if let Some(s) = window().local_storage().ok().flatten() {
        let _ = s.set_item("aac-theme", mode);
    }
    crate::set_theme(mode);
}

/// The header's Refresh (owner report 2026-11-20: feedback on a tap, especially in the installed app, and motion while
/// it refreshes). A press shows at once (`pressed` from the pointer's down to its up, on touch as with a mouse: no
/// :hover or :active, which a phone keeps or skips; a drag off, a cancelled touch or a lost focus lets go); while the refresh it started runs the icon turns, the button is
/// aria-busy and says "Refreshing", and another press starts nothing (refreshing.rs).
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

/// The Refresh button's name and tip.
pub(crate) fn refresh_label(busy: bool) -> &'static str {
    if busy { "Refreshing" } else { "Refresh" }
}

fn status_words(ctx: FrameCtx) -> impl IntoView {
    view! {
        <span class="status-line">
            {move || {
                // Before a page's first reading the line is empty: the page's own splash says it is loading
                // (owner report 2026-11-20: no small "loading" words in the corner).
                let Some(info) = ctx.info() else { return ().into_any() };
                let updated = info.updated.get();
                let lead = info.lead.map(|l| l.get()).unwrap_or_else(|| "Updated".into());
                if updated.is_empty() {
                    view! { {if lead == "Updated" { String::new() } else { lead }} }.into_any()
                } else {
                    view! { {lead}" "<b>{updated}</b>{if info.live.get() { " · live" } else { " · old reading" }} }.into_any()
                }
            }}
        </span>
    }
}

/// The rail's freshness (the rail layouts have no header line): a dot and the header's own words, the state word
/// ("live", "old reading", or the lead such as "Offline") over the time ("1m ago"). Empty before the first reading,
/// like the header. Its name is the header's sentence.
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
            </div>
        })
    }
}

/// The rail's state and word for a lead ("Updated" or another first word) and whether the reading is live. The rail is
/// 60 pt wide and has room for one line, so a longer lead shows one word: "Account data unavailable" is "Unavailable",
/// and any other lead of several words its last word, capitalized. The header's whole sentence stays its name.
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

/// The five tabs as links: a plain click changes the tab in place; a modified click opens the page's own address.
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

/// Refresh, Update apps and the account menu, as the phone bar, rail and band show them.
fn tools(ctx: FrameCtx) -> impl IntoView {
    let pill = update_pill(ctx);
    view! {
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

/// Whether Escape closes the account menu: only for the Escape key while the menu is open (review N1).
pub(crate) fn menu_escapes(key: &str, open: bool) -> bool {
    key == "Escape" && open
}

/// The account menu: who is signed in, the theme, a reload, the device facts, and Sign out.
#[component]
fn AccountMenu(ctx: FrameCtx) -> impl IntoView {
    let theme = ctx.theme;
    let pick = move |mode: &'static str| {
        ctx.set_theme(mode);
    };
    // Escape closes the menu, like the other overlays (review N1).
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
                <button class="menu-item" role="menuitem" on:click=move |_| { ctx.menu_open.set(false); ctx.sign_out(); }>"Sign out"</button>
            </div>
        </Show>
    }
}

/// The frame: chrome around the current tab's content. `children` holds every tab's content; only the current one
/// shows (frame.rs).
#[component]
pub fn FrameShell(ctx: FrameCtx, children: Children) -> impl IntoView {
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
                // The band takes no taps (DUO-MEASURED.md): it shows the page line and a summary only.
                <div class="band-info">
                    <div class="bi1"><b>{move || ctx.route.get().title()}</b>" · "{move || {
                        let Some(info) = ctx.info() else { return "reading".to_string() };
                        let updated = info.updated.get();
                        if updated.is_empty() { "reading".to_string() } else { format!("updated {updated}{}", if info.live.get() { " · live" } else { " · old reading" }) }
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

/// A page's own wrapper. Embedded (`?embed=1`) it is the content box; in the app frame the page
/// tells the frame what its chrome should say and draws its content only.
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
        // One line on a 60 pt rail: the unavailable lead shows its last word.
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
        // no expectedResults: twelve apps on each of the seven computers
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
