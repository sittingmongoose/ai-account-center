use crate::Page;
use crate::analytics::{feed::Feed, view};
use crate::frame::FrameCtx;
use crate::home::{self, HomeState};
use crate::ui::Icon;
use leptos::prelude::*;
use wasm_bindgen::{JsCast, JsValue, prelude::Closure};

#[derive(Clone, Copy)]
struct Mode {
    page: RwSignal<Option<Page>>,
    reading: RwSignal<bool>,
    loading: RwSignal<bool>,
}

impl Mode {
    fn close(self) {
        self.page.try_set(None);
        self.reading.try_set(false);
        self.loading.try_set(false);
    }

    fn fail(self, ctx: FrameCtx) {
        self.close();
        ctx.toast(
            "error",
            "Hologram unavailable",
            "The 3D view could not start. Check your connection and WebGL, then reload the page.",
            5500,
        );
    }
}

pub fn provide_mode(ctx: FrameCtx) {
    let mode = Mode {
        page: RwSignal::new(None),
        reading: RwSignal::new(false),
        loading: RwSignal::new(false),
    };
    provide_context(mode);
    Effect::new(move |_| {
        let route = ctx.route.get();
        if mode.page.get_untracked().is_some_and(|p| p != route) {
            mode.close();
        }
    });
}

#[component]
pub fn Entry(ctx: FrameCtx) -> impl IntoView {
    let mode = expect_context::<Mode>();
    let title = move || {
        if mode.loading.get() {
            "Cancel loading hologram"
        } else if mode.reading.get() {
            "Return to hologram"
        } else {
            "Hologram"
        }
    };
    view! {
        <Show when=move || matches!(ctx.route.get(), Page::Home | Page::Analytics)>
            <button class="icon-btn holo-entry" class:active=move || mode.reading.get()
                title=title aria-label=title aria-haspopup="dialog" data-probe="hologram"
                on:click=move |_| {
                    if mode.loading.get_untracked() {
                        mode.close();
                    } else if mode.reading.get_untracked() {
                        mode.reading.set(false);
                    } else {
                        mode.loading.set(true);
                        mode.page.set(Some(ctx.route.get_untracked()));
                    }
                }>
                {move || if mode.loading.get() {
                    view! { <crate::ui::Spinner/> }.into_any()
                } else {
                    view! { <Icon name="hologram"/> }.into_any()
                }}
                <span>{move || if mode.reading.get() { "Return to 3D" } else { "Hologram" }}</span>
            </button>
        </Show>
    }
}

fn call(target: &JsValue, name: &str, args: &[JsValue]) -> Option<JsValue> {
    let f = js_sys::Reflect::get(target, &name.into())
        .ok()?
        .dyn_into::<js_sys::Function>()
        .ok()?;
    let array = js_sys::Array::new();
    for arg in args {
        array.push(arg);
    }
    f.apply(target, &array).ok()
}

struct Renderer {
    instance: JsValue,
    _action: Closure<dyn Fn(String, String)>,
}

impl Drop for Renderer {
    fn drop(&mut self) {
        call(&self.instance, "dispose", &[]);
    }
}

async fn load() -> Option<JsValue> {
    let promise = call(&window(), "aacLoadHologram", &[])?
        .dyn_into::<js_sys::Promise>()
        .ok()?;
    wasm_bindgen_futures::JsFuture::from(promise).await.ok()
}

fn attach(ctx: FrameCtx, mode: Mode, page: Page, feed: Option<Feed>) {
    if let Some(feed) = feed {
        feed.open_scene(true);
        on_cleanup(move || feed.open_scene(false));
    }
    let handle = StoredValue::new_local(None::<Renderer>);
    let ready = RwSignal::new(false);
    let active = move || {
        !ready.is_disposed()
            && mode.page.try_get_untracked() == Some(Some(page))
            && ctx.route.try_get_untracked() == Some(page)
    };
    leptos::task::spawn_local(async move {
        let module = load().await;
        if !active() {
            return;
        }
        let action = Closure::<dyn Fn(String, String)>::new(move |key: String, value: String| {
            if !active() {
                return;
            }
            match key.as_str() {
                "exit" => mode.close(),
                "failed" => mode.fail(ctx),
                "inspect" => mode.reading.set(true),
                "details" if page == Page::Home => {
                    mode.reading.set(true);
                    ctx.dash.act("details", &value);
                }
                "analytics-range" | "analytics-provider" | "analytics-heat" | "analytics-donut"
                | "analytics-split" | "analytics-cache" | "analytics-cbm-sort"
                | "analytics-focus" | "analytics-compare" => {
                    if let Some(feed) = feed {
                        feed.act(&key, &value);
                    }
                }
                _ => {}
            }
        });
        let instance = module.and_then(|module| {
            call(
                &module,
                "open",
                &[page.id().into(), action.as_ref().clone()],
            )
        });
        let Some(instance) = instance.filter(JsValue::is_object) else {
            mode.fail(ctx);
            return;
        };
        handle.set_value(Some(Renderer {
            instance,
            _action: action,
        }));
        ready.set(true);
    });

    let drawable = move || ready.get() && feed.is_none_or(|feed| feed.scene_drawn());
    let send = move |name: &str, args: &[JsValue]| {
        if active() {
            let instance = handle.with_value(|h| h.as_ref().map(|r| r.instance.clone()));
            if let Some(instance) = instance
                && call(&instance, name, args).is_none()
            {
                mode.fail(ctx);
            }
        }
    };
    Effect::new(move |_| {
        if drawable() {
            if let Some(feed) = feed {
                feed.analytics.with(|json| {
                    if view::parse(json).is_some() || json.is_empty() {
                        send("update", &[json.as_str().into()]);
                    }
                });
            } else {
                let refusal = ctx.dash.home_refusal.get();
                ctx.dash.dashboard.with(|json| {
                    let accepted = matches!(home::parse(json, &refusal), HomeState::Ready(_));
                    send(
                        "update",
                        &[if accepted { json.as_str() } else { "" }.into()],
                    );
                });
            }
        }
    });
    Effect::new(move |_| {
        if ready.get() {
            if let Some(feed) = feed {
                send(
                    "health",
                    &[
                        feed.fresh.get().into(),
                        feed.loading.get().into(),
                        feed.head.get().into(),
                    ],
                );
            } else {
                send(
                    "health",
                    &[
                        ctx.dash.chrome.get().into(),
                        ctx.dash.home_refusal.get().into(),
                    ],
                );
            }
        }
    });
    Effect::new(move |_| {
        if drawable() && !mode.reading.get() {
            mode.loading.set(false);
            send("show", &[]);
        }
    });
}

#[component]
pub fn Stage(page: Page) -> impl IntoView {
    let Some(mode) = use_context::<Mode>() else {
        return ().into_any();
    };
    let ctx = expect_context::<FrameCtx>();
    let feed = use_context::<Feed>();
    view! {
        <Show when=move || mode.page.get() == Some(page) && ctx.route.get() == page>
            {move || attach(ctx, mode, page, feed)}
        </Show>
    }
    .into_any()
}
