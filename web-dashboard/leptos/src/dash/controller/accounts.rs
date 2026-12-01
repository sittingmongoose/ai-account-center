//! Browser effects for the Accounts & Settings reducer.

use super::*;
use crate::accounts::{
    controller::Effect,
    view::{self, Clock, Ctx},
};

impl Dashboard {
    pub(super) fn accounts(&self, name: &'static str, arg: Value) {
        {
            let mut state = self.0.state.borrow_mut();
            if state.stopped {
                return;
            }
            state.accounts_queue.push_back((name, arg));
            if state.accounts_running {
                return;
            }
            state.accounts_running = true;
        }
        let dashboard = self.clone();
        spawn(async move {
            loop {
                let next = {
                    let mut state = dashboard.0.state.borrow_mut();
                    let next = state.accounts_queue.pop_front();
                    if next.is_none() {
                        state.accounts_running = false;
                    }
                    next
                };
                let Some((name, arg)) = next else {
                    return;
                };
                dashboard
                    .run_effects(dashboard.accounts_command(name, arg))
                    .await;
            }
        });
    }

    fn accounts_command(&self, name: &str, arg: Value) -> Vec<Effect> {
        let zone = self.zone();
        let mut arg = arg.as_object().cloned().unwrap_or_default();
        arg.insert("now".into(), json!(now()));
        arg.insert("zone".into(), zone.into());
        self.0
            .state
            .borrow_mut()
            .accounts
            .command(name, &Value::Object(arg))
    }

    async fn run_effects(&self, effects: Vec<Effect>) {
        let mut work = vec![effects.into_iter()];
        while let Some(next) = work.last_mut() {
            if self.stopped() {
                return;
            }
            let Some(effect) = next.next() else {
                work.pop();
                continue;
            };
            let follow = match effect {
                Effect::Call { id, request } => {
                    let response = self
                        .send(request.method, &request.path, request.body, &[])
                        .await;
                    if self.stopped() {
                        return;
                    }
                    let answer = match response {
                        Ok((status, payload)) => {
                            json!({"id":id,"ok":true,"status":status,"payload":payload})
                        }
                        Err(error) => {
                            json!({"id":id,"ok":false,"status":error.status,"payload":error.payload,"network":error.network})
                        }
                    };
                    self.accounts_command("answer", answer)
                }
                Effect::Toast {
                    kind,
                    title,
                    body,
                    ms,
                } => {
                    self.toast(kind, &title, &body, ms);
                    Vec::new()
                }
                Effect::Changed => {
                    self.render_accounts();
                    Vec::new()
                }
                Effect::SetData(data) => {
                    let restart = {
                        let mut state = self.0.state.borrow_mut();
                        state.generation += 1;
                        state.data = data;
                        state.refreshing
                    };
                    self.render();
                    if restart {
                        let this = self.clone();
                        spawn(async move {
                            this.refresh(false, true).await;
                        });
                    }
                    Vec::new()
                }
                Effect::Strength(view) => {
                    self.emit("accounts-strength", view.to_string());
                    Vec::new()
                }
                Effect::Copy { text, .. } => {
                    let ok = copy(self, &text).await;
                    if self.stopped() {
                        return;
                    }
                    self.accounts_command("copied", json!({"ok":ok}))
                }
                Effect::Open(url) => {
                    let _ =
                        window().open_with_url_and_target_and_features(&url, "_blank", "noopener");
                    Vec::new()
                }
                Effect::Reload => {
                    self.refresh(true, false).await;
                    if self.stopped() {
                        return;
                    }
                    self.accounts_command("loadRegistry", Value::Null)
                }
                Effect::Schedule { provider, ms } => {
                    self.cancel_account_timer(&provider);
                    let key = provider.clone();
                    if let Some(timer) = self.after(ms, move |d| {
                        d.0.state.borrow_mut().accounts_timers.remove(&key);
                        d.accounts("timer", json!({"provider":key}));
                    }) {
                        self.0
                            .state
                            .borrow_mut()
                            .accounts_timers
                            .insert(provider, timer);
                    }
                    Vec::new()
                }
                Effect::Cancel { provider } => {
                    self.cancel_account_timer(&provider);
                    Vec::new()
                }
                Effect::NetworkChanged(network) => {
                    {
                        let mut state = self.0.state.borrow_mut();
                        if let Some(check) = state.check.as_object_mut()
                            && let Some(trust) = network["trustLocalNetwork"].as_bool()
                        {
                            check.insert("trustedLocalNetwork".into(), trust.into());
                            if network["connection"].is_object() {
                                check.insert("connection".into(), network["connection"].clone());
                            }
                        }
                    }
                    self.refresh_auth_check().await;
                    if self.stopped() {
                        return;
                    }
                    self.accounts_command("networked", Value::Null)
                }
                Effect::StorageRemove => {
                    store(accounts_core::LEGACY_HIDDEN_KEY, None);
                    Vec::new()
                }
                Effect::SetZone(zone) => {
                    self.set_zone(&zone).await;
                    Vec::new()
                }
                Effect::Later { kind, ms } => {
                    let id = {
                        let mut state = self.0.state.borrow_mut();
                        state.next_timer += 1;
                        state.next_timer
                    };
                    if let Some(timer) = self.after(ms, move |d| {
                        d.0.state.borrow_mut().later.remove(&id);
                        d.accounts("later", json!({"kind":kind}));
                    }) {
                        self.0.state.borrow_mut().later.insert(id, timer);
                    }
                    Vec::new()
                }
            };
            if !follow.is_empty() {
                work.push(follow.into_iter());
            }
        }
    }

    fn cancel_account_timer(&self, provider: &str) {
        if let Some(timer) = self.0.state.borrow_mut().accounts_timers.remove(provider) {
            timer.clear();
        }
    }

    pub(super) fn render_accounts(&self) {
        let hours = {
            let state = self.0.state.borrow();
            if state.stopped
                || state.page != Page::Accounts
                || (state.data.is_null() && state.check["accessMode"] != "open")
            {
                return;
            }
            state.accounts.state.signin["session"]["sessionTimeoutHours"].clone()
        };
        self.learn_lifetime(&hours);
        let zone = self.zone();
        let install = self.install_row();
        let state = self.0.state.borrow();
        let model = &state.accounts.state;
        let ctx = Ctx {
            now: now(),
            zone,
            profiles: state.profiles.clone(),
            platform: self.0.platform.into(),
            antigravity_inventory: state.antigravity.clone(),
            refresh_seconds: Some(state.seconds),
            refresh_known: state.interval_known,
            update_job: state.update_job.clone(),
            username: self.0.username.clone(),
            host: self.0.host.clone(),
            origin: self.0.origin.clone(),
            transport: match self.0.transport {
                Transport::Https => "https",
                Transport::Loopback => "loopback",
                Transport::Http => "http",
            }
            .into(),
            session_hours: state.session_hours as f64,
            signed_in_at: stored(SESSION_KEY)
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|t| t.is_finite() && *t > 0.0),
            server_version: text(&state.data["server"], "version").into(),
            registry: model.registry.clone(),
            flows: model.flows.clone(),
            lines: model.lines.clone(),
            busy_act: model.busy_act.clone(),
            vis_pending: model.vis_pending.clone(),
            check: state.check.clone(),
            signin: model.signin.clone(),
            prefs: model.prefs.clone(),
            open_progress: opens::progress(&state.opens, &state.profiles),
            install: install.into(),
        };
        let clock = Clock::browser(ctx.now, &ctx.zone);
        let empty = json!({"accounts":[],"providers":[]});
        let data = if state.data.is_null() {
            &empty
        } else {
            &state.data
        };
        let view = view::view(data, &ctx, &clock);
        drop(state);
        let mut value = serde_json::to_value(view).expect("Accounts view");
        if e2e() {
            value["builtBy"] = "runtime".into();
        }
        self.push("accounts", value.to_string());
    }
}

async fn copy(dashboard: &Dashboard, text: &str) -> bool {
    let navigator = window().navigator();
    if let Ok(clipboard) = js_sys::Reflect::get(navigator.as_ref(), &"clipboard".into())
        && let Some(promise) = call_js(&clipboard, "writeText", &[text.into()])
            .and_then(|v| v.dyn_into::<js_sys::Promise>().ok())
        && JsFuture::from(promise).await.is_ok()
    {
        return true;
    }
    if dashboard.stopped() {
        return false;
    }
    let doc = document();
    let Some(field) = doc
        .create_element("textarea")
        .ok()
        .and_then(|el| el.dyn_into::<web_sys::HtmlTextAreaElement>().ok())
    else {
        return false;
    };
    field.set_value(text);
    field.set_read_only(true);
    let _ = field.set_attribute("style", "position:fixed;opacity:0");
    if doc
        .body()
        .and_then(|body| body.append_child(&field).ok())
        .is_none()
    {
        return false;
    }
    field.select();
    let copied = call_js(doc.as_ref(), "execCommand", &["copy".into()]).and_then(|v| v.as_bool())
        == Some(true);
    field.remove();
    copied
}
