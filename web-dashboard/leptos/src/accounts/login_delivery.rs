use crate::api::{FetchError, send};
use aac_api::login_delivery::{
    DELIVERY_VIEW_VERSION, DeliveredLogin, DeliveryAccount, DeliveryReceipt, DeliveryView,
    ProfileUse,
};
use leptos::prelude::*;
use serde_json::json;

pub(crate) const PATH: &str = "/api/accounts/logins/delivery";

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Form {
    pub login_id: Option<String>,
    pub shown: Vec<(String, String)>,
    pub kind: String,
    pub provider: String,
    pub account: String,
    pub secret: String,
    pub expires_on: String,
    pub computers: Vec<String>,
    pub blocked: Vec<(String, String)>,
}

impl std::fmt::Debug for Form {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Form")
            .field("login_id", &self.login_id)
            .field("kind", &self.kind)
            .field("account", &self.account)
            .field(
                "secret",
                &if self.secret.is_empty() {
                    ""
                } else {
                    "<redacted>"
                },
            )
            .field("computers", &self.computers)
            .finish()
    }
}

fn targets(list: &[(String, String)]) -> serde_json::Value {
    serde_json::Value::Array(
        list.iter()
            .map(|(c, e)| json!({"computer": c, "expect": e}))
            .collect(),
    )
}

pub(crate) fn computer_blocked(c: &aac_api::login_delivery::DeliveryComputer) -> Option<String> {
    match c.state.as_str() {
        "enrolled" => None,
        "new" => Some("check computers first".into()),
        "other" => Some("another computer answered".into()),
        "other-os" => Some("another operating system answered".into()),
        "taken" => Some(format!("answers as {}, another computer's", c.host)),
        _ => Some("not known".into()),
    }
}

fn holder_blocked(state: &str) -> Option<&'static str> {
    match state {
        "ok" | "differs" | "other-end" | "backup-only" => None,
        "unreadable" => Some("its file cannot be read: fix it, then check computers"),
        "other-account" => Some("another account is there"),
        "wrong-computer" => Some("another computer answered"),
        _ => Some("not read at the last check: check computers first"),
    }
}

impl Form {
    pub(crate) fn new_login(computers: &[aac_api::login_delivery::DeliveryComputer]) -> Self {
        Self {
            kind: "claude-token".into(),
            blocked: computers
                .iter()
                .filter_map(|c| computer_blocked(c).map(|r| (c.id.clone(), r)))
                .collect(),
            ..Self::default()
        }
    }

    pub(crate) fn replacing(
        login: &DeliveredLogin,
        computers: &[aac_api::login_delivery::DeliveryComputer],
    ) -> Self {
        let mut blocked: Vec<(String, String)> = computers
            .iter()
            .filter_map(|c| computer_blocked(c).map(|r| (c.id.clone(), r)))
            .collect();
        for h in &login.holders {
            if let Some(reason) = holder_blocked(&h.state)
                && !blocked.iter().any(|(c, _)| c == &h.computer)
            {
                blocked.push((h.computer.clone(), reason.into()));
            }
        }
        let shown: Vec<(String, String)> = login
            .holders
            .iter()
            .filter(|h| holder_blocked(&h.state).is_none() && !h.fingerprint.is_empty())
            .map(|h| (h.computer.clone(), h.fingerprint.clone()))
            .collect();
        let computers = shown
            .iter()
            .filter(|(c, _)| !blocked.iter().any(|(b, _)| b == c))
            .map(|(c, _)| c.clone())
            .collect();
        Self {
            login_id: Some(login.login_id.clone()),
            shown,
            kind: login.kind.clone(),
            provider: login.provider.clone(),
            account: login.account.clone(),
            computers,
            blocked,
            ..Self::default()
        }
    }

    pub(crate) fn ready_for(&self, accounts: &[DeliveryAccount]) -> bool {
        self.ready() && !marked_never(accounts, &self.account)
    }

    pub(crate) fn ready(&self) -> bool {
        !self.kind.is_empty()
            && !self.account.is_empty()
            && !self.provider.is_empty()
            && (8..=512).contains(&self.secret.trim().len())
            && !self.computers.is_empty()
            && !self
                .computers
                .iter()
                .any(|c| self.blocked.iter().any(|(b, _)| b == c))
    }

    pub(crate) fn expects(&self) -> Vec<(String, String)> {
        self.computers
            .iter()
            .map(|c| {
                let shown = self
                    .shown
                    .iter()
                    .find(|(id, _)| id == c)
                    .map(|(_, fp)| fp.clone());
                (c.clone(), shown.unwrap_or_else(|| "absent".into()))
            })
            .collect()
    }

    pub(crate) fn take_body(&mut self) -> String {
        let secret = std::mem::take(&mut self.secret);
        let confirm = if self.login_id.is_some() {
            "replace"
        } else {
            "deliver"
        };
        json!({
            "loginId": self.login_id,
            "kind": self.kind,
            "provider": self.provider,
            "account": self.account,
            "secret": secret.trim(),
            "expiresOn": (!self.expires_on.is_empty()).then_some(&self.expires_on),
            "targets": targets(&self.expects()),
            "confirm": confirm,
        })
        .to_string()
    }
}

pub(crate) fn writable(computers: &[aac_api::login_delivery::DeliveryComputer]) -> Vec<String> {
    computers
        .iter()
        .filter(|c| c.state == "enrolled")
        .map(|c| c.id.clone())
        .collect()
}

pub(crate) fn copy_body(login: &DeliveredLogin, computers: &[String]) -> Option<String> {
    if login.fingerprint.is_empty() {
        return None;
    }
    let from = login
        .holders
        .iter()
        .find(|h| h.state == "ok" && computers.contains(&h.computer))?;
    let to = missing(login, computers);
    (!to.is_empty()).then(|| {
        json!({"loginId": login.login_id,
            "from": {"computer": from.computer, "fingerprint": from.fingerprint},
            "to": targets(&to), "confirm": "copy"})
        .to_string()
    })
}

pub(crate) const REMOVE_CONFIRM: &str = "Remove this login from every computer where its value is shown. An unreadable file or another value there is left alone. Removing does not revoke it: if it may have leaked, revoke it at the provider too.";

pub(crate) fn remove_body(login: &DeliveredLogin, computers: &[String]) -> Option<String> {
    let list: Vec<(String, String)> = login
        .holders
        .iter()
        .filter(|h| {
            matches!(
                h.state.as_str(),
                "ok" | "differs" | "other-end" | "backup-only"
            ) && !h.fingerprint.is_empty()
                && computers.contains(&h.computer)
        })
        .map(|h| (h.computer.clone(), h.fingerprint.clone()))
        .collect();
    (!list.is_empty()).then(|| {
        json!({"loginId": login.login_id, "targets": targets(&list), "confirm": "remove"})
            .to_string()
    })
}

pub(crate) fn missing(login: &DeliveredLogin, computers: &[String]) -> Vec<(String, String)> {
    computers
        .iter()
        .filter_map(|c| match login.holders.iter().find(|h| &h.computer == c) {
            None => Some((c.clone(), "absent".to_owned())),
            Some(h)
                if matches!(h.state.as_str(), "differs" | "other-end" | "backup-only")
                    && !h.fingerprint.is_empty() =>
            {
                Some((c.clone(), h.fingerprint.clone()))
            }
            Some(_) => None,
        })
        .collect()
}

pub(crate) fn short(fp: &str) -> &str {
    fp.strip_prefix("sha256:")
        .and_then(|h| h.get(..8))
        .unwrap_or(fp)
}

pub(crate) fn holders_line(login: &DeliveredLogin, labels: &[(String, String)]) -> String {
    if login.holders.is_empty() {
        return "On no computer".into();
    }
    login
        .holders
        .iter()
        .map(|h| {
            let name = labels
                .iter()
                .find(|(id, _)| id == &h.computer)
                .map_or(h.computer.as_str(), |(_, label)| label.as_str());
            let state = match h.state.as_str() {
                "ok" => "ok".to_owned(),
                "differs" => format!("other value {}", short(&h.fingerprint)),
                "other-end" => "same value, other end date".into(),
                "backup-only" => "older backup only".into(),
                "unchecked" => "not checked".into(),
                "unreadable" => "unreadable file".into(),
                "other-account" => "another account".into(),
                "wrong-computer" => "another computer answered".into(),
                _ => "unknown".into(),
            };
            format!("{name} {state}")
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(crate) fn receipt_lines(receipt: &DeliveryReceipt, labels: &[(String, String)]) -> Vec<String> {
    receipt
        .results
        .iter()
        .map(|r| {
            let (computer, profile) = r
                .computer
                .split_once(':')
                .map_or((r.computer.as_str(), None), |(c, p)| (c, Some(p)));
            let name = labels
                .iter()
                .find(|(id, _)| id == computer)
                .map_or(computer, |(_, label)| label.as_str());
            match profile {
                Some(profile) => format!("{name} · {profile}: {}", r.text),
                None => format!("{name}: {}", r.text),
            }
        })
        .collect()
}

fn holder_for_use<'a>(
    login: &'a DeliveredLogin,
    computer: &str,
) -> Option<&'a aac_api::login_delivery::LoginHolder> {
    login.holders.iter().find(|h| {
        h.computer == computer
            && matches!(
                h.state.as_str(),
                "ok" | "differs" | "other-end" | "backup-only"
            )
    })
}

pub(crate) fn profile_uses(
    login: &DeliveredLogin,
    computer: &aac_api::login_delivery::DeliveryComputer,
) -> Vec<ProfileUse> {
    if login.kind != "claude-token" || computer.state != "enrolled" {
        return vec![];
    }
    let Some(holder) = holder_for_use(login, &computer.id) else {
        return vec![];
    };
    if holder.state != "ok" && holder.profiles.is_empty() {
        return vec![];
    }
    let mut uses: Vec<ProfileUse> = computer
        .profiles
        .iter()
        .map(|name| ProfileUse {
            name: name.clone(),
            state: holder
                .profiles
                .iter()
                .find(|p| &p.name == name)
                .map_or_else(|| "not-applied".to_owned(), |p| p.state.clone()),
        })
        .collect();
    for p in &holder.profiles {
        if !uses.iter().any(|u| u.name == p.name) {
            uses.push(p.clone());
        }
    }
    uses
}

pub(crate) fn use_word(state: &str) -> &'static str {
    match state {
        "applied" => "uses it",
        "not-applied" => "not using it",
        "other-token" => "uses another token",
        "unreadable" => "settings not readable",
        _ => "not known",
    }
}

pub(crate) fn holder_use_word(holder_state: &str, state: &str) -> &'static str {
    if state == "not-applied" && holder_state != "ok" {
        "not using it (replace first)"
    } else {
        use_word(state)
    }
}

pub(crate) fn use_action(state: &str, never_deliver: bool) -> Option<&'static str> {
    match state {
        "not-applied" if !never_deliver => Some("apply"),
        "applied" => Some("unapply"),
        _ => None,
    }
}

pub(crate) fn use_body(
    login: &DeliveredLogin,
    computer: &str,
    profile: &str,
    confirm: &str,
) -> Option<String> {
    if login.kind != "claude-token" {
        return None;
    }
    let holder = holder_for_use(login, computer)?;
    let allowed = match confirm {
        "apply" => {
            holder.state == "ok"
                && !login.fingerprint.is_empty()
                && holder.fingerprint == login.fingerprint
        }
        "unapply" => !holder.fingerprint.is_empty(),
        _ => false,
    };
    allowed.then(|| {
        json!({
            "loginId": login.login_id,
            "computer": computer,
            "fingerprint": holder.fingerprint,
            "profiles": [profile],
            "confirm": confirm,
        })
        .to_string()
    })
}

pub(crate) fn use_confirmation(
    login: &DeliveredLogin,
    computer: &str,
    computer_label: &str,
    profile: &str,
    confirm: &str,
) -> Option<(String, String)> {
    let body = use_body(login, computer, profile, confirm)?;
    let fp = holder_for_use(login, computer)?.fingerprint.as_str();
    Some((body, use_text(confirm, fp, profile, computer_label)))
}

pub(crate) fn never_offered(accounts: &[DeliveryAccount]) -> bool {
    !accounts.is_empty()
}

pub(crate) fn account_never(account: &DeliveryAccount) -> bool {
    account.never_deliver || account.never_deliver_fixed
}

pub(crate) fn marked_never(accounts: &[DeliveryAccount], id: &str) -> bool {
    !id.is_empty() && accounts.iter().any(|a| account_never(a) && a.id == id)
}

pub(crate) const NEVER_REFUSED: &str =
    "This account is now marked never deliver. Nothing was sent.";

pub(crate) fn never_body(account: &str, never: bool) -> String {
    json!({"account": account, "neverDeliver": never, "confirm": "never-deliver"}).to_string()
}

pub(crate) fn never_text(label: &str, never: bool) -> String {
    if never {
        format!(
            "Never deliver logins for {label}. Delivering, replacing and copying are then refused for it. Copies already delivered stay until you remove them."
        )
    } else {
        format!("Allow delivery for {label} again. Nothing is written until you deliver a login.")
    }
}

pub(crate) fn never_fixed(account: &DeliveryAccount) -> bool {
    account.never_deliver_fixed
}

pub(crate) fn never_allow_offered(fixed: bool, fixed_known: bool) -> bool {
    fixed_known && !fixed
}

pub(crate) fn use_text(confirm: &str, fp: &str, profile: &str, computer: &str) -> String {
    if confirm == "apply" {
        format!(
            "Use this Claude token ({}) on the profile {profile} on {computer}. Only its token setting changes. A Claude Code already running there keeps its old sign-in until it restarts.",
            short(fp)
        )
    } else {
        format!(
            "Stop the profile {profile} on {computer} using this Claude token ({}). The setting is removed only while it still holds this token. Claude Code there then needs another sign-in.",
            short(fp)
        )
    }
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "claude-token" => "Claude token",
        "api-key" => "API key",
        _ => "Static login",
    }
}

fn deliver_text(form: &Form, labels: &[(String, String)]) -> String {
    let n = form.computers.len();
    if form.login_id.is_some() {
        let named = form
            .expects()
            .iter()
            .map(|(c, e)| {
                let name = labels
                    .iter()
                    .find(|(id, _)| id == c)
                    .map_or(c.clone(), |(_, l)| l.clone());
                if e == "absent" {
                    format!("{name} (none there)")
                } else {
                    format!("{name} (replaces {})", short(e))
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("Replace this login on {named}. A computer holding anything else is left alone.")
    } else {
        format!(
            "Write this {} to {n} computer{}. It is sent once and never shown again.",
            kind_label(&form.kind),
            if n == 1 { "" } else { "s" }
        )
    }
}

pub(crate) fn refusal(status: u16, text: &str) -> String {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|v| v["error"].as_str().map(str::to_owned))
        .filter(|m| !m.trim().is_empty() && m.len() <= 300)
        .unwrap_or_else(|| format!("The server answered {status}."))
}

fn response_has_fixed_flag(raw: &serde_json::Value) -> bool {
    raw.get("accounts")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|accounts| {
            accounts.iter().any(|account| {
                account
                    .as_object()
                    .and_then(|obj| obj.get("neverDeliverFixed"))
                    .is_some_and(serde_json::Value::is_boolean)
            })
        })
}

pub(crate) fn parse_view_meta(text: &str) -> Result<(DeliveryView, bool), FetchError> {
    let raw: serde_json::Value = serde_json::from_str(text).map_err(|_| FetchError::Malformed)?;
    let fixed_known = response_has_fixed_flag(&raw);
    let view: DeliveryView = serde_json::from_value(raw).map_err(|_| FetchError::Malformed)?;
    if view.version != DELIVERY_VIEW_VERSION {
        return Err(FetchError::Version(view.version));
    }
    Ok((view, fixed_known))
}

pub(crate) fn parse_view(text: &str) -> Result<DeliveryView, FetchError> {
    parse_view_meta(text).map(|(view, _)| view)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CredentialTransport {
    pub secure: bool,
    pub secure_origin: String,
}

pub(crate) fn parse_transport(text: &str) -> Result<CredentialTransport, FetchError> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|_| FetchError::Malformed)?;
    let secure = match value.get("destructiveTransport") {
        Some(flag) => flag.as_bool().unwrap_or(false),
        None => value
            .get("secureTransport")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
    };
    Ok(CredentialTransport {
        secure,
        secure_origin: value
            .get("secureOrigin")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    })
}

async fn fetch_transport() -> Result<CredentialTransport, FetchError> {
    let (status, text) = send("GET", "/api/auth/check", None).await?;
    if status == 401 {
        return Err(FetchError::SignedOut);
    }
    if status != 200 {
        return Err(FetchError::Refused(refusal(status, &text)));
    }
    parse_transport(&text)
}

fn loopback_address() -> String {
    let port = web_sys::window()
        .and_then(|window| window.location().port().ok())
        .unwrap_or_default();
    if port.is_empty() {
        "http://127.0.0.1".to_owned()
    } else {
        format!("http://127.0.0.1:{port}")
    }
}

pub(crate) fn secure_address(origin: &str, loopback: &str) -> String {
    let origin = origin.trim();
    if origin.is_empty() {
        loopback.to_owned()
    } else {
        origin.to_owned()
    }
}

pub(crate) fn transport_lock_note(
    answer: Option<&Result<CredentialTransport, FetchError>>,
    loopback: &str,
) -> Option<String> {
    let (secure, origin, unknown) = match answer {
        Some(Ok(transport)) => (transport.secure, transport.secure_origin.as_str(), false),
        _ => (false, "", true),
    };
    if secure {
        return None;
    }
    let explicit = !origin.trim().is_empty();
    let address = secure_address(origin, loopback);
    let use_it = if explicit {
        format!("Use {address}.")
    } else {
        format!("Use {address} on the dashboard computer, or an HTTPS tunnel.")
    };
    let first = if unknown {
        "The server has not said whether this connection may carry static logins."
    } else {
        "This connection is not secure for static logins."
    };
    Some(format!(
        "{first} {use_it} Secret entry and delivery stay off; nothing is sent over plain HTTP."
    ))
}

async fn fetch() -> Result<(DeliveryView, bool), FetchError> {
    let (status, text) = send("GET", PATH, None).await?;
    if status == 401 {
        return Err(FetchError::SignedOut);
    }
    if status != 200 {
        return Err(FetchError::Refused(refusal(status, &text)));
    }
    parse_view_meta(&text)
}

async fn post(action: &str, body: String) -> Result<Option<DeliveryReceipt>, String> {
    let url = format!("{PATH}/{action}");
    match send("POST", &url, Some(body)).await {
        Ok((200, text)) if matches!(action, "check" | "trust" | "never-deliver") => {
            parse_view(&text).map(|_| None).map_err(|e| e.sentence())
        }
        Ok((200, text)) => serde_json::from_str::<DeliveryReceipt>(&text)
            .map(Some)
            .map_err(|_| FetchError::Malformed.sentence()),
        Ok((status, text)) => Err(refusal(status, &text)),
        Err(e) => Err(e.sentence()),
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Pending {
    Deliver(Form, String),
    Copy(String, String),
    Remove(String, String),
    Trust(String, String),
    Apply(String, String),
    Unapply(String, String),
    Never(String, String),
}

#[component]
pub(crate) fn DeliveryPanel(ctx: crate::frame::FrameCtx, changed: RwSignal<u32>) -> impl IntoView {
    let state = RwSignal::new(None::<Result<DeliveryView, FetchError>>);
    let fixed_known = RwSignal::new(false);
    let transport = RwSignal::new(None::<Result<CredentialTransport, FetchError>>);
    let form = RwSignal::new(Form::default());
    let open = RwSignal::new(false);
    let pending = RwSignal::new(None::<Pending>);
    let form_gen = RwSignal::new(0u32);
    let busy = RwSignal::new(false);
    let outcome = RwSignal::new(None::<Result<Vec<String>, String>>);
    let read = move || {
        leptos::task::spawn_local(async move {
            let result = fetch_transport().await;
            let _ = transport.try_set(Some(result));
        });
        leptos::task::spawn_local(async move {
            match fetch().await {
                Ok((view, known)) => {
                    let _ = fixed_known.try_set(known);
                    let _ = state.try_set(Some(Ok(view)));
                }
                Err(err) => {
                    let _ = fixed_known.try_set(false);
                    let _ = state.try_set(Some(Err(err)));
                }
            }
        });
    };
    Effect::new(move |_| {
        if ctx.route.get() == crate::Page::Accounts {
            read();
        }
    });
    let labels = Signal::derive(move || {
        state.with(|s| match s {
            Some(Ok(v)) => v
                .computers
                .iter()
                .map(|c| (c.id.clone(), c.label.clone()))
                .collect::<Vec<_>>(),
            _ => vec![],
        })
    });
    let accounts_now = Signal::derive(move || {
        state.with(|s| match s {
            Some(Ok(v)) => v.accounts.clone(),
            _ => vec![],
        })
    });
    Effect::new(move |_| {
        let accounts = accounts_now.get();
        if form.with_untracked(|f| marked_never(&accounts, &f.account)) {
            form.update(|f| {
                f.account.clear();
                f.provider.clear();
            });
        }
    });
    let transport_secure =
        Signal::derive(move || transport.with(|answer| matches!(answer, Some(Ok(t)) if t.secure)));
    let reviewing =
        Signal::derive(move || pending.with(|p| matches!(p, Some(Pending::Deliver(_, _)))));
    let run = move |action: &'static str, body: String| {
        busy.set(true);
        pending.set(None);
        open.set(false);
        form.set(Form::default());
        leptos::task::spawn_local(async move {
            let answer = if action == "put" {
                let check = fetch_transport().await;
                let secure = check.as_ref().is_ok_and(|t| t.secure);
                let unknown = check.is_err();
                let _ = transport.try_set(Some(check));
                if secure {
                    post(action, body).await
                } else if unknown {
                    Err(
                        "The server could not confirm a secure connection. Nothing was sent."
                            .into(),
                    )
                } else {
                    Err("Static logins need a secure connection. Nothing was sent.".into())
                }
            } else {
                post(action, body).await
            };
            let lines = answer.map(|r| {
                r.map(|r| receipt_lines(&r, &labels.get_untracked()))
                    .unwrap_or_default()
            });
            let _ = outcome.try_set(Some(lines));
            let _ = busy.try_set(false);
            read();
            let _ = changed.try_update(|n| *n = n.wrapping_add(1));
        });
    };
    let start = move |login: Option<DeliveredLogin>| {
        let computers = state.with_untracked(|s| match s {
            Some(Ok(v)) => v.computers.clone(),
            _ => vec![],
        });
        let f = match login {
            Some(l) => Form::replacing(&l, &computers),
            None => Form::new_login(&computers),
        };
        form.set(f);
        outcome.set(None);
        pending.set(None);
        form_gen.update(|g| *g = g.wrapping_add(1));
        open.set(true);
    };
    view! {
        <div class="ld" data-probe="login-delivery">
            <div class="ld-head">
                <h3 class="ld-title">"Static logins"</h3>
                <div class="ld-tools">
                    <button type="button" class="btn sm" data-probe="ld-check" aria-disabled=move || if busy.get() { "true" } else { "false" }
                        on:click=move |_| if !busy.get_untracked() { run("check", "{}".into()) }>"Check computers"</button>
                    <button type="button" class="btn sm primary" data-probe="ld-new"
                        on:click=move |_| start(None)>"Deliver a login"</button>
                </div>
            </div>
            <p class="ac-note ld-lead">"A Claude setup-token token or an API key is entered once and written to the computers you tick. Sign-ins that renew themselves stay on their own computer. What you paste is never shown again; only its fingerprint is kept."</p>
            {move || transport
                .with(|answer| transport_lock_note(answer.as_ref(), &loopback_address()))
                .map(|note| view! { <p class="ac-note crit ld-transport" data-probe="ld-transport">{note}</p> })}
            {move || outcome.get().map(|o| match o {
                Ok(lines) => view! { <ul class="ld-out" data-probe="ld-outcome">{lines.into_iter().map(|l| view! { <li>{l}</li> }).collect_view()}</ul> }.into_any(),
                Err(msg) => view! { <p class="ac-note crit" data-probe="ld-refused">{msg}</p> }.into_any(),
            })}
            {move || state.with(|s| match s {
                Some(Ok(v)) => v.computers.iter().filter(|c| matches!(c.state.as_str(), "other" | "other-os" | "taken")).map(|c| {
                    if c.state != "other" {
                        let line = match c.state.as_str() {
                            "taken" => format!("{}: answers as {}, already pinned to another computer. Nothing is sent to it.", c.label, c.host),
                            _ => format!("{}: another operating system answered. Nothing is sent to it.", c.label),
                        };
                        return view! { <p class="ac-note crit ld-other" data-probe=format!("ld-other:{}", c.id)>{line}</p> }.into_any();
                    }
                    let body = json!({"computer": c.id, "key": c.seen_key, "confirm": "trust"}).to_string();
                    let text = format!("Trust the computer answering as {} (host {}) from now on? Only if it was rebuilt or renamed: until then nothing is sent to it.", c.label, c.host);
                    let line = format!("{}: another computer answered (host {}). Nothing is sent to it.", c.label, c.host);
                    view! {
                        <p class="ac-note crit ld-other" data-probe=format!("ld-other:{}", c.id)>{line}" "
                            <button type="button" class="btn sm" data-probe="ld-trust" on:click=move |_| pending.set(Some(Pending::Trust(body.clone(), text.clone())))>"Trust it"</button>
                        </p>
                    }.into_any()
                }).collect_view().into_any(),
                _ => ().into_any(),
            })}
            <Show when=move || open.get()>
                {move || { form_gen.track(); state.with(|s| s.as_ref().and_then(|s| s.as_ref().ok()).cloned()) }.map(|view_now| {
                    let replace = form.with_untracked(|f| f.login_id.is_some());
                    let kinds = view_now.kinds.clone();
                    let accounts = view_now.accounts.clone();
                    let accounts_change = accounts.clone();
                    let computers = view_now.computers.clone();
                    view! {
                        <div class="ld-form" role="group" aria-label="Deliver a static login">
                            <label class="field">
                                <span class="field-label">"Kind"</span>
                                <select class="field-input" data-probe="ld-kind" disabled=move || replace || reviewing.get()
                                    on:change=move |e| { let k = event_target_value(&e); form.update(|f| { f.kind = k; f.account.clear(); f.provider.clear(); }); }>
                                    {kinds.iter().map(|k| {
                                        let value = k.kind.clone();
                                        let selected = form.with_untracked(|f| f.kind == value);
                                        view! { <option value=value selected=selected>{k.label.clone()}</option> }
                                    }).collect_view()}
                                </select>
                            </label>
                            <label class="field">
                                <span class="field-label">"Account"</span>
                                <select class="field-input" data-probe="ld-account" disabled=move || replace || reviewing.get()
                                    prop:value=move || form.with(|f| f.account.clone())
                                    on:change={
                                        move |e| {
                                            let id = event_target_value(&e);
                                            let provider = accounts_change.iter().find(|a| a.id == id).map(|a| a.provider.clone()).unwrap_or_default();
                                            form.update(|f| { f.account = id; f.provider = provider; });
                                        }
                                    }>
                                    <option value="">"Pick an account"</option>
                                    {move || {
                                        let kind = form.with(|f| f.kind.clone());
                                        let allowed: Vec<String> = kinds.iter().find(|k| k.kind == kind).map(|k| k.providers.clone()).unwrap_or_default();
                                        accounts.iter().filter(|a| allowed.contains(&a.provider)).map(|a| {
                                            let id = a.id.clone();
                                            let selected = form.with_untracked(|f| f.account == id);
                                            let never = account_never(a);
                                            let label = if never { format!("{} · {} · never delivered", a.label, a.provider) } else { format!("{} · {}", a.label, a.provider) };
                                            view! { <option value=id selected=selected disabled=never>{label}</option> }
                                        }).collect_view()
                                    }}
                                </select>
                            </label>
                            <label class="field">
                                <span class="field-label">{move || if form.with(|f| f.kind == "claude-token") { "Token (from claude setup-token)" } else { "API key" }}</span>
                                <input class="field-input mono-in" type="password" autocomplete="off" autocapitalize="off" spellcheck="false"
                                    data-probe="ld-secret" disabled=move || reviewing.get() || !transport_secure.get()
                                    prop:value=move || form.with(|f| f.secret.clone())
                                    on:input=move |e| { let v = event_target_value(&e); form.update(|f| f.secret = v); }/>
                            </label>
                            <label class="field">
                                <span class="field-label">"Ends on (optional, YYYY-MM-DD)"</span>
                                <input class="field-input" type="text" inputmode="numeric" placeholder="YYYY-MM-DD" maxlength="10" autocomplete="off" data-probe="ld-ends" disabled=move || reviewing.get()
                                    prop:value=move || form.with(|f| f.expires_on.clone())
                                    on:input=move |e| { let v = event_target_value(&e); form.update(|f| f.expires_on = v); }/>
                            </label>
                            <fieldset class="ld-comps">
                                <legend class="field-label">"Computers"</legend>
                                {computers.into_iter().map(|c| {
                                    let id = c.id.clone();
                                    let id2 = c.id.clone();
                                    let reason = form.with_untracked(|f| f.blocked.iter().find(|(b, _)| b == &c.id).map(|(_, r)| r.clone()));
                                    let open_box = reason.is_none();
                                    let host = if c.state == "enrolled" && !c.host.is_empty() { format!(" · {}", c.host) } else { String::new() };
                                    let note = reason.map(|r| format!(" ({r})")).unwrap_or_default();
                                    view! {
                                        <label class="check ld-comp" class:off=!open_box>
                                            <input type="checkbox" data-probe=format!("ld-comp:{}", c.id) disabled=move || !open_box || reviewing.get()
                                                prop:checked=move || form.with(|f| f.computers.contains(&id))
                                                on:change=move |e| {
                                                    let on = event_target_checked(&e);
                                                    let id = id2.clone();
                                                    form.update(|f| { f.computers.retain(|x| x != &id); if on { f.computers.push(id); } });
                                                }/>
                                            <span>{format!("{}{host}{note}", c.label)}</span>
                                        </label>
                                    }
                                }).collect_view()}
                            </fieldset>
                            <div class="ld-acts">
                                <button type="button" class="btn sm" on:click=move |_| { form.set(Form::default()); open.set(false); pending.set(None); }>"Cancel"</button>
                                <button type="button" class="btn sm primary" data-probe="ld-review"
                                    aria-disabled=move || if accounts_now.with(|a| form.with(|f| f.ready_for(a))) && transport_secure.get() && !reviewing.get() { "false" } else { "true" }
                                    on:click=move |_| if accounts_now.with_untracked(|a| form.with_untracked(|f| f.ready_for(a))) && transport_secure.get() && !reviewing.get() {
                                        let reviewed = form.with_untracked(|f| f.clone());
                                        let text = deliver_text(&reviewed, &labels.get_untracked());
                                        pending.set(Some(Pending::Deliver(reviewed, text)));
                                    }>
                                    {if replace { "Review the replace" } else { "Review" }}
                                </button>
                            </div>
                        </div>
                    }
                })}
            </Show>
            {move || pending.get().map(|p| {
                let (text, label, act) = match &p {
                    Pending::Deliver(_, text) => (text.clone(), "Deliver", "put"),
                    Pending::Copy(_, text) => (text.clone(), "Copy", "copy"),
                    Pending::Remove(_, text) => (text.clone(), "Remove", "remove"),
                    Pending::Trust(_, text) => (text.clone(), "Trust it", "trust"),
                    Pending::Apply(_, text) => (text.clone(), "Use it", "apply"),
                    Pending::Unapply(_, text) => (text.clone(), "Stop using it", "unapply"),
                    Pending::Never(_, text) => (text.clone(), "Save", "never-deliver"),
                };
                let p2 = p.clone();
                view! {
                    <div class="ld-confirm" role="alertdialog" aria-label="Confirm" data-probe="ld-confirm">
                        <p>{text}</p>
                        <div class="ld-acts">
                            <button type="button" class="btn sm" on:click=move |_| pending.set(None)>"Back"</button>
                            <button type="button" class=if act == "remove" { "btn sm danger-solid" } else { "btn sm primary" } data-probe="ld-confirm-go"
                                aria-disabled=move || if act == "put" && !transport_secure.get() { "true" } else { "false" }
                                on:click=move |_| if act != "put" || transport_secure.get() {
                                    match &p2 {
                                        Pending::Deliver(reviewed, _) if accounts_now.with_untracked(|a| marked_never(a, &reviewed.account)) => {
                                            pending.set(None);
                                            outcome.set(Some(Err(NEVER_REFUSED.to_owned())));
                                        }
                                        Pending::Deliver(reviewed, _) => {
                                            let mut reviewed = reviewed.clone();
                                            let body = reviewed.take_body();
                                            open.set(false);
                                            run("put", body);
                                        }
                                        Pending::Copy(body, _) => run("copy", body.clone()),
                                        Pending::Remove(body, _) => run("remove", body.clone()),
                                        Pending::Trust(body, _) => run("trust", body.clone()),
                                        Pending::Apply(body, _) => run("apply", body.clone()),
                                        Pending::Unapply(body, _) => run("unapply", body.clone()),
                                        Pending::Never(body, _) => run("never-deliver", body.clone()),
                                    }
                                }>{label}</button>
                        </div>
                    </div>
                }
            })}
            {move || state.with(|s| match s {
                None => view! { <p class="ac-note">"Reading static logins…"</p> }.into_any(),
                Some(Err(e)) => view! { <p class="ac-note crit">{format!("Static logins could not be read. {}", e.sentence())}</p> }.into_any(),
                Some(Ok(v)) => {
                    let allow_known = fixed_known.get();
                    let never_list: Vec<DeliveryAccount> = v.accounts.iter().filter(|a| account_never(a)).cloned().collect();
                    let open_list: Vec<(String, String)> = v.accounts.iter().filter(|a| !account_never(a)).map(|a| (a.id.clone(), a.label.clone())).collect();
                    let offered = never_offered(&v.accounts);
                    let never_line = offered.then(|| {
                        let pick = RwSignal::new(String::new());
                        let open_names = open_list.clone();
                        let lead_alone = never_list.is_empty();
                        view! {
                            <p class="ac-note ld-never" data-probe="ld-never">
                                {lead_alone.then(|| view! { <span class="ld-never-lead">"Never delivered:"</span> })}
                                {never_list.into_iter().enumerate().map(|(index, account)| {
                                    let fixed = never_fixed(&account);
                                    let id = account.id;
                                    let label = account.label;
                                    let body = never_body(&id, false);
                                    let text = never_text(&label, false);
                                    let allow_id = id.clone();
                                    view! {
                                        <span class="ld-never-acct" data-probe=format!("ld-never:{id}")>
                                            {(index == 0).then(|| view! { <span class="ld-never-lead">"Never delivered:"</span>" " })}
                                            {label.clone()}
                                            {fixed.then(|| view! { <span class="ld-never-fixed" data-probe=format!("ld-never-fixed:{id}") title="Always never delivered. This mark cannot be cleared.">"Always"</span> })}
                                            {never_allow_offered(fixed, allow_known).then(move || view! { <button type="button" class="btn sm" data-probe=format!("ld-never-allow:{allow_id}") on:click=move |_| pending.set(Some(Pending::Never(body.clone(), text.clone())))>"Allow"</button> })}
                                        </span>
                                    }
                                }).collect_view()}
                                <span class="ld-never-mark">
                                    <select class="field-input" data-probe="ld-never-pick" prop:value=move || pick.get() on:change=move |e| pick.set(event_target_value(&e))>
                                        <option value="">"Add an account"</option>
                                        {open_list.into_iter().map(|(id, label)| view! { <option value=id>{label}</option> }).collect_view()}
                                    </select>
                                    <button type="button" class="btn sm" data-probe="ld-never-mark"
                                        aria-disabled=move || if pick.get().is_empty() { "true" } else { "false" }
                                        on:click=move |_| {
                                            let id = pick.get_untracked();
                                            if let Some((_, label)) = open_names.iter().find(|(a, _)| a == &id) {
                                                pending.set(Some(Pending::Never(never_body(&id, true), never_text(label, true))));
                                            }
                                        }>"Never deliver"</button>
                                </span>
                            </p>
                        }
                    });
                    let list = if v.logins.is_empty() {
                        view! { <p class="ac-note" data-probe="ld-empty">"No static login has been delivered yet."</p> }.into_any()
                    } else {
                        let all: Vec<String> = writable(&v.computers);
                        let labels_now = labels.get_untracked();
                        let computers_now = v.computers.clone();
                        let never_ids: Vec<String> = v.accounts.iter().filter(|a| account_never(a)).map(|a| a.id.clone()).collect();
                        view! {
                            <div class="ld-rows" role="table" aria-label="Static logins">
                                {v.logins.clone().into_iter().map(|login| {
                                    let fenced = never_ids.contains(&login.account);
                                    let copy = if fenced { None } else { copy_body(&login, &all) };
                                    let missing_n = missing(&login, &all).len();
                                    let holders = holders_line(&login, &labels_now);
                                    let remove = remove_body(&login, &all);
                                    let fp = if login.fingerprint.is_empty() { "Computers disagree".to_owned() } else { login.fingerprint.clone() };
                                    let fp_short = short(&login.fingerprint).to_owned();
                                    let replace_login = login.clone();
                                    let uses: Vec<(String, String, Vec<ProfileUse>)> = computers_now
                                        .iter()
                                        .map(|c| (c.id.clone(), c.label.clone(), profile_uses(&login, c)))
                                        .filter(|(_, _, u)| !u.is_empty())
                                        .collect();
                                    let use_login = login.clone();
                                    let health = match login.health.as_str() {
                                        "ended" => "lg-h crit",
                                        "expiring" => "lg-h warn",
                                        _ => "lg-h",
                                    };
                                    view! {
                                        <div class="ld-row" role="row" data-probe=format!("ld-row:{}", login.login_id)>
                                            <span class="ld-acct" role="cell" title=login.account_label.clone()>{login.account_label.clone()}</span>
                                            <span class="ld-kind" role="cell">{kind_label(&login.kind)}</span>
                                            <span class="ld-fp mono" role="cell" title="Fingerprint of the current value (not the secret)">{fp.clone()}</span>
                                            <span class=health role="cell">{login.ends_text.clone()}</span>
                                            <span class="ld-where" role="cell" title=holders.clone()>{holders.clone()}</span>
                                            <span class="ld-row-acts" role="cell">
                                                {copy.map(|body| {
                                                    let text = format!("Copy the value {fp_short} to {missing_n} more computer{}. A computer holding another value gets this one in its place; anything not shown here is left alone.", if missing_n == 1 { "" } else { "s" });
                                                    view! { <button type="button" class="btn sm" data-probe="ld-copy" on:click=move |_| pending.set(Some(Pending::Copy(body.clone(), text.clone())))>"Copy to the rest"</button> }
                                                })}
                                                {(!fenced).then(|| view! { <button type="button" class="btn sm" data-probe="ld-replace" on:click=move |_| start(Some(replace_login.clone()))>"Replace"</button> })}
                                                {remove.map(|remove| {
                                                    let text = REMOVE_CONFIRM.to_owned();
                                                    view! { <button type="button" class="btn sm danger-text" data-probe="ld-remove" on:click=move |_| pending.set(Some(Pending::Remove(remove.clone(), text.clone())))>"Remove"</button> }
                                                })}
                                            </span>
                                        </div>
                                        {(!uses.is_empty()).then(|| view! {
                                            <div class="ld-uses" role="row" data-probe=format!("ld-uses:{}", login.login_id)>
                                                <span class="ld-uses-cell" role="cell">
                                                    {uses.into_iter().map(|(cid, clabel, list)| {
                                                        let use_login = use_login.clone();
                                                        let holder_state = holder_for_use(&use_login, &cid)
                                                            .map(|h| h.state.clone())
                                                            .unwrap_or_default();
                                                        view! {
                                                            <span class="ld-use-comp" data-probe=format!("ld-use-comp:{cid}")>
                                                                <span class="ld-use-name">{clabel.clone()}</span>
                                                                {list.into_iter().map(|u| {
                                                                    let action = use_action(&u.state, fenced).and_then(|confirm| {
                                                                        use_confirmation(&use_login, &cid, &clabel, &u.name, confirm)
                                                                            .map(|(body, text)| (confirm, body, text))
                                                                    });
                                                                    let probe = format!("ld-use:{cid}:{}", u.name);
                                                                    let tone = if u.state == "applied" { "ld-use good" } else if u.state == "not-applied" { "ld-use" } else { "ld-use warn" };
                                                                    let word = holder_use_word(&holder_state, &u.state);
                                                                    view! {
                                                                        <span class=tone data-probe=probe.clone()>
                                                                            {format!("{} {word}", u.name)}
                                                                            {action.map(|(confirm, body, text)| {
                                                                                let label = if confirm == "apply" { "Use" } else { "Stop" };
                                                                                view! { <button type="button" class="btn sm" data-probe=format!("{probe}:{confirm}")
                                                                                    on:click=move |_| pending.set(Some(if confirm == "apply" { Pending::Apply(body.clone(), text.clone()) } else { Pending::Unapply(body.clone(), text.clone()) }))>{label}</button> }
                                                                            })}
                                                                        </span>
                                                                    }
                                                                }).collect_view()}
                                                            </span>
                                                        }
                                                    }).collect_view()}
                                                </span>
                                            </div>
                                        })}
                                    }
                                }).collect_view()}
                            </div>
                        }.into_any()
                    };
                    view! {
                        {never_line}
                        {list}
                    }.into_any()
                }
            })}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aac_api::login_delivery::{DeliveryComputer, LoginHolder};

    const SECRET: &str = "sk-ant-oat01-TESTONLY-page-token-0000000";
    const A: &str = "sha256:0011223344556677";
    const B: &str = "sha256:8899aabbccddeeff";

    fn holder(computer: &str, fingerprint: &str, state: &str) -> LoginHolder {
        LoginHolder {
            computer: computer.into(),
            delivered_at: String::new(),
            fingerprint: fingerprint.into(),
            state: state.into(),
            profiles: Vec::new(),
            tools: Vec::new(),
        }
    }

    fn login() -> DeliveredLogin {
        DeliveredLogin {
            login_id: "0a1b2c3d".into(),
            kind: "claude-token".into(),
            provider: "claude".into(),
            account: "claude:me".into(),
            account_label: "me@example.com".into(),
            fingerprint: A.into(),
            holders: vec![
                holder("ubuntu", A, "ok"),
                holder("mac", B, "differs"),
                holder("win", "", "unreadable"),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn the_form_gives_up_its_secret_when_it_sends() {
        let mut form = Form {
            kind: "claude-token".into(),
            provider: "claude".into(),
            account: "claude:me".into(),
            secret: format!("  {SECRET}\n"),
            computers: vec!["ubuntu".into()],
            ..Default::default()
        };
        assert!(form.ready());
        assert!(!format!("{form:?}").contains("TESTONLY"));
        let body: serde_json::Value = serde_json::from_str(&form.take_body()).expect("test value");
        assert_eq!(body["secret"], SECRET);
        assert_eq!(body["confirm"], "deliver");
        assert_eq!(
            body["targets"],
            json!([{"computer":"ubuntu","expect":"absent"}])
        );
        assert_eq!(body["expiresOn"], serde_json::Value::Null);
        assert!(form.secret.is_empty());
        assert!(!format!("{form:?}").contains("TESTONLY"));
        assert!(!form.ready());
    }

    #[test]
    fn l2_h1_transport_capability_fails_closed_and_names_the_secure_address() {
        let secure = parse_transport(
            r#"{"secureTransport":true,"secureOrigin":"https://aac-secure.example"}"#,
        )
        .expect("test value");
        assert!(secure.secure);
        assert_eq!(secure.secure_origin, "https://aac-secure.example");
        assert!(transport_lock_note(Some(&Ok(secure)), "http://127.0.0.1:4884").is_none());

        let insecure = parse_transport(
            r#"{"secureTransport":false,"secureOrigin":"https://aac-secure.example"}"#,
        )
        .expect("test value");
        let note =
            transport_lock_note(Some(&Ok(insecure)), "http://127.0.0.1:4884").expect("test value");
        assert!(note.contains("https://aac-secure.example"));
        assert!(note.contains("nothing is sent over plain HTTP"));

        let missing = parse_transport(r#"{"authenticated":true}"#).expect("test value");
        assert!(!missing.secure, "a missing secureTransport is not secure");
        let unknown = transport_lock_note(None, "http://127.0.0.1:4884").expect("test value");
        assert!(unknown.contains("http://127.0.0.1:4884"));
        assert!(parse_transport("garbage").is_err());
    }

    #[test]
    fn m7_secret_entry_unlocks_only_when_the_destructive_hop_would_accept() {
        let listed_plain = parse_transport(
            r#"{"secureTransport":true,"destructiveTransport":false,"secureOrigin":"https://aac-secure.example"}"#,
        )
        .expect("test value");
        assert!(!listed_plain.secure);
        let note = transport_lock_note(Some(&Ok(listed_plain)), "http://127.0.0.1:4884")
            .expect("test value");
        assert!(note.contains("https://aac-secure.example"));
        assert!(note.contains("nothing is sent over plain HTTP"));
        let destructive = parse_transport(
            r#"{"secureTransport":true,"destructiveTransport":true,"secureOrigin":"https://aac-secure.example"}"#,
        )
        .expect("test value");
        assert!(destructive.secure);
        assert!(transport_lock_note(Some(&Ok(destructive)), "http://127.0.0.1:4884").is_none());
        let legacy_secure = parse_transport(r#"{"secureTransport":true}"#).expect("test value");
        assert!(legacy_secure.secure);
        let legacy_plain = parse_transport(r#"{"secureTransport":false}"#).expect("test value");
        assert!(!legacy_plain.secure);
        let bad_string =
            parse_transport(r#"{"secureTransport":true,"destructiveTransport":"yes"}"#)
                .expect("test value");
        assert!(!bad_string.secure);
        let bad_null = parse_transport(r#"{"secureTransport":true,"destructiveTransport":null}"#)
            .expect("test value");
        assert!(!bad_null.secure);
    }

    #[test]
    fn l2_m1_the_reviewed_delivery_is_an_immutable_snapshot() {
        let labels = vec![
            ("ubuntu".to_owned(), "Ubuntu".to_owned()),
            ("mac".to_owned(), "Mac".to_owned()),
        ];
        let mut form = Form {
            kind: "claude-token".into(),
            provider: "claude".into(),
            account: "claude:me".into(),
            secret: SECRET.into(),
            computers: vec!["ubuntu".into()],
            ..Default::default()
        };
        let reviewed = form.clone();
        let text = deliver_text(&reviewed, &labels);
        form.computers = vec!["mac".into()];
        form.secret = "sk-ant-oat01-TESTONLY-edited-token-000000".into();

        assert!(text.contains("Write this Claude token to 1 computer"));
        let mut sending = reviewed.clone();
        let body: serde_json::Value =
            serde_json::from_str(&sending.take_body()).expect("test value");
        assert_eq!(body["secret"], SECRET);
        assert_eq!(
            body["targets"],
            json!([{"computer":"ubuntu","expect":"absent"}])
        );
        assert!(!format!("{reviewed:?}").contains("TESTONLY"));
    }

    #[test]
    fn a_replace_confirms_what_each_computer_holds() {
        let mut form = Form {
            login_id: Some("0a1b2c3d".into()),
            shown: vec![("ubuntu".into(), A.into()), ("mac".into(), B.into())],
            kind: "claude-token".into(),
            provider: "claude".into(),
            account: "claude:me".into(),
            secret: SECRET.into(),
            expires_on: "2027-11-01".into(),
            computers: vec!["ubuntu".into(), "mac".into(), "nas1".into()],
            blocked: vec![],
        };
        let body: serde_json::Value = serde_json::from_str(&form.take_body()).expect("test value");
        assert_eq!(body["confirm"], "replace");
        assert_eq!(
            body["targets"],
            json!([{"computer":"ubuntu","expect":A},{"computer":"mac","expect":B},
                {"computer":"nas1","expect":"absent"}])
        );
        assert_eq!(body["expiresOn"], "2027-11-01");
    }

    #[test]
    fn the_remove_confirmation_says_removal_is_not_revocation() {
        assert!(REMOVE_CONFIRM.contains("does not revoke"));
        assert!(REMOVE_CONFIRM.contains("at the provider"));
    }

    #[test]
    fn copy_and_remove_bodies_name_each_computers_value() {
        let all = vec![
            "ubuntu".to_owned(),
            "mac".to_owned(),
            "nas1".to_owned(),
            "win".to_owned(),
        ];
        let copy: serde_json::Value =
            serde_json::from_str(&copy_body(&login(), &all).expect("test value"))
                .expect("test value");
        assert_eq!(copy["from"], json!({"computer":"ubuntu","fingerprint":A}));
        assert_eq!(
            copy["to"],
            json!([{"computer":"mac","expect":B},{"computer":"nas1","expect":"absent"}])
        );
        assert_eq!(copy["confirm"], "copy");
        let remove: serde_json::Value =
            serde_json::from_str(&remove_body(&login(), &all).expect("test value"))
                .expect("test value");
        assert_eq!(
            remove["targets"],
            json!([{"computer":"ubuntu","expect":A},{"computer":"mac","expect":B}])
        );
        let mut disagree = login();
        disagree.fingerprint.clear();
        assert!(copy_body(&disagree, &all).is_none());
        let computers = vec![
            DeliveryComputer {
                id: "ubuntu".into(),
                state: "enrolled".into(),
                ..Default::default()
            },
            DeliveryComputer {
                id: "mac".into(),
                state: "new".into(),
                ..Default::default()
            },
            DeliveryComputer {
                id: "nas1".into(),
                state: "other".into(),
                ..Default::default()
            },
        ];
        assert_eq!(writable(&computers), ["ubuntu"]);
    }

    #[test]
    fn holders_and_receipts_read_in_words() {
        let labels = vec![("ubuntu".to_owned(), "Ubuntu VM".to_owned())];
        assert_eq!(
            holders_line(&login(), &labels),
            "Ubuntu VM ok · mac other value 8899aabb · win unreadable file"
        );
        let receipt = DeliveryReceipt {
            login_id: "0a1b2c3d".into(),
            fingerprint: A.into(),
            results: vec![aac_api::login_delivery::DeliveryResult {
                computer: "ubuntu".into(),
                state: "delivered".into(),
                text: "Delivered".into(),
            }],
        };
        assert_eq!(
            receipt_lines(&receipt, &labels),
            vec!["Ubuntu VM: Delivered".to_owned()]
        );
        assert_eq!(refusal(422, r#"{"error":"Nope.","code":"x"}"#), "Nope.");
        assert_eq!(refusal(500, "garbage"), "The server answered 500.");
    }

    #[test]
    fn piece7_each_profile_reads_in_words_and_one_action_names_one_profile() {
        let mut l = login();
        l.holders[0].profiles = vec![
            ProfileUse {
                name: "default".into(),
                state: "applied".into(),
            },
            ProfileUse {
                name: "spare".into(),
                state: "other-token".into(),
            },
        ];
        let mut ubuntu = computer("ubuntu", "enrolled", "ubuntu-test");
        ubuntu.profiles = vec!["default".into(), "party".into()];
        let uses = profile_uses(&l, &ubuntu);
        let read: Vec<(String, &str)> = uses
            .iter()
            .map(|u| (u.name.clone(), use_word(&u.state)))
            .collect();
        assert_eq!(
            read,
            vec![
                ("default".to_owned(), "uses it"),
                ("party".to_owned(), "not using it"),
                ("spare".to_owned(), "uses another token"),
            ]
        );
        assert_eq!(use_action("not-applied", false), Some("apply"));
        assert_eq!(use_action("applied", false), Some("unapply"));
        assert_eq!(use_action("other-token", false), None);
        assert_eq!(use_action("unreadable", false), None);
        let body: serde_json::Value =
            serde_json::from_str(&use_body(&l, "ubuntu", "party", "apply").expect("test value"))
                .expect("test value");
        assert_eq!(
            body,
            serde_json::json!({"loginId": "0a1b2c3d", "computer": "ubuntu", "fingerprint": A,
                "profiles": ["party"], "confirm": "apply"})
        );
        assert!(
            use_body(&l, "ubuntu", "default", "unapply")
                .is_some_and(|b| b.contains(r#""confirm":"unapply""#))
        );
        assert!(use_body(&l, "mac", "default", "apply").is_none());
        assert!(use_body(&l, "ubuntu", "party", "remove").is_none());
        let mut win = computer("win", "enrolled", "win-test");
        win.profiles = vec!["default".into()];
        assert!(profile_uses(&l, &win).is_empty());
        let mut key = l.clone();
        key.kind = "api-key".into();
        assert!(profile_uses(&key, &ubuntu).is_empty());
        assert!(use_body(&key, "ubuntu", "party", "apply").is_none());
        let mut other = ubuntu.clone();
        other.state = "other".into();
        assert!(profile_uses(&l, &other).is_empty());
        let text = use_text("apply", A, "party", "Ubuntu");
        assert!(
            text.contains("00112233")
                && text.contains("party")
                && text.contains("until it restarts")
        );
        assert!(!text.contains(A));
        assert!(
            use_text("unapply", A, "default", "Ubuntu")
                .contains("only while it still holds this token")
        );
        let receipt = DeliveryReceipt {
            results: vec![aac_api::login_delivery::DeliveryResult {
                computer: "ubuntu:party".into(),
                state: "applied".into(),
                text: "Applied".into(),
            }],
            ..Default::default()
        };
        assert_eq!(
            receipt_lines(&receipt, &[("ubuntu".to_owned(), "Ubuntu".to_owned())]),
            vec!["Ubuntu · party: Applied".to_owned()]
        );
    }

    #[test]
    fn h1_the_protected_account_reads_as_fixed() {
        let view = parse_view(
            r#"{"version":1,"accounts":[
                {"id":"claude:acct-9","provider":"claude","label":"owner@example.test","neverDeliver":true,"neverDeliverFixed":true},
                {"id":"claude:acct-10","provider":"claude","label":"second@example.test","neverDeliver":false,"neverDeliverFixed":true},
                {"id":"claude:me","provider":"claude","label":"me@example.test","neverDeliver":true,"neverDeliverFixed":false},
                {"id":"claude:open","provider":"claude","label":"open@example.test"}
            ]}"#,
        )
        .expect("test value");
        assert!(never_fixed(&view.accounts[0]) && account_never(&view.accounts[0]));
        assert!(never_fixed(&view.accounts[1]) && account_never(&view.accounts[1]));
        assert!(!never_fixed(&view.accounts[2]) && account_never(&view.accounts[2]));
        assert!(!never_fixed(&view.accounts[3]) && !account_never(&view.accounts[3]));
        assert!(marked_never(&view.accounts, "claude:acct-9"));
        assert!(marked_never(&view.accounts, "claude:acct-10"));
        assert!(marked_never(&view.accounts, "claude:me"));
        assert!(!marked_never(&view.accounts, "claude:open"));
    }

    #[test]
    fn h1_the_never_deliver_control_is_offered_whenever_delivery_accounts_exist() {
        let five: Vec<aac_api::login_delivery::DeliveryAccount> =
            ["alpha", "beta", "gamma", "delta", "epsilon"]
                .iter()
                .map(|name| aac_api::login_delivery::DeliveryAccount {
                    id: format!("claude:{name}"),
                    provider: "claude".into(),
                    label: format!("{name}@example.test"),
                    never_deliver: false,
                    never_deliver_fixed: false,
                })
                .collect();
        assert!(five.iter().all(|a| !a.never_deliver));
        assert!(never_offered(&five));
        assert!(!never_offered(&[]));
        let mut a = aac_api::login_delivery::DeliveryAccount {
            id: "claude:a".into(),
            provider: "claude".into(),
            label: "a@example.com".into(),
            ..Default::default()
        };
        assert!(never_offered(std::slice::from_ref(&a)));
        a.never_deliver = true;
        assert!(never_offered(&[a]));
        let body: serde_json::Value =
            serde_json::from_str(&never_body("claude:b", true)).expect("test value");
        assert_eq!(
            body,
            serde_json::json!({"account": "claude:b", "neverDeliver": true, "confirm": "never-deliver"})
        );
        assert!(never_body("claude:b", false).contains(r#""neverDeliver":false"#));
        assert!(
            never_text("b@example.com", true)
                .contains("Copies already delivered stay until you remove them")
        );
        assert!(never_text("b@example.com", false).starts_with("Allow delivery for b@example.com"));
    }

    #[test]
    fn holder_end_a_copy_with_another_end_date_is_named_and_offered_the_current_one() {
        let mut l = login();
        l.holders[1] = holder("mac", A, "other-end");
        let labels = vec![("mac".to_owned(), "Mac".to_owned())];
        assert!(holders_line(&l, &labels).contains("Mac same value, other end date"));
        let all = vec!["ubuntu".to_owned(), "mac".to_owned()];
        assert_eq!(missing(&l, &all), vec![("mac".to_owned(), A.to_owned())]);
        assert!(copy_body(&l, &all).is_some_and(|b| b.contains(r#""computer":"mac""#)));
        assert!(remove_body(&l, &all).is_some_and(|b| b.contains(r#""computer":"mac""#)));
        assert_eq!(holder_blocked("other-end"), None);
    }

    #[test]
    fn r70_a_never_deliver_token_offers_stop_on_a_profile_but_never_use() {
        assert_eq!(use_action("not-applied", true), None);
        assert_eq!(use_action("applied", true), Some("unapply"));
        assert_eq!(use_action("other-token", true), None);
        assert_eq!(use_action("unreadable", true), None);
    }

    #[test]
    fn r70_a_form_whose_account_is_marked_never_deliver_after_it_opened_is_not_ready() {
        let mut accounts = vec![aac_api::login_delivery::DeliveryAccount {
            id: "claude:me".into(),
            provider: "claude".into(),
            label: "me@example.com".into(),
            ..Default::default()
        }];
        let form = Form {
            kind: "claude-token".into(),
            provider: "claude".into(),
            account: "claude:me".into(),
            secret: SECRET.into(),
            computers: vec!["ubuntu".into()],
            ..Form::default()
        };
        assert!(form.ready_for(&accounts));
        accounts[0].never_deliver = true;
        assert!(form.ready());
        assert!(!form.ready_for(&accounts));
        assert!(marked_never(&accounts, "claude:me"));
        assert!(!marked_never(&accounts, "claude:other"));
        assert!(!marked_never(&accounts, ""));
        assert!(NEVER_REFUSED.ends_with("Nothing was sent."));
    }

    #[test]
    fn the_device_fixture_reads() {
        let view = parse_view(include_str!("../../fixtures/login-delivery-view.json"))
            .expect("test value");
        assert!(!view.logins.is_empty());
        assert!(!include_str!("../../fixtures/login-delivery-view.json").contains("sk-"));
        assert!(matches!(
            parse_view(r#"{"version":2}"#),
            Err(FetchError::Version(2))
        ));
    }

    fn computer(id: &str, state: &str, host: &str) -> DeliveryComputer {
        DeliveryComputer {
            id: id.into(),
            label: id.into(),
            state: state.into(),
            host: host.into(),
            seen_key: String::new(),
            profiles: Vec::new(),
            tools: Vec::new(),
        }
    }

    #[test]
    fn fix2_m3_a_replace_blocks_an_unchecked_or_unreadable_holder() {
        let mut l = login();
        l.holders = vec![
            holder("ubuntu", A, "ok"),
            holder("nas1", A, "unchecked"),
            holder("win", "", "unreadable"),
        ];
        let computers = vec![
            computer("ubuntu", "enrolled", "u-host"),
            computer("nas1", "enrolled", "n-host"),
            computer("win", "enrolled", "w-host"),
        ];
        let mut form = Form::replacing(&l, &computers);
        assert_eq!(form.computers, ["ubuntu"]);
        let reason = |c: &str| {
            form.blocked
                .iter()
                .find(|(b, _)| b == c)
                .map(|(_, r)| r.clone())
        };
        assert!(reason("nas1").unwrap().contains("check computers first"));
        assert!(reason("win").unwrap().contains("cannot be read"));
        form.secret = SECRET.into();
        assert!(form.ready());
        form.computers.push("nas1".into());
        assert!(
            !form.ready(),
            "a blocked computer ticked anyway is not sent"
        );
        assert!(
            !form
                .expects()
                .iter()
                .any(|(c, e)| c == "nas1" && e == "absent")
                || !form.ready()
        );
    }

    #[test]
    fn fix2_m4_h1_only_enrolled_computers_are_ticked_or_used() {
        let mut l = login();
        l.holders = vec![holder("ubuntu", A, "ok"), holder("mac", A, "ok")];
        let computers = vec![
            computer("ubuntu", "other", "x"),
            computer("mac", "enrolled", "m-host"),
            computer("nas1", "taken", "u-host"),
        ];
        let form = Form::replacing(&l, &computers);
        assert_eq!(form.computers, ["mac"]);
        let all = writable(&computers);
        let copy: serde_json::Value =
            serde_json::from_str(&copy_body(&l, &all).unwrap_or_default()).unwrap_or_default();
        assert_ne!(copy["from"]["computer"], "ubuntu");
        let remove: serde_json::Value =
            serde_json::from_str(&remove_body(&l, &all).expect("test value")).expect("test value");
        assert_eq!(remove["targets"], json!([{"computer":"mac","expect":A}]));
        assert_eq!(
            computer_blocked(&computers[2]).unwrap(),
            "answers as u-host, another computer's"
        );
        assert_eq!(Form::new_login(&computers).blocked.len(), 2);
    }

    #[test]
    fn a_computer_with_only_the_older_backup_is_named_a_leftover_and_still_removable() {
        let mut l = login();
        l.holders[1] = holder("mac", B, "backup-only");
        let labels = vec![("mac".to_owned(), "Mac".to_owned())];
        assert!(holders_line(&l, &labels).contains("Mac older backup only"));
        let all = vec!["ubuntu".to_owned(), "mac".to_owned()];
        assert!(remove_body(&l, &all).is_some_and(|b| b.contains(r#""computer":"mac""#)));
        assert_eq!(missing(&l, &all), vec![("mac".to_owned(), B.to_owned())]);
        assert_eq!(holder_blocked("backup-only"), None);
    }

    #[test]
    fn m2_a_partial_replace_keeps_the_refused_computers_profiles_and_stop() {
        let mut l = login();
        l.fingerprint = B.into();
        l.holders = vec![holder("ubuntu", A, "differs"), holder("nas1", B, "ok")];
        l.holders[0].profiles = vec![ProfileUse {
            name: "work".into(),
            state: "applied".into(),
        }];
        let mut ubuntu = computer("ubuntu", "enrolled", "ubuntu-test");
        ubuntu.profiles = vec!["work".into(), "party".into()];
        let mut nas1 = computer("nas1", "enrolled", "nas1-test");
        nas1.profiles = vec!["default".into()];
        let uses = profile_uses(&l, &ubuntu);
        let read: Vec<(String, String)> = uses
            .iter()
            .map(|u| (u.name.clone(), u.state.clone()))
            .collect();
        assert_eq!(
            read,
            vec![
                ("work".to_owned(), "applied".to_owned()),
                ("party".to_owned(), "not-applied".to_owned()),
            ]
        );
        let (stop_raw, stop_text) =
            use_confirmation(&l, "ubuntu", "Ubuntu", "work", "unapply").expect("test value");
        let stop: serde_json::Value = serde_json::from_str(&stop_raw).expect("test value");
        assert_eq!(stop["fingerprint"], serde_json::json!(A));
        assert_eq!(stop["confirm"], serde_json::json!("unapply"));
        assert!(stop_text.contains("00112233") && !stop_text.contains("8899aabb"));
        assert!(use_body(&l, "ubuntu", "party", "apply").is_none());
        let nas1_stop = use_body(&l, "nas1", "default", "unapply");
        assert!(
            nas1_stop.is_some_and(|b| b.contains(r#""fingerprint":"sha256:8899aabbccddeeff""#))
        );
        let nas1_use = use_body(&l, "nas1", "default", "apply");
        assert!(nas1_use.is_some_and(|b| b.contains(r#""fingerprint":"sha256:8899aabbccddeeff""#)));
        let mut other_end = l.clone();
        other_end.holders[0].state = "other-end".into();
        other_end.holders[0].fingerprint = B.into();
        assert!(!profile_uses(&other_end, &ubuntu).is_empty());
        let (stop_end_raw, stop_end_text) =
            use_confirmation(&other_end, "ubuntu", "Ubuntu", "work", "unapply")
                .expect("test value");
        let stop_end: serde_json::Value = serde_json::from_str(&stop_end_raw).expect("test value");
        assert_eq!(stop_end["fingerprint"], serde_json::json!(B));
        assert!(stop_end_text.contains("8899aabb"));
        assert!(use_body(&other_end, "ubuntu", "party", "apply").is_none());
        let mut disagree = l.clone();
        disagree.fingerprint.clear();
        let (stop_disagree_raw, stop_disagree_text) =
            use_confirmation(&disagree, "ubuntu", "Ubuntu", "work", "unapply").expect("test value");
        let stop_disagree: serde_json::Value =
            serde_json::from_str(&stop_disagree_raw).expect("test value");
        assert_eq!(stop_disagree["fingerprint"], serde_json::json!(A));
        assert!(stop_disagree_text.contains("00112233"));
        let mut blank = l.clone();
        blank.holders[0].fingerprint.clear();
        assert!(use_body(&blank, "ubuntu", "work", "unapply").is_none());
        for state in ["unchecked", "unreadable", "other-account", "wrong-computer"] {
            let mut blocked = l.clone();
            blocked.holders[0].state = state.into();
            assert!(profile_uses(&blocked, &ubuntu).is_empty(), "{state}");
            assert!(
                use_body(&blocked, "ubuntu", "work", "unapply").is_none(),
                "{state}"
            );
        }
    }

    #[test]
    fn r72_m2_backup_only_holder_offers_stop_only_and_never_use() {
        let mut l = login();
        l.fingerprint = A.into();
        l.holders = vec![holder("ubuntu", A, "backup-only")];
        l.holders[0].profiles = vec![ProfileUse {
            name: "work".into(),
            state: "applied".into(),
        }];
        let mut ubuntu = computer("ubuntu", "enrolled", "ubuntu-test");
        ubuntu.profiles = vec!["work".into(), "party".into()];

        let uses: Vec<(String, String)> = profile_uses(&l, &ubuntu)
            .into_iter()
            .map(|u| (u.name, u.state))
            .collect();
        assert_eq!(
            uses,
            vec![
                ("work".to_owned(), "applied".to_owned()),
                ("party".to_owned(), "not-applied".to_owned()),
            ]
        );
        let (stop_raw, stop_text) =
            use_confirmation(&l, "ubuntu", "Ubuntu", "work", "unapply").expect("stop confirmation");
        let stop: serde_json::Value = serde_json::from_str(&stop_raw).expect("stop json");
        assert_eq!(stop["fingerprint"], serde_json::json!(A));
        assert_eq!(stop["confirm"], serde_json::json!("unapply"));
        assert!(stop_text.contains("00112233"));
        assert!(use_body(&l, "ubuntu", "party", "apply").is_none());
        assert!(use_body(&l, "ubuntu", "work", "apply").is_none());
    }

    #[test]
    fn r73_m1_backup_only_older_backup_offers_stop_with_holder_fingerprint() {
        let mut l = login();
        l.fingerprint = B.into();
        l.holders = vec![holder("ubuntu", A, "backup-only"), holder("nas1", B, "ok")];
        l.holders[0].profiles = vec![ProfileUse {
            name: "work".into(),
            state: "applied".into(),
        }];
        let mut ubuntu = computer("ubuntu", "enrolled", "ubuntu-test");
        ubuntu.profiles = vec!["work".into(), "party".into()];
        let uses = profile_uses(&l, &ubuntu);
        assert_eq!(
            uses.iter()
                .map(|u| (u.name.as_str(), holder_use_word("backup-only", &u.state)))
                .collect::<Vec<_>>(),
            vec![
                ("work", "uses it"),
                ("party", "not using it (replace first)"),
            ]
        );
        assert_eq!(use_action("applied", false), Some("unapply"));
        let (stop_raw, stop_text) =
            use_confirmation(&l, "ubuntu", "Ubuntu", "work", "unapply").expect("stop confirmation");
        let stop: serde_json::Value = serde_json::from_str(&stop_raw).expect("stop json");
        assert_eq!(stop["fingerprint"], serde_json::json!(A));
        assert_eq!(stop["confirm"], serde_json::json!("unapply"));
        assert!(stop_text.contains("00112233") && !stop_text.contains("8899aabb"));
    }

    #[test]
    fn r72_ui_l3_non_ok_holder_not_applied_reads_replace_first() {
        assert_eq!(holder_use_word("ok", "not-applied"), "not using it");
        for state in ["differs", "other-end", "backup-only"] {
            assert_eq!(
                holder_use_word(state, "not-applied"),
                "not using it (replace first)",
                "{state}"
            );
            assert_eq!(holder_use_word(state, "applied"), "uses it", "{state}");
            assert_eq!(
                holder_use_word(state, "other-token"),
                "uses another token",
                "{state}"
            );
            assert_eq!(
                holder_use_word(state, "unreadable"),
                "settings not readable",
                "{state}"
            );
        }
    }

    #[test]
    fn r72_ui_l5_missing_never_deliver_fixed_key_hides_allow_without_name_match() {
        let (legacy, legacy_known) = parse_view_meta(
            r#"{"version":1,"accounts":[
                {"id":"claude:acct-1","provider":"claude","label":"first@example.test","neverDeliver":true},
                {"id":"claude:acct-2","provider":"claude","label":"second@example.test","neverDeliver":true}
            ]}"#,
        )
        .expect("legacy release 70 view parses");
        assert!(!legacy_known);
        for account in &legacy.accounts {
            assert!(account_never(account));
            assert!(!never_fixed(account));
            assert!(!never_allow_offered(never_fixed(account), legacy_known));
        }

        let (empty, empty_known) =
            parse_view_meta(r#"{"version":1,"accounts":[]}"#).expect("empty accounts view parses");
        assert!(empty.accounts.is_empty());
        assert!(!empty_known);

        let (current, current_known) = parse_view_meta(
            r#"{"version":1,"accounts":[
                {"id":"claude:acct-1","provider":"claude","label":"first@example.test","neverDeliver":true,"neverDeliverFixed":true},
                {"id":"claude:acct-2","provider":"claude","label":"second@example.test","neverDeliver":true,"neverDeliverFixed":false}
            ]}"#,
        )
        .expect("current view parses");
        assert!(current_known);
        assert!(never_fixed(&current.accounts[0]));
        assert!(!never_allow_offered(
            never_fixed(&current.accounts[0]),
            current_known
        ));
        assert!(!never_fixed(&current.accounts[1]));
        assert!(never_allow_offered(
            never_fixed(&current.accounts[1]),
            current_known
        ));
    }

    #[test]
    fn r73_l2_non_ok_holder_with_empty_stored_profiles_renders_no_profile_rows() {
        let mut ubuntu = computer("ubuntu", "enrolled", "ubuntu-test");
        ubuntu.profiles = vec!["work".into(), "party".into()];
        for state in ["backup-only", "differs", "other-end"] {
            let mut l = login();
            l.fingerprint = B.into();
            l.holders = vec![holder("ubuntu", A, state)];
            assert!(profile_uses(&l, &ubuntu).is_empty(), "{state}");
            l.holders[0].profiles = vec![ProfileUse {
                name: "work".into(),
                state: "not-applied".into(),
            }];
            assert_eq!(profile_uses(&l, &ubuntu).len(), 2, "{state}");
        }
        let mut ok_login = login();
        ok_login.fingerprint = A.into();
        ok_login.holders = vec![holder("ubuntu", A, "ok")];
        assert_eq!(profile_uses(&ok_login, &ubuntu).len(), 2);
    }
}
