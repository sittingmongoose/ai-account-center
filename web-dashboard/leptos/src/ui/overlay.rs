use leptos::portal::Portal;
use leptos::prelude::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

type OverlayRepair = BTreeMap<u64, Rc<dyn Fn()>>;
type OverlayBeforeUpdate = BTreeMap<u64, Rc<dyn Fn(u64)>>;

struct ScrollLock {
    x: f64,
    y: f64,
    body: Vec<(&'static str, String, String)>,
    root_overflow: (String, String),
}

thread_local! {
    static LOCK: RefCell<Option<ScrollLock>> = const { RefCell::new(None) };
    static STACK: RefCell<Vec<(u64, bool)>> = const { RefCell::new(Vec::new()) };
    static REPAIR: RefCell<OverlayRepair> = const { RefCell::new(BTreeMap::new()) };
    static BEFORE_UPDATE: RefCell<OverlayBeforeUpdate> = const { RefCell::new(BTreeMap::new()) };
    static UPDATE_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static NEXT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn focus(el: &web_sys::HtmlElement) {
    let options = web_sys::FocusOptions::new();
    options.set_prevent_scroll(true);
    let _ = el.focus_with_options(&options);
}

fn lock(id: u64, scroll: bool) {
    STACK.with(|s| {
        let mut stack = s.borrow_mut();
        if let Some(entry) = stack.iter_mut().find(|(n, _)| *n == id) {
            entry.1 = scroll;
        } else {
            stack.push((id, scroll));
        }
    });
    if !scroll {
        release_scroll();
        return;
    }
    LOCK.with(|slot| {
        if slot.borrow().is_some() {
            return;
        }
        let Some(body) = document().body() else {
            return;
        };
        let Some(root) = document()
            .document_element()
            .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
        else {
            return;
        };
        let style = body.style();
        let x = window().scroll_x().unwrap_or(0.0);
        let y = window().scroll_y().unwrap_or(0.0);
        let saved = ScrollLock {
            x,
            y,
            body: ["position", "top", "left", "width", "overflow"]
                .into_iter()
                .map(|p| {
                    (
                        p,
                        style.get_property_value(p).unwrap_or_default(),
                        style.get_property_priority(p),
                    )
                })
                .collect(),
            root_overflow: (
                root.style()
                    .get_property_value("overflow")
                    .unwrap_or_default(),
                root.style().get_property_priority("overflow"),
            ),
        };
        for (p, v) in [
            ("position", "fixed".into()),
            ("top", format!("{}px", -y)),
            ("left", format!("{}px", -x)),
            ("width", "100%".into()),
            ("overflow", "visible".into()),
        ] {
            let _ = style.set_property(p, &v);
        }
        let _ = root.style().set_property("overflow", "hidden");
        *slot.borrow_mut() = Some(saved);
    });
}

fn unlock(id: u64) {
    STACK.with(|s| s.borrow_mut().retain(|(n, _)| *n != id));
    release_scroll();
}

fn release_scroll() {
    if STACK.with(|s| s.borrow().iter().any(|(_, locked)| *locked)) {
        return;
    }
    LOCK.with(|slot| {
        let Some(saved) = slot.borrow_mut().take() else {
            return;
        };
        if let Some(body) = document().body() {
            for (p, v, priority) in saved.body {
                let _ = body.style().set_property_with_priority(p, &v, &priority);
            }
        }
        if let Some(root) = document()
            .document_element()
            .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
        {
            let _ = root.style().set_property_with_priority(
                "overflow",
                &saved.root_overflow.0,
                &saved.root_overflow.1,
            );
            let behavior = root
                .style()
                .get_property_value("scroll-behavior")
                .unwrap_or_default();
            let priority = root.style().get_property_priority("scroll-behavior");
            let _ = root.style().set_property("scroll-behavior", "auto");
            window().scroll_to_with_x_and_y(saved.x, saved.y);
            let _ =
                root.style()
                    .set_property_with_priority("scroll-behavior", &behavior, &priority);
        }
    });
}

fn tab_stops(root: &web_sys::Element) -> Vec<web_sys::HtmlElement> {
    let Ok(nodes) = root.query_selector_all("button, input, select, textarea, a[href], area[href], summary, iframe, object, embed, audio[controls], video[controls], [contenteditable], [tabindex]") else { return Vec::new(); };
    let editable = |el: &web_sys::Element| {
        js_sys::Reflect::get(el, &"isContentEditable".into())
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    };
    let mut elements: Vec<_> = (0..nodes.length())
        .filter_map(|i| nodes.item(i)?.dyn_into::<web_sys::HtmlElement>().ok())
        .filter(|el| {
            if el.has_attribute("data-overlay-guard")
                || el.matches(":disabled").unwrap_or(false)
                || el.closest("[inert]").ok().flatten().is_some()
            {
                return false;
            }
            let rect = el.get_bounding_client_rect();
            if rect.width() <= 0.0 || rect.height() <= 0.0 {
                return false;
            }
            if window()
                .get_computed_style(el)
                .ok()
                .flatten()
                .is_some_and(|s| {
                    matches!(
                        s.get_property_value("visibility")
                            .unwrap_or_default()
                            .as_str(),
                        "hidden" | "collapse"
                    )
                })
            {
                return false;
            }
            if !el.has_attribute("tabindex") {
                if el.tag_name() == "SUMMARY" {
                    return el
                        .parent_element()
                        .filter(|p| p.tag_name() == "DETAILS")
                        .and_then(|p| p.query_selector(":scope > summary").ok().flatten())
                        .is_some_and(|first| js_sys::Object::is(first.as_ref(), el.as_ref()));
                }
                if editable(el.as_ref()) {
                    return !el.parent_element().is_some_and(|p| editable(&p));
                }
                if matches!(el.tag_name().as_str(), "VIDEO" | "AUDIO")
                    && el.has_attribute("controls")
                {
                    return true;
                }
            }
            el.tab_index() >= 0
        })
        .collect();
    elements.sort_by_key(tab_rank);
    elements
}

fn tab_rank(el: &web_sys::HtmlElement) -> i32 {
    if el.tab_index() > 0 {
        el.tab_index()
    } else {
        i32::MAX
    }
}

fn place_start_guard(root: &web_sys::Element, elements: &[web_sys::HtmlElement]) {
    if let Ok(Some(guard)) = root.query_selector("[data-overlay-guard='start']")
        && let Ok(guard) = guard.dyn_into::<web_sys::HtmlElement>()
    {
        guard.set_tab_index(
            elements
                .first()
                .filter(|el| el.tab_index() > 0)
                .map(|el| el.tab_index())
                .unwrap_or(0),
        );
    }
}

fn opening_target(root: &web_sys::Element) -> Option<web_sys::HtmlElement> {
    [
        ".sheet-close",
        "[data-probe='details-close']",
        ".btn.primary",
        ".viewer-btn.close",
        "button:not(.sheet-scrim):not(.details-scrim)",
    ]
    .into_iter()
    .find_map(|selector| root.query_selector(selector).ok().flatten())
    .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
}

fn top_overlay(id: u64) -> bool {
    STACK.with(|s| s.borrow().last().map(|(n, _)| *n) == Some(id))
}

#[derive(Clone)]
struct FocusTarget {
    element: web_sys::HtmlElement,
    path: Vec<String>,
    role: String,
}

impl FocusTarget {
    fn new(root: &web_sys::Element, element: web_sys::HtmlElement) -> Self {
        let mut path = Vec::new();
        let mut ancestor = Some(element.clone().unchecked_into::<web_sys::Element>());
        while let Some(el) = ancestor {
            if let Some(key) = el.get_attribute("data-focus-key") {
                path.push(key);
            }
            if el == *root {
                break;
            }
            ancestor = el.parent_element();
        }
        path.reverse();
        let role = element.get_attribute("data-focus-role").unwrap_or_else(|| {
            format!(
                "{}:{}:{}",
                element.tag_name(),
                element.get_attribute("type").unwrap_or_default(),
                element
                    .get_attribute("aria-label")
                    .or_else(|| element.get_attribute("data-probe"))
                    .unwrap_or_else(|| element.text_content().unwrap_or_default())
            )
        });
        Self {
            element,
            path,
            role,
        }
    }

    fn resolve(&self, current: &[FocusTarget]) -> Option<web_sys::HtmlElement> {
        current
            .iter()
            .find(|t| t.element == self.element)
            .or_else(|| {
                current
                    .iter()
                    .find(|t| t.path == self.path && t.role == self.role)
            })
            .map(|t| t.element.clone())
    }
}

#[derive(Clone, Default)]
struct FocusMemory {
    target: Option<FocusTarget>,
    order: Vec<FocusTarget>,
}

impl FocusMemory {
    fn remember(&mut self, root: &web_sys::Element, target: web_sys::HtmlElement) {
        self.target = Some(FocusTarget::new(root, target));
        self.order = tab_stops(root)
            .into_iter()
            .map(|el| FocusTarget::new(root, el))
            .collect();
    }

    fn destination(&self, root: &web_sys::Element) -> Option<web_sys::HtmlElement> {
        let current: Vec<_> = tab_stops(root)
            .into_iter()
            .map(|el| FocusTarget::new(root, el))
            .collect();
        if let Some(target) = &self.target {
            if let Some(el) = target.resolve(&current) {
                return Some(el);
            }
            if let Some(at) = self.order.iter().position(|t| t.element == target.element) {
                let neighbours: Vec<_> = self.order[at + 1..]
                    .iter()
                    .chain(self.order[..at].iter().rev())
                    .collect();
                for neighbour in neighbours
                    .iter()
                    .copied()
                    .filter(|t| t.role == target.role)
                    .chain(neighbours.iter().copied())
                {
                    if let Some(el) = neighbour.resolve(&current) {
                        return Some(el);
                    }
                }
            }
        }
        current.first().map(|t| t.element.clone())
    }
}

struct FocusUpdate {
    id: u64,
    before: FocusMemory,
}

pub(crate) fn reconcile_overlay_focus<T>(update: impl FnOnce() -> T) -> T {
    let id = UPDATE_ID.with(|n| {
        n.set(n.get() + 1);
        n.get()
    });
    let top = STACK.with(|s| s.borrow().last().map(|(id, _)| *id));
    let before = top.and_then(|id| BEFORE_UPDATE.with(|all| all.borrow().get(&id).cloned()));
    if let Some(before) = before {
        before(id);
    }
    update()
}

fn touched_focus(records: &js_sys::Array, focused: &web_sys::HtmlElement) -> bool {
    records.iter().any(|record| {
        let get = |key: &str| js_sys::Reflect::get(&record, &key.into()).ok();
        if get("type").and_then(|v| v.as_string()).as_deref() == Some("attributes") {
            return get("target")
                .and_then(|v| v.dyn_into::<web_sys::Node>().ok())
                .is_some_and(|node| node.contains(Some(focused.as_ref())));
        }
        get("removedNodes")
            .and_then(|v| v.dyn_into::<web_sys::NodeList>().ok())
            .is_some_and(|nodes| {
                (0..nodes.length()).any(|i| {
                    nodes
                        .item(i)
                        .is_some_and(|node| node.contains(Some(focused.as_ref())))
                })
            })
    })
}

fn repair_top_focus() {
    let top = STACK.with(|s| s.borrow().last().map(|(id, _)| *id));
    let repair = top.and_then(|id| REPAIR.with(|r| r.borrow().get(&id).cloned()));
    if let Some(repair) = repair {
        repair();
    }
}

#[component]
pub fn OverlayPortal(
    children: ChildrenFn,
    #[prop(optional)] on_close: Option<Callback<()>>,
    #[prop(optional)] on_retire: Option<Callback<()>>,
    #[prop(default = true.into(), into)] trap_focus: Signal<bool>,
    #[prop(default = true.into(), into)] lock_scroll: Signal<bool>,
) -> impl IntoView {
    let children = StoredValue::new(children);
    let retired = RwSignal::new(false);
    let page = crate::active_page();
    crate::owned::listen(&window(), crate::PAGE_EVENT, move || {
        if !crate::owns_page(page) {
            retired.set(true);
            if let Some(retire) = on_retire {
                retire.run(());
            }
            if let Some(close) = on_close {
                close.run(());
            }
        }
    });
    view! {
        <Show when=move || !retired.get()>
            <OverlaySurface on_close=on_close trap_focus=trap_focus lock_scroll=lock_scroll>
                {children.with_value(|f| f())}
            </OverlaySurface>
        </Show>
    }
}

#[component]
fn OverlaySurface(
    children: ChildrenFn,
    on_close: Option<Callback<()>>,
    trap_focus: Signal<bool>,
    lock_scroll: Signal<bool>,
) -> impl IntoView {
    let page = crate::active_page();
    let id = NEXT.with(|n| {
        n.set(n.get() + 1);
        n.get()
    });
    let previous = StoredValue::new_local(
        document()
            .active_element()
            .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok()),
    );
    let node = NodeRef::<leptos::html::Div>::new();
    lock(id, lock_scroll.get_untracked());
    Effect::new(move |_| lock(id, lock_scroll.get()));
    let backwards = StoredValue::new(false);
    let last_focus = StoredValue::new_local(None::<web_sys::HtmlElement>);
    let preparing_reverse = StoredValue::new(false);
    let memory = Rc::new(RefCell::new(FocusMemory::default()));
    let repair: Rc<dyn Fn()> = {
        let memory = memory.clone();
        Rc::new(move || {
            if !trap_focus.get_untracked() || !top_overlay(id) || preparing_reverse.get_value() {
                return;
            }
            let Some(root) = node.get_untracked() else {
                return;
            };
            if let Some(active) = document()
                .active_element()
                .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
                && root.contains(Some(active.as_ref()))
                && !active.has_attribute("data-overlay-guard")
            {
                memory.borrow_mut().remember(root.as_ref(), active);
                return;
            }
            let destination = memory.borrow().destination(root.as_ref());
            if let Some(el) = destination {
                focus(&el);
            } else if let Ok(Some(dialog)) = root.query_selector("[role='dialog']")
                && let Ok(dialog) = dialog.dyn_into::<web_sys::HtmlElement>()
            {
                let _ = dialog.set_attribute("tabindex", "-1");
                focus(&dialog);
            }
        })
    };
    REPAIR.with(|r| {
        r.borrow_mut().insert(id, repair.clone());
    });
    let pending = Rc::new(RefCell::new(None::<FocusUpdate>));
    let capture = {
        let pending = pending.clone();
        Rc::new(move |update_id: u64| {
            pending.borrow_mut().take();
            if !trap_focus.get_untracked()
                || !top_overlay(id)
                || !document().has_focus().unwrap_or(false)
            {
                return;
            }
            let Some(root) = node.get_untracked() else {
                return;
            };
            let Some(active) = document()
                .active_element()
                .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
            else {
                return;
            };
            if !root.contains(Some(active.as_ref())) || active.has_attribute("data-overlay-guard") {
                return;
            }
            let mut before = FocusMemory::default();
            before.remember(root.as_ref(), active);
            *pending.borrow_mut() = Some(FocusUpdate {
                id: update_id,
                before,
            });
            let pending = pending.clone();
            let expire = Closure::once_into_js(move || {
                let same = pending.borrow().as_ref().is_some_and(|p| p.id == update_id);
                if same {
                    pending.borrow_mut().take();
                }
            });
            let _ = window().request_animation_frame(expire.unchecked_ref());
        })
    };
    BEFORE_UPDATE.with(|all| {
        all.borrow_mut().insert(id, capture);
    });
    let observer = StoredValue::new_local(
        None::<(
            web_sys::MutationObserver,
            Closure<dyn Fn(js_sys::Array, web_sys::MutationObserver)>,
        )>,
    );
    let pending_mutation = pending.clone();
    Effect::new(move |_| {
        let Some(root) = node.get() else {
            return;
        };
        let pending = pending_mutation.clone();
        let observed_root = root.clone();
        let callback =
            Closure::<dyn Fn(js_sys::Array, web_sys::MutationObserver)>::new(move |records, _| {
                if !trap_focus.get_untracked()
                    || !top_overlay(id)
                    || preparing_reverse.get_value()
                    || !document().has_focus().unwrap_or(false)
                {
                    return;
                }
                let cleared = document().active_element().is_none_or(|active| {
                    !active.is_connected()
                        || document()
                            .body()
                            .is_some_and(|body| js_sys::Object::is(active.as_ref(), body.as_ref()))
                });
                if !cleared {
                    return;
                }
                let eligible = pending.borrow().as_ref().is_some_and(|update| {
                    update
                        .before
                        .target
                        .as_ref()
                        .is_some_and(|target| touched_focus(&records, &target.element))
                });
                if !eligible {
                    return;
                }
                let Some(update) = pending.borrow_mut().take() else {
                    return;
                };
                if let Some(destination) = update.before.destination(observed_root.as_ref()) {
                    focus(&destination);
                } else if let Ok(Some(dialog)) = observed_root.query_selector("[role='dialog']")
                    && let Ok(dialog) = dialog.dyn_into::<web_sys::HtmlElement>()
                {
                    let _ = dialog.set_attribute("tabindex", "-1");
                    focus(&dialog);
                }
            });
        if let Ok(observer_value) =
            web_sys::MutationObserver::new(callback.as_ref().unchecked_ref())
        {
            let options = web_sys::MutationObserverInit::new();
            options.set_child_list(true);
            options.set_subtree(true);
            options.set_attributes(true);
            options.set_attribute_filter(&js_sys::Array::of4(
                &"disabled".into(),
                &"hidden".into(),
                &"inert".into(),
                &"aria-hidden".into(),
            ));
            let _ = observer_value.observe_with_options(root.as_ref(), &options);
            observer.set_value(Some((observer_value, callback)));
        }
    });
    let intent_pending = pending.clone();
    let intent = Closure::<dyn Fn(web_sys::Event)>::new(move |_| {
        intent_pending.borrow_mut().take();
    });
    for event in ["pointerdown", "keydown", "focusin"] {
        let _ = window().add_event_listener_with_callback_and_bool(
            event,
            intent.as_ref().unchecked_ref(),
            true,
        );
    }
    let intent = StoredValue::new_local(Some(intent));
    let keys = window_event_listener(leptos::ev::keydown, move |e| {
        if !top_overlay(id) {
            return;
        }
        if e.key() == "Escape" && !e.default_prevented() {
            if let Some(close) = on_close {
                e.prevent_default();
                close.run(());
            }
        } else if e.key() == "Tab"
            && trap_focus.get_untracked()
            && !e.default_prevented()
            && !e.ctrl_key()
            && !e.alt_key()
            && !e.meta_key()
        {
            backwards.set_value(e.shift_key());
            if let Some(root) = node.get_untracked() {
                let stops = tab_stops(root.as_ref());
                place_start_guard(root.as_ref(), &stops);
                if e.shift_key()
                    && let Some(first) = stops.first()
                {
                    let at_first = document()
                        .active_element()
                        .is_some_and(|el| js_sys::Object::is(el.as_ref(), first.as_ref()));
                    let scope = first
                        .matches("video[controls], audio[controls], iframe, object, embed")
                        .unwrap_or(false);
                    if at_first
                        && !scope
                        && let Ok(Some(end)) = root.query_selector("[data-overlay-guard='end']")
                        && let Ok(end) = end.dyn_into::<web_sys::HtmlElement>()
                    {
                        preparing_reverse.set_value(true);
                        let _ = end.focus();
                        preparing_reverse.set_value(false);
                    }
                }
            }
        }
    });
    let focus_memory = memory.clone();
    let focus_pending = pending.clone();
    let containment = Closure::<dyn Fn(web_sys::FocusEvent)>::new(move |e: web_sys::FocusEvent| {
        if !trap_focus.get_untracked() || !top_overlay(id) || preparing_reverse.get_value() {
            return;
        }
        let Some(root) = node.get_untracked() else {
            return;
        };
        let Some(target) = e
            .target()
            .and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok())
        else {
            return;
        };
        focus_pending.borrow_mut().take();
        let edge = target.get_attribute("data-overlay-guard");
        let elements = tab_stops(root.as_ref());
        place_start_guard(root.as_ref(), &elements);
        if edge.is_none() && root.contains(Some(target.as_ref())) {
            focus_memory
                .borrow_mut()
                .remember(root.as_ref(), target.clone());
            last_focus.set_value(Some(target));
            return;
        }
        let destination = match edge.as_deref() {
            Some("start") => elements.last(),
            Some("end") => elements.first(),
            _ => {
                let last = last_focus.get_value();
                let reverse = last
                    .as_ref()
                    .map(|last| {
                        let (a, b) = (tab_rank(last), tab_rank(&target));
                        if a != b {
                            b < a
                        } else {
                            last.compare_document_position(target.as_ref())
                                & web_sys::Node::DOCUMENT_POSITION_PRECEDING
                                != 0
                        }
                    })
                    .unwrap_or_else(|| backwards.get_value());
                let at = last.and_then(|last| elements.iter().position(|el| *el == last));
                at.and_then(|at| {
                    let next = if reverse {
                        (at + elements.len() - 1) % elements.len()
                    } else {
                        (at + 1) % elements.len()
                    };
                    elements.get(next)
                })
                .or_else(|| {
                    if reverse {
                        elements.last()
                    } else {
                        elements.first()
                    }
                })
            }
        };
        if let Some(el) = destination {
            let _ = el.focus();
        } else if let Ok(Some(dialog)) = root.query_selector("[role='dialog']")
            && let Ok(dialog) = dialog.dyn_into::<web_sys::HtmlElement>()
        {
            let _ = dialog.set_attribute("tabindex", "-1");
            focus(&dialog);
        }
    });
    let _ =
        window().add_event_listener_with_callback("focusin", containment.as_ref().unchecked_ref());
    let containment = StoredValue::new_local(Some(containment));
    Effect::new(move |_| {
        if let Some(node) = node.get() {
            if !top_overlay(id) {
                return;
            }
            place_start_guard(node.as_ref(), &tab_stops(node.as_ref()));
            if let Some(el) = opening_target(node.as_ref()) {
                focus(&el);
            }
        }
    });
    Effect::new(move |previous: Option<bool>| {
        let trap = trap_focus.get();
        if previous.is_some_and(|was| was != trap) {
            let settle = Closure::once_into_js(move || {
                let Some(root) = node.get_untracked() else {
                    return;
                };
                if !top_overlay(id) || !root.is_connected() {
                    return;
                }
                let active = document().active_element();
                let inside = active
                    .as_ref()
                    .is_some_and(|el| root.contains(Some(el.as_ref())));
                let held = inside
                    && active.as_ref().is_some_and(|el| {
                        !el.has_attribute("data-overlay-guard")
                            && el.get_bounding_client_rect().width() > 0.0
                    });
                let lost = active.as_ref().is_none_or(|el| {
                    !el.is_connected()
                        || document()
                            .body()
                            .is_some_and(|body| js_sys::Object::is(el.as_ref(), body.as_ref()))
                });
                if held || (!trap && !inside && !lost) {
                    return;
                }
                if trap {
                    place_start_guard(root.as_ref(), &tab_stops(root.as_ref()));
                }
                if let Some(el) = opening_target(root.as_ref()) {
                    focus(&el);
                }
            });
            let _ = window().request_animation_frame(settle.unchecked_ref());
        }
        trap
    });
    let cleanup_pending = StoredValue::new_local(pending);
    on_cleanup(move || {
        keys.remove();
        if let Some(Some(handler)) = intent.try_update_value(|h| h.take()) {
            for event in ["pointerdown", "keydown", "focusin"] {
                let _ = window().remove_event_listener_with_callback_and_bool(
                    event,
                    handler.as_ref().unchecked_ref(),
                    true,
                );
            }
        }
        if let Some(pending) = cleanup_pending.try_get_value() {
            pending.borrow_mut().take();
        }
        BEFORE_UPDATE.with(|all| {
            all.borrow_mut().remove(&id);
        });
        if let Some(Some((observer, _callback))) = observer.try_update_value(|o| o.take()) {
            observer.disconnect();
        }
        REPAIR.with(|r| {
            r.borrow_mut().remove(&id);
        });
        if let Some(Some(handler)) = containment.try_update_value(|h| h.take()) {
            let _ = window()
                .remove_event_listener_with_callback("focusin", handler.as_ref().unchecked_ref());
        }
        let was_top = top_overlay(id);
        unlock(id);
        if was_top {
            if let Some(Some(el)) = previous.try_get_value() {
                if crate::owns_page(page)
                    && el.is_connected()
                    && el.get_bounding_client_rect().width() > 0.0
                {
                    focus(&el);
                } else if let Ok(links) = document().query_selector_all("a[aria-current='page']")
                    && let Some(link) = (0..links.length())
                        .filter_map(|n| links.item(n)?.dyn_into::<web_sys::HtmlElement>().ok())
                        .find(|link| link.get_bounding_client_rect().width() > 0.0)
                {
                    focus(&link);
                }
            }
            repair_top_focus();
        }
    });
    view! {
        <Portal><div class="overlay-root" style:z-index=(70 + id).to_string() node_ref=node>
            <Show when=move || trap_focus.get()><span class="overlay-focus-guard" tabindex="0" aria-hidden="true" data-overlay-guard="start"></span></Show>
            {children()}
            <Show when=move || trap_focus.get()><span class="overlay-focus-guard" tabindex="0" aria-hidden="true" data-overlay-guard="end"></span></Show>
        </div></Portal>
    }
}
