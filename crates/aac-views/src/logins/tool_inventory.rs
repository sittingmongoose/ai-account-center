use super::{DAY_MS, EXPIRING_DAYS, computer_label, provider_facts, relative};
use aac_api::logins::LoginRow;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ToolProvider {
    Codex,
    Antigravity,
    Muse,
    Cursor,
}

impl ToolProvider {
    pub const ALL: [Self; 4] = [Self::Codex, Self::Antigravity, Self::Muse, Self::Cursor];

    pub fn find(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|provider| provider.id() == id)
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
            Self::Muse => "muse",
            Self::Cursor => "cursor",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Antigravity => "Antigravity",
            Self::Muse => "Muse",
            Self::Cursor => "Cursor",
        }
    }
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
pub enum Location {
    CodexHome,
    T3Home,
    AntigravityCli,
    Muse,
    Cursor,
    Omp,
    SavedCopy,
    Unpublished,
}

impl Location {
    pub fn applies_to(self, provider: ToolProvider) -> bool {
        match self {
            Self::CodexHome => provider == ToolProvider::Codex,
            Self::T3Home => matches!(provider, ToolProvider::Codex | ToolProvider::Antigravity),
            Self::AntigravityCli => provider == ToolProvider::Antigravity,
            Self::Muse => provider == ToolProvider::Muse,
            Self::Cursor => provider == ToolProvider::Cursor,
            Self::Omp => provider != ToolProvider::Codex,
            Self::SavedCopy => matches!(provider, ToolProvider::Codex | ToolProvider::Antigravity),
            Self::Unpublished => true,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::CodexHome => "Codex home",
            Self::T3Home => "T3 instance home",
            Self::AntigravityCli => "Antigravity CLI",
            Self::Muse => "Muse sign-in",
            Self::Cursor => "Cursor app",
            Self::Omp => "OMP settings",
            Self::SavedCopy => "AAC saved copy",
            Self::Unpublished => "Not published",
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolLogin {
    pub account: Option<String>,
    pub location: Location,
    pub ends_at: Option<i64>,
    pub changed_at: Option<i64>,
    #[serde(default)]
    pub renewable: bool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Read {
    pub started_at: i64,
    pub read_at: i64,
    pub rows: Vec<ToolLogin>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ToolInventory {
    pub attempted_at: i64,
    pub last_read: Option<Read>,
}

fn row(
    host: &str,
    provider: ToolProvider,
    login: &ToolLogin,
    read: &Read,
    stale: bool,
    now: i64,
) -> LoginRow {
    let provider_id = provider.id();
    let provider_label = provider.label();
    let (kind, kind_label, tool, renewer) = provider_facts(provider_id);
    let (tool, renewer) = match login.location {
        Location::T3Home => (format!("T3 {provider_label}"), renewer),
        Location::Omp => (format!("OMP · {provider_label}"), "OMP itself"),
        Location::SavedCopy => (format!("AAC · {provider_label}"), "AAC"),
        Location::AntigravityCli => ("Antigravity CLI".into(), renewer),
        _ => (tool.into(), renewer),
    };
    let renewer = if provider == ToolProvider::Codex && login.renewable {
        "AAC"
    } else {
        renewer
    };
    let account = login.account.as_deref().unwrap_or("Account unknown");
    let (health, health_text) = match login.ends_at {
        _ if stale => ("unknown", "Last seen"),
        Some(at) if at <= now => ("ended", "Ended"),
        Some(at) if at - now <= EXPIRING_DAYS * DAY_MS => ("expiring", "Ends soon"),
        _ => ("ok", "Present"),
    };
    LoginRow {
        id: format!("{provider_id}:{host}:{tool}:{}", account.to_lowercase()),
        provider: provider_id.into(),
        provider_label: provider_label.into(),
        account: account.into(),
        computer: computer_label(host),
        tool,
        location: login.location.label().into(),
        kind: kind.into(),
        kind_label: kind_label.into(),
        ends_at: login.ends_at.and_then(aac_num::ecma::to_iso_string),
        ends_text: login
            .ends_at
            .map_or_else(|| "Not published".into(), |at| relative(at, now)),
        renewer: renewer.into(),
        health: health.into(),
        health_text: health_text.into(),
        read_at: aac_num::ecma::to_iso_string(read.read_at),
        last_changed_at: login.changed_at.and_then(aac_num::ecma::to_iso_string),
        ..LoginRow::default()
    }
}

type Snapshots = BTreeMap<(String, &'static str), ToolInventory>;

pub(super) fn lists_account(
    inventory: &Snapshots,
    provider: &str,
    computer: &str,
    email: &str,
) -> bool {
    inventory
        .iter()
        .any(|((host, candidate_provider), snapshot)| {
            *candidate_provider == provider
                && computer_label(host) == computer
                && snapshot.last_read.as_ref().is_some_and(|read| {
                    read.rows.iter().any(|login| {
                        login
                            .account
                            .as_deref()
                            .is_some_and(|account| account.eq_ignore_ascii_case(email))
                    })
                })
        })
}

type Health = Option<(&'static str, &'static str)>;

fn merge_health(previous: &mut Health, health: Health) {
    *previous = previous
        .iter()
        .copied()
        .chain(health)
        .min_by_key(|(kind, text)| (super::severity(kind), *text == "Working"));
}

pub(super) fn project(
    accounts: &[Value],
    inventory: &Snapshots,
    rows: &mut Vec<LoginRow>,
    notes: &mut Vec<String>,
    now: i64,
) {
    let Some(hosts) = aac_status::computers::registry().as_object() else {
        return;
    };
    let mut accounts_by_email = BTreeMap::<_, Health>::new();
    let mut accounts_by_computer = BTreeMap::<_, Health>::new();
    for account in accounts {
        let Some(provider) = account["provider"].as_str().and_then(ToolProvider::find) else {
            continue;
        };
        if let Some(email) = super::email_value(account.get("email")) {
            let health = (account["hidden"] != true).then(|| {
                super::status_health(
                    account["status"].as_str().unwrap_or(""),
                    account["badge"].as_str().unwrap_or(""),
                )
            });
            let email = email.to_lowercase();
            accounts_by_email
                .entry((provider.id(), email.clone()))
                .and_modify(|previous| merge_health(previous, health))
                .or_insert(health);
            let computer = super::name(account.get("host"))
                .or_else(|| super::name(account.get("platform")))
                .map(|host| computer_label(&host));
            accounts_by_computer
                .entry((provider.id(), email, computer))
                .and_modify(|previous| merge_health(previous, health))
                .or_insert(health);
        }
    }
    for host in hosts.keys() {
        let mut unread = Vec::new();
        for provider in ToolProvider::ALL {
            let snapshot = inventory.get(&(host.clone(), provider.id()));
            let Some((read, stale)) = snapshot.and_then(|snapshot| {
                snapshot
                    .last_read
                    .as_ref()
                    .map(|read| (read, snapshot.attempted_at > read.started_at))
            }) else {
                unread.push(provider.label());
                continue;
            };
            let label = computer_label(host);
            for login in &read.rows {
                let email = login.account.as_ref().map(|email| email.to_lowercase());
                if email
                    .as_ref()
                    .and_then(|email| accounts_by_email.get(&(provider.id(), email.clone())))
                    == Some(&None)
                {
                    continue;
                }
                let dashboard_health = email.and_then(|email| {
                    accounts_by_computer
                        .get(&(provider.id(), email.clone(), Some(label.clone())))
                        .or_else(|| accounts_by_computer.get(&(provider.id(), email, None)))
                });
                let mut projected = row(host, provider, login, read, stale, now);
                if let Some(Some((kind, text))) = dashboard_health
                    && (*kind == "needs_you"
                        || (projected.health_text == "Present" && *text != "Working"))
                {
                    projected.health = (*kind).into();
                    projected.health_text = (*text).into();
                }
                rows.push(projected);
            }
            if stale && read.rows.is_empty() {
                notes.push(format!(
                    "{} · {} read failed. Last read {}.",
                    computer_label(host),
                    provider.label(),
                    super::ago(read.read_at, now)
                ));
            }
        }
        if !unread.is_empty() {
            notes.push(format!(
                "{} · {} not read yet.",
                computer_label(host),
                unread.join(", ")
            ));
        }
    }
}
