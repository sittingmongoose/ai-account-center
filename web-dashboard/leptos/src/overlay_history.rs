use leptos::prelude::window;
use wasm_bindgen::JsValue;

pub const BELOW: f64 = 1280.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Consume {
    Nothing,
    Back,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Popped {
    Ours,
    Close,
    Route,
}

#[derive(Default)]
pub struct Core {
    depth: u32,
    consuming: bool,
}

impl Core {
    #[cfg(test)]
    fn depth(&self) -> u32 {
        self.depth
    }

    pub fn push(&mut self, width: f64) -> bool {
        if width >= BELOW {
            return false;
        }
        self.depth += 1;
        true
    }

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

pub(crate) fn push() {
    if !CORE.with(|core| core.borrow_mut().push(width())) {
        return;
    }
    let Ok(history) = window().history() else {
        return;
    };
    let state = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&state, &"aac".into(), &"overlay".into());
    let _ = history.push_state_with_url(&state, "", None);
}

pub(crate) fn consume() {
    let ours = state_is_ours();
    let action = CORE.with(|core| core.borrow_mut().consume(width(), ours));
    if action == Consume::Back
        && window()
            .history()
            .and_then(|history| history.back())
            .is_err()
    {
        CORE.with(|core| {
            let _ = core.borrow_mut().popped();
        });
    }
}

pub fn popped() -> bool {
    CORE.with(|core| core.borrow_mut().popped()) == Popped::Close
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn below_1280_details_takes_one_back_entry_and_desktop_takes_none() {
        let mut wide = Core::default();
        assert!(!wide.push(1920.0));
        assert_eq!(wide.depth(), 0);
        assert_eq!(wide.popped(), Popped::Route);
        let mut core = Core::default();
        assert!(core.push(900.0));
        assert_eq!(core.depth(), 1);
    }

    #[test]
    fn a_back_press_over_details_closes_it_and_opening_again_takes_a_new_entry() {
        let mut core = Core::default();
        assert!(core.push(900.0));
        assert_eq!(core.depth(), 1);
        assert_eq!(core.popped(), Popped::Close);
        assert_eq!(core.depth(), 0);
        assert!(core.push(900.0));
        assert_eq!(core.depth(), 1);
        assert_eq!(core.consume(900.0, true), Consume::Back);
        assert_eq!(core.popped(), Popped::Ours);
        assert_eq!(core.depth(), 0);
    }

    #[test]
    fn closing_details_after_a_tab_change_never_takes_the_tabs_entry() {
        let mut core = Core::default();
        assert!(core.push(900.0));
        assert_eq!(core.consume(900.0, false), Consume::Nothing);
        assert_eq!(core.depth(), 0);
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
