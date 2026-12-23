use super::iphone_app;
use leptos::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::Closure;

type ChromeChoice = Option<(f64, &'static str, &'static str)>;

thread_local! {
    static LAST: RefCell<(Insets, &'static str, bool, RailEnds)> = RefCell::new((Insets::default(), "", false, RailEnds::default()));
    static LOG: RefCell<VecDeque<String>> = const { RefCell::new(VecDeque::new()) };
}

pub fn device_report() -> String {
    let w = window();
    let num = |v: Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue>| {
        v.ok().and_then(|v| v.as_f64()).unwrap_or(-1.0)
    };
    let get = |o: &wasm_bindgen::JsValue, k: &str| js_sys::Reflect::get(o, &k.into()).ok();
    let mut out = String::from("AAC device info\n");
    if let Ok(s) = w.screen() {
        out += &format!(
            "screen {}x{}  avail {}x{}\n",
            s.width().unwrap_or(-1),
            s.height().unwrap_or(-1),
            s.avail_width().unwrap_or(-1),
            s.avail_height().unwrap_or(-1)
        );
        let o = get(&s, "orientation");
        let ty = o
            .as_ref()
            .and_then(|o| get(o, "type"))
            .and_then(|v| v.as_string())
            .unwrap_or_default();
        let angle = o
            .as_ref()
            .and_then(|o| get(o, "angle"))
            .and_then(|v| v.as_f64())
            .unwrap_or(-1.0);
        out += &format!("orientation {ty} {angle}\n");
    }
    out += &format!(
        "inner {}x{}  dpr {}\n",
        num(w.inner_width()),
        num(w.inner_height()),
        w.device_pixel_ratio()
    );
    if let Some(v) = w.visual_viewport() {
        out += &format!(
            "visual {:.0}x{:.0} scale {:.2} top {:.0}\n",
            v.width(),
            v.height(),
            v.scale(),
            v.offset_top()
        );
    }
    let nav = w.navigator();
    let standalone = get(&nav, "standalone").and_then(|v| v.as_bool());
    out += &format!(
        "standalone {standalone:?}  iPhone app {}\n",
        iphone_app::holds_this_page()
    );
    LAST.with(|l| {
        let (i, chrome, duo, RailEnds { start, end }) = *l.borrow();
        out += &format!(
            "safe t{} r{} b{} l{}\nchrome {chrome}{}  duo {duo}  reserve {start} end {end}\n",
            i.top,
            i.right,
            i.bottom,
            i.left,
            if chrome == "rail" {
                format!(" ({})", rail_side(i))
            } else {
                String::new()
            }
        );
    });
    let ua = nav.user_agent().unwrap_or_default();
    let model = ua.split(['(', ')']).nth(1).unwrap_or("").to_string();
    out += &format!("ua {model}\nrecent:\n");
    LOG.with(|log| {
        for line in log.borrow().iter() {
            out += line;
            out += "\n";
        }
    });
    out
}

fn remember(
    insets: Insets,
    chrome: &'static str,
    duo: bool,
    ends: RailEnds,
    width: f64,
    height: f64,
    trigger: &str,
) {
    LAST.with(|l| *l.borrow_mut() = (insets, chrome, duo, ends));
    let d = js_sys::Date::new_0();
    let line = format!(
        "{:02}:{:02}:{:02} {:.0}x{:.0} safe {:.0}/{:.0}/{:.0}/{:.0} -> {chrome} reserve {} end {} [{trigger}]",
        d.get_hours(),
        d.get_minutes(),
        d.get_seconds(),
        width,
        height,
        insets.top,
        insets.right,
        insets.bottom,
        insets.left,
        ends.start,
        ends.end
    );
    LOG.with(|log| {
        let mut log = log.borrow_mut();
        if log.back() != Some(&line) {
            log.push_back(line);
        }
        while log.len() > 14 {
            log.pop_front();
        }
    });
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Insets {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RailEnds {
    pub start: f64,
    pub end: f64,
}

struct Glass {
    short: f64,
    long: f64,
    corner: f64,
}

const OUTER_GLASS: Glass = Glass {
    short: 466.0,
    long: 678.0,
    corner: 59.0,
};
const INNER_GLASS: Glass = Glass {
    short: 669.0,
    long: 951.0,
    corner: 55.0,
};

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 2.0
}

pub fn is_duo(screen_width: f64, screen_height: f64) -> bool {
    let (short, long) = if screen_width < screen_height {
        (screen_width, screen_height)
    } else {
        (screen_height, screen_width)
    };
    [OUTER_GLASS, INNER_GLASS]
        .iter()
        .any(|glass| near(short, glass.short) && near(long, glass.long))
}

pub fn upper_glass_corner(duo: bool, height: f64, insets: Insets) -> f64 {
    let open = near(height, INNER_GLASS.long) || near(height, INNER_GLASS.short);
    let hinge_side_down = near(height, OUTER_GLASS.short) && rail_side(insets) == "left";
    let corner = if open {
        INNER_GLASS.corner
    } else if hinge_side_down {
        OUTER_GLASS.corner
    } else {
        0.0
    };
    if duo && insets.top < corner {
        corner
    } else {
        0.0
    }
}

pub fn chrome_for(embed: bool, duo: bool, width: f64, height: f64, insets: Insets) -> &'static str {
    if embed {
        return "none";
    }
    if duo && !(width >= 600.0 && height > width) {
        return "rail";
    }
    if insets.right >= 44.0 && insets.top < 24.0 {
        return "rail";
    }
    let content = width - insets.left - insets.right;
    if (600.0..1280.0).contains(&content) && insets.top >= 20.0 {
        return "band";
    }
    if content < 760.0 { "phone" } else { "desk" }
}

pub fn rail_side(insets: Insets) -> &'static str {
    if insets.left >= 44.0 && insets.right < 44.0 {
        "left"
    } else {
        "right"
    }
}

fn strip(insets: Insets) -> f64 {
    if rail_side(insets) == "left" {
        insets.left
    } else {
        insets.right
    }
}

pub fn rail_reserve(width: f64, height: f64, _insets: Insets) -> f64 {
    if width >= 760.0 {
        216.0
    } else if width > height {
        12.0
    } else {
        252.0
    }
}

pub fn band_reserve(chrome: &str) -> f64 {
    if chrome == "band" { 132.0 } else { 0.0 }
}

pub fn browser_owns_strip(screen_width: f64, screen_height: f64, width: f64, height: f64) -> bool {
    let folded_short_side = 466.0;
    let strip_width = 44.0;
    let screen_short = screen_width.min(screen_height);
    (screen_short - folded_short_side).abs() <= 2.0
        && height > width
        && screen_short - width >= strip_width
}

fn app_of_its_own(in_the_iphone_app: bool, standalone: Option<bool>) -> Option<bool> {
    if in_the_iphone_app {
        Some(true)
    } else {
        standalone
    }
}

pub fn installed() -> Option<bool> {
    let standalone = js_sys::Reflect::get(window().navigator().as_ref(), &"standalone".into())
        .ok()
        .and_then(|v| v.as_bool());
    app_of_its_own(iphone_app::holds_this_page(), standalone)
}

pub fn browser_tab_holds_the_status_bar(installed: Option<bool>, width: f64, height: f64) -> bool {
    installed == Some(false) && width >= 760.0 && width > height
}

pub fn rail_start(duo: bool, browser_strip: bool, width: f64, height: f64, insets: Insets) -> f64 {
    if duo && !browser_strip {
        rail_reserve(width, height, insets)
    } else {
        12.0
    }
}

pub fn camera_corner(
    duo: bool,
    installed: Option<bool>,
    width: f64,
    height: f64,
    insets: Insets,
) -> RailEnds {
    let folded_on_its_side = duo && width > height && width < 760.0;
    let page_lies_under_the_strip = strip(insets) >= 44.0 || installed != Some(false);
    if !folded_on_its_side || !page_lies_under_the_strip {
        return RailEnds::default();
    }
    let corner = rail_width(insets, duo) + 8.0;
    if rail_side(insets) == "left" {
        RailEnds {
            start: corner,
            end: 0.0,
        }
    } else {
        RailEnds {
            start: 0.0,
            end: corner,
        }
    }
}

pub fn rail_width(insets: Insets, duo: bool) -> f64 {
    if duo {
        strip(insets).max(84.0)
    } else {
        strip(insets) + 84.0
    }
}

pub fn rail_pad(insets: Insets, duo: bool) -> f64 {
    if duo { 0.0 } else { strip(insets) }
}

pub fn keep_chrome_while_typing(
    typing: bool,
    last_width: Option<f64>,
    width: f64,
    last_side: Option<&'static str>,
    side: &'static str,
) -> bool {
    typing && last_width.is_some_and(|w| (w - width).abs() < 1.0) && last_side == Some(side)
}

pub fn zoom_only(
    scale: f64,
    last: Option<(f64, Insets)>,
    layout_width: f64,
    insets: Insets,
) -> bool {
    scale > 1.01 && last.is_some_and(|(w, i)| (w - layout_width).abs() < 1.0 && i == insets)
}

pub(crate) fn busy_for_reload(field_typing: bool, iframe_focused: bool, dialog_open: bool) -> bool {
    field_typing || iframe_focused || dialog_open
}

pub fn typing() -> bool {
    let (field_typing, iframe_focused) = document()
        .active_element()
        .map(|el| {
            let tag = el.tag_name().to_ascii_lowercase();
            let editable = js_sys::Reflect::get(&el, &"isContentEditable".into())
                .ok()
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            (
                editable
                    || tag == "textarea"
                    || (tag == "input"
                        && !matches!(
                            el.get_attribute("type").unwrap_or_default().as_str(),
                            "checkbox" | "radio" | "button" | "submit" | "range"
                        )),
                tag == "iframe",
            )
        })
        .unwrap_or((false, false));
    let dialog_open = document()
        .query_selector(".adialog")
        .ok()
        .flatten()
        .is_some();
    busy_for_reload(field_typing, iframe_focused, dialog_open)
}

pub(crate) fn scene_open() -> bool {
    document()
        .query_selector(".hx[open]")
        .is_ok_and(|scene| scene.is_some())
}

fn parse_override(search: &str) -> Option<Insets> {
    let safe = web_sys::UrlSearchParams::new_with_str(search)
        .ok()?
        .get("safe")?;
    let parts: Vec<f64> = safe
        .split(',')
        .filter_map(|p| p.trim().parse().ok())
        .collect();
    (parts.len() == 4).then(|| Insets {
        top: parts[0],
        right: parts[1],
        bottom: parts[2],
        left: parts[3],
    })
}

fn measure(probe: &web_sys::HtmlElement) -> Insets {
    let Some(style) = window().get_computed_style(probe).ok().flatten() else {
        return Insets::default();
    };
    let side = |name: &str| {
        style
            .get_property_value(name)
            .ok()
            .and_then(|v| v.trim_end_matches("px").parse::<f64>().ok())
            .unwrap_or(0.0)
    };
    Insets {
        top: side("padding-top"),
        right: side("padding-right"),
        bottom: side("padding-bottom"),
        left: side("padding-left"),
    }
}

pub const LAYOUT_EVENT: &str = "aac-layout";

pub fn start(embed: bool) {
    let doc = document();
    let root: web_sys::HtmlElement = match doc.document_element().and_then(|e| e.dyn_into().ok()) {
        Some(root) => root,
        None => return,
    };
    let search = window().location().search().unwrap_or_default();
    let forced = if embed { None } else { parse_override(&search) };
    let probe: Option<web_sys::HtmlElement> = doc
        .create_element("div")
        .ok()
        .and_then(|e| e.dyn_into().ok());
    if let (Some(probe), Some(body)) = (probe.as_ref(), doc.body()) {
        probe.style().set_css_text(
            "position:fixed;left:0;top:0;width:0;height:0;overflow:hidden;pointer-events:none;visibility:hidden;\
             padding:env(safe-area-inset-top) env(safe-area-inset-right) env(safe-area-inset-bottom) env(safe-area-inset-left);",
        );
        if let Some(i) = forced {
            let _ = probe.set_attribute("data-safe-probe", "");
            let _ = probe.style().set_property(
                "padding",
                &format!("{}px {}px {}px {}px", i.top, i.right, i.bottom, i.left),
            );
        }
        let _ = body.append_child(probe);
    }
    let screen_size = || {
        window()
            .screen()
            .ok()
            .map(|s| {
                (
                    s.width().unwrap_or(0) as f64,
                    s.height().unwrap_or(0) as f64,
                )
            })
            .unwrap_or((0.0, 0.0))
    };
    let (start_width, start_height) = screen_size();
    let duo = is_duo(start_width, start_height);
    let installed = installed();
    let last: Rc<Cell<ChromeChoice>> = Rc::new(Cell::new(None));
    let seen: std::rc::Rc<std::cell::Cell<Option<(f64, Insets)>>> =
        std::rc::Rc::new(std::cell::Cell::new(None));
    let read_insets = {
        let probe = probe.clone();
        move || {
            probe
                .as_ref()
                .filter(|_| !embed)
                .map(measure)
                .unwrap_or_default()
        }
    };
    let layout_width = || {
        document()
            .document_element()
            .map(|e| e.client_width() as f64)
            .unwrap_or(0.0)
    };
    let geometry = std::rc::Rc::new(std::cell::Cell::new(None));
    let apply = {
        let geometry = geometry.clone();
        let read_insets = read_insets.clone();
        let seen = seen.clone();
        move |trigger: &str| {
            let insets = read_insets();
            let scale = window().visual_viewport().map(|v| v.scale()).unwrap_or(1.0);
            if zoom_only(scale, seen.get(), layout_width(), insets) {
                return;
            }
            let size = |v: Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue>, or: f64| {
                v.ok().and_then(|v| v.as_f64()).unwrap_or(or)
            };
            let width = size(window().inner_width(), 1440.0);
            let height = size(window().inner_height(), 900.0);
            let previous = last.get();
            let side = rail_side(insets);
            if keep_chrome_while_typing(
                typing(),
                previous.map(|(w, _, _)| w),
                width,
                previous.map(|(_, _, s)| s),
                side,
            ) {
                return;
            }
            let chrome = chrome_for(embed, duo, width, height, insets);
            last.set(Some((width, chrome, side)));
            seen.set(Some((layout_width(), insets)));
            let _ = root.set_attribute("data-chrome", chrome);
            if chrome == "rail" {
                let _ = root.set_attribute("data-rail-side", side);
            } else {
                let _ = root.remove_attribute("data-rail-side");
            }
            let style = root.style();
            let px = |n: f64| format!("{n}px");
            let _ = style.set_property("--safe-top", &px(insets.top));
            let _ = style.set_property("--safe-right", &px(insets.right));
            let _ = style.set_property("--safe-bottom", &px(insets.bottom));
            let _ = style.set_property("--safe-left", &px(insets.left));
            let (screen_width, screen_height) = screen_size();
            let browser_strip = duo
                && (browser_tab_holds_the_status_bar(installed, width, height)
                    || browser_owns_strip(screen_width, screen_height, width, height));
            let ends = if chrome == "rail" {
                let camera = camera_corner(duo, installed, width, height, insets);
                RailEnds {
                    start: rail_start(duo, browser_strip, width, height, insets).max(camera.start),
                    end: camera.end,
                }
            } else {
                RailEnds::default()
            };
            let _ = style.set_property("--rail-reserve", &px(ends.start));
            let _ = style.set_property("--rail-end", &px(ends.end));
            let _ = style.set_property(
                "--rail-tools-top",
                if chrome == "rail" && browser_strip {
                    "12px"
                } else {
                    "auto"
                },
            );
            remember(insets, chrome, duo, ends, width, height, trigger);
            let _ = style.set_property(
                "--rail-w",
                &px(if chrome == "rail" {
                    rail_width(insets, duo)
                } else {
                    0.0
                }),
            );
            let _ = style.set_property(
                "--rail-pad",
                &px(if chrome == "rail" {
                    rail_pad(insets, duo)
                } else {
                    0.0
                }),
            );
            let _ = style.set_property("--band-reserve", &px(band_reserve(chrome)));
            let _ = style.set_property(
                "--glass-corner",
                &px(upper_glass_corner(duo, height, insets)),
            );
            let current = (width, height, insets, chrome, side);
            if geometry.replace(Some(current)) != Some(current)
                && let Ok(event) = web_sys::Event::new(LAYOUT_EVENT)
            {
                let _ = window().dispatch_event(&event);
            }
        }
    };
    let apply = std::rc::Rc::new(apply);
    if let Some(probe) = probe {
        let apply = apply.clone();
        let observed =
            Closure::<dyn Fn(js_sys::Array, web_sys::ResizeObserver)>::new(move |_, _| {
                apply("insets")
            });
        if let Ok(observer) = web_sys::ResizeObserver::new(observed.as_ref().unchecked_ref()) {
            let options = web_sys::ResizeObserverOptions::new();
            options.set_box(web_sys::ResizeObserverBoxOptions::BorderBox);
            for edge in ["top", "right", "bottom", "left"] {
                if let Ok(el) = doc.create_element("div") {
                    let _ = el.set_attribute("data-safe-edge", edge);
                    let _ = el.set_attribute(
                        "style",
                        &format!("position:fixed;left:0;top:0;width:0;height:0;padding:0;overflow:hidden;pointer-events:none;visibility:hidden;padding-{edge}:inherit;"),
                    );
                    let _ = probe.append_child(&el);
                    observer.observe_with_options(&el, &options);
                }
            }
            std::mem::forget(observer);
            observed.forget();
        }
    }
    let generation = std::rc::Rc::new(std::cell::Cell::new(0u32));
    let changed = {
        let apply = apply.clone();
        move |trigger: &'static str| {
            let next = generation.get().wrapping_add(1);
            generation.set(next);
            apply(trigger);
            for (ms, pass) in [
                (120, "settle120"),
                (350, "settle350"),
                (750, "settle750"),
                (1500, "settle1500"),
            ] {
                let apply = apply.clone();
                let generation = generation.clone();
                let later = Closure::once_into_js(move || {
                    if generation.get() == next {
                        apply(&format!("{trigger}/{pass}"));
                    }
                });
                let _ = window().set_timeout_with_callback_and_timeout_and_arguments_0(
                    later.unchecked_ref(),
                    ms,
                );
            }
        }
    };
    changed("start");
    for event in ["resize", "orientationchange", "pageshow", "focus"] {
        let changed = changed.clone();
        let handler = Closure::<dyn Fn()>::new(move || changed(event));
        let _ = window().add_event_listener_with_callback(event, handler.as_ref().unchecked_ref());
        handler.forget();
    }
    if let Some(viewport) = window().visual_viewport() {
        let changed = changed.clone();
        let handler = Closure::<dyn Fn()>::new(move || changed("visualViewport"));
        let _ =
            viewport.add_event_listener_with_callback("resize", handler.as_ref().unchecked_ref());
        handler.forget();
    }
    {
        let changed = changed.clone();
        let handler = Closure::<dyn Fn()>::new(move || {
            if document().visibility_state() == web_sys::VisibilityState::Visible {
                changed("visibilitychange");
            }
        });
        let _ = document()
            .add_event_listener_with_callback("visibilitychange", handler.as_ref().unchecked_ref());
        handler.forget();
    }
    let handler = Closure::<dyn Fn()>::new(move || {
        let apply = apply.clone();
        let later = Closure::once_into_js(move || apply("focusout"));
        let _ = window()
            .set_timeout_with_callback_and_timeout_and_arguments_0(later.unchecked_ref(), 0);
    });
    let _ =
        document().add_event_listener_with_callback("focusout", handler.as_ref().unchecked_ref());
    handler.forget();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn insets(top: f64, right: f64, bottom: f64, left: f64) -> Insets {
        Insets {
            top,
            right,
            bottom,
            left,
        }
    }

    #[test]
    fn late_portrait_insets_choose_the_band_without_a_size_change() {
        assert_eq!(
            chrome_for(false, true, 669.0, 869.0, Insets::default()),
            "phone"
        );
        assert_eq!(
            chrome_for(false, true, 669.0, 869.0, insets(82.0, 0.0, 34.0, 0.0)),
            "band"
        );
    }

    #[test]
    fn a_browser_that_keeps_the_folded_strip_starts_the_rail_at_the_top() {
        let (folded_short, folded_long) = (466.0, 678.0);
        let safari_folded_width = 382.0;
        assert!(browser_owns_strip(
            folded_short,
            folded_long,
            safari_folded_width,
            folded_long
        ));
        assert_eq!(
            rail_start(
                true,
                true,
                safari_folded_width,
                folded_long,
                Insets::default()
            ),
            12.0
        );
        let installed_folded = insets(0.0, 84.0, 34.0, 0.0);
        assert!(!browser_owns_strip(
            folded_short,
            folded_long,
            folded_short,
            folded_long
        ));
        assert_eq!(
            rail_start(true, false, folded_short, folded_long, installed_folded),
            252.0
        );
        assert!(!browser_owns_strip(
            folded_long,
            folded_short,
            folded_long,
            folded_short
        ));
        assert!(!browser_owns_strip(669.0, 951.0, 951.0, 669.0));
        assert!(!browser_owns_strip(669.0, 951.0, 587.0, 669.0));
        assert_eq!(
            rail_start(false, false, 874.0, 402.0, Insets::default()),
            12.0
        );
        assert_eq!(
            rail_start(true, false, 951.0, 669.0, Insets::default()),
            216.0
        );
    }

    #[test]
    fn safari_open_on_its_side_starts_the_rail_at_the_top() {
        let (safari_width, safari_height) = (951.0, 585.0);
        let safari_insets = insets(0.0, 0.0, 34.0, 0.0);
        let (safari_screen_width, safari_screen_height) = (466.0, 678.0);
        assert!(is_duo(safari_screen_width, safari_screen_height));
        assert_eq!(
            chrome_for(false, true, safari_width, safari_height, safari_insets),
            "rail"
        );
        let browser_strip =
            browser_tab_holds_the_status_bar(Some(false), safari_width, safari_height);
        assert!(browser_strip);
        assert_eq!(
            rail_start(
                true,
                browser_strip,
                safari_width,
                safari_height,
                safari_insets
            ),
            12.0
        );
        for (width, height) in [(951.0, 587.0), (951.0, 669.0)] {
            for standalone in [Some(true), None] {
                assert!(!browser_tab_holds_the_status_bar(standalone, width, height));
            }
            assert_eq!(
                rail_start(true, false, width, height, Insets::default()),
                216.0
            );
        }
        assert!(!browser_tab_holds_the_status_bar(Some(false), 669.0, 867.0));
        assert!(!browser_tab_holds_the_status_bar(Some(false), 594.0, 368.0));
    }

    #[test]
    fn the_iphone_app_clears_the_clock_although_webkit_calls_its_page_a_browser_tab() {
        let strip_start = |in_the_iphone_app: bool, standalone: Option<bool>| {
            let (width, height) = (951.0, 669.0);
            let installed = app_of_its_own(in_the_iphone_app, standalone);
            let browser_strip = browser_tab_holds_the_status_bar(installed, width, height);
            rail_start(
                true,
                browser_strip,
                width,
                height,
                insets(0.0, 84.0, 34.0, 0.0),
            )
        };
        assert_eq!(strip_start(true, Some(false)), 216.0, "the iPhone app");
        assert_eq!(strip_start(false, Some(true)), 216.0, "the web app");
        assert_eq!(strip_start(false, None), 216.0, "another browser");
        assert_eq!(strip_start(false, Some(false)), 12.0, "a Safari tab");
    }

    #[test]
    fn landscape_reserve_survives_transient_zero_insets() {
        for height in [669.0, 587.0] {
            for i in [
                insets(0.0, 84.0, 34.0, 0.0),
                Insets::default(),
                insets(0.0, 0.0, 34.0, 84.0),
            ] {
                assert_eq!(rail_reserve(951.0, height, i), 216.0, "{height} {i:?}");
            }
        }
    }

    #[test]
    fn a_fold_is_never_taken_for_a_pinch_zoom() {
        let open = insets(0.0, 84.0, 34.0, 0.0);
        let folded = insets(0.0, 84.0, 34.0, 0.0);
        assert!(!zoom_only(0.71, Some((951.0, open)), 678.0, folded));
        assert!(!zoom_only(0.71, Some((678.0, folded)), 678.0, folded));
        assert!(!zoom_only(1.0, Some((402.0, open)), 402.0, open));
    }

    #[test]
    fn a_pinch_zoom_keeps_the_chrome_until_the_width_or_insets_move() {
        let phone = insets(62.0, 0.0, 34.0, 0.0);
        let side = insets(0.0, 62.0, 21.0, 62.0);
        assert!(zoom_only(2.0, Some((402.0, phone)), 402.0, phone));
        assert!(!zoom_only(2.0, Some((402.0, phone)), 874.0, side));
        assert!(!zoom_only(2.0, Some((402.0, phone)), 402.0, side));
        assert!(!zoom_only(2.0, Some((402.0, phone)), 874.0, phone));
        assert!(!zoom_only(2.0, None, 402.0, phone));
    }

    #[test]
    fn each_measured_pose_gets_its_chrome() {
        assert_eq!(
            chrome_for(false, false, 1440.0, 900.0, Insets::default()),
            "desk"
        );
        assert_eq!(
            chrome_for(false, false, 402.0, 874.0, insets(62.0, 0.0, 34.0, 0.0)),
            "phone"
        );
        assert_eq!(
            chrome_for(false, true, 466.0, 678.0, insets(0.0, 84.0, 34.0, 0.0)),
            "rail"
        );
        assert_eq!(
            chrome_for(false, true, 951.0, 669.0, insets(0.0, 84.0, 34.0, 0.0)),
            "rail"
        );
        assert_eq!(
            chrome_for(false, true, 669.0, 951.0, insets(82.0, 0.0, 34.0, 0.0)),
            "band"
        );
        assert_eq!(
            chrome_for(false, true, 669.0, 869.0, insets(0.0, 0.0, 34.0, 0.0)),
            "phone"
        );
    }

    #[test]
    fn the_duo_keeps_its_rail_however_ios_reports_a_fold_or_a_rotation() {
        for (w, h, i) in [
            (678.0, 466.0, Insets::default()),
            (466.0, 678.0, Insets::default()),
            (951.0, 669.0, Insets::default()),
            (951.0, 587.0, insets(0.0, 0.0, 21.0, 0.0)),
            (678.0, 466.0, insets(0.0, 0.0, 21.0, 84.0)),
        ] {
            assert_eq!(chrome_for(false, true, w, h, i), "rail", "{w}x{h} {i:?}");
        }
        assert_eq!(rail_width(Insets::default(), true), 84.0);
        assert_eq!(rail_width(insets(0.0, 90.0, 0.0, 0.0), true), 90.0);
        assert_eq!(rail_pad(insets(0.0, 90.0, 0.0, 0.0), true), 0.0);
    }

    #[test]
    fn the_duo_is_known_by_its_panels() {
        assert!(
            is_duo(466.0, 678.0)
                && is_duo(678.0, 466.0)
                && is_duo(669.0, 951.0)
                && is_duo(951.0, 669.0)
        );
        assert!(!is_duo(402.0, 874.0) && !is_duo(1440.0, 900.0) && !is_duo(1024.0, 1366.0));
    }

    #[test]
    fn the_upper_glass_corner_counts_only_where_no_safe_edge_covers_it() {
        let scene = insets(0.0, 0.0, 34.0, 0.0);
        let strip_right = insets(0.0, 84.0, 34.0, 0.0);
        let strip_left = insets(0.0, 0.0, 34.0, 84.0);
        for (pose, height, insets, corner) in [
            ("open upright in a scene", 951.0, scene, 55.0),
            ("open on its side in a scene", 669.0, scene, 55.0),
            ("open beside the strip", 669.0, strip_right, 55.0),
            (
                "open below the clock",
                951.0,
                insets(82.0, 0.0, 34.0, 0.0),
                0.0,
            ),
            ("folded with the hinge side down", 466.0, strip_left, 59.0),
            ("folded with the hinge side up", 466.0, strip_right, 0.0),
            ("folded upright", 678.0, strip_right, 0.0),
            ("a Safari tab, open upright", 867.0, scene, 0.0),
            ("a Safari tab, open on its side", 587.0, scene, 0.0),
        ] {
            assert_eq!(upper_glass_corner(true, height, insets), corner, "{pose}");
        }
        assert_eq!(
            upper_glass_corner(false, 669.0, Insets::default()),
            0.0,
            "a window of the same height on another device"
        );
    }

    #[test]
    fn a_window_without_insets_gets_bars_when_it_is_narrow() {
        assert_eq!(
            chrome_for(false, false, 669.0, 951.0, Insets::default()),
            "phone"
        );
        assert_eq!(
            chrome_for(false, false, 867.0, 600.0, Insets::default()),
            "desk"
        );
    }

    #[test]
    fn typing_keeps_the_chrome_until_the_width_changes() {
        assert!(keep_chrome_while_typing(
            true,
            Some(669.0),
            669.0,
            Some("right"),
            "right"
        ));
        assert!(!keep_chrome_while_typing(
            true,
            Some(669.0),
            951.0,
            Some("right"),
            "right"
        ));
        assert!(!keep_chrome_while_typing(
            true,
            Some(678.0),
            678.0,
            Some("right"),
            "left"
        ));
        assert!(!keep_chrome_while_typing(
            false,
            Some(669.0),
            669.0,
            Some("right"),
            "right"
        ));
        assert!(!keep_chrome_while_typing(true, None, 669.0, None, "right"));
    }

    #[test]
    fn inside_the_shell_the_page_draws_no_chrome() {
        assert_eq!(
            chrome_for(true, true, 466.0, 678.0, insets(0.0, 84.0, 34.0, 0.0)),
            "none"
        );
        assert_eq!(
            chrome_for(true, false, 1440.0, 900.0, Insets::default()),
            "none"
        );
    }

    #[test]
    fn reserve_keeps_the_clock_and_signal_clear() {
        let right = insets(0.0, 84.0, 34.0, 0.0);
        let left = insets(0.0, 0.0, 34.0, 84.0);
        let measured = [(466.0, 678.0, 242.0, 168.0), (951.0, 669.0, 204.0, 116.0)];
        for (w, h, with_activity, clock_only) in measured {
            let reserve = rail_reserve(w, h, right);
            assert!(
                reserve >= with_activity + 8.0,
                "{w}x{h}: {reserve} under a Live Activity"
            );
            assert!(
                reserve >= clock_only + 8.0,
                "{w}x{h}: {reserve} under the clock"
            );
        }
        assert_eq!(rail_reserve(466.0, 678.0, right), 252.0, "folded upright");
        assert_eq!(rail_reserve(951.0, 669.0, right), 216.0, "open on its side");
        assert_eq!(
            rail_reserve(951.0, 669.0, Insets::default()),
            216.0,
            "open landscape clears the status area even without a reported strip"
        );
        assert_eq!(rail_reserve(678.0, 466.0, right), 12.0);
        assert_eq!(rail_reserve(678.0, 466.0, left), 12.0);
    }

    #[test]
    fn open_upright_the_corner_holds_all_the_glass_ios_wants_dark_for_its_clock() {
        let ios_shade_from_the_right_edge = 130.0;
        let reserve = band_reserve("band");
        assert!(
            reserve > ios_shade_from_the_right_edge,
            "{reserve} leaves light glass under the shade iOS lays behind its clock"
        );
        for elsewhere in ["rail", "phone", "desk", "none"] {
            assert_eq!(band_reserve(elsewhere), 0.0, "{elsewhere}");
        }
    }

    #[test]
    fn the_rail_keeps_out_of_the_corner_ios_reserves_for_the_camera() {
        let on_its_side = |insets: Insets| {
            let (width, height) = (678.0, 466.0);
            let camera = camera_corner(true, Some(true), width, height, insets);
            let start = rail_start(true, false, width, height, insets).max(camera.start);
            (start, height - camera.end.max(insets.bottom))
        };
        let strip_right = insets(0.0, 84.0, 34.0, 0.0);
        let strip_left = insets(0.0, 0.0, 34.0, 84.0);
        let ios_reserves_right = (384.0, 466.0);
        let ios_reserves_left = (0.0, 82.0);

        let (start, end) = on_its_side(strip_right);
        assert!(end + 8.0 <= ios_reserves_right.0, "the rail ends at {end}");
        assert_eq!(start, 12.0, "nothing is in the way at the other end");

        let (start, end) = on_its_side(strip_left);
        assert!(
            start >= ios_reserves_left.1 + 8.0,
            "the rail starts at {start}"
        );
        assert_eq!(end, 432.0, "nothing is in the way at the other end");
    }

    #[test]
    fn only_a_page_under_the_folded_strip_gives_way_to_the_camera() {
        let none = RailEnds::default();
        let strip_right = insets(0.0, 84.0, 34.0, 0.0);
        let clear = |duo: bool, installed: Option<bool>, size: (f64, f64), insets: Insets| {
            camera_corner(duo, installed, size.0, size.1, insets)
        };
        assert_eq!(
            clear(true, Some(true), (466.0, 678.0), strip_right),
            none,
            "upright the clock's reserve already covers the camera"
        );
        assert_eq!(clear(true, Some(true), (951.0, 669.0), strip_right), none);
        assert_eq!(
            clear(
                true,
                Some(true),
                (669.0, 951.0),
                insets(82.0, 0.0, 34.0, 0.0)
            ),
            none
        );
        assert_eq!(
            clear(true, Some(false), (594.0, 368.0), Insets::default()),
            none,
            "a Safari tab ends beside the strip"
        );
        assert_eq!(
            clear(
                false,
                Some(true),
                (874.0, 402.0),
                insets(0.0, 62.0, 21.0, 62.0)
            ),
            none
        );
        assert_eq!(
            clear(true, Some(true), (678.0, 466.0), Insets::default()),
            clear(true, Some(true), (678.0, 466.0), strip_right),
            "the corner stays free while iOS has not reported the strip yet"
        );
    }

    #[test]
    fn the_rail_goes_on_the_side_of_the_strip() {
        assert_eq!(rail_side(insets(0.0, 0.0, 34.0, 84.0)), "left");
        assert_eq!(rail_width(insets(0.0, 0.0, 34.0, 84.0), true), 84.0);
        assert_eq!(rail_width(insets(0.0, 0.0, 34.0, 96.0), true), 96.0);
        assert_eq!(rail_side(insets(0.0, 84.0, 34.0, 0.0)), "right");
        assert_eq!(rail_side(Insets::default()), "right");
        assert_eq!(rail_side(insets(0.0, 62.0, 21.0, 62.0)), "right");
        assert_eq!(rail_width(insets(0.0, 62.0, 21.0, 62.0), false), 146.0);
        assert_eq!(rail_pad(insets(0.0, 62.0, 21.0, 62.0), false), 62.0);
        assert_eq!(rail_side(insets(0.0, 0.0, 34.0, 30.0)), "right");
    }

    #[test]
    fn an_iframe_or_open_confirmation_keeps_the_screen() {
        assert!(!busy_for_reload(false, false, false));
        assert!(busy_for_reload(true, false, false), "a field has focus");
        assert!(
            busy_for_reload(false, true, false),
            "an iframe has focus (review L5)"
        );
        assert!(
            busy_for_reload(false, false, true),
            "the frame's confirmation dialog is open"
        );
    }
}
