use super::{LoginEventSink, NativeOwners};
use crate::{
    account_reads::public_account_id,
    agent_transport::{LoginReply, Selector},
    public_auth::{DashboardAccess, Method, Reply, Request, error, lifecycle, now, storage},
};
use aac_api::login_delivery::{
    DELIVERY_VIEW_VERSION, DeliveredLogin, DeliveryAccount, DeliveryComputer, DeliveryKind,
    DeliveryReceipt, DeliveryResult, DeliveryView, LoginHolder, ProfileUse,
};
use aac_core::Cause;
use aac_files::claude_profile_settings;
use aac_files::credential::{self, Kind, Refusal};
use aac_files::login_rollback::valid_name;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    pin::Pin as Pin_,
};

mod activity;
mod tool_use;

pub(crate) use activity::LoginAttention;

pub(super) const PATH: &str = "/api/accounts/logins/delivery";
const REGISTRY_ROW: &str = "login-registry";
const DEADLINE_MS: u64 = 20_000;
pub(crate) const DAY_MS: i64 = 86_400_000;
pub(crate) const EXPIRING_DAYS: i64 = 30;
const MAX_LOGINS: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    View,
    Check,
    Put,
    Copy,
    Remove,
    Trust,
    NeverDeliver,
    Apply,
    Unapply,
}

pub(super) fn route(method: &Method, path: &str) -> Option<Action> {
    let path = path.strip_suffix('/').unwrap_or(path);
    let tail = path.strip_prefix(PATH)?;
    match (method, tail) {
        (&Method::GET | &Method::HEAD | &Method::OPTIONS, "") => Some(Action::View),
        (&Method::POST | &Method::OPTIONS, "/check") => Some(Action::Check),
        (&Method::POST | &Method::OPTIONS, "/put") => Some(Action::Put),
        (&Method::POST | &Method::OPTIONS, "/copy") => Some(Action::Copy),
        (&Method::POST | &Method::OPTIONS, "/remove") => Some(Action::Remove),
        (&Method::POST | &Method::OPTIONS, "/trust") => Some(Action::Trust),
        (&Method::POST | &Method::OPTIONS, "/never-deliver") => Some(Action::NeverDeliver),
        (&Method::POST | &Method::OPTIONS, "/apply") => Some(Action::Apply),
        (&Method::POST | &Method::OPTIONS, "/unapply") => Some(Action::Unapply),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refuse {
    InvalidBody,
    Secure,
    NeverDeliver,
    Rotating,
    NotStatic,
    UnknownAccount,
    UnknownLogin,
    UnknownComputer,
    Identity,
    Confirm,
    TooMany,
    Registry,
    ActivityStore,
    Unavailable,
}

impl Refuse {
    pub(super) fn reply(self) -> Reply {
        use Refuse::*;
        match self {
            InvalidBody => lifecycle::invalid_action_body(),
            Secure => error(
                403,
                "secure_transport_required",
                "Use the secure dashboard address (HTTPS or a tunnel) for keys and sign-in codes.",
            ),
            NeverDeliver => error(
                403,
                "account_never_deliver",
                "This account is marked never deliver. Central login delivery is disabled for it. Nothing was sent.",
            ),
            Rotating => error(
                422,
                "rotating_signin_refused",
                "Sign-ins that renew themselves stay on their own computer. Only a Claude setup-token token or an API key can be delivered. Nothing was sent.",
            ),
            NotStatic => error(
                422,
                "not_a_static_login",
                "That is not a Claude setup-token token or an API key this provider takes. Nothing was sent.",
            ),
            UnknownAccount => error(404, "unknown_account", "That account was not found."),
            UnknownLogin => error(404, "unknown_login", "That login was not found."),
            UnknownComputer => error(
                400,
                "unknown_computer",
                "Pick computers from the list. Nothing was sent.",
            ),
            Identity => error(
                409,
                "identity_mismatch",
                "That login belongs to another account or kind. Nothing was changed.",
            ),
            Confirm => error(
                409,
                "confirmation_required",
                "Confirm this change on the page first: the login changed since the page read it.",
            ),
            TooMany => error(
                409,
                "too_many_logins",
                "The most delivered logins are already kept.",
            ),
            Registry => error(
                503,
                "registry_unavailable",
                "The login list could not be read or saved safely.",
            ),
            ActivityStore => error(
                503,
                "activity_store_unavailable",
                "The activity store has not taken the recent login changes yet. Removing a login still works. Try again when the store is back.",
            ),
            Unavailable => error(
                503,
                "delivery_unavailable",
                "Login delivery is not available on this server.",
            ),
        }
    }
}

fn refusal(why: Refusal) -> Refuse {
    match why {
        Refusal::Rotating => Refuse::Rotating,
        Refusal::Unknown => Refuse::NotStatic,
    }
}

pub(super) type NewerFields = Map<String, Value>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Registry {
    pub(super) version: u32,
    pub(super) checked_at: Option<String>,
    #[serde(default)]
    pub(super) computers: Vec<Pin>,
    #[serde(default)]
    pub(super) notes: Vec<Note>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) never_deliver: Vec<String>,
    pub(super) logins: Vec<Entry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pending_events: Vec<aac_store::logins::Record>,
    #[serde(flatten)]
    pub(super) newer: NewerFields,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Note {
    pub(super) computer: String,
    pub(super) state: String,
    pub(super) host: String,
    #[serde(flatten)]
    pub(super) newer: NewerFields,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SeenComputer {
    pub(super) key: String,
    pub(super) host: String,
    #[serde(flatten)]
    pub(super) newer: NewerFields,
}

impl SeenComputer {
    fn from_id(id: credential::ComputerId) -> Self {
        Self {
            key: id.key,
            host: id.host,
            newer: NewerFields::new(),
        }
    }

    fn as_id(&self) -> credential::ComputerId {
        credential::ComputerId {
            key: self.key.clone(),
            host: self.host.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct StoredProfileUse {
    pub(super) name: String,
    pub(super) state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) folder: Option<String>,
    #[serde(flatten)]
    pub(super) newer: NewerFields,
}

impl StoredProfileUse {
    #[cfg(test)]
    fn from_use(profile: ProfileUse) -> Self {
        Self {
            name: profile.name,
            state: profile.state,
            folder: None,
            newer: NewerFields::new(),
        }
    }

    fn to_use(&self) -> ProfileUse {
        ProfileUse {
            name: self.name.clone(),
            state: self.state.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Pin {
    pub(super) computer: String,
    pub(super) key: String,
    pub(super) host: String,
    pub(super) enrolled_at: String,
    pub(super) seen: Option<SeenComputer>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) profiles: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) tools: Option<Vec<tool_use::PinTool>>,
    #[serde(flatten)]
    pub(super) newer: NewerFields,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Entry {
    pub(super) login_id: String,
    pub(super) kind: Kind,
    pub(super) provider: String,
    pub(super) account: String,
    pub(super) fingerprint: Option<String>,
    pub(super) expires_at: Option<String>,
    pub(super) created_at: String,
    pub(super) holders: Vec<Holder>,
    #[serde(flatten)]
    pub(super) newer: NewerFields,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Holder {
    pub(super) computer: String,
    pub(super) fingerprint: Option<String>,
    pub(super) delivered_at: String,
    pub(super) seen: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) profiles: Option<Vec<StoredProfileUse>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) applied_fingerprints: BTreeMap<String, String>,
    #[serde(default)]
    pub(super) expires_at: Option<String>,
    #[serde(default)]
    pub(super) end_seen: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) applied_tools: BTreeMap<String, String>,
    #[serde(flatten)]
    pub(super) newer: NewerFields,
}

impl Registry {
    pub(super) fn parse(bytes: &[u8]) -> Option<Self> {
        let doc: Self = serde_json::from_slice(bytes).ok()?;
        let fp = |f: &Option<String>| f.as_deref().is_none_or(credential::valid_fingerprint);
        let valid_profile_use = |u: &StoredProfileUse| {
            valid_name(&u.name)
                && u.folder
                    .as_deref()
                    .is_none_or(claude_profile_settings::valid_folder_key)
                && matches!(
                    u.state.as_str(),
                    "applied" | "other-token" | "not-applied" | "unreadable"
                )
        };
        let valid = doc.version == 1
            && doc.logins.len() <= MAX_LOGINS
            && doc.pending_events.len() <= aac_store::logins::BATCH_LIMIT
            && doc.computers.iter().all(|p| {
                credential::valid_computer_key(&p.key)
                    && credential::valid_host(&p.host)
                    && p.seen.as_ref().is_none_or(|seen| {
                        credential::valid_computer_key(&seen.key)
                            && credential::valid_host(&seen.host)
                    })
                    && p.profiles.len() <= 64
                    && p.profiles.iter().all(|name| valid_name(name))
                    && p.tools.as_deref().is_none_or(tool_use::valid_pin_tools)
            })
            && doc.computers.iter().enumerate().all(|(i, p)| {
                doc.computers[i + 1..]
                    .iter()
                    .all(|q| q.key != p.key && q.computer != p.computer)
            })
            && doc.never_deliver.len() <= MAX_LOGINS
            && doc
                .never_deliver
                .iter()
                .all(|id| credential::valid_account(id))
            && doc
                .never_deliver
                .iter()
                .enumerate()
                .all(|(i, id)| doc.never_deliver[i + 1..].iter().all(|other| other != id))
            && doc.logins.iter().all(|e| {
                credential::valid_login_id(&e.login_id)
                    && credential::valid_provider(&e.provider)
                    && credential::valid_account(&e.account)
                    && fp(&e.fingerprint)
                    && e.expires_at.as_deref().is_none_or(credential::valid_stamp)
                    && e.holders.iter().all(|h| {
                        fp(&h.fingerprint)
                            && h.expires_at.as_deref().is_none_or(credential::valid_stamp)
                            && h.profiles.as_ref().is_none_or(|list| {
                                list.len() <= 64 && list.iter().all(valid_profile_use)
                            })
                            && h.applied_fingerprints.len() <= 64
                            && h.applied_fingerprints.iter().all(|(k, v)| {
                                (valid_name(k) || claude_profile_settings::valid_folder_key(k))
                                    && credential::valid_fingerprint(v)
                            })
                            && tool_use::valid_applied_tools(&h.applied_tools)
                    })
            });
        valid.then_some(doc)
    }

    fn entry(&self, id: &str) -> Option<&Entry> {
        self.logins.iter().find(|e| e.login_id == id)
    }

    fn pin(&self, computer: &str) -> Option<&Pin> {
        self.computers.iter().find(|p| p.computer == computer)
    }

    fn note(&mut self, computer: &str, state: Option<(&str, &str)>) {
        self.notes.retain(|n| n.computer != computer);
        if let Some((state, host)) = state {
            self.notes.push(Note {
                computer: computer.to_owned(),
                state: state.to_owned(),
                host: host.to_owned(),
                newer: NewerFields::new(),
            });
        }
    }

    fn taken(&self, computer: &str, key: &str) -> bool {
        self.computers
            .iter()
            .any(|p| p.computer != computer && p.key == key)
    }

    fn put_entry(&mut self, entry: Entry) {
        match self
            .logins
            .iter_mut()
            .find(|e| e.login_id == entry.login_id)
        {
            Some(existing) => *existing = entry,
            None => self.logins.push(entry),
        }
    }
}

const PROTECTED_ACCOUNT_LOCAL_SHA256: &str =
    "0fbcceaae1977bab1d7be30549247fecd78a75b3574d015eb097bcce71fd9f08";

#[cfg(test)]
static PROTECTED_ACCOUNT_SHA256_TEST: std::sync::RwLock<Option<String>> =
    std::sync::RwLock::new(None);

fn protected_account_digest() -> std::borrow::Cow<'static, str> {
    #[cfg(test)]
    if let Some(digest) = PROTECTED_ACCOUNT_SHA256_TEST
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
    {
        return std::borrow::Cow::Owned(digest);
    }
    std::borrow::Cow::Borrowed(PROTECTED_ACCOUNT_LOCAL_SHA256)
}

fn matches_account_local_sha256(value: &str, expected_digest: &str) -> bool {
    let lower = value.trim().to_ascii_lowercase();
    lower.split(':').any(|part| {
        let local = part.split_once('@').map_or(part, |(head, _)| head).trim();
        aac_core::sha256_hex(local.as_bytes()) == expected_digest
    })
}

pub(super) fn is_protected_account(value: &str) -> bool {
    let expected = protected_account_digest();
    matches_account_local_sha256(value, expected.as_ref())
}

pub(super) fn is_never_deliver(
    registry: &Registry,
    account_id: &str,
    accounts: &[DeliveryAccount],
) -> bool {
    if registry.never_deliver.iter().any(|id| id == account_id) || is_protected_account(account_id)
    {
        return true;
    }
    accounts
        .iter()
        .find(|a| a.id == account_id)
        .is_some_and(|a| a.never_deliver || a.never_deliver_fixed || is_protected_account(&a.label))
}

fn merge_stored_profiles(
    previous: Option<&[StoredProfileUse]>,
    profiles: Option<Vec<StoredProfileUse>>,
) -> Option<Vec<StoredProfileUse>> {
    profiles.map(|list| {
        list.into_iter()
            .map(|item| {
                let newer = previous
                    .and_then(|prev| {
                        item.folder
                            .as_deref()
                            .and_then(|f| prev.iter().find(|p| p.folder.as_deref() == Some(f)))
                            .or_else(|| prev.iter().find(|p| p.name == item.name))
                    })
                    .map(|p| p.newer.clone())
                    .unwrap_or_default();
                StoredProfileUse {
                    name: item.name,
                    state: item.state,
                    folder: item.folder,
                    newer,
                }
            })
            .collect()
    })
}

fn profile_matches_key(profile: &StoredProfileUse, key: &str) -> bool {
    if claude_profile_settings::valid_folder_key(key) {
        profile.folder.as_deref() == Some(key)
    } else {
        profile.name == key
    }
}

fn applied_fingerprint_for<'a>(
    applied_fingerprints: &'a BTreeMap<String, String>,
    stored_profiles: Option<&[StoredProfileUse]>,
    name: &str,
    folder: Option<&str>,
) -> Option<&'a str> {
    if let Some(folder) = folder {
        return applied_fingerprints.get(folder).map(String::as_str);
    }
    if let Some(fp) = applied_fingerprints.get(name) {
        return Some(fp.as_str());
    }
    stored_profiles
        .and_then(|list| list.iter().find(|p| p.name == name))
        .and_then(|p| p.folder.as_deref())
        .and_then(|f| applied_fingerprints.get(f))
        .map(String::as_str)
}

impl Entry {
    fn holder(&self, computer: &str) -> Option<&Holder> {
        self.holders.iter().find(|h| h.computer == computer)
    }

    fn hold(
        &mut self,
        computer: &str,
        fingerprint: Option<&str>,
        end: Option<&str>,
        at: &str,
        seen: &str,
    ) {
        self.hold_with_profiles(computer, fingerprint, end, at, seen, None);
    }

    fn hold_with_profiles(
        &mut self,
        computer: &str,
        fingerprint: Option<&str>,
        end: Option<&str>,
        at: &str,
        seen: &str,
        profiles: Option<Vec<StoredProfileUse>>,
    ) {
        let previous = self.holder(computer);
        let same_generation =
            previous.filter(|h| h.fingerprint.as_deref() == fingerprint && fingerprint.is_some());
        let delivered_at =
            same_generation.map_or_else(|| at.to_owned(), |h| h.delivered_at.clone());
        let holder = Holder {
            computer: computer.to_owned(),
            fingerprint: fingerprint.map(str::to_owned),
            delivered_at,
            seen: seen.to_owned(),
            profiles: merge_stored_profiles(previous.and_then(|h| h.profiles.as_deref()), profiles),
            applied_fingerprints: previous
                .map(|h| h.applied_fingerprints.clone())
                .unwrap_or_default(),
            expires_at: fingerprint.and(end).map(str::to_owned),
            end_seen: fingerprint.is_some(),
            applied_tools: previous
                .map(|h| h.applied_tools.clone())
                .unwrap_or_default(),
            newer: previous.map(|h| h.newer.clone()).unwrap_or_default(),
        };
        self.holders.retain(|h| h.computer != computer);
        self.holders.push(holder);
        self.holders.sort_by(|a, b| a.computer.cmp(&b.computer));
    }

    fn set_profiles(&mut self, computer: &str, profiles: Option<Vec<StoredProfileUse>>) {
        if let Some(h) = self.holders.iter_mut().find(|h| h.computer == computer) {
            let previous = h.profiles.take();
            h.profiles = merge_stored_profiles(previous.as_deref(), profiles);
        }
    }

    fn set_profile_state(
        &mut self,
        computer: &str,
        profile: &str,
        folder: Option<&str>,
        state: &str,
        applied_fp: Option<&str>,
        clear_applied_fp: bool,
    ) {
        if let Some(h) = self.holders.iter_mut().find(|h| h.computer == computer) {
            let list = h.profiles.get_or_insert_with(Vec::new);
            let idx = folder
                .and_then(|f| {
                    list.iter()
                        .position(|item| item.folder.as_deref() == Some(f))
                })
                .or_else(|| list.iter().position(|item| item.name == profile));
            match idx {
                Some(i) => {
                    let item = &mut list[i];
                    item.name = profile.to_owned();
                    item.state = state.to_owned();
                    if let Some(f) = folder {
                        item.folder = Some(f.to_owned());
                    }
                }
                None => {
                    list.push(StoredProfileUse {
                        name: profile.to_owned(),
                        state: state.to_owned(),
                        folder: folder.map(str::to_owned),
                        newer: NewerFields::new(),
                    });
                }
            }
            list.sort_by(|a, b| a.name.cmp(&b.name));
            if clear_applied_fp {
                if let Some(f) = folder {
                    h.applied_fingerprints.remove(f);
                }
                h.applied_fingerprints.remove(profile);
            } else if let Some(fp) = applied_fp {
                if let Some(f) = folder {
                    h.applied_fingerprints.remove(profile);
                    h.applied_fingerprints.insert(f.to_owned(), fp.to_owned());
                } else {
                    h.applied_fingerprints
                        .insert(profile.to_owned(), fp.to_owned());
                }
            }
        }
    }

    fn clear_applied_profile(&mut self, computer: &str, profile: &str, folder: Option<&str>) {
        if let Some(h) = self.holders.iter_mut().find(|h| h.computer == computer) {
            if let Some(f) = folder {
                h.applied_fingerprints.remove(f);
            }
            if let Some(stored_folder) = h
                .profiles
                .as_deref()
                .and_then(|list| list.iter().find(|p| p.name == profile))
                .and_then(|p| p.folder.clone())
            {
                h.applied_fingerprints.remove(&stored_folder);
            }
            h.applied_fingerprints.remove(profile);
        }
    }

    fn prune_applied_profiles(&mut self, computer: &str, scanned: &[ScannedProfile]) {
        if let Some(h) = self.holders.iter_mut().find(|h| h.computer == computer) {
            let has_folders = scanned.iter().any(|row| row.folder.is_some());
            let previous = std::mem::take(&mut h.applied_fingerprints);
            let mut next = BTreeMap::new();
            for (key, recorded) in previous {
                let is_folder = claude_profile_settings::valid_folder_key(&key);
                let linked_name = (is_folder && !has_folders).then(|| {
                    h.profiles
                        .as_deref()
                        .and_then(|list| list.iter().find(|p| p.folder.as_deref() == Some(&key)))
                        .map(|p| p.name.as_str())
                });
                let matched = scanned.iter().find(|row| {
                    let same_target = if is_folder {
                        if has_folders {
                            row.folder.as_deref() == Some(key.as_str())
                        } else {
                            linked_name.flatten() == Some(row.name.as_str())
                        }
                    } else {
                        row.name == key
                    };
                    same_target
                        && (row.state == "unreadable"
                            || (row.state == "token"
                                && row.fingerprint.as_deref() == Some(recorded.as_str())))
                });
                if let Some(row) = matched {
                    let next_key = if is_folder {
                        key
                    } else {
                        row.folder.clone().unwrap_or(key)
                    };
                    next.insert(next_key, recorded);
                }
            }
            h.applied_fingerprints = next;
        }
    }

    fn drop_holder(&mut self, computer: &str) {
        self.holders.retain(|h| h.computer != computer);
    }

    fn applied_profiles(&self, computer: &str) -> Vec<String> {
        let mut names = BTreeSet::new();
        if let Some(h) = self.holder(computer) {
            if let Some(profiles) = &h.profiles {
                for p in profiles {
                    if p.state == "applied" {
                        names.insert(p.name.clone());
                    }
                }
            }
            for (key, recorded) in &h.applied_fingerprints {
                let backed = match &h.profiles {
                    None => Some(if claude_profile_settings::valid_folder_key(key) {
                        "a Claude profile".to_owned()
                    } else {
                        key.clone()
                    }),
                    Some(profiles) => profiles
                        .iter()
                        .find(|p| profile_matches_key(p, key))
                        .and_then(|p| {
                            let active = matches!(p.state.as_str(), "applied" | "unreadable")
                                || (p.state == "other-token"
                                    && h.fingerprint.as_deref() != Some(recorded.as_str()));
                            active.then(|| p.name.clone())
                        }),
                };
                if let Some(name) = backed {
                    names.insert(name);
                }
            }
        }
        names.into_iter().collect()
    }

    fn mark(&mut self, computer: &str, seen: &str) {
        if let Some(h) = self.holders.iter_mut().find(|h| h.computer == computer) {
            h.seen = seen.to_owned();
        }
    }

    fn args(&self) -> Value {
        json!({"loginId":self.login_id,"kind":self.kind,"provider":self.provider,"account":self.account})
    }

    fn state(&self, holder: &Holder) -> &'static str {
        match holder.seen.as_str() {
            "seen" if holder.fingerprint.is_some() && holder.fingerprint == self.fingerprint => {
                match (holder.end_seen, holder.expires_at == self.expires_at) {
                    (false, _) => "unchecked",
                    (true, true) => "ok",
                    (true, false) => "other-end",
                }
            }
            "seen" => "differs",
            "backup-only" => "backup-only",
            "unreadable" => "unreadable",
            "other-account" => "other-account",
            "wrong-computer" => "wrong-computer",
            _ => "unchecked",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Target {
    pub(super) id: String,
    pub(super) platform: String,
    pub(super) alias: Option<String>,
}

impl Target {
    fn os(&self) -> &'static str {
        match self.platform.as_str() {
            "mac" => "macos",
            "windows" => "windows",
            _ => "linux",
        }
    }
}

pub(super) type Pending<'a> = Pin_<Box<dyn Future<Output = LoginReply> + Send + 'a>>;

pub(super) trait Calls: Sync {
    fn call<'a>(&'a self, target: &'a Target, verb: &'static str, args: Value) -> Pending<'a>;
}

struct Live(std::sync::Arc<crate::agent_transport::Agents>);

impl Calls for Live {
    fn call<'a>(&'a self, target: &'a Target, verb: &'static str, args: Value) -> Pending<'a> {
        Box::pin(async move {
            let selector = Selector::usage(&target.platform, target.alias.as_deref());
            self.0.call_login(verb, &selector, args, DEADLINE_MS).await
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ScannedProfile {
    name: String,
    state: String,
    #[serde(default)]
    fingerprint: Option<String>,
    #[serde(default)]
    folder: Option<String>,
}

fn parse_scanned_profiles(
    value: Option<&Value>,
    folders_value: Option<&Value>,
) -> Result<Option<Vec<ScannedProfile>>, ()> {
    let Some(raw) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let mut folder_map = BTreeMap::new();
    if let Some(raw_folders) = folders_value.filter(|v| !v.is_null()) {
        let obj = raw_folders.as_object().ok_or(())?;
        if obj.len() > 64 {
            return Err(());
        }
        for (name, folder) in obj {
            let key = folder
                .as_str()
                .filter(|k| claude_profile_settings::valid_folder_key(k))
                .ok_or(())?;
            if !valid_name(name) {
                return Err(());
            }
            folder_map.insert(name.clone(), key.to_owned());
        }
    }
    let mut list: Vec<ScannedProfile> = serde_json::from_value(raw.clone()).map_err(|_| ())?;
    if list.len() > 64 {
        return Err(());
    }
    for item in &mut list {
        if !valid_name(&item.name) {
            return Err(());
        }
        if item
            .folder
            .as_deref()
            .is_some_and(|f| !claude_profile_settings::valid_folder_key(f))
        {
            return Err(());
        }
        if let Some(mapped) = folder_map.get(&item.name) {
            if item.folder.as_deref().is_some_and(|f| f != mapped.as_str()) {
                return Err(());
            }
            item.folder = Some(mapped.clone());
        }
        match item.state.as_str() {
            "absent" | "unreadable" if item.fingerprint.is_none() => {}
            "token"
                if item
                    .fingerprint
                    .as_deref()
                    .is_some_and(credential::valid_fingerprint) => {}
            _ => return Err(()),
        }
    }
    Ok(Some(list))
}

fn profile_uses(
    scanned: &[ScannedProfile],
    holder_fp: &str,
    applied_fingerprints: &BTreeMap<String, String>,
    stored_profiles: Option<&[StoredProfileUse]>,
) -> Vec<StoredProfileUse> {
    let mut out: Vec<StoredProfileUse> = scanned
        .iter()
        .map(|item| {
            let recorded = applied_fingerprint_for(
                applied_fingerprints,
                stored_profiles,
                &item.name,
                item.folder.as_deref(),
            );
            let state = match item.state.as_str() {
                "unreadable" => "unreadable",
                "absent" => "not-applied",
                "token"
                    if item.fingerprint.as_deref() == Some(holder_fp)
                        || item
                            .fingerprint
                            .as_deref()
                            .is_some_and(|fp| recorded == Some(fp)) =>
                {
                    "applied"
                }
                _ => "other-token",
            };
            StoredProfileUse {
                name: item.name.clone(),
                state: state.to_owned(),
                folder: item.folder.clone(),
                newer: NewerFields::new(),
            }
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn record_computer_profiles(registry: &mut Registry, computer: &str, scanned: &[ScannedProfile]) {
    if let Some(pin) = registry
        .computers
        .iter_mut()
        .find(|p| p.computer == computer)
    {
        let mut names: Vec<String> = scanned.iter().map(|p| p.name.clone()).collect();
        names.sort();
        names.dedup();
        pin.profiles = names;
    }
}

enum Inventory {
    Ours {
        logins: Vec<credential::Summary>,
        previous: Vec<credential::Summary>,
        unreadable: Vec<String>,
        profiles: Option<Vec<ScannedProfile>>,
        tools: Option<Vec<tool_use::PinTool>>,
        key: String,
    },
    New(credential::ComputerId),
    Other(credential::ComputerId),
    Taken(credential::ComputerId),
    WrongOs,
    Unreachable,
}

async fn inventory(calls: &dyn Calls, registry: &Registry, target: &Target) -> Inventory {
    let LoginReply::Value(value) = calls.call(target, "login-inventory", json!({})).await else {
        return Inventory::Unreachable;
    };
    if value["os"].as_str() != Some(target.os()) {
        return Inventory::WrongOs;
    }
    let id = serde_json::from_value::<credential::ComputerId>(value["computer"].clone()).ok();
    let Some(id) =
        id.filter(|id| credential::valid_computer_key(&id.key) && credential::valid_host(&id.host))
    else {
        return Inventory::Unreachable;
    };
    if registry.taken(&target.id, &id.key) {
        return Inventory::Taken(id);
    }
    match registry.pin(&target.id) {
        None => Inventory::New(id),
        Some(pin) if pin.key != id.key || pin.host != id.host => Inventory::Other(id),
        Some(pin) => {
            let logins =
                serde_json::from_value::<Vec<credential::Summary>>(value["logins"].clone());
            let previous = match value.get("previous") {
                None | Some(Value::Null) => Ok(vec![]),
                Some(prev) => serde_json::from_value::<Vec<credential::Summary>>(prev.clone()),
            };
            let unreadable = serde_json::from_value::<Vec<String>>(value["unreadable"].clone());
            let profiles =
                parse_scanned_profiles(value.get("profiles"), value.get("profileFolders"));
            let tools = tool_use::parse_tools(value.get("tools"));
            match (logins, previous, unreadable, profiles, tools) {
                (Ok(logins), Ok(previous), Ok(unreadable), Ok(profiles), Ok(tools)) => {
                    Inventory::Ours {
                        logins,
                        previous,
                        unreadable,
                        profiles,
                        tools,
                        key: pin.key.clone(),
                    }
                }
                _ => Inventory::Unreachable,
            }
        }
    }
}

enum Held {
    Absent,
    Has(String, Option<String>),
    BackupOnly(String, Option<String>),
    OtherAccount,
    Unreadable,
}

fn held(
    entry: &Entry,
    logins: &[credential::Summary],
    previous: &[credential::Summary],
    unreadable: &[String],
) -> Held {
    if unreadable
        .iter()
        .any(|id| id == &entry.login_id || id == "?")
    {
        return Held::Unreadable;
    }
    let matches_entry = |s: &credential::Summary| {
        s.kind == entry.kind && s.provider == entry.provider && s.account == entry.account
    };
    if let Some(s) = logins.iter().find(|s| s.login_id == entry.login_id) {
        return if matches_entry(s) {
            Held::Has(s.fingerprint.clone(), s.expires_at.clone())
        } else {
            Held::OtherAccount
        };
    }
    match previous.iter().find(|s| s.login_id == entry.login_id) {
        None => Held::Absent,
        Some(s) if !matches_entry(s) => Held::OtherAccount,
        Some(s) => Held::BackupOnly(s.fingerprint.clone(), s.expires_at.clone()),
    }
}

fn result(computer: &str, state: &str) -> DeliveryResult {
    let text = match state {
        "delivered" => "Delivered",
        "unchanged" => "Already there",
        "removed" => "Removed",
        "absent" => "Was not there",
        "refused" => "Refused by the computer",
        "mismatch" => "Not sent: another account or kind is under this login there",
        "changed" => {
            "Not sent: it changed there since the page read it. Check computers, then confirm again"
        }
        "unreadable" => "Not changed: a file is there but cannot be read safely",
        "unenrolled" => "Not sent: check the computers first, so this one is known",
        "wrong-computer" => "Not sent: another computer answered for this one",
        _ => "Not reached; nothing is known to have changed",
    };
    DeliveryResult {
        computer: computer.to_owned(),
        state: state.to_owned(),
        text: text.to_owned(),
    }
}

fn failed(cause: Cause) -> &'static str {
    match cause {
        Cause::IdentityMismatch => "mismatch",
        Cause::ConfirmationInvalid => "changed",
        Cause::Refused => "refused",
        _ => "unreachable",
    }
}

fn apply_failed(cause: Cause) -> &'static str {
    match cause {
        Cause::IdentityMismatch => "mismatch",
        Cause::ConfirmationInvalid => "changed",
        Cause::PermissionDenied | Cause::Damaged => "unreadable",
        Cause::Refused => "refused",
        _ => "unreachable",
    }
}

fn apply_result(computer: &str, state: &str, has_signin: bool) -> DeliveryResult {
    let text = match state {
        "applied" if has_signin => {
            "Applied (restart running Claude processes to use it; a full sign-in file is still there until step 3 quarantine moves it)"
        }
        "applied" => "Applied (restart running Claude processes to use it)",
        "unchanged" if has_signin => {
            "Already applied (a full sign-in file is still there until step 3 quarantine moves it)"
        }
        "unchanged" => "Already applied",
        "changed" => {
            "Not changed: settings changed or hold another token. Check computers, then confirm again"
        }
        "unreadable" => {
            "Not changed: settings.json cannot be read safely; make it owner-only (chmod 600) and check again"
        }
        _ => return result(computer, state),
    };
    DeliveryResult {
        computer: computer.to_owned(),
        state: state.to_owned(),
        text: text.to_owned(),
    }
}

fn unapply_result(computer: &str, state: &str) -> DeliveryResult {
    let text = match state {
        "unapplied" => "Unapplied (restart running Claude processes to drop it)",
        "absent" => "Was not applied",
        "changed" => {
            "Not changed: settings changed or hold another token. Check computers, then confirm again"
        }
        "unreadable" => {
            "Not changed: settings.json cannot be read safely; make it owner-only (chmod 600) and check again"
        }
        _ => return result(computer, state),
    };
    DeliveryResult {
        computer: computer.to_owned(),
        state: state.to_owned(),
        text: text.to_owned(),
    }
}

fn scanned_applied_profiles(
    scanned: Option<&[ScannedProfile]>,
    fp: &str,
    applied_fingerprints: &BTreeMap<String, String>,
    stored_profiles: Option<&[StoredProfileUse]>,
) -> Vec<String> {
    let mut names = BTreeSet::new();
    if let Some(list) = scanned {
        for row in list {
            if row.state == "token"
                && let Some(row_fp) = row.fingerprint.as_deref()
                && (row_fp == fp
                    || applied_fingerprint_for(
                        applied_fingerprints,
                        stored_profiles,
                        &row.name,
                        row.folder.as_deref(),
                    ) == Some(row_fp))
            {
                names.insert(row.name.clone());
            }
        }
    }
    names.into_iter().collect()
}

fn applied_refusal(computer: &str, profiles: &[String], outcome: &str) -> DeliveryResult {
    DeliveryResult {
        computer: computer.to_owned(),
        state: "refused".to_owned(),
        text: format!(
            "{outcome}: still in use on Claude profiles ({}). Stop using it on these profiles first",
            profiles.join(", ")
        ),
    }
}

enum Probe {
    Ready {
        held: Held,
        key: String,
        profiles: Option<Vec<ScannedProfile>>,
    },
    Stop(&'static str),
}

async fn probe(
    calls: &dyn Calls,
    registry: &mut Registry,
    target: &Target,
    entry: &mut Entry,
) -> Probe {
    match inventory(calls, registry, target).await {
        Inventory::Ours {
            logins,
            previous,
            unreadable,
            profiles,
            tools,
            key,
        } => {
            registry.note(&target.id, None);
            if let Some(ref list) = profiles {
                record_computer_profiles(registry, &target.id, list);
                entry.prune_applied_profiles(&target.id, list);
                for item in &mut registry.logins {
                    item.prune_applied_profiles(&target.id, list);
                }
            }
            if let Some(ref list) = tools {
                tool_use::prune_applied_tools(entry, &target.id, list);
                for item in &mut registry.logins {
                    tool_use::prune_applied_tools(item, &target.id, list);
                }
            }
            if let Some(pin) = registry
                .computers
                .iter_mut()
                .find(|p| p.computer == target.id)
            {
                pin.seen = None;
                pin.tools = tools;
            }
            Probe::Ready {
                held: held(entry, &logins, &previous, &unreadable),
                key,
                profiles,
            }
        }
        Inventory::New(_) => Probe::Stop("unenrolled"),
        Inventory::Unreachable => Probe::Stop("unreachable"),
        refused => {
            answered_wrong(registry, &target.id, refused);
            Probe::Stop("wrong-computer")
        }
    }
}

fn answered_wrong(registry: &mut Registry, computer: &str, answer: Inventory) {
    match answer {
        Inventory::Other(id) => {
            registry.note(computer, None);
            if let Some(pin) = registry
                .computers
                .iter_mut()
                .find(|p| p.computer == computer)
            {
                let mut seen = SeenComputer::from_id(id);
                if let Some(existing) = pin
                    .seen
                    .as_ref()
                    .filter(|existing| existing.key == seen.key && existing.host == seen.host)
                {
                    seen.newer = existing.newer.clone();
                }
                pin.seen = Some(seen);
            }
        }
        Inventory::Taken(id) => registry.note(computer, Some(("taken", &id.host))),
        Inventory::WrongOs => registry.note(computer, Some(("other-os", ""))),
        Inventory::Unreachable => {
            mark_all(registry, computer, "unchecked");
            return;
        }
        Inventory::New(_) | Inventory::Ours { .. } => return,
    }
    mark_all(registry, computer, "wrong-computer");
}

enum PutOutcome {
    State(&'static str, Option<Vec<ScannedProfile>>),
    InUseProfiles(Vec<String>),
    InUseTools(Vec<String>),
}

async fn put_one(
    calls: &dyn Calls,
    registry: &mut Registry,
    target: &Target,
    entry: &mut Entry,
    secret: &str,
    expires_at: Option<&str>,
    expect: &str,
) -> PutOutcome {
    let fingerprint = credential::fingerprint(secret);
    let (held, key, profiles) = match probe(calls, registry, target, entry).await {
        Probe::Ready {
            held,
            key,
            profiles,
        } => (held, key, profiles),
        Probe::Stop(state) => return PutOutcome::State(state, None),
    };
    let (on_disk, disk_end, live) = match held {
        Held::Unreadable => return PutOutcome::State("unreadable", None),
        Held::OtherAccount => return PutOutcome::State("mismatch", None),
        Held::Absent => ("absent".to_owned(), None, false),
        Held::Has(fp, end) => (fp, end, true),
        Held::BackupOnly(fp, end) => (fp, end, false),
    };
    if on_disk != expect {
        return if live && on_disk == fingerprint && disk_end.as_deref() == expires_at {
            PutOutcome::State("unchanged", profiles)
        } else {
            PutOutcome::State("changed", None)
        };
    }
    if expect != "absent" {
        if entry.kind == Kind::ClaudeToken {
            let (prev_applied, prev_stored) = entry
                .holder(&target.id)
                .map(|h| (h.applied_fingerprints.clone(), h.profiles.clone()))
                .unwrap_or_default();
            entry.set_profiles(
                &target.id,
                profiles.as_deref().map(|list| {
                    profile_uses(list, &on_disk, &prev_applied, prev_stored.as_deref())
                }),
            );
            let live_applied = scanned_applied_profiles(
                profiles.as_deref(),
                &on_disk,
                &prev_applied,
                prev_stored.as_deref(),
            );
            if !live_applied.is_empty() {
                return PutOutcome::InUseProfiles(live_applied);
            }
        } else if entry.kind == Kind::ApiKey {
            let tools = tool_use::in_use_names(registry, &target.id, entry, &on_disk);
            if !tools.is_empty() {
                return PutOutcome::InUseTools(tools);
            }
        }
    }
    let agent_expect = if live { expect } else { "absent" };
    let mut args = entry.args();
    args["secret"] = json!(secret);
    args["expiresAt"] = json!(expires_at);
    args["expect"] = json!(agent_expect);
    if !live && expect != "absent" {
        args["expectBackup"] = json!(expect);
    }
    args["computer"] = json!(key);
    match calls.call(target, "login-put", args).await {
        LoginReply::Value(value)
            if value["ok"] == true
                && value["fingerprint"] == fingerprint
                && value["os"].as_str() == Some(target.os()) =>
        {
            if value["written"] == "unchanged" {
                PutOutcome::State("unchanged", profiles)
            } else {
                PutOutcome::State("delivered", profiles)
            }
        }
        LoginReply::Value(_) => PutOutcome::State("mismatch", None),
        LoginReply::Failed(cause) => PutOutcome::State(failed(cause), None),
        LoginReply::NoAnswer => PutOutcome::State("unreachable", None),
    }
}

pub(super) struct Put {
    pub(super) login_id: Option<String>,
    pub(super) kind: Kind,
    pub(super) provider: String,
    pub(super) account: String,
    pub(super) secret: String,
    pub(super) expires_at: Option<String>,
    pub(super) targets: Vec<(String, String)>,
    pub(super) confirm: String,
}

fn only(body: &Map<String, Value>, allowed: &[&str]) -> Result<(), Refuse> {
    if body.keys().any(|k| !allowed.contains(&k.as_str())) {
        return Err(Refuse::InvalidBody);
    }
    Ok(())
}

fn word<'a>(body: &'a Map<String, Value>, key: &str) -> Result<&'a str, Refuse> {
    body.get(key)
        .and_then(Value::as_str)
        .ok_or(Refuse::InvalidBody)
}

fn expect_word(value: &str) -> bool {
    value == "absent" || credential::valid_fingerprint(value)
}

fn target_list(
    body: &Map<String, Value>,
    key: &str,
    known: &[Target],
) -> Result<Vec<(String, String)>, Refuse> {
    let list = body
        .get(key)
        .and_then(Value::as_array)
        .ok_or(Refuse::InvalidBody)?;
    let mut out: Vec<(String, String)> = Vec::new();
    for item in list {
        let item = item.as_object().ok_or(Refuse::InvalidBody)?;
        only(item, &["computer", "expect"])?;
        let id = word(item, "computer")?;
        let expect = word(item, "expect")?;
        if !expect_word(expect) {
            return Err(Refuse::InvalidBody);
        }
        if !known.iter().any(|t| t.id == id) {
            return Err(Refuse::UnknownComputer);
        }
        if out.iter().any(|(c, _)| c == id) {
            return Err(Refuse::InvalidBody);
        }
        out.push((id.to_owned(), expect.to_owned()));
    }
    if out.is_empty() {
        return Err(Refuse::InvalidBody);
    }
    Ok(out)
}

fn agrees(entry: Option<&Entry>, computer: &str, expect: &str) -> bool {
    match entry.and_then(|e| e.holder(computer)) {
        None => expect == "absent",
        Some(h) => {
            matches!(h.seen.as_str(), "seen" | "backup-only")
                && h.fingerprint.as_deref() == Some(expect)
        }
    }
}

fn end_date(value: Option<&Value>) -> Result<Option<String>, Refuse> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(day)) => {
            let stamp = format!("{day}T00:00:00Z");
            (credential::valid_stamp(&stamp) && aac_num::ecma::parse_instant(&stamp).is_some())
                .then_some(Some(stamp))
                .ok_or(Refuse::InvalidBody)
        }
        _ => Err(Refuse::InvalidBody),
    }
}

fn static_kind(kind: &str, provider: &str) -> Result<Kind, Refuse> {
    let kind = Kind::admit(kind).map_err(refusal)?;
    let fits = match kind {
        Kind::ClaudeToken => provider == "claude",
        Kind::ApiKey => aac_providers::provider(provider).is_some_and(|p| p.key_store),
    };
    fits.then_some(kind).ok_or(Refuse::NotStatic)
}

pub(super) fn parse_put(
    body: &Map<String, Value>,
    accounts: &[DeliveryAccount],
    known: &[Target],
) -> Result<Put, Refuse> {
    only(
        body,
        &[
            "loginId",
            "kind",
            "provider",
            "account",
            "secret",
            "expiresOn",
            "targets",
            "confirm",
        ],
    )?;
    let provider = word(body, "provider")?;
    let kind = static_kind(word(body, "kind")?, provider)?;
    let secret = word(body, "secret")?;
    credential::admit_secret(kind, secret).map_err(refusal)?;
    let account = word(body, "account")?;
    if !public_account_id(&json!(account)) || !credential::valid_account(account) {
        return Err(Refuse::InvalidBody);
    }
    if is_protected_account(account) {
        return Err(Refuse::NeverDeliver);
    }
    match accounts.iter().find(|a| a.id == account) {
        None => return Err(Refuse::UnknownAccount),
        Some(row) if row.provider != provider => return Err(Refuse::Identity),
        Some(row)
            if row.never_deliver || row.never_deliver_fixed || is_protected_account(&row.label) =>
        {
            return Err(Refuse::NeverDeliver);
        }
        Some(_) => {}
    }
    let login_id = match body.get("loginId") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) if credential::valid_login_id(id) => Some(id.clone()),
        _ => return Err(Refuse::InvalidBody),
    };
    Ok(Put {
        login_id,
        kind,
        provider: provider.to_owned(),
        account: account.to_owned(),
        secret: secret.to_owned(),
        expires_at: end_date(body.get("expiresOn"))?,
        targets: target_list(body, "targets", known)?,
        confirm: word(body, "confirm")?.to_owned(),
    })
}

fn find<'a>(known: &'a [Target], id: &str) -> Option<&'a Target> {
    known.iter().find(|t| t.id == id)
}

fn new_id(registry: &Registry) -> Result<String, Refuse> {
    for _ in 0..8 {
        let id = storage::random::<4>()
            .map(|bytes| storage::hex(&bytes))
            .map_err(|_| Refuse::Registry)?;
        if registry.entry(&id).is_none() {
            return Ok(id);
        }
    }
    Err(Refuse::Registry)
}

fn stamp(at: i64) -> Result<String, Refuse> {
    storage::iso(at - at.rem_euclid(1000))
        .map(|s| s.replace(".000Z", "Z"))
        .ok_or(Refuse::Registry)
}

struct Delivery<'a> {
    secret: &'a str,
    expires_at: Option<String>,
    targets: &'a [(String, String)],
    now: &'a str,
    new: bool,
}

async fn write_targets(
    calls: &dyn Calls,
    registry: &mut Registry,
    known: &[Target],
    mut entry: Entry,
    d: Delivery<'_>,
) -> DeliveryReceipt {
    let Delivery {
        secret,
        expires_at,
        targets,
        now,
        new,
    } = d;
    let fingerprint = credential::fingerprint(secret);
    let mut results = Vec::new();
    let mut landed = false;
    for (id, expect) in targets {
        let Some(target) = find(known, id) else {
            continue;
        };
        let in_use = entry.applied_profiles(id);
        if !in_use.is_empty() {
            results.push(applied_refusal(id, &in_use, "Not replaced"));
            continue;
        }
        if tool_use::has_applied_tools(registry, &entry, id) {
            results.push(tool_use::applied_tool_refusal(
                registry,
                &entry,
                id,
                "Not replaced",
            ));
            continue;
        }
        match put_one(
            calls,
            registry,
            target,
            &mut entry,
            secret,
            expires_at.as_deref(),
            expect,
        )
        .await
        {
            PutOutcome::InUseProfiles(names) => {
                results.push(applied_refusal(id, &names, "Not replaced"));
            }
            PutOutcome::InUseTools(names) => {
                results.push(tool_use::tool_refusal(id, &names, "Not replaced"));
            }
            PutOutcome::State(state, scanned_profiles) => {
                match state {
                    "delivered" | "unchanged" => {
                        landed = true;
                        let (prev_applied, prev_stored) = entry
                            .holder(id)
                            .map(|h| (h.applied_fingerprints.clone(), h.profiles.clone()))
                            .unwrap_or_default();
                        let profiles = (entry.kind == Kind::ClaudeToken)
                            .then_some(scanned_profiles.as_deref())
                            .flatten()
                            .map(|scanned| {
                                profile_uses(
                                    scanned,
                                    &fingerprint,
                                    &prev_applied,
                                    prev_stored.as_deref(),
                                )
                            });
                        entry.hold_with_profiles(
                            id,
                            Some(&fingerprint),
                            expires_at.as_deref(),
                            now,
                            "seen",
                            profiles,
                        );
                    }
                    "wrong-computer" => entry.mark(id, "wrong-computer"),
                    "unreadable" => entry.hold(id, None, None, now, "unreadable"),
                    "mismatch" if entry.holder(id).is_some() => entry.mark(id, "other-account"),
                    _ => {}
                }
                results.push(result(id, state));
            }
        }
    }
    if landed {
        entry.fingerprint = Some(fingerprint.clone());
        entry.expires_at = expires_at;
    }
    let login_id = entry.login_id.clone();
    let recorded = entry.fingerprint.clone().unwrap_or_default();
    if landed || !new {
        registry.put_entry(entry);
    }
    DeliveryReceipt {
        login_id,
        fingerprint: if landed || !new {
            recorded
        } else {
            String::new()
        },
        results,
    }
}

pub(super) async fn deliver(
    calls: &dyn Calls,
    registry: &mut Registry,
    known: &[Target],
    put: Put,
    at: i64,
) -> Result<DeliveryReceipt, Refuse> {
    if is_never_deliver(registry, &put.account, &[]) {
        return Err(Refuse::NeverDeliver);
    }
    let now = stamp(at)?;
    let (entry, new) = match &put.login_id {
        None => {
            if put.confirm != "deliver" || put.targets.iter().any(|(_, e)| e != "absent") {
                return Err(Refuse::Confirm);
            }
            if registry.logins.len() >= MAX_LOGINS {
                return Err(Refuse::TooMany);
            }
            let entry = Entry {
                login_id: new_id(registry)?,
                kind: put.kind,
                provider: put.provider.clone(),
                account: put.account.clone(),
                fingerprint: None,
                expires_at: None,
                created_at: now.clone(),
                holders: vec![],
                newer: NewerFields::new(),
            };
            (entry, true)
        }
        Some(id) => {
            let entry = registry.entry(id).ok_or(Refuse::UnknownLogin)?.clone();
            if entry.kind != put.kind
                || entry.provider != put.provider
                || entry.account != put.account
            {
                return Err(Refuse::Identity);
            }
            if put.confirm != "replace"
                || put.targets.iter().any(|(c, e)| !agrees(Some(&entry), c, e))
            {
                return Err(Refuse::Confirm);
            }
            (entry, false)
        }
    };
    Ok(write_targets(
        calls,
        registry,
        known,
        entry,
        Delivery {
            secret: &put.secret,
            expires_at: put.expires_at,
            targets: &put.targets,
            now: &now,
            new,
        },
    )
    .await)
}

#[cfg(test)]
pub(super) async fn copy(
    calls: &dyn Calls,
    registry: &mut Registry,
    known: &[Target],
    body: &Map<String, Value>,
    at: i64,
) -> Result<DeliveryReceipt, Refuse> {
    copy_with_accounts(calls, registry, known, &[], body, at).await
}

pub(super) async fn copy_with_accounts(
    calls: &dyn Calls,
    registry: &mut Registry,
    known: &[Target],
    accounts: &[DeliveryAccount],
    body: &Map<String, Value>,
    at: i64,
) -> Result<DeliveryReceipt, Refuse> {
    only(body, &["loginId", "from", "to", "confirm"])?;
    let id = word(body, "loginId")?;
    let mut entry = registry.entry(id).ok_or(Refuse::UnknownLogin)?.clone();
    if word(body, "confirm")? != "copy" {
        return Err(Refuse::Confirm);
    }
    static_kind(entry.kind.word(), &entry.provider)?;
    if is_never_deliver(registry, &entry.account, accounts) {
        return Err(Refuse::NeverDeliver);
    }
    let from = body
        .get("from")
        .and_then(Value::as_object)
        .ok_or(Refuse::InvalidBody)?;
    only(from, &["computer", "fingerprint"])?;
    let source_id = word(from, "computer")?;
    let source_fp = word(from, "fingerprint")?;
    let source = find(known, source_id).ok_or(Refuse::UnknownComputer)?;
    let to = target_list(body, "to", known)?;
    if to.iter().any(|(c, _)| c == source_id)
        || !credential::valid_fingerprint(source_fp)
        || !agrees(Some(&entry), source_id, source_fp)
        || to.iter().any(|(c, e)| !agrees(Some(&entry), c, e))
    {
        return Err(Refuse::Confirm);
    }
    let login_id = entry.login_id.clone();
    let recorded_fp = entry.fingerprint.clone().unwrap_or_default();
    let one = |state: &str| DeliveryReceipt {
        login_id: login_id.clone(),
        fingerprint: recorded_fp.clone(),
        results: vec![result(source_id, state)],
    };
    let key = match probe(calls, registry, source, &mut entry).await {
        Probe::Ready {
            held: Held::Has(fp, _),
            key,
            ..
        } if fp == source_fp => key,
        Probe::Ready {
            held: Held::Unreadable,
            ..
        } => {
            let mut seen = entry.clone();
            seen.hold(source_id, None, None, &stamp(at)?, "unreadable");
            registry.put_entry(seen);
            return Ok(one("unreadable"));
        }
        Probe::Ready {
            held: Held::OtherAccount,
            ..
        } => {
            let mut seen = entry.clone();
            seen.hold(source_id, None, None, &stamp(at)?, "other-account");
            registry.put_entry(seen);
            return Ok(one("mismatch"));
        }
        Probe::Ready { .. } => return Ok(one("changed")),
        Probe::Stop(state) => return Ok(one(state)),
    };
    let mut args = entry.args();
    args["fingerprint"] = json!(source_fp);
    args["computer"] = json!(key);
    let (secret, expires_at) = match calls.call(source, "login-copy", args).await {
        LoginReply::Value(mut value)
            if value["ok"] == true && value["os"].as_str() == Some(source.os()) =>
        {
            let expires_at = match &value["expiresAt"] {
                Value::String(at) if credential::valid_stamp(at) => Some(at.clone()),
                _ => None,
            };
            match value["secret"].take() {
                Value::String(secret)
                    if credential::fingerprint(&secret) == source_fp
                        && credential::admit_secret(entry.kind, &secret).is_ok() =>
                {
                    (secret, expires_at)
                }
                _ => return Ok(one("mismatch")),
            }
        }
        LoginReply::Value(_) => return Ok(one("mismatch")),
        LoginReply::Failed(cause) => return Ok(one(failed(cause))),
        LoginReply::NoAnswer => return Ok(one("unreachable")),
    };
    let now = stamp(at)?;
    let delivery = Delivery {
        secret: &secret,
        expires_at,
        targets: &to,
        now: &now,
        new: false,
    };
    Ok(write_targets(calls, registry, known, entry, delivery).await)
}

pub(super) async fn remove(
    calls: &dyn Calls,
    registry: &mut Registry,
    known: &[Target],
    body: &Map<String, Value>,
) -> Result<DeliveryReceipt, Refuse> {
    only(body, &["loginId", "targets", "confirm"])?;
    let id = word(body, "loginId")?;
    let mut entry = registry.entry(id).ok_or(Refuse::UnknownLogin)?.clone();
    let targets = target_list(body, "targets", known)?;
    if word(body, "confirm")? != "remove"
        || targets
            .iter()
            .any(|(c, e)| e == "absent" || !agrees(Some(&entry), c, e))
    {
        return Err(Refuse::Confirm);
    }
    let mut results = Vec::new();
    for (computer, expect) in &targets {
        let Some(target) = find(known, computer) else {
            continue;
        };
        let recorded_applied = entry.applied_profiles(computer);
        if !recorded_applied.is_empty() {
            results.push(applied_refusal(computer, &recorded_applied, "Not removed"));
            continue;
        }
        if tool_use::has_applied_tools(registry, &entry, computer) {
            results.push(tool_use::in_use_result(computer));
            continue;
        }
        let mut applied_now: Option<Vec<String>> = None;
        let state = match probe(calls, registry, target, &mut entry).await {
            Probe::Stop(state) => state,
            Probe::Ready {
                held,
                key,
                profiles: scanned,
            } => {
                let (prev_applied, prev_stored) = entry
                    .holder(computer)
                    .map(|h| (h.applied_fingerprints.clone(), h.profiles.clone()))
                    .unwrap_or_default();
                let active_fp = match &held {
                    Held::Has(fp, _) | Held::BackupOnly(fp, _) => fp.as_str(),
                    _ => expect.as_str(),
                };
                if entry.kind == Kind::ClaudeToken {
                    entry.set_profiles(
                        computer,
                        scanned.as_deref().map(|list| {
                            profile_uses(list, active_fp, &prev_applied, prev_stored.as_deref())
                        }),
                    );
                }
                let live_applied = scanned_applied_profiles(
                    scanned.as_deref(),
                    active_fp,
                    &prev_applied,
                    prev_stored.as_deref(),
                );
                if !live_applied.is_empty() {
                    applied_now = Some(live_applied);
                    "refused"
                } else {
                    match held {
                        Held::Unreadable => "unreadable",
                        Held::OtherAccount => "mismatch",
                        Held::Absent => "absent",
                        Held::Has(fp, _) | Held::BackupOnly(fp, _) if &fp != expect => "changed",
                        Held::Has(fp, _) | Held::BackupOnly(fp, _)
                            if tool_use::in_use(registry, computer, &entry, &fp) =>
                        {
                            "in-use"
                        }
                        Held::Has(fp, _) | Held::BackupOnly(fp, _) => {
                            let mut args = entry.args();
                            args["expect"] = json!(fp);
                            args["computer"] = json!(key);
                            match calls.call(target, "login-remove", args).await {
                                LoginReply::Value(value)
                                    if value["ok"] == true
                                        && value["os"].as_str() == Some(target.os()) =>
                                {
                                    if value["removed"] == true {
                                        "removed"
                                    } else {
                                        "absent"
                                    }
                                }
                                LoginReply::Value(_) => "mismatch",
                                LoginReply::Failed(cause) => failed(cause),
                                LoginReply::NoAnswer => "unreachable",
                            }
                        }
                    }
                }
            }
        };
        if let Some(names) = applied_now {
            results.push(applied_refusal(computer, &names, "Not removed"));
            continue;
        }
        match state {
            "removed" | "absent" => entry.drop_holder(computer),
            "unreadable" => entry.mark(computer, "unreadable"),
            "wrong-computer" => entry.mark(computer, "wrong-computer"),
            "mismatch" => entry.mark(computer, "other-account"),
            _ => {}
        }
        results.push(if state == "in-use" {
            tool_use::in_use_result(computer)
        } else {
            result(computer, state)
        });
    }
    let fingerprint = entry.fingerprint.clone().unwrap_or_default();
    let login_id = entry.login_id.clone();
    if entry.holders.is_empty() {
        registry.logins.retain(|e| e.login_id != login_id);
    } else {
        registry.put_entry(entry);
    }
    Ok(DeliveryReceipt {
        login_id,
        fingerprint,
        results,
    })
}

struct CheckAnswer {
    computer: String,
    logins: Vec<credential::Summary>,
    previous: Vec<credential::Summary>,
    unreadable: Vec<String>,
    profiles: Option<Vec<ScannedProfile>>,
    tools: Option<Vec<tool_use::PinTool>>,
}

pub(super) async fn check(calls: &dyn Calls, registry: &mut Registry, known: &[Target], at: i64) {
    let now = stamp(at).unwrap_or_default();
    let mut answers: Vec<CheckAnswer> = Vec::new();
    for target in known {
        match inventory(calls, registry, target).await {
            Inventory::New(id) => {
                registry.note(&target.id, None);
                registry.computers.retain(|p| p.computer != target.id);
                registry.computers.push(Pin {
                    computer: target.id.clone(),
                    key: id.key,
                    host: id.host,
                    enrolled_at: now.clone(),
                    seen: None,
                    profiles: vec![],
                    tools: None,
                    newer: NewerFields::new(),
                });
                registry
                    .computers
                    .sort_by(|a, b| a.computer.cmp(&b.computer));
                if let Inventory::Ours {
                    logins,
                    previous,
                    unreadable,
                    profiles,
                    tools,
                    ..
                } = inventory(calls, registry, target).await
                {
                    if let Some(ref list) = profiles {
                        record_computer_profiles(registry, &target.id, list);
                    }
                    tool_use::record_tools(registry, &target.id, tools.clone());
                    answers.push(CheckAnswer {
                        computer: target.id.clone(),
                        logins,
                        previous,
                        unreadable,
                        profiles,
                        tools,
                    });
                } else {
                    mark_all(registry, &target.id, "unchecked");
                }
            }
            Inventory::Ours {
                logins,
                previous,
                unreadable,
                profiles,
                tools,
                ..
            } => {
                if let Some(pin) = registry
                    .computers
                    .iter_mut()
                    .find(|p| p.computer == target.id)
                {
                    pin.seen = None;
                    pin.tools = tools.clone();
                }
                registry.note(&target.id, None);
                if let Some(ref list) = profiles {
                    record_computer_profiles(registry, &target.id, list);
                }
                answers.push(CheckAnswer {
                    computer: target.id.clone(),
                    logins,
                    previous,
                    unreadable,
                    profiles,
                    tools,
                });
            }
            refused => answered_wrong(registry, &target.id, refused),
        }
    }
    for answer in &answers {
        for s in answer.logins.iter().chain(answer.previous.iter()) {
            if registry.entry(&s.login_id).is_none()
                && registry.logins.len() < MAX_LOGINS
                && static_kind(s.kind.word(), &s.provider).is_ok()
            {
                registry.logins.push(Entry {
                    login_id: s.login_id.clone(),
                    kind: s.kind,
                    provider: s.provider.clone(),
                    account: s.account.clone(),
                    fingerprint: None,
                    expires_at: None,
                    created_at: s.written_at.clone(),
                    holders: vec![],
                    newer: NewerFields::new(),
                });
            }
        }
    }
    for entry in &mut registry.logins {
        let mut ends: Vec<(String, Option<String>)> = Vec::new();
        for answer in &answers {
            let computer = &answer.computer;
            if let Some(list) = &answer.profiles {
                entry.prune_applied_profiles(computer, list);
            }
            match held(entry, &answer.logins, &answer.previous, &answer.unreadable) {
                Held::Absent => entry.drop_holder(computer),
                Held::Unreadable => entry.hold(computer, None, None, &now, "unreadable"),
                Held::OtherAccount => entry.hold(computer, None, None, &now, "other-account"),
                Held::Has(fp, expires_at) => {
                    let written_at = answer
                        .logins
                        .iter()
                        .find(|s| s.login_id == entry.login_id)
                        .map(|s| s.written_at.clone())
                        .unwrap_or_default();
                    let (prev_applied, prev_stored) = entry
                        .holder(computer)
                        .map(|h| (h.applied_fingerprints.clone(), h.profiles.clone()))
                        .unwrap_or_default();
                    let profiles = (entry.kind == Kind::ClaudeToken)
                        .then_some(answer.profiles.as_deref())
                        .flatten()
                        .map(|list| profile_uses(list, &fp, &prev_applied, prev_stored.as_deref()));
                    entry.hold_with_profiles(
                        computer,
                        Some(&fp),
                        expires_at.as_deref(),
                        &written_at,
                        "seen",
                        profiles,
                    );
                    ends.push((fp, expires_at));
                }
                Held::BackupOnly(fp, expires_at) => {
                    let written_at = answer
                        .previous
                        .iter()
                        .find(|s| s.login_id == entry.login_id)
                        .map(|s| s.written_at.clone())
                        .unwrap_or_default();
                    let (prev_applied, prev_stored) = entry
                        .holder(computer)
                        .map(|h| (h.applied_fingerprints.clone(), h.profiles.clone()))
                        .unwrap_or_default();
                    let profiles = (entry.kind == Kind::ClaudeToken)
                        .then_some(answer.profiles.as_deref())
                        .flatten()
                        .map(|list| profile_uses(list, &fp, &prev_applied, prev_stored.as_deref()));
                    entry.hold_with_profiles(
                        computer,
                        Some(&fp),
                        expires_at.as_deref(),
                        &written_at,
                        "backup-only",
                        profiles,
                    );
                }
            }
            if let Some(tools) = &answer.tools {
                tool_use::prune_applied_tools(entry, computer, tools);
            }
        }
        if entry.fingerprint.is_some()
            && !ends.is_empty()
            && entry
                .holders
                .iter()
                .all(|h| matches!(h.seen.as_str(), "seen" | "backup-only"))
            && !ends
                .iter()
                .any(|(fp, end)| Some(fp) == entry.fingerprint.as_ref() && end == &entry.expires_at)
        {
            entry.fingerprint = None;
            entry.expires_at = None;
        }
        if entry.fingerprint.is_none()
            && let Some((first, end)) = ends.first().cloned()
            && ends.iter().all(|(fp, e)| fp == &first && e == &end)
            && entry
                .holders
                .iter()
                .all(|h| matches!(h.seen.as_str(), "seen" | "backup-only"))
        {
            entry.fingerprint = Some(first);
            entry.expires_at = end;
        }
    }
    registry.logins.retain(|e| !e.holders.is_empty());
    registry.checked_at = Some(now);
}

fn mark_all(registry: &mut Registry, computer: &str, seen: &str) {
    for entry in &mut registry.logins {
        entry.mark(computer, seen);
    }
}

pub(super) async fn trust(
    calls: &dyn Calls,
    registry: &mut Registry,
    known: &[Target],
    body: &Map<String, Value>,
    at: i64,
) -> Result<(), Refuse> {
    only(body, &["computer", "key", "confirm"])?;
    let target = find(known, word(body, "computer")?).ok_or(Refuse::UnknownComputer)?;
    let key = word(body, "key")?;
    if word(body, "confirm")? != "trust" || !credential::valid_computer_key(key) {
        return Err(Refuse::Confirm);
    }
    let shown = registry
        .pin(&target.id)
        .and_then(|p| p.seen.as_ref().map(SeenComputer::as_id))
        .filter(|seen| seen.key == key)
        .ok_or(Refuse::Confirm)?;
    match inventory(calls, registry, target).await {
        Inventory::Other(now_seen) if now_seen == shown => {}
        _ => return Err(Refuse::Confirm),
    }
    registry.note(&target.id, None);
    registry.computers.retain(|p| p.computer != target.id);
    registry.computers.push(Pin {
        computer: target.id.clone(),
        key: shown.key,
        host: shown.host,
        enrolled_at: stamp(at)?,
        seen: None,
        profiles: vec![],
        tools: None,
        newer: NewerFields::new(),
    });
    registry
        .computers
        .sort_by(|a, b| a.computer.cmp(&b.computer));
    mark_all(registry, &target.id, "unchecked");
    Ok(())
}

pub(super) fn set_never_deliver(
    registry: &mut Registry,
    accounts: &[DeliveryAccount],
    body: &Map<String, Value>,
) -> Result<(), Refuse> {
    only(body, &["account", "neverDeliver", "confirm"])?;
    let account = word(body, "account")?;
    let mark = body
        .get("neverDeliver")
        .and_then(Value::as_bool)
        .ok_or(Refuse::InvalidBody)?;
    if word(body, "confirm")? != "never-deliver" {
        return Err(Refuse::Confirm);
    }
    if !public_account_id(&json!(account)) || !credential::valid_account(account) {
        return Err(Refuse::InvalidBody);
    }
    let row = accounts.iter().find(|a| a.id == account);
    let protected = is_protected_account(account)
        || row.is_some_and(|a| a.never_deliver_fixed || is_protected_account(&a.label));
    if mark {
        if row.is_none() && !protected {
            return Err(Refuse::UnknownAccount);
        }
        if !registry.never_deliver.iter().any(|id| id == account) {
            if registry.never_deliver.len() >= MAX_LOGINS {
                return Err(Refuse::TooMany);
            }
            registry.never_deliver.push(account.to_owned());
            registry.never_deliver.sort();
        }
    } else {
        if protected {
            return Err(Refuse::NeverDeliver);
        }
        registry.never_deliver.retain(|id| id != account);
    }
    Ok(())
}

fn profile_list(body: &Map<String, Value>, key: &str) -> Result<Vec<String>, Refuse> {
    let list = body
        .get(key)
        .and_then(Value::as_array)
        .ok_or(Refuse::InvalidBody)?;
    if list.is_empty() || list.len() > 64 {
        return Err(Refuse::InvalidBody);
    }
    let mut out = Vec::with_capacity(list.len());
    for item in list {
        let name = item.as_str().ok_or(Refuse::InvalidBody)?;
        if !valid_name(name) || out.iter().any(|existing| existing == name) {
            return Err(Refuse::InvalidBody);
        }
        out.push(name.to_owned());
    }
    Ok(out)
}

#[cfg(test)]
pub(super) async fn apply(
    calls: &dyn Calls,
    registry: &mut Registry,
    known: &[Target],
    body: &Map<String, Value>,
    at: i64,
) -> Result<DeliveryReceipt, Refuse> {
    apply_with_accounts(calls, registry, known, &[], body, at).await
}

pub(super) async fn apply_with_accounts(
    calls: &dyn Calls,
    registry: &mut Registry,
    known: &[Target],
    accounts: &[DeliveryAccount],
    body: &Map<String, Value>,
    at: i64,
) -> Result<DeliveryReceipt, Refuse> {
    only(
        body,
        &["loginId", "computer", "fingerprint", "profiles", "confirm"],
    )?;
    let id = word(body, "loginId")?;
    let computer = word(body, "computer")?;
    let fp = word(body, "fingerprint")?;
    let confirm = word(body, "confirm")?;
    let profiles = profile_list(body, "profiles")?;
    let mut entry = registry.entry(id).ok_or(Refuse::UnknownLogin)?.clone();
    if entry.kind != Kind::ClaudeToken || entry.provider != "claude" {
        return Err(Refuse::NotStatic);
    }
    if is_never_deliver(registry, &entry.account, accounts) {
        return Err(Refuse::NeverDeliver);
    }
    let target = find(known, computer).ok_or(Refuse::UnknownComputer)?;
    if confirm != "apply"
        || !credential::valid_fingerprint(fp)
        || !agrees(Some(&entry), computer, fp)
    {
        return Err(Refuse::Confirm);
    }
    let login_id = entry.login_id.clone();
    let recorded = entry.fingerprint.clone().unwrap_or_default();
    let all = |state: &str| DeliveryReceipt {
        login_id: login_id.clone(),
        fingerprint: recorded.clone(),
        results: profiles
            .iter()
            .map(|p| apply_result(&format!("{computer}:{p}"), state, false))
            .collect(),
    };
    let (key, scanned) = match probe(calls, registry, target, &mut entry).await {
        Probe::Stop(state) => {
            if state == "wrong-computer" {
                entry.mark(computer, "wrong-computer");
                registry.put_entry(entry.clone());
            }
            return Ok(all(state));
        }
        Probe::Ready {
            held: Held::Unreadable,
            ..
        } => {
            entry.hold(computer, None, None, &stamp(at)?, "unreadable");
            registry.put_entry(entry.clone());
            return Ok(all("unreadable"));
        }
        Probe::Ready {
            held: Held::OtherAccount,
            ..
        } => {
            entry.hold(computer, None, None, &stamp(at)?, "other-account");
            registry.put_entry(entry.clone());
            return Ok(all("mismatch"));
        }
        Probe::Ready {
            held: Held::Has(on_disk_fp, _),
            key,
            profiles: scanned,
        } if on_disk_fp == fp => (key, scanned),
        Probe::Ready { .. } => return Ok(all("changed")),
    };
    let (prev_applied, prev_stored) = entry
        .holder(computer)
        .map(|h| (h.applied_fingerprints.clone(), h.profiles.clone()))
        .unwrap_or_default();
    entry.set_profiles(
        computer,
        scanned
            .as_deref()
            .map(|list| profile_uses(list, fp, &prev_applied, prev_stored.as_deref())),
    );
    let mut results = Vec::with_capacity(profiles.len());
    for profile in &profiles {
        let label = format!("{computer}:{profile}");
        let scanned_row = scanned
            .as_deref()
            .and_then(|list| list.iter().find(|item| item.name == *profile));
        let scanned_folder = scanned_row.and_then(|row| row.folder.as_deref());
        let expect = match scanned_row {
            Some(row) if row.state == "unreadable" => {
                entry.set_profile_state(
                    computer,
                    profile,
                    scanned_folder,
                    "unreadable",
                    None,
                    false,
                );
                results.push(apply_result(&label, "unreadable", false));
                continue;
            }
            Some(row) if row.state == "token" => {
                if row.fingerprint.as_deref() == Some(fp) {
                    fp.to_owned()
                } else if let Some(existing_fp) = row.fingerprint.as_deref()
                    && applied_fingerprint_for(
                        &prev_applied,
                        prev_stored.as_deref(),
                        profile,
                        scanned_folder,
                    ) == Some(existing_fp)
                {
                    existing_fp.to_owned()
                } else {
                    entry.set_profile_state(
                        computer,
                        profile,
                        scanned_folder,
                        "other-token",
                        None,
                        false,
                    );
                    results.push(apply_result(&label, "changed", false));
                    continue;
                }
            }
            _ => "absent".to_owned(),
        };
        let mut args = entry.args();
        args["fingerprint"] = json!(fp);
        args["profile"] = json!(profile);
        if let Some(folder) = scanned_folder {
            args["folder"] = json!(folder);
        }
        args["expect"] = json!(expect);
        args["computer"] = json!(key);
        match calls.call(target, "login-apply", args).await {
            LoginReply::Value(value)
                if value["ok"] == true
                    && value["fingerprint"] == fp
                    && value["os"].as_str() == Some(target.os()) =>
            {
                let reply_folder = match value.get("folder") {
                    None | Some(Value::Null) => Ok(None),
                    Some(raw) => raw
                        .as_str()
                        .filter(|f| claude_profile_settings::valid_folder_key(f))
                        .map(Some)
                        .ok_or(()),
                };
                let Ok(reply_folder) = reply_folder else {
                    results.push(apply_result(&label, "mismatch", false));
                    continue;
                };
                if let (Some(expected), Some(actual)) = (scanned_folder, reply_folder)
                    && expected != actual
                {
                    results.push(apply_result(&label, "mismatch", false));
                    continue;
                }
                let folder = reply_folder.or(scanned_folder);
                let state = if value["written"] == "unchanged" {
                    "unchanged"
                } else {
                    "applied"
                };
                let has_signin = value["hasSignin"] == true;
                let written_by_aac = (state == "applied").then_some(fp);
                entry.set_profile_state(
                    computer,
                    profile,
                    folder,
                    "applied",
                    written_by_aac,
                    false,
                );
                results.push(apply_result(&label, state, has_signin));
            }
            LoginReply::Value(_) => results.push(apply_result(&label, "mismatch", false)),
            LoginReply::Failed(cause) => {
                let state = apply_failed(cause);
                if state == "unreadable" {
                    entry.set_profile_state(
                        computer,
                        profile,
                        scanned_folder,
                        "unreadable",
                        None,
                        false,
                    );
                }
                results.push(apply_result(&label, state, false));
            }
            LoginReply::NoAnswer => results.push(apply_result(&label, "unreachable", false)),
        }
    }
    registry.put_entry(entry);
    Ok(DeliveryReceipt {
        login_id,
        fingerprint: recorded,
        results,
    })
}

pub(super) async fn unapply(
    calls: &dyn Calls,
    registry: &mut Registry,
    known: &[Target],
    body: &Map<String, Value>,
    at: i64,
) -> Result<DeliveryReceipt, Refuse> {
    only(
        body,
        &["loginId", "computer", "fingerprint", "profiles", "confirm"],
    )?;
    let id = word(body, "loginId")?;
    let computer = word(body, "computer")?;
    let fp = word(body, "fingerprint")?;
    let confirm = word(body, "confirm")?;
    let profiles = profile_list(body, "profiles")?;
    let mut entry = registry.entry(id).ok_or(Refuse::UnknownLogin)?.clone();
    if entry.kind != Kind::ClaudeToken || entry.provider != "claude" {
        return Err(Refuse::NotStatic);
    }
    let target = find(known, computer).ok_or(Refuse::UnknownComputer)?;
    if confirm != "unapply"
        || !credential::valid_fingerprint(fp)
        || !agrees(Some(&entry), computer, fp)
    {
        return Err(Refuse::Confirm);
    }
    let login_id = entry.login_id.clone();
    let recorded = entry.fingerprint.clone().unwrap_or_default();
    let all = |state: &str| DeliveryReceipt {
        login_id: login_id.clone(),
        fingerprint: recorded.clone(),
        results: profiles
            .iter()
            .map(|p| unapply_result(&format!("{computer}:{p}"), state))
            .collect(),
    };
    let (key, scanned) = match probe(calls, registry, target, &mut entry).await {
        Probe::Stop(state) => {
            if state == "wrong-computer" {
                entry.mark(computer, "wrong-computer");
                registry.put_entry(entry.clone());
            }
            return Ok(all(state));
        }
        Probe::Ready {
            held: Held::Unreadable,
            ..
        } => {
            entry.hold(computer, None, None, &stamp(at)?, "unreadable");
            registry.put_entry(entry.clone());
            return Ok(all("unreadable"));
        }
        Probe::Ready {
            held: Held::OtherAccount,
            ..
        } => {
            entry.hold(computer, None, None, &stamp(at)?, "other-account");
            registry.put_entry(entry.clone());
            return Ok(all("mismatch"));
        }
        Probe::Ready {
            held: Held::Has(on_disk_fp, _) | Held::BackupOnly(on_disk_fp, _),
            key,
            profiles: scanned,
        } if on_disk_fp == fp => (key, scanned),
        Probe::Ready { .. } => return Ok(all("changed")),
    };
    let (prev_applied, prev_stored) = entry
        .holder(computer)
        .map(|h| (h.applied_fingerprints.clone(), h.profiles.clone()))
        .unwrap_or_default();
    entry.set_profiles(
        computer,
        scanned
            .as_deref()
            .map(|list| profile_uses(list, fp, &prev_applied, prev_stored.as_deref())),
    );
    let mut results = Vec::with_capacity(profiles.len());
    for profile in &profiles {
        let label = format!("{computer}:{profile}");
        let scanned_row = scanned
            .as_deref()
            .and_then(|list| list.iter().find(|item| item.name == *profile));
        let scanned_folder = scanned_row.and_then(|row| row.folder.as_deref());
        if scanned.is_some() && scanned_row.is_none() {
            entry.clear_applied_profile(computer, profile, None);
            results.push(unapply_result(&label, "absent"));
            continue;
        }
        let recorded = entry.holder(computer).and_then(|h| {
            applied_fingerprint_for(
                &h.applied_fingerprints,
                h.profiles.as_deref(),
                profile,
                scanned_folder,
            )
            .map(str::to_owned)
        });
        let expect = match scanned_row {
            Some(row) if row.state == "unreadable" => {
                entry.set_profile_state(
                    computer,
                    profile,
                    scanned_folder,
                    "unreadable",
                    None,
                    false,
                );
                results.push(unapply_result(&label, "unreadable"));
                continue;
            }
            Some(row) if row.state == "token" => match row.fingerprint.as_deref() {
                Some(row_fp) if row_fp == fp || recorded.as_deref() == Some(row_fp) => row_fp,
                _ => {
                    entry.set_profile_state(
                        computer,
                        profile,
                        scanned_folder,
                        "other-token",
                        None,
                        true,
                    );
                    results.push(unapply_result(&label, "changed"));
                    continue;
                }
            },
            _ => recorded.as_deref().unwrap_or(fp),
        };
        let mut args = entry.args();
        args["profile"] = json!(profile);
        if let Some(folder) = scanned_folder {
            args["folder"] = json!(folder);
        }
        args["expect"] = json!(expect);
        args["computer"] = json!(key);
        match calls.call(target, "login-unapply", args).await {
            LoginReply::Value(value)
                if value["ok"] == true && value["os"].as_str() == Some(target.os()) =>
            {
                let reply_folder = match value.get("folder") {
                    None | Some(Value::Null) => Ok(None),
                    Some(raw) => raw
                        .as_str()
                        .filter(|f| claude_profile_settings::valid_folder_key(f))
                        .map(Some)
                        .ok_or(()),
                };
                let Ok(reply_folder) = reply_folder else {
                    results.push(unapply_result(&label, "mismatch"));
                    continue;
                };
                if let (Some(expected), Some(actual)) = (scanned_folder, reply_folder)
                    && expected != actual
                {
                    results.push(unapply_result(&label, "mismatch"));
                    continue;
                }
                let folder = reply_folder.or(scanned_folder);
                let state = if value["removed"] == true {
                    "unapplied"
                } else {
                    "absent"
                };
                entry.set_profile_state(computer, profile, folder, "not-applied", None, true);
                results.push(unapply_result(&label, state));
            }
            LoginReply::Value(_) => results.push(unapply_result(&label, "mismatch")),
            LoginReply::Failed(cause) => {
                let state = apply_failed(cause);
                if state == "unreadable" {
                    entry.set_profile_state(
                        computer,
                        profile,
                        scanned_folder,
                        "unreadable",
                        None,
                        false,
                    );
                }
                results.push(unapply_result(&label, state));
            }
            LoginReply::NoAnswer => results.push(unapply_result(&label, "unreachable")),
        }
    }
    registry.put_entry(entry);
    Ok(DeliveryReceipt {
        login_id,
        fingerprint: recorded,
        results,
    })
}

fn ends(kind: Kind, expires_at: Option<&str>, at: i64) -> (String, String) {
    let Some(ms) = expires_at.and_then(aac_num::ecma::parse_instant) else {
        return match kind {
            Kind::ClaudeToken => ("End not known".into(), "unknown".into()),
            Kind::ApiKey => ("No set end".into(), "ok".into()),
        };
    };
    let days = (ms - at).div_euclid(DAY_MS);
    let plural = |n: i64, unit: &str| format!("in {n} {unit}{}", if n == 1 { "" } else { "s" });
    if ms <= at {
        ("Ended".into(), "ended".into())
    } else if days == 0 {
        let hours = ((ms - at) / 3_600_000).max(1);
        (plural(hours, "hour"), "expiring".into())
    } else if days <= EXPIRING_DAYS {
        (plural(days, "day"), "expiring".into())
    } else {
        (
            expires_at
                .unwrap_or_default()
                .get(..10)
                .unwrap_or_default()
                .to_owned(),
            "ok".into(),
        )
    }
}

fn computer_label(id: &str) -> String {
    aac_status::computers::registry()
        .get(id)
        .or_else(|| aac_status::computers::computer(id))
        .and_then(|row| row["label"].as_str())
        .map_or_else(|| id.to_owned(), str::to_owned)
}

pub(super) fn accounts(rows: &[Value]) -> Vec<DeliveryAccount> {
    let mut out: Vec<DeliveryAccount> = rows
        .iter()
        .filter(|row| row.get("hidden") != Some(&Value::Bool(true)))
        .filter_map(|row| {
            let id = row["id"].as_str()?;
            let provider = row["provider"].as_str()?;
            let admitted = provider == "claude"
                || aac_providers::provider(provider).is_some_and(|p| p.key_store);
            if !admitted || !public_account_id(&row["id"]) || !credential::valid_account(id) {
                return None;
            }
            let label = row["email"]
                .as_str()
                .or_else(|| row["label"].as_str())
                .filter(|s| (1..=120).contains(&s.len()) && !s.contains(['\n', '\r']))
                .unwrap_or(id);
            let protected = is_protected_account(id) || is_protected_account(label);
            Some(DeliveryAccount {
                id: id.to_owned(),
                provider: provider.to_owned(),
                label: label.to_owned(),
                never_deliver: protected,
                never_deliver_fixed: protected,
            })
        })
        .collect();
    out.sort_by(|a, b| (&a.provider, &a.label).cmp(&(&b.provider, &b.label)));
    out.dedup_by(|a, b| a.id == b.id);
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SigninProfileState {
    Absent,
    Token(String),
    Unreadable,
}

fn signin_profiles(sign_in: &[Value]) -> BTreeMap<String, Vec<(String, SigninProfileState)>> {
    let mut by_computer: BTreeMap<String, BTreeMap<String, SigninProfileState>> = BTreeMap::new();
    for row in sign_in {
        if row["provider"].as_str() != Some("claude") {
            continue;
        }
        if row["name"].as_str() == Some("saved-profiles")
            && row["configDir"].as_str() == Some("discovery")
        {
            continue;
        }
        if matches!(
            row["error"].as_str(),
            Some("collection unavailable" | "no collection route from this host")
        ) {
            continue;
        }
        let Some(computer) = row["machine"]
            .as_str()
            .or_else(|| row["platform"].as_str())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(profile) = row["name"].as_str().filter(|name| valid_name(name)) else {
            continue;
        };
        let unreadable = row
            .get("settingsWarning")
            .and_then(Value::as_str)
            .is_some_and(|warning| !warning.is_empty());
        let state = if unreadable {
            SigninProfileState::Unreadable
        } else if let Some(fp) = row["staticToken"]
            .as_str()
            .filter(|tok| credential::valid_fingerprint(tok))
        {
            SigninProfileState::Token(fp.to_owned())
        } else {
            SigninProfileState::Absent
        };
        by_computer
            .entry(computer.to_owned())
            .or_default()
            .entry(profile.to_owned())
            .and_modify(|existing| {
                if state == SigninProfileState::Unreadable
                    || *existing == SigninProfileState::Absent
                {
                    *existing = state.clone();
                }
            })
            .or_insert(state);
    }
    by_computer
        .into_iter()
        .map(|(computer, profiles)| (computer, profiles.into_iter().collect()))
        .collect()
}

pub(super) fn view(
    registry: &Registry,
    known: &[Target],
    accounts: Vec<DeliveryAccount>,
    at: i64,
) -> DeliveryView {
    view_with_signins(registry, known, accounts, &[], at)
}

pub(super) fn view_with_signins(
    registry: &Registry,
    known: &[Target],
    mut accounts: Vec<DeliveryAccount>,
    sign_in: &[Value],
    at: i64,
) -> DeliveryView {
    for account in &mut accounts {
        let protected = account.never_deliver_fixed
            || is_protected_account(&account.id)
            || is_protected_account(&account.label);
        account.never_deliver_fixed = protected;
        account.never_deliver = account.never_deliver
            || protected
            || registry.never_deliver.iter().any(|id| id == &account.id);
    }
    let mut key_providers: Vec<String> = aac_providers::PROVIDERS
        .iter()
        .filter(|row| row.key_store)
        .map(|row| row.id.as_str().to_owned())
        .collect();
    key_providers.sort();
    let scanned_by_computer = signin_profiles(sign_in);
    let label = |id: &str| {
        accounts.iter().find(|a| a.id == id).map_or_else(
            || "Not on the Accounts page".to_owned(),
            |a| a.label.clone(),
        )
    };
    let logins = registry
        .logins
        .iter()
        .map(|e| {
            let (ends_text, health) = ends(e.kind, e.expires_at.as_deref(), at);
            DeliveredLogin {
                login_id: e.login_id.clone(),
                kind: e.kind.word().into(),
                provider: e.provider.clone(),
                account: e.account.clone(),
                account_label: label(&e.account),
                fingerprint: e.fingerprint.clone().unwrap_or_default(),
                expires_at: e.expires_at.clone(),
                ends_text,
                health,
                holders: e
                    .holders
                    .iter()
                    .map(|h| {
                        let profiles = if e.kind == Kind::ClaudeToken {
                            let mut list: Vec<ProfileUse> = h
                                .profiles
                                .as_ref()
                                .map(|items| items.iter().map(StoredProfileUse::to_use).collect())
                                .unwrap_or_default();
                            if let Some(scanned) = scanned_by_computer.get(&h.computer) {
                                for (name, scanned_state) in scanned {
                                    if list.iter().any(|u| u.name == *name) {
                                        continue;
                                    }
                                    let state = match scanned_state {
                                        SigninProfileState::Unreadable => "unreadable",
                                        SigninProfileState::Token(fp)
                                            if h.fingerprint.as_deref() == Some(fp.as_str())
                                                || h.applied_fingerprints
                                                    .get(name)
                                                    .map(String::as_str)
                                                    == Some(fp.as_str()) =>
                                        {
                                            "applied"
                                        }
                                        SigninProfileState::Token(_) => "other-token",
                                        SigninProfileState::Absent => "not-applied",
                                    };
                                    list.push(ProfileUse {
                                        name: name.clone(),
                                        state: state.to_owned(),
                                    });
                                }
                                list.sort_by(|a, b| a.name.cmp(&b.name));
                            }
                            list
                        } else {
                            vec![]
                        };
                        LoginHolder {
                            computer: h.computer.clone(),
                            delivered_at: h.delivered_at.clone(),
                            fingerprint: h.fingerprint.clone().unwrap_or_default(),
                            state: e.state(h).into(),
                            profiles,
                            tools: tool_use::holder_tools(e, h, registry.pin(&h.computer)),
                        }
                    })
                    .collect(),
            }
        })
        .collect();
    DeliveryView {
        version: DELIVERY_VIEW_VERSION,
        generated_at: storage::iso(at).unwrap_or_default(),
        checked_at: registry.checked_at.clone(),
        computers: known
            .iter()
            .map(|t| {
                let pin = registry.pin(&t.id);
                let seen = pin.and_then(|p| p.seen.as_ref().map(SeenComputer::as_id));
                let pinned = pin.map(|p| p.host.clone()).unwrap_or_default();
                let mut profiles: Vec<String> = pin.map(|p| p.profiles.clone()).unwrap_or_default();
                if let Some(scanned) = scanned_by_computer.get(&t.id) {
                    for (name, _) in scanned {
                        if !profiles.contains(name) {
                            profiles.push(name.clone());
                        }
                    }
                }
                profiles.sort();
                profiles.dedup();
                if let Some(note) = registry.notes.iter().find(|n| n.computer == t.id) {
                    return DeliveryComputer {
                        id: t.id.clone(),
                        label: computer_label(&t.id),
                        state: note.state.clone(),
                        host: if note.host.is_empty() {
                            pinned
                        } else {
                            note.host.clone()
                        },
                        seen_key: String::new(),
                        profiles,
                        tools: tool_use::computer_tools(pin),
                    };
                }
                DeliveryComputer {
                    id: t.id.clone(),
                    label: computer_label(&t.id),
                    state: match (pin, &seen) {
                        (None, _) => "new",
                        (Some(_), Some(_)) => "other",
                        (Some(_), None) => "enrolled",
                    }
                    .into(),
                    host: seen.as_ref().map(|s| s.host.clone()).unwrap_or(pinned),
                    seen_key: seen.map(|s| s.key).unwrap_or_default(),
                    profiles,
                    tools: tool_use::computer_tools(pin),
                }
            })
            .collect(),
        accounts,
        kinds: vec![
            DeliveryKind {
                kind: "claude-token".into(),
                label: "Claude setup-token token".into(),
                providers: vec!["claude".into()],
            },
            DeliveryKind {
                kind: "api-key".into(),
                label: "API key".into(),
                providers: key_providers,
            },
        ],
        logins,
        tool_targets: tool_use::tool_targets(),
    }
}

pub(super) fn static_logins(
    root: &std::path::Path,
) -> Result<BTreeMap<(String, String), crate::signins::Delivered>, Refuse> {
    let registry = load_registry(root)?;
    Ok(registry
        .logins
        .iter()
        .filter(|entry| entry.kind == Kind::ClaudeToken && entry.provider == "claude")
        .flat_map(|entry| {
            entry.holders.iter().filter_map(|holder| {
                let fingerprint = holder.fingerprint.clone()?;
                let end = holder.expires_at.as_deref().filter(|_| holder.end_seen);
                Some((
                    (holder.computer.clone(), fingerprint),
                    crate::signins::Delivered {
                        token: crate::signins::static_token(&entry.account, end),
                        end_read: holder.end_seen,
                    },
                ))
            })
        })
        .collect())
}

fn read_registry(native: &NativeOwners) -> Result<(aac_files::OwnedStore, Registry), Refuse> {
    let rows = aac_files::registry::rows().map_err(|_| Refuse::Registry)?;
    let store = native
        .owners
        .claim(rows, REGISTRY_ROW, native.agents.root(), None)
        .map_err(|_| Refuse::Unavailable)?;
    let registry = match store.read() {
        Ok(bytes) => Registry::parse(&bytes).ok_or(Refuse::Registry)?,
        Err(e) if e.cause == Cause::NotInstalled => Registry {
            version: 1,
            ..Registry::default()
        },
        Err(_) => return Err(Refuse::Registry),
    };
    Ok((store, registry))
}

pub(super) fn delivered_logins(
    root: &std::path::Path,
    rows: &[Value],
    at: i64,
) -> Vec<DeliveredLogin> {
    load_registry(root)
        .map(|registry| view(&registry, &[], accounts(rows), at).logins)
        .unwrap_or_default()
}

fn load_registry(root: &std::path::Path) -> Result<Registry, Refuse> {
    use aac_files::read::{self, Mode, Owner, Read, ReadPolicy};
    let row = aac_files::registry::row(REGISTRY_ROW).map_err(|_| Refuse::Registry)?;
    let policy = ReadPolicy::capped(row.max_bytes)
        .mode(Mode::Private)
        .owner(Owner::Mine);
    match read::read(&root.join(&row.path), &policy) {
        Read::Absent => Ok(Registry {
            version: 1,
            ..Registry::default()
        }),
        Read::Bytes(bytes, _) => Registry::parse(&bytes).ok_or(Refuse::Registry),
        _ => Err(Refuse::Registry),
    }
}

fn save_registry(store: &aac_files::OwnedStore, registry: &Registry) -> Result<(), Refuse> {
    let mut bytes = serde_json::to_vec(registry).map_err(|_| Refuse::Registry)?;
    bytes.push(b'\n');
    store.write(&bytes).map_err(|_| Refuse::Registry)
}

fn activity_room(registry: &mut Registry, action: Action, targets: usize) -> Result<(), Refuse> {
    let limit = aac_store::logins::BATCH_LIMIT;
    let excess = (registry.pending_events.len() + targets).saturating_sub(limit);
    if excess == 0 {
        return Ok(());
    }
    if action != Action::Remove {
        return Err(Refuse::ActivityStore);
    }
    let dropped = excess.min(registry.pending_events.len());
    registry.pending_events.drain(..dropped);
    Ok(())
}

pub(super) fn attention(root: &std::path::Path, at: i64) -> LoginAttention {
    load_registry(root).map_or_else(
        |_| LoginAttention::unavailable(),
        |r| activity::attention(&r, at),
    )
}

async fn flush_activity(
    sink: &LoginEventSink,
    store: &std::sync::Arc<aac_files::OwnedStore>,
    registry: &mut Registry,
    at: i64,
) {
    if !registry.pending_events.is_empty() {
        if !sink.record(&registry.pending_events).await {
            return;
        }
        let mut saved = registry.clone();
        saved.pending_events.clear();
        if tokio::task::spawn_blocking({
            let store = store.clone();
            move || save_registry(&store, &saved)
        })
        .await
        .is_ok_and(|outcome| outcome.is_ok())
        {
            registry.pending_events.clear();
        }
    }
    let records = activity::expiry_records(registry, at);
    for batch in records.chunks(aac_store::logins::BATCH_LIMIT) {
        if !sink.record(batch).await {
            break;
        }
    }
}

pub(super) async fn activity_job(
    native: NativeOwners,
    sink: LoginEventSink,
    cancel: aac_transport::CancellationToken,
) {
    let mut ticker = tokio::time::interval(std::time::Duration::from_secs(60));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = ticker.tick() => (),
        }
        let root = native.agents.root().to_owned();
        let at = now();
        let due = tokio::task::spawn_blocking(move || {
            load_registry(&root).is_ok_and(|registry| {
                !registry.pending_events.is_empty()
                    || activity::attention(&registry, at).ending_soon > 0
            })
        })
        .await
        .unwrap_or(false);
        if due {
            let _ = native
                .queues
                .run("logins", async {
                    let owner = native.clone();
                    if let Ok(Ok((store, mut registry))) =
                        tokio::task::spawn_blocking(move || read_registry(&owner)).await
                    {
                        flush_activity(&sink, &std::sync::Arc::new(store), &mut registry, now())
                            .await;
                    }
                })
                .await;
        }
    }
}

async fn known_targets(native: &NativeOwners) -> Vec<Target> {
    native
        .agents
        .usage_hosts()
        .await
        .into_iter()
        .map(|host| Target {
            id: host.id,
            platform: host.platform.to_owned(),
            alias: host.alias,
        })
        .collect()
}

async fn account_rows(native: &NativeOwners) -> Vec<DeliveryAccount> {
    let Some(usage) = &native.usage else {
        return vec![];
    };
    let cache = usage.cache.clone();
    tokio::task::spawn_blocking(move || {
        let at = now();
        let rows = storage::iso(at)
            .and_then(|stamp| cache.merged_accounts(&stamp, at).ok())
            .unwrap_or_default();
        accounts(&rows)
    })
    .await
    .unwrap_or_default()
}

fn reply<T: Serialize>(status: u16, value: &T) -> Reply {
    let bytes = serde_json::to_vec(value).unwrap_or_default();
    super::no_store(crate::public_auth::json_bytes(status, bytes))
}

fn signin_rows_snapshot(native: &NativeOwners) -> Vec<Value> {
    native
        .usage
        .as_ref()
        .and_then(|usage| {
            usage
                .signin_rows
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone()
        })
        .unwrap_or_default()
}

pub(super) async fn handle(native: &NativeOwners, action: Action, request: Request) -> Reply {
    if request.method() == Method::OPTIONS {
        return match action {
            Action::View => lifecycle::options("GET, HEAD", "9"),
            _ => lifecycle::options("POST", "4"),
        };
    }
    if action == Action::View {
        if let Err(reply) = lifecycle::admit(&request) {
            return reply;
        }
        if request.uri().query().is_some() {
            return lifecycle::unexpected_query();
        }
        let known = known_targets(native).await;
        let accounts = account_rows(native).await;
        let sign_in = signin_rows_snapshot(native);
        let root = native.agents.root().to_owned();
        let registry = tokio::task::spawn_blocking(move || load_registry(&root))
            .await
            .unwrap_or(Err(Refuse::Registry));
        return match registry {
            Ok(registry) => reply(
                200,
                &view_with_signins(&registry, &known, accounts, &sign_in, now()),
            ),
            Err(refuse) => refuse.reply(),
        };
    }
    if let Err(reply) = lifecycle::mutation_admission(&request) {
        return reply;
    }
    let secure = request
        .extensions()
        .get::<DashboardAccess>()
        .is_some_and(lifecycle::destructive_hop);
    if !secure {
        return Refuse::Secure.reply();
    }
    let body = match lifecycle::mutation_body(request).await {
        Ok(body) => body,
        Err(reply) => return reply,
    };
    let known = known_targets(native).await;
    let accounts = account_rows(native).await;
    let sign_in = signin_rows_snapshot(native);
    let put = if action == Action::Put {
        match parse_put(&body, &accounts, &known) {
            Ok(put) => Some(put),
            Err(refuse) => return refuse.reply(),
        }
    } else {
        None
    };
    if action == Action::Check && !body.is_empty() {
        return Refuse::InvalidBody.reply();
    }
    let native = native.clone();
    let answer = tokio::spawn(async move {
        native
            .queues
            .run("logins", async {
                let calls = Live(native.agents.clone());
                let native2 = native.clone();
                let (store, mut registry) =
                    tokio::task::spawn_blocking(move || read_registry(&native2))
                        .await
                        .map_err(|_| Refuse::Registry)??;
                let store = std::sync::Arc::new(store);
                let at = now();
                let sink = native.login_event_sink.as_ref();
                let operation = if let Some(sink) = sink
                    && !matches!(
                        action,
                        Action::View | Action::Check | Action::Trust | Action::NeverDeliver
                    ) {
                    if registry.pending_events.len() + known.len() > aac_store::logins::BATCH_LIMIT
                    {
                        flush_activity(sink, &store, &mut registry, at).await;
                    }
                    activity_room(&mut registry, action, known.len())?;
                    Some(storage::hex(
                        &storage::random::<16>().map_err(|_| Refuse::Registry)?,
                    ))
                } else {
                    None
                };
                let prior = body
                    .get("loginId")
                    .and_then(Value::as_str)
                    .and_then(|id| registry.entry(id))
                    .cloned();
                let receipt = match action {
                    Action::Put => match put {
                        Some(put) => {
                            if is_never_deliver(&registry, &put.account, &accounts) {
                                return Err(Refuse::NeverDeliver);
                            }
                            Some(deliver(&calls, &mut registry, &known, put, at).await?)
                        }
                        None => return Err(Refuse::InvalidBody),
                    },
                    Action::Copy => Some(
                        copy_with_accounts(&calls, &mut registry, &known, &accounts, &body, at)
                            .await?,
                    ),
                    Action::Remove => Some(remove(&calls, &mut registry, &known, &body).await?),
                    Action::Apply if body.contains_key("tools") => Some(
                        tool_use::apply_tools(&calls, &mut registry, &known, &accounts, &body, at)
                            .await?,
                    ),
                    Action::Unapply if body.contains_key("tools") => Some(
                        tool_use::unapply_tools(&calls, &mut registry, &known, &body, at).await?,
                    ),
                    Action::Apply => Some(
                        apply_with_accounts(&calls, &mut registry, &known, &accounts, &body, at)
                            .await?,
                    ),
                    Action::Unapply => {
                        Some(unapply(&calls, &mut registry, &known, &body, at).await?)
                    }
                    Action::Check => {
                        check(&calls, &mut registry, &known, at).await;
                        None
                    }
                    Action::Trust => {
                        trust(&calls, &mut registry, &known, &body, at).await?;
                        None
                    }
                    Action::NeverDeliver => {
                        set_never_deliver(&mut registry, &accounts, &body)?;
                        None
                    }
                    Action::View => None,
                };
                let received_at = now();
                if let (Some(operation), Some(receipt)) = (operation, receipt.as_ref()) {
                    let records = activity::receipt_records(
                        prior.as_ref(),
                        &registry,
                        receipt,
                        &operation,
                        received_at,
                    );
                    registry.pending_events.extend(records);
                }
                let saved = registry.clone();
                tokio::task::spawn_blocking({
                    let store = store.clone();
                    move || save_registry(&store, &saved)
                })
                .await
                .map_err(|_| Refuse::Registry)??;
                if let Some(sink) = sink {
                    flush_activity(sink, &store, &mut registry, received_at).await;
                }
                native.changed();
                Ok(match receipt {
                    Some(receipt) => serde_json::to_value(receipt).unwrap_or(Value::Null),
                    None => serde_json::to_value(view_with_signins(
                        &registry, &known, accounts, &sign_in, at,
                    ))
                    .unwrap_or(Value::Null),
                })
            })
            .await
            .map_err(|_| Refuse::Registry)?
    })
    .await;
    match answer {
        Ok(Ok(value)) => reply(200, &value),
        Ok(Err(refuse)) => refuse.reply(),
        Err(_) => Refuse::Registry.reply(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use aac_api::login_delivery::ToolUse;
    use aac_test_support::tempfile;
    use std::{collections::BTreeMap, path::PathBuf};

    const TOKEN: &str = "sk-ant-oat01-TESTONLY-delivery-token-00000000000";
    const OTHER: &str = "sk-ant-oat01-TESTONLY-delivery-token-11111111111";
    const THIRD: &str = "sk-ant-oat01-TESTONLY-delivery-token-22222222222";
    const AT: i64 = 1_795_000_000_000;

    struct Fake {
        homes: BTreeMap<String, tempfile::TempDir>,
        os: BTreeMap<String, String>,
        routes: BTreeMap<String, String>,
        down: Vec<String>,
        strip: Vec<String>,
        calls_log: std::sync::Mutex<Vec<(String, &'static str)>>,
        no_tools: Vec<String>,
        no_profiles: Vec<String>,
    }

    impl Fake {
        fn new(ids: &[&str]) -> Self {
            Self {
                homes: ids
                    .iter()
                    .map(|id| (id.to_string(), tempfile::tempdir().unwrap()))
                    .collect(),
                os: BTreeMap::new(),
                routes: BTreeMap::new(),
                down: vec![],
                strip: vec![],
                no_tools: vec![],
                no_profiles: vec![],
                calls_log: std::sync::Mutex::new(vec![]),
            }
        }
        fn take_verbs(&self) -> Vec<(String, &'static str)> {
            std::mem::take(&mut self.calls_log.lock().unwrap())
        }
        fn home(&self, id: &str) -> PathBuf {
            self.homes[id].path().to_path_buf()
        }
        fn file(&self, id: &str, login: &str) -> PathBuf {
            self.home(id)
                .join(format!(".ccs/logins/claude-{login}.json"))
        }
    }

    impl Calls for Fake {
        fn call<'a>(
            &'a self,
            target: &'a Target,
            verb: &'static str,
            mut args: Value,
        ) -> Pending<'a> {
            Box::pin(async move {
                self.calls_log
                    .lock()
                    .unwrap()
                    .push((target.id.clone(), verb));
                if self.down.contains(&target.id) {
                    return LoginReply::NoAnswer;
                }
                let home = self.routes.get(&target.id).unwrap_or(&target.id);
                args["home"] = json!(self.home(home).to_str().unwrap());
                if verb == "login-put" {
                    args["nowMs"] = json!(AT);
                }
                match aac_agent::login_verb(verb, &args) {
                    Ok(mut value) => {
                        if let Some(os) = self.os.get(&target.id) {
                            value["os"] = json!(os);
                        } else if value.get("os").is_some() {
                            value["os"] = json!(target.os());
                        }
                        if self.strip.contains(&target.id)
                            && let Some(map) = value.as_object_mut()
                        {
                            map.remove("computer");
                        }
                        if self.no_tools.contains(&target.id)
                            && let Some(map) = value.as_object_mut()
                        {
                            map.remove("tools");
                        }
                        if self.no_profiles.contains(&target.id)
                            && let Some(map) = value.as_object_mut()
                        {
                            map.remove("profiles");
                            map.remove("profileFolders");
                        }
                        LoginReply::Value(value)
                    }
                    Err(failure) => LoginReply::Failed(failure.cause),
                }
            })
        }
    }

    fn known() -> Vec<Target> {
        vec![
            Target {
                id: "ubuntu".into(),
                platform: "ubuntu".into(),
                alias: None,
            },
            Target {
                id: "nas1".into(),
                platform: "ubuntu".into(),
                alias: Some("nas1".into()),
            },
        ]
    }

    fn accounts() -> Vec<DeliveryAccount> {
        super::accounts(&[
            json!({"id":"claude:me","provider":"claude","email":"me@example.com"}),
            json!({"id":"zai:1","provider":"zai","label":"Z"}),
            json!({"id":"codex:1","provider":"codex","email":"c@example.com"}),
        ])
    }

    fn body(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    fn targets(list: &[(&str, &str)]) -> Value {
        Value::Array(
            list.iter()
                .map(|(c, e)| json!({"computer": c, "expect": e}))
                .collect(),
        )
    }

    fn put_body(secret: &str, computers: &[&str]) -> Map<String, Value> {
        let list: Vec<(&str, &str)> = computers.iter().map(|c| (*c, "absent")).collect();
        body(
            json!({"kind":"claude-token","provider":"claude","account":"claude:me",
            "secret":secret,"expiresOn":null,"targets":targets(&list),"confirm":"deliver"}),
        )
    }

    fn replace_body(id: &str, secret: &str, list: &[(&str, &str)]) -> Map<String, Value> {
        body(
            json!({"loginId":id,"kind":"claude-token","provider":"claude","account":"claude:me",
            "secret":secret,"expiresOn":null,"targets":targets(list),"confirm":"replace"}),
        )
    }

    #[tokio::test]
    async fn login_events_track_successful_receipts_per_computer_and_generation() {
        use aac_store::logins::{Transition, account_key};
        let mut fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut registry = enrolled(&fake, &known).await;
        fake.down.push("nas1".into());
        let mut delivery_body = put_body(TOKEN, &["ubuntu", "nas1"]);
        delivery_body.insert("expiresOn".into(), json!("2026-11-19"));
        let put = parse_put(&delivery_body, &accounts(), &known).unwrap();
        let receipt = deliver(&fake, &mut registry, &known, put, AT)
            .await
            .unwrap();
        let operation = "abcdef0123456789abcdef0123456789";
        let records = activity::receipt_records(None, &registry, &receipt, operation, AT);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].transition, Transition::Delivered);
        assert_eq!(records[0].fact.computer, "ubuntu");
        assert_eq!(records[0].fact.account, account_key("claude:me"));
        assert_eq!(records[0].fact.fingerprint, fp(TOKEN));
        assert_eq!(
            records[0].fact.expires_at.as_deref(),
            Some("2026-11-19T00:00:00Z")
        );
        let prior = registry.logins[0].clone();
        let applied = DeliveryReceipt {
            login_id: receipt.login_id.clone(),
            fingerprint: receipt.fingerprint.clone(),
            results: vec![
                result("ubuntu:first", "applied"),
                result("ubuntu:second", "applied"),
                result("nas1:third", "unreadable"),
            ],
        };
        let records = activity::receipt_records(None, &registry, &applied, operation, AT);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].transition, Transition::Applied);
        assert_eq!(records[0].fact.computer, "ubuntu");
        let remove_body = body(json!({
            "loginId": receipt.login_id,
            "targets": [{"computer": "ubuntu", "expect": receipt.fingerprint}],
            "confirm": "remove"
        }));
        let removed = remove(&fake, &mut registry, &known, &remove_body)
            .await
            .unwrap();
        assert!(registry.logins.is_empty());
        let records = activity::receipt_records(Some(&prior), &registry, &removed, operation, AT);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].transition, Transition::Removed);
        assert_eq!(records[0].fact.fingerprint, fp(TOKEN));
        assert_eq!(records[0].fact.expires_at, prior.expires_at);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn login_outbox_survives_a_store_failure_and_clears_after_acknowledgement() {
        use crate::{
            public_auth::{DashboardEvents, HubCache},
            store_host::{StoreBoot, StoreHost},
        };
        use std::sync::Arc;

        let root = tempfile::tempdir().unwrap();
        let path = root.path().canonicalize().unwrap();
        let (native, jobs) = NativeOwners::start(
            path.clone(),
            super::super::Groups {
                writes: true,
                ..Default::default()
            },
            HubCache::default(),
            DashboardEvents(tokio::sync::broadcast::channel(4).0),
            Default::default(),
            Arc::new(crate::agent_transport::Agents::with_default(
                path.clone(),
                true,
            )),
        )
        .unwrap();
        let (store, _) = read_registry(&native).unwrap();
        let store = Arc::new(store);
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut registry = enrolled(&fake, &known).await;
        let put = parse_put(&put_body(TOKEN, &["ubuntu"]), &accounts(), &known).unwrap();
        let receipt = deliver(&fake, &mut registry, &known, put, AT)
            .await
            .unwrap();
        let records = activity::receipt_records(
            None,
            &registry,
            &receipt,
            "abcdef0123456789abcdef0123456789",
            AT,
        );
        registry.pending_events = records.clone();
        save_registry(&store, &registry).unwrap();

        let boot = |dir| StoreBoot {
            binding_identity: aac_store::build_identity(),
            dir,
            retention_days: 0,
            cache_bytes: None,
            activity_retention_days: None,
            snapshot_directory: None,
            share_backup_dir: None,
            share_backup_off: true,
        };
        let blocked = path.join("blocked");
        std::fs::write(&blocked, b"fixture").unwrap();
        let failed = StoreHost::new(boot(blocked));
        failed.open_at_boot();
        flush_activity(&LoginEventSink::Private(failed), &store, &mut registry, AT).await;
        assert_eq!(load_registry(&path).unwrap().pending_events, records);

        let healthy = StoreHost::new(boot(path.join("store")));
        healthy.open_at_boot();
        flush_activity(
            &LoginEventSink::Private(healthy.clone()),
            &store,
            &mut registry,
            AT,
        )
        .await;
        assert!(load_registry(&path).unwrap().pending_events.is_empty());
        let engine = healthy.engine_for_test().unwrap();
        assert_eq!(aac_store::logins::record(&engine, &records).unwrap(), 0);
        drop(engine);
        healthy.close_engine().expect("Store closed");
        jobs.stop().await;
    }

    #[tokio::test]
    async fn login_expiry_warning_and_event_cross_the_exact_thirty_day_boundary() {
        use aac_store::logins::{Transition, WINDOW_MS};
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut registry = enrolled(&fake, &known).await;
        let mut body = put_body(TOKEN, &["ubuntu", "nas1"]);
        body.insert("expiresOn".into(), json!("2026-11-19"));
        let put = parse_put(&body, &accounts(), &known).unwrap();
        deliver(&fake, &mut registry, &known, put, AT)
            .await
            .unwrap();
        let end = aac_num::ecma::parse_instant("2026-11-19T00:00:00Z").unwrap();
        let boundary = end - WINDOW_MS;
        assert_eq!(activity::attention(&registry, boundary - 1).ending_soon, 0);
        assert!(activity::expiry_records(&registry, boundary - 1).is_empty());
        assert_eq!(activity::attention(&registry, boundary).ending_soon, 1);
        let records = activity::expiry_records(&registry, boundary);
        assert_eq!(records.len(), 2);
        assert!(
            records
                .iter()
                .all(|record| record.transition == Transition::Expiring)
        );
        assert_eq!(activity::attention(&registry, end).ending_soon, 0);
        assert!(activity::expiry_records(&registry, end).is_empty());
        registry.logins[0].expires_at = None;
        for holder in &mut registry.logins[0].holders {
            holder.expires_at = None;
        }
        assert_eq!(activity::attention(&registry, boundary).ending_soon, 0);
        assert!(activity::expiry_records(&registry, boundary).is_empty());
    }

    #[tokio::test]
    async fn an_ended_login_still_on_a_computer_keeps_a_warning_of_its_own() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut registry = enrolled(&fake, &known).await;
        let mut body = put_body(TOKEN, &["ubuntu"]);
        body.insert("expiresOn".into(), json!("2026-11-19"));
        let put = parse_put(&body, &accounts(), &known).unwrap();
        deliver(&fake, &mut registry, &known, put, AT)
            .await
            .unwrap();
        let end = aac_num::ecma::parse_instant("2026-11-19T00:00:00Z").unwrap();
        let before = activity::attention(&registry, end - DAY_MS);
        assert_eq!((before.ending_soon, before.ended), (1, 0));
        let after = activity::attention(&registry, end + DAY_MS);
        assert_eq!((after.ending_soon, after.ended), (0, 1));
        assert!(!after.is_empty());
        registry.logins[0].holders.clear();
        assert!(activity::attention(&registry, end + DAY_MS).is_empty());
    }

    fn pending_record(n: usize) -> aac_store::logins::Record {
        aac_store::logins::Record {
            transition: aac_store::logins::Transition::Delivered,
            observed_at_ms: 1_796_169_600_000 + n as u64,
            operation: Some(format!("{n:032x}")),
            fact: aac_store::logins::Fact {
                login_id: "01234567".into(),
                kind: aac_store::logins::Kind::ClaudeToken,
                account: aac_store::logins::account_key("claude:me"),
                computer: "ubuntu".into(),
                fingerprint: "sha256:0000000000000000".into(),
                expires_at: None,
            },
        }
    }

    #[test]
    fn a_full_activity_queue_never_refuses_remove_and_names_its_own_cause_for_the_rest() {
        let limit = aac_store::logins::BATCH_LIMIT;
        let mut full = registry();
        full.pending_events = (0..limit).map(pending_record).collect();
        for action in [Action::Put, Action::Copy, Action::Apply, Action::Unapply] {
            let mut refused = full.clone();
            assert_eq!(
                activity_room(&mut refused, action, 2),
                Err(Refuse::ActivityStore)
            );
            assert_eq!(refused.pending_events, full.pending_events);
        }
        let mut removal = full.clone();
        assert_eq!(activity_room(&mut removal, Action::Remove, 2), Ok(()));
        assert_eq!(removal.pending_events, full.pending_events[2..]);
        let mut room = registry();
        room.pending_events = (0..limit - 2).map(pending_record).collect();
        let kept = room.pending_events.clone();
        assert_eq!(activity_room(&mut room, Action::Put, 2), Ok(()));
        assert_eq!(room.pending_events, kept);
        let reply = Refuse::ActivityStore.reply();
        assert_eq!(reply.status().as_u16(), 503);
    }

    #[tokio::test]
    async fn a_contact_that_did_not_read_profiles_keeps_no_older_profile_reading() {
        let mut fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut registry = enrolled(&fake, &known).await;
        let entry = first(&fake, &mut registry, &known, &["ubuntu"]).await;
        let stale = || {
            Some(vec![StoredProfileUse::from_use(ProfileUse {
                name: "stale".into(),
                state: "not-applied".into(),
            })])
        };
        registry.logins[0].set_profiles("ubuntu", stale());
        fake.no_profiles.push("ubuntu".into());
        check(&fake, &mut registry, &known, AT + 1000).await;
        assert_eq!(registry.logins[0].holder("ubuntu").unwrap().profiles, None);
        registry.logins[0].set_profiles("ubuntu", stale());
        apply(
            &fake,
            &mut registry,
            &known,
            &body(json!({
                "loginId": entry.login_id,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["work"],
                "confirm": "apply"
            })),
            AT + 2000,
        )
        .await
        .unwrap();
        let profiles = registry.logins[0]
            .holder("ubuntu")
            .unwrap()
            .profiles
            .clone();
        assert!(
            profiles
                .iter()
                .flatten()
                .all(|profile| profile.name != "stale"),
            "{profiles:?}"
        );
    }

    #[tokio::test]
    async fn a_computer_with_only_the_older_backup_reads_as_backup_only_not_delivered() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let entry = first(&fake, &mut reg, &known, &["ubuntu"]).await;
        let id = entry.login_id.clone();
        let put = parse_put(
            &replace_body(&id, OTHER, &[("ubuntu", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        deliver(&fake, &mut reg, &known, put, AT + 1000)
            .await
            .unwrap();
        std::fs::remove_file(fake.file("ubuntu", &id)).unwrap();
        check(&fake, &mut reg, &known, AT + 2000).await;
        let entry = reg.entry(&id).unwrap().clone();
        let holder = entry.holder("ubuntu").unwrap();
        assert_eq!(entry.state(holder), "backup-only");
        assert_eq!(holder.fingerprint.as_deref(), Some(fp(TOKEN).as_str()));
        assert_eq!(activity::attention(&reg, AT + 2000).unapplied, 0);
        let receipt = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "targets": targets(&[("ubuntu", &fp(TOKEN))]),
                "confirm": "remove"
            })),
        )
        .await
        .unwrap();
        assert_eq!(states(&receipt), ["removed"]);
    }

    fn registry() -> Registry {
        Registry {
            version: 1,
            ..Default::default()
        }
    }

    async fn enrolled(fake: &Fake, known: &[Target]) -> Registry {
        let mut reg = registry();
        check(fake, &mut reg, known, AT).await;
        assert_eq!(reg.computers.len(), known.len());
        reg
    }

    async fn first(fake: &Fake, reg: &mut Registry, known: &[Target], on: &[&str]) -> Entry {
        let put = parse_put(&put_body(TOKEN, on), &accounts(), known).unwrap();
        let receipt = deliver(fake, reg, known, put, AT).await.unwrap();
        assert!(receipt.results.iter().all(|r| r.state == "delivered"));
        reg.logins[0].clone()
    }

    fn fp(secret: &str) -> String {
        credential::fingerprint(secret)
    }

    fn states(receipt: &DeliveryReceipt) -> Vec<&str> {
        receipt.results.iter().map(|r| r.state.as_str()).collect()
    }

    #[test]
    fn the_routes_are_exact() {
        let at = |m: &Method, tail: &str| route(m, &format!("{PATH}{tail}"));
        assert_eq!(at(&Method::GET, ""), Some(Action::View));
        assert_eq!(at(&Method::POST, ""), None);
        assert_eq!(at(&Method::POST, "/put"), Some(Action::Put));
        assert_eq!(at(&Method::GET, "/put"), None);
        assert_eq!(at(&Method::POST, "/copy"), Some(Action::Copy));
        assert_eq!(at(&Method::POST, "/remove"), Some(Action::Remove));
        assert_eq!(at(&Method::POST, "/check"), Some(Action::Check));
        assert_eq!(at(&Method::POST, "/trust"), Some(Action::Trust));
        assert_eq!(
            at(&Method::POST, "/never-deliver"),
            Some(Action::NeverDeliver)
        );
        assert_eq!(at(&Method::POST, "/apply"), Some(Action::Apply));
        assert_eq!(at(&Method::GET, "/apply"), None);
        assert_eq!(at(&Method::POST, "/unapply"), Some(Action::Unapply));
        assert_eq!(at(&Method::GET, "/unapply"), None);
        assert_eq!(at(&Method::POST, "/x"), None);
    }

    #[test]
    fn rotating_sign_ins_are_refused_by_type() {
        let known = known();
        for kind in credential::ROTATING_KINDS {
            let mut b = put_body(TOKEN, &["ubuntu"]);
            b.insert("kind".into(), json!(kind));
            assert_eq!(
                parse_put(&b, &accounts(), &known).err(),
                Some(Refuse::Rotating),
                "{kind}"
            );
        }
        for secret in [
            "sk-ant-ort01-TESTONLY-refresh-000",
            r#"{"refresh_token":"x"}"#,
        ] {
            let b = put_body(secret, &["ubuntu"]);
            assert_eq!(
                parse_put(&b, &accounts(), &known).err(),
                Some(Refuse::Rotating)
            );
        }
        let mut b = put_body("zai.TESTONLY.key0000", &["ubuntu"]);
        b.insert("kind".into(), json!("api-key"));
        b.insert("provider".into(), json!("codex"));
        b.insert("account".into(), json!("codex:1"));
        assert_eq!(
            parse_put(&b, &accounts(), &known).err(),
            Some(Refuse::NotStatic)
        );
        let mut b = put_body(TOKEN, &["ubuntu"]);
        b.insert("account".into(), json!("zai:1"));
        assert_eq!(
            parse_put(&b, &accounts(), &known).err(),
            Some(Refuse::Identity)
        );
        assert_eq!(
            parse_put(&put_body(TOKEN, &["elsewhere"]), &accounts(), &known).err(),
            Some(Refuse::UnknownComputer)
        );
        let mut b = put_body(TOKEN, &["ubuntu"]);
        b.insert("home".into(), json!("/tmp"));
        assert_eq!(
            parse_put(&b, &accounts(), &known).err(),
            Some(Refuse::InvalidBody)
        );
    }

    #[tokio::test]
    async fn deliver_copy_check_remove_never_echo_the_secret() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let entry = first(&fake, &mut reg, &known, &["ubuntu"]).await;
        let receipt = copy(
            &fake,
            &mut reg,
            &known,
            &body(json!({"loginId":entry.login_id,
                "from":{"computer":"ubuntu","fingerprint":fp(TOKEN)},
                "to":targets(&[("nas1","absent")]),"confirm":"copy"})),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&receipt), ["delivered"]);
        check(&fake, &mut reg, &known, AT).await;
        let v = view(&reg, &known, accounts(), AT);
        assert!(v.logins[0].holders.iter().all(|h| h.state == "ok"));
        let receipt2 = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({"loginId":entry.login_id,
                "targets":targets(&[("ubuntu",&fp(TOKEN)),("nas1",&fp(TOKEN))]),"confirm":"remove"})),
        )
        .await
        .unwrap();
        assert_eq!(states(&receipt2), ["removed", "removed"]);
        assert!(reg.logins.is_empty());
        for text in [
            serde_json::to_string(&receipt).unwrap(),
            serde_json::to_string(&receipt2).unwrap(),
            serde_json::to_string(&v).unwrap(),
            serde_json::to_string(&entry).unwrap(),
            serde_json::to_string(&reg).unwrap(),
        ] {
            assert!(!text.contains("TESTONLY"), "{text}");
            assert!(!text.contains("sk-ant"), "{text}");
        }
        for refuse in [
            Refuse::NeverDeliver,
            Refuse::Rotating,
            Refuse::Identity,
            Refuse::Confirm,
            Refuse::NotStatic,
        ] {
            let bytes = axum::body::to_bytes(refuse.reply().into_body(), 4096)
                .await
                .unwrap();
            assert!(!String::from_utf8_lossy(&bytes).contains("TESTONLY"));
        }
    }

    #[tokio::test]
    async fn another_computer_answering_is_refused_before_writing() {
        let mut fake = Fake::new(&["ubuntu", "nas1", "other"]);
        let known = known();
        let mut reg = registry();
        let put = parse_put(&put_body(TOKEN, &["nas1"]), &accounts(), &known).unwrap();
        let receipt = deliver(&fake, &mut reg, &known, put, AT).await.unwrap();
        assert_eq!(states(&receipt), ["unenrolled"]);
        assert!(reg.logins.is_empty());
        let mut reg = enrolled(&fake, &known).await;
        fake.routes.insert("nas1".into(), "other".into());
        let put = parse_put(&put_body(TOKEN, &["nas1"]), &accounts(), &known).unwrap();
        let receipt = deliver(&fake, &mut reg, &known, put, AT).await.unwrap();
        assert_eq!(states(&receipt), ["wrong-computer"]);
        assert!(!fake.home("other").join(".ccs/logins").exists());
        assert!(reg.logins.is_empty());
        let v = view(&reg, &known, accounts(), AT);
        let nas1 = v.computers.iter().find(|c| c.id == "nas1").unwrap();
        assert_eq!(nas1.state, "other");
        let entry_args = json!({"loginId":"0a1b2c3d","kind":"claude-token","provider":"claude",
            "account":"claude:me","secret":TOKEN,"expiresAt":null,"expect":"absent",
            "computer": reg.pin("nas1").unwrap().key, "home": fake.home("other").to_str().unwrap()});
        assert_eq!(
            aac_agent::login_verb("login-put", &entry_args)
                .unwrap_err()
                .cause,
            Cause::IdentityMismatch
        );
        let shown = nas1.seen_key.clone();
        assert_eq!(
            trust(
                &fake,
                &mut reg,
                &known,
                &body(json!({"computer":"nas1","key":"0".repeat(32),"confirm":"trust"})),
                AT
            )
            .await,
            Err(Refuse::Confirm)
        );
        trust(
            &fake,
            &mut reg,
            &known,
            &body(json!({"computer":"nas1","key":shown,"confirm":"trust"})),
            AT,
        )
        .await
        .unwrap();
        let put = parse_put(&put_body(TOKEN, &["nas1"]), &accounts(), &known).unwrap();
        let receipt = deliver(&fake, &mut reg, &known, put, AT).await.unwrap();
        assert_eq!(states(&receipt), ["delivered"]);
    }

    #[tokio::test]
    async fn a_partial_replace_can_be_finished_or_removed() {
        let mut fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let entry = first(&fake, &mut reg, &known, &["ubuntu", "nas1"]).await;
        let id = entry.login_id.clone();
        fake.down.push("nas1".into());
        let put = parse_put(
            &replace_body(&id, OTHER, &[("ubuntu", &fp(TOKEN)), ("nas1", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let partial = deliver(&fake, &mut reg, &known, put, AT + 1000)
            .await
            .unwrap();
        assert_eq!(states(&partial), ["delivered", "unreachable"]);
        fake.down.clear();
        let v = view(&reg, &known, accounts(), AT);
        let nas1 = v.logins[0]
            .holders
            .iter()
            .find(|h| h.computer == "nas1")
            .unwrap();
        assert_eq!(
            (nas1.state.as_str(), nas1.fingerprint.as_str()),
            ("differs", fp(TOKEN).as_str())
        );
        assert_eq!(
            copy(
                &fake,
                &mut reg,
                &known,
                &body(
                    json!({"loginId":id,"from":{"computer":"ubuntu","fingerprint":fp(OTHER)},
                    "to":targets(&[("nas1",&fp(OTHER))]),"confirm":"copy"})
                ),
                AT
            )
            .await
            .err(),
            Some(Refuse::Confirm)
        );
        let removed = remove(
            &fake,
            &mut reg,
            &known,
            &body(
                json!({"loginId":id,"targets":targets(&[("nas1",&fp(TOKEN))]),"confirm":"remove"}),
            ),
        )
        .await
        .unwrap();
        assert_eq!(states(&removed), ["removed"]);
        assert!(!fake.file("nas1", &id).exists());
        let copied = copy(
            &fake,
            &mut reg,
            &known,
            &body(
                json!({"loginId":id,"from":{"computer":"ubuntu","fingerprint":fp(OTHER)},
                "to":targets(&[("nas1","absent")]),"confirm":"copy"}),
            ),
            AT + 3000,
        )
        .await
        .unwrap();
        assert_eq!(states(&copied), ["delivered"]);
        let v = view(&reg, &known, accounts(), AT);
        assert!(v.logins[0].holders.iter().all(|h| h.state == "ok"));
        let put = parse_put(
            &replace_body(&id, THIRD, &[("ubuntu", &fp(OTHER))]),
            &accounts(),
            &known,
        )
        .unwrap();
        deliver(&fake, &mut reg, &known, put, AT).await.unwrap();
        let copied = copy(
            &fake,
            &mut reg,
            &known,
            &body(
                json!({"loginId":id,"from":{"computer":"ubuntu","fingerprint":fp(THIRD)},
                "to":targets(&[("nas1",&fp(OTHER))]),"confirm":"copy"}),
            ),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&copied), ["delivered"]);
    }

    #[tokio::test]
    async fn a_check_recovers_a_write_the_registry_never_saved() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let entry = first(&fake, &mut reg, &known, &["ubuntu"]).await;
        let mut lost = reg.clone();
        let put = parse_put(
            &replace_body(&entry.login_id, OTHER, &[("ubuntu", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        deliver(&fake, &mut lost, &known, put, AT + 1000)
            .await
            .unwrap();
        drop(lost);
        check(&fake, &mut reg, &known, AT + 2000).await;
        let holder = reg.logins[0].holder("ubuntu").unwrap().clone();
        assert_eq!(holder.fingerprint.as_deref(), Some(fp(OTHER).as_str()));
        assert_eq!(reg.logins[0].state(&holder), "ok");
        assert_eq!(
            reg.logins[0].fingerprint.as_deref(),
            Some(fp(OTHER).as_str())
        );
        let copied = copy(
            &fake,
            &mut reg,
            &known,
            &body(json!({"loginId":entry.login_id,"from":{"computer":"ubuntu","fingerprint":fp(OTHER)},
                "to":targets(&[("nas1","absent")]),"confirm":"copy"})),
            AT + 3000,
        )
        .await
        .unwrap();
        assert_eq!(states(&copied), ["delivered"]);
        assert_eq!(
            reg.logins[0].fingerprint.as_deref(),
            Some(fp(OTHER).as_str())
        );
    }

    #[tokio::test]
    async fn a_rebuild_lists_every_holder_and_chooses_nothing() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let entry = first(&fake, &mut reg, &known, &["ubuntu", "nas1"]).await;
        let put = parse_put(
            &replace_body(&entry.login_id, OTHER, &[("nas1", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        deliver(&fake, &mut reg, &known, put, AT + 1000)
            .await
            .unwrap();
        let mut lost = registry();
        check(&fake, &mut lost, &known, AT + 2000).await;
        assert_eq!(lost.logins.len(), 1);
        assert_eq!(lost.logins[0].fingerprint, None);
        let v = view(&lost, &known, accounts(), AT + 2000);
        let found: Vec<_> = v.logins[0]
            .holders
            .iter()
            .map(|h| (h.computer.as_str(), h.fingerprint.clone(), h.state.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                ("nas1", fp(OTHER), "differs"),
                ("ubuntu", fp(TOKEN), "differs")
            ]
        );
        assert_eq!(v.logins[0].fingerprint, "");
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let mut reg = enrolled(&fake, &known).await;
        let before = first(&fake, &mut reg, &known, &["ubuntu", "nas1"]).await;
        let mut lost = registry();
        check(&fake, &mut lost, &known, AT).await;
        assert_eq!(lost.logins[0].fingerprint, before.fingerprint);
        let bytes = serde_json::to_vec(&lost).unwrap();
        assert_eq!(Registry::parse(&bytes), Some(lost));
    }

    #[tokio::test]
    async fn a_pasted_token_does_not_get_an_invented_expiry() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let entry = first(&fake, &mut reg, &known, &["ubuntu"]).await;
        assert_eq!(entry.expires_at, None);
        let v = view(&reg, &known, accounts(), AT);
        assert_eq!(
            (v.logins[0].ends_text.as_str(), v.logins[0].health.as_str()),
            ("End not known", "unknown")
        );
        let on_disk = aac_agent::login_verb(
            "login-inventory",
            &json!({"home": fake.home("ubuntu").to_str().unwrap()}),
        )
        .unwrap();
        assert_eq!(on_disk["logins"][0]["expiresAt"], Value::Null);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_unreadable_file_is_not_forgotten() {
        use std::os::unix::fs::PermissionsExt;
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let entry = first(&fake, &mut reg, &known, &["ubuntu"]).await;
        let path = fake.file("ubuntu", &entry.login_id);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let receipt = remove(
            &fake,
            &mut reg,
            &known,
            &body(
                json!({"loginId":entry.login_id,"targets":targets(&[("ubuntu",&fp(TOKEN))]),
                "confirm":"remove"}),
            ),
        )
        .await
        .unwrap();
        assert_eq!(states(&receipt), ["unreadable"]);
        assert!(path.exists());
        assert_eq!(reg.logins.len(), 1);
        check(&fake, &mut reg, &known, AT).await;
        let v = view(&reg, &known, accounts(), AT);
        assert_eq!(v.logins[0].holders[0].state, "unreadable");
    }

    #[tokio::test]
    async fn a_failed_replace_keeps_the_old_value_and_its_end() {
        let mut fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let mut b = put_body(TOKEN, &["ubuntu"]);
        b.insert("expiresOn".into(), json!("2026-11-19"));
        let put = parse_put(&b, &accounts(), &known).unwrap();
        deliver(&fake, &mut reg, &known, put, AT).await.unwrap();
        let old = reg.logins[0].clone();
        fake.down.push("ubuntu".into());
        let mut b = replace_body(&old.login_id, OTHER, &[("ubuntu", &fp(TOKEN))]);
        b.insert("expiresOn".into(), json!("2028-11-19"));
        let put = parse_put(&b, &accounts(), &known).unwrap();
        let receipt = deliver(&fake, &mut reg, &known, put, AT + 1000)
            .await
            .unwrap();
        assert_eq!(states(&receipt), ["unreachable"]);
        assert_eq!(reg.logins[0], old);
    }

    #[tokio::test]
    async fn a_replace_needs_the_shown_values_and_the_same_identity() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let entry = first(&fake, &mut reg, &known, &["ubuntu", "nas1"]).await;
        let id = entry.login_id.clone();
        let put = parse_put(
            &replace_body(&id, OTHER, &[("ubuntu", "absent")]),
            &accounts(),
            &known,
        )
        .unwrap();
        assert_eq!(
            deliver(&fake, &mut reg, &known, put, AT).await.err(),
            Some(Refuse::Confirm)
        );
        let mut b = replace_body(&id, OTHER, &[("ubuntu", &fp(TOKEN))]);
        b.insert("confirm".into(), json!("deliver"));
        let put = parse_put(&b, &accounts(), &known).unwrap();
        assert_eq!(
            deliver(&fake, &mut reg, &known, put, AT).await.err(),
            Some(Refuse::Confirm)
        );
        let mut args = entry.args();
        args["secret"] = json!(THIRD);
        args["expiresAt"] = Value::Null;
        args["expect"] = json!(fp(TOKEN));
        args["computer"] = json!(reg.pin("ubuntu").unwrap().key);
        args["home"] = json!(fake.home("ubuntu").to_str().unwrap());
        aac_agent::login_verb("login-put", &args).unwrap();
        let put = parse_put(
            &replace_body(&id, OTHER, &[("ubuntu", &fp(TOKEN)), ("nas1", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let receipt = deliver(&fake, &mut reg, &known, put, AT).await.unwrap();
        assert_eq!(states(&receipt), ["changed", "delivered"]);
        let mut b2 = replace_body(&id, "zai.TESTONLY.key0000", &[("nas1", &fp(OTHER))]);
        b2.insert("kind".into(), json!("api-key"));
        b2.insert("provider".into(), json!("zai"));
        b2.insert("account".into(), json!("zai:1"));
        let put = parse_put(&b2, &accounts(), &known).unwrap();
        assert_eq!(
            deliver(&fake, &mut reg, &known, put, AT).await.err(),
            Some(Refuse::Identity)
        );
    }

    #[tokio::test]
    async fn every_write_route_refuses_without_session_origin_or_secure_address() {
        use crate::public_auth::{DashboardEvents, DashboardPrincipal, HubCache};
        use axum::body::{Body, to_bytes};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (native, jobs) = NativeOwners::start(
            root.clone(),
            Default::default(),
            HubCache::default(),
            DashboardEvents(tokio::sync::broadcast::channel(4).0),
            Default::default(),
            std::sync::Arc::new(crate::agent_transport::Agents::with_default(root, true)),
        )
        .unwrap();
        for (principal, same_origin, secure, origin_present, expected) in [
            (DashboardPrincipal::Anonymous, true, true, true, 401),
            (
                DashboardPrincipal::Device {
                    id: "test-device".into(),
                    platform: "mac".into(),
                },
                true,
                true,
                true,
                403,
            ),
            (
                DashboardPrincipal::Browser {
                    username: "fixture".into(),
                },
                false,
                true,
                false,
                403,
            ),
            (
                DashboardPrincipal::Browser {
                    username: "fixture".into(),
                },
                true,
                false,
                true,
                403,
            ),
            (
                DashboardPrincipal::Browser {
                    username: "fixture".into(),
                },
                true,
                true,
                false,
                403,
            ),
        ] {
            for action in [
                Action::Put,
                Action::Copy,
                Action::Remove,
                Action::Check,
                Action::Trust,
                Action::NeverDeliver,
                Action::Apply,
                Action::Unapply,
            ] {
                let bytes = json!({"secret":TOKEN}).to_string();
                let mut request = Request::builder()
                    .method(Method::POST)
                    .uri(PATH)
                    .header("content-type", "application/json")
                    .header("content-length", bytes.len())
                    .body(Body::from(bytes))
                    .unwrap();
                request.extensions_mut().insert(DashboardAccess {
                    auth_enabled: true,
                    principal: principal.clone(),
                    secure_transport: secure,
                    plain_transport: false,
                    trusted_peer: false,
                    same_origin,
                    origin_present,
                    local_access: true,
                    session_id: Some("fixture".into()),
                    credential_transport: "https",
                    direct_loopback: true,
                    lan_proxy: false,
                    client_address: None,
                });
                let answer = handle(&native, action, request).await;
                assert_eq!(answer.status().as_u16(), expected, "{action:?}");
                let bytes = to_bytes(answer.into_body(), 8192).await.unwrap();
                let body = String::from_utf8_lossy(&bytes);
                assert!(!body.contains("TESTONLY"));
                if same_origin && !origin_present {
                    assert!(body.contains("origin"), "{action:?}: {body}");
                }
            }
        }
        jobs.stop().await;
    }

    #[tokio::test]
    async fn the_private_front_door_refuses_every_login_verb() {
        use crate::agent_transport::{Agents, Call, internal_only};
        let dir = tempfile::tempdir().unwrap();
        let agents = std::sync::Arc::new(Agents::new(dir.path().canonicalize().unwrap()));
        let bytes = json!({"computer":{"platform":"ubuntu","sshHost":null},
            "args":{}, "deadlineMs":1000, "timeoutMs":2000, "maxBytes":4096,
            "callId":"review-test"})
        .to_string();
        for verb in [
            "login-inventory",
            "login-put",
            "login-remove",
            "login-copy",
            "login-apply",
            "login-unapply",
        ] {
            let call = Call::parse(bytes.as_bytes()).unwrap();
            assert!(internal_only(verb));
            assert!(call.bounded(verb));
            assert!(!call.valid(verb));
            let answer = agents.call(verb, bytes.as_bytes()).await;
            let body = axum::body::to_bytes(answer.into_body(), 8192)
                .await
                .unwrap();
            let frame: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(frame["type"], "fallback");
            assert_eq!(frame["reason"], "shape");
        }
    }

    #[test]
    fn ends_say_when_and_how_soon() {
        assert_eq!(
            ends(Kind::ApiKey, None, AT),
            ("No set end".into(), "ok".into())
        );
        assert_eq!(ends(Kind::ClaudeToken, None, AT).1, "unknown");
        let soon = storage::iso(AT + 10 * DAY_MS + 5).unwrap();
        assert_eq!(ends(Kind::ClaudeToken, Some(&soon), AT).1, "expiring");
        let past = storage::iso(AT - 1).unwrap();
        assert_eq!(ends(Kind::ClaudeToken, Some(&past), AT).1, "ended");
        let far = storage::iso(AT + 200 * DAY_MS).unwrap();
        assert_eq!(ends(Kind::ClaudeToken, Some(&far), AT).1, "ok");
    }

    fn file_exists(fake: &Fake, home: &str) -> bool {
        fake.home(home).join(".ccs/logins").exists()
    }

    #[tokio::test]
    async fn fix2_h1_a_key_pinned_to_one_target_is_never_pinned_to_another() {
        let mut fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        fake.routes.insert("nas1".into(), "ubuntu".into());
        let mut reg = registry();
        check(&fake, &mut reg, &known, AT).await;
        let keys: Vec<_> = reg.computers.iter().map(|p| p.key.clone()).collect();
        assert_eq!(keys.len(), 1, "one key pinned twice: {:?}", reg.computers);
        let put = parse_put(&put_body(TOKEN, &["nas1"]), &accounts(), &known).unwrap();
        let receipt = deliver(&fake, &mut reg, &known, put, AT).await.unwrap();
        assert_eq!(states(&receipt), ["wrong-computer"]);
        assert!(!file_exists(&fake, "ubuntu"));
        fake.routes.clear();
        let mut reg = enrolled(&fake, &known).await;
        fake.routes.insert("nas1".into(), "ubuntu".into());
        let put = parse_put(&put_body(TOKEN, &["nas1"]), &accounts(), &known).unwrap();
        let swapped = deliver(&fake, &mut reg, &known, put, AT).await.unwrap();
        assert_eq!(states(&swapped), ["wrong-computer"]);
        assert!(!file_exists(&fake, "ubuntu"));
        assert!(reg.pin("nas1").unwrap().seen.is_none());
        let v = view(&reg, &known, accounts(), AT);
        let nas1 = v.computers.iter().find(|c| c.id == "nas1").unwrap();
        assert_eq!((nas1.state.as_str(), nas1.seen_key.as_str()), ("taken", ""));
        let shown = reg.pin("ubuntu").unwrap().key.clone();
        assert_eq!(
            trust(
                &fake,
                &mut reg,
                &known,
                &body(json!({"computer":"nas1","key":shown,"confirm":"trust"})),
                AT
            )
            .await,
            Err(Refuse::Confirm)
        );
        let mut dup = reg.clone();
        let ubuntu_key = dup.pin("ubuntu").unwrap().key.clone();
        dup.computers
            .iter_mut()
            .for_each(|p| p.key = ubuntu_key.clone());
        assert_eq!(Registry::parse(&serde_json::to_vec(&dup).unwrap()), None);
    }

    #[tokio::test]
    async fn fix2_m1_a_wrong_os_answer_is_never_trusted() {
        let mut fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let pinned = reg.pin("nas1").unwrap().clone();
        fake.os.insert("nas1".into(), "macos".into());
        check(&fake, &mut reg, &known, AT).await;
        let v = view(&reg, &known, accounts(), AT);
        let nas1 = v.computers.iter().find(|c| c.id == "nas1").unwrap().clone();
        assert_ne!(nas1.state, "enrolled");
        assert_eq!(nas1.seen_key, "", "no Trust for another operating system");
        let key = reg.pin("nas1").unwrap().key.clone();
        assert_eq!(
            trust(
                &fake,
                &mut reg,
                &known,
                &body(json!({"computer":"nas1","key":key,"confirm":"trust"})),
                AT
            )
            .await,
            Err(Refuse::Confirm)
        );
        assert_eq!(reg.pin("nas1").unwrap().key, pinned.key);
        fake.os.clear();
        fake.routes.insert("nas1".into(), "ubuntu".into());
        let mut reg = enrolled(&Fake::new(&["ubuntu", "nas1"]), &known).await;
        check(&fake, &mut reg, &known, AT).await;
        fake.strip.push("nas1".into());
        fake.os.insert("nas1".into(), "macos".into());
        check(&fake, &mut reg, &known, AT).await;
        let v = view(&reg, &known, accounts(), AT);
        assert_ne!(
            v.computers.iter().find(|c| c.id == "nas1").unwrap().state,
            "enrolled"
        );
    }

    #[tokio::test]
    async fn fix2_m2_a_check_drops_a_value_no_computer_holds() {
        let mut fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let mut b = put_body(TOKEN, &["ubuntu", "nas1"]);
        b.insert("expiresOn".into(), json!("2026-11-19"));
        let put = parse_put(&b, &accounts(), &known).unwrap();
        deliver(&fake, &mut reg, &known, put, AT).await.unwrap();
        let id = reg.logins[0].login_id.clone();
        fake.down.push("nas1".into());
        let mut b = replace_body(&id, OTHER, &[("ubuntu", &fp(TOKEN)), ("nas1", &fp(TOKEN))]);
        b.insert("expiresOn".into(), json!("2028-11-19"));
        let put = parse_put(&b, &accounts(), &known).unwrap();
        deliver(&fake, &mut reg, &known, put, AT).await.unwrap();
        fake.down.clear();
        remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({"loginId":id,
            "targets":targets(&[("ubuntu",&fp(OTHER))]),"confirm":"remove"})),
        )
        .await
        .unwrap();
        check(&fake, &mut reg, &known, AT).await;
        let e = reg.logins[0].clone();
        assert_eq!(e.fingerprint.as_deref(), Some(fp(TOKEN).as_str()));
        assert_eq!(e.expires_at.as_deref(), Some("2026-11-19T00:00:00Z"));
        let v = view(&reg, &known, accounts(), AT);
        assert_eq!(v.logins[0].holders[0].state, "ok");
        assert_ne!(v.logins[0].health, "ok");
    }

    #[tokio::test]
    async fn fix2_m3_an_unchecked_holder_needs_a_check_first() {
        let mut fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let entry = first(&fake, &mut reg, &known, &["ubuntu", "nas1"]).await;
        fake.down.push("nas1".into());
        check(&fake, &mut reg, &known, AT).await;
        fake.down.clear();
        let put = parse_put(
            &replace_body(&entry.login_id, OTHER, &[("nas1", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        assert_eq!(
            deliver(&fake, &mut reg, &known, put, AT).await.err(),
            Some(Refuse::Confirm)
        );
    }

    #[tokio::test]
    async fn fix2_m4_a_wrong_computer_marks_every_login_there() {
        let mut fake = Fake::new(&["ubuntu", "nas1", "other"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let one = first(&fake, &mut reg, &known, &["ubuntu", "nas1"]).await;
        let mut b = put_body(OTHER, &["nas1"]);
        b.insert("kind".into(), json!("claude-token"));
        let put = parse_put(&b, &accounts(), &known).unwrap();
        deliver(&fake, &mut reg, &known, put, AT).await.unwrap();
        fake.routes.insert("nas1".into(), "other".into());
        let put = parse_put(
            &replace_body(&one.login_id, THIRD, &[("nas1", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        assert_eq!(
            states(&deliver(&fake, &mut reg, &known, put, AT).await.unwrap()),
            ["wrong-computer"]
        );
        let v = view(&reg, &known, accounts(), AT);
        for login in &v.logins {
            let nas1 = login.holders.iter().find(|h| h.computer == "nas1").unwrap();
            assert_eq!(nas1.state, "wrong-computer", "{}", login.login_id);
        }
    }

    #[tokio::test]
    async fn fix2_m5_a_stale_retry_keeps_the_end_and_the_backup() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let entry = first(&fake, &mut reg, &known, &["ubuntu"]).await;
        let mut lost = reg.clone();
        let mut b = replace_body(&entry.login_id, OTHER, &[("ubuntu", &fp(TOKEN))]);
        b.insert("expiresOn".into(), json!("2028-11-19"));
        let put = parse_put(&b, &accounts(), &known).unwrap();
        deliver(&fake, &mut lost, &known, put, AT).await.unwrap();
        drop(lost);
        let previous = fake.home("ubuntu").join(format!(
            ".ccs/logins/previous/claude-{}.json",
            entry.login_id
        ));
        let backup = std::fs::read(&previous).unwrap();
        let put = parse_put(
            &replace_body(&entry.login_id, OTHER, &[("ubuntu", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let receipt = deliver(&fake, &mut reg, &known, put, AT).await.unwrap();
        assert_eq!(states(&receipt), ["changed"]);
        assert_eq!(std::fs::read(&previous).unwrap(), backup);
        let disk = aac_agent::login_verb(
            "login-inventory",
            &json!({"home": fake.home("ubuntu").to_str().unwrap()}),
        )
        .unwrap();
        assert_eq!(disk["logins"][0]["expiresAt"], "2028-11-19T00:00:00Z");
    }

    #[test]
    fn fix2_l1_ends_read_right_under_a_day() {
        let at = |ms: i64| storage::iso(AT + ms).unwrap();
        assert_eq!(
            ends(Kind::ClaudeToken, Some(&at(13 * 3_600_000)), AT).0,
            "in 13 hours"
        );
        assert_eq!(
            ends(Kind::ClaudeToken, Some(&at(3_600_000)), AT).0,
            "in 1 hour"
        );
        assert_eq!(
            ends(Kind::ClaudeToken, Some(&at(DAY_MS + 5)), AT).0,
            "in 1 day"
        );
        assert_eq!(
            ends(Kind::ClaudeToken, Some(&at(3 * DAY_MS + 5)), AT).0,
            "in 3 days"
        );
    }

    fn replace_with_end(
        id: &str,
        secret: &str,
        list: &[(&str, &str)],
        end: &str,
    ) -> Map<String, Value> {
        let mut b = replace_body(id, secret, list);
        b.insert("expiresOn".into(), json!(end));
        b
    }

    #[tokio::test]
    async fn fix3_m3_a_check_takes_the_end_the_computers_hold() {
        let mut fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let mut b = put_body(TOKEN, &["ubuntu", "nas1"]);
        b.insert("expiresOn".into(), json!("2026-11-19"));
        let put = parse_put(&b, &accounts(), &known).unwrap();
        deliver(&fake, &mut reg, &known, put, AT).await.unwrap();
        let id = reg.logins[0].login_id.clone();
        fake.down.push("nas1".into());
        let put = parse_put(
            &replace_with_end(&id, TOKEN, &[("ubuntu", &fp(TOKEN))], "2028-11-19"),
            &accounts(),
            &known,
        )
        .unwrap();
        assert_eq!(
            states(&deliver(&fake, &mut reg, &known, put, AT).await.unwrap()),
            ["delivered"]
        );
        let holder_state = |reg: &Registry, computer: &str| {
            view(reg, &known, accounts(), AT).logins[0]
                .holders
                .iter()
                .find(|h| h.computer == computer)
                .map(|h| h.state.clone())
                .unwrap()
        };
        let nas1_row = |reg: &Registry| {
            let logins = view(reg, &known, accounts(), AT).logins;
            aac_views::logins::compose(&[], None, &[], &logins, &BTreeMap::new(), AT)
                .rows
                .into_iter()
                .find(|r| r.id.ends_with(":nas1"))
                .unwrap()
        };
        assert_eq!(holder_state(&reg, "ubuntu"), "ok");
        assert_eq!(holder_state(&reg, "nas1"), "other-end");
        let row = nas1_row(&reg);
        assert_eq!(row.ends_at, None);
        assert_eq!(row.ends_text, "Not known");
        assert_eq!(row.health_text, "Other end date here");
        fake.down.clear();
        check(&fake, &mut reg, &known, AT).await;
        assert_eq!(
            reg.logins[0].expires_at.as_deref(),
            Some("2028-11-19T00:00:00Z")
        );
        assert_eq!(holder_state(&reg, "ubuntu"), "ok");
        assert_eq!(holder_state(&reg, "nas1"), "other-end");
        let row = nas1_row(&reg);
        assert_eq!(row.ends_at, None);
        assert_eq!(row.ends_text, "Not known");
        remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({"loginId":id,
            "targets":targets(&[("ubuntu",&fp(TOKEN))]),"confirm":"remove"})),
        )
        .await
        .unwrap();
        check(&fake, &mut reg, &known, AT).await;
        assert_eq!(
            reg.logins[0].expires_at.as_deref(),
            Some("2026-11-19T00:00:00Z")
        );
        assert_ne!(view(&reg, &known, accounts(), AT).logins[0].health, "ok");
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let mut reg = enrolled(&fake, &known).await;
        let mut b = put_body(TOKEN, &["ubuntu"]);
        b.insert("expiresOn".into(), json!("2026-11-19"));
        let put = parse_put(&b, &accounts(), &known).unwrap();
        deliver(&fake, &mut reg, &known, put, AT).await.unwrap();
        let id = reg.logins[0].login_id.clone();
        let mut lost = reg.clone();
        let put = parse_put(
            &replace_with_end(&id, TOKEN, &[("ubuntu", &fp(TOKEN))], "2028-11-19"),
            &accounts(),
            &known,
        )
        .unwrap();
        deliver(&fake, &mut lost, &known, put, AT).await.unwrap();
        drop(lost);
        check(&fake, &mut reg, &known, AT).await;
        assert_eq!(
            reg.logins[0].expires_at.as_deref(),
            Some("2028-11-19T00:00:00Z")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn fix3_m4_a_copy_records_an_unreadable_source() {
        use std::os::unix::fs::PermissionsExt;
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let entry = first(&fake, &mut reg, &known, &["ubuntu"]).await;
        std::fs::set_permissions(
            fake.file("ubuntu", &entry.login_id),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        let receipt = copy(
            &fake,
            &mut reg,
            &known,
            &body(json!({"loginId":entry.login_id,
            "from":{"computer":"ubuntu","fingerprint":fp(TOKEN)},
            "to":targets(&[("nas1","absent")]),"confirm":"copy"})),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&receipt), ["unreadable"]);
        let v = view(&reg, &known, accounts(), AT);
        assert_eq!(v.logins[0].holders[0].state, "unreadable");
    }

    #[tokio::test]
    async fn fix3_l2_a_recovered_computer_clears_its_note() {
        let mut fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        fake.os.insert("nas1".into(), "macos".into());
        let put = parse_put(&put_body(TOKEN, &["nas1"]), &accounts(), &known).unwrap();
        assert_eq!(
            states(&deliver(&fake, &mut reg, &known, put, AT).await.unwrap()),
            ["wrong-computer"]
        );
        fake.os.clear();
        let put = parse_put(&put_body(TOKEN, &["nas1"]), &accounts(), &known).unwrap();
        assert_eq!(
            states(&deliver(&fake, &mut reg, &known, put, AT).await.unwrap()),
            ["delivered"]
        );
        let v = view(&reg, &known, accounts(), AT);
        assert_eq!(
            v.computers.iter().find(|c| c.id == "nas1").unwrap().state,
            "enrolled"
        );
    }

    #[tokio::test]
    async fn mistral_api_key_is_deliverable_through_central_logins() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let rows = super::accounts(&[json!({
            "id": "mistral:acct:11111111",
            "provider": "mistral",
            "label": "Mistral Vibe"
        })]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].provider, "mistral");
        let v = view(&reg, &known, rows.clone(), AT);
        let api_kind = v.kinds.iter().find(|k| k.kind == "api-key").unwrap();
        assert!(api_kind.providers.iter().any(|p| p == "mistral"));
        let req = body(json!({
            "kind": "api-key",
            "provider": "mistral",
            "account": "mistral:acct:11111111",
            "secret": "mistral-fixture-key-not-real-9876",
            "expiresOn": null,
            "targets": targets(&[("ubuntu", "absent"), ("nas1", "absent")]),
            "confirm": "deliver"
        }));
        let put = parse_put(&req, &rows, &known).unwrap();
        let receipt = deliver(&fake, &mut reg, &known, put, AT).await.unwrap();
        assert_eq!(states(&receipt), ["delivered", "delivered"]);
    }

    #[tokio::test]
    async fn nexus_api_key_is_deliverable_through_central_logins() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let rows = super::accounts(&[json!({
            "id": "nexus:acct:22222222",
            "provider": "nexus",
            "label": "Nexus"
        })]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].provider, "nexus");
        let v = view(&reg, &known, rows.clone(), AT);
        let api_kind = v.kinds.iter().find(|k| k.kind == "api-key").unwrap();
        assert!(api_kind.providers.iter().any(|p| p == "nexus"));
        let req = body(json!({
            "kind": "api-key",
            "provider": "nexus",
            "account": "nexus:acct:22222222",
            "secret": "nexus-fixture-key-not-real-4321",
            "expiresOn": null,
            "targets": targets(&[("ubuntu", "absent"), ("nas1", "absent")]),
            "confirm": "deliver"
        }));
        let put = parse_put(&req, &rows, &known).unwrap();
        let receipt = deliver(&fake, &mut reg, &known, put, AT).await.unwrap();
        assert_eq!(states(&receipt), ["delivered", "delivered"]);
    }

    #[cfg(unix)]
    #[test]
    fn the_delivered_claude_tokens_read_by_computer_and_fingerprint() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mac = credential::fingerprint(TOKEN);
        let nas1 = credential::fingerprint(OTHER);
        let key = credential::fingerprint(THIRD);
        let open = credential::fingerprint("sk-ant-oat01-TESTONLY-delivery-token-33333333333");
        let store = json!({
            "version": 1, "checkedAt": "2026-11-29T22:00:00Z", "computers": [], "notes": [],
            "logins": [
                {"loginId": "a1fec61c", "kind": "claude-token", "provider": "claude",
                 "account": "claude:work", "fingerprint": mac,
                 "expiresAt": "2027-11-29T00:00:00Z", "createdAt": "2026-11-27T18:00:00Z",
                 "holders": [
                    {"computer": "mac", "fingerprint": mac, "deliveredAt": "2026-11-27T18:00:00Z", "seen": "seen"},
                    {"computer": "nas1", "fingerprint": nas1, "deliveredAt": "2026-11-27T18:00:00Z", "seen": "seen",
                     "expiresAt": "2026-11-19T00:00:00Z", "endSeen": true},
                    {"computer": "ubuntu", "fingerprint": open, "deliveredAt": "2026-11-27T18:00:00Z", "seen": "seen",
                     "expiresAt": null, "endSeen": true}
                 ]},
                {"loginId": "be024b4f", "kind": "api-key", "provider": "zai", "account": "key-1",
                 "fingerprint": key, "expiresAt": null, "createdAt": "2026-11-27T18:00:00Z",
                 "holders": [
                    {"computer": "mac", "fingerprint": key, "deliveredAt": "2026-11-27T18:00:00Z", "seen": "seen"}
                 ]}
            ]
        });
        let file = root.join("logins-registry.json");
        std::fs::write(&file, serde_json::to_vec(&store).unwrap()).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        let tokens = static_logins(root).unwrap();
        assert_eq!(
            tokens.len(),
            3,
            "the Claude token on every computer, no API key"
        );
        let mac_token = tokens.get(&("mac".to_owned(), mac.clone())).unwrap();
        assert_eq!(mac_token.token.account, "claude:work");
        assert!(!mac_token.end_read);
        assert_eq!(mac_token.token.ends_at, None);
        let nas1_token = tokens.get(&("nas1".to_owned(), nas1.clone())).unwrap();
        assert!(nas1_token.end_read);
        assert_eq!(
            nas1_token.token.ends_at.as_deref(),
            Some("2026-11-19T00:00:00Z")
        );
        let open_token = tokens.get(&("ubuntu".to_owned(), open)).unwrap();
        assert!(open_token.end_read);
        assert_eq!(open_token.token.ends_at, None);
        assert!(
            !tokens.contains_key(&("mac".to_owned(), key)),
            "an API key is no Claude token"
        );
        assert!(
            static_logins(tempfile::tempdir().unwrap().path())
                .unwrap()
                .is_empty()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn f1_remove_erases_previous_backup_and_surfaces_leftovers() {
        use std::os::unix::fs::PermissionsExt;
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let entry = first(&fake, &mut reg, &known, &["ubuntu"]).await;
        let id = entry.login_id.clone();

        let put = parse_put(
            &replace_body(&id, OTHER, &[("ubuntu", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        deliver(&fake, &mut reg, &known, put, AT + 1000)
            .await
            .unwrap();
        let live = fake.file("ubuntu", &id);
        let previous = fake
            .home("ubuntu")
            .join(format!(".ccs/logins/previous/claude-{id}.json"));
        assert!(live.exists());
        assert!(previous.exists());

        let receipt = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "targets": targets(&[("ubuntu", &fp(OTHER))]),
                "confirm": "remove"
            })),
        )
        .await
        .unwrap();
        assert_eq!(states(&receipt), ["removed"]);
        assert!(reg.logins.is_empty());
        assert!(!live.exists());
        assert!(!previous.exists());

        let entry2 = first(&fake, &mut reg, &known, &["ubuntu"]).await;
        let id2 = entry2.login_id.clone();
        let put2 = parse_put(
            &replace_body(&id2, OTHER, &[("ubuntu", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        deliver(&fake, &mut reg, &known, put2, AT + 2000)
            .await
            .unwrap();
        let live2 = fake.file("ubuntu", &id2);
        let previous2 = fake
            .home("ubuntu")
            .join(format!(".ccs/logins/previous/claude-{id2}.json"));
        std::fs::remove_file(&live2).unwrap();
        check(&fake, &mut reg, &known, AT + 3000).await;
        assert_eq!(reg.logins.len(), 1);
        assert_eq!(
            reg.logins[0]
                .holder("ubuntu")
                .unwrap()
                .fingerprint
                .as_deref(),
            Some(fp(TOKEN).as_str())
        );
        let rm_orphan = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id2,
                "targets": targets(&[("ubuntu", &fp(TOKEN))]),
                "confirm": "remove"
            })),
        )
        .await
        .unwrap();
        assert_eq!(states(&rm_orphan), ["removed"]);
        assert!(reg.logins.is_empty());
        assert!(!previous2.exists());

        let entry3 = first(&fake, &mut reg, &known, &["ubuntu"]).await;
        let id3 = entry3.login_id.clone();
        let put3 = parse_put(
            &replace_body(&id3, OTHER, &[("ubuntu", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        deliver(&fake, &mut reg, &known, put3, AT + 4000)
            .await
            .unwrap();
        let previous3 = fake
            .home("ubuntu")
            .join(format!(".ccs/logins/previous/claude-{id3}.json"));
        std::fs::set_permissions(&previous3, std::fs::Permissions::from_mode(0o644)).unwrap();
        let rm_unsafe = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id3,
                "targets": targets(&[("ubuntu", &fp(OTHER))]),
                "confirm": "remove"
            })),
        )
        .await
        .unwrap();
        assert_eq!(states(&rm_unsafe), ["unreadable"]);
        assert_eq!(reg.logins.len(), 1);
        assert!(fake.file("ubuntu", &id3).exists());
        assert!(previous3.exists());
    }

    struct ProtectedDigestGuard {
        _lock: tokio::sync::MutexGuard<'static, ()>,
    }

    impl Drop for ProtectedDigestGuard {
        fn drop(&mut self) {
            *PROTECTED_ACCOUNT_SHA256_TEST
                .write()
                .unwrap_or_else(|p| p.into_inner()) = None;
        }
    }

    async fn protected_digest_lock() -> tokio::sync::MutexGuard<'static, ()> {
        static SERIAL: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
        SERIAL
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await
    }

    async fn with_synthetic_protected_local(local: &str) -> ProtectedDigestGuard {
        let lock = protected_digest_lock().await;
        let digest = aac_core::sha256_hex(local.trim().to_ascii_lowercase().as_bytes());
        *PROTECTED_ACCOUNT_SHA256_TEST
            .write()
            .unwrap_or_else(|p| p.into_inner()) = Some(digest);
        ProtectedDigestGuard { _lock: lock }
    }

    async fn with_default_protected_digest() -> ProtectedDigestGuard {
        let lock = protected_digest_lock().await;
        *PROTECTED_ACCOUNT_SHA256_TEST
            .write()
            .unwrap_or_else(|p| p.into_inner()) = None;
        ProtectedDigestGuard { _lock: lock }
    }

    #[tokio::test]
    async fn h1_protected_account_matches_local_part_by_sha256_only() {
        let _guard = with_default_protected_digest().await;
        assert_eq!(PROTECTED_ACCOUNT_LOCAL_SHA256.len(), 64);
        assert!(
            PROTECTED_ACCOUNT_LOCAL_SHA256
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        );
        assert_eq!(
            PROTECTED_ACCOUNT_LOCAL_SHA256,
            "0fbcceaae1977bab1d7be30549247fecd78a75b3574d015eb097bcce71fd9f08"
        );
        assert!(!is_protected_account("claude:me"));
        assert!(!is_protected_account("claude:fenced-owner"));
        assert!(!is_protected_account("claude:playtr"));
        assert!(!is_protected_account(""));
        assert!(!is_protected_account("claude:"));

        let synthetic = aac_core::sha256_hex(b"fenced-owner");
        for matched in [
            "fenced-owner",
            "claude:fenced-owner",
            "fenced-owner@example.test",
            "claude:org:fenced-owner@example.test",
            "  CLAUDE:Fenced-Owner@Example.TEST  ",
        ] {
            assert!(
                matches_account_local_sha256(matched, &synthetic),
                "{matched}"
            );
        }
        for unmatched in [
            "claude:other@fenced-owner.test",
            "claude:fenced-owner2",
            "claude:my-fenced-owner",
            "claude:me",
            "",
        ] {
            assert!(
                !matches_account_local_sha256(unmatched, &synthetic),
                "{unmatched}"
            );
        }
    }

    #[tokio::test]
    async fn f3_cl5_account_is_marked_never_deliver_and_crafted_requests_are_refused() {
        let _guard = with_synthetic_protected_local("fenced-owner").await;
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let rows = super::accounts(&[
            json!({"id": "claude:me", "provider": "claude", "email": "me@example.test"}),
            json!({"id": "claude:fenced-owner", "provider": "claude", "email": "owner-excluded@example.test"}),
            json!({"id": "claude:acct-9", "provider": "claude", "email": "fenced-owner@example.test"}),
        ]);
        let v = view(&reg, &known, rows.clone(), AT);
        let me = v.accounts.iter().find(|a| a.id == "claude:me").unwrap();
        assert!(!me.never_deliver && !me.never_deliver_fixed);
        let by_id = v
            .accounts
            .iter()
            .find(|a| a.id == "claude:fenced-owner")
            .unwrap();
        assert!(by_id.never_deliver && by_id.never_deliver_fixed);
        let by_label = v.accounts.iter().find(|a| a.id == "claude:acct-9").unwrap();
        assert!(by_label.never_deliver && by_label.never_deliver_fixed);

        for target_account in ["claude:fenced-owner", "claude:acct-9"] {
            let mut crafted = put_body(TOKEN, &["ubuntu"]);
            crafted.insert("account".into(), json!(target_account));
            assert_eq!(
                parse_put(&crafted, &rows, &known).err(),
                Some(Refuse::NeverDeliver),
                "{target_account}"
            );
        }
        let mut crafted_no_cache = put_body(TOKEN, &["ubuntu"]);
        crafted_no_cache.insert("account".into(), json!("claude:fenced-owner"));
        assert_eq!(
            parse_put(&crafted_no_cache, &[], &known).err(),
            Some(Refuse::NeverDeliver)
        );

        let reply = Refuse::NeverDeliver.reply();
        assert_eq!(reply.status().as_u16(), 403);
        let reply_bytes = axum::body::to_bytes(reply.into_body(), 4096).await.unwrap();
        let reply_text = String::from_utf8_lossy(&reply_bytes);
        assert!(reply_text.contains("account_never_deliver"), "{reply_text}");
        assert!(reply_text.contains("never deliver"), "{reply_text}");
        assert!(!reply_text.contains("TESTONLY"));

        let direct_put = Put {
            login_id: None,
            kind: Kind::ClaudeToken,
            provider: "claude".into(),
            account: "claude:fenced-owner".into(),
            secret: TOKEN.into(),
            expires_at: None,
            targets: vec![("ubuntu".into(), "absent".into())],
            confirm: "deliver".into(),
        };
        assert_eq!(
            deliver(&fake, &mut reg, &known, direct_put, AT).await.err(),
            Some(Refuse::NeverDeliver)
        );
        assert!(!file_exists(&fake, "ubuntu"));

        for (login_id, account) in [
            ("0a1b2c3d", "claude:acct-9"),
            ("0b1c2d3e", "claude:fenced-owner"),
        ] {
            reg.logins.push(Entry {
                login_id: login_id.into(),
                kind: Kind::ClaudeToken,
                provider: "claude".into(),
                account: account.into(),
                fingerprint: Some(fp(TOKEN)),
                expires_at: None,
                created_at: "2026-11-27T05:00:00Z".into(),
                holders: vec![Holder {
                    computer: "ubuntu".into(),
                    fingerprint: Some(fp(TOKEN)),
                    delivered_at: "2026-11-27T05:00:00Z".into(),
                    seen: "seen".into(),
                    profiles: None,
                    applied_fingerprints: BTreeMap::new(),
                    expires_at: None,
                    end_seen: true,
                    applied_tools: BTreeMap::new(),
                    newer: NewerFields::new(),
                }],
                newer: NewerFields::new(),
            });
            assert_eq!(
                copy_with_accounts(
                    &fake,
                    &mut reg,
                    &known,
                    &rows,
                    &body(json!({
                        "loginId": login_id,
                        "from": {"computer": "ubuntu", "fingerprint": fp(TOKEN)},
                        "to": targets(&[("nas1", "absent")]),
                        "confirm": "copy"
                    })),
                    AT,
                )
                .await
                .err(),
                Some(Refuse::NeverDeliver),
                "{account}"
            );
            assert!(!file_exists(&fake, "nas1"), "{account}");
        }

        assert_eq!(
            set_never_deliver(
                &mut reg,
                &rows,
                &body(json!({
                    "account": "claude:fenced-owner",
                    "neverDeliver": false,
                    "confirm": "never-deliver"
                })),
            ),
            Err(Refuse::NeverDeliver)
        );
        assert_eq!(
            set_never_deliver(
                &mut reg,
                &rows,
                &body(json!({
                    "account": "claude:acct-9",
                    "neverDeliver": false,
                    "confirm": "never-deliver"
                })),
            ),
            Err(Refuse::NeverDeliver)
        );

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (native, jobs) = NativeOwners::start(
            root.clone(),
            Default::default(),
            crate::public_auth::HubCache::default(),
            crate::public_auth::DashboardEvents(tokio::sync::broadcast::channel(4).0),
            Default::default(),
            std::sync::Arc::new(crate::agent_transport::Agents::with_default(root, true)),
        )
        .unwrap();
        let raw_put = json!({
            "kind": "claude-token",
            "provider": "claude",
            "account": "claude:fenced-owner",
            "secret": TOKEN,
            "expiresOn": null,
            "targets": [{"computer": "ubuntu", "expect": "absent"}],
            "confirm": "deliver"
        })
        .to_string();
        let mut req = Request::builder()
            .method(Method::POST)
            .uri(format!("{PATH}/put"))
            .header("content-type", "application/json")
            .header("content-length", raw_put.len())
            .body(axum::body::Body::from(raw_put))
            .unwrap();
        req.extensions_mut().insert(DashboardAccess {
            auth_enabled: true,
            principal: crate::public_auth::DashboardPrincipal::Browser {
                username: "fixture".into(),
            },
            secure_transport: true,
            plain_transport: false,
            trusted_peer: false,
            same_origin: true,
            origin_present: true,
            local_access: true,
            session_id: Some("fixture".into()),
            credential_transport: "https",
            direct_loopback: true,
            lan_proxy: false,
            client_address: None,
        });
        let http_answer = handle(&native, Action::Put, req).await;
        assert_eq!(http_answer.status().as_u16(), 403);
        let http_bytes = axum::body::to_bytes(http_answer.into_body(), 4096)
            .await
            .unwrap();
        let http_text = String::from_utf8_lossy(&http_bytes);
        assert!(http_text.contains("account_never_deliver"), "{http_text}");
        assert!(!http_text.contains("TESTONLY"), "{http_text}");
        jobs.stop().await;
    }

    #[tokio::test]
    async fn f3_per_account_never_deliver_mark_refuses_put_and_copy_and_allows_remove() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let rows = accounts();
        let mut reg = enrolled(&fake, &known).await;
        let entry = first(&fake, &mut reg, &known, &["ubuntu"]).await;
        let id = entry.login_id.clone();

        set_never_deliver(
            &mut reg,
            &rows,
            &body(json!({
                "account": "claude:me",
                "neverDeliver": true,
                "confirm": "never-deliver"
            })),
        )
        .unwrap();
        let bytes = serde_json::to_vec(&reg).unwrap();
        assert_eq!(Registry::parse(&bytes), Some(reg.clone()));
        let v = view(&reg, &known, rows.clone(), AT);
        let marked_me = v.accounts.iter().find(|a| a.id == "claude:me").unwrap();
        assert!(marked_me.never_deliver && !marked_me.never_deliver_fixed);

        let put_new = parse_put(&put_body(OTHER, &["nas1"]), &rows, &known).unwrap();
        assert_eq!(
            deliver(&fake, &mut reg, &known, put_new, AT).await.err(),
            Some(Refuse::NeverDeliver)
        );
        let put_replace = parse_put(
            &replace_body(&id, OTHER, &[("ubuntu", &fp(TOKEN))]),
            &rows,
            &known,
        )
        .unwrap();
        assert_eq!(
            deliver(&fake, &mut reg, &known, put_replace, AT)
                .await
                .err(),
            Some(Refuse::NeverDeliver)
        );
        assert_eq!(
            copy(
                &fake,
                &mut reg,
                &known,
                &body(json!({
                    "loginId": id,
                    "from": {"computer": "ubuntu", "fingerprint": fp(TOKEN)},
                    "to": targets(&[("nas1", "absent")]),
                    "confirm": "copy"
                })),
                AT,
            )
            .await
            .err(),
            Some(Refuse::NeverDeliver)
        );
        assert!(!file_exists(&fake, "nas1"));

        let removed = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "targets": targets(&[("ubuntu", &fp(TOKEN))]),
                "confirm": "remove"
            })),
        )
        .await
        .unwrap();
        assert_eq!(states(&removed), ["removed"]);
        assert!(reg.logins.is_empty());

        set_never_deliver(
            &mut reg,
            &rows,
            &body(json!({
                "account": "claude:me",
                "neverDeliver": false,
                "confirm": "never-deliver"
            })),
        )
        .unwrap();
        let v_after = view(&reg, &known, rows.clone(), AT);
        assert!(
            !v_after
                .accounts
                .iter()
                .find(|a| a.id == "claude:me")
                .unwrap()
                .never_deliver
        );
        let delivered = deliver(
            &fake,
            &mut reg,
            &known,
            parse_put(&put_body(TOKEN, &["ubuntu"]), &rows, &known).unwrap(),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&delivered), ["delivered"]);
    }

    #[tokio::test]
    async fn f5_insecure_transport_refuses_before_reading_the_body() {
        use crate::public_auth::{DashboardEvents, DashboardPrincipal, HubCache};
        use axum::body::{Body, Bytes, to_bytes};
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };
        use std::task::Poll;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (native, jobs) = NativeOwners::start(
            root.clone(),
            Default::default(),
            HubCache::default(),
            DashboardEvents(tokio::sync::broadcast::channel(4).0),
            Default::default(),
            Arc::new(crate::agent_transport::Agents::with_default(root, true)),
        )
        .unwrap();

        let access = DashboardAccess {
            auth_enabled: true,
            principal: DashboardPrincipal::Browser {
                username: "fixture".into(),
            },
            secure_transport: false,
            plain_transport: true,
            trusted_peer: false,
            same_origin: true,
            origin_present: true,
            local_access: false,
            session_id: Some("fixture".into()),
            credential_transport: "http",
            direct_loopback: false,
            lan_proxy: false,
            client_address: None,
        };

        for action in [
            Action::Put,
            Action::Copy,
            Action::Remove,
            Action::Check,
            Action::Trust,
            Action::NeverDeliver,
            Action::Apply,
            Action::Unapply,
        ] {
            let polled = Arc::new(AtomicBool::new(false));
            let flag = polled.clone();
            let stream = futures_util::stream::poll_fn(move |_| {
                flag.store(true, Ordering::SeqCst);
                Poll::Ready(None::<Result<Bytes, std::io::Error>>)
            });
            let mut request = Request::builder()
                .method(Method::POST)
                .uri(PATH)
                .header("content-type", "application/json")
                .header("content-length", "64")
                .body(Body::from_stream(stream))
                .unwrap();
            request.extensions_mut().insert(access.clone());
            let answer = handle(&native, action, request).await;
            assert_eq!(answer.status().as_u16(), 403, "{action:?}");
            assert!(
                !polled.load(Ordering::SeqCst),
                "{action:?}: body was read before refusing insecure transport"
            );
            let bytes = to_bytes(answer.into_body(), 4096).await.unwrap();
            let text = String::from_utf8_lossy(&bytes);
            assert!(
                text.contains("secure_transport_required"),
                "{action:?}: {text}"
            );
        }

        let mut malformed = Request::builder()
            .method(Method::POST)
            .uri(PATH)
            .header("content-type", "application/json")
            .header("content-length", "9")
            .body(Body::from("{not-json"))
            .unwrap();
        malformed.extensions_mut().insert(access);
        let answer = handle(&native, Action::Put, malformed).await;
        assert_eq!(answer.status().as_u16(), 403);
        let bytes = to_bytes(answer.into_body(), 4096).await.unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("secure_transport_required"));

        jobs.stop().await;
    }

    #[cfg(unix)]
    fn step3_projection(
        root: &std::path::Path,
        registry: &Value,
        at: i64,
    ) -> (Value, aac_api::logins::LoginsView) {
        use std::os::unix::fs::PermissionsExt;
        let save = |name: &str, data: &Value| {
            let file = root.join(name);
            std::fs::write(&file, serde_json::to_vec(data).unwrap()).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        };
        save("logins-registry.json", registry);
        save(
            "logins-step3.json",
            &json!({"version": 1, "since": "2026-11-27T18:00:00Z", "claudeRenewalHost": "ubuntu"}),
        );
        let scan = json!({
            "machine": "nas1", "provider": "claude", "name": "default", "state": "unavailable",
            "staticToken": fp(TOKEN), "error": "credentials file missing or unreadable",
        });
        let stat = crate::signins::Static::read(root);
        let signin = crate::signins::project_static(vec![scan], &stat, at)
            .into_iter()
            .next()
            .unwrap();
        let view = aac_views::logins::compose(
            &[],
            None,
            std::slice::from_ref(&signin),
            &delivered_logins(root, &[], at),
            &BTreeMap::new(),
            at,
        );
        (signin, view)
    }

    #[cfg(unix)]
    fn without_holder_ends(reg: &Registry) -> Value {
        let mut legacy = serde_json::to_value(reg).unwrap();
        for holder in legacy["logins"][0]["holders"].as_array_mut().unwrap() {
            let holder = holder.as_object_mut().unwrap();
            holder.remove("endSeen");
            holder.remove("expiresAt");
        }
        legacy
    }

    #[cfg(unix)]
    fn row_by_id(view: &aac_api::logins::LoginsView, id: &str) -> aac_api::logins::LoginRow {
        view.rows.iter().find(|r| r.id == id).cloned().unwrap()
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn fix4_a_legacy_holder_end_reads_not_checked_until_check_computers() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let mut first = put_body(TOKEN, &["ubuntu", "nas1"]);
        first.insert("expiresOn".into(), json!("2026-11-19"));
        let put = parse_put(&first, &accounts(), &known).unwrap();
        deliver(&fake, &mut reg, &known, put, AT).await.unwrap();
        let id = reg.logins[0].login_id.clone();
        let put = parse_put(
            &replace_with_end(&id, TOKEN, &[("ubuntu", &fp(TOKEN))], "2028-11-19"),
            &accounts(),
            &known,
        )
        .unwrap();
        deliver(&fake, &mut reg, &known, put, AT).await.unwrap();
        let root = tempfile::tempdir().unwrap();
        let at = aac_num::ecma::parse_instant("2027-11-19T00:00:00Z").unwrap();
        let holder = format!("static:{id}:nas1");

        let (signin, view) = step3_projection(root.path(), &without_holder_ends(&reg), at);
        assert_eq!(signin["state"], "unavailable");
        assert_eq!(signin["loggedOutAt"], Value::Null);
        assert_eq!(signin["account"], "me");
        assert_eq!(signin["renewedBy"], "none");
        let profile = row_by_id(&view, "claude:nas1:default");
        assert_eq!(profile.health, "unknown");
        assert_eq!(profile.health_text, "Not checked");
        assert_eq!(profile.ends_text, "Not known");
        assert_eq!(profile.ends_at, None);
        let nas1 = row_by_id(&view, &holder);
        assert_eq!(nas1.health_text, "Not checked");
        assert_eq!(nas1.ends_text, "Not known");
        assert_eq!(nas1.ends_at, None);

        let mut checked = load_registry(root.path()).unwrap();
        check(&fake, &mut checked, &known, at).await;
        let (signin, view) =
            step3_projection(root.path(), &serde_json::to_value(&checked).unwrap(), at);
        assert_eq!(signin["state"], "logged_out");
        assert_eq!(signin["loggedOutAt"], "2026-11-19T00:00:00Z");
        let profile = row_by_id(&view, "claude:nas1:default");
        assert_eq!(profile.health, "ended");
        assert_eq!(profile.health_text, "Static token ended");
        assert_eq!(profile.ends_at.as_deref(), Some("2026-11-19T00:00:00.000Z"));
        assert_eq!(row_by_id(&view, &holder).health_text, "Other end date here");
        assert_eq!(view.counts.needs_you, 2);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn fix4_an_observed_copy_with_no_set_end_is_not_an_unread_end() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let put = parse_put(&put_body(TOKEN, &["nas1"]), &accounts(), &known).unwrap();
        deliver(&fake, &mut reg, &known, put, AT).await.unwrap();
        let root = tempfile::tempdir().unwrap();

        let (signin, view) =
            step3_projection(root.path(), &serde_json::to_value(&reg).unwrap(), AT);
        assert_eq!(signin["state"], "ok");
        assert_eq!(signin["loggedOutAt"], Value::Null);
        let profile = row_by_id(&view, "claude:nas1:default");
        assert_eq!(profile.health, "ok");
        assert_eq!(profile.health_text, "Static token");
        assert_eq!(profile.ends_text, "No set end");

        let (signin, view) = step3_projection(root.path(), &without_holder_ends(&reg), AT);
        assert_eq!(signin["state"], "unavailable");
        assert_eq!(signin["loggedOutAt"], Value::Null);
        let profile = row_by_id(&view, "claude:nas1:default");
        assert_eq!(profile.health, "unknown");
        assert_eq!(profile.health_text, "Not checked");
        assert_eq!(profile.ends_text, "Not known");
    }

    #[test]
    fn holder_end_ok_needs_the_end_the_holder_was_seen_with() {
        let doc = |holder: Value| {
            serde_json::to_vec(
                &json!({"version": 1, "checkedAt": null, "computers": [], "notes": [],
                "logins": [{"loginId": "a1fec61c", "kind": "claude-token", "provider": "claude",
                    "account": "claude:me", "fingerprint": fp(TOKEN),
                    "expiresAt": "2027-11-29T00:00:00Z", "createdAt": "2026-11-27T18:00:00Z",
                    "holders": [holder]}]}),
            )
            .unwrap()
        };
        let state = |holder: Value| {
            let reg = Registry::parse(&doc(holder)).unwrap();
            reg.logins[0].state(&reg.logins[0].holders[0])
        };
        let base = json!({"computer": "mac", "fingerprint": fp(TOKEN),
            "deliveredAt": "2026-11-27T18:00:00Z", "seen": "seen"});
        assert_eq!(state(base.clone()), "unchecked");
        let mut seen = base;
        seen["endSeen"] = json!(true);
        seen["expiresAt"] = json!("2027-11-29T00:00:00Z");
        assert_eq!(state(seen.clone()), "ok");
        seen["expiresAt"] = json!("2026-11-19T00:00:00Z");
        assert_eq!(state(seen.clone()), "other-end");
        seen["expiresAt"] = Value::Null;
        assert_eq!(state(seen.clone()), "other-end");
        seen["expiresAt"] = json!("not a date");
        assert!(Registry::parse(&doc(seen)).is_none());
    }

    #[tokio::test]
    async fn m2_a_plain_hop_from_a_listed_non_private_range_is_refused_before_the_body() {
        use crate::public_auth::{DashboardEvents, DashboardPrincipal, HubCache, policy};
        use axum::body::{Body, Bytes, to_bytes};
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };
        use std::task::Poll;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (native, jobs) = NativeOwners::start(
            root.clone(),
            Default::default(),
            HubCache::default(),
            DashboardEvents(tokio::sync::broadcast::channel(4).0),
            Default::default(),
            Arc::new(crate::agent_transport::Agents::with_default(root, true)),
        )
        .unwrap();
        let network = policy::Network::from_config(
            &json!({
                "trust_local_network": true,
                "trusted_networks": ["100.64.0.0/10", "203.0.113.0/24", "192.168.0.0/16"]
            }),
            &Value::Null,
        );
        let mut headers = axum::http::HeaderMap::new();
        headers.insert("host", "aac.test".parse().unwrap());
        let access_for = |peer: &str| {
            let connection = network.connection(&headers, peer.parse().unwrap(), false);
            assert!(connection.secure, "{peer} is listed, so it reads as secure");
            DashboardAccess {
                auth_enabled: true,
                principal: DashboardPrincipal::Browser {
                    username: "fixture".into(),
                },
                secure_transport: connection.secure,
                plain_transport: matches!(connection.transport, policy::Transport::Plain),
                trusted_peer: connection.destructive_trust(),
                same_origin: true,
                origin_present: true,
                local_access: false,
                session_id: Some("fixture".into()),
                credential_transport: "http",
                direct_loopback: false,
                lan_proxy: false,
                client_address: None,
            }
        };

        for peer in ["100.64.1.10", "203.0.113.10"] {
            let access = access_for(peer);
            assert!(!lifecycle::destructive_hop(&access), "{peer}");
            for action in [
                Action::NeverDeliver,
                Action::Put,
                Action::Remove,
                Action::Copy,
                Action::Trust,
            ] {
                let polled = Arc::new(AtomicBool::new(false));
                let flag = polled.clone();
                let stream = futures_util::stream::poll_fn(move |_| {
                    flag.store(true, Ordering::SeqCst);
                    Poll::Ready(None::<Result<Bytes, std::io::Error>>)
                });
                let mut request = Request::builder()
                    .method(Method::POST)
                    .uri(PATH)
                    .header("content-type", "application/json")
                    .header("content-length", "64")
                    .body(Body::from_stream(stream))
                    .unwrap();
                request.extensions_mut().insert(access.clone());
                let answer = handle(&native, action, request).await;
                let status = answer.status().as_u16();
                let bytes = to_bytes(answer.into_body(), 4096).await.unwrap();
                let text = String::from_utf8_lossy(&bytes);
                assert_eq!(status, 403, "{peer} {action:?}: {text}");
                assert!(
                    text.contains("secure_transport_required"),
                    "{peer} {action:?}: {text}"
                );
                assert!(
                    !polled.load(Ordering::SeqCst),
                    "{peer} {action:?}: body was read before refusing the plain hop"
                );
            }
        }

        let lan = access_for("192.168.1.50");
        assert!(lifecycle::destructive_hop(&lan));
        let raw = json!({
            "account": "claude:unknown",
            "neverDeliver": true,
            "confirm": "never-deliver"
        })
        .to_string();
        let mut request = Request::builder()
            .method(Method::POST)
            .uri(PATH)
            .header("content-type", "application/json")
            .header("content-length", raw.len())
            .body(Body::from(raw))
            .unwrap();
        request.extensions_mut().insert(lan);
        let answer = handle(&native, Action::NeverDeliver, request).await;
        let bytes = to_bytes(answer.into_body(), 4096).await.unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(
            !text.contains("secure_transport_required"),
            "a trusted LAN peer passes the gate: {text}"
        );

        jobs.stop().await;
    }

    fn write_0600(path: &std::path::Path, bytes: &[u8]) {
        #[cfg(windows)]
        if !path.exists() {
            use std::io::Write as _;
            let mut file = aac_files::windows_acl::create_owner_only(path).unwrap();
            file.write_all(bytes).unwrap();
            drop(file);
            let granted = std::process::Command::new("icacls")
                .arg(path)
                .args(["/grant", "*S-1-5-18:F", "*S-1-5-32-544:F"])
                .output()
                .unwrap();
            assert!(granted.status.success(), "grant SYSTEM and Administrators");
            return;
        }
        std::fs::write(path, bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
    }

    #[tokio::test]
    async fn apply_writes_only_token_records_profiles_and_unapply_cleans_up() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let default_dir = fake.home("ubuntu").join(".claude");
        let work_dir = fake.home("ubuntu").join(".claude-t3/work");
        std::fs::create_dir_all(&default_dir).unwrap();
        std::fs::create_dir_all(&work_dir).unwrap();
        write_0600(
            &default_dir.join(".credentials.json"),
            br#"{"claudeAiOauth":{}}"#,
        );
        let work_settings = work_dir.join("settings.json");
        write_0600(&work_settings, br#"{"theme":"dark","env":{"KEEP":"yes"}}"#);

        let mut reg = enrolled(&fake, &known).await;
        let entry = first(&fake, &mut reg, &known, &["ubuntu"]).await;
        let id = entry.login_id.clone();

        let v0 = view(&reg, &known, accounts(), AT);
        let ubuntu = v0.computers.iter().find(|c| c.id == "ubuntu").unwrap();
        assert_eq!(ubuntu.profiles, vec!["default", "work"]);
        assert_eq!(
            v0.logins[0].holders[0].profiles,
            vec![
                ProfileUse {
                    name: "default".into(),
                    state: "not-applied".into(),
                },
                ProfileUse {
                    name: "work".into(),
                    state: "not-applied".into(),
                },
            ]
        );

        let with_scan = view_with_signins(
            &reg,
            &known,
            accounts(),
            &[
                json!({"provider":"claude","machine":"nas1","name":"personal","configDir":"~/.claude-t3/personal","state":"ok"}),
                json!({"provider":"claude","machine":"nas1","name":"saved-profiles","configDir":"discovery","state":"unavailable"}),
                json!({"provider":"claude","machine":"nas1","name":"nas1","state":"unavailable","error":"collection unavailable"}),
            ],
            AT,
        );
        let nas1 = with_scan.computers.iter().find(|c| c.id == "nas1").unwrap();
        assert_eq!(nas1.profiles, vec!["personal"]);

        let applied = apply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["default", "work"],
                "confirm": "apply"
            })),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(
            applied
                .results
                .iter()
                .map(|r| (r.computer.as_str(), r.state.as_str()))
                .collect::<Vec<_>>(),
            vec![("ubuntu:default", "applied"), ("ubuntu:work", "applied")]
        );
        assert!(applied.results[0].text.contains("restart"));
        assert!(applied.results[0].text.contains("full sign-in"));
        assert!(applied.results[1].text.contains("restart"));
        assert!(default_dir.join(".credentials.json").exists());

        let work_json: Value =
            serde_json::from_slice(&std::fs::read(&work_settings).unwrap()).unwrap();
        assert_eq!(work_json["theme"], "dark");
        assert_eq!(work_json["env"]["KEEP"], "yes");
        assert_eq!(work_json["env"]["CLAUDE_CODE_OAUTH_TOKEN"], TOKEN);

        let v1 = view(&reg, &known, accounts(), AT);
        assert_eq!(
            v1.logins[0].holders[0].profiles,
            vec![
                ProfileUse {
                    name: "default".into(),
                    state: "applied".into(),
                },
                ProfileUse {
                    name: "work".into(),
                    state: "applied".into(),
                },
            ]
        );

        let repeat = apply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["work"],
                "confirm": "apply"
            })),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&repeat), ["unchanged"]);

        let put = parse_put(
            &replace_body(&id, OTHER, &[("ubuntu", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let refused = deliver(&fake, &mut reg, &known, put, AT + 1000)
            .await
            .unwrap();
        assert_eq!(states(&refused), ["refused"]);
        assert!(refused.results[0].text.contains("default, work"));
        assert!(
            refused.results[0]
                .text
                .contains("Stop using it on these profiles first")
        );
        let kept: Value = serde_json::from_slice(&std::fs::read(&work_settings).unwrap()).unwrap();
        assert_eq!(kept["env"]["CLAUDE_CODE_OAUTH_TOKEN"], TOKEN);

        let unapplied = unapply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["default", "work"],
                "confirm": "unapply"
            })),
            AT + 2000,
        )
        .await
        .unwrap();
        assert_eq!(
            unapplied
                .results
                .iter()
                .map(|r| (r.computer.as_str(), r.state.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("ubuntu:default", "unapplied"),
                ("ubuntu:work", "unapplied")
            ]
        );
        assert!(!default_dir.join("settings.json").exists());
        assert!(default_dir.join(".credentials.json").exists());
        let work_after: Value =
            serde_json::from_slice(&std::fs::read(&work_settings).unwrap()).unwrap();
        assert_eq!(work_after["theme"], "dark");
        assert_eq!(work_after["env"]["KEEP"], "yes");
        assert!(work_after["env"].get("CLAUDE_CODE_OAUTH_TOKEN").is_none());

        let put = parse_put(
            &replace_body(&id, OTHER, &[("ubuntu", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let replaced = deliver(&fake, &mut reg, &known, put, AT + 3000)
            .await
            .unwrap();
        assert_eq!(states(&replaced), ["delivered"]);

        let rotated = apply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(OTHER),
                "profiles": ["work"],
                "confirm": "apply"
            })),
            AT + 4000,
        )
        .await
        .unwrap();
        assert_eq!(states(&rotated), ["applied"]);
        let work_rotated: Value =
            serde_json::from_slice(&std::fs::read(&work_settings).unwrap()).unwrap();
        assert_eq!(work_rotated["env"]["CLAUDE_CODE_OAUTH_TOKEN"], OTHER);
        assert_eq!(work_rotated["env"]["KEEP"], "yes");

        let v2 = view(&reg, &known, accounts(), AT + 4000);
        assert_eq!(
            v2.logins[0].holders[0].profiles,
            vec![
                ProfileUse {
                    name: "default".into(),
                    state: "not-applied".into(),
                },
                ProfileUse {
                    name: "work".into(),
                    state: "applied".into(),
                },
            ]
        );
        let bytes = serde_json::to_vec(&reg).unwrap();
        assert_eq!(Registry::parse(&bytes), Some(reg.clone()));
        for text in [
            serde_json::to_string(&applied).unwrap(),
            serde_json::to_string(&repeat).unwrap(),
            serde_json::to_string(&rotated).unwrap(),
            serde_json::to_string(&unapplied).unwrap(),
            serde_json::to_string(&v1).unwrap(),
            serde_json::to_string(&v2).unwrap(),
            String::from_utf8(bytes).unwrap(),
        ] {
            assert!(!text.contains("TESTONLY"), "{text}");
            assert!(!text.contains("sk-ant"), "{text}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn apply_refuses_foreign_token_and_unsafe_settings_and_checks_confirm() {
        use std::os::unix::fs::PermissionsExt;
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let foreign_dir = fake.home("ubuntu").join(".claude-t3/foreign");
        let link_dir = fake.home("ubuntu").join(".claude-t3/linked");
        let loose_dir = fake.home("ubuntu").join(".claude-t3/loose");
        std::fs::create_dir_all(&foreign_dir).unwrap();
        std::fs::create_dir_all(&link_dir).unwrap();
        std::fs::create_dir_all(&loose_dir).unwrap();

        let foreign_settings = foreign_dir.join("settings.json");
        write_0600(
            &foreign_settings,
            &serde_json::to_vec(&json!({"env":{"CLAUDE_CODE_OAUTH_TOKEN":THIRD},"keep":1}))
                .unwrap(),
        );
        let outside = fake.home("ubuntu").join("target.json");
        write_0600(&outside, b"{}");
        std::os::unix::fs::symlink(&outside, link_dir.join("settings.json")).unwrap();
        let loose_settings = loose_dir.join("settings.json");
        std::fs::write(&loose_settings, b"{}").unwrap();
        std::fs::set_permissions(&loose_settings, std::fs::Permissions::from_mode(0o644)).unwrap();

        let mut reg = enrolled(&fake, &known).await;
        let entry = first(&fake, &mut reg, &known, &["ubuntu"]).await;
        let id = entry.login_id.clone();

        let v = view(&reg, &known, accounts(), AT);
        assert_eq!(
            v.logins[0].holders[0].profiles,
            vec![
                ProfileUse {
                    name: "foreign".into(),
                    state: "other-token".into(),
                },
                ProfileUse {
                    name: "linked".into(),
                    state: "unreadable".into(),
                },
                ProfileUse {
                    name: "loose".into(),
                    state: "unreadable".into(),
                },
            ]
        );

        let receipt = apply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["foreign", "linked", "loose"],
                "confirm": "apply"
            })),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(
            receipt
                .results
                .iter()
                .map(|r| (r.computer.as_str(), r.state.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("ubuntu:foreign", "changed"),
                ("ubuntu:linked", "unreadable"),
                ("ubuntu:loose", "unreadable"),
            ]
        );
        assert!(
            receipt.results[2]
                .text
                .contains("make it owner-only (chmod 600) and check again")
        );
        let stayed: Value =
            serde_json::from_slice(&std::fs::read(&foreign_settings).unwrap()).unwrap();
        assert_eq!(stayed["env"]["CLAUDE_CODE_OAUTH_TOKEN"], THIRD);
        assert_eq!(std::fs::read(&outside).unwrap(), b"{}");
        assert_eq!(
            std::fs::symlink_metadata(&loose_settings)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o644
        );

        let un_receipt = unapply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["foreign", "linked", "loose"],
                "confirm": "unapply"
            })),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&un_receipt), ["changed", "unreadable", "unreadable"]);
        assert!(
            un_receipt.results[2]
                .text
                .contains("make it owner-only (chmod 600) and check again")
        );
        let stayed2: Value =
            serde_json::from_slice(&std::fs::read(&foreign_settings).unwrap()).unwrap();
        assert_eq!(stayed2["env"]["CLAUDE_CODE_OAUTH_TOKEN"], THIRD);

        assert_eq!(
            apply(
                &fake,
                &mut reg,
                &known,
                &body(json!({
                    "loginId": id,
                    "computer": "ubuntu",
                    "fingerprint": fp(TOKEN),
                    "profiles": ["foreign"],
                    "confirm": "deliver"
                })),
                AT,
            )
            .await
            .err(),
            Some(Refuse::Confirm)
        );
        assert_eq!(
            apply(
                &fake,
                &mut reg,
                &known,
                &body(json!({
                    "loginId": id,
                    "computer": "ubuntu",
                    "fingerprint": fp(OTHER),
                    "profiles": ["foreign"],
                    "confirm": "apply"
                })),
                AT,
            )
            .await
            .err(),
            Some(Refuse::Confirm)
        );
        assert_eq!(
            apply(
                &fake,
                &mut reg,
                &known,
                &body(json!({
                    "loginId": id,
                    "computer": "ubuntu",
                    "fingerprint": fp(TOKEN),
                    "profiles": [],
                    "confirm": "apply"
                })),
                AT,
            )
            .await
            .err(),
            Some(Refuse::InvalidBody)
        );

        let api_put = parse_put(
            &body(json!({
                "kind": "api-key",
                "provider": "zai",
                "account": "zai:1",
                "secret": "zai.TESTONLY.key0000",
                "expiresOn": null,
                "targets": targets(&[("ubuntu", "absent")]),
                "confirm": "deliver"
            })),
            &accounts(),
            &known,
        )
        .unwrap();
        let api_receipt = deliver(&fake, &mut reg, &known, api_put, AT).await.unwrap();
        assert_eq!(
            apply(
                &fake,
                &mut reg,
                &known,
                &body(json!({
                    "loginId": api_receipt.login_id,
                    "computer": "ubuntu",
                    "fingerprint": api_receipt.fingerprint,
                    "profiles": ["foreign"],
                    "confirm": "apply"
                })),
                AT,
            )
            .await
            .err(),
            Some(Refuse::NotStatic)
        );
    }

    #[tokio::test]
    async fn m1_apply_refuses_never_deliver_and_cl5_accounts_while_unapply_remains_allowed() {
        let _guard = with_synthetic_protected_local("fenced-owner").await;
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let default_dir = fake.home("ubuntu").join(".claude");
        let work_dir = fake.home("ubuntu").join(".claude-t3/work");
        std::fs::create_dir_all(&default_dir).unwrap();
        std::fs::create_dir_all(&work_dir).unwrap();
        let work_settings = work_dir.join("settings.json");
        write_0600(&work_settings, br#"{"theme":"dark"}"#);

        let rows = super::accounts(&[
            json!({"id": "claude:me", "provider": "claude", "email": "me@example.test"}),
            json!({"id": "claude:fenced-owner", "provider": "claude", "email": "owner-excluded@example.test"}),
            json!({"id": "claude:acct-9", "provider": "claude", "email": "fenced-owner@example.test"}),
        ]);
        let mut reg = enrolled(&fake, &known).await;
        let entry = first(&fake, &mut reg, &known, &["ubuntu"]).await;
        let id = entry.login_id.clone();

        let applied = apply_with_accounts(
            &fake,
            &mut reg,
            &known,
            &rows,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["work"],
                "confirm": "apply"
            })),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&applied), ["applied"]);

        set_never_deliver(
            &mut reg,
            &rows,
            &body(json!({
                "account": "claude:me",
                "neverDeliver": true,
                "confirm": "never-deliver"
            })),
        )
        .unwrap();
        fake.take_verbs();

        assert_eq!(
            apply_with_accounts(
                &fake,
                &mut reg,
                &known,
                &rows,
                &body(json!({
                    "loginId": id,
                    "computer": "ubuntu",
                    "fingerprint": fp(TOKEN),
                    "profiles": ["default"],
                    "confirm": "apply"
                })),
                AT,
            )
            .await
            .err(),
            Some(Refuse::NeverDeliver)
        );
        assert!(fake.take_verbs().is_empty());
        assert!(!default_dir.join("settings.json").exists());

        let unapplied = unapply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["work"],
                "confirm": "unapply"
            })),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&unapplied), ["unapplied"]);
        let work_after: Value =
            serde_json::from_slice(&std::fs::read(&work_settings).unwrap()).unwrap();
        assert!(work_after.get("env").is_none());

        for (login_id, account) in [
            ("1a2b3c4d", "claude:fenced-owner"),
            ("2b3c4d5e", "claude:acct-9"),
        ] {
            reg.logins.push(Entry {
                login_id: login_id.into(),
                kind: Kind::ClaudeToken,
                provider: "claude".into(),
                account: account.into(),
                fingerprint: Some(fp(TOKEN)),
                expires_at: None,
                created_at: "2026-11-27T05:00:00Z".into(),
                holders: vec![Holder {
                    computer: "ubuntu".into(),
                    fingerprint: Some(fp(TOKEN)),
                    delivered_at: "2026-11-27T05:00:00Z".into(),
                    seen: "seen".into(),
                    profiles: None,
                    applied_fingerprints: BTreeMap::new(),
                    expires_at: None,
                    end_seen: true,
                    applied_tools: BTreeMap::new(),
                    newer: NewerFields::new(),
                }],
                newer: NewerFields::new(),
            });
            fake.take_verbs();
            assert_eq!(
                apply_with_accounts(
                    &fake,
                    &mut reg,
                    &known,
                    &rows,
                    &body(json!({
                        "loginId": login_id,
                        "computer": "ubuntu",
                        "fingerprint": fp(TOKEN),
                        "profiles": ["default"],
                        "confirm": "apply"
                    })),
                    AT,
                )
                .await
                .err(),
                Some(Refuse::NeverDeliver),
                "{account}"
            );
            assert!(fake.take_verbs().is_empty(), "{account}");
            assert!(!default_dir.join("settings.json").exists());
        }

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (native, jobs) = NativeOwners::start(
            root.clone(),
            crate::public_auth::native_owners::Groups::from_config(&json!({
                "rustService": {
                    "store": "off",
                    "groups": {
                        "collection": "off",
                        "writes": "on",
                        "renewal": "off",
                        "home": "off"
                    }
                }
            })),
            crate::public_auth::HubCache::default(),
            crate::public_auth::DashboardEvents(tokio::sync::broadcast::channel(4).0),
            Default::default(),
            std::sync::Arc::new(crate::agent_transport::Agents::with_default(root, true)),
        )
        .unwrap();
        {
            let (store, mut stored_reg) = read_registry(&native).unwrap();
            stored_reg.logins.push(Entry {
                login_id: "3c4d5e6f".into(),
                kind: Kind::ClaudeToken,
                provider: "claude".into(),
                account: "claude:fenced-owner".into(),
                fingerprint: Some(fp(TOKEN)),
                expires_at: None,
                created_at: "2026-11-27T05:00:00Z".into(),
                holders: vec![Holder {
                    computer: "ubuntu".into(),
                    fingerprint: Some(fp(TOKEN)),
                    delivered_at: "2026-11-27T05:00:00Z".into(),
                    seen: "seen".into(),
                    profiles: None,
                    applied_fingerprints: BTreeMap::new(),
                    expires_at: None,
                    end_seen: true,
                    applied_tools: BTreeMap::new(),
                    newer: NewerFields::new(),
                }],
                newer: NewerFields::new(),
            });
            save_registry(&store, &stored_reg).unwrap();
        }
        let raw_apply = json!({
            "loginId": "3c4d5e6f",
            "computer": "ubuntu",
            "fingerprint": fp(TOKEN),
            "profiles": ["work"],
            "confirm": "apply"
        })
        .to_string();
        let mut req = Request::builder()
            .method(Method::POST)
            .uri(format!("{PATH}/apply"))
            .header("content-type", "application/json")
            .header("content-length", raw_apply.len())
            .body(axum::body::Body::from(raw_apply))
            .unwrap();
        req.extensions_mut().insert(DashboardAccess {
            auth_enabled: true,
            principal: crate::public_auth::DashboardPrincipal::Browser {
                username: "fixture".into(),
            },
            secure_transport: true,
            plain_transport: false,
            trusted_peer: false,
            same_origin: true,
            origin_present: true,
            local_access: true,
            session_id: Some("fixture".into()),
            credential_transport: "https",
            direct_loopback: true,
            lan_proxy: false,
            client_address: None,
        });
        let http_answer = handle(&native, Action::Apply, req).await;
        assert_eq!(http_answer.status().as_u16(), 403);
        let http_bytes = axum::body::to_bytes(http_answer.into_body(), 4096)
            .await
            .unwrap();
        let http_text = String::from_utf8_lossy(&http_bytes);
        assert!(http_text.contains("account_never_deliver"), "{http_text}");
        assert!(!http_text.contains("TESTONLY"), "{http_text}");
        jobs.stop().await;
    }

    #[tokio::test]
    async fn m2_remove_refused_while_applied_and_succeeds_after_unapply() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let work_dir = fake.home("ubuntu").join(".claude-t3").join("work");
        std::fs::create_dir_all(&work_dir).unwrap();
        let work_settings = work_dir.join("settings.json");
        write_0600(&work_settings, br#"{"theme":"dark","env":{"KEEP":"yes"}}"#);

        let mut reg = enrolled(&fake, &known).await;
        let entry = first(&fake, &mut reg, &known, &["ubuntu", "nas1"]).await;
        let id = entry.login_id.clone();

        let applied = apply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["work"],
                "confirm": "apply"
            })),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&applied), ["applied"]);
        let backup = aac_files::claude_profile_settings::backup_path(
            &fake.home("ubuntu").join(".ccs"),
            &work_dir,
        );
        assert!(backup.exists());

        fake.take_verbs();
        let refused = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "targets": targets(&[("ubuntu", &fp(TOKEN))]),
                "confirm": "remove"
            })),
        )
        .await
        .unwrap();
        assert_eq!(states(&refused), ["refused"]);
        assert!(refused.results[0].text.contains("work"));
        assert!(
            refused.results[0]
                .text
                .contains("Stop using it on these profiles first")
        );
        assert!(
            fake.take_verbs()
                .iter()
                .all(|(_, verb)| *verb != "login-remove")
        );
        assert!(fake.file("ubuntu", &id).exists());
        assert!(backup.exists());
        let stayed: Value =
            serde_json::from_slice(&std::fs::read(&work_settings).unwrap()).unwrap();
        assert_eq!(stayed["env"]["CLAUDE_CODE_OAUTH_TOKEN"], TOKEN);
        assert!(reg.entry(&id).unwrap().holder("ubuntu").is_some());

        {
            let h = reg.logins[0]
                .holders
                .iter_mut()
                .find(|h| h.computer == "ubuntu")
                .unwrap();
            h.profiles = None;
            h.applied_fingerprints.clear();
        }
        fake.take_verbs();
        let refused_live = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "targets": targets(&[("ubuntu", &fp(TOKEN))]),
                "confirm": "remove"
            })),
        )
        .await
        .unwrap();
        assert_eq!(states(&refused_live), ["refused"]);
        assert!(refused_live.results[0].text.contains("work"));
        assert!(
            fake.take_verbs()
                .iter()
                .all(|(_, verb)| *verb != "login-remove")
        );
        assert!(fake.file("ubuntu", &id).exists());
        assert_eq!(
            reg.entry(&id)
                .unwrap()
                .holder("ubuntu")
                .unwrap()
                .profiles
                .as_deref(),
            Some(
                [StoredProfileUse {
                    name: "work".into(),
                    state: "applied".into(),
                    folder: Some(claude_profile_settings::folder_key(&work_dir)),
                    newer: NewerFields::new(),
                }]
                .as_slice()
            )
        );

        let unapplied = unapply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["work"],
                "confirm": "unapply"
            })),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&unapplied), ["unapplied"]);
        assert!(!backup.exists());

        let removed = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "targets": targets(&[("ubuntu", &fp(TOKEN)), ("nas1", &fp(TOKEN))]),
                "confirm": "remove"
            })),
        )
        .await
        .unwrap();
        assert_eq!(states(&removed), ["removed", "removed"]);
        assert!(reg.logins.is_empty());
        assert!(!fake.file("ubuntu", &id).exists());
        assert!(!fake.file("nas1", &id).exists());
    }

    #[tokio::test]
    async fn n1_replace_refused_while_applied_and_succeeds_after_unapply() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let work_dir = fake.home("ubuntu").join(".claude-t3/work");
        std::fs::create_dir_all(&work_dir).unwrap();
        let work_settings = work_dir.join("settings.json");
        write_0600(&work_settings, br#"{"theme":"dark"}"#);

        let mut reg = enrolled(&fake, &known).await;
        let entry = first(&fake, &mut reg, &known, &["ubuntu", "nas1"]).await;
        let id = entry.login_id.clone();
        let applied = apply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["work"],
                "confirm": "apply"
            })),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&applied), ["applied"]);

        fake.take_verbs();
        let put = parse_put(
            &replace_body(&id, OTHER, &[("ubuntu", &fp(TOKEN)), ("nas1", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let refused = deliver(&fake, &mut reg, &known, put, AT + 1000)
            .await
            .unwrap();
        assert_eq!(states(&refused), ["refused", "delivered"]);
        assert!(refused.results[0].text.contains("work"));
        assert!(
            refused.results[0]
                .text
                .contains("Stop using it on these profiles first")
        );
        assert!(
            fake.take_verbs()
                .iter()
                .all(|(computer, verb)| !(computer == "ubuntu" && *verb == "login-put"))
        );
        let ubuntu = reg.entry(&id).unwrap().holder("ubuntu").unwrap();
        assert_eq!(ubuntu.fingerprint.as_deref(), Some(fp(TOKEN).as_str()));
        assert_eq!(
            ubuntu
                .applied_fingerprints
                .get(&claude_profile_settings::folder_key(&work_dir))
                .map(String::as_str),
            Some(fp(TOKEN).as_str())
        );
        let kept: Value = serde_json::from_slice(&std::fs::read(&work_settings).unwrap()).unwrap();
        assert_eq!(kept["env"]["CLAUDE_CODE_OAUTH_TOKEN"], TOKEN);

        let unapplied = unapply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["work"],
                "confirm": "unapply"
            })),
            AT + 2000,
        )
        .await
        .unwrap();
        assert_eq!(states(&unapplied), ["unapplied"]);

        fake.take_verbs();
        let put = parse_put(
            &replace_body(&id, OTHER, &[("ubuntu", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let replaced = deliver(&fake, &mut reg, &known, put, AT + 3000)
            .await
            .unwrap();
        assert_eq!(states(&replaced), ["delivered"]);
        assert!(
            fake.take_verbs()
                .iter()
                .any(|(computer, verb)| computer == "ubuntu" && *verb == "login-put")
        );
        assert_eq!(
            reg.entry(&id)
                .unwrap()
                .holder("ubuntu")
                .unwrap()
                .fingerprint
                .as_deref(),
            Some(fp(OTHER).as_str())
        );
        for text in [
            serde_json::to_string(&refused).unwrap(),
            serde_json::to_string(&replaced).unwrap(),
        ] {
            assert!(!text.contains("TESTONLY"), "{text}");
        }
    }

    #[tokio::test]
    async fn apply_records_a_profile_as_written_only_when_it_wrote_the_token() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let default_dir = fake.home("ubuntu").join(".claude");
        let work_dir = fake.home("ubuntu").join(".claude-t3/work");
        std::fs::create_dir_all(&default_dir).unwrap();
        std::fs::create_dir_all(&work_dir).unwrap();
        let placed =
            serde_json::to_vec(&json!({"env": {"CLAUDE_CODE_OAUTH_TOKEN": TOKEN}})).unwrap();
        write_0600(&work_dir.join("settings.json"), &placed);

        let mut reg = enrolled(&fake, &known).await;
        let entry = first(&fake, &mut reg, &known, &["ubuntu"]).await;
        let id = entry.login_id.clone();
        let applied = apply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["default", "work"],
                "confirm": "apply"
            })),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(
            applied
                .results
                .iter()
                .map(|r| (r.computer.as_str(), r.state.as_str()))
                .collect::<Vec<_>>(),
            vec![("ubuntu:default", "applied"), ("ubuntu:work", "unchanged")]
        );
        let default_folder = claude_profile_settings::folder_key(&default_dir);
        let work_folder = claude_profile_settings::folder_key(&work_dir);
        let holder = reg.entry(&id).unwrap().holder("ubuntu").unwrap();
        assert_eq!(
            holder
                .applied_fingerprints
                .get(&default_folder)
                .map(String::as_str),
            Some(fp(TOKEN).as_str())
        );
        assert!(!holder.applied_fingerprints.contains_key(&work_folder));
        assert!(!holder.applied_fingerprints.contains_key("work"));

        let repeat = apply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["default"],
                "confirm": "apply"
            })),
            AT + 1000,
        )
        .await
        .unwrap();
        assert_eq!(states(&repeat), ["unchanged"]);
        let holder = reg.entry(&id).unwrap().holder("ubuntu").unwrap();
        assert_eq!(
            holder
                .applied_fingerprints
                .get(&default_folder)
                .map(String::as_str),
            Some(fp(TOKEN).as_str())
        );
        assert!(!holder.applied_fingerprints.contains_key(&work_folder));
        assert!(!holder.applied_fingerprints.contains_key("work"));
    }

    const VIBE_KEY: &str = "TESTONLYvibedeliverykey000000000";
    const VIBE_OTHER: &str = "TESTONLYvibedeliverykey111111111";

    fn mistral_rows() -> Vec<DeliveryAccount> {
        super::accounts(&[json!({
            "id": "mistral:acct:11111111",
            "provider": "mistral",
            "label": "Mistral Vibe"
        })])
    }

    fn vibe_env(fake: &Fake, id: &str, content: &[u8]) -> PathBuf {
        let folder = fake.home(id).join(".vibe");
        std::fs::create_dir_all(&folder).unwrap();
        let env = folder.join(".env");
        write_0600(&env, content);
        env
    }

    async fn mistral_delivered(
        fake: &Fake,
        reg: &mut Registry,
        known: &[Target],
        on: &[&str],
    ) -> String {
        let list: Vec<(&str, &str)> = on.iter().map(|c| (*c, "absent")).collect();
        let req = body(json!({
            "kind": "api-key",
            "provider": "mistral",
            "account": "mistral:acct:11111111",
            "secret": VIBE_KEY,
            "expiresOn": null,
            "targets": targets(&list),
            "confirm": "deliver"
        }));
        let put = parse_put(&req, &mistral_rows(), known).unwrap();
        let receipt = deliver(fake, reg, known, put, AT).await.unwrap();
        assert!(receipt.results.iter().all(|r| r.state == "delivered"));
        receipt.login_id
    }

    fn tool_body(
        id: &str,
        computer: &str,
        confirm: &str,
        extra: Option<(&str, Value)>,
    ) -> Map<String, Value> {
        let mut value = json!({
            "loginId": id,
            "computer": computer,
            "fingerprint": fp(VIBE_KEY),
            "tools": ["mistral-vibe"],
            "confirm": confirm
        });
        if let Some((key, item)) = extra {
            value[key] = item;
        }
        body(value)
    }

    fn holder_tools(reg: &Registry, known: &[Target], computer: &str) -> Vec<ToolUse> {
        let v = view(reg, known, mistral_rows(), AT);
        v.logins
            .iter()
            .find(|l| l.provider == "mistral")
            .and_then(|l| l.holders.iter().find(|h| h.computer == computer))
            .map(|h| h.tools.clone())
            .unwrap_or_default()
    }

    fn no_secret(value: impl Serialize) {
        let text = serde_json::to_string(&value).unwrap();
        assert!(!text.contains("TESTONLY"), "{text}");
    }

    #[tokio::test]
    async fn a_delivered_mistral_key_is_put_into_vibe_and_taken_out_again() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let before = b"# vibe\nVIBE_ACTIVE_MODEL=devstral\n";
        let env = vibe_env(&fake, "ubuntu", before);
        let mut reg = enrolled(&fake, &known).await;
        let id = mistral_delivered(&fake, &mut reg, &known, &["ubuntu", "nas1"]).await;
        check(&fake, &mut reg, &known, AT).await;

        let v = view(&reg, &known, mistral_rows(), AT);
        let tools_of = |c: &str| {
            v.computers
                .iter()
                .find(|x| x.id == c)
                .unwrap()
                .tools
                .clone()
        };
        assert_eq!(tools_of("ubuntu"), ["mistral-vibe"]);
        assert!(tools_of("nas1").is_empty());
        assert_eq!(
            holder_tools(&reg, &known, "ubuntu"),
            [ToolUse {
                tool: "mistral-vibe".into(),
                label: "Mistral Vibe".into(),
                state: "not-applied".into(),
                fingerprint: String::new(),
            }]
        );
        assert!(holder_tools(&reg, &known, "nas1").is_empty());

        let receipt = tool_use::apply_tools(
            &fake,
            &mut reg,
            &known,
            &mistral_rows(),
            &tool_body(&id, "ubuntu", "apply", None),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&receipt), ["applied"]);
        assert_eq!(receipt.results[0].computer, "ubuntu:mistral-vibe");
        no_secret(&receipt);
        no_secret(&reg);
        no_secret(view(&reg, &known, mistral_rows(), AT));
        let written = std::fs::read_to_string(&env).unwrap();
        assert_eq!(
            written,
            format!("# vibe\nVIBE_ACTIVE_MODEL=devstral\nMISTRAL_API_KEY='{VIBE_KEY}'\n")
        );
        assert_eq!(holder_tools(&reg, &known, "ubuntu")[0].state, "applied");
        check(&fake, &mut reg, &known, AT).await;
        assert_eq!(holder_tools(&reg, &known, "ubuntu")[0].state, "applied");
        assert_eq!(
            holder_tools(&reg, &known, "ubuntu")[0].fingerprint,
            fp(VIBE_KEY)
        );

        let shown_key = fp(VIBE_KEY);
        let again = tool_use::apply_tools(
            &fake,
            &mut reg,
            &known,
            &mistral_rows(),
            &tool_body(&id, "ubuntu", "apply", None),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&again), ["unchanged"]);

        let refused = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({"loginId": id, "targets": targets(&[("ubuntu", shown_key.as_str())]), "confirm": "remove"})),
        )
        .await
        .unwrap();
        assert_eq!(states(&refused), ["in-use"]);
        assert!(
            fake.home("ubuntu")
                .join(format!(".ccs/logins/mistral-{id}.json"))
                .exists()
        );

        let taken = tool_use::unapply_tools(
            &fake,
            &mut reg,
            &known,
            &tool_body(&id, "ubuntu", "unapply", None),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&taken), ["unapplied"]);
        no_secret(&taken);
        assert_eq!(std::fs::read(&env).unwrap(), before);
        assert_eq!(holder_tools(&reg, &known, "ubuntu")[0].state, "not-applied");

        let removed = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({"loginId": id, "targets": targets(&[("ubuntu", shown_key.as_str())]), "confirm": "remove"})),
        )
        .await
        .unwrap();
        assert_eq!(states(&removed), ["removed"]);
    }

    #[tokio::test]
    async fn another_key_in_vibe_is_replaced_only_when_the_page_names_it_and_comes_back_after() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let before = format!("MISTRAL_API_KEY={VIBE_OTHER}\nKEEP=1\n");
        let env = vibe_env(&fake, "ubuntu", before.as_bytes());
        let mut reg = enrolled(&fake, &known).await;
        let id = mistral_delivered(&fake, &mut reg, &known, &["ubuntu"]).await;
        check(&fake, &mut reg, &known, AT).await;
        let shown = &holder_tools(&reg, &known, "ubuntu")[0];
        assert_eq!(shown.state, "other-key");
        assert_eq!(shown.fingerprint, fp(VIBE_OTHER));

        let plain = tool_use::apply_tools(
            &fake,
            &mut reg,
            &known,
            &mistral_rows(),
            &tool_body(&id, "ubuntu", "apply", None),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&plain), ["other-key"]);
        let wrong = tool_use::apply_tools(
            &fake,
            &mut reg,
            &known,
            &mistral_rows(),
            &tool_body(&id, "ubuntu", "apply", Some(("replace", json!(fp(THIRD))))),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&wrong), ["other-key"]);
        assert_eq!(std::fs::read_to_string(&env).unwrap(), before);

        let leftover = tool_use::unapply_tools(
            &fake,
            &mut reg,
            &known,
            &tool_body(&id, "ubuntu", "unapply", None),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&leftover), ["other-key"]);
        assert_eq!(std::fs::read_to_string(&env).unwrap(), before);

        let replaced = tool_use::apply_tools(
            &fake,
            &mut reg,
            &known,
            &mistral_rows(),
            &tool_body(
                &id,
                "ubuntu",
                "apply",
                Some(("replace", json!(fp(VIBE_OTHER)))),
            ),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&replaced), ["applied"]);
        assert_eq!(
            std::fs::read_to_string(&env).unwrap(),
            format!("MISTRAL_API_KEY='{VIBE_KEY}'\nKEEP=1\n")
        );

        let back = tool_use::unapply_tools(
            &fake,
            &mut reg,
            &known,
            &tool_body(&id, "ubuntu", "unapply", None),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&back), ["restored"]);
        assert_eq!(std::fs::read_to_string(&env).unwrap(), before);
        let after = &holder_tools(&reg, &known, "ubuntu")[0];
        assert_eq!(after.state, "other-key");
        assert_eq!(after.fingerprint, fp(VIBE_OTHER));
        no_secret(&reg);
    }

    #[tokio::test]
    async fn the_tool_routes_check_kind_tool_confirmation_and_the_computer() {
        let mut fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        vibe_env(&fake, "ubuntu", b"A=1\n");
        let mut reg = enrolled(&fake, &known).await;
        let id = mistral_delivered(&fake, &mut reg, &known, &["ubuntu", "nas1"]).await;
        first(&fake, &mut reg, &known, &["ubuntu"]).await;
        let claude = reg
            .logins
            .iter()
            .find(|e| e.kind == Kind::ClaudeToken)
            .unwrap()
            .clone();

        let mut claude_body = tool_body(&claude.login_id, "ubuntu", "apply", None);
        claude_body.insert("fingerprint".into(), json!(fp(TOKEN)));
        assert_eq!(
            tool_use::apply_tools(&fake, &mut reg, &known, &mistral_rows(), &claude_body, AT)
                .await
                .err(),
            Some(Refuse::NotStatic)
        );
        for bad in [
            json!(["opencode"]),
            json!([]),
            json!(["mistral-vibe", "mistral-vibe"]),
            json!("mistral-vibe"),
        ] {
            assert_eq!(
                tool_use::apply_tools(
                    &fake,
                    &mut reg,
                    &known,
                    &mistral_rows(),
                    &tool_body(&id, "ubuntu", "apply", Some(("tools", bad))),
                    AT
                )
                .await
                .err(),
                Some(Refuse::InvalidBody)
            );
        }
        assert_eq!(
            tool_use::apply_tools(
                &fake,
                &mut reg,
                &known,
                &mistral_rows(),
                &tool_body(&id, "ubuntu", "apply", Some(("replace", json!("nope")))),
                AT
            )
            .await
            .err(),
            Some(Refuse::InvalidBody)
        );
        assert_eq!(
            tool_use::apply_tools(
                &fake,
                &mut reg,
                &known,
                &mistral_rows(),
                &tool_body(&id, "ubuntu", "unapply", None),
                AT
            )
            .await
            .err(),
            Some(Refuse::Confirm)
        );
        assert_eq!(
            tool_use::apply_tools(
                &fake,
                &mut reg,
                &known,
                &mistral_rows(),
                &tool_body(
                    &id,
                    "ubuntu",
                    "apply",
                    Some(("fingerprint", json!(fp(OTHER))))
                ),
                AT
            )
            .await
            .err(),
            Some(Refuse::Confirm)
        );
        assert_eq!(
            tool_use::apply_tools(
                &fake,
                &mut reg,
                &known,
                &mistral_rows(),
                &tool_body(&id, "ubuntu", "apply", Some(("extra", json!(1)))),
                AT
            )
            .await
            .err(),
            Some(Refuse::InvalidBody)
        );
        assert_eq!(
            tool_use::unapply_tools(
                &fake,
                &mut reg,
                &known,
                &tool_body(
                    &id,
                    "ubuntu",
                    "unapply",
                    Some(("replace", json!(fp(OTHER))))
                ),
                AT
            )
            .await
            .err(),
            Some(Refuse::InvalidBody)
        );
        assert_eq!(
            tool_use::apply_tools(
                &fake,
                &mut reg,
                &known,
                &mistral_rows(),
                &tool_body(&id, "elsewhere", "apply", None),
                AT
            )
            .await
            .err(),
            Some(Refuse::UnknownComputer)
        );

        let missing = tool_use::apply_tools(
            &fake,
            &mut reg,
            &known,
            &mistral_rows(),
            &tool_body(&id, "nas1", "apply", None),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&missing), ["not-installed"]);
        assert!(!fake.home("nas1").join(".vibe").exists());

        fake.no_tools.push("ubuntu".into());
        let old = tool_use::apply_tools(
            &fake,
            &mut reg,
            &known,
            &mistral_rows(),
            &tool_body(&id, "ubuntu", "apply", None),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&old), ["old-agent"]);
        assert_eq!(
            std::fs::read(fake.home("ubuntu").join(".vibe/.env")).unwrap(),
            b"A=1\n"
        );
        fake.no_tools.clear();

        fake.down.push("ubuntu".into());
        let down = tool_use::apply_tools(
            &fake,
            &mut reg,
            &known,
            &mistral_rows(),
            &tool_body(&id, "ubuntu", "apply", None),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&down), ["unreachable"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn an_unsafe_vibe_file_is_reported_and_never_written() {
        use std::os::unix::fs::PermissionsExt;
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let env = vibe_env(&fake, "ubuntu", b"A=1\n");
        std::fs::set_permissions(&env, std::fs::Permissions::from_mode(0o644)).unwrap();
        let mut reg = enrolled(&fake, &known).await;
        let id = mistral_delivered(&fake, &mut reg, &known, &["ubuntu"]).await;
        check(&fake, &mut reg, &known, AT).await;
        assert_eq!(holder_tools(&reg, &known, "ubuntu")[0].state, "unreadable");
        let receipt = tool_use::apply_tools(
            &fake,
            &mut reg,
            &known,
            &mistral_rows(),
            &tool_body(&id, "ubuntu", "apply", None),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&receipt), ["unreadable"]);
        assert_eq!(std::fs::read(&env).unwrap(), b"A=1\n");
        let mode = std::fs::metadata(&env).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o644);
    }

    #[test]
    fn the_tool_targets_name_one_supported_tool_and_say_why_for_the_rest() {
        let targets = tool_use::tool_targets();
        let by = |provider: &str| {
            targets
                .iter()
                .filter(|t| t.provider == provider)
                .collect::<Vec<_>>()
        };
        let supported: Vec<_> = targets.iter().filter(|t| t.supported).collect();
        assert_eq!(supported.len(), 1);
        assert_eq!(supported[0].provider, "mistral");
        assert_eq!(supported[0].tool, "mistral-vibe");
        for (provider, tool) in [
            ("zai", "zcode"),
            ("kimi-code", "kimi-code-cli"),
            ("opencode-go", "opencode"),
        ] {
            let rows = by(provider);
            assert_eq!(rows.len(), 2, "{provider}");
            assert!(rows.iter().all(|r| !r.supported), "{provider}");
            assert!(rows.iter().any(|r| r.tool == tool), "{provider}");
            assert!(rows.iter().any(|r| r.tool == "omp"), "{provider}");
        }
        assert_eq!(by("mistral").len(), 2);
        let vibe = by("mistral")
            .into_iter()
            .find(|t| t.supported)
            .unwrap()
            .text
            .clone();
        assert!(vibe.contains("~/.vibe/.env"), "{vibe}");
        assert!(vibe.contains("MISTRAL_API_KEY set in the shell"), "{vibe}");
        assert!(vibe.contains("VIBE_HOME"), "{vibe}");
        assert!(targets.iter().all(|t| t.supported || !t.text.is_empty()));
        assert!(
            targets
                .iter()
                .all(|t| t.provider != "claude" && t.provider != "codex")
        );
        let v = view(&registry(), &known(), mistral_rows(), AT);
        assert_eq!(v.tool_targets, targets);
    }

    #[test]
    fn the_registry_refuses_malformed_tool_rows() {
        let base = json!({
            "version": 1,
            "checkedAt": null,
            "computers": [{
                "computer": "ubuntu",
                "key": "0123456789abcdef0123456789abcdef",
                "host": "ubuntu",
                "enrolledAt": "2026-12-02T00:00:00Z",
                "seen": null,
                "tools": [{"tool": "mistral-vibe", "state": "key", "fingerprint": fp(VIBE_KEY)}]
            }],
            "logins": []
        });
        assert!(Registry::parse(&serde_json::to_vec(&base).unwrap()).is_some());
        for bad in [
            json!([{"tool": "mistral-vibe", "state": "key"}]),
            json!([{"tool": "opencode", "state": "absent"}]),
            json!([{"tool": "mistral-vibe", "state": "absent", "fingerprint": fp(VIBE_KEY)}]),
            json!([{"tool": "mistral-vibe", "state": "used"}]),
        ] {
            let mut doc = base.clone();
            doc["computers"][0]["tools"] = bad;
            assert!(Registry::parse(&serde_json::to_vec(&doc).unwrap()).is_none());
        }
    }

    #[tokio::test]
    async fn a_never_deliver_account_gets_no_tool_write_and_can_still_be_taken_out() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let env = vibe_env(&fake, "ubuntu", b"KEEP=1\n");
        let mut reg = enrolled(&fake, &known).await;
        let id = mistral_delivered(&fake, &mut reg, &known, &["ubuntu"]).await;
        check(&fake, &mut reg, &known, AT).await;
        let rows = mistral_rows();
        let applied = tool_use::apply_tools(
            &fake,
            &mut reg,
            &known,
            &rows,
            &tool_body(&id, "ubuntu", "apply", None),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&applied), ["applied"]);
        set_never_deliver(
            &mut reg,
            &rows,
            &body(json!({
                "account": "mistral:acct:11111111",
                "neverDeliver": true,
                "confirm": "never-deliver"
            })),
        )
        .unwrap();
        let written = std::fs::read(&env).unwrap();
        fake.take_verbs();
        assert_eq!(
            tool_use::apply_tools(
                &fake,
                &mut reg,
                &known,
                &rows,
                &tool_body(&id, "ubuntu", "apply", None),
                AT,
            )
            .await
            .err(),
            Some(Refuse::NeverDeliver)
        );
        assert!(fake.take_verbs().is_empty());
        assert_eq!(std::fs::read(&env).unwrap(), written);
        let taken = tool_use::unapply_tools(
            &fake,
            &mut reg,
            &known,
            &tool_body(&id, "ubuntu", "unapply", None),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&taken), ["unapplied"]);
        assert_eq!(std::fs::read_to_string(&env).unwrap(), "KEEP=1\n");
    }

    fn mistral_replace(id: &str, secret: &str, list: &[(&str, &str)]) -> Map<String, Value> {
        body(json!({
            "loginId": id,
            "kind": "api-key",
            "provider": "mistral",
            "account": "mistral:acct:11111111",
            "secret": secret,
            "expiresOn": null,
            "targets": targets(list),
            "confirm": "replace"
        }))
    }

    fn vibe_record(reg: &Registry, id: &str, computer: &str) -> BTreeMap<String, String> {
        reg.entry(id)
            .and_then(|e| e.holder(computer))
            .map(|h| h.applied_tools.clone())
            .unwrap_or_default()
    }

    fn set_vibe_record(reg: &mut Registry, id: &str, record: &BTreeMap<String, String>) {
        let mut entry = reg.entry(id).unwrap().clone();
        for holder in &mut entry.holders {
            holder.applied_tools = record.clone();
        }
        reg.put_entry(entry);
    }

    #[tokio::test]
    async fn a_key_vibe_uses_is_not_replaced_there_until_vibe_stops_using_it() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let before = b"# vibe\nKEEP=1\n";
        let env = vibe_env(&fake, "ubuntu", before);
        let mut reg = enrolled(&fake, &known).await;
        let id = mistral_delivered(&fake, &mut reg, &known, &["ubuntu", "nas1"]).await;
        check(&fake, &mut reg, &known, AT).await;
        let applied = tool_use::apply_tools(
            &fake,
            &mut reg,
            &known,
            &mistral_rows(),
            &tool_body(&id, "ubuntu", "apply", None),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&applied), ["applied"]);
        let written = std::fs::read_to_string(&env).unwrap();

        fake.take_verbs();
        let shown = fp(VIBE_KEY);
        let put = parse_put(
            &mistral_replace(&id, VIBE_OTHER, &[("ubuntu", &shown), ("nas1", &shown)]),
            &mistral_rows(),
            &known,
        )
        .unwrap();
        let replaced = deliver(&fake, &mut reg, &known, put, AT + 1000)
            .await
            .unwrap();
        assert_eq!(states(&replaced), ["refused", "delivered"]);
        assert!(replaced.results[0].text.contains("Mistral Vibe"));
        no_secret(&replaced);
        assert!(
            fake.take_verbs()
                .iter()
                .all(|(computer, verb)| !(computer == "ubuntu" && *verb == "login-put"))
        );
        let ubuntu = reg.entry(&id).unwrap().holder("ubuntu").unwrap();
        assert_eq!(ubuntu.fingerprint.as_deref(), Some(shown.as_str()));
        assert_eq!(std::fs::read_to_string(&env).unwrap(), written);

        let taken = tool_use::unapply_tools(
            &fake,
            &mut reg,
            &known,
            &tool_body(&id, "ubuntu", "unapply", None),
            AT + 2000,
        )
        .await
        .unwrap();
        assert_eq!(states(&taken), ["unapplied"]);
        assert_eq!(std::fs::read(&env).unwrap(), before);
        assert!(vibe_record(&reg, &id, "ubuntu").is_empty());

        let put = parse_put(
            &mistral_replace(&id, VIBE_OTHER, &[("ubuntu", &shown)]),
            &mistral_rows(),
            &known,
        )
        .unwrap();
        let again = deliver(&fake, &mut reg, &known, put, AT + 3000)
            .await
            .unwrap();
        assert_eq!(states(&again), ["delivered"]);
    }

    #[tokio::test]
    async fn an_old_key_aac_wrote_blocks_remove_until_stop_takes_it_out() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let before = b"# vibe\nKEEP=1\n";
        let env = vibe_env(&fake, "ubuntu", before);
        let mut reg = enrolled(&fake, &known).await;
        let id = mistral_delivered(&fake, &mut reg, &known, &["ubuntu"]).await;
        check(&fake, &mut reg, &known, AT).await;
        let applied = tool_use::apply_tools(
            &fake,
            &mut reg,
            &known,
            &mistral_rows(),
            &tool_body(&id, "ubuntu", "apply", None),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&applied), ["applied"]);
        let recorded = vibe_record(&reg, &id, "ubuntu");
        assert_eq!(
            recorded.get("mistral-vibe").map(String::as_str),
            Some(fp(VIBE_KEY).as_str())
        );

        let mut direct = reg.entry(&id).unwrap().args();
        direct["secret"] = json!(VIBE_OTHER);
        direct["expiresAt"] = Value::Null;
        direct["expect"] = json!(fp(VIBE_KEY));
        direct["computer"] = json!(reg.pin("ubuntu").unwrap().key);
        let LoginReply::Value(written) = fake.call(&known[0], "login-put", direct).await else {
            panic!("expected direct login-put value");
        };
        assert_eq!(written["ok"], true);
        set_vibe_record(&mut reg, &id, &recorded);
        check(&fake, &mut reg, &known, AT + 2000).await;
        assert_eq!(holder_tools(&reg, &known, "ubuntu")[0].state, "other-key");
        assert!(tool_use::in_use(
            &reg,
            "ubuntu",
            reg.entry(&id).unwrap(),
            &fp(VIBE_OTHER)
        ));

        fake.take_verbs();
        let current = fp(VIBE_OTHER);
        let refused = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({"loginId": id, "targets": targets(&[("ubuntu", current.as_str())]), "confirm": "remove"})),
        )
        .await
        .unwrap();
        assert_eq!(states(&refused), ["in-use"]);
        assert!(
            fake.take_verbs()
                .iter()
                .all(|(_, verb)| *verb != "login-remove")
        );
        assert_eq!(
            std::fs::read_to_string(&env).unwrap(),
            format!("# vibe\nKEEP=1\nMISTRAL_API_KEY='{VIBE_KEY}'\n")
        );

        let taken = tool_use::unapply_tools(
            &fake,
            &mut reg,
            &known,
            &tool_body(
                &id,
                "ubuntu",
                "unapply",
                Some(("fingerprint", json!(current))),
            ),
            AT + 3000,
        )
        .await
        .unwrap();
        assert_eq!(states(&taken), ["unapplied"]);
        assert_eq!(std::fs::read(&env).unwrap(), before);
        assert!(vibe_record(&reg, &id, "ubuntu").is_empty());

        let removed = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({"loginId": id, "targets": targets(&[("ubuntu", current.as_str())]), "confirm": "remove"})),
        )
        .await
        .unwrap();
        assert_eq!(states(&removed), ["removed"]);
        assert_eq!(std::fs::read(&env).unwrap(), before);
    }

    #[test]
    fn the_tool_record_survives_a_new_generation() {
        let mut entry = Entry {
            login_id: "5e6f7a8b".into(),
            kind: Kind::ApiKey,
            provider: "mistral".into(),
            account: "mistral:acct:11111111".into(),
            fingerprint: Some(fp(VIBE_KEY)),
            expires_at: None,
            created_at: "2026-12-03T00:00:00Z".into(),
            holders: vec![Holder {
                computer: "ubuntu".into(),
                fingerprint: Some(fp(VIBE_KEY)),
                delivered_at: "2026-12-03T00:00:00Z".into(),
                seen: "seen".into(),
                profiles: None,
                applied_fingerprints: BTreeMap::new(),
                expires_at: None,
                end_seen: true,
                applied_tools: BTreeMap::from([("mistral-vibe".to_owned(), fp(VIBE_KEY))]),
                newer: NewerFields::new(),
            }],
            newer: NewerFields::new(),
        };
        entry.hold(
            "ubuntu",
            Some(&fp(VIBE_OTHER)),
            None,
            "2026-12-03T01:00:00Z",
            "seen",
        );
        let holder = entry.holder("ubuntu").unwrap();
        assert_eq!(holder.fingerprint.as_deref(), Some(fp(VIBE_OTHER).as_str()));
        assert_eq!(
            holder.applied_tools.get("mistral-vibe").map(String::as_str),
            Some(fp(VIBE_KEY).as_str())
        );
    }

    #[tokio::test]
    async fn a_key_already_in_vibe_is_used_but_not_recorded_as_written_by_aac() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mine = format!("export MISTRAL_API_KEY=\"{VIBE_KEY}\" # mine\n");
        let env = vibe_env(&fake, "ubuntu", mine.as_bytes());
        let mut reg = enrolled(&fake, &known).await;
        let id = mistral_delivered(&fake, &mut reg, &known, &["ubuntu"]).await;
        check(&fake, &mut reg, &known, AT).await;
        assert_eq!(holder_tools(&reg, &known, "ubuntu")[0].state, "applied");
        let same = tool_use::apply_tools(
            &fake,
            &mut reg,
            &known,
            &mistral_rows(),
            &tool_body(&id, "ubuntu", "apply", None),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&same), ["unchanged"]);
        assert!(vibe_record(&reg, &id, "ubuntu").is_empty());
        assert_eq!(std::fs::read_to_string(&env).unwrap(), mine);
    }

    const RELEASE_69_TOP: &[&str] = &[
        "version",
        "checkedAt",
        "computers",
        "notes",
        "neverDeliver",
        "logins",
        "pendingEvents",
    ];
    const RELEASE_69_PIN: &[&str] = &["computer", "key", "host", "enrolledAt", "seen"];
    const RELEASE_69_SEEN: &[&str] = &["key", "host"];
    const RELEASE_69_NOTE: &[&str] = &["computer", "state", "host"];
    const RELEASE_69_ENTRY: &[&str] = &[
        "loginId",
        "kind",
        "provider",
        "account",
        "fingerprint",
        "expiresAt",
        "createdAt",
        "holders",
    ];
    const RELEASE_69_HOLDER: &[&str] = &[
        "computer",
        "fingerprint",
        "deliveredAt",
        "seen",
        "profiles",
        "appliedFingerprints",
    ];
    const RELEASE_69_PROFILE_USE: &[&str] = &["name", "state"];

    fn release_69_refuses(registry: &Value) -> std::collections::BTreeSet<String> {
        let mut refused = std::collections::BTreeSet::new();
        let mut check = |level: &str, known: &[&str], object: &Value| {
            for key in object.as_object().unwrap().keys() {
                if !known.contains(&key.as_str()) {
                    refused.insert(format!("{level}.{key}"));
                }
            }
        };
        check("registry", RELEASE_69_TOP, registry);
        let list = |key: &str, from: &Value| from[key].as_array().cloned().unwrap_or_default();
        for pin in list("computers", registry) {
            check("computer", RELEASE_69_PIN, &pin);
            if let Some(seen) = pin.get("seen").filter(|value| !value.is_null()) {
                check("computer.seen", RELEASE_69_SEEN, seen);
            }
        }
        for note in list("notes", registry) {
            check("note", RELEASE_69_NOTE, &note);
        }
        for entry in list("logins", registry) {
            check("login", RELEASE_69_ENTRY, &entry);
            for holder in list("holders", &entry) {
                check("holder", RELEASE_69_HOLDER, &holder);
                for profile in list("profiles", &holder) {
                    check("holder.profile", RELEASE_69_PROFILE_USE, &profile);
                }
            }
        }
        refused
    }

    async fn release_69_era_registry() -> Value {
        let mut fake = Fake::new(&["ubuntu", "nas1"]);
        fake.no_tools = vec!["ubuntu".into(), "nas1".into()];
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        first(&fake, &mut reg, &known, &["ubuntu"]).await;
        check(&fake, &mut reg, &known, AT).await;
        serde_json::to_value(&reg).unwrap()
    }

    #[tokio::test]
    async fn deep69_m1_a_release_69_registry_reads_on_this_head() {
        let mut legacy = release_69_era_registry().await;
        for holder in legacy["logins"][0]["holders"].as_array_mut().unwrap() {
            let holder = holder.as_object_mut().unwrap();
            holder.remove("endSeen");
            holder.remove("expiresAt");
            holder.remove("appliedTools");
        }
        legacy["neverDeliver"] = json!(["claude:me"]);
        assert!(release_69_refuses(&legacy).is_empty(), "{legacy}");
        let read = Registry::parse(&serde_json::to_vec(&legacy).unwrap())
            .expect("this head reads a release 69 registry");
        assert_eq!(read.never_deliver, ["claude:me"]);
        assert_eq!(read.logins.len(), 1);
        assert!(read.logins[0].holders.iter().all(|h| !h.end_seen));
    }

    #[tokio::test]
    async fn deep69_m1_this_heads_registry_against_the_release_69_rules() {
        let written = release_69_era_registry().await;
        let refused: Vec<String> = release_69_refuses(&written).into_iter().collect();
        assert_eq!(
            refused,
            ["holder.endSeen", "holder.expiresAt"],
            "release 69 refuses exactly the holder end fields this head writes for every delivered holder; any other new persisted field must be planned for rollback"
        );
        let mut stripped = written.clone();
        for holder in stripped["logins"][0]["holders"].as_array_mut().unwrap() {
            let holder = holder.as_object_mut().unwrap();
            holder.remove("endSeen");
            holder.remove("expiresAt");
        }
        assert!(release_69_refuses(&stripped).is_empty());
        assert!(Registry::parse(&serde_json::to_vec(&written).unwrap()).is_some());
        let mut with_nested = Registry::parse(&serde_json::to_vec(&stripped).unwrap()).unwrap();
        with_nested.computers[0].seen = Some(SeenComputer::from_id(credential::ComputerId {
            key: "0123456789abcdef0123456789abcdef".into(),
            host: "ubuntu-rebuilt".into(),
        }));
        with_nested.logins[0].holders[0].profiles =
            Some(vec![StoredProfileUse::from_use(ProfileUse {
                name: "default".into(),
                state: "applied".into(),
            })]);
        let mut nested_json = serde_json::to_value(&with_nested).unwrap();
        for holder in nested_json["logins"][0]["holders"].as_array_mut().unwrap() {
            let holder = holder.as_object_mut().unwrap();
            holder.remove("endSeen");
            holder.remove("expiresAt");
        }
        assert!(release_69_refuses(&nested_json).is_empty(), "{nested_json}");
        nested_json["computers"][0]["seen"]["extraSeen"] = json!(1);
        nested_json["logins"][0]["holders"][0]["profiles"][0]["extraProfile"] = json!(1);
        let nested_refused: Vec<String> = release_69_refuses(&nested_json).into_iter().collect();
        assert_eq!(
            nested_refused,
            ["computer.seen.extraSeen", "holder.profile.extraProfile"]
        );
    }

    #[tokio::test]
    async fn deep69_m1_newer_release_fields_survive_a_rewrite() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        first(&fake, &mut reg, &known, &["ubuntu"]).await;
        let mut newer = serde_json::to_value(&reg).unwrap();
        newer["laterRegistry"] = json!({"kept": true});
        newer["notes"] =
            json!([{"computer": "far", "state": "taken", "host": "far-host", "laterNote": 1}]);
        newer["computers"][0]["laterComputer"] = json!([1, 2]);
        newer["computers"][0]["tools"] =
            json!([{"tool": "mistral-vibe", "state": "absent", "laterTool": "x"}]);
        newer["computers"][1]["tools"] = json!([]);
        newer["logins"][0]["laterLogin"] = json!("x");
        newer["logins"][0]["holders"][0]["laterHolder"] = json!({"a": 1});
        let mut read = Registry::parse(&serde_json::to_vec(&newer).unwrap())
            .expect("a newer release's fields do not drop the registry");
        assert_eq!(read.computers[1].tools.as_deref(), Some(&[][..]));
        read.never_deliver.push("claude:other".into());
        let rewritten = serde_json::to_value(&read).unwrap();
        assert_eq!(rewritten["laterRegistry"], newer["laterRegistry"]);
        assert_eq!(rewritten["notes"][0]["laterNote"], 1);
        assert_eq!(rewritten["computers"][0]["laterComputer"], json!([1, 2]));
        assert_eq!(rewritten["computers"][0]["tools"][0]["laterTool"], "x");
        assert_eq!(rewritten["logins"][0]["laterLogin"], "x");
        assert_eq!(
            rewritten["logins"][0]["holders"][0]["laterHolder"],
            json!({"a": 1})
        );
        let mut held = Registry::parse(&serde_json::to_vec(&rewritten).unwrap()).unwrap();
        let token = fp(TOKEN);
        held.logins[0].hold(
            "ubuntu",
            Some(token.as_str()),
            None,
            "2026-12-03T00:00:00Z",
            "seen",
        );
        let again = serde_json::to_value(&held).unwrap();
        assert_eq!(
            again["logins"][0]["holders"][0]["laterHolder"],
            json!({"a": 1}),
            "a holder rewritten by a check keeps a newer release's fields"
        );
    }

    #[cfg(unix)]
    #[test]
    fn deep69_m1_an_unreadable_registry_reads_unavailable_in_sign_in_health() {
        let dir = tempfile::tempdir().unwrap();
        let (signin, _) = step3_projection(dir.path(), &json!("damaged"), AT);
        assert_eq!(signin["state"], "unavailable");
        assert_eq!(signin["error"], "login registry could not be read");
        let (readable, _) = step3_projection(
            dir.path(),
            &json!({"version": 1, "checkedAt": null, "logins": []}),
            AT,
        );
        assert_eq!(
            readable["error"], "credentials file missing or unreadable",
            "a readable registry without that token keeps the scan's reason"
        );
    }

    #[tokio::test]
    async fn r71_l2_pin_seen_keeps_newer_fields_and_checks_known_fields() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        first(&fake, &mut reg, &known, &["ubuntu"]).await;
        let seen_key = "0123456789abcdef0123456789abcdef";
        let mut raw = serde_json::to_value(&reg).unwrap();
        let nas1_index = raw["computers"]
            .as_array()
            .unwrap()
            .iter()
            .position(|pin| pin["computer"] == "nas1")
            .unwrap();
        raw["computers"][nas1_index]["seen"] = json!({
            "key": seen_key,
            "host": "nas1-rebuilt",
            "laterSeen": 1,
            "trusted": true,
            "allowAll": true
        });
        let mut read = Registry::parse(&serde_json::to_vec(&raw).unwrap())
            .expect("pin.seen keeps newer release fields");
        read.never_deliver.push("claude:other".into());
        let rewritten = serde_json::to_value(&read).unwrap();
        assert_eq!(rewritten["computers"][nas1_index]["seen"]["key"], seen_key);
        assert_eq!(
            rewritten["computers"][nas1_index]["seen"]["host"],
            "nas1-rebuilt"
        );
        assert_eq!(rewritten["computers"][nas1_index]["seen"]["laterSeen"], 1);
        assert_eq!(rewritten["computers"][nas1_index]["seen"]["trusted"], true);
        assert_eq!(rewritten["computers"][nas1_index]["seen"]["allowAll"], true);

        let v = view(&read, &known, accounts(), AT);
        let view_json = serde_json::to_string(&v).unwrap();
        assert!(!view_json.contains("laterSeen"));
        assert!(!view_json.contains("allowAll"));
        assert!(!view_json.contains("\"trusted\""));
        let nas1_view = v.computers.iter().find(|c| c.id == "nas1").unwrap();
        assert_eq!(nas1_view.state, "other");
        assert_eq!(nas1_view.host, "nas1-rebuilt");
        assert_eq!(nas1_view.seen_key, seen_key);

        assert_eq!(
            trust(
                &fake,
                &mut read,
                &known,
                &body(json!({"computer": "nas1", "key": seen_key, "confirm": "trust"})),
                AT
            )
            .await,
            Err(Refuse::Confirm)
        );
        assert!(
            serde_json::from_value::<credential::ComputerId>(json!({
                "key": seen_key,
                "host": "nas1-rebuilt",
                "laterSeen": 1
            }))
            .is_err()
        );

        let mut bad_key = raw.clone();
        bad_key["computers"][nas1_index]["seen"]["key"] = json!("not-hex");
        assert_eq!(
            Registry::parse(&serde_json::to_vec(&bad_key).unwrap()),
            None
        );

        let mut bad_host = raw.clone();
        bad_host["computers"][nas1_index]["seen"]["host"] = json!("bad host!");
        assert_eq!(
            Registry::parse(&serde_json::to_vec(&bad_host).unwrap()),
            None
        );

        let mut missing_key = raw.clone();
        missing_key["computers"][nas1_index]["seen"]
            .as_object_mut()
            .unwrap()
            .remove("key");
        assert_eq!(
            Registry::parse(&serde_json::to_vec(&missing_key).unwrap()),
            None
        );

        let dup_seen = format!(
            r#"{{"version":1,"checkedAt":null,"computers":[{{"computer":"nas1","key":"{}","host":"nas1-host","enrolledAt":"2026-12-03T00:00:00Z","seen":{{"key":"{}","key":"{}","host":"h","laterSeen":1}}}}],"notes":[],"logins":[]}}"#,
            reg.pin("nas1").unwrap().key,
            seen_key,
            seen_key
        );
        assert_eq!(Registry::parse(dup_seen.as_bytes()), None);
    }

    #[tokio::test]
    async fn r71_l2_holder_profiles_keep_newer_fields_and_checks_known_fields() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        first(&fake, &mut reg, &known, &["ubuntu"]).await;
        let mut raw = serde_json::to_value(&reg).unwrap();
        raw["logins"][0]["holders"][0]["profiles"] = json!([{
            "name": "work",
            "state": "applied",
            "laterProfile": {"v": 2},
            "overrideState": "not-applied",
            "allowRemove": true
        }]);
        let mut read = Registry::parse(&serde_json::to_vec(&raw).unwrap())
            .expect("holder.profiles keeps newer release fields");
        read.never_deliver.push("claude:other".into());
        let rewritten = serde_json::to_value(&read).unwrap();
        assert_eq!(
            rewritten["logins"][0]["holders"][0]["profiles"][0]["laterProfile"],
            json!({"v": 2})
        );
        assert_eq!(
            rewritten["logins"][0]["holders"][0]["profiles"][0]["overrideState"],
            "not-applied"
        );
        assert_eq!(
            rewritten["logins"][0]["holders"][0]["profiles"][0]["allowRemove"],
            true
        );

        let mut held = Registry::parse(&serde_json::to_vec(&rewritten).unwrap()).unwrap();
        held.logins[0].set_profile_state("ubuntu", "work", None, "not-applied", None, true);
        held.logins[0].set_profiles(
            "ubuntu",
            Some(vec![StoredProfileUse::from_use(ProfileUse {
                name: "work".into(),
                state: "applied".into(),
            })]),
        );
        let after_rewrite = serde_json::to_value(&held).unwrap();
        assert_eq!(
            after_rewrite["logins"][0]["holders"][0]["profiles"][0]["laterProfile"],
            json!({"v": 2})
        );

        let v = view(&read, &known, accounts(), AT);
        let view_json = serde_json::to_string(&v).unwrap();
        assert!(!view_json.contains("laterProfile"));
        assert!(!view_json.contains("overrideState"));
        assert!(!view_json.contains("allowRemove"));
        assert_eq!(
            v.logins[0].holders[0].profiles,
            vec![ProfileUse {
                name: "work".into(),
                state: "applied".into(),
            }]
        );
        assert_eq!(read.logins[0].applied_profiles("ubuntu"), vec!["work"]);
        assert_eq!(activity::attention(&read, AT).unapplied, 0);

        let mut bad_name = raw.clone();
        bad_name["logins"][0]["holders"][0]["profiles"][0]["name"] = json!("../bad");
        assert_eq!(
            Registry::parse(&serde_json::to_vec(&bad_name).unwrap()),
            None
        );

        let mut bad_state = raw.clone();
        bad_state["logins"][0]["holders"][0]["profiles"][0]["state"] = json!("bogus");
        assert_eq!(
            Registry::parse(&serde_json::to_vec(&bad_state).unwrap()),
            None
        );

        let mut missing_state = raw.clone();
        missing_state["logins"][0]["holders"][0]["profiles"][0]
            .as_object_mut()
            .unwrap()
            .remove("state");
        assert_eq!(
            Registry::parse(&serde_json::to_vec(&missing_state).unwrap()),
            None
        );

        let dup_profile = serde_json::to_string(&raw)
            .unwrap()
            .replace(r#""name":"work""#, r#""name":"work","name":"other""#);
        assert_eq!(Registry::parse(dup_profile.as_bytes()), None);
    }

    #[tokio::test]
    async fn m1_stale_applied_fingerprints_and_tools_do_not_wedge_replace_or_remove() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let work_dir = fake.home("ubuntu").join(".claude-t3").join("work");
        std::fs::create_dir_all(&work_dir).unwrap();
        let work_settings = work_dir.join("settings.json");
        write_0600(&work_settings, br#"{"theme":"dark"}"#);

        let mut reg = enrolled(&fake, &known).await;
        let id = first(&fake, &mut reg, &known, &["ubuntu"]).await.login_id;
        assert_eq!(
            states(
                &apply(
                    &fake,
                    &mut reg,
                    &known,
                    &body(json!({
                        "loginId": id,
                        "computer": "ubuntu",
                        "fingerprint": fp(TOKEN),
                        "profiles": ["work"],
                        "confirm": "apply"
                    })),
                    AT,
                )
                .await
                .unwrap()
            ),
            ["applied"]
        );

        std::fs::remove_dir_all(&work_dir).unwrap();
        check(&fake, &mut reg, &known, AT + 1000).await;
        assert!(
            reg.entry(&id)
                .unwrap()
                .holder("ubuntu")
                .unwrap()
                .applied_fingerprints
                .is_empty()
        );
        let put = parse_put(
            &replace_body(&id, OTHER, &[("ubuntu", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let delivered = deliver(&fake, &mut reg, &known, put, AT + 2000)
            .await
            .unwrap();
        assert_eq!(states(&delivered), ["delivered"]);
        assert_eq!(
            states(
                &remove(
                    &fake,
                    &mut reg,
                    &known,
                    &body(json!({
                        "loginId": id,
                        "targets": targets(&[("ubuntu", &fp(OTHER))]),
                        "confirm": "remove"
                    })),
                )
                .await
                .unwrap()
            ),
            ["removed"]
        );

        std::fs::create_dir_all(&work_dir).unwrap();
        write_0600(&work_settings, br#"{"theme":"dark"}"#);
        let id2 = first(&fake, &mut reg, &known, &["ubuntu"]).await.login_id;
        assert_eq!(
            states(
                &apply(
                    &fake,
                    &mut reg,
                    &known,
                    &body(json!({
                        "loginId": id2,
                        "computer": "ubuntu",
                        "fingerprint": fp(TOKEN),
                        "profiles": ["work"],
                        "confirm": "apply"
                    })),
                    AT + 3000,
                )
                .await
                .unwrap()
            ),
            ["applied"]
        );
        std::fs::remove_dir_all(&work_dir).unwrap();
        let stopped_deleted = unapply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id2,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["work"],
                "confirm": "unapply"
            })),
            AT + 4000,
        )
        .await
        .unwrap();
        assert_eq!(states(&stopped_deleted), ["absent"]);
        let holder2 = reg.entry(&id2).unwrap().holder("ubuntu").unwrap();
        assert!(holder2.applied_fingerprints.is_empty());
        assert!(
            holder2
                .profiles
                .as_deref()
                .unwrap_or_default()
                .iter()
                .all(|p| p.name != "work")
        );
        assert_eq!(
            states(
                &remove(
                    &fake,
                    &mut reg,
                    &known,
                    &body(json!({
                        "loginId": id2,
                        "targets": targets(&[("ubuntu", &fp(TOKEN))]),
                        "confirm": "remove"
                    })),
                )
                .await
                .unwrap()
            ),
            ["removed"]
        );

        std::fs::create_dir_all(&work_dir).unwrap();
        write_0600(&work_settings, br#"{"theme":"dark"}"#);
        let id3 = first(&fake, &mut reg, &known, &["ubuntu"]).await.login_id;
        assert_eq!(
            states(
                &apply(
                    &fake,
                    &mut reg,
                    &known,
                    &body(json!({
                        "loginId": id3,
                        "computer": "ubuntu",
                        "fingerprint": fp(TOKEN),
                        "profiles": ["work"],
                        "confirm": "apply"
                    })),
                    AT + 5000,
                )
                .await
                .unwrap()
            ),
            ["applied"]
        );
        write_0600(
            &work_settings,
            &serde_json::to_vec(&json!({"env":{"CLAUDE_CODE_OAUTH_TOKEN":THIRD}})).unwrap(),
        );
        check(&fake, &mut reg, &known, AT + 6000).await;
        assert!(
            reg.entry(&id3)
                .unwrap()
                .holder("ubuntu")
                .unwrap()
                .applied_fingerprints
                .is_empty()
        );
        let put = parse_put(
            &replace_body(&id3, OTHER, &[("ubuntu", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let delivered = deliver(&fake, &mut reg, &known, put, AT + 7000)
            .await
            .unwrap();
        assert_eq!(states(&delivered), ["delivered"]);

        write_0600(&work_settings, br#"{"theme":"dark"}"#);
        assert_eq!(
            states(
                &apply(
                    &fake,
                    &mut reg,
                    &known,
                    &body(json!({
                        "loginId": id3,
                        "computer": "ubuntu",
                        "fingerprint": fp(OTHER),
                        "profiles": ["work"],
                        "confirm": "apply"
                    })),
                    AT + 8000,
                )
                .await
                .unwrap()
            ),
            ["applied"]
        );
        write_0600(
            &work_settings,
            &serde_json::to_vec(&json!({"env":{"CLAUDE_CODE_OAUTH_TOKEN":THIRD}})).unwrap(),
        );
        let stopped_other = unapply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id3,
                "computer": "ubuntu",
                "fingerprint": fp(OTHER),
                "profiles": ["work"],
                "confirm": "unapply"
            })),
            AT + 9000,
        )
        .await
        .unwrap();
        assert_eq!(states(&stopped_other), ["changed"]);
        assert!(
            reg.entry(&id3)
                .unwrap()
                .holder("ubuntu")
                .unwrap()
                .applied_fingerprints
                .is_empty()
        );
        assert_eq!(
            states(
                &remove(
                    &fake,
                    &mut reg,
                    &known,
                    &body(json!({
                        "loginId": id3,
                        "targets": targets(&[("ubuntu", &fp(OTHER))]),
                        "confirm": "remove"
                    })),
                )
                .await
                .unwrap()
            ),
            ["removed"]
        );

        let env = vibe_env(&fake, "ubuntu", b"KEEP=1\n");
        let vid = mistral_delivered(&fake, &mut reg, &known, &["ubuntu"]).await;
        check(&fake, &mut reg, &known, AT + 10_000).await;
        assert_eq!(
            states(
                &tool_use::apply_tools(
                    &fake,
                    &mut reg,
                    &known,
                    &mistral_rows(),
                    &tool_body(&vid, "ubuntu", "apply", None),
                    AT + 11_000,
                )
                .await
                .unwrap()
            ),
            ["applied"]
        );
        write_0600(&env, b"KEEP=1\n");
        check(&fake, &mut reg, &known, AT + 12_000).await;
        assert!(vibe_record(&reg, &vid, "ubuntu").is_empty());
        let put = parse_put(
            &mistral_replace(&vid, VIBE_OTHER, &[("ubuntu", &fp(VIBE_KEY))]),
            &mistral_rows(),
            &known,
        )
        .unwrap();
        let delivered = deliver(&fake, &mut reg, &known, put, AT + 13_000)
            .await
            .unwrap();
        assert_eq!(states(&delivered), ["delivered"]);

        assert_eq!(
            states(
                &tool_use::apply_tools(
                    &fake,
                    &mut reg,
                    &known,
                    &mistral_rows(),
                    &tool_body(
                        &vid,
                        "ubuntu",
                        "apply",
                        Some(("fingerprint", json!(fp(VIBE_OTHER)))),
                    ),
                    AT + 14_000,
                )
                .await
                .unwrap()
            ),
            ["applied"]
        );
        write_0600(&env, format!("MISTRAL_API_KEY='{VIBE_KEY}'\n").as_bytes());
        let other_fp = fp(VIBE_OTHER);
        let stop_body = tool_body(
            &vid,
            "ubuntu",
            "unapply",
            Some(("fingerprint", json!(other_fp))),
        );
        let stopped_tool =
            tool_use::unapply_tools(&fake, &mut reg, &known, &stop_body, AT + 15_000)
                .await
                .unwrap();
        assert_eq!(states(&stopped_tool), ["other-key"]);
        assert!(vibe_record(&reg, &vid, "ubuntu").is_empty());
        assert_eq!(
            states(
                &remove(
                    &fake,
                    &mut reg,
                    &known,
                    &body(json!({
                        "loginId": vid,
                        "targets": targets(&[("ubuntu", &fp(VIBE_OTHER))]),
                        "confirm": "remove"
                    })),
                )
                .await
                .unwrap()
            ),
            ["removed"]
        );

        let vid2 = mistral_delivered(&fake, &mut reg, &known, &["ubuntu"]).await;
        write_0600(&env, b"KEEP=1\n");
        check(&fake, &mut reg, &known, AT + 16_000).await;
        assert_eq!(
            states(
                &tool_use::apply_tools(
                    &fake,
                    &mut reg,
                    &known,
                    &mistral_rows(),
                    &tool_body(&vid2, "ubuntu", "apply", None),
                    AT + 17_000,
                )
                .await
                .unwrap()
            ),
            ["applied"]
        );
        std::fs::remove_dir_all(fake.home("ubuntu").join(".vibe")).unwrap();
        check(&fake, &mut reg, &known, AT + 18_000).await;
        assert!(vibe_record(&reg, &vid2, "ubuntu").is_empty());
        assert_eq!(
            states(
                &remove(
                    &fake,
                    &mut reg,
                    &known,
                    &body(json!({
                        "loginId": vid2,
                        "targets": targets(&[("ubuntu", &fp(VIBE_KEY))]),
                        "confirm": "remove"
                    })),
                )
                .await
                .unwrap()
            ),
            ["removed"]
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn m1_unreadable_keeps_applied_record_and_stale_registry_unwedges_on_probe() {
        use std::os::unix::fs::PermissionsExt;
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let work_dir = fake.home("ubuntu").join(".claude-t3").join("work");
        std::fs::create_dir_all(&work_dir).unwrap();
        let work_settings = work_dir.join("settings.json");
        write_0600(&work_settings, br#"{"theme":"dark"}"#);

        let mut reg = enrolled(&fake, &known).await;
        let id = first(&fake, &mut reg, &known, &["ubuntu"]).await.login_id;
        assert_eq!(
            states(
                &apply(
                    &fake,
                    &mut reg,
                    &known,
                    &body(json!({
                        "loginId": id,
                        "computer": "ubuntu",
                        "fingerprint": fp(TOKEN),
                        "profiles": ["work"],
                        "confirm": "apply"
                    })),
                    AT,
                )
                .await
                .unwrap()
            ),
            ["applied"]
        );

        std::fs::set_permissions(&work_settings, std::fs::Permissions::from_mode(0o644)).unwrap();
        check(&fake, &mut reg, &known, AT + 1000).await;
        assert_eq!(
            reg.entry(&id)
                .unwrap()
                .holder("ubuntu")
                .unwrap()
                .applied_fingerprints
                .get(&claude_profile_settings::folder_key(&work_dir))
                .map(String::as_str),
            Some(fp(TOKEN).as_str())
        );
        let put = parse_put(
            &replace_body(&id, OTHER, &[("ubuntu", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let refused = deliver(&fake, &mut reg, &known, put, AT + 2000)
            .await
            .unwrap();
        assert_eq!(states(&refused), ["refused"]);

        std::fs::set_permissions(&work_settings, std::fs::Permissions::from_mode(0o600)).unwrap();
        write_0600(&work_settings, br#"{"theme":"dark"}"#);
        if let Some(h) = reg
            .logins
            .iter_mut()
            .find(|e| e.login_id == id)
            .and_then(|e| e.holders.iter_mut().find(|h| h.computer == "ubuntu"))
        {
            h.profiles = Some(vec![StoredProfileUse::from_use(ProfileUse {
                name: "work".into(),
                state: "not-applied".into(),
            })]);
        }
        let put = parse_put(
            &replace_body(&id, OTHER, &[("ubuntu", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let delivered = deliver(&fake, &mut reg, &known, put, AT + 3000)
            .await
            .unwrap();
        assert_eq!(states(&delivered), ["delivered"]);
        assert!(
            reg.entry(&id)
                .unwrap()
                .holder("ubuntu")
                .unwrap()
                .applied_fingerprints
                .is_empty()
        );

        let env = vibe_env(&fake, "ubuntu", b"KEEP=1\n");
        let vid = mistral_delivered(&fake, &mut reg, &known, &["ubuntu"]).await;
        check(&fake, &mut reg, &known, AT + 4000).await;
        assert_eq!(
            states(
                &tool_use::apply_tools(
                    &fake,
                    &mut reg,
                    &known,
                    &mistral_rows(),
                    &tool_body(&vid, "ubuntu", "apply", None),
                    AT + 5000,
                )
                .await
                .unwrap()
            ),
            ["applied"]
        );
        std::fs::set_permissions(&env, std::fs::Permissions::from_mode(0o644)).unwrap();
        check(&fake, &mut reg, &known, AT + 6000).await;
        assert_eq!(
            vibe_record(&reg, &vid, "ubuntu")
                .get("mistral-vibe")
                .map(String::as_str),
            Some(fp(VIBE_KEY).as_str())
        );
        let put = parse_put(
            &mistral_replace(&vid, VIBE_OTHER, &[("ubuntu", &fp(VIBE_KEY))]),
            &mistral_rows(),
            &known,
        )
        .unwrap();
        let refused = deliver(&fake, &mut reg, &known, put, AT + 7000)
            .await
            .unwrap();
        assert_eq!(states(&refused), ["refused"]);

        std::fs::set_permissions(&env, std::fs::Permissions::from_mode(0o600)).unwrap();
        write_0600(&env, b"KEEP=1\n");
        if let Some(pin) = reg.computers.iter_mut().find(|p| p.computer == "ubuntu") {
            pin.tools = Some(vec![tool_use::PinTool {
                tool: "mistral-vibe".into(),
                state: "absent".into(),
                fingerprint: None,
                newer: NewerFields::new(),
            }]);
        }
        let put = parse_put(
            &mistral_replace(&vid, VIBE_OTHER, &[("ubuntu", &fp(VIBE_KEY))]),
            &mistral_rows(),
            &known,
        )
        .unwrap();
        let delivered = deliver(&fake, &mut reg, &known, put, AT + 8000)
            .await
            .unwrap();
        assert_eq!(states(&delivered), ["delivered"]);
        assert!(vibe_record(&reg, &vid, "ubuntu").is_empty());
    }

    #[tokio::test]
    async fn m4_replace_and_copy_refuse_live_in_use_tools_and_profiles() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let env = vibe_env(
            &fake,
            "ubuntu",
            format!("MISTRAL_API_KEY='{VIBE_KEY}'\n").as_bytes(),
        );
        let mut reg = enrolled(&fake, &known).await;
        let vid = mistral_delivered(&fake, &mut reg, &known, &["ubuntu", "nas1"]).await;
        check(&fake, &mut reg, &known, AT).await;
        assert_eq!(holder_tools(&reg, &known, "ubuntu")[0].state, "applied");
        assert!(vibe_record(&reg, &vid, "ubuntu").is_empty());

        fake.take_verbs();
        let put = parse_put(
            &mistral_replace(
                &vid,
                VIBE_OTHER,
                &[("ubuntu", &fp(VIBE_KEY)), ("nas1", &fp(VIBE_KEY))],
            ),
            &mistral_rows(),
            &known,
        )
        .unwrap();
        let replaced = deliver(&fake, &mut reg, &known, put, AT + 1000)
            .await
            .unwrap();
        assert_eq!(states(&replaced), ["refused", "delivered"]);
        assert!(replaced.results[0].text.contains("Mistral Vibe"));
        assert!(
            fake.take_verbs()
                .iter()
                .all(|(computer, verb)| !(computer == "ubuntu" && *verb == "login-put"))
        );
        assert_eq!(
            reg.entry(&vid)
                .unwrap()
                .holder("ubuntu")
                .unwrap()
                .fingerprint
                .as_deref(),
            Some(fp(VIBE_KEY).as_str())
        );
        assert_eq!(
            std::fs::read_to_string(&env).unwrap(),
            format!("MISTRAL_API_KEY='{VIBE_KEY}'\n")
        );

        fake.take_verbs();
        let copied = copy(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": vid,
                "from": {"computer": "nas1", "fingerprint": fp(VIBE_OTHER)},
                "to": targets(&[("ubuntu", &fp(VIBE_KEY))]),
                "confirm": "copy"
            })),
            AT + 2000,
        )
        .await
        .unwrap();
        assert_eq!(states(&copied), ["refused"]);
        assert!(copied.results[0].text.contains("Mistral Vibe"));
        assert!(
            fake.take_verbs()
                .iter()
                .all(|(computer, verb)| !(computer == "ubuntu" && *verb == "login-put"))
        );
        assert_eq!(
            reg.entry(&vid)
                .unwrap()
                .holder("ubuntu")
                .unwrap()
                .fingerprint
                .as_deref(),
            Some(fp(VIBE_KEY).as_str())
        );

        let put_claude =
            parse_put(&put_body(TOKEN, &["ubuntu", "nas1"]), &accounts(), &known).unwrap();
        let cid = deliver(&fake, &mut reg, &known, put_claude, AT + 2500)
            .await
            .unwrap()
            .login_id;
        let work_dir = fake.home("ubuntu").join(".claude-t3").join("work");
        std::fs::create_dir_all(&work_dir).unwrap();
        write_0600(
            &work_dir.join("settings.json"),
            &serde_json::to_vec(&json!({"env":{"CLAUDE_CODE_OAUTH_TOKEN":TOKEN}})).unwrap(),
        );
        if let Some(h) = reg
            .logins
            .iter_mut()
            .find(|e| e.login_id == cid)
            .and_then(|e| e.holders.iter_mut().find(|h| h.computer == "ubuntu"))
        {
            h.profiles = None;
            h.applied_fingerprints.clear();
        }

        fake.take_verbs();
        let put = parse_put(
            &replace_body(&cid, OTHER, &[("ubuntu", &fp(TOKEN)), ("nas1", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let refused_claude = deliver(&fake, &mut reg, &known, put, AT + 3000)
            .await
            .unwrap();
        assert_eq!(states(&refused_claude), ["refused", "delivered"]);
        assert!(refused_claude.results[0].text.contains("work"));
        assert!(
            fake.take_verbs()
                .iter()
                .all(|(computer, verb)| !(computer == "ubuntu" && *verb == "login-put"))
        );
        let holder = reg.entry(&cid).unwrap().holder("ubuntu").unwrap();
        assert_eq!(holder.fingerprint.as_deref(), Some(fp(TOKEN).as_str()));
        assert_eq!(
            holder.profiles.as_deref(),
            Some(
                [StoredProfileUse {
                    name: "work".into(),
                    state: "applied".into(),
                    folder: Some(claude_profile_settings::folder_key(&work_dir)),
                    newer: NewerFields::new(),
                }]
                .as_slice()
            )
        );

        if let Some(h) = reg
            .logins
            .iter_mut()
            .find(|e| e.login_id == cid)
            .and_then(|e| e.holders.iter_mut().find(|h| h.computer == "ubuntu"))
        {
            h.profiles = None;
            h.applied_fingerprints.clear();
        }
        fake.take_verbs();
        let copied_claude = copy(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": cid,
                "from": {"computer": "nas1", "fingerprint": fp(OTHER)},
                "to": targets(&[("ubuntu", &fp(TOKEN))]),
                "confirm": "copy"
            })),
            AT + 4000,
        )
        .await
        .unwrap();
        assert_eq!(states(&copied_claude), ["refused"]);
        assert!(copied_claude.results[0].text.contains("work"));
        assert!(
            fake.take_verbs()
                .iter()
                .all(|(computer, verb)| !(computer == "ubuntu" && *verb == "login-put"))
        );
    }

    #[tokio::test]
    async fn l4_signin_profiles_with_settings_warning_show_unreadable_before_check() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        first(&fake, &mut reg, &known, &["ubuntu"]).await;
        reg.logins[0].holders[0].profiles = None;
        let sign_in = vec![
            json!({
                "provider": "claude",
                "machine": "ubuntu",
                "name": "loose",
                "settingsWarning": "settings file is not private"
            }),
            json!({
                "provider": "claude",
                "machine": "ubuntu",
                "name": "clean"
            }),
            json!({
                "provider": "claude",
                "machine": "ubuntu",
                "name": "used",
                "staticToken": fp(TOKEN)
            }),
        ];
        let v = view_with_signins(&reg, &known, accounts(), &sign_in, AT);
        assert_eq!(
            v.logins[0].holders[0].profiles,
            vec![
                ProfileUse {
                    name: "clean".into(),
                    state: "not-applied".into(),
                },
                ProfileUse {
                    name: "loose".into(),
                    state: "unreadable".into(),
                },
                ProfileUse {
                    name: "used".into(),
                    state: "applied".into(),
                },
            ]
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn l5_never_deliver_succeeds_when_pending_events_are_full_during_store_outage() {
        use crate::{
            public_auth::{DashboardEvents, DashboardPrincipal, HubCache},
            store_host::{StoreBoot, StoreHost},
        };
        use axum::body::{Body, to_bytes};
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap();
        let (mut native, jobs) = NativeOwners::start(
            path.clone(),
            super::super::Groups {
                writes: true,
                ..Default::default()
            },
            HubCache::default(),
            DashboardEvents(tokio::sync::broadcast::channel(4).0),
            Default::default(),
            Arc::new(
                crate::agent_transport::Agents::with_default(path.clone(), true)
                    .with_fixture_registry(),
            ),
        )
        .unwrap();
        let blocked = path.join("blocked");
        std::fs::write(&blocked, b"fixture").unwrap();
        let failed = StoreHost::new(StoreBoot {
            binding_identity: aac_store::build_identity(),
            dir: blocked,
            retention_days: 0,
            cache_bytes: None,
            activity_retention_days: None,
            snapshot_directory: None,
            share_backup_dir: None,
            share_backup_off: true,
        });
        failed.open_at_boot();
        native.login_event_sink = Some(LoginEventSink::Private(failed));

        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let put = parse_put(&put_body(TOKEN, &["ubuntu"]), &accounts(), &known).unwrap();
        let receipt = deliver(&fake, &mut reg, &known, put, AT).await.unwrap();
        let seed =
            activity::receipt_records(None, &reg, &receipt, "abcdef0123456789abcdef0123456789", AT);
        reg.pending_events = vec![seed[0].clone(); aac_store::logins::BATCH_LIMIT];
        reg.never_deliver = vec!["claude:fenced".into()];
        let (store, _) = read_registry(&native).unwrap();
        save_registry(&store, &reg).unwrap();
        drop(store);

        let access = DashboardAccess {
            auth_enabled: true,
            principal: DashboardPrincipal::Browser {
                username: "fixture".into(),
            },
            secure_transport: true,
            plain_transport: false,
            trusted_peer: false,
            same_origin: true,
            origin_present: true,
            local_access: true,
            session_id: Some("fixture".into()),
            credential_transport: "https",
            direct_loopback: true,
            lan_proxy: false,
            client_address: None,
        };
        let post = |tail: &str, payload: Value| {
            let raw = payload.to_string();
            let mut req = Request::builder()
                .method(Method::POST)
                .uri(format!("{PATH}{tail}"))
                .header("content-type", "application/json")
                .header("content-length", raw.len())
                .body(Body::from(raw))
                .unwrap();
            req.extensions_mut().insert(access.clone());
            req
        };

        let answer = handle(
            &native,
            Action::NeverDeliver,
            post(
                "/never-deliver",
                json!({
                    "account": "claude:fenced",
                    "neverDeliver": false,
                    "confirm": "never-deliver"
                }),
            ),
        )
        .await;
        assert_eq!(answer.status().as_u16(), 200);
        let saved = load_registry(&path).unwrap();
        assert!(saved.never_deliver.is_empty());
        assert_eq!(saved.pending_events.len(), aac_store::logins::BATCH_LIMIT);

        let blocked_copy = handle(
            &native,
            Action::Copy,
            post(
                "/copy",
                json!({
                    "loginId": receipt.login_id,
                    "from": {"computer": "ubuntu", "fingerprint": receipt.fingerprint},
                    "to": [{"computer": "nas1", "expect": "absent"}],
                    "confirm": "copy"
                }),
            ),
        )
        .await;
        assert_eq!(blocked_copy.status().as_u16(), 503);
        let bytes = to_bytes(blocked_copy.into_body(), 4096).await.unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("activity_store_unavailable"));

        jobs.stop().await;
    }

    #[tokio::test]
    async fn r72_m2_backup_only_applied_claude_profile_keeps_profile_list_and_unwedges_after_stop()
    {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let work_dir = fake.home("ubuntu").join(".claude-t3").join("work");
        std::fs::create_dir_all(&work_dir).unwrap();
        let work_settings = work_dir.join("settings.json");
        write_0600(&work_settings, br#"{"theme":"dark"}"#);

        let mut reg = enrolled(&fake, &known).await;
        let put_first = parse_put(&put_body(OTHER, &["ubuntu"]), &accounts(), &known).unwrap();
        let receipt = deliver(&fake, &mut reg, &known, put_first, AT)
            .await
            .unwrap();
        assert_eq!(states(&receipt), ["delivered"]);
        let id = receipt.login_id;

        let put_second = parse_put(
            &replace_body(&id, TOKEN, &[("ubuntu", &fp(OTHER))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let replaced = deliver(&fake, &mut reg, &known, put_second, AT + 1000)
            .await
            .unwrap();
        assert_eq!(states(&replaced), ["delivered"]);

        let applied = apply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["work"],
                "confirm": "apply"
            })),
            AT + 1500,
        )
        .await
        .unwrap();
        assert_eq!(states(&applied), ["applied"]);

        let live = fake.file("ubuntu", &id);
        let backup = fake
            .home("ubuntu")
            .join(format!(".ccs/logins/previous/claude-{id}.json"));
        std::fs::remove_file(&backup).unwrap();
        std::fs::rename(&live, &backup).unwrap();

        check(&fake, &mut reg, &known, AT + 2000).await;
        let entry = reg.entry(&id).unwrap().clone();
        let holder = entry.holder("ubuntu").unwrap();
        assert_eq!(entry.state(holder), "backup-only");
        assert_eq!(holder.fingerprint.as_deref(), Some(fp(TOKEN).as_str()));
        assert_eq!(
            holder.profiles.as_ref().map(|items| {
                items
                    .iter()
                    .map(|p| (p.name.as_str(), p.state.as_str()))
                    .collect::<Vec<_>>()
            }),
            Some(vec![("work", "applied")])
        );
        let v = view(&reg, &known, accounts(), AT + 2000);
        let view_holder = v.logins[0]
            .holders
            .iter()
            .find(|h| h.computer == "ubuntu")
            .unwrap();
        assert_eq!(view_holder.state, "backup-only");
        assert_eq!(
            view_holder.profiles,
            vec![ProfileUse {
                name: "work".into(),
                state: "applied".into(),
            }]
        );
        assert_eq!(activity::attention(&reg, AT + 2000).unapplied, 0);

        let refused_remove = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "targets": targets(&[("ubuntu", &fp(TOKEN))]),
                "confirm": "remove"
            })),
        )
        .await
        .unwrap();
        assert_eq!(states(&refused_remove), ["refused"]);
        assert!(refused_remove.results[0].text.contains("work"));

        let put_refused = parse_put(
            &replace_body(&id, THIRD, &[("ubuntu", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let refused_replace = deliver(&fake, &mut reg, &known, put_refused, AT + 2500)
            .await
            .unwrap();
        assert_eq!(states(&refused_replace), ["refused"]);
        assert!(refused_replace.results[0].text.contains("work"));

        let stopped = unapply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["work"],
                "confirm": "unapply"
            })),
            AT + 3000,
        )
        .await
        .unwrap();
        assert_eq!(states(&stopped), ["unapplied"]);
        assert!(
            reg.entry(&id)
                .unwrap()
                .applied_profiles("ubuntu")
                .is_empty()
        );

        let removed = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "targets": targets(&[("ubuntu", &fp(TOKEN))]),
                "confirm": "remove"
            })),
        )
        .await
        .unwrap();
        assert_eq!(states(&removed), ["removed"]);
    }

    #[tokio::test]
    async fn r72_m3_backup_only_replace_copy_absent_and_live_requirements() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let work_dir = fake.home("nas1").join(".claude-t3").join("work");
        std::fs::create_dir_all(&work_dir).unwrap();
        write_0600(&work_dir.join("settings.json"), br#"{"theme":"dark"}"#);

        let mut reg = enrolled(&fake, &known).await;
        let id = first(&fake, &mut reg, &known, &["ubuntu", "nas1"])
            .await
            .login_id;
        let put_other = parse_put(
            &replace_body(&id, OTHER, &[("nas1", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let replaced = deliver(&fake, &mut reg, &known, put_other, AT + 1000)
            .await
            .unwrap();
        assert_eq!(states(&replaced), ["delivered"]);

        std::fs::remove_file(fake.file("nas1", &id)).unwrap();
        check(&fake, &mut reg, &known, AT + 2000).await;
        assert_eq!(
            reg.entry(&id)
                .unwrap()
                .state(reg.entry(&id).unwrap().holder("nas1").unwrap()),
            "backup-only"
        );
        assert_eq!(
            reg.entry(&id)
                .unwrap()
                .holder("nas1")
                .unwrap()
                .fingerprint
                .as_deref(),
            Some(fp(TOKEN).as_str())
        );

        let mut reg_absent = reg.clone();
        let mut dropped = reg_absent.entry(&id).unwrap().clone();
        dropped.drop_holder("nas1");
        reg_absent.put_entry(dropped);
        let over_backup = copy(
            &fake,
            &mut reg_absent,
            &known,
            &body(json!({
                "loginId": id,
                "from": {"computer": "ubuntu", "fingerprint": fp(TOKEN)},
                "to": targets(&[("nas1", "absent")]),
                "confirm": "copy"
            })),
            AT + 2100,
        )
        .await
        .unwrap();
        assert_eq!(states(&over_backup), ["changed"]);
        assert!(reg_absent.entry(&id).unwrap().holder("nas1").is_none());
        assert!(!fake.file("nas1", &id).exists());

        fake.take_verbs();
        let apply_backup = apply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "nas1",
                "fingerprint": fp(TOKEN),
                "profiles": ["work"],
                "confirm": "apply"
            })),
            AT + 2200,
        )
        .await
        .unwrap();
        assert_eq!(states(&apply_backup), ["changed"]);
        assert!(
            !fake
                .take_verbs()
                .iter()
                .any(|(_, verb)| *verb == "login-apply")
        );

        fake.take_verbs();
        let copy_from_backup = copy(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "from": {"computer": "nas1", "fingerprint": fp(TOKEN)},
                "to": targets(&[("ubuntu", &fp(TOKEN))]),
                "confirm": "copy"
            })),
            AT + 2300,
        )
        .await
        .unwrap();
        assert_eq!(states(&copy_from_backup), ["changed"]);
        assert!(
            !fake
                .take_verbs()
                .iter()
                .any(|(_, verb)| *verb == "login-copy")
        );

        let copied = copy(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "from": {"computer": "ubuntu", "fingerprint": fp(TOKEN)},
                "to": targets(&[("nas1", &fp(TOKEN))]),
                "confirm": "copy"
            })),
            AT + 2400,
        )
        .await
        .unwrap();
        assert_eq!(states(&copied), ["delivered"]);
        assert!(fake.file("nas1", &id).exists());
        assert_eq!(
            reg.entry(&id)
                .unwrap()
                .state(reg.entry(&id).unwrap().holder("nas1").unwrap()),
            "ok"
        );

        std::fs::remove_file(fake.file("nas1", &id)).unwrap();
        check(&fake, &mut reg, &known, AT + 3000).await;
        assert_eq!(
            reg.entry(&id)
                .unwrap()
                .state(reg.entry(&id).unwrap().holder("nas1").unwrap()),
            "backup-only"
        );

        let put_third = parse_put(
            &replace_body(&id, THIRD, &[("nas1", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let replaced_backup = deliver(&fake, &mut reg, &known, put_third, AT + 3500)
            .await
            .unwrap();
        assert_eq!(states(&replaced_backup), ["delivered"]);
        assert!(fake.file("nas1", &id).exists());
        assert_eq!(
            reg.entry(&id)
                .unwrap()
                .state(reg.entry(&id).unwrap().holder("nas1").unwrap()),
            "ok"
        );
    }

    #[tokio::test]
    async fn r72_m3_backup_only_tool_apply_requires_live_and_unapply_accepts_backup() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let env = vibe_env(&fake, "ubuntu", b"KEEP=1\n");
        let rows = mistral_rows();
        let mut reg = enrolled(&fake, &known).await;
        let id = mistral_delivered(&fake, &mut reg, &known, &["ubuntu"]).await;
        let put_second = parse_put(
            &mistral_replace(&id, VIBE_OTHER, &[("ubuntu", &fp(VIBE_KEY))]),
            &rows,
            &known,
        )
        .unwrap();
        let replaced = deliver(&fake, &mut reg, &known, put_second, AT + 1000)
            .await
            .unwrap();
        assert_eq!(states(&replaced), ["delivered"]);

        check(&fake, &mut reg, &known, AT + 1500).await;
        let applied = tool_use::apply_tools(
            &fake,
            &mut reg,
            &known,
            &rows,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(VIBE_OTHER),
                "tools": ["mistral-vibe"],
                "confirm": "apply"
            })),
            AT + 1600,
        )
        .await
        .unwrap();
        assert_eq!(states(&applied), ["applied"]);

        let live = fake
            .home("ubuntu")
            .join(format!(".ccs/logins/mistral-{id}.json"));
        let backup = fake
            .home("ubuntu")
            .join(format!(".ccs/logins/previous/mistral-{id}.json"));
        std::fs::remove_file(&backup).unwrap();
        std::fs::rename(&live, &backup).unwrap();

        check(&fake, &mut reg, &known, AT + 2000).await;
        assert_eq!(
            reg.entry(&id)
                .unwrap()
                .state(reg.entry(&id).unwrap().holder("ubuntu").unwrap()),
            "backup-only"
        );

        let taken = tool_use::unapply_tools(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(VIBE_OTHER),
                "tools": ["mistral-vibe"],
                "confirm": "unapply"
            })),
            AT + 2500,
        )
        .await
        .unwrap();
        assert_eq!(states(&taken), ["unapplied"]);
        assert_eq!(std::fs::read_to_string(&env).unwrap(), "KEEP=1\n");

        fake.take_verbs();
        let blocked_apply = tool_use::apply_tools(
            &fake,
            &mut reg,
            &known,
            &rows,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(VIBE_OTHER),
                "tools": ["mistral-vibe"],
                "confirm": "apply"
            })),
            AT + 3000,
        )
        .await
        .unwrap();
        assert_eq!(states(&blocked_apply), ["changed"]);
        assert!(
            !fake
                .take_verbs()
                .iter()
                .any(|(_, verb)| *verb == "login-apply")
        );
    }

    #[tokio::test]
    async fn r72_l2_check_and_write_targets_preserve_stored_profile_newer_fields() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let work_dir = fake.home("ubuntu").join(".claude-t3").join("work");
        std::fs::create_dir_all(&work_dir).unwrap();
        write_0600(&work_dir.join("settings.json"), br#"{"theme":"dark"}"#);

        let mut reg = enrolled(&fake, &known).await;
        let id = first(&fake, &mut reg, &known, &["ubuntu"]).await.login_id;
        check(&fake, &mut reg, &known, AT + 500).await;

        let mut raw = serde_json::to_value(&reg).unwrap();
        raw["logins"][0]["holders"][0]["profiles"][0]["laterProfile"] = json!({"v": 3});
        let mut parsed = Registry::parse(&serde_json::to_vec(&raw).unwrap())
            .expect("registry with laterProfile parses");

        check(&fake, &mut parsed, &known, AT + 1000).await;
        let after_check = serde_json::to_value(&parsed).unwrap();
        assert_eq!(
            after_check["logins"][0]["holders"][0]["profiles"][0]["laterProfile"],
            json!({"v": 3})
        );

        let put_replace = parse_put(
            &replace_body(&id, OTHER, &[("ubuntu", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let replaced = deliver(&fake, &mut parsed, &known, put_replace, AT + 1500)
            .await
            .unwrap();
        assert_eq!(states(&replaced), ["delivered"]);
        let after_deliver = serde_json::to_value(&parsed).unwrap();
        assert_eq!(
            after_deliver["logins"][0]["holders"][0]["profiles"][0]["laterProfile"],
            json!({"v": 3})
        );
    }

    #[tokio::test]
    async fn r72_l3_unapply_stops_older_aac_applied_claude_token() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let work_dir = fake.home("ubuntu").join(".claude-t3").join("work");
        std::fs::create_dir_all(&work_dir).unwrap();
        let work_settings = work_dir.join("settings.json");
        write_0600(&work_settings, br#"{"theme":"dark"}"#);

        let mut reg = enrolled(&fake, &known).await;
        let id = first(&fake, &mut reg, &known, &["ubuntu"]).await.login_id;
        let applied = apply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["work"],
                "confirm": "apply"
            })),
            AT + 500,
        )
        .await
        .unwrap();
        assert_eq!(states(&applied), ["applied"]);

        let pin_key = reg.pin("ubuntu").unwrap().key.clone();
        aac_agent::login_verb(
            "login-put",
            &json!({
                "loginId": id,
                "kind": "claude-token",
                "provider": "claude",
                "account": "claude:me",
                "secret": OTHER,
                "expiresAt": null,
                "expect": fp(TOKEN),
                "computer": pin_key,
                "home": fake.home("ubuntu").to_str().unwrap(),
                "nowMs": AT + 1000
            }),
        )
        .unwrap();

        check(&fake, &mut reg, &known, AT + 1500).await;
        let holder = reg.entry(&id).unwrap().holder("ubuntu").unwrap();
        assert_eq!(holder.fingerprint.as_deref(), Some(fp(OTHER).as_str()));
        assert_eq!(
            holder
                .applied_fingerprints
                .get(&claude_profile_settings::folder_key(&work_dir))
                .map(String::as_str),
            Some(fp(TOKEN).as_str())
        );

        let refused = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "targets": targets(&[("ubuntu", &fp(OTHER))]),
                "confirm": "remove"
            })),
        )
        .await
        .unwrap();
        assert_eq!(states(&refused), ["refused"]);

        let stopped = unapply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(OTHER),
                "profiles": ["work"],
                "confirm": "unapply"
            })),
            AT + 2000,
        )
        .await
        .unwrap();
        assert_eq!(states(&stopped), ["unapplied"]);
        assert!(
            reg.entry(&id)
                .unwrap()
                .holder("ubuntu")
                .unwrap()
                .applied_fingerprints
                .is_empty()
        );
        let removed = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "targets": targets(&[("ubuntu", &fp(OTHER))]),
                "confirm": "remove"
            })),
        )
        .await
        .unwrap();
        assert_eq!(states(&removed), ["removed"]);
    }

    #[tokio::test]
    async fn r72_l5_check_settles_consensus_fingerprint_with_backup_only_holder() {
        let mut fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let id = first(&fake, &mut reg, &known, &["ubuntu", "nas1"])
            .await
            .login_id;
        let put_other = parse_put(
            &replace_body(&id, OTHER, &[("nas1", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let replaced = deliver(&fake, &mut reg, &known, put_other, AT + 1000)
            .await
            .unwrap();
        assert_eq!(states(&replaced), ["delivered"]);
        std::fs::remove_file(fake.file("nas1", &id)).unwrap();

        reg.logins.clear();
        check(&fake, &mut reg, &known, AT + 2000).await;
        let entry = reg.entry(&id).unwrap().clone();
        assert_eq!(entry.fingerprint.as_deref(), Some(fp(TOKEN).as_str()));
        assert_eq!(entry.state(entry.holder("ubuntu").unwrap()), "ok");
        assert_eq!(entry.state(entry.holder("nas1").unwrap()), "backup-only");

        let mut unchecked_reg = reg.clone();
        let mut cleared = unchecked_reg.entry(&id).unwrap().clone();
        cleared.fingerprint = None;
        cleared.expires_at = None;
        unchecked_reg.put_entry(cleared);
        fake.down.push("nas1".into());
        check(&fake, &mut unchecked_reg, &known, AT + 2500).await;
        assert_eq!(unchecked_reg.entry(&id).unwrap().fingerprint, None);
        fake.down.clear();

        let put_ubuntu = parse_put(
            &replace_body(&id, OTHER, &[("ubuntu", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let replaced_ubuntu = deliver(&fake, &mut reg, &known, put_ubuntu, AT + 3000)
            .await
            .unwrap();
        assert_eq!(states(&replaced_ubuntu), ["delivered"]);
        std::fs::remove_file(fake.file("ubuntu", &id)).unwrap();
        reg.logins.clear();
        check(&fake, &mut reg, &known, AT + 3500).await;
        assert_eq!(reg.entry(&id).unwrap().fingerprint, None);
    }

    #[tokio::test]
    async fn r73_m2_check_clears_superseded_reference_and_recomputes_from_live_copies() {
        let mut fake = Fake::new(&["ubuntu", "nas1", "mac"]);
        let two = known();
        let three = vec![
            two[0].clone(),
            two[1].clone(),
            Target {
                id: "mac".into(),
                platform: "mac".into(),
                alias: Some("mac".into()),
            },
        ];
        let mut reg = enrolled(&fake, &two).await;

        let mut may_put = put_body(TOKEN, &["ubuntu", "nas1"]);
        may_put.insert("expiresOn".into(), json!("2027-05-01"));
        let delivered = deliver(
            &fake,
            &mut reg,
            &two,
            parse_put(&may_put, &accounts(), &two).unwrap(),
            AT,
        )
        .await
        .unwrap();
        assert_eq!(states(&delivered), ["delivered", "delivered"]);
        let id = delivered.login_id;

        let mut oct_replace =
            replace_body(&id, OTHER, &[("ubuntu", &fp(TOKEN)), ("nas1", &fp(TOKEN))]);
        oct_replace.insert("expiresOn".into(), json!("2026-10-01"));
        let replaced = deliver(
            &fake,
            &mut reg,
            &two,
            parse_put(&oct_replace, &accounts(), &two).unwrap(),
            AT + 1000,
        )
        .await
        .unwrap();
        assert_eq!(states(&replaced), ["delivered", "delivered"]);

        std::fs::remove_file(fake.file("nas1", &id)).unwrap();
        reg.logins.clear();
        check(&fake, &mut reg, &two, AT + 2000).await;
        assert_eq!(
            reg.entry(&id).unwrap().fingerprint.as_deref(),
            Some(fp(OTHER).as_str())
        );
        assert_eq!(
            reg.entry(&id).unwrap().expires_at.as_deref(),
            Some("2026-10-01T00:00:00Z")
        );

        let ubuntu_backup = fake
            .home("ubuntu")
            .join(format!(".ccs/logins/previous/claude-{id}.json"));
        std::fs::copy(&ubuntu_backup, fake.file("ubuntu", &id)).unwrap();

        check(&fake, &mut reg, &two, AT + 3000).await;
        check(&fake, &mut reg, &two, AT + 4000).await;
        let entry = reg.entry(&id).unwrap().clone();
        assert_eq!(entry.fingerprint.as_deref(), Some(fp(TOKEN).as_str()));
        assert_eq!(entry.expires_at.as_deref(), Some("2027-05-01T00:00:00Z"));
        assert_eq!(entry.state(entry.holder("ubuntu").unwrap()), "ok");
        assert_eq!(entry.state(entry.holder("nas1").unwrap()), "backup-only");

        let v = view(&reg, &two, accounts(), AT + 4000);
        let row = &v.logins[0];
        assert_eq!(row.health, "ok");
        assert!(!row.ends_text.contains("Ended"), "{}", row.ends_text);
        assert!(!row.ends_text.contains("2026-10-01"), "{}", row.ends_text);
        assert!(row.ends_text.contains("2027-05-01"), "{}", row.ends_text);
        assert_eq!(row.fingerprint, fp(TOKEN));
        let ubuntu_view = row.holders.iter().find(|h| h.computer == "ubuntu").unwrap();
        assert_eq!(ubuntu_view.state, "ok");
        assert_eq!(ubuntu_view.fingerprint, fp(TOKEN));

        let mut copy_reg = reg.clone();
        let copied = copy(
            &fake,
            &mut copy_reg,
            &two,
            &body(json!({
                "loginId": id,
                "from": {"computer": "ubuntu", "fingerprint": fp(TOKEN)},
                "to": targets(&[("nas1", &fp(TOKEN))]),
                "confirm": "copy"
            })),
            AT + 4500,
        )
        .await
        .unwrap();
        assert_eq!(states(&copied), ["delivered"]);
        std::fs::remove_file(fake.file("nas1", &id)).unwrap();

        let mut all_backup_reg = reg.clone();
        let mut ab_entry = all_backup_reg.entry(&id).unwrap().clone();
        ab_entry.fingerprint = Some(fp(OTHER));
        ab_entry.expires_at = Some("2026-10-01T00:00:00Z".into());
        all_backup_reg.put_entry(ab_entry);
        let saved_ubuntu = std::fs::read(fake.file("ubuntu", &id)).unwrap();
        std::fs::remove_file(fake.file("ubuntu", &id)).unwrap();
        check(&fake, &mut all_backup_reg, &two, AT + 5000).await;
        assert_eq!(
            all_backup_reg.entry(&id).unwrap().fingerprint.as_deref(),
            Some(fp(OTHER).as_str())
        );
        std::fs::write(fake.file("ubuntu", &id), &saved_ubuntu).unwrap();

        let mut reg3 = enrolled(&fake, &three).await;
        let mut p3 = put_body(TOKEN, &["ubuntu", "nas1", "mac"]);
        p3.insert("expiresOn".into(), json!("2027-05-01"));
        let id3 = deliver(
            &fake,
            &mut reg3,
            &three,
            parse_put(&p3, &accounts(), &three).unwrap(),
            AT,
        )
        .await
        .unwrap()
        .login_id;
        let mut r3_oct = replace_body(&id3, OTHER, &[("ubuntu", &fp(TOKEN)), ("nas1", &fp(TOKEN))]);
        r3_oct.insert("expiresOn".into(), json!("2026-10-01"));
        deliver(
            &fake,
            &mut reg3,
            &three,
            parse_put(&r3_oct, &accounts(), &three).unwrap(),
            AT + 1000,
        )
        .await
        .unwrap();
        std::fs::remove_file(fake.file("nas1", &id3)).unwrap();
        let mut r3_third = replace_body(&id3, THIRD, &[("mac", &fp(TOKEN))]);
        r3_third.insert("expiresOn".into(), json!("2027-06-01"));
        deliver(
            &fake,
            &mut reg3,
            &three,
            parse_put(&r3_third, &accounts(), &three).unwrap(),
            AT + 1500,
        )
        .await
        .unwrap();
        let mut reset_entry = reg3.entry(&id3).unwrap().clone();
        reset_entry.fingerprint = Some(fp(TOKEN));
        reset_entry.expires_at = Some("2027-05-01T00:00:00Z".into());
        reg3.put_entry(reset_entry);

        fake.down.push("mac".into());
        check(&fake, &mut reg3, &three, AT + 2000).await;
        assert_eq!(
            reg3.entry(&id3).unwrap().fingerprint.as_deref(),
            Some(fp(TOKEN).as_str())
        );
        assert_eq!(
            reg3.entry(&id3).unwrap().expires_at.as_deref(),
            Some("2027-05-01T00:00:00Z")
        );

        fake.down.clear();
        check(&fake, &mut reg3, &three, AT + 2500).await;
        assert_eq!(reg3.entry(&id3).unwrap().fingerprint, None);
        assert_eq!(reg3.entry(&id3).unwrap().expires_at, None);
    }

    #[tokio::test]
    async fn r73_m3_backup_only_put_sends_expect_backup_checks_race_and_declines_on_older_agent() {
        type PutHook = Box<dyn FnMut(&str) + Send>;

        struct M3Calls {
            inner: Fake,
            puts: std::sync::Mutex<Vec<(String, Value)>>,
            legacy_agents: std::sync::Mutex<Vec<String>>,
            before_put: std::sync::Mutex<Option<PutHook>>,
        }

        impl Calls for M3Calls {
            fn call<'a>(
                &'a self,
                target: &'a Target,
                verb: &'static str,
                args: Value,
            ) -> Pending<'a> {
                Box::pin(async move {
                    if verb == "login-put" {
                        self.puts
                            .lock()
                            .unwrap()
                            .push((target.id.clone(), args.clone()));
                        if let Some(hook) = self.before_put.lock().unwrap().as_mut() {
                            hook(&target.id);
                        }
                        if self.legacy_agents.lock().unwrap().contains(&target.id) {
                            const LEGACY_KEYS: &[&str] = &[
                                "loginId",
                                "kind",
                                "provider",
                                "account",
                                "secret",
                                "expiresAt",
                                "expect",
                                "home",
                                "nowMs",
                                "computer",
                            ];
                            if args.as_object().is_some_and(|obj| {
                                obj.keys().any(|k| !LEGACY_KEYS.contains(&k.as_str()))
                            }) {
                                return LoginReply::Failed(Cause::Refused);
                            }
                        }
                    }
                    self.inner.call(target, verb, args).await
                })
            }
        }

        let calls = M3Calls {
            inner: Fake::new(&["ubuntu", "nas1"]),
            puts: std::sync::Mutex::new(vec![]),
            legacy_agents: std::sync::Mutex::new(vec![]),
            before_put: std::sync::Mutex::new(None),
        };
        let known = known();
        let mut reg = enrolled(&calls.inner, &known).await;
        let id = first(&calls.inner, &mut reg, &known, &["ubuntu", "nas1"])
            .await
            .login_id;
        let put_other = parse_put(
            &replace_body(&id, OTHER, &[("nas1", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        assert_eq!(
            states(
                &deliver(&calls, &mut reg, &known, put_other, AT + 1000)
                    .await
                    .unwrap()
            ),
            ["delivered"]
        );
        let nas_live = calls.inner.file("nas1", &id);
        let nas_backup = calls
            .inner
            .home("nas1")
            .join(format!(".ccs/logins/previous/claude-{id}.json"));
        let nas_backup_aside = calls.inner.home("nas1").join("saved-backup.json");
        std::fs::remove_file(&nas_live).unwrap();
        check(&calls, &mut reg, &known, AT + 2000).await;
        assert_eq!(
            reg.entry(&id)
                .unwrap()
                .state(reg.entry(&id).unwrap().holder("nas1").unwrap()),
            "backup-only"
        );

        calls.puts.lock().unwrap().clear();
        let put_third = parse_put(
            &replace_body(&id, THIRD, &[("nas1", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let replaced = deliver(&calls, &mut reg, &known, put_third, AT + 2500)
            .await
            .unwrap();
        assert_eq!(states(&replaced), ["delivered"]);
        assert!(nas_live.exists());
        let recorded_puts = std::mem::take(&mut *calls.puts.lock().unwrap());
        assert_eq!(recorded_puts.len(), 1);
        assert_eq!(recorded_puts[0].0, "nas1");
        assert_eq!(recorded_puts[0].1["loginId"], json!(id));
        assert_eq!(recorded_puts[0].1["kind"], json!("claude-token"));
        assert_eq!(recorded_puts[0].1["provider"], json!("claude"));
        assert_eq!(recorded_puts[0].1["account"], json!("claude:me"));
        assert_eq!(recorded_puts[0].1["expect"], json!("absent"));
        assert_eq!(recorded_puts[0].1["expectBackup"], json!(fp(TOKEN)));

        std::fs::remove_file(&nas_live).unwrap();
        check(&calls, &mut reg, &known, AT + 3000).await;
        assert_eq!(
            reg.entry(&id).unwrap().fingerprint.as_deref(),
            Some(fp(TOKEN).as_str())
        );

        let move_src = nas_backup.clone();
        let move_dst = nas_backup_aside.clone();
        *calls.before_put.lock().unwrap() = Some(Box::new(move |computer| {
            if computer == "nas1" {
                let _ = std::fs::rename(&move_src, &move_dst);
            }
        }));
        let raced = copy(
            &calls,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "from": {"computer": "ubuntu", "fingerprint": fp(TOKEN)},
                "to": targets(&[("nas1", &fp(TOKEN))]),
                "confirm": "copy"
            })),
            AT + 3500,
        )
        .await
        .unwrap();
        *calls.before_put.lock().unwrap() = None;
        assert_eq!(states(&raced), ["changed"]);
        assert!(!nas_live.exists());
        let raced_puts = std::mem::take(&mut *calls.puts.lock().unwrap());
        assert_eq!(raced_puts.len(), 1);
        assert_eq!(raced_puts[0].1["expect"], json!("absent"));
        assert_eq!(raced_puts[0].1["expectBackup"], json!(fp(TOKEN)));

        std::fs::rename(&nas_backup_aside, &nas_backup).unwrap();
        check(&calls, &mut reg, &known, AT + 4000).await;
        calls.legacy_agents.lock().unwrap().push("nas1".into());
        let refused_legacy = copy(
            &calls,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "from": {"computer": "ubuntu", "fingerprint": fp(TOKEN)},
                "to": targets(&[("nas1", &fp(TOKEN))]),
                "confirm": "copy"
            })),
            AT + 4500,
        )
        .await
        .unwrap();
        assert_eq!(states(&refused_legacy), ["refused"]);
        assert!(!nas_live.exists());
        assert_eq!(
            reg.entry(&id)
                .unwrap()
                .state(reg.entry(&id).unwrap().holder("nas1").unwrap()),
            "backup-only"
        );
        let legacy_puts = std::mem::take(&mut *calls.puts.lock().unwrap());
        assert_eq!(legacy_puts.len(), 1);
        assert_eq!(legacy_puts[0].1["expect"], json!("absent"));
        assert_eq!(legacy_puts[0].1["expectBackup"], json!(fp(TOKEN)));

        calls.legacy_agents.lock().unwrap().push("ubuntu".into());
        let live_replace = parse_put(
            &replace_body(&id, OTHER, &[("ubuntu", &fp(TOKEN))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let live_ok = deliver(&calls, &mut reg, &known, live_replace, AT + 5000)
            .await
            .unwrap();
        assert_eq!(states(&live_ok), ["delivered"]);
        let live_puts = std::mem::take(&mut *calls.puts.lock().unwrap());
        assert_eq!(live_puts.len(), 1);
        assert_eq!(live_puts[0].1["expect"], json!(fp(TOKEN)));
        assert!(live_puts[0].1.get("expectBackup").is_none());
    }

    #[tokio::test]
    async fn r73_m1_probe_a_normal_backup_only_marks_applied_and_unwedges_after_stop() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let work_dir = fake.home("ubuntu").join(".claude-t3").join("work");
        std::fs::create_dir_all(&work_dir).unwrap();
        write_0600(&work_dir.join("settings.json"), br#"{"theme":"dark"}"#);

        let mut reg = enrolled(&fake, &known).await;
        let put_a = parse_put(&put_body(OTHER, &["ubuntu", "nas1"]), &accounts(), &known).unwrap();
        let id = deliver(&fake, &mut reg, &known, put_a, AT)
            .await
            .unwrap()
            .login_id;
        let put_b = parse_put(
            &replace_body(&id, TOKEN, &[("ubuntu", &fp(OTHER)), ("nas1", &fp(OTHER))]),
            &accounts(),
            &known,
        )
        .unwrap();
        assert_eq!(
            states(
                &deliver(&fake, &mut reg, &known, put_b, AT + 1000)
                    .await
                    .unwrap()
            ),
            ["delivered", "delivered"]
        );
        let applied = apply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["work"],
                "confirm": "apply"
            })),
            AT + 1500,
        )
        .await
        .unwrap();
        assert_eq!(states(&applied), ["applied"]);

        std::fs::remove_file(fake.file("ubuntu", &id)).unwrap();
        check(&fake, &mut reg, &known, AT + 2000).await;

        let entry = reg.entry(&id).unwrap().clone();
        assert_eq!(entry.fingerprint.as_deref(), Some(fp(TOKEN).as_str()));
        let holder = entry.holder("ubuntu").unwrap();
        assert_eq!(entry.state(holder), "backup-only");
        assert_eq!(holder.fingerprint.as_deref(), Some(fp(OTHER).as_str()));
        assert_eq!(
            holder
                .applied_fingerprints
                .get(&claude_profile_settings::folder_key(&work_dir))
                .map(String::as_str),
            Some(fp(TOKEN).as_str())
        );
        let v = view(&reg, &known, accounts(), AT + 2000);
        let view_holder = v.logins[0]
            .holders
            .iter()
            .find(|h| h.computer == "ubuntu")
            .unwrap();
        assert_eq!(view_holder.state, "backup-only");
        assert_eq!(view_holder.fingerprint, fp(OTHER));
        assert_eq!(
            view_holder.profiles,
            vec![ProfileUse {
                name: "work".into(),
                state: "applied".into(),
            }]
        );

        let refused_remove = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "targets": targets(&[("ubuntu", &fp(OTHER))]),
                "confirm": "remove"
            })),
        )
        .await
        .unwrap();
        assert_eq!(states(&refused_remove), ["refused"]);

        let put_third = parse_put(
            &replace_body(&id, THIRD, &[("ubuntu", &fp(OTHER))]),
            &accounts(),
            &known,
        )
        .unwrap();
        let refused_replace = deliver(&fake, &mut reg, &known, put_third, AT + 2500)
            .await
            .unwrap();
        assert_eq!(states(&refused_replace), ["refused"]);

        let refused_copy = copy(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "from": {"computer": "nas1", "fingerprint": fp(TOKEN)},
                "to": targets(&[("ubuntu", &fp(OTHER))]),
                "confirm": "copy"
            })),
            AT + 2750,
        )
        .await
        .unwrap();
        assert_eq!(states(&refused_copy), ["refused"]);

        let stopped = unapply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(OTHER),
                "profiles": ["work"],
                "confirm": "unapply"
            })),
            AT + 3000,
        )
        .await
        .unwrap();
        assert_eq!(states(&stopped), ["unapplied"]);
        let v_after = view(&reg, &known, accounts(), AT + 3000);
        let holder_after = v_after.logins[0]
            .holders
            .iter()
            .find(|h| h.computer == "ubuntu")
            .unwrap();
        assert_eq!(
            holder_after.profiles,
            vec![ProfileUse {
                name: "work".into(),
                state: "not-applied".into(),
            }]
        );

        let removed = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "targets": targets(&[("ubuntu", &fp(OTHER))]),
                "confirm": "remove"
            })),
        )
        .await
        .unwrap();
        assert_eq!(states(&removed), ["removed"]);
    }

    #[tokio::test]
    async fn r73_m1_probe_b_live_holder_changed_after_use_marks_applied_and_unwedges_after_stop() {
        let fake = Fake::new(&["ubuntu", "nas1"]);
        let known = known();
        let work_dir = fake.home("ubuntu").join(".claude-t3").join("work");
        let party_dir = fake.home("ubuntu").join(".claude-t3").join("party");
        std::fs::create_dir_all(&work_dir).unwrap();
        std::fs::create_dir_all(&party_dir).unwrap();
        write_0600(&work_dir.join("settings.json"), br#"{"theme":"dark"}"#);
        write_0600(
            &party_dir.join("settings.json"),
            serde_json::to_vec(&json!({"env": {"CLAUDE_CODE_OAUTH_TOKEN": THIRD}}))
                .unwrap()
                .as_slice(),
        );

        let mut reg = enrolled(&fake, &known).await;
        let id = first(&fake, &mut reg, &known, &["ubuntu"]).await.login_id;
        let applied = apply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["work"],
                "confirm": "apply"
            })),
            AT + 500,
        )
        .await
        .unwrap();
        assert_eq!(states(&applied), ["applied"]);

        let pin_key = reg.pin("ubuntu").unwrap().key.clone();
        aac_agent::login_verb(
            "login-put",
            &json!({
                "loginId": id,
                "kind": "claude-token",
                "provider": "claude",
                "account": "claude:me",
                "secret": OTHER,
                "expiresAt": null,
                "expect": fp(TOKEN),
                "computer": pin_key,
                "home": fake.home("ubuntu").to_str().unwrap(),
                "nowMs": AT + 1000
            }),
        )
        .unwrap();

        check(&fake, &mut reg, &known, AT + 1500).await;
        let v = view(&reg, &known, accounts(), AT + 1500);
        let view_holder = v.logins[0]
            .holders
            .iter()
            .find(|h| h.computer == "ubuntu")
            .unwrap();
        assert_eq!(view_holder.state, "ok");
        assert_eq!(view_holder.fingerprint, fp(OTHER));
        assert_eq!(
            view_holder.profiles,
            vec![
                ProfileUse {
                    name: "party".into(),
                    state: "other-token".into(),
                },
                ProfileUse {
                    name: "work".into(),
                    state: "applied".into(),
                },
            ]
        );

        let refused_remove = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "targets": targets(&[("ubuntu", &fp(OTHER))]),
                "confirm": "remove"
            })),
        )
        .await
        .unwrap();
        assert_eq!(states(&refused_remove), ["refused"]);

        let stopped = unapply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(OTHER),
                "profiles": ["work"],
                "confirm": "unapply"
            })),
            AT + 2000,
        )
        .await
        .unwrap();
        assert_eq!(states(&stopped), ["unapplied"]);

        let removed = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "targets": targets(&[("ubuntu", &fp(OTHER))]),
                "confirm": "remove"
            })),
        )
        .await
        .unwrap();
        assert_eq!(states(&removed), ["removed"]);
    }

    #[tokio::test]
    async fn r74_server_keys_applied_fingerprints_by_folder_handles_name_drift_and_compat() {
        const THIRD: &str = "sk-ant-oat01-TESTONLY-third-token-3333333333333";

        let fake = Fake::new(&["ubuntu", "nas1"]);
        let t3_work = fake.home("ubuntu").join(".claude-t3").join("work");
        let ccs_work = fake
            .home("ubuntu")
            .join(".ccs")
            .join("instances")
            .join("work");
        std::fs::create_dir_all(&t3_work).unwrap();
        let t3_folder = aac_files::claude_profile_settings::folder_key(&t3_work);
        let ccs_folder = aac_files::claude_profile_settings::folder_key(&ccs_work);
        assert_ne!(t3_folder, ccs_folder);

        let known = known();
        let mut reg = enrolled(&fake, &known).await;
        let id = first(&fake, &mut reg, &known, &["ubuntu"]).await.login_id;

        let applied = apply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["work"],
                "confirm": "apply"
            })),
            AT + 500,
        )
        .await
        .unwrap();
        assert_eq!(states(&applied), ["applied"]);
        let holder = reg.entry(&id).unwrap().holder("ubuntu").unwrap();
        assert_eq!(
            holder
                .applied_fingerprints
                .get(&t3_folder)
                .map(String::as_str),
            Some(fp(TOKEN).as_str())
        );
        assert!(!holder.applied_fingerprints.contains_key("work"));

        let pin_key = reg.pin("ubuntu").unwrap().key.clone();
        aac_agent::login_verb(
            "login-put",
            &json!({
                "loginId": id,
                "kind": "claude-token",
                "provider": "claude",
                "account": "claude:me",
                "secret": OTHER,
                "expiresAt": null,
                "expect": fp(TOKEN),
                "computer": pin_key,
                "home": fake.home("ubuntu").to_str().unwrap(),
                "nowMs": AT + 1000
            }),
        )
        .unwrap();

        std::fs::create_dir_all(&ccs_work).unwrap();
        write_0600(
            &ccs_work.join("settings.json"),
            &serde_json::to_vec(&json!({
                "env": { "CLAUDE_CODE_OAUTH_TOKEN": THIRD }
            }))
            .unwrap(),
        );

        check(&fake, &mut reg, &known, AT + 1500).await;
        let v = view(&reg, &known, accounts(), AT + 1500);
        let vh = v.logins[0]
            .holders
            .iter()
            .find(|h| h.computer == "ubuntu")
            .unwrap();
        assert_eq!(
            vh.profiles,
            vec![
                ProfileUse {
                    name: "work".into(),
                    state: "other-token".into(),
                },
                ProfileUse {
                    name: "work-2".into(),
                    state: "applied".into(),
                },
            ]
        );

        let refused = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "targets": targets(&[("ubuntu", &fp(OTHER))]),
                "confirm": "remove"
            })),
        )
        .await
        .unwrap();
        assert_eq!(states(&refused), ["refused"]);
        assert!(
            refused.results[0].text.contains("work-2"),
            "{:?}",
            refused.results[0].text
        );
        assert!(
            !refused.results[0].text.contains("(work)"),
            "{:?}",
            refused.results[0].text
        );

        let stopped = unapply(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "computer": "ubuntu",
                "fingerprint": fp(OTHER),
                "profiles": ["work-2"],
                "confirm": "unapply"
            })),
            AT + 2000,
        )
        .await
        .unwrap();
        assert_eq!(states(&stopped), ["unapplied"]);
        assert!(!t3_work.join("settings.json").exists());
        assert!(ccs_work.join("settings.json").exists());
        assert!(
            reg.entry(&id)
                .unwrap()
                .holder("ubuntu")
                .unwrap()
                .applied_fingerprints
                .is_empty()
        );

        let removed = remove(
            &fake,
            &mut reg,
            &known,
            &body(json!({
                "loginId": id,
                "targets": targets(&[("ubuntu", &fp(OTHER))]),
                "confirm": "remove"
            })),
        )
        .await
        .unwrap();
        assert_eq!(states(&removed), ["removed"]);

        let fake2 = Fake::new(&["ubuntu", "nas1"]);
        let t3_work2 = fake2.home("ubuntu").join(".claude-t3").join("work");
        let ccs_work2 = fake2
            .home("ubuntu")
            .join(".ccs")
            .join("instances")
            .join("work");
        std::fs::create_dir_all(&t3_work2).unwrap();
        let mut reg2 = enrolled(&fake2, &known).await;
        let id2 = first(&fake2, &mut reg2, &known, &["ubuntu"]).await.login_id;
        let a2 = apply(
            &fake2,
            &mut reg2,
            &known,
            &body(json!({
                "loginId": id2,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["work"],
                "confirm": "apply"
            })),
            AT + 500,
        )
        .await
        .unwrap();
        assert_eq!(states(&a2), ["applied"]);
        let pin_key2 = reg2.pin("ubuntu").unwrap().key.clone();
        aac_agent::login_verb(
            "login-put",
            &json!({
                "loginId": id2,
                "kind": "claude-token",
                "provider": "claude",
                "account": "claude:me",
                "secret": OTHER,
                "expiresAt": null,
                "expect": fp(TOKEN),
                "computer": pin_key2,
                "home": fake2.home("ubuntu").to_str().unwrap(),
                "nowMs": AT + 1000
            }),
        )
        .unwrap();
        std::fs::remove_dir_all(&t3_work2).unwrap();
        std::fs::create_dir_all(&ccs_work2).unwrap();
        write_0600(
            &ccs_work2.join("settings.json"),
            &serde_json::to_vec(&json!({
                "env": { "CLAUDE_CODE_OAUTH_TOKEN": TOKEN }
            }))
            .unwrap(),
        );
        check(&fake2, &mut reg2, &known, AT + 1500).await;
        assert!(
            reg2.entry(&id2)
                .unwrap()
                .holder("ubuntu")
                .unwrap()
                .applied_fingerprints
                .is_empty()
        );
        let v2 = view(&reg2, &known, accounts(), AT + 1500);
        assert_eq!(
            v2.logins[0].holders[0].profiles,
            vec![ProfileUse {
                name: "work".into(),
                state: "other-token".into(),
            }]
        );
        let r2 = remove(
            &fake2,
            &mut reg2,
            &known,
            &body(json!({
                "loginId": id2,
                "targets": targets(&[("ubuntu", &fp(OTHER))]),
                "confirm": "remove"
            })),
        )
        .await
        .unwrap();
        assert_eq!(states(&r2), ["removed"]);

        struct LegacyAgent {
            inner: Fake,
            apply_had_folder: std::sync::Mutex<bool>,
        }
        impl Calls for LegacyAgent {
            fn call<'a>(
                &'a self,
                target: &'a Target,
                verb: &'static str,
                args: Value,
            ) -> Pending<'a> {
                Box::pin(async move {
                    if matches!(verb, "login-apply" | "login-unapply")
                        && args.get("folder").is_some()
                    {
                        *self.apply_had_folder.lock().unwrap() = true;
                        return LoginReply::Failed(Cause::Refused);
                    }
                    match self.inner.call(target, verb, args).await {
                        LoginReply::Value(mut value) => {
                            if let Some(obj) = value.as_object_mut() {
                                obj.remove("profileFolders");
                                obj.remove("folder");
                            }
                            LoginReply::Value(value)
                        }
                        other => other,
                    }
                })
            }
        }

        let legacy_calls = LegacyAgent {
            inner: Fake::new(&["ubuntu", "nas1"]),
            apply_had_folder: std::sync::Mutex::new(false),
        };
        let legacy_work = legacy_calls
            .inner
            .home("ubuntu")
            .join(".claude-t3")
            .join("work");
        std::fs::create_dir_all(&legacy_work).unwrap();
        let legacy_folder = aac_files::claude_profile_settings::folder_key(&legacy_work);
        let mut reg3 = enrolled(&legacy_calls.inner, &known).await;
        let put3 = parse_put(&put_body(TOKEN, &["ubuntu"]), &accounts(), &known).unwrap();
        let d3 = deliver(&legacy_calls, &mut reg3, &known, put3, AT)
            .await
            .unwrap();
        let id3 = d3.login_id.clone();
        let a3 = apply(
            &legacy_calls,
            &mut reg3,
            &known,
            &body(json!({
                "loginId": id3,
                "computer": "ubuntu",
                "fingerprint": fp(TOKEN),
                "profiles": ["work"],
                "confirm": "apply"
            })),
            AT + 500,
        )
        .await
        .unwrap();
        assert_eq!(states(&a3), ["applied"]);
        assert!(!*legacy_calls.apply_had_folder.lock().unwrap());
        assert_eq!(
            reg3.entry(&id3)
                .unwrap()
                .holder("ubuntu")
                .unwrap()
                .applied_fingerprints
                .get("work")
                .map(String::as_str),
            Some(fp(TOKEN).as_str())
        );

        let raw_reg = serde_json::to_vec(&reg3).unwrap();
        let reparsed = Registry::parse(&raw_reg).unwrap();
        assert_eq!(
            reparsed.entry(&id3).unwrap().applied_profiles("ubuntu"),
            vec!["work"]
        );

        check(&legacy_calls.inner, &mut reg3, &known, AT + 1000).await;
        let upgraded = reg3.entry(&id3).unwrap().holder("ubuntu").unwrap();
        assert_eq!(
            upgraded
                .applied_fingerprints
                .get(&legacy_folder)
                .map(String::as_str),
            Some(fp(TOKEN).as_str())
        );
        assert!(!upgraded.applied_fingerprints.contains_key("work"));

        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct R73ScannedProfile {
            name: String,
            state: String,
            #[serde(default)]
            fingerprint: Option<String>,
        }
        let live_inv = aac_agent::login_verb(
            "login-inventory",
            &json!({"home": legacy_calls.inner.home("ubuntu").to_str().unwrap()}),
        )
        .unwrap();
        let parsed_by_r73: Vec<R73ScannedProfile> =
            serde_json::from_value(live_inv["profiles"].clone()).unwrap();
        assert_eq!(parsed_by_r73.len(), 1);
        assert_eq!(parsed_by_r73[0].name, "work");
        assert_eq!(parsed_by_r73[0].state, "token");
        assert_eq!(
            parsed_by_r73[0].fingerprint.as_deref(),
            Some(fp(TOKEN).as_str())
        );

        let inline_folder = parse_scanned_profiles(
            Some(&json!([{
                "name": "work",
                "state": "token",
                "fingerprint": fp(TOKEN),
                "folder": t3_folder
            }])),
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(inline_folder[0].folder.as_deref(), Some(t3_folder.as_str()));
        assert!(
            parse_scanned_profiles(
                Some(&json!([{
                    "name": "work",
                    "state": "absent",
                    "folder": "not-a-folder-key"
                }])),
                None,
            )
            .is_err()
        );
        assert!(
            parse_scanned_profiles(
                Some(&json!([{
                    "name": "work",
                    "state": "absent",
                    "folder": t3_folder
                }])),
                Some(&json!({"work": ccs_folder})),
            )
            .is_err()
        );
    }
}
