use super::icons::Logo;
use leptos::prelude::*;
use wasm_bindgen::JsCast;

pub const BOOT_ID: &str = "aac-boot";

pub const BOOT_DATA_WAIT_MS: u64 = 4_000;

const FADE_MS: i32 = 200;

pub fn boot_shown() -> bool {
    document().get_element_by_id(BOOT_ID).is_some()
}

pub fn dismiss_boot(fade: bool) {
    let Some(boot) = document().get_element_by_id(BOOT_ID) else {
        return;
    };
    boot.remove_attribute("id").ok();
    if !fade {
        boot.remove();
        return;
    }
    let _ = boot.class_list().add_1("boot-done");
    let remove = wasm_bindgen::closure::Closure::once_into_js(move || boot.remove());
    let _ = window()
        .set_timeout_with_callback_and_timeout_and_arguments_0(remove.unchecked_ref(), FADE_MS);
}

fn splash_body(name: String) -> impl IntoView {
    view! {
        <div class="splash-in">
            <div class="splash-brand"><Logo/><span class="brand-name">{name}</span></div>
            <div class="splash-bar" aria-hidden="true"><i></i></div>
        </div>
    }
}

#[component]
pub fn Splash() -> impl IntoView {
    view! {
        <div class="boot-splash" role="status" aria-label="AI Account Center is loading">
            {splash_body("AI Account Center".into())}
        </div>
    }
}

#[component]
pub fn PageSplash(name: &'static str) -> impl IntoView {
    view! {
        <div class="page-splash" role="status" aria-label=format!("Loading {name}")>
            {splash_body(name.into())}
        </div>
    }
}
