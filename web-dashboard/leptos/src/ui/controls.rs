use leptos::prelude::*;

#[component]
pub fn Toggle(
    #[prop(into)] on: Signal<bool>,
    #[prop(into)] enabled: Signal<bool>,
    #[prop(optional, into)] label: Option<String>,
    #[prop(optional, into)] aria: Option<String>,
    #[prop(optional, into)] tip: Option<Signal<String>>,
    #[prop(optional, into)] probe: Option<String>,
    #[prop(optional)] small: bool,
    on_toggle: Callback<bool>,
    #[prop(optional)] on_reason: Option<Callback<()>>,
) -> impl IntoView {
    let shown = RwSignal::new(on.get_untracked());
    Effect::new(move |_| {
        let value = on.get();
        enabled.track();
        shown.set(value);
    });
    let has_label = label.is_some();
    let aria = aria.or_else(|| label.clone()).unwrap_or_default();
    view! {
        <button type="button" class="tg" class:sm=small class:labelled=has_label role="switch"
            aria-checked=move || if shown.get() { "true" } else { "false" }
            aria-disabled=move || if enabled.get() { "false" } else { "true" }
            aria-label=(!has_label).then(|| aria.clone())
            title=move || tip.map(|t| t.get()).filter(|t| !t.is_empty())
            data-probe=probe
            on:click=move |e: web_sys::MouseEvent| {
                e.stop_propagation();
                if !enabled.get_untracked() {
                    if let Some(reason) = on_reason { reason.run(()); }
                    return;
                }
                let next = !shown.get_untracked();
                shown.set(next);
                on_toggle.run(next);
            }>
            {label.map(|l| view! { <span class="tg-label">{l}</span> })}
            <span class="tg-track" class:on=move || shown.get()><span class="tg-thumb"></span></span>
        </button>
    }
}

#[component]
pub fn Spinner() -> impl IntoView {
    view! {
        <svg class="spin" viewBox="0 0 24 24" aria-hidden="true">
            <path class="spin-ring" d="M12 3 A9 9 0 1 1 11.99 3"/>
            <path class="spin-arc" d="M21 12 A9 9 0 0 0 12 3"/>
        </svg>
    }
}

#[component]
pub fn ComingWord() -> impl IntoView {
    view! { <span class="coming">"coming"</span> }
}

#[component]
pub fn CheckLine(
    checked: RwSignal<bool>,
    #[prop(into)] enabled: Signal<bool>,
    text: String,
    #[prop(optional, into)] sub: Option<Signal<String>>,
    #[prop(optional, into)] probe: Option<String>,
) -> impl IntoView {
    view! {
        <label class="check" class:off=move || !enabled.get() data-probe=probe>
            <input type="checkbox" prop:checked=move || checked.get() disabled=move || !enabled.get()
                on:change=move |e| checked.set(event_target_checked(&e))/>
            <span class="check-text">{text}{sub.map(|s| view! { <span class="check-sub">{move || s.get()}</span> })}</span>
        </label>
    }
}
