//! Pieces the chart pages share (Analytics first): swatches and legend entries, the small switch, a box that reports
//! its size, the shape morph, the hover tip and the anchored popover. Drawing only: every value and label comes from
//! the page's view.

use super::OverlayPortal;
use super::icons::Icon;
use leptos::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::Closure;

// ---------------------------------------------------------------- colours

/// The CSS colour of a chart key: token types, cost and the provider hues (`--h-*`), never on marks.
pub fn key_color(key: &str) -> String {
    match key {
        "in" => "var(--chart-input)".into(),
        "out" => "var(--chart-output)".into(),
        "cw" => "var(--chart-cache-write)".into(),
        "cr" => "var(--chart-cache-read)".into(),
        "tok" => "var(--chart-tokens)".into(),
        "cost" => "var(--chart-cost)".into(),
        other => provider_hue(other),
    }
}

/// A provider's chart hue, or the quiet ink for one without a hue (Slint `Theme.provider-hue`).
pub fn provider_hue(provider: &str) -> String {
    match provider {
        "claude" | "codex" | "antigravity" | "cursor" | "muse" | "kimi-code" | "qwen" | "zai"
        | "opencode-go" | "mistral" => format!("var(--h-{provider})"),
        _ => "var(--ink-3)".into(),
    }
}

/// A focus-chart series: the provider hue, then lighter steps; Codex has its own second and third tones.
pub fn series_color(provider: &str, shade: i32) -> String {
    if shade <= 0 {
        return provider_hue(provider);
    }
    if provider == "codex" {
        return if shade == 1 {
            "var(--h-codex-2)".into()
        } else {
            "var(--h-codex-3)".into()
        };
    }
    let part = if shade == 1 { 62 } else { 38 };
    format!(
        "color-mix(in srgb, {} {part}%, var(--paper))",
        provider_hue(provider)
    )
}

/// A model's colour in its provider's family (the donut): `mix` of the hue into paper; "other" models are quiet.
pub fn model_color(provider: &str, mix: f64, other: bool) -> String {
    if other {
        return "var(--ink-4)".into();
    }
    let hue = if provider.is_empty() {
        "var(--h-model)".to_string()
    } else {
        provider_hue(provider)
    };
    if mix >= 0.999 {
        hue
    } else {
        let part = (mix.clamp(0.0, 1.0) * 100.0).round();
        format!("color-mix(in srgb, {hue} {part}%, var(--paper))")
    }
}

/// The theme colour a focus-chart key names (`AxColor.key`).
pub fn theme_key(key: &str, provider: &str, shade: i32) -> String {
    match key {
        "grid" => "var(--grid)".into(),
        "grid-strong" => "var(--grid-strong)".into(),
        "rule-strong" => "var(--rule-strong)".into(),
        "warn" => "var(--warn)".into(),
        "crit" => "var(--crit)".into(),
        "accent" => "var(--accent)".into(),
        "ink" => "var(--ink)".into(),
        "ink-2" => "var(--ink-2)".into(),
        "ink-3" => "var(--ink-3)".into(),
        "paper" => "var(--paper)".into(),
        "paper-2" => "var(--paper-2)".into(),
        "crit-text" => "var(--crit-text)".into(),
        "accent-text" => "var(--accent-text)".into(),
        "series" => series_color(provider, shade),
        "series-ink" => format!(
            "color-mix(in srgb, {} 62%, var(--ink))",
            series_color(provider, shade)
        ),
        _ => "var(--ink-3)".into(),
    }
}

/// The severity line colour of a sparkline run (0 calm, 1 warn, 2 crit, 3 over).
pub fn sev_color(sev: i32) -> &'static str {
    match sev {
        3 => "var(--over)",
        2 => "var(--crit)",
        1 => "var(--warn)",
        _ => "var(--calm)",
    }
}

// ---------------------------------------------------------------- swatches and legends

/// A legend swatch: a box, a short line (cost), or two halves (cache write and read).
#[component]
pub fn Swatch(
    #[prop(into)] color: String,
    #[prop(optional)] shape: &'static str,
    #[prop(optional, into)] color2: Option<String>,
) -> impl IntoView {
    match shape {
        "line" => view! { <span class="sw sw-line" style=format!("background:{color}")></span> }
            .into_any(),
        "half" => {
            let second = color2.unwrap_or_else(|| color.clone());
            view! {
                <span class="sw sw-half"><i style=format!("background:{color}")></i><i style=format!("background:{second}")></i></span>
            }
            .into_any()
        }
        _ => view! { <span class="sw" style=format!("background:{color}")></span> }.into_any(),
    }
}

/// A legend entry: swatch, label and an optional quiet note ("left axis").
#[component]
pub fn LegendEntry(
    #[prop(into)] color: String,
    #[prop(into)] label: String,
    #[prop(optional)] shape: &'static str,
    #[prop(optional, into)] note: String,
) -> impl IntoView {
    view! {
        <span class="lgd">
            <Swatch color=color shape=shape/>
            <span class="lgd-l">{label}</span>
            {(!note.is_empty()).then(|| view! { <span class="lgd-n">{note}</span> })}
        </span>
    }
}

/// A small labelled switch (Slint `AxSwitch`): it shows the saved value and asks for the other one.
#[component]
pub fn Switch(
    #[prop(into)] on: Signal<bool>,
    #[prop(into)] label: String,
    #[prop(optional, into)] tip: String,
    on_toggle: Callback<bool>,
) -> impl IntoView {
    view! {
        <button class="switch" role="switch" aria-checked=move || on.get().to_string() data-tip=(!tip.is_empty()).then_some(tip)
            on:click=move |_| on_toggle.run(!on.get_untracked())>
            <span class="sw-track" class:on=move || on.get()><span class="sw-knob"></span></span>
            <span>{label}</span>
        </button>
    }
}

// ---------------------------------------------------------------- sizes

/// Calls `report(width, height)` with the element's content-box size now and whenever it changes. The observer goes
/// with the current owner.
pub fn observe_size(el: &web_sys::Element, report: impl Fn(f64, f64) + 'static) {
    let callback = Closure::<dyn Fn(js_sys::Array)>::new(move |entries: js_sys::Array| {
        if let Some(entry) = entries
            .get(0)
            .dyn_ref::<web_sys::ResizeObserverEntry>()
            .cloned()
        {
            let rect = entry.content_rect();
            report(rect.width(), rect.height());
        }
    });
    let Ok(observer) = web_sys::ResizeObserver::new(callback.as_ref().unchecked_ref()) else {
        return;
    };
    observer.observe(el);
    // The observer and its callback live until the owner is cleaned up.
    let kept = StoredValue::new_local(Some((observer, callback)));
    on_cleanup(move || {
        if let Some(Some((observer, _callback))) = kept.try_update_value(|v| v.take()) {
            observer.disconnect();
        }
    });
}

// ---------------------------------------------------------------- the shape morph

/// Splits a path into its numbers and the text between them. Two paths morph only when the text between numbers
/// is the same (the same commands in the same order).
fn tokens(path: &str) -> (Vec<&str>, Vec<f64>) {
    let mut glue = Vec::new();
    let mut nums = Vec::new();
    let bytes = path.as_bytes();
    let (mut i, mut start) = (0, 0);
    while i < bytes.len() {
        let c = bytes[i];
        let begins = c.is_ascii_digit()
            || c == b'.'
            || (c == b'-'
                && i + 1 < bytes.len()
                && (bytes[i + 1].is_ascii_digit() || bytes[i + 1] == b'.'));
        if begins {
            glue.push(&path[start..i]);
            let from = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_digit() || bytes[i] == b'.' || bytes[i] == b'e')
            {
                i += 1;
            }
            nums.push(path[from..i].parse().unwrap_or(0.0));
            start = i;
        } else {
            i += 1;
        }
    }
    glue.push(&path[start..]);
    (glue, nums)
}

/// A morph between two paths of the same structure, or None (draw the new one at once).
pub struct PathMorph {
    glue: Vec<String>,
    from: Vec<f64>,
    to: Vec<f64>,
}

impl PathMorph {
    pub fn new(from: &str, to: &str) -> Option<PathMorph> {
        let (g0, n0) = tokens(from);
        let (g1, n1) = tokens(to);
        if g0 != g1 || n0.len() != n1.len() || n0.is_empty() {
            return None;
        }
        Some(PathMorph {
            glue: g1.into_iter().map(String::from).collect(),
            from: n0,
            to: n1,
        })
    }

    /// The path at `k` (0 = from, 1 = to), one decimal like bridge.js writes them.
    pub fn at(&self, k: f64) -> String {
        let mut out = String::with_capacity(
            self.glue.iter().map(|g| g.len()).sum::<usize>() + self.to.len() * 6,
        );
        for (i, glue) in self.glue.iter().enumerate() {
            out.push_str(glue);
            if i < self.to.len() {
                let v = self.from[i] + (self.to[i] - self.from[i]) * k;
                let r = (v * 10.0).round() / 10.0;
                if r == r.trunc() {
                    out.push_str(&format!("{}", r as i64));
                } else {
                    out.push_str(&format!("{r:.1}"));
                }
            }
        }
        out
    }
}

/// bridge.js's easeInOut (cubic), so the glide matches the Slint page's.
pub fn ease_in_out(t: f64) -> f64 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// Whether the person asked for less motion (or the page is under test without motion).
pub fn motion_reduced() -> bool {
    window()
        .match_media("(prefers-reduced-motion: reduce)")
        .ok()
        .flatten()
        .is_some_and(|m| m.matches())
}

/// Runs `frame(k)` on animation frames for `ms`, with k eased 0..1, until done or `alive()` turns false. Uses the
/// window's own frames (not an owner's), so a redraw of the surrounding view never cancels it half way.
pub fn animate(ms: f64, alive: impl Fn() -> bool + 'static, frame: impl Fn(f64) + 'static) {
    let start = Rc::new(RefCell::new(None::<f64>));
    type FrameStep = Rc<RefCell<Option<Closure<dyn FnMut(f64)>>>>;
    let step: FrameStep = Rc::new(RefCell::new(None));
    let again = step.clone();
    *step.borrow_mut() = Some(Closure::<dyn FnMut(f64)>::new(move |now: f64| {
        if !alive() {
            again.borrow_mut().take();
            return;
        }
        let t0 = *start.borrow_mut().get_or_insert(now);
        let t = ((now - t0) / ms).clamp(0.0, 1.0);
        frame(ease_in_out(t));
        if t < 1.0 {
            if let Some(cb) = again.borrow().as_ref() {
                let _ = window().request_animation_frame(cb.as_ref().unchecked_ref());
            }
        } else {
            again.borrow_mut().take();
        }
    }));
    if let Some(cb) = step.borrow().as_ref() {
        let _ = window().request_animation_frame(cb.as_ref().unchecked_ref());
    }
}

// ---------------------------------------------------------------- touch on charts

/// A touch on a chart: a tap pins a reading, a sideways drag scrubs across it, and a vertical drag stays the page's
/// scroll (the chart sets `touch-action: pan-y`, so the browser cancels the touch once it scrolls).
#[derive(Clone, Copy)]
pub struct TouchScrub {
    start: StoredValue<Option<(f64, f64)>>,
    scrubbing: StoredValue<bool>,
}

impl Default for TouchScrub {
    fn default() -> Self {
        TouchScrub {
            start: StoredValue::new(None),
            scrubbing: StoredValue::new(false),
        }
    }
}

/// What a touch that ended did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TouchEnd {
    Tap,
    Scrub,
}

impl TouchScrub {
    pub fn down(&self, e: &web_sys::PointerEvent) {
        if e.pointer_type() != "mouse" {
            self.start
                .set_value(Some((e.client_x() as f64, e.client_y() as f64)));
            self.scrubbing.set_value(false);
        }
    }

    /// True while a touch drags sideways (each move then reads the chart under it).
    pub fn moved(&self, e: &web_sys::PointerEvent) -> bool {
        if e.pointer_type() == "mouse" {
            return false;
        }
        let Some(from) = self.start.get_value() else {
            return false;
        };
        if self.scrubbing.get_value() {
            return true;
        }
        let sideways = sideways(from, (e.client_x() as f64, e.client_y() as f64));
        if sideways {
            self.scrubbing.set_value(true);
        }
        sideways
    }

    /// A touch ended: a tap, the end of a scrub, or None (a mouse, or a touch the page took to scroll).
    pub fn up(&self, e: &web_sys::PointerEvent) -> Option<TouchEnd> {
        if e.pointer_type() == "mouse" {
            return None;
        }
        let from = self.start.get_value();
        let scrubbed = self.scrubbing.get_value();
        self.cancel();
        let from = from?;
        if scrubbed {
            return Some(TouchEnd::Scrub);
        }
        let (dx, dy) = (e.client_x() as f64 - from.0, e.client_y() as f64 - from.1);
        (dx.hypot(dy) < 10.0).then_some(TouchEnd::Tap)
    }

    pub fn cancel(&self) {
        self.start.set_value(None);
        self.scrubbing.set_value(false);
    }
}

/// A drag that moved more than 8 px and more sideways than up or down.
fn sideways(from: (f64, f64), to: (f64, f64)) -> bool {
    let (dx, dy) = ((to.0 - from.0).abs(), (to.1 - from.1).abs());
    dx > 8.0 && dx > dy * 1.2
}

// ---------------------------------------------------------------- tips

/// The horizontal content bounds for an anchored panel: the window minus the rail (review J1).
/// `rail_w` is the strip width on the rail's side; off the rail the window bounds hold.
pub(crate) fn content_bounds(vw: f64, chrome: &str, side: &str, rail_w: f64) -> (f64, f64) {
    let (mut lo, mut hi) = (8.0, vw - 8.0);
    if chrome == "rail" {
        if side == "left" {
            lo = rail_w;
        } else {
            hi = vw - rail_w;
        }
    }
    // A window narrower than the rail still yields a span inside the window.
    if hi <= lo {
        return (8.0, (vw - 8.0).max(8.0));
    }
    (lo, hi)
}

/// The left edge for an anchored panel of width `w`, kept between the content bounds.
pub(crate) fn pop_left(anchor_left: f64, anchor_right: f64, w: f64, lo: f64, hi: f64) -> f64 {
    (anchor_right - w)
        .max(lo)
        .min(anchor_left.max(lo))
        .min(hi - w)
}

/// The hover tip's centre x with its whole card (width `w`) between the content bounds: clamping the centre alone
/// would let half a wide tip draw under the rail at the content edge (review N5). A card wider than the content
/// centres itself in the content.
pub(crate) fn tip_centre(centre: f64, w: f64, lo: f64, hi: f64) -> f64 {
    const PAD: f64 = 4.0;
    if hi - lo <= w + 2.0 * PAD {
        return (lo + hi) / 2.0;
    }
    centre.clamp(lo + PAD + w / 2.0, hi - PAD - w / 2.0)
}

/// The tip card's left and right edges after clamping. CSS centres the card on `left` with `translateX(-50%)`.
pub(crate) fn tip_rendered_box(centre: f64, w: f64, lo: f64, hi: f64) -> (f64, f64) {
    let x = tip_centre(centre, w, lo, hi);
    (x - w / 2.0, x + w / 2.0)
}

/// What TipLayer measures once the card shows its words: the card's rendered width and height, the content's
/// horizontal bounds and the vertical band a tip may use (below the sticky header, above the tab bar or bottom inset).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TipMeasure {
    pub w: f64,
    pub h: f64,
    pub bounds: (f64, f64),
    pub band: (f64, f64),
}

/// The tip's vertical place from its element's top and bottom edges, the card's height `h` and the band
/// (`top`, `bottom`) it may use. Above the element when the whole card fits there, else below when it fits there;
/// a card that fits on neither side keeps its top edge inside the band (never under the header or status bar).
/// Returns (y, below): with `below` false, `y` is the card's bottom edge; with `below` true, its top edge.
pub(crate) fn tip_vertical(
    anchor_top: f64,
    anchor_bottom: f64,
    h: f64,
    band: (f64, f64),
) -> (f64, bool) {
    const GAP: f64 = 8.0;
    let (top, bottom) = band;
    // An element partly under the header or the tab bar still gets its card inside the band.
    let above_edge = (anchor_top - GAP).min(bottom);
    let below_edge = (anchor_bottom + GAP).max(top);
    let room_above = above_edge - top;
    let room_below = bottom - below_edge;
    if h <= room_above {
        return (above_edge, false);
    }
    if h <= room_below {
        return (below_edge, true);
    }
    let wanted = if room_below >= room_above {
        below_edge
    } else {
        above_edge - h
    };
    (wanted.min(bottom - h).max(top), true)
}

/// TipLayer's clamped place once the card's size, the content bounds and the vertical band are known.
/// `at` is the tipped element's (centre x, top, bottom).
fn tip_layer_clamped_pos(at: (f64, f64, f64), m: TipMeasure) -> (f64, f64, bool) {
    let (centre_x, anchor_top, anchor_bottom) = at;
    let (lo, hi) = m.bounds;
    let (left, right) = tip_rendered_box(centre_x, m.w, lo, hi);
    let (y, below) = tip_vertical(anchor_top, anchor_bottom, m.h, m.band);
    ((left + right) / 2.0, y, below)
}

/// TipLayer's Effect body: an empty card reads nothing from the page (no layout or style read) and places
/// nothing; with words in it, it measures once (the card's rendered size, the content bounds and the vertical band)
/// and places the clamped card. `at` is tracked first, as before, so a moved tip re-runs it.
pub(crate) fn place_tip_if_worded(
    at: RwSignal<(f64, f64, f64)>,
    text: RwSignal<String>,
    pos: RwSignal<(f64, f64, bool)>,
    measure: impl FnOnce() -> TipMeasure,
) {
    at.track();
    if text.with(|t| t.is_empty()) {
        return;
    }
    let m = measure();
    place_tip_after_layout(at, text, m, pos);
}

/// TipLayer's Effect body: with the card's words in it and its measure known, place the clamped card.
/// The test drives the same body through `at`, `text` and `pos`.
pub(crate) fn place_tip_after_layout(
    at: RwSignal<(f64, f64, f64)>,
    text: RwSignal<String>,
    m: TipMeasure,
    pos: RwSignal<(f64, f64, bool)>,
) {
    let anchor = at.get();
    if text.with(|t| t.is_empty()) {
        return;
    }
    pos.set(tip_layer_clamped_pos(anchor, m));
}

/// The anchored panel's max heights (below, above), each cleared of the bottom inset (review N3).
pub(crate) fn pop_max_heights(vh: f64, top: f64, anchor_top: f64, safe_bottom: f64) -> (f64, f64) {
    (
        (vh - top - 8.0 - safe_bottom).max(160.0),
        (anchor_top - 16.0 - safe_bottom).max(160.0),
    )
}

/// Reads the bottom safe inset from the page (`--safe-bottom`).
pub(super) fn page_safe(name: &str) -> f64 {
    document()
        .document_element()
        .and_then(|r| window().get_computed_style(&r).ok().flatten())
        .and_then(|st| st.get_property_value(name).ok())
        .map(|v| v.trim_end_matches("px").parse::<f64>().unwrap_or(0.0))
        .unwrap_or(0.0)
}

fn page_safe_bottom() -> f64 {
    page_safe("--safe-bottom")
}

/// The vertical band a floating tip may use: below whichever sticky header is drawn at the top (the phone's top bar,
/// the Duo band head, the desk chrome) or the top inset, and above the phone's tab bar or the bottom inset.
pub(super) fn page_band(vh: f64) -> (f64, f64) {
    const PAD: f64 = 4.0;
    let doc = document();
    let mut top = page_safe("--safe-top");
    let mut bottom = vh - page_safe_bottom();
    for sel in [".topbar", ".band-head", ".chrome"] {
        if let Ok(Some(el)) = doc.query_selector(sel) {
            let r = el.get_bounding_client_rect();
            if r.height() > 0.0 && r.top() <= 1.0 {
                top = top.max(r.bottom());
            }
        }
    }
    if let Ok(Some(el)) = doc.query_selector(".tabbar") {
        let r = el.get_bounding_client_rect();
        if r.height() > 0.0 && r.top() < vh {
            bottom = bottom.min(r.top());
        }
    }
    if bottom - top <= 2.0 * PAD {
        return (0.0, vh);
    }
    (top + PAD, bottom - PAD)
}

/// Reads the content bounds from the page's chrome (`data-chrome`, `data-rail-side`, `--rail-w`).
pub(super) fn page_bounds(vw: f64) -> (f64, f64) {
    let root = document().document_element();
    let chrome = root
        .as_ref()
        .and_then(|r| r.get_attribute("data-chrome"))
        .unwrap_or_default();
    let side = root
        .as_ref()
        .and_then(|r| r.get_attribute("data-rail-side"))
        .unwrap_or_default();
    let rail_w = root
        .as_ref()
        .and_then(|r| window().get_computed_style(r).ok().flatten())
        .and_then(|st| st.get_property_value("--rail-w").ok())
        .map(|v| v.trim_end_matches("px").parse::<f64>().unwrap_or(0.0))
        .unwrap_or(0.0);
    let (lo, hi) = content_bounds(vw, &chrome, &side, rail_w);
    within_safe(
        lo,
        hi,
        vw,
        page_safe("--safe-left"),
        page_safe("--safe-right"),
    )
}

/// Content bounds kept out of the left and right safe insets (a phone on its side has its notch there).
pub(crate) fn within_safe(
    lo: f64,
    hi: f64,
    vw: f64,
    safe_left: f64,
    safe_right: f64,
) -> (f64, f64) {
    let (l, h) = (lo.max(safe_left), hi.min(vw - safe_right));
    if h <= l { (lo, hi) } else { (l, h) }
}

/// The hover tip: one floating card for every element with `data-tip` inside `children`. A mouse shows it on hover;
/// a touch shows it on a tap that does nothing else (a plain value), until the next tap.
#[component]
pub fn TipLayer(children: Children) -> impl IntoView {
    let text = RwSignal::new(String::new());
    let pos = RwSignal::new((0.0f64, 0.0f64, false));
    // The tipped element's centre x, top and bottom, before the card's own size is applied.
    let at = RwSignal::new((0.0f64, 0.0f64, 0.0f64));
    let card = NodeRef::<leptos::html::Div>::new();
    let scope = NodeRef::<leptos::html::Div>::new();
    // The element whose explanation is open: a live update to it refreshes or dismisses the card (Sol max 6 L1).
    let source = StoredValue::new_local(None::<web_sys::Element>);
    let find = |target: Option<web_sys::EventTarget>| -> Option<(String, web_sys::Element, bool)> {
        let el = target?.dyn_into::<web_sys::Element>().ok()?;
        let tipped = el.closest("[data-tip]").ok().flatten()?;
        let tip = tipped.get_attribute("data-tip").unwrap_or_default();
        if tip.is_empty() {
            return None;
        }
        let acts = el.closest("button, a, [data-act]").ok().flatten().is_some();
        Some((tip, tipped, acts))
    };
    let place = move |tip: String, tipped: web_sys::Element| {
        let rect = tipped.get_bounding_client_rect();
        source.set_value(Some(tipped));
        at.set((rect.left() + rect.width() / 2.0, rect.top(), rect.bottom()));
        text.set(tip);
    };
    let pending_frame = StoredValue::new_local(None::<(i32, Closure<dyn FnMut()>)>);
    let cancel_frame = move || {
        if let Some(Some((id, _cb))) = pending_frame.try_update_value(|slot| slot.take()) {
            let _ = window().cancel_animation_frame(id);
        }
    };
    // The card is placed once it has rendered its words: its measured width keeps the whole box between the content
    // bounds, so a wide tip at the content edge never draws under the rail, and its measured height picks above or
    // below inside the band between the header and the tab bar, so a tall tip never runs under the status bar. Measure on the animation frame after the
    // view's RenderEffects clear `hidden` and write the new words (before paint), so `offset_width()` never reads 0
    // or a previous tip's width.
    Effect::new(move |_| {
        at.track();
        cancel_frame();
        if text.with(|t| t.is_empty()) {
            return;
        }
        let cb = Closure::once(move || {
            if text.try_with_untracked(|t| t.is_empty()).unwrap_or(true) {
                return;
            }
            place_tip_if_worded(at, text, pos, || {
                let vw = window()
                    .inner_width()
                    .ok()
                    .and_then(|v| v.as_f64())
                    .unwrap_or(1024.0);
                let vh = window()
                    .inner_height()
                    .ok()
                    .and_then(|v| v.as_f64())
                    .unwrap_or(768.0);
                let (w, h) = card
                    .get_untracked()
                    .map(|c| (c.offset_width() as f64, c.offset_height() as f64))
                    .unwrap_or((0.0, 0.0));
                TipMeasure {
                    w,
                    h,
                    bounds: page_bounds(vw),
                    band: page_band(vh),
                }
            });
        });
        if let Ok(id) = window().request_animation_frame(cb.as_ref().unchecked_ref()) {
            let _ = pending_frame.try_set_value(Some((id, cb)));
        }
    });
    let over = move |e: web_sys::PointerEvent| {
        if e.pointer_type() != "mouse" {
            return;
        }
        match find(e.target()) {
            Some((tip, tipped, _)) => place(tip, tipped),
            None => text.set(String::new()),
        }
    };
    let up = move |e: web_sys::PointerEvent| {
        if e.pointer_type() == "mouse" {
            return;
        }
        match find(e.target()) {
            Some((tip, tipped, false)) if text.get_untracked() != tip => place(tip, tipped),
            _ => text.set(String::new()),
        }
    };
    // A touch pointer leaves as the finger lifts; its just-opened explanation must stay until the next tap.
    let leave = move |e: web_sys::PointerEvent| {
        if e.pointer_type() == "mouse" {
            text.set(String::new());
        }
    };
    // A live update rewrites the open explanation's element (its exact count) or replaces it: show the current words,
    // or close the card when its element is gone, instead of the count read when it was tapped.
    let refresh = Closure::<dyn Fn(js_sys::Array, web_sys::MutationObserver)>::new(move |_, _| {
        if text.with_untracked(|t| t.is_empty()) {
            return;
        }
        let current = source.with_value(|s| {
            s.as_ref()
                .filter(|el| el.is_connected())
                .map(|el| (el.clone(), el.get_attribute("data-tip").unwrap_or_default()))
        });
        match current {
            Some((el, tip)) if !tip.is_empty() => {
                if text.with_untracked(|t| *t != tip) {
                    place(tip, el);
                }
            }
            _ => {
                source.set_value(None);
                text.set(String::new());
            }
        }
    });
    let observer = StoredValue::new_local(
        web_sys::MutationObserver::new(refresh.as_ref().unchecked_ref()).ok(),
    );
    let refresh = StoredValue::new_local(Some(refresh));
    Effect::new(move |_| {
        let Some(root) = scope.get() else {
            return;
        };
        observer.with_value(|o| {
            if let Some(o) = o {
                let options = web_sys::MutationObserverInit::new();
                options.set_child_list(true);
                options.set_subtree(true);
                options.set_attributes(true);
                options.set_attribute_filter(&js_sys::Array::of1(&"data-tip".into()));
                let _ = o.observe_with_options(root.as_ref(), &options);
            }
        });
    });
    let hide = window_event_listener(leptos::ev::scroll, move |_| text.set(String::new()));
    let layout = Closure::<dyn Fn()>::new(move || text.set(String::new()));
    let _ = window().add_event_listener_with_callback(
        super::device::LAYOUT_EVENT,
        layout.as_ref().unchecked_ref(),
    );
    let layout = StoredValue::new_local(Some(layout));
    on_cleanup(move || {
        cancel_frame();
        hide.remove();
        if let Some(Some(o)) = observer.try_update_value(|o| o.take()) {
            o.disconnect();
        }
        let _ = refresh.try_update_value(|r| r.take());
        if let Some(Some(layout)) = layout.try_update_value(|v| v.take()) {
            let _ = window().remove_event_listener_with_callback(
                super::device::LAYOUT_EVENT,
                layout.as_ref().unchecked_ref(),
            );
        }
    });
    view! {
        <div class="tip-scope" node_ref=scope on:pointerover=over on:pointerup=up on:pointerleave=leave>
            {children()}
            <div class="tip-card" class:below=move || pos.get().2 hidden=move || text.with(|t| t.is_empty())
                node_ref=card style=move || { let (x, y, _) = pos.get(); format!("left:{x:.0}px;top:{y:.0}px") }>{move || text.get()}</div>
        </div>
    }
}

// ---------------------------------------------------------------- popovers

/// What a popover hangs from: its own button, or the element last tapped (a chart row, a donut arc).
#[derive(Clone, Copy)]
pub enum Anchor {
    Button(NodeRef<leptos::html::Button>),
    Element(StoredValue<Option<web_sys::Element>, LocalStorage>),
}

impl Anchor {
    /// An anchor set by the tap that opens the popover.
    pub fn tapped() -> Anchor {
        Anchor::Element(StoredValue::new_local(None))
    }

    /// Hangs the popover from `el` (for `Anchor::tapped`).
    pub fn set(&self, el: web_sys::Element) {
        if let Anchor::Element(slot) = self {
            slot.set_value(Some(el));
        }
    }

    fn element(&self) -> Option<web_sys::Element> {
        match self {
            Anchor::Button(r) => r.get_untracked().map(Into::into),
            Anchor::Element(slot) => slot.try_with_value(|e| e.clone()).flatten(),
        }
    }
}

/// A panel opened from a button or a tapped element: under it on wider screens (kept inside the window), a sheet
/// from the bottom on phones. Closes on Escape, a tap outside, or (anchored) a scroll of the page.
#[component]
pub fn Popover(
    open: RwSignal<bool>,
    #[prop(into)] anchor: Anchor,
    #[prop(optional)] width: Option<u32>,
    #[prop(optional, into)] label: String,
    children: ChildrenFn,
) -> impl IntoView {
    let children = StoredValue::new(children);
    let label = StoredValue::new(label);
    let width = width.unwrap_or(320) as f64;
    let style = RwSignal::new(String::new());
    let phone = RwSignal::new(false);
    let panel = NodeRef::<leptos::html::Div>::new();
    let viewport = || {
        window()
            .inner_width()
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or(1024.0)
    };
    // Under the anchor when it fits, else above it, never past the window; a sheet (no style) on phones. False once
    // the anchor has left the window.
    let place = move || {
        let vw = viewport();
        phone.set(vw < 600.0);
        let Some(el) = anchor.element().filter(|_| vw >= 600.0) else {
            style.set(String::new());
            return true;
        };
        let rect = el.get_bounding_client_rect();
        let vh = window()
            .inner_height()
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or(800.0);
        if rect.bottom() < 0.0 || rect.top() > vh {
            return false;
        }
        let (lo, hi) = page_bounds(vw);
        let w = width.min((hi - lo).max(0.0));
        let left = pop_left(rect.left(), rect.right(), w, lo, hi);
        let top = rect.bottom() + 8.0;
        let (below_max, above_max) = pop_max_heights(vh, top, rect.top(), page_safe_bottom());
        let at = if top + 240.0 <= vh || rect.top() < vh / 2.0 {
            format!("top:{top:.0}px;max-height:{below_max:.0}px")
        } else {
            format!(
                "bottom:{:.0}px;max-height:{above_max:.0}px",
                vh - rect.top() + 8.0
            )
        };
        style.set(format!(
            "position:fixed;left:{left:.0}px;width:{w:.0}px;{at}"
        ));
        true
    };
    Effect::new(move |_| {
        if open.get() {
            place();
        }
    });
    let close = Callback::new(move |_| open.set(false));
    let outside = window_event_listener(leptos::ev::pointerdown, move |e| {
        if !open.get_untracked() {
            return;
        }
        let Some(target) = e.target().and_then(|t| t.dyn_into::<web_sys::Node>().ok()) else {
            return;
        };
        let inside = panel
            .get_untracked()
            .is_some_and(|p| p.contains(Some(&target)))
            || anchor.element().is_some_and(|a| a.contains(Some(&target)));
        if !inside {
            open.set(false);
        }
    });
    // An anchored panel follows its anchor while the page scrolls (a click that first scrolled its row into view
    // lands its scroll event after the panel opened), and closes once the anchor has left the window.
    let scrolled = window_event_listener(leptos::ev::scroll, move |_| {
        if open.get_untracked() && !place() {
            open.set(false);
        }
    });
    // Device geometry is published after its guarded inset/chrome update, including late edge-only changes.
    let layout = Closure::<dyn Fn()>::new(move || {
        if open.get_untracked() && !place() {
            open.set(false);
        }
    });
    let _ = window().add_event_listener_with_callback(
        super::device::LAYOUT_EVENT,
        layout.as_ref().unchecked_ref(),
    );
    let layout = StoredValue::new_local(Some(layout));
    on_cleanup(move || {
        outside.remove();
        scrolled.remove();
        if let Some(Some(layout)) = layout.try_update_value(|v| v.take()) {
            let _ = window().remove_event_listener_with_callback(
                super::device::LAYOUT_EVENT,
                layout.as_ref().unchecked_ref(),
            );
        }
    });
    view! {
        <Show when=move || open.get()>
            <OverlayPortal on_close=close lock_scroll=Signal::derive(move || phone.get()) trap_focus=Signal::derive(move || phone.get())>
            <TipLayer>
            <div class="pop-scrim" on:click=move |_| open.set(false)></div>
            <div class="pop" node_ref=panel role="dialog" aria-modal=move || phone.get().to_string() aria-label=label.get_value() style=move || style.get()>
                <div class="pop-grab" aria-hidden="true"></div>
                {children.with_value(|f| f())}
            </div>
            </TipLayer>
            </OverlayPortal>
        </Show>
    }
}

impl From<NodeRef<leptos::html::Button>> for Anchor {
    fn from(r: NodeRef<leptos::html::Button>) -> Self {
        Anchor::Button(r)
    }
}

/// The quiet button that opens a popover: label, chevron turning with it.
#[component]
pub fn PopButton(
    open: RwSignal<bool>,
    node_ref: NodeRef<leptos::html::Button>,
    #[prop(optional)] class: &'static str,
    #[prop(optional, into)] tip: String,
    children: Children,
) -> impl IntoView {
    view! {
        <button class=format!("pop-btn {class}") node_ref=node_ref aria-expanded=move || open.get().to_string()
            data-tip=(!tip.is_empty()).then_some(tip) class:open=move || open.get()
            on:click=move |_| open.update(|o| *o = !*o)>
            {children()}
            <Icon name="chev-down" class="chev"/>
        </button>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_of_the_same_shape_morph_number_by_number() {
        let m = PathMorph::new("M0 10L5 20L10 0", "M0 20L5 0L10 10").expect("same commands");
        assert_eq!(m.at(0.0), "M0 10L5 20L10 0");
        assert_eq!(m.at(1.0), "M0 20L5 0L10 10");
        assert_eq!(m.at(0.5), "M0 15L5 10L10 5");
        // negative and fractional numbers keep their place
        let m = PathMorph::new("M-1.5 2V3", "M1.5 4V5").unwrap();
        assert_eq!(m.at(0.5), "M0 3V4");
        // another shape (more points, other commands) does not morph
        assert!(PathMorph::new("M0 0L1 1", "M0 0L1 1L2 2").is_none());
        assert!(PathMorph::new("M0 0L1 1", "M0 0H1").is_none());
        assert!(PathMorph::new("", "").is_none());
    }

    #[test]
    fn only_a_sideways_drag_scrubs() {
        assert!(sideways((0.0, 0.0), (20.0, 5.0)));
        assert!(!sideways((0.0, 0.0), (5.0, 0.0)));
        assert!(!sideways((0.0, 0.0), (20.0, 30.0)));
    }

    #[test]
    fn the_glide_eases_without_overshoot() {
        assert_eq!(ease_in_out(0.0), 0.0);
        assert_eq!(ease_in_out(1.0), 1.0);
        assert!((ease_in_out(0.5) - 0.5).abs() < 1e-9);
        let mut last = 0.0;
        for i in 0..=100 {
            let v = ease_in_out(i as f64 / 100.0);
            assert!(v >= last && v <= 1.0);
            last = v;
        }
    }

    #[test]
    fn a_phone_on_its_side_keeps_panels_out_of_the_notch() {
        // iPhone landscape: 812 wide, 62 px safe on each side; a panel never starts under the notch
        assert_eq!(within_safe(8.0, 804.0, 812.0, 62.0, 62.0), (62.0, 750.0));
        assert_eq!(within_safe(84.0, 943.0, 951.0, 0.0, 0.0), (84.0, 943.0));
        // insets that leave nothing keep the plain bounds
        assert_eq!(within_safe(8.0, 92.0, 100.0, 60.0, 60.0), (8.0, 92.0));
    }

    #[test]
    fn the_popover_stays_beside_the_rail() {
        // strip on the right (951x669): the popover ends at the rail (867), never 943
        let (lo, hi) = content_bounds(951.0, "rail", "right", 84.0);
        assert_eq!(pop_left(800.0, 867.0, 340.0, lo, hi), 527.0);
        // strip on the left (678x466): the popover starts at the rail (84), never 8
        let (lo, hi) = content_bounds(678.0, "rail", "left", 84.0);
        assert_eq!(pop_left(100.0, 150.0, 340.0, lo, hi), 84.0);
        // no rail (phone 402): the window bounds, as before
        let (lo, hi) = content_bounds(402.0, "phone", "", 0.0);
        assert_eq!((lo, hi), (8.0, 394.0));
    }

    #[test]
    fn a_wide_tip_at_the_content_edge_keeps_its_whole_box_inside() {
        // strip on the right (951x669): the content ends at the rail (867)
        let (lo, hi) = content_bounds(951.0, "rail", "right", 84.0);
        // a narrow tip at the far edge: its centre clamps as before
        assert_eq!(tip_centre(900.0, 120.0, lo, hi), 803.0);
        // a wide tip (300) whose centre fits the centre-only clamp (up to 863) would run its box past 867 and under
        // the rail: the whole box is clamped, ending at 863
        assert_eq!(tip_centre(717.0, 300.0, lo, hi), 713.0);
        assert_eq!(tip_centre(900.0, 300.0, lo, hi), 713.0);
        // at the left edge the box starts at 12, not at -33
        assert_eq!(tip_centre(20.0, 300.0, lo, hi), 162.0);
        // a tip in the middle of the content does not move
        assert_eq!(tip_centre(437.0, 300.0, lo, hi), 437.0);
        // a card wider than the content centres itself in the content
        assert_eq!(tip_centre(200.0, 900.0, lo, hi), 437.5);
        // a not-yet-measured card (w 0) keeps the old centre clamp
        assert_eq!(tip_centre(900.0, 0.0, lo, hi), 863.0);
        // no rail (phone 402): the same box clamp holds at the window edge
        let (lo, hi) = content_bounds(402.0, "phone", "", 0.0);
        assert_eq!(tip_centre(100.0, 340.0, lo, hi), 182.0);
    }

    /// A measure with the whole window as the vertical band (no header), so only the horizontal clamp shows.
    fn wide_band(w: f64, bounds: (f64, f64)) -> TipMeasure {
        TipMeasure {
            w,
            h: 40.0,
            bounds,
            band: (0.0, 2000.0),
        }
    }

    #[test]
    fn a_tip_stays_inside_the_card_after_position_and_text_change() {
        let owner = Owner::new();
        owner.set();
        let vw = 951.0;
        let (lo, hi) = content_bounds(vw, "rail", "right", 84.0);
        let at = RwSignal::new((0.0f64, 0.0f64, 0.0f64));
        let text = RwSignal::new(String::new());
        let pos = RwSignal::new((0.0f64, 0.0f64, false));
        // no words yet: the card stays unplaced
        at.set((900.0, 10.0, 30.0));
        place_tip_after_layout(at, text, wide_band(340.0, (lo, hi)), pos);
        assert_eq!(pos.get(), (0.0, 0.0, false));
        let inside = |centre: f64, w: f64, words: &str| {
            // the tip's position and text change, then the same Effect body places the card
            text.set(words.to_string());
            at.set((centre, 10.0, 30.0));
            place_tip_after_layout(at, text, wide_band(w, (lo, hi)), pos);
            let (x, y, below) = pos.get();
            // no room above an element at y 10: the card opens below it
            assert_eq!((y, below), (38.0, true));
            let (left, right) = (x - w / 2.0, x + w / 2.0);
            assert!(
                left >= lo && right <= hi,
                "tip [{left}, {right}] left the content [{lo}, {hi}] at centre {centre} width {w}"
            );
            (left, right)
        };
        // short text, mid-card
        assert_eq!(inside(437.0, 120.0, "mid"), (377.0, 497.0));
        // longer text, moved to the left edge: the whole box clears 8
        let (left, _) = inside(20.0, 340.0, "a much longer tip after the text change");
        assert_eq!(left, 12.0);
        // same long text, moved to the right rail: the whole box clears the rail (867)
        let (_, right) = inside(900.0, 340.0, "a much longer tip after the text change");
        assert_eq!(right, 863.0);
        // a phone (no rail, 402 wide): the same whole-box clamp at the window edge
        let (lo, hi) = content_bounds(402.0, "phone", "", 0.0);
        text.set("a long tip on a phone".to_string());
        at.set((100.0, 10.0, 30.0));
        place_tip_after_layout(at, text, wide_band(340.0, (lo, hi)), pos);
        let (x, _, _) = pos.get();
        assert_eq!((x - 170.0, x + 170.0), (12.0, 352.0));
        assert!(x - 170.0 >= lo && x + 170.0 <= hi);
    }

    #[test]
    fn a_tall_tip_under_the_header_opens_below_and_never_under_the_clock() {
        // iPhone 17 Pro portrait (402x874): the top bar ends at 110, the tab bar starts at 792 (band 114..788).
        let band = (114.0, 788.0);
        // shot 36: the Input cost (i) dot at y 128..142; a 5-line card (95 px) cannot fit above it, so it opens below
        assert_eq!(tip_vertical(128.0, 142.0, 95.0, band), (150.0, true));
        // the same card lower on the page (Output cost) still opens above, as before
        assert_eq!(tip_vertical(400.0, 414.0, 95.0, band), (392.0, false));
        // a short card just under the header fits above it only when its whole height clears the band's top
        assert_eq!(tip_vertical(150.0, 164.0, 20.0, band), (142.0, false));
        assert_eq!(tip_vertical(140.0, 154.0, 20.0, band), (162.0, true));
        // near the tab bar with no room below: above
        assert_eq!(tip_vertical(760.0, 774.0, 95.0, band), (752.0, false));
        // a card taller than either side: its top edge is clamped inside the band, never above 114
        let (y, below) = tip_vertical(300.0, 314.0, 600.0, band);
        assert!(below && y >= 114.0 && y + 600.0 <= 788.0, "{y}");
        // a card taller than the band starts at the band's top
        assert_eq!(tip_vertical(300.0, 314.0, 900.0, band), (114.0, true));
        // an element scrolled under the header: the card still starts below the header
        assert_eq!(tip_vertical(60.0, 74.0, 95.0, band), (114.0, true));
        // an element partly under the tab bar: the card's bottom edge stays above the tab bar
        assert_eq!(tip_vertical(800.0, 814.0, 95.0, band), (788.0, false));
    }

    #[test]
    fn an_empty_tip_measures_nothing() {
        use std::cell::Cell;
        let owner = Owner::new();
        owner.set();
        let (lo, hi) = content_bounds(951.0, "rail", "right", 84.0);
        let at = RwSignal::new((900.0f64, 10.0f64, 30.0f64));
        let text = RwSignal::new(String::new());
        let pos = RwSignal::new((0.0f64, 0.0f64, false));
        let measures = Cell::new(0u32);
        // no words: no layout or computed-style read, and nothing placed
        place_tip_if_worded(at, text, pos, || {
            measures.set(measures.get() + 1);
            wide_band(340.0, (lo, hi))
        });
        assert_eq!(measures.get(), 0, "an empty tip must not measure the page");
        assert_eq!(pos.get(), (0.0, 0.0, false));
        // words in the card: measured once, then placed clamped
        at.set((437.0, 300.0, 320.0));
        text.set("mid".to_string());
        place_tip_if_worded(at, text, pos, || {
            measures.set(measures.get() + 1);
            wide_band(120.0, (lo, hi))
        });
        assert_eq!(measures.get(), 1);
        assert_eq!(pos.get(), (437.0, 292.0, false));
        // words removed again: back to no measuring
        text.set(String::new());
        place_tip_if_worded(at, text, pos, || {
            measures.set(measures.get() + 1);
            wide_band(120.0, (lo, hi))
        });
        assert_eq!(measures.get(), 1);
        assert_eq!(pos.get(), (437.0, 292.0, false));
    }

    #[test]
    fn the_popover_height_clears_the_bottom_inset() {
        // vh 669, top 200, anchor top 500, safe-bottom 34: below max-height is 669-200-8-34
        let (below, above) = pop_max_heights(669.0, 200.0, 500.0, 34.0);
        assert_eq!(below, 427.0);
        assert_eq!(above, 450.0);
    }

    #[test]
    fn colours_name_theme_tokens() {
        assert_eq!(key_color("cr"), "var(--chart-cache-read)");
        assert_eq!(key_color("claude"), "var(--h-claude)");
        assert_eq!(key_color("nobody"), "var(--ink-3)");
        assert_eq!(series_color("codex", 2), "var(--h-codex-3)");
        assert_eq!(
            series_color("zai", 1),
            "color-mix(in srgb, var(--h-zai) 62%, var(--paper))"
        );
        assert_eq!(model_color("", 1.0, false), "var(--h-model)");
        assert_eq!(
            model_color("claude", 0.5, false),
            "color-mix(in srgb, var(--h-claude) 50%, var(--paper))"
        );
        assert_eq!(model_color("claude", 0.5, true), "var(--ink-4)");
        assert_eq!(theme_key("grid", "", 0), "var(--grid)");
    }
}
