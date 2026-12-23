pub mod controller;
pub mod feed;
mod head;
mod models;
pub mod page;
mod quota;
mod stats;
mod time;
mod trend;
pub mod view;

use crate::ui::charts::*;
use crate::ui::*;
use feed::Feed;
use leptos::prelude::*;
use std::sync::Arc;
use view::*;

#[derive(Clone, Copy)]
pub struct Ax {
    pub feed: Feed,
    pub view: Memo<Option<Arc<AnalyticsView>>>,
    pub ready: Memo<bool>,
    pub load: Memo<LoadState>,
    pub fresh: Memo<Fresh>,
    pub head: RwSignal<Head>,
}

impl Ax {
    pub fn act(&self, kind: &str, value: &str) {
        self.feed.act(kind, value);
    }

    pub fn part<T: Clone + Default + PartialEq + Send + Sync + 'static>(
        &self,
        pick: impl Fn(&AnalyticsView) -> T + Send + Sync + 'static,
    ) -> Memo<T> {
        let view = self.view;
        Memo::new(move |_| view.with(|v| v.as_deref().map(&pick).unwrap_or_default()))
    }
}

fn start(feed: Feed) -> Ax {
    let view = Memo::new(move |prev: Option<&Option<Arc<AnalyticsView>>>| {
        let json = feed.analytics.get();
        if json.is_empty() {
            return None;
        }
        parse(&json)
            .map(Arc::new)
            .or_else(|| prev.cloned().flatten())
    });
    let ready = Memo::new(move |prev: Option<&bool>| {
        view.with(|v| match v {
            None => false,
            Some(v) => prev.copied().unwrap_or(false) || v.usage.ready,
        })
    });
    let load = Memo::new(move |_| {
        let json = feed.loading.get();
        serde_json::from_str::<LoadState>(&json).unwrap_or_default()
    });
    let fresh = Memo::new(move |_| {
        let json = feed.fresh.get();
        serde_json::from_str::<Fresh>(&json).unwrap_or_default()
    });
    let head = RwSignal::new(Head::default());
    Effect::new(move |_| {
        if let Some(h) = view.with(|v| v.as_ref().map(|v| v.usage.head.clone())) {
            head.set(h);
        }
    });
    Effect::new(move |_| {
        let json = feed.head.get();
        if let Ok(h) = serde_json::from_str::<Head>(&json) {
            head.set(h);
        }
    });
    Ax {
        feed,
        view,
        ready,
        load,
        fresh,
        head,
    }
}

const WHOLE_PART: usize = 40;

pub fn runs(list: Vec<Run>) -> impl IntoView {
    let mut groups: Vec<Vec<Run>> = vec![Vec::new()];
    for r in list {
        for (i, piece) in r.text.split(" · ").enumerate() {
            if i > 0 {
                groups.push(Vec::new());
            }
            if !piece.is_empty() {
                let last = groups.len() - 1;
                groups[last].push(Run {
                    text: piece.to_string(),
                    ..r.clone()
                });
            }
        }
    }
    let count = groups.len();
    groups
        .into_iter()
        .enumerate()
        .map(|(i, group)| {
            let whole = group.iter().map(|r| r.text.chars().count()).sum::<usize>() <= WHOLE_PART;
            let pieces = group
                .into_iter()
                .map(|r| {
                    let tone = match r.tone.as_str() {
                        "warn" | "crit" | "good" | "acc" => Some(r.tone.clone()),
                        "over" => Some("crit".to_string()),
                        _ => None,
                    };
                    if r.strong {
                        view! { <b data-tone=tone>{r.text}</b> }.into_any()
                    } else {
                        view! { <span data-tone=tone>{r.text}</span> }.into_any()
                    }
                })
                .collect_view();
            view! {
                <span class:nw=whole>{pieces}</span>
                {(i + 1 < count).then_some(" · ")}
            }
        })
        .collect_view()
}

pub fn parts(text: &str) -> impl IntoView + use<> {
    runs(vec![Run {
        text: text.to_string(),
        strong: false,
        tone: String::new(),
    }])
}

#[component]
pub fn CardHead(
    #[prop(into)] title: Signal<String>,
    #[prop(optional, into)] sub: Signal<String>,
    #[prop(optional, into)] note: Signal<String>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    view! {
        <div class="ax-head">
            <div class="ax-titles">
                <h2>{move || title.get()}</h2>
                <p class="ax-sub" hidden=move || sub.with(|s| s.is_empty())>{move || sub.with(|s| parts(s))}</p>
                <p class="ax-note" hidden=move || note.with(|s| s.is_empty())>{move || note.get()}</p>
            </div>
            {children.map(|c| view! { <div class="ax-tools">{c()}</div> })}
        </div>
    }
}

pub fn line_icon(name: &str) -> &'static str {
    match name {
        "terminal" => "terminal",
        "wallet" => "wallet",
        "users" => "users",
        "layers" => "layers",
        "clock" => "clock",
        "database" => "server",
        "download" => "download",
        _ => "info",
    }
}

#[component]
pub fn AnalyticsPage() -> impl IntoView {
    let feed = expect_context::<Feed>();
    let ax = start(feed);
    provide_context(ax);
    models::provide_detail();
    let error = Memo::new(move |_| ax.load.with(|l| l.error.clone()));
    let stale = Memo::new(move |_| ax.ready.get() && ax.fresh.with(|f| f.shown && f.stale));
    crate::frame::mark_ready_when(crate::Page::Analytics, move || {
        ax.ready.get() || error.with(|e| !e.is_empty())
    });
    view! {
        <TipLayer>
            <crate::hologram::Stage page=crate::Page::Analytics/>
            <div class="page ax-page" class:ax-stale=move || stale.get() aria-busy=move || ax.load.with(|l| l.loading).to_string()>
                <head::Header/>
                <FreshStrip/>
                <p class="banner" role="status" hidden=move || error.with(|e| e.is_empty())>{move || error.get()}</p>
                <Show when=move || ax.ready.get() fallback=move || error.with(|e| e.is_empty()).then(|| view! { <LoadingCards/> })>
                    <Kpis/>
                    <trend::TrendCard/>
                    <div class="ax-grid">
                        <models::CbmCard/>
                        <models::DonutCard/>
                        <stats::SessionsCard/>
                        <stats::RecentCard/>
                        <stats::TokensCacheCard/>
                        <time::HeatCard/>
                        <time::DailyCard/>
                    </div>
                    <quota::QuotaCard/>
                    <quota::AgendaCard/>
                    <models::DetailPopover/>
                </Show>
            </div>
        </TipLayer>
    }
}

#[component]
fn FreshStrip() -> impl IntoView {
    let ax = expect_context::<Ax>();
    let fresh = ax.fresh;
    let shown = Memo::new(move |_| ax.ready.get() && fresh.with(|f| f.shown && !f.note.is_empty()));
    view! {
        <Show when=move || shown.get()>
            <div class="ax-fresh" role="status" aria-live="polite"
                data-tip=move || fresh.with(|f| (!f.tip.is_empty()).then(|| f.tip.clone()))
                aria-label=move || fresh.with(|f| if f.tip.is_empty() { f.note.clone() } else { f.tip.clone() })
                data-state=move || fresh.with(|f| if f.failed { "failed" } else if f.updating { "updating" } else if f.stale { "stale" } else { "current" })>
                <span class="ax-fresh-ic" aria-hidden="true">
                    {move || match fresh.with(|f| (f.failed, f.updating)) {
                        (true, _) => view! { <Icon name="alert-circle"/> }.into_any(),
                        (false, true) => view! { <span class="ax-fresh-spin"></span> }.into_any(),
                        _ => view! { <Icon name="clock"/> }.into_any(),
                    }}
                </span>
                <span class="ax-fresh-note">{move || fresh.with(|f| f.note.clone())}</span>
                <span class="ax-fresh-bar" aria-hidden="true" hidden=move || !fresh.with(|f| f.updating)></span>
            </div>
        </Show>
    }
}

#[component]
fn LoadingCards() -> impl IntoView {
    view! {
        <div class="ax-loading">
            <PageSplash name="Analytics"/>
        </div>
    }
}

#[component]
fn Kpis() -> impl IntoView {
    let ax = expect_context::<Ax>();
    let kpis = ax.part(|v| v.usage.kpis.clone());
    let apport_tip = ax.part(|v| v.usage.apport_tip.clone());
    let providers = ax.part(|v| v.usage.providers.clone());
    view! {
        <div class="kpis">
            {move || kpis.get().into_iter().map(|k| {
                let swatch = match k.swatch.as_str() {
                    "cost" => Some(view! { <Swatch color=key_color("cost") shape="line"/> }.into_any()),
                    "cache" => Some(view! { <Swatch color=key_color("cw") shape="half" color2=key_color("cr")/> }.into_any()),
                    "in" | "out" => Some(view! { <Swatch color=key_color(&k.swatch)/> }.into_any()),
                    _ => None,
                };
                let tip = apport_tip.get_untracked();
                view! {
                    <section class="plate kpi" data-key=k.key.clone()>
                        <div class="kpi-label">
                            {swatch}<span>{k.label}</span>
                            {k.apport.then(|| view! { <span class="info-dot" data-tip=tip tabindex="0" aria-label="How this is split"><Icon name="info"/></span> })}
                        </div>
                        <div class="kpi-val tnum" class:na=!k.has data-tip=(!k.tip.is_empty()).then_some(k.tip.clone())>{k.text}</div>
                        <div class="kpi-sub tnum">{runs(k.sub)}</div>
                    </section>
                }
            }).collect_view()}
        </div>
        <Show when=move || providers.with(|p| p.shown && !p.items.is_empty())>
            <p class="prov-line">
                <span class="cap">{move || providers.with(|p| p.label.clone())}</span>
                {move || {
                    let (items, note) = providers.with(|p| (p.items.clone(), p.note.clone()));
                    let n = items.len();
                    items.into_iter().enumerate().map(|(i, t)| view! {
                        <span class="prov-item" data-tip=t.tip>
                            {(!t.mark.is_empty()).then(|| view! { <ProviderMark provider=t.mark.clone() size=16/> })}
                            <span class="q2">{t.label}</span>
                            <b class="tnum" class:quiet=t.quiet>{t.value}</b>
                            {(i + 1 == n && !note.is_empty()).then(|| view! { <span class="q3 prov-note">{note.clone()}</span> })}
                        </span>
                    }).collect_view()
                }}
            </p>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> String {
        std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/fixtures/analytics-view.json"
        ))
        .expect("fixtures/analytics-view.json (recorded from the served view; the page fixture)")
    }

    #[test]
    fn the_fixture_view_reads_whole() {
        let v = parse(&fixture()).expect("version 7 view");
        assert_eq!(v.version, ANALYTICS_VIEW_VERSION);
        assert!(v.usage.ready && v.usage.available);
        assert_eq!(v.usage.kpis.len(), 5);
        assert!(v.usage.trend.pw > 0.0 && !v.usage.trend.paths.total.is_empty());
        assert!(v.usage.trend.lut.len() as f64 >= (v.usage.trend.pw / 2.0).floor());
        assert!(!v.usage.cbm.rows.is_empty() && !v.usage.donut.segs.is_empty());
        assert_eq!(v.usage.heat.cells.len(), 7 * 24);
        assert!(!v.quota.groups.is_empty() && !v.agenda.a.is_empty());
        assert!(!v.usage.calendar.cells.is_empty());
    }

    #[test]
    fn another_version_or_garbage_is_not_drawn() {
        assert!(parse("").is_none());
        assert!(parse("{\"version\":6}").is_none());
        assert!(parse("not json").is_none());
        let v = parse("{\"version\":7,\"usage\":{\"kpis\":null,\"head\":{\"read\":null}},\"agenda\":{\"a\":null}}")
            .expect("nulls tolerated");
        assert!(v.usage.kpis.is_empty() && v.usage.head.read.is_empty() && v.agenda.a.is_empty());
    }

    #[test]
    fn the_fresh_state_reads_whole_and_tolerates_nulls() {
        let f: Fresh = serde_json::from_str(
            r#"{"shown":true,"updating":true,"stale":true,"failed":false,"asOf":1763028000000,"note":"Updating · data from 2m ago","tip":"Updating."}"#,
        )
        .expect("fresh state");
        assert!(f.shown && f.updating && f.stale && !f.failed);
        assert_eq!(f.as_of, Some(1763028000000.0));
        assert_eq!(f.note, "Updating · data from 2m ago");
        assert_eq!(f.tip, "Updating.");
        let none: Fresh =
            serde_json::from_str(r#"{"shown":false,"asOf":null,"note":null,"tip":null}"#)
                .expect("nulls");
        assert!(!none.shown && none.as_of.is_none() && none.note.is_empty() && none.tip.is_empty());
        assert_eq!(
            serde_json::from_str::<Fresh>("not json").unwrap_or_default(),
            Fresh::default()
        );
    }

    #[test]
    fn scope_icons_fall_back_to_info() {
        assert_eq!(line_icon("wallet"), "wallet");
        assert_eq!(line_icon("anything"), "info");
    }
}
