//! The requests Accounts and Settings send (`public/account-actions.mjs`, the `requests` table).
//!
//! One builder per action, so a caller names the action instead of writing a path: the method, the path with its id
//! encoded the way the page encodes it (`encodeURIComponent`), and the JSON body. A write always carries a body,
//! `{}` included — the server wants `application/json` even when there is nothing to say; only a read has no body.
//!
//! Bodies come out with their keys in alphabetical order (`serde_json`'s map). A JSON object has no order, so the
//! bytes differ from the page's and the value does not; a test compares values.
//!
//! The routes are not this page's invention: the three tests at the bottom hold them against the page's own action
//! names, against the two route inventories (`config/rust-service-routes.json`, `tests/spec/routes.json`) and
//! against the native host's router (`crates/aac-http/src/public_auth/lifecycle_host.rs`), so a path that no
//! service answers cannot pass.

use serde_json::{Value, json};

const VISIBILITY: &str = "/api/accounts/visibility";
const ADD: &str = "/api/accounts/add";
const PREFERENCES: &str = "/api/accounts/preferences";

/// One request as the page sends it: the method, the path (its ids encoded) and the JSON body, if it has one.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub method: &'static str,
    pub path: String,
    pub body: Option<Value>,
}

impl Request {
    fn read(path: String) -> Self {
        Self {
            method: "GET",
            path,
            body: None,
        }
    }

    fn write(method: &'static str, path: String, body: Value) -> Self {
        Self {
            method,
            path,
            body: Some(body),
        }
    }
}

/// `encodeURIComponent`, which is what the page puts in a path: everything but `A-Z a-z 0-9 - _ . ! ~ * ' ( )` is
/// percent-encoded, byte by byte, so a non-ASCII id becomes its UTF-8 bytes.
pub fn enc(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// What a rename sends for the owner's email: the row may have no field at all, or it may be cleared with a `null`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Email<'a> {
    /// The row offers no email field: the key is not in the body.
    Absent,
    /// The field is empty: the key is `null`, which clears it.
    Clear,
    /// The owner typed an address.
    Set(&'a str),
}

// ---------------------------------------------------------------- accounts and visibility

/// Every provider and account, with what each one is doing.
pub fn registry() -> Request {
    Request::read("/api/accounts/registry".into())
}

/// The providers hidden from the dashboard (the server merges a partial body, so another browser's list is kept).
pub fn visibility(hidden_providers: &[String]) -> Request {
    Request::write(
        "PUT",
        VISIBILITY.into(),
        json!({ "hiddenProviders": hidden_providers }),
    )
}

/// The providers hidden from the tray.
pub fn tray_visibility(hidden_providers: &[String]) -> Request {
    Request::write(
        "PUT",
        VISIBILITY.into(),
        json!({ "trayHiddenProviders": hidden_providers }),
    )
}

/// One account's own switches: the accounts hidden from the dashboard.
pub fn account_visibility(hidden_account_ids: &[String]) -> Request {
    Request::write(
        "PUT",
        VISIBILITY.into(),
        json!({ "hiddenAccountIds": hidden_account_ids }),
    )
}

/// And the same for the tray.
pub fn tray_account_visibility(hidden_account_ids: &[String]) -> Request {
    Request::write(
        "PUT",
        VISIBILITY.into(),
        json!({ "trayHiddenAccountIds": hidden_account_ids }),
    )
}

/// One switch: what to hide and what to show for that key, in one round trip.
pub fn visibility_delta(key: &str, hide: &[String], show: &[String]) -> Request {
    let mut delta = serde_json::Map::new();
    delta.insert("hide".into(), json!(hide));
    delta.insert("show".into(), json!(show));
    let mut body = serde_json::Map::new();
    body.insert(key.to_string(), Value::Object(delta));
    Request::write("PATCH", VISIBILITY.into(), Value::Object(body))
}

/// A Codex profile by name (`codex --profile-name`).
pub fn add_codex(profile_name: &str) -> Request {
    Request::write(
        "POST",
        ADD.into(),
        json!({ "provider": "codex", "profileName": profile_name }),
    )
}

/// A Claude profile by id, with the label and the email a new profile signs in as when the form offers them.
pub fn add_claude(profile_id: &str, name: Option<&str>, email: Option<&str>) -> Request {
    let mut body = serde_json::Map::new();
    body.insert("provider".into(), json!("claude"));
    body.insert("profileId".into(), json!(profile_id));
    if let Some(name) = name.filter(|name| !name.is_empty()) {
        body.insert("label".into(), json!(name));
    }
    if let Some(email) = email.filter(|email| !email.is_empty()) {
        body.insert("email".into(), json!(email));
    }
    Request::write("POST", ADD.into(), Value::Object(body))
}

/// Open a Claude profile on one platform.
pub fn open_claude(profile_id: &str, platform: &str) -> Request {
    Request::write(
        "POST",
        format!("/api/claude/desktop-profiles/{}/open", enc(profile_id)),
        json!({ "platform": platform }),
    )
}

/// An API key (or a Climate key) for one provider, with the row's display name when it has one.
pub fn add_key(provider: &str, key: &str, name: Option<&str>) -> Request {
    let mut body = serde_json::Map::new();
    body.insert("provider".into(), json!(provider));
    body.insert("key".into(), json!(key));
    if let Some(name) = name.filter(|name| !name.is_empty()) {
        body.insert("label".into(), json!(name));
    }
    Request::write("POST", ADD.into(), Value::Object(body))
}

/// Rename one account, and set, clear or leave alone the owner's display email.
pub fn rename_account(id: &str, label: &str, email: Email<'_>) -> Request {
    let mut body = serde_json::Map::new();
    body.insert("label".into(), json!(label));
    match email {
        Email::Absent => {}
        Email::Clear => {
            body.insert("email".into(), Value::Null);
        }
        Email::Set(email) => {
            body.insert("email".into(), json!(email));
        }
    }
    Request::write(
        "PATCH",
        format!("/api/accounts/{}", enc(id)),
        Value::Object(body),
    )
}

/// A provider's own account, signed in through the browser (Claude, Antigravity, …).
pub fn add_session(provider: &str) -> Request {
    Request::write("POST", ADD.into(), json!({ "provider": provider }))
}

/// A supervised profile: the provider and the profile name the CLI runs under.
pub fn add_supervised(provider: &str, profile_name: &str) -> Request {
    Request::write(
        "POST",
        ADD.into(),
        json!({ "provider": provider, "profileName": profile_name }),
    )
}

/// Sign one account in again (the answer carries the job to poll).
pub fn sign_in_again(id: &str) -> Request {
    Request::write(
        "POST",
        format!("/api/accounts/{}/signin-again", enc(id)),
        json!({}),
    )
}

/// Replace one account's key.
pub fn replace_key(id: &str, key: &str) -> Request {
    Request::write(
        "PUT",
        format!("/api/accounts/{}/key", enc(id)),
        json!({ "key": key }),
    )
}

/// The pasted web sessions, one per surface.
pub fn web_sessions() -> Request {
    Request::read("/api/accounts/web-session".into())
}

/// Save one surface's pasted session (the body is the surface's own shape).
pub fn save_web_session(surface: &str, body: Value) -> Request {
    Request::write(
        "PUT",
        format!("/api/accounts/web-session/{}", enc(surface)),
        body,
    )
}

/// Forget one surface's session, or only one account's copy of it.
pub fn delete_web_session(surface: &str, account_id: Option<&str>) -> Request {
    let path = format!("/api/accounts/web-session/{}", enc(surface));
    match account_id {
        Some(id) => Request::write("DELETE", path, json!({ "accountId": id })),
        None => Request::write("DELETE", path, json!({})),
    }
}

/// Remove: the question (what goes with it), then the commit with the one-use token.
pub fn remove_ask(id: &str) -> Request {
    Request::write(
        "POST",
        format!("/api/accounts/{}/remove", enc(id)),
        json!({}),
    )
}

/// The commit; `confirm` is the typed account name when the server asked for it.
pub fn remove_commit(id: &str, confirmation_token: &str, confirm: Option<&str>) -> Request {
    let mut body = serde_json::Map::new();
    body.insert("confirmationToken".into(), json!(confirmation_token));
    if let Some(confirm) = confirm {
        body.insert("confirm".into(), json!(confirm));
    }
    Request::write(
        "POST",
        format!("/api/accounts/{}/remove", enc(id)),
        Value::Object(body),
    )
}

/// Open the account in its tool.
pub fn open_app(id: &str, platform: &str) -> Request {
    Request::write(
        "POST",
        format!("/api/accounts/{}/open", enc(id)),
        json!({ "platform": platform }),
    )
}

/// Re-check one account's usage now (the body says what to re-check, when the row knows).
pub fn recheck(id: &str, body: Option<Value>) -> Request {
    Request::write(
        "POST",
        format!("/api/accounts/{}/recheck", enc(id)),
        body.unwrap_or_else(|| json!({})),
    )
}

/// Restore from the trash: the question, then the commit.
pub fn restore_ask(trash_id: &str) -> Request {
    Request::write(
        "POST",
        format!("/api/accounts/trash/{}/restore", enc(trash_id)),
        json!({}),
    )
}

pub fn restore_commit(trash_id: &str, confirmation_token: &str) -> Request {
    Request::write(
        "POST",
        format!("/api/accounts/trash/{}/restore", enc(trash_id)),
        json!({ "confirmationToken": confirmation_token }),
    )
}

/// Purge one trashed account for good: the question (how much it costs), then the commit.
pub fn purge_ask(trash_id: &str) -> Request {
    Request::write(
        "POST",
        format!("/api/accounts/trash/{}/purge", enc(trash_id)),
        json!({}),
    )
}

pub fn purge_commit(trash_id: &str, confirmation_token: &str, confirm: &str) -> Request {
    Request::write(
        "POST",
        format!("/api/accounts/trash/{}/purge", enc(trash_id)),
        json!({ "confirmationToken": confirmation_token, "confirm": confirm }),
    )
}

/// Antigravity's local profiles.
pub fn agy_profiles() -> Request {
    Request::read("/api/antigravity/profiles".into())
}

/// One sign-in job: what the browser is doing, and whether it wants a code.
pub fn job(job_id: &str) -> Request {
    Request::read(format!("/api/accounts/signin-jobs/{}", enc(job_id)))
}

pub fn cancel_job(job_id: &str) -> Request {
    Request::write(
        "POST",
        format!("/api/accounts/signin-jobs/{}/cancel", enc(job_id)),
        json!({}),
    )
}

pub fn submit_code(job_id: &str, code: &str) -> Request {
    Request::write(
        "POST",
        format!("/api/accounts/signin-jobs/{}/code", enc(job_id)),
        json!({ "code": code }),
    )
}

// ---------------------------------------------------------------- the owner's session

/// Whether the page is signed in, and as whom.
pub fn session() -> Request {
    Request::read("/api/auth/session".into())
}

/// The devices signed in to this server.
pub fn devices() -> Request {
    Request::read("/api/auth/devices".into())
}

/// Whether the local network may sign in without a password.
pub fn network() -> Request {
    Request::read("/api/auth/network".into())
}

pub fn set_network(trust_local_network: bool) -> Request {
    Request::write(
        "PUT",
        "/api/auth/network".into(),
        json!({ "trustLocalNetwork": trust_local_network }),
    )
}

/// How long a session lasts, in days.
pub fn session_lifetime(days: i64) -> Request {
    Request::write(
        "PUT",
        "/api/auth/session-lifetime".into(),
        json!({ "days": days }),
    )
}

/// The page's own preferences (theme, density, what each card shows).
pub fn preferences() -> Request {
    Request::read(PREFERENCES.into())
}

pub fn save_preferences(preferences: Value) -> Request {
    Request::write("PUT", PREFERENCES.into(), preferences)
}

pub fn patch_preferences(preferences: Value) -> Request {
    Request::write("PATCH", PREFERENCES.into(), preferences)
}

/// Claude's history snapshots: keep the ones in use, drop the rest.
pub fn cleanup_snapshots() -> Request {
    Request::write(
        "POST",
        "/api/claude/history-snapshots/cleanup".into(),
        json!({}),
    )
}

/// Change the dashboard's password, and say whether the other browsers go.
pub fn password(
    current_password: &str,
    new_password: &str,
    sign_out_other_browsers: bool,
) -> Request {
    Request::write(
        "POST",
        "/api/auth/password".into(),
        json!({
            "currentPassword": current_password,
            "newPassword": new_password,
            "signOutOtherBrowsers": sign_out_other_browsers,
        }),
    )
}

pub fn revoke_others() -> Request {
    Request::write("POST", "/api/auth/sessions/revoke-others".into(), json!({}))
}

pub fn revoke_device(id: &str) -> Request {
    Request::write(
        "DELETE",
        format!("/api/auth/devices/{}", enc(id)),
        json!({}),
    )
}

pub fn revoke_all() -> Request {
    Request::write(
        "POST",
        "/api/auth/devices/revoke-all".into(),
        json!({ "signOutOtherBrowsers": true }),
    )
}

pub fn logout() -> Request {
    Request::write("POST", "/api/auth/logout".into(), json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An id or a name a route builder encodes, kept in one place so the route test can find it again.
    const ID: &str = "id 1/x";

    fn list(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    /// Every action the page has, with one request built from it. The name is the JavaScript key it ports, so the
    /// first test can prove there is one builder per action and no action without one.
    fn page_requests() -> Vec<(&'static str, Request)> {
        let hidden = list(&["cursor"]);
        let ids = list(&["a1"]);
        let prefs = json!({ "theme": "dark" });
        vec![
            ("registry", registry()),
            ("visibility", visibility(&hidden)),
            ("trayVisibility", tray_visibility(&hidden)),
            ("accountVisibility", account_visibility(&ids)),
            ("trayAccountVisibility", tray_account_visibility(&ids)),
            ("visibilityDelta", visibility_delta("providers", &ids, &ids)),
            ("addCodex", add_codex("work")),
            (
                "addClaude",
                add_claude("work-2", Some("Work"), Some("a@b.c")),
            ),
            ("openClaude", open_claude(ID, "darwin")),
            ("addKey", add_key("cursor", "sk-x", Some("Work"))),
            (
                "renameAccount",
                rename_account(ID, "Work", Email::Set("a@b.c")),
            ),
            ("addSession", add_session("claude")),
            ("addSupervised", add_supervised("codex", "work")),
            ("signInAgain", sign_in_again(ID)),
            ("replaceKey", replace_key(ID, "sk-y")),
            ("webSessions", web_sessions()),
            (
                "saveWebSession",
                save_web_session(ID, json!({ "cookies": [] })),
            ),
            ("deleteWebSession", delete_web_session(ID, Some("a1"))),
            ("removeAsk", remove_ask(ID)),
            ("removeCommit", remove_commit(ID, "tok", Some("Work"))),
            ("openApp", open_app(ID, "linux")),
            ("recheck", recheck(ID, None)),
            ("restoreAsk", restore_ask(ID)),
            ("restoreCommit", restore_commit(ID, "tok")),
            ("purgeAsk", purge_ask(ID)),
            ("purgeCommit", purge_commit(ID, "tok", "Work")),
            ("agyProfiles", agy_profiles()),
            ("job", job(ID)),
            ("cancelJob", cancel_job(ID)),
            ("submitCode", submit_code(ID, "123456")),
            ("session", session()),
            ("devices", devices()),
            ("network", network()),
            ("setNetwork", set_network(true)),
            ("sessionLifetime", session_lifetime(14)),
            ("preferences", preferences()),
            ("savePreferences", save_preferences(prefs.clone())),
            ("patchPreferences", patch_preferences(prefs.clone())),
            ("cleanupSnapshots", cleanup_snapshots()),
            ("password", password("old", "new", true)),
            ("revokeOthers", revoke_others()),
            ("revokeDevice", revoke_device(ID)),
            ("revokeAll", revoke_all()),
            ("logout", logout()),
        ]
    }

    /// The action names the page's `requests` table has, read from its source.
    fn page_action_names(page: &str) -> Vec<String> {
        let start = page
            .find("export const requests = Object.freeze({")
            .expect("the page's requests table");
        let block = &page[start..];
        let end = block.find("\n});").expect("the end of the requests table");
        block[..end]
            .lines()
            .filter_map(|line| {
                let line = line.trim();
                if line.starts_with("//") || !line.contains(':') {
                    return None;
                }
                line.split(':').next().map(str::to_string).filter(|name| {
                    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric())
                })
            })
            .collect()
    }

    #[test]
    fn every_action_has_one_builder_and_no_action_is_missing() {
        const PAGE: &str = include_str!("../../../public/account-actions.mjs");
        let page = page_action_names(PAGE);
        let mut mine: Vec<String> = page_requests()
            .into_iter()
            .map(|(name, _)| name.to_string())
            .collect();
        mine.sort();
        let mut theirs = page.clone();
        theirs.sort();
        assert_eq!(theirs.len(), 44, "the page's requests table: {theirs:?}");
        assert_eq!(mine, theirs);
    }

    /// A route template as one shape: every `:name` and `{name}` becomes `:param`, so a builder's path can be
    /// compared with an inventory's template whatever the parameter is called.
    fn normalize(path: &str) -> String {
        let mut out = Vec::new();
        for segment in path.split('/') {
            let parameter =
                segment.starts_with(':') || (segment.starts_with('{') && segment.ends_with('}'));
            out.push(if parameter { ":param" } else { segment });
        }
        out.join("/")
    }

    /// The path a builder makes, with the sentinel id turned back into a parameter.
    fn shape(request: &Request) -> String {
        let sentinel = enc(ID);
        let path = request.path.replace(&format!("/{sentinel}"), "/:param");
        // An id is one segment; a surface name and a job id are one too, so the sentinel is the only thing to undo.
        assert!(
            !path.contains(&sentinel),
            "{} keeps the sentinel in a place the test cannot undo",
            request.path
        );
        path
    }

    #[test]
    fn every_request_is_a_route_a_service_declares() {
        const RUST_TABLE: &str = include_str!("../../../../config/rust-service-routes.json");
        const TS_TABLE: &str = include_str!("../../../../tests/spec/routes.json");
        const NATIVE: &str =
            include_str!("../../../../crates/aac-http/src/public_auth/lifecycle_host.rs");

        // The two inventories name a method; the native host's router answers any method on a path.
        let mut declared: Vec<(Option<String>, String)> = Vec::new();
        for table in [RUST_TABLE, TS_TABLE] {
            let rows: Vec<Value> = serde_json::from_str(table).expect("a route table");
            for row in rows {
                let method = row["method"].as_str().map(str::to_string);
                let path = row["path"].as_str().expect("a path");
                declared.push((method, normalize(path)));
            }
        }
        let router = NATIVE
            .split_once("pub(super) fn router(&self)")
            .expect("the native host's router")
            .1
            .split_once("] {")
            .expect("the router's path list")
            .0;
        for line in router.lines() {
            if let Some(path) = line
                .trim()
                .strip_prefix('"')
                .and_then(|l| l.split('"').next())
            {
                declared.push((None, normalize(path)));
            }
        }

        let mut unanswered = Vec::new();
        for (name, request) in page_requests() {
            let path = shape(&request);
            let answered = declared.iter().any(|(_, template)| template == &path);
            let method = declared.iter().any(|(declared, template)| {
                template == &path && declared.as_deref().is_none_or(|m| m == request.method)
            });
            if !answered || !method {
                unanswered.push(format!(
                    "{name}: {} {} (path declared: {answered}, method: {method})",
                    request.method, request.path
                ));
            }
        }
        assert!(unanswered.is_empty(), "{unanswered:#?}");
    }

    #[test]
    fn ids_are_encoded_the_way_the_page_encodes_them() {
        // account-actions.mjs's `enc` is encodeURIComponent.
        assert_eq!(enc("id 1/x"), "id%201%2Fx");
        for (plain, encoded) in [
            ("a-b_c.d", "a-b_c.d"),
            ("!~*'()", "!~*'()"),
            ("a:b", "a%3Ab"),
            ("a+b", "a%2Bb"),
            ("a%b", "a%25b"),
            ("a&b=c", "a%26b%3Dc"),
            ("é", "%C3%A9"),
            ("日本", "%E6%97%A5%E6%9C%AC"),
        ] {
            assert_eq!(enc(plain), encoded, "{plain}");
        }
        assert_eq!(
            job("a b").path,
            "/api/accounts/signin-jobs/a%20b",
            "a path segment, not a query"
        );
    }

    #[test]
    fn a_write_always_sends_a_body_and_a_read_never_does() {
        for (name, request) in page_requests() {
            match request.method {
                "GET" => assert_eq!(request.body, None, "{name} is a read"),
                _ => assert!(request.body.is_some(), "{name} is a write"),
            }
        }
        assert_eq!(remove_ask("a").body, Some(json!({})));
        assert_eq!(logout().body, Some(json!({})));
        assert_eq!(
            revoke_all().body,
            Some(json!({ "signOutOtherBrowsers": true })),
            "every other browser goes"
        );
    }

    #[test]
    fn the_bodies_carry_only_what_the_js_sends() {
        // addClaude's `...(name ? {label} : {})`: an empty field sends no key at all.
        assert_eq!(
            add_claude("work", None, Some("")).body,
            Some(json!({ "provider": "claude", "profileId": "work" }))
        );
        assert_eq!(
            add_key("cursor", "sk-x", None).body,
            Some(json!({ "provider": "cursor", "key": "sk-x" }))
        );
        // The visibility table is merged: four writes, one route, four different keys.
        assert_eq!(
            visibility_delta("trayHiddenAccountIds", &list(&["a"]), &list(&["b"])).body,
            Some(json!({ "trayHiddenAccountIds": { "hide": ["a"], "show": ["b"] } }))
        );
        // A rename with no email field, an empty one, and a typed one.
        assert_eq!(
            rename_account("a", "Work", Email::Absent).body,
            Some(json!({ "label": "Work" }))
        );
        assert_eq!(
            rename_account("a", "Work", Email::Clear).body,
            Some(json!({ "label": "Work", "email": null }))
        );
        assert_eq!(
            rename_account("a", "Work", Email::Set("x@y.z")).body,
            Some(json!({ "label": "Work", "email": "x@y.z" }))
        );
        // Delete a session for one account, or for the surface.
        assert_eq!(
            delete_web_session("claude", None).body,
            Some(json!({})),
            "no account means the whole surface"
        );
        // A remove asks for the token; a purge commit also wants the typed name.
        assert_eq!(
            remove_commit("a", "tok", None).body,
            Some(json!({ "confirmationToken": "tok" }))
        );
        assert_eq!(
            purge_commit("a", "tok", "Work").body,
            Some(json!({ "confirmationToken": "tok", "confirm": "Work" }))
        );
        assert_eq!(
            password("old", "new", false).body,
            Some(json!({
                "currentPassword": "old",
                "newPassword": "new",
                "signOutOtherBrowsers": false,
            }))
        );
        // A re-check with nothing to say still sends `{}`.
        assert_eq!(recheck("a", None).body, Some(json!({})));
        assert_eq!(
            recheck("a", Some(json!({ "stream": "codex" }))).body,
            Some(json!({ "stream": "codex" }))
        );
    }

    #[test]
    fn the_routes_read_back_as_the_page_writes_them() {
        assert_eq!(registry().path, "/api/accounts/registry");
        assert_eq!(web_sessions().path, "/api/accounts/web-session");
        assert_eq!(
            save_web_session("claude", json!({})).path,
            "/api/accounts/web-session/claude"
        );
        assert_eq!(sign_in_again("a").path, "/api/accounts/a/signin-again");
        assert_eq!(remove_ask("a").path, "/api/accounts/a/remove");
        assert_eq!(open_app("a", "linux").path, "/api/accounts/a/open");
        assert_eq!(recheck("a", None).path, "/api/accounts/a/recheck");
        assert_eq!(replace_key("a", "k").path, "/api/accounts/a/key");
        assert_eq!(
            restore_commit("t", "tok").path,
            "/api/accounts/trash/t/restore"
        );
        assert_eq!(purge_ask("t").path, "/api/accounts/trash/t/purge");
        assert_eq!(job("j").path, "/api/accounts/signin-jobs/j");
        assert_eq!(cancel_job("j").path, "/api/accounts/signin-jobs/j/cancel");
        assert_eq!(
            submit_code("j", "1").path,
            "/api/accounts/signin-jobs/j/code"
        );
        assert_eq!(session().path, "/api/auth/session");
        assert_eq!(devices().path, "/api/auth/devices");
        assert_eq!(network().path, "/api/auth/network");
        assert_eq!(session_lifetime(7).path, "/api/auth/session-lifetime");
        assert_eq!(revoke_device("d").path, "/api/auth/devices/d");
        assert_eq!(revoke_all().path, "/api/auth/devices/revoke-all");
        assert_eq!(logout().path, "/api/auth/logout");
        assert_eq!(preferences().path, "/api/accounts/preferences");
        assert_eq!(
            cleanup_snapshots().path,
            "/api/claude/history-snapshots/cleanup"
        );
        assert_eq!(agy_profiles().path, "/api/antigravity/profiles");
        assert_eq!(
            open_claude("p", "darwin").path,
            "/api/claude/desktop-profiles/p/open"
        );
    }
}
