//! The frame's Back entries over an open Details overlay, ported from `installFrameDashboard` (row 39). Below 1280 px a
//! Details session takes one history entry, Back over it closes Details, and closing Details takes its own entry back —
//! but never a tab's entry: after a tab change the entry on top is the frame's, and Back would undo the tab.
//!
//! The rules are `Core`, plain data with the width and the current history state handed in, so they test on the host
//! (the JS suite's two cases, by name). The browser half installs `window.aacFrameOverlay` for the dashboard controller
//! (`push`, `consume`, `depth`) and answers the frame's own `popstate`.

use leptos::prelude::window;
use wasm_bindgen::JsValue;

/// The width below which Details takes one Back entry (the JS module's `OVERLAY_HISTORY_BELOW`).
pub const BELOW: f64 = 1280.0;

/// What closing the overlay should do with history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Consume {
    Nothing,
    /// Take our own entry back (`history.back()`).
    Back,
}

/// What a `popstate` was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Popped {
    /// Our own `history.back()` taking a closed overlay's entry: nothing to answer.
    Ours,
    /// The person pressed Back over an open Details: close it.
    Close,
    /// No overlay: the frame routes the address as usual.
    Route,
}

/// The entries' rules, in plain data.
#[derive(Default)]
pub struct Core {
    depth: u32,
    consuming: bool,
}

impl Core {
    pub fn depth(&self) -> u32 {
        self.depth
    }

    /// A Details session opened: below 1280 px it takes one entry (a second row tapped while it is open swaps in
    /// place, and the caller only asks on the first).
    pub fn push(&mut self, width: f64) -> bool {
        if width >= BELOW {
            return false;
        }
        self.depth += 1;
        true
    }

    /// Details closed: `on_our_entry` is whether the history state on top is the overlay's own (`{aac: 'overlay'}`).
    pub fn consume(&mut self, width: f64, on_our_entry: bool) -> Consume {
        if width >= BELOW || self.depth == 0 {
            return Consume::Nothing;
        }
        self.depth -= 1;
        if !on_our_entry {
            return Consume::Nothing;
        }
        self.consuming = true;
        Consume::Back
    }

    /// A `popstate` arrived.
    pub fn popped(&mut self) -> Popped {
        if self.consuming {
            self.consuming = false;
            return Popped::Ours;
        }
        if self.depth > 0 {
            self.depth -= 1;
            return Popped::Close;
        }
        Popped::Route
    }
}

thread_local! {
    static CORE: std::cell::RefCell<Core> = const { std::cell::RefCell::new(Core { depth: 0, consuming: false }) };
}

fn width() -> f64 {
    window()
        .inner_width()
        .ok()
        .and_then(|w| w.as_f64())
        .unwrap_or(0.0)
}

fn state_is_ours() -> bool {
    let Ok(history) = window().history() else {
        return false;
    };
    let state = history.state().unwrap_or(JsValue::NULL);
    js_sys::Reflect::get(&state, &"aac".into())
        .ok()
        .and_then(|v| v.as_string())
        .is_some_and(|aac| aac == "overlay")
}

/// Installs `window.aacFrameOverlay` for the dashboard controller (`push`, `consume`, `depth`). The controller calls it
/// where it used to keep its own depth counter.
pub fn install() {
    let api = js_sys::Object::new();
    let set = |name: &str, value: JsValue| {
        let _ = js_sys::Reflect::set(&api, &name.into(), &value);
    };

    let push = wasm_bindgen::closure::Closure::<dyn Fn()>::new(move || {
        let take = CORE.with(|core| core.borrow_mut().push(width()));
        if !take {
            return;
        }
        let Ok(history) = window().history() else {
            return;
        };
        let state = js_sys::Object::new();
        let _ = js_sys::Reflect::set(&state, &"aac".into(), &"overlay".into());
        let _ = history.push_state_with_url(&state, "", None);
    });
    set("push", push.into_js_value());

    let consume = wasm_bindgen::closure::Closure::<dyn Fn()>::new(move || {
        let ours = state_is_ours();
        let action = CORE.with(|core| core.borrow_mut().consume(width(), ours));
        if action != Consume::Back {
            return;
        }
        let Ok(history) = window().history() else {
            return;
        };
        if history.back().is_err() {
            // The entry could not be taken back: do not swallow the next person-pressed Back.
            CORE.with(|core| {
                let mut core = core.borrow_mut();
                let _ = core.popped();
            });
        }
    });
    set("consume", consume.into_js_value());

    let depth = wasm_bindgen::closure::Closure::<dyn Fn() -> JsValue>::new(move || {
        CORE.with(|core| JsValue::from_f64(core.borrow().depth() as f64))
    });
    set("depth", depth.into_js_value());

    let _ = js_sys::Reflect::set(&window(), &"aacFrameOverlay".into(), &api);
}

/// A `popstate` reached the frame: true when it closed an open Details (the caller draws nothing more), false when the
/// frame should route the address as usual.
pub fn popped() -> bool {
    CORE.with(|core| core.borrow_mut().popped()) == Popped::Close
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn below_1280_details_takes_one_back_entry_and_desktop_takes_none() {
        // 1920: no entry, and Back is the frame's own.
        let mut wide = Core::default();
        assert!(!wide.push(1920.0));
        assert_eq!(wide.depth(), 0);
        assert_eq!(wide.popped(), Popped::Route);
        // 900: one entry for the Details session (the controller asks only when none is open, so retargeting a row
        // never stacks one).
        let mut core = Core::default();
        assert!(core.push(900.0));
        assert_eq!(core.depth(), 1);
    }

    #[test]
    fn a_back_press_over_details_closes_it_and_opening_again_takes_a_new_entry() {
        let mut core = Core::default();
        assert!(core.push(900.0));
        assert_eq!(core.depth(), 1);
        // the person pressed Back: the browser took our entry, so this is a close, not our own back()
        assert_eq!(core.popped(), Popped::Close);
        assert_eq!(core.depth(), 0);
        assert!(core.push(900.0));
        assert_eq!(core.depth(), 1);
        // our own closing (the Details panel's close button) takes the entry back
        assert_eq!(core.consume(900.0, true), Consume::Back);
        // and our history.back() must not be read as a person's Back
        assert_eq!(core.popped(), Popped::Ours);
        assert_eq!(core.depth(), 0);
    }

    #[test]
    fn closing_details_after_a_tab_change_never_takes_the_tabs_entry() {
        let mut core = Core::default();
        assert!(core.push(900.0));
        // the frame pushed a tab's entry over ours (frame.rs push_history, state null)
        assert_eq!(core.consume(900.0, false), Consume::Nothing);
        assert_eq!(core.depth(), 0);
        // the tab's entry is untouched: a Back here routes, it does not close anything
        assert_eq!(core.popped(), Popped::Route);
    }

    #[test]
    fn a_wide_or_closed_overlay_consumes_nothing() {
        let mut wide = Core::default();
        assert_eq!(wide.consume(1920.0, true), Consume::Nothing);
        assert_eq!(wide.popped(), Popped::Route);
        let mut none = Core::default();
        assert_eq!(none.consume(900.0, true), Consume::Nothing);
        assert_eq!(none.popped(), Popped::Route);
    }
}
