//! The usage meter of Home and Details (Slint `components/meter.slint`): a track with ticks at a quarter, half and three
//! quarters, a severity fill under a white wash, an overage segment past 100%, and a dashed
//! track with words for a window that has no reading (never a zero bar).
//!
//! Motion (README-ARCHITECTURE.md, Motion): on its first reading a meter sweeps from 0 after its `delay` while its number
//! counts up, and its colour climbs the ramp with the moving value, so a mid-sweep "24%" is never red. A later reading
//! moves from the one before, at once. Every move uses the non-overshooting ease-out `cubic-bezier(0.2, 0.8, 0.2, 1)`:
//! the fill never shows more than the reading, not even for a frame. Nothing runs once a move has settled.

use super::charts::{page_bounds, page_safe, tip_centre};
use leptos::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::Closure;

type MeterRun = (f64, f64, f64, f64);
type MeterFrame = Closure<dyn FnMut(f64)>;

/// One window's reading as view-model.mjs `meterView` words it (aac-api `MeterView`, shared with the Rust server). `key`
/// empty is an intentionally empty slot (a Pro account in the Fable column); `has_value` false is a real window with
/// no reading.
pub use aac_api::home::MeterView;

/// Severity of a used share (theme.slint `severity`): calm under 80, warn from 80, crit from 95, over past 100.
pub fn severity_of(used: f64) -> &'static str {
    if used > 100.0 {
        "over"
    } else if used >= 95.0 {
        "crit"
    } else if used >= 80.0 {
        "warn"
    } else {
        "calm"
    }
}

/// `cubic-bezier(0.2, 0.8, 0.2, 1)` at progress `x` (0..1). Its control points stay at or under 1, so it never
/// overshoots.
pub fn ease_out(x: f64) -> f64 {
    fn curve(t: f64, p1: f64, p2: f64) -> f64 {
        let u = 1.0 - t;
        3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t
    }
    let x = x.clamp(0.0, 1.0);
    let (mut lo, mut hi, mut t) = (0.0, 1.0, x);
    for _ in 0..30 {
        let at = curve(t, 0.2, 0.2);
        if (at - x).abs() < 1e-6 {
            break;
        }
        if at < x {
            lo = t;
        } else {
            hi = t;
        }
        t = (lo + hi) / 2.0;
    }
    curve(t, 0.8, 1.0)
}

/// The meter sweep's length (Slint `Motion.meter`).
const SWEEP_MS: f64 = 1050.0;

thread_local! {
    static MOTION: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Whether a media query matches (`window.matchMedia`), false where it can't be asked.
pub fn media_matches(query: &str) -> bool {
    let win = window();
    js_sys::Reflect::get(&win, &"matchMedia".into())
        .ok()
        .and_then(|f| f.dyn_into::<js_sys::Function>().ok())
        .and_then(|f| f.call1(&win, &query.into()).ok())
        .and_then(|list| js_sys::Reflect::get(&list, &"matches".into()).ok())
        .and_then(|m| m.as_bool())
        .unwrap_or(false)
}

/// Motion is on unless the system asks for less, or a headless capture runs without `?motion` (the screenshot
/// guard the Slint dashboard had).
pub fn motion_on() -> bool {
    MOTION.with(|m| {
        if let Some(on) = m.get() {
            return on;
        }
        let reduced = media_matches("(prefers-reduced-motion: reduce)");
        let headless = window()
            .navigator()
            .user_agent()
            .map(|ua| ua.contains("HeadlessChrome"))
            .unwrap_or(false);
        let asked = window()
            .location()
            .search()
            .unwrap_or_default()
            .split(['?', '&'])
            .any(|p| p == "motion");
        let on = !reduced && (!headless || asked);
        m.set(Some(on));
        on
    })
}

/// Drives one value to its target with the ease-out, frame by frame, and stops when it lands. A plain browser frame
/// loop (not a Leptos timer), so a re-render around it never cancels a move half way (NOTES.md).
#[derive(Clone)]
struct Mover {
    shown: RwSignal<f64>,
    /// from, to, start time (ms), delay (ms)
    run: Rc<RefCell<Option<MeterRun>>>,
    frame: Rc<RefCell<Option<MeterFrame>>>,
    looping: Rc<Cell<bool>>,
}

impl Mover {
    fn new(start: f64) -> Self {
        Mover {
            shown: RwSignal::new(start),
            run: Rc::new(RefCell::new(None)),
            frame: Rc::new(RefCell::new(None)),
            looping: Rc::new(Cell::new(false)),
        }
    }

    fn go(&self, to: f64, delay: f64) {
        let from = self.shown.get_untracked();
        if !motion_on() || (from - to).abs() < 0.005 {
            *self.run.borrow_mut() = None;
            self.shown.set(to);
            return;
        }
        *self.run.borrow_mut() = Some((from, to, js_sys::Date::now(), delay));
        if self.looping.get() {
            return;
        }
        self.looping.set(true);
        let me = self.clone();
        let tick = Closure::<dyn FnMut(f64)>::new(move |_t: f64| {
            // The meter is gone: its value went with it.
            if me.shown.try_get_untracked().is_none() {
                me.looping.set(false);
                return;
            }
            let state = *me.run.borrow();
            let Some((from, to, started, delay)) = state else {
                me.looping.set(false);
                return;
            };
            let elapsed = js_sys::Date::now() - started - delay;
            if elapsed < 0.0 {
                me.request();
                return;
            }
            let p = (elapsed / SWEEP_MS).min(1.0);
            let _ = me.shown.try_set(from + (to - from) * ease_out(p));
            if p >= 1.0 {
                *me.run.borrow_mut() = None;
                me.looping.set(false);
            } else {
                me.request();
            }
        });
        *self.frame.borrow_mut() = Some(tick);
        self.request();
    }

    fn request(&self) {
        if let Some(f) = self.frame.borrow().as_ref() {
            let _ = window().request_animation_frame(f.as_ref().unchecked_ref());
        }
    }
}

/// How a meter is laid out: in a row's cell (number and "used" over the bar, the reset under it), or inline (a card's
/// or Details' label and number on one line over the bar).
#[derive(Clone, Copy, Default, PartialEq)]
pub enum MeterMode {
    #[default]
    Cell,
    Inline,
}

#[derive(Clone, Copy)]
enum RevealMotion {
    Scrolled,
    Settling,
    Done,
}

struct FocusReveal {
    anchor: web_sys::HtmlElement,
    motion: Rc<Cell<RevealMotion>>,
}

impl FocusReveal {
    fn new(anchor: web_sys::HtmlElement) -> Self {
        let motion = Rc::new(Cell::new(RevealMotion::Scrolled));
        // Focus can queue scroll events on multiple ancestors. Leave a rendering update
        // for those events and wait until a frame without scroll ends the reveal.
        Self::finish_when_still(motion.clone());
        Self { anchor, motion }
    }

    fn finish_when_still(motion: Rc<Cell<RevealMotion>>) {
        let _ = request_animation_frame(move || match motion.get() {
            RevealMotion::Scrolled => {
                motion.set(RevealMotion::Settling);
                Self::finish_when_still(motion);
            }
            RevealMotion::Settling => motion.set(RevealMotion::Done),
            RevealMotion::Done => {}
        });
    }
}

struct OpenMeterTip {
    card: web_sys::HtmlElement,
    reveal: Option<FocusReveal>,
}

/// Track the active native popover so page motion can reposition or dismiss it.
#[derive(Clone, Copy)]
struct MeterTips {
    open: StoredValue<Option<OpenMeterTip>, LocalStorage>,
    next_id: StoredValue<u32>,
}

impl MeterTips {
    fn dismiss(self) {
        if let Some(Some(tip)) = self.open.try_update_value(Option::take) {
            let _ = tip.card.hide_popover();
        }
    }

    fn on_input(self) {
        self.open.with_value(|tip| {
            if let Some(reveal) = tip.as_ref().and_then(|tip| tip.reveal.as_ref()) {
                reveal.motion.set(RevealMotion::Done);
            }
        });
    }

    fn on_scroll(self) {
        let reanchored = self.open.with_value(|open| {
            let Some(tip) = open else { return false };
            let Some(reveal) = &tip.reveal else {
                return false;
            };
            if matches!(reveal.motion.get(), RevealMotion::Done)
                || !reveal.anchor.matches(":focus-visible").unwrap_or(false)
                || !tip.card.matches(":popover-open").unwrap_or(false)
            {
                return false;
            }
            reveal.motion.set(RevealMotion::Scrolled);
            position_tip(&reveal.anchor, &tip.card);
            true
        });
        if !reanchored {
            self.dismiss();
        }
    }
}

pub(crate) fn provide_meter_tips() {
    let tips = MeterTips {
        open: StoredValue::new_local(None),
        next_id: StoredValue::new(0),
    };
    let win = window();
    for event in ["resize", super::device::LAYOUT_EVENT, crate::PAGE_EVENT] {
        crate::owned::listen(&win, event, move || tips.dismiss());
    }
    // A new gesture ends the focus reveal even if it arrives before the next paint.
    for event in ["wheel", "touchmove", "pointerdown", "keydown"] {
        crate::owned::listen(&win, event, move || tips.on_input());
    }
    // The dashboard content itself can scroll. Capture its event as well as document scroll.
    let scroll = Closure::<dyn Fn(web_sys::Event)>::new(move |ev: web_sys::Event| {
        let within_card = ev
            .target()
            .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
            .is_some_and(|target| target.matches(".um-card").unwrap_or(false));
        if !within_card {
            tips.on_scroll();
        }
    });
    let _ = win.add_event_listener_with_callback_and_bool(
        "scroll",
        scroll.as_ref().unchecked_ref(),
        true,
    );
    crate::owned::on_owner_cleanup(move || {
        let _ = win.remove_event_listener_with_callback_and_bool(
            "scroll",
            scroll.as_ref().unchecked_ref(),
            true,
        );
    });
    provide_context(tips);
}

/// Give the card the same horizontal bounds as Analytics tips and use whichever side has room.
fn position_tip(anchor: &web_sys::HtmlElement, card: &web_sys::HtmlElement) {
    let Some(root) = document().document_element() else {
        return;
    };
    let (vw, vh) = (
        f64::from(root.client_width()),
        f64::from(root.client_height()),
    );
    let (lo, hi) = page_bounds(vw);
    let top = page_safe("--safe-top") + 8.0;
    let bottom = vh - page_safe("--safe-bottom") - 8.0;
    let rect = anchor.get_bounding_client_rect();
    let below = rect.bottom().clamp(top, bottom.max(top));
    let above = rect.top().clamp(top, bottom.max(top));
    let width = (hi - lo - 8.0).clamp(1.0, 270.0);
    let x = tip_centre(rect.left() + rect.width() / 2.0, width, lo, hi) - width / 2.0;
    let base = format!("width:{width}px;left:{x}px;");
    let _ = card.set_attribute("style", &base);
    let height = f64::from(card.offset_height());
    let room_below = bottom - below;
    let room_above = above - top;
    let (edge, room) = if height <= room_below || room_below >= room_above {
        (format!("top:{below}px"), room_below)
    } else {
        (format!("bottom:{}px", vh - above), room_above)
    };
    let _ = card.set_attribute(
        "style",
        &format!("{base}{edge};max-height:{}px", room.max(1.0)),
    );
}

fn used_without_reading(v: &MeterView) -> &str {
    if !v.na_sub.is_empty() {
        return "Unavailable";
    }
    match v.na_text.as_str() {
        "" => "Unavailable",
        words => words,
    }
}

fn meter_text(full: &str, short: &str) -> impl IntoView + use<> {
    if full == short {
        full.to_owned().into_any()
    } else {
        view! {
            <span class="um-full">{full.to_owned()}</span>
            <span class="um-compact">{short.to_owned()}</span>
        }
        .into_any()
    }
}

/// One meter bound to a reading that may change; `owner` names whose reading it is in the hover card ("Claude ·
/// a@example.com").
#[component]
pub fn UsageMeter(
    #[prop(into)] view: Signal<MeterView>,
    #[prop(optional)] mode: MeterMode,
    #[prop(optional)] delay: u32,
    #[prop(optional, into)] owner: String,
) -> impl IntoView {
    let tips = expect_context::<MeterTips>();
    let n = tips.next_id.get_value();
    tips.next_id.set_value(n + 1);
    let id = format!("meter-tip-{n}");
    let description = id.clone();
    let anchor = NodeRef::<leptos::html::Div>::new();
    let tip = NodeRef::<leptos::html::Div>::new();
    let show = move |from_focus: bool| {
        if let (Some(anchor), Some(card)) = (anchor.get_untracked(), tip.get_untracked()) {
            // A pointer entering during the browser's reveal scroll can hit this same meter.
            if !from_focus && card.matches(":popover-open").unwrap_or(false) {
                return;
            }
            if card.show_popover().is_ok() {
                position_tip(&anchor, &card);
                tips.open.set_value(Some(OpenMeterTip {
                    card: card.into(),
                    reveal: from_focus.then(|| FocusReveal::new(anchor.into())),
                }));
            }
        }
    };
    let hide = move || {
        if let Some(card) = tip.get_untracked() {
            let _ = card.hide_popover();
        }
    };
    let keyboard_focus = move || {
        anchor
            .get_untracked()
            .is_some_and(|el| el.matches(":focus-visible").unwrap_or(false))
    };
    let touch = StoredValue::new(false);
    let target = Memo::new(move |_| {
        view.with(|v| {
            if v.has_value {
                v.value.unwrap_or(0.0).max(0.0)
            } else {
                0.0
            }
        })
    });
    let mover = Mover::new(0.0);
    let shown = mover.shown;
    {
        let mover = mover.clone();
        let first = Cell::new(true);
        Effect::new(move |_| {
            let to = target.get();
            let wait = if first.replace(false) {
                delay as f64
            } else {
                0.0
            };
            mover.go(to, wait);
        });
    }
    let settled = Memo::new(move |_| (shown.get() - target.get()).abs() < 0.005);
    let has = Memo::new(move |_| view.with(|v| v.has_value));
    let sev = Memo::new(move |_| {
        if has.get() {
            severity_of(shown.get())
        } else {
            "na"
        }
    });
    let number = move || {
        if settled.get() {
            view.with(|v| v.value_text.clone())
        } else {
            format!("{}", shown.get().round() as i64)
        }
    };
    let over = Memo::new(move |_| has.get() && target.get() > 100.0);
    let fill_style = move || format!("width:{:.2}%", shown.get().clamp(0.0, 100.0));
    let over_style = move || {
        if !over.get() {
            return "width:0px".to_string();
        }
        let target = target.get();
        let full = (6.0 + (target - 100.0) * 2.0).min(26.0);
        let p = ((shown.get() - 100.0) / (target - 100.0).max(0.01)).clamp(0.0, 1.0);
        format!("width:{:.1}px", full * p)
    };
    let bar = view! {
        <div class="um-bar" class:over=move || over.get()>
            <div class="um-track" class:na=move || !has.get()>
                <i class="um-tick" style="left:25%"></i><i class="um-tick" style="left:50%"></i><i class="um-tick" style="left:75%"></i>
                <div class="fill" style=fill_style></div>
            </div>
            <span class="um-ovr" style=over_style></span>
        </div>
    };
    let sub = move || {
        let v = view.get();
        let text = if v.has_value {
            v.reset.clone()
        } else {
            v.na_sub.clone()
        };
        (!text.is_empty() || !v.amount.is_empty()).then(|| {
            let short = match text.as_str() {
                "no reset reported" => "No reset",
                "New reading pending" => "Pending",
                text => text.strip_prefix("resets in ").unwrap_or(text),
            };
            let copy = meter_text(&text, short);
            view! {
                <div class="um-sub">
                    <span class:soon=v.reset_soon>{copy}</span>
                    {(!v.amount.is_empty()).then(|| view! { <span class="um-amt">{v.amount.clone()}</span> })}
                </div>
            }
        })
    };
    let card_content = move || {
        let v = view.get();
        let used = if v.has_value {
            let amount = if v.amount.is_empty() {
                String::new()
            } else {
                format!(" · {}", v.amount)
            };
            format!("{}%{amount}", v.value_text)
        } else {
            used_without_reading(&v).to_string()
        };
        let used_note = if v.has_value {
            (!v.over_text.is_empty()).then(|| format!("{}% over the limit", v.over_text))
        } else {
            Some("No reading, not zero".to_string())
        };
        let reset = if v.reset_exact.is_empty() {
            "No reset reported".to_string()
        } else {
            v.reset_exact.clone()
        };
        let reset_note =
            (!v.reset_exact.is_empty() && !v.reset.is_empty()).then(|| v.reset.clone());
        view! {
            <b>{if v.full_label.is_empty() { v.label.clone() } else { v.full_label.clone() }}</b>
            {(!owner.is_empty()).then(|| view! { <span class="um-card-sub">{owner.clone()}</span> })}
            <dl>
                <dt>"Used"</dt><dd>{used}{used_note.map(|n| view! { <small>{n}</small> })}</dd>
                {(!v.left.is_empty()).then(|| view! { <dt>"Left"</dt><dd>{v.left.clone()}</dd> })}
                <dt>"Reset"</dt><dd>{reset}{reset_note.map(|n| view! { <small>{n}</small> })}</dd>
                <dt>"Sampled"</dt><dd>{if v.sampled.is_empty() { "No current reading".to_string() } else { v.sampled.clone() }}</dd>
                <dt>"Source"</dt><dd>{if v.source.is_empty() { "Unknown".to_string() } else { v.source.clone() }}</dd>
            </dl>
        }
    };
    let caption = move || {
        view.with(|v| {
            (v.has_value && !v.caption.is_empty()).then(|| {
                view! { <span class="cap um-cap" class:example=v.caption == "example" title=v.caption_tip.clone()>{v.caption.clone()}</span> }
            })
        })
    };
    let top = move || {
        let v = view.get();
        match (mode, v.has_value) {
            (MeterMode::Cell, true) => view! {
                <div class="um-top">
                    <span class="um-num tnum">{number}<small>"%"</small></span>
                    <span class="um-used">"used"</span>
                    {caption}
                    {(!v.over_text.is_empty()).then(|| view! { <span class="um-overtext tnum">{format!("{}% over", v.over_text)}</span> })}
                </div>
            }
            .into_any(),
            (MeterMode::Cell, false) => {
                let full = match v.na_text.as_str() {
                    "" => "Unavailable",
                    text => text,
                };
                let short = match full {
                    "Not reported yet" => "Not reported",
                    text => text.strip_prefix("Reset at ").unwrap_or(text),
                };
                let copy = meter_text(full, short);
                view! { <div class="um-top"><span class="um-na">{copy}</span></div> }.into_any()
            }
            (MeterMode::Inline, has) => view! {
                <div class="um-top">
                    <span class="um-label">{v.label.clone()}</span>
                    {caption}
                    {if has {
                        view! { <span class="um-num tnum">{number}<small>"%"</small></span> }.into_any()
                    } else {
                        view! { <span class="um-na">{if v.na_text.is_empty() { "Unavailable".to_string() } else { v.na_text.clone() }}</span> }.into_any()
                    }}
                </div>
            }
            .into_any(),
        }
    };
    view! {
        <div class="um" class:inline=mode == MeterMode::Inline data-sev=move || sev.get()
            tabindex="0" aria-describedby=description node_ref=anchor
            on:pointerenter=move |ev| if ev.pointer_type() == "mouse" { show(false); }
            on:pointerleave=move |ev| if ev.pointer_type() == "mouse" && !keyboard_focus() { hide(); }
            on:focus=move |_| if keyboard_focus() { show(true); }
            on:focusout=move |ev| {
                let inside = ev.related_target().and_then(|target| target.dyn_into::<web_sys::Node>().ok())
                    .is_some_and(|target| anchor.get_untracked().is_some_and(|el| el.contains(Some(&target))));
                if !inside { hide(); }
            }
            on:pointerdown=move |ev| touch.set_value(ev.pointer_type() != "mouse")
            on:pointercancel=move |_| touch.set_value(false)
            on:click=move |ev| {
                if touch.get_value() {
                    touch.set_value(false);
                    ev.stop_propagation();
                    show(false);
                }
            }>
            {top}
            {bar}
            {sub}
            <div class="um-card" role="tooltip" id=id node_ref=tip popover="auto" tabindex="-1"
                on:click=|ev| ev.stop_propagation()>
                {card_content}
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ease_out_never_overshoots_and_lands() {
        let mut last = 0.0;
        for i in 0..=1000 {
            let y = ease_out(i as f64 / 1000.0);
            assert!(y >= last - 1e-9, "the curve only rises");
            assert!(y <= 1.0 + 1e-9, "never past its target");
            last = y;
        }
        assert!((ease_out(1.0) - 1.0).abs() < 1e-6);
        assert!(ease_out(0.0).abs() < 1e-6);
        // ease-out: well past half way at half time
        assert!(ease_out(0.5) > 0.8);
    }

    #[test]
    fn severity_follows_the_slint_ramp() {
        assert_eq!(severity_of(79.9), "calm");
        assert_eq!(severity_of(80.0), "warn");
        assert_eq!(severity_of(95.0), "crit");
        assert_eq!(severity_of(100.0), "crit");
        assert_eq!(severity_of(100.5), "over");
    }

    #[test]
    fn the_hover_card_says_what_the_cell_says_without_a_reading() {
        let meter = |na_text: &str, na_sub: &str| MeterView {
            na_text: na_text.into(),
            na_sub: na_sub.into(),
            ..MeterView::default()
        };
        for words in [
            "Not reported",
            "Not reported yet",
            "Not on plan",
            "Unavailable",
        ] {
            assert_eq!(used_without_reading(&meter(words, "")), words);
        }
        assert_eq!(used_without_reading(&meter("", "")), "Unavailable");
        assert_eq!(
            used_without_reading(&meter("Reset at 3:16 PM", "New reading pending")),
            "Unavailable"
        );
    }

    #[test]
    fn a_missing_reading_stays_missing() {
        let v: MeterView = serde_json::from_str(
            r#"{"key":"a|five_hour","hasValue":false,"value":null,"naText":"Not reported yet","reset":null}"#,
        )
        .unwrap();
        assert!(!v.has_value);
        assert_eq!(v.value, None);
        assert_eq!(v.na_text, "Not reported yet");
        assert_eq!(v.reset, "");
    }
}
