//! The seam (`globalThis.aacWasm.exports`): the frame installs nothing and holds nothing — the controller's state
//! lives here, and the frame runs the effects it is handed.
//!
//! - `accountsDashboard(json)` — the dashboard response as last read (the frame pushes it after every read and after
//!   a save's own answer).
//! - `accountsCommand(name, json)` — one command (`loadRegistry`, `loadSignin`, `loadPrefs`, `loadAll`, `migrate`,
//!   `reset`, `handle`, `answer`, `timer`, `copied`, `networked`, `signinBusy`, `later`); the effects to run, as JSON.
//! - `accountsState()` — the page state the view reads (`registry`, `flows`, `lines`, `busyAct`, `visPending`,
//!   `signin`, `prefs`), in the shape `accountsView`'s context parses.
//!
//! Called from a function, never a module body: page modules are evaluated before the instance is bound.

use super::{Controller, effects};
use serde_json::{Value, json};
use std::cell::RefCell;

thread_local! {
    static CONTROLLER: RefCell<Controller> =
        RefCell::new(Controller::new(crate::accounts::view::Clock::browser(0.0, "")));
}

/// The dashboard response, as the frame last read it.
#[allow(dead_code)] // exported to the page through the seam; the browser calls it, Rust does not
#[wasm_bindgen::prelude::wasm_bindgen(js_name = accountsDashboard)]
pub fn accounts_dashboard(json: &str) {
    let data = serde_json::from_str::<Value>(json).unwrap_or(Value::Null);
    CONTROLLER.with(|controller| {
        controller
            .borrow_mut()
            .command("dashboard", &json!({ "data": data }));
    });
}

/// One command; its effects, as JSON.
#[allow(dead_code)] // exported to the page through the seam; the browser calls it, Rust does not
#[wasm_bindgen::prelude::wasm_bindgen(js_name = accountsCommand)]
pub fn accounts_command(name: &str, arg: &str) -> String {
    let arg = serde_json::from_str::<Value>(arg).unwrap_or(Value::Null);
    CONTROLLER.with(|controller| effects(controller.borrow_mut().command(name, &arg)))
}

/// The action kinds the controller answers, so the frame knows which of the page's actions are its own.
#[allow(dead_code)] // exported to the page through the seam; the browser calls it, Rust does not
#[wasm_bindgen::prelude::wasm_bindgen(js_name = accountsActions)]
pub fn accounts_actions() -> String {
    serde_json::to_string(super::HANDLED_ACTIONS).unwrap_or_default()
}

/// The page's state, for the view's context.
#[allow(dead_code)] // exported to the page through the seam; the browser calls it, Rust does not
#[wasm_bindgen::prelude::wasm_bindgen(js_name = accountsState)]
pub fn accounts_state() -> String {
    CONTROLLER.with(|controller| controller.borrow().state_json())
}
