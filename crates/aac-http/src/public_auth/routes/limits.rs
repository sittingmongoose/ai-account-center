use super::{AuthRuntime, Config, Reply, RequestInfo, json, response, set_header};
use std::collections::HashMap;

#[derive(Default)]
pub(in super::super) struct Limits(HashMap<String, Hit>);

struct Hit {
    count: u32,
    end: i64,
}

pub(in super::super) struct Window {
    key: String,
    count: u32,
    max: u32,
    end: i64,
    now: i64,
    duration: i64,
}

impl Limits {
    pub(in super::super) fn check(
        &mut self,
        key: String,
        at: i64,
        max: u32,
        duration: i64,
    ) -> Window {
        self.0.retain(|_, hit| hit.end > at);
        let existing = self.0.get(&key);
        let count = existing.map_or(if self.0.len() >= 65_536 { max } else { 0 }, |hit| {
            hit.count
        });
        Window {
            key,
            count,
            max,
            end: existing.map_or(at + duration, |hit| hit.end),
            now: at,
            duration,
        }
    }
    pub(in super::super) fn refund(&mut self, window: &Window) {
        if let Some(hit) = self.0.get_mut(&window.key)
            && hit.end == window.end
        {
            hit.count = hit.count.saturating_sub(1);
            if hit.count == 0 {
                self.0.remove(&window.key);
            }
        }
    }

    pub(in super::super) fn spend(&mut self, window: &Window) {
        if !window.blocked() {
            self.0.insert(
                window.key.clone(),
                Hit {
                    count: window.count + 1,
                    end: window.end,
                },
            );
        }
    }
}

impl Window {
    pub(in super::super) fn blocked(&self) -> bool {
        self.count >= self.max
    }
    pub(in super::super) fn remaining(&self) -> u32 {
        self.max.saturating_sub(self.count.saturating_add(1))
    }
    fn seconds(&self) -> i64 {
        ((self.end - self.now + 999) / 1000).max(1)
    }
    pub(in super::super) fn headers(&self, mut reply: Reply) -> Reply {
        set_header(
            &mut reply,
            "ratelimit-policy",
            &format!("{};w={}", self.max, self.duration / 1000),
        );
        set_header(&mut reply, "ratelimit-limit", &self.max.to_string());
        set_header(
            &mut reply,
            "ratelimit-remaining",
            &self.remaining().to_string(),
        );
        set_header(&mut reply, "ratelimit-reset", &self.seconds().to_string());
        reply
    }
}

pub(in super::super) fn limited(client: &Window, applied: &Window, message: &str) -> Reply {
    let seconds = applied.seconds();
    let mut reply = response(
        429,
        json!({"error":message,"code":"rate_limited","retryAfterSeconds":seconds}),
    );
    set_header(&mut reply, "retry-after", &seconds.to_string());
    client.headers(reply)
}

#[derive(Default)]
pub(in super::super) struct Budget {
    client: Option<Window>,
    server: Option<Window>,
}

impl Budget {
    pub(in super::super) fn headers(&self, reply: Reply) -> Reply {
        if let Some(client) = &self.client {
            client.headers(reply)
        } else {
            reply
        }
    }
    pub(in super::super) fn tries_left(&self) -> u32 {
        self.client
            .iter()
            .chain(self.server.iter())
            .map(Window::remaining)
            .min()
            .unwrap_or(0)
    }
}

impl AuthRuntime {
    pub(in super::super) fn sign_in_budget(
        &mut self,
        config: &Config,
        req: &RequestInfo,
    ) -> Result<Budget, Reply> {
        const MESSAGE: &str = "Too many login attempts. Please try again later.";
        if !config.enabled {
            return Ok(Budget::default());
        }
        let client = self
            .login
            .check(req.connection.client_key(), req.at, 5, 900_000);
        if client.blocked() {
            return Err(limited(&client, &client, MESSAGE));
        }
        // Auth audit F3: the server-wide window covers every caller, not only proxied ones. A direct
        // IPv6 peer got 5 tries per /56 and no global cap, so one machine could walk its whole /56 —
        // and several machines could walk theirs — without meeting the 30-an-hour ceiling that
        // proxied callers do. `via_proxy` now only chooses the client key (`Connection::client_key`).
        let server = self
            .login_server
            .check("server".into(), req.at, 30, 3_600_000);
        if server.blocked() {
            return Err(limited(&client, &server, MESSAGE));
        }
        Ok(Budget {
            client: Some(client),
            server: Some(server),
        })
    }

    pub(in super::super) fn spend_login(&mut self, budget: &Budget, credential_refused: bool) {
        if let Some(client) = &budget.client {
            self.login.spend(client);
        }
        if credential_refused && let Some(server) = &budget.server {
            self.login_server.spend(server);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::public_auth::Overrides;
    use crate::public_auth::policy::Network;
    use axum::http::{HeaderMap, Method};

    /// A real `AuthRuntime` over a temporary dashboard root (`public_auth`'s own test builder), so
    /// the budget is exercised through the type the server uses, not a stand-in.
    fn runtime() -> (
        tempfile::TempDir,
        std::sync::Arc<std::sync::Mutex<AuthRuntime>>,
    ) {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().canonicalize().unwrap();
        let auth =
            crate::public_auth::DashboardAuth::open_with(root, Overrides::default(), 4, false)
                .unwrap();
        (home, auth.0.runtime.clone())
    }

    fn login(at: i64, peer: &str) -> RequestInfo {
        let headers = HeaderMap::new();
        RequestInfo {
            path: "/api/auth/login".into(),
            raw_path: "/api/auth/login".into(),
            query: None,
            method: Method::POST,
            body: json!({}),
            body_bytes: 2,
            json_content: true,
            has_body: true,
            connection: Network::default().connection(&headers, peer.parse().unwrap(), false),
            headers,
            tls: false,
            at,
        }
    }

    fn enabled() -> Config {
        Config {
            doc: json!({}),
            enabled: true,
            username: String::new(),
            hash: String::new(),
            managed_by_env: false,
            days: 30,
            network: Network::default(),
        }
    }

    /// Auth audit F3: thirty refused logins from thirty different /56s must block the thirty-first
    /// even though no single client key spent more than one try. On the base a direct peer never
    /// reached the server window, so its count stayed at zero and nothing ever blocked.
    #[test]
    fn the_server_login_window_covers_direct_clients() {
        let (_home, runtime) = runtime();
        let mut runtime = runtime.lock().unwrap();
        let config = enabled();
        for prefix in 0..30u16 {
            let req = login(
                1_000 + i64::from(prefix),
                &format!("2001:db8:{prefix:x}::1"),
            );
            let budget = runtime.sign_in_budget(&config, &req).expect("budget");
            assert!(
                budget.server.is_some(),
                "a proxy-less caller draws on the server window too"
            );
            runtime.spend_login(&budget, true);
        }
        let refused = runtime.sign_in_budget(&config, &login(2_000, "2001:db8:ffff::1"));
        assert!(
            refused.is_err(),
            "the 31st refused login is throttled server-wide"
        );
    }

    /// The server window is spent only by a refused credential: successful sign-ins from new clients
    /// never consume the shared budget.
    #[test]
    fn a_good_sign_in_never_spends_the_server_window() {
        let (_home, runtime) = runtime();
        let mut runtime = runtime.lock().unwrap();
        let config = enabled();
        for prefix in 0..40u16 {
            let req = login(
                1_000 + i64::from(prefix),
                &format!("2001:db8:{prefix:x}::1"),
            );
            let budget = runtime.sign_in_budget(&config, &req).expect("budget");
            runtime.spend_login(&budget, false);
        }
        assert!(
            runtime
                .sign_in_budget(&config, &login(3_000, "2001:db8:ffff::1"))
                .is_ok(),
            "forty good sign-ins leave the server window open"
        );
    }
}
