mod actions;
pub mod checks;
pub mod controller;
mod flow;
pub mod gates;
pub mod kinds;
pub(crate) mod layout;
mod login_delivery;
mod logins;
pub mod model;
mod provider;
pub mod refusals;
pub mod routes;
pub mod rows;
pub(crate) mod settings;
pub(crate) mod update;
pub mod view;

use crate::frame::FrameCtx;
use crate::ui::PageSplash;
use layout::CardKey;
use leptos::prelude::*;
use model::AccountsView;
use wasm_bindgen::JsCast;

pub(crate) type Act = Callback<(String, String)>;

#[derive(Clone, Copy)]
pub(crate) struct Page {
    pub view: Memo<Option<AccountsView>>,
    pub busy: Signal<bool>,
    pub selected: Memo<String>,
    pub act: Act,
    pub ctx: FrameCtx,
}

impl Page {
    pub fn send(&self, kind: &str, value: &str) {
        self.act.run((kind.to_string(), value.to_string()));
    }
}

fn measure(el: &web_sys::HtmlElement) -> f64 {
    let style = window().get_computed_style(el).ok().flatten();
    let pad = |name: &str| {
        style
            .as_ref()
            .and_then(|s| s.get_property_value(name).ok())
            .and_then(|v| v.trim_end_matches("px").parse::<f64>().ok())
            .unwrap_or(0.0)
    };
    el.client_width() as f64 - pad("padding-left") - pad("padding-right")
}

#[component]
pub fn AccountsPage(ctx: FrameCtx) -> impl IntoView {
    let dash = ctx.dash;
    let parsed = Memo::new(move |_| dash.accounts.with(|json| model::parse(json)));
    let view = Memo::new(move |_| parsed.with(|p| p.clone().ok().flatten()));
    let problem = Memo::new(move |_| parsed.with(|p| p.clone().err()));
    let selected = Memo::new(move |_| {
        dash.details.with(|json| {
            serde_json::from_str::<serde_json::Value>(json)
                .ok()
                .and_then(|v| v.get("id").and_then(|id| id.as_str()).map(String::from))
                .unwrap_or_default()
        })
    });
    let act: Act = Callback::new(move |(kind, value): (String, String)| {
        dash.act(&kind, &value);
    });
    let page = Page {
        view,
        busy: dash.busy.into(),
        selected,
        act,
        ctx,
    };
    provide_context(page);

    let root = NodeRef::<leptos::html::Div>::new();
    let width = RwSignal::new(0.0_f64);
    let remeasure = move || {
        let Some(Some(el)) = root.try_get_untracked() else {
            return;
        };
        let w = measure(el.unchecked_ref());
        if w > 0.0
            && width
                .try_get_untracked()
                .is_some_and(|old| (w - old).abs() >= 1.0)
        {
            let _ = width.try_set(w);
        }
    };
    let on_resize = window_event_listener(leptos::ev::resize, move |_| remeasure());
    on_cleanup(move || on_resize.remove());
    Effect::new(move |_| {
        if ctx.route.get() == crate::Page::Accounts {
            let again = wasm_bindgen::closure::Closure::once_into_js(remeasure);
            let _ = window().request_animation_frame(again.unchecked_ref());
        }
    });
    Effect::new(move |_| {
        if root.get().is_some() {
            remeasure();
        }
    });

    let measured = RwSignal::new(std::collections::HashMap::<String, f64>::new());
    let plan = Memo::new(move |prev: Option<&Option<Vec<Vec<CardKey>>>>| {
        let w = width.get();
        let cards = view.with(|v| v.as_ref().map(|v| layout::cards(v, w)))?;
        let cards = measured.with(|m| layout::with_measured(cards, m));
        Some(layout::choose(prev.and_then(|p| p.as_ref()), &cards, w))
    });
    Effect::new(move |_| {
        plan.track();
        view.track();
        let again = wasm_bindgen::closure::Closure::once_into_js(move || {
            let Some(Some(el)) = root.try_get_untracked() else {
                return;
            };
            let found = lasting_heights(el.unchecked_ref());
            if found.is_empty() {
                return;
            }
            let changed = measured.try_with_untracked(|m| {
                found
                    .iter()
                    .any(|(k, h)| m.get(k).is_none_or(|old| (old - h).abs() > 4.0))
            });
            if changed == Some(true) {
                let _ = measured.try_set(found);
            }
        });
        let _ = window().request_animation_frame(again.unchecked_ref());
    });

    let waiting = Memo::new(move |_| view.with(|v| v.is_none()) && problem.with(|p| p.is_none()));
    crate::frame::mark_ready_when(crate::Page::Accounts, move || !waiting.get());
    view! {
        <div class="page ac-page" node_ref=root>
            {move || problem.get().map(|msg| view! { <p class="ac-note crit">{msg}</p> })}
            <Show when=move || waiting.get()><PageSplash name="Accounts & Settings"/></Show>
            {move || view.with(|v| v.as_ref().map(|v| v.access_message.clone()).filter(|m| !m.is_empty()))
                .map(|msg| view! { <p class="ac-note">{msg}</p> })}
            <Show when={move || layout::column_count(width.get()) >= 2 && view.with(|v| v.is_some())}>
                <div class="ac-top">{card(page, CardKey::Update)}</div>
            </Show>
            <div class="ac-cols" style=move || format!("--ac-cols:{}", plan.with(|p| p.as_ref().map(|c| c.len()).unwrap_or(1)))>
                <For each={move || (0..plan.with(|p| p.as_ref().map(|c| c.len()).unwrap_or(0))).collect::<Vec<usize>>()}
                    key=|i| *i
                    children=move |i| {
                        let keys = Memo::new(move |_| plan.with(|p| p.as_ref().and_then(|c| c.get(i).cloned()).unwrap_or_default()));
                        view! {
                            <div class="ac-col">
                                <For each=move || keys.get() key=|k| k.clone() children=move |k| card(page, k)/>
                            </div>
                        }
                    }/>
            </div>
            <Show when=move || view.with(|v| v.is_some())>
                <logins::LoginsPlate ctx=ctx/>
            </Show>
        </div>
    }
}

fn lasting_heights(root: &web_sys::Element) -> std::collections::HashMap<String, f64> {
    let all = |el: &wasm_bindgen::JsValue, selector: &str| -> Vec<web_sys::Element> {
        js_sys::Reflect::get(el, &"querySelectorAll".into())
            .ok()
            .and_then(|f| f.dyn_into::<js_sys::Function>().ok())
            .and_then(|f| f.call1(el, &selector.into()).ok())
            .map(|list| {
                js_sys::Array::from(&list)
                    .iter()
                    .filter_map(|n| n.dyn_into::<web_sys::Element>().ok())
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut out = std::collections::HashMap::new();
    for slot in all(root.as_ref(), ".ac-slot[data-card]") {
        let Some(name) = slot.get_attribute("data-card") else {
            continue;
        };
        let mut h = slot.get_bounding_client_rect().height();
        for part in all(
            slot.as_ref(),
            ".flow, .row-line, .confirm-line, .pw-form, .ut-details",
        ) {
            h -= part.get_bounding_client_rect().height() + 8.0;
        }
        if h > 0.0 {
            out.insert(name, h.max(40.0));
        }
    }
    out
}

fn card(page: Page, key: CardKey) -> AnyView {
    let name = key.name();
    view! { <div class="ac-slot" data-card=name>{card_view(page, key)}</div> }.into_any()
}

fn card_view(page: Page, key: CardKey) -> AnyView {
    match key {
        CardKey::Update => view! { <update::UpdateCard page=page/> }.into_any(),
        CardKey::Provider(id) => view! { <provider::ProviderCard page=page id=id/> }.into_any(),
        CardKey::Signin => view! { <settings::SigninCard page=page/> }.into_any(),
        CardKey::Settings => view! { <settings::SettingsCard page=page/> }.into_any(),
        CardKey::Cleanup => view! { <settings::CleanupCard page=page/> }.into_any(),
        CardKey::Logs => view! { <settings::LogSourcesCard page=page/> }.into_any(),
        CardKey::About => view! { <settings::AboutCard page=page/> }.into_any(),
    }
}

#[component]
pub(crate) fn CardHead(
    title: &'static str,
    #[prop(optional, into)] meta: Option<Signal<String>>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    view! {
        <div class="plate-head ac-head">
            <h2>{title}</h2>
            {meta.map(|m| view! { <span class="plate-meta">{move || m.get()}</span> })}
            {children.map(|c| view! { <div class="plate-tools">{c()}</div> })}
        </div>
    }
}
