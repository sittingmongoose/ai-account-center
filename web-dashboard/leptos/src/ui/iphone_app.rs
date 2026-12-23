use leptos::prelude::*;
use wasm_bindgen::{JsCast, JsValue};

fn bridge() -> Option<JsValue> {
    ["webkit", "messageHandlers", "aacHologram"]
        .into_iter()
        .try_fold(JsValue::from(window()), |holder, name| {
            js_sys::Reflect::get(&holder, &name.into())
                .ok()
                .filter(JsValue::is_object)
        })
}

pub fn holds_this_page() -> bool {
    bridge().is_some()
}

pub fn change_address() {
    let Some(bridge) = bridge() else { return };
    let message = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&message, &"action".into(), &"address".into());
    let post = js_sys::Reflect::get(&bridge, &"postMessage".into())
        .ok()
        .and_then(|f| f.dyn_into::<js_sys::Function>().ok());
    if let Some(post) = post {
        let _ = post.call1(&bridge, &message);
    }
}
