use super::{Producer, source_host};
use crate::account_usage::contract::parse_identity;
use crate::account_usage::coordinator::{
    FoundAccount, Gap, UsageHost, UsageIdentity, selector_unread,
};
use crate::account_usage::{
    cursor::Command,
    provider_caches, rows,
    sources::{self, Credential, Source},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

struct Keyed {
    provider: String,
    discovered: bool,
    identity: Option<UsageIdentity>,
    row: Value,
}

#[derive(Default)]
pub(super) struct Copies {
    identities: BTreeSet<String>,
    profiles: BTreeMap<String, String>,
}

impl Copies {
    pub(super) fn of(named: &BTreeMap<String, super::antigravity::Account>) -> Self {
        Self {
            identities: named
                .values()
                .map(|account| account.quota_key.clone())
                .collect(),
            profiles: named
                .iter()
                .map(|(id, account)| (id.clone(), account.quota_key.clone()))
                .collect(),
        }
    }

    fn holds(&self, identity_key: &str) -> bool {
        self.identities.contains(identity_key)
    }

    fn identity_of(&self, selector: &str) -> Option<&str> {
        self.profiles
            .get(selector.strip_prefix("antigravity-profile:")?)
            .map(String::as_str)
    }

    fn selectors(&self) -> Vec<String> {
        self.profiles
            .keys()
            .map(|id| format!("antigravity-profile:{id}"))
            .collect()
    }

    fn keys(&self) -> impl Iterator<Item = &String> {
        self.identities.iter()
    }

    fn is_empty(&self) -> bool {
        self.profiles.is_empty()
    }
}

#[derive(Default)]
pub(super) struct Lists {
    pub(super) problem: Option<(&'static str, &'static str)>,
    pub(super) copies_stand_in: bool,
}

fn saved_selector(source: &Source) -> Option<String> {
    match &source.credential {
        Credential::AacKey { .. } if sources::is_discovered_key_record(source) => None,
        Credential::AacKey { .. } => Some(super::failover::selector_of(&source.credential)),
        _ => None,
    }
}

fn listed_only_by_its_tool(kind: &str) -> bool {
    kind == "antigravity-subject"
}

fn bound_selectors(sources: &[Source], source: &Source) -> Vec<String> {
    sources
        .iter()
        .filter(|other| *other != source && other.provider == source.provider)
        .filter_map(saved_selector)
        .collect()
}

fn bound_hosts(sources: &[Source], source: &Source) -> Vec<UsageHost> {
    let mut hosts: Vec<UsageHost> = Vec::new();
    for other in sources {
        if *other == *source
            || other.provider != source.provider
            || !matches!(other.credential, Credential::AacKey { .. })
            || sources::is_discovered_key_record(other)
        {
            continue;
        }
        let (host, _) = source_host(&other.platform, other.ssh_host.as_deref());
        let entry = UsageHost {
            host,
            platform: other.platform.clone(),
            ssh_host: other.ssh_host.clone(),
        };
        if !hosts.iter().any(|seen| seen.key() == entry.key()) {
            hosts.push(entry);
        }
    }
    hosts
}

fn settle_unread(
    mut found: Vec<FoundAccount>,
    unread: &[Gap],
    known: impl Fn(&str) -> Option<UsageIdentity>,
) -> Vec<FoundAccount> {
    for gap in unread.iter().filter(|gap| !gap.named_only) {
        let Some(identity) = known(&gap.selector) else {
            continue;
        };
        for account in &mut found {
            if account.identity == identity {
                account.bound = true;
            }
        }
    }
    found
}

fn the_list(
    found: Vec<FoundAccount>,
    hosts: Vec<UsageHost>,
    remembered: Vec<FoundAccount>,
    remembered_hosts: Vec<UsageHost>,
    unread: &[Gap],
    entry_selector: &str,
) -> (Vec<FoundAccount>, Vec<UsageHost>) {
    let mut list: Vec<(FoundAccount, UsageHost)> = found.into_iter().zip(hosts).collect();
    for (account, host) in remembered.into_iter().zip(remembered_hosts) {
        if list
            .iter()
            .any(|(seen, _)| seen.identity == account.identity)
        {
            continue;
        }
        let here = host.key();
        let mine: Vec<&Gap> = unread
            .iter()
            .filter(|gap| !gap.named_only && gap.host == here)
            .collect();
        let own = mine
            .iter()
            .any(|gap| selector_unread(&account.selector, std::slice::from_ref(&gap.selector)));
        let under_the_entry = account.listed_under_the_source
            && mine
                .iter()
                .any(|gap| selector_unread(entry_selector, std::slice::from_ref(&gap.selector)));
        if own || under_the_entry {
            list.push((account, host));
        }
    }
    list.into_iter().unzip()
}

fn discovery_memory_key(target_key: &str) -> String {
    aac_core::sha256_hex(aac_views::js_json::write(&json!([
        "discovered-usage-keys",
        target_key
    ])))
}

fn discovery_record(key: &str, found: &[FoundAccount], hosts: &[UsageHost], at: i64) -> Value {
    let saved = if found.len() <= MAX_REMEMBERED {
        json!({
            "at":at,
            "found":found.iter().map(|account| json!({
                "identity":account.identity.value(),
                "bound":account.bound,
                "own":account.listed_under_the_source,
                "selector":account.selector,
                "email":account.email
            })).collect::<Vec<_>>(),
            "hosts":hosts.iter().map(UsageHost::value).collect::<Vec<_>>()
        })
    } else {
        json!({"at":at})
    };
    json!({"version":1,"key":key,"identity":null,"primary":null,"saved":saved,"nextAttempt":0})
}

fn rebind(found: Vec<FoundAccount>, manual: &[Option<UsageIdentity>]) -> Vec<FoundAccount> {
    let unread = manual.iter().any(Option::is_none);
    found
        .into_iter()
        .map(|account| {
            let bound = manual
                .iter()
                .flatten()
                .any(|known| *known == account.identity);
            let kept = account.bound && unread;
            FoundAccount {
                bound: bound || kept,
                ..account
            }
        })
        .collect()
}

type Remembered = (Vec<FoundAccount>, Vec<UsageHost>);

const MAX_REMEMBERED: usize = 128;

fn remembered_selector(selector: &str) -> Option<String> {
    (!selector.is_empty()
        && selector.len() <= 128
        && selector
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_:/".contains(&b)))
    .then(|| selector.to_owned())
}

fn remembered_account(row: &Value, identity: UsageIdentity, bound: bool) -> Option<FoundAccount> {
    let selector = match row.get("selector") {
        None | Some(Value::Null) => "discover".to_owned(),
        Some(selector) => remembered_selector(selector.as_str()?)?,
    };
    Some(FoundAccount {
        identity,
        bound,
        selector,
        listed_under_the_source: row.get("own").and_then(Value::as_bool).unwrap_or(true),
        email: rows::email(&row["email"]),
    })
}

fn discovered_kind(source: &Source) -> Option<&'static str> {
    match (&source.credential, source.provider.as_str()) {
        (Credential::Discover, "opencode-go") => Some("opencode-go-credential"),
        (Credential::Discover, "antigravity") => Some("antigravity-subject"),
        _ => None,
    }
}

fn remembered_discovery(
    record: Option<Value>,
    key: &str,
    kind: &str,
    configured: &[UsageHost],
) -> Option<Remembered> {
    let record = record.filter(|record| record["version"] == 1 && record["key"] == key)?;
    let saved = &record["saved"];
    let found = saved["found"]
        .as_array()
        .filter(|rows| rows.len() <= MAX_REMEMBERED)?
        .iter()
        .map(|row| {
            let identity = parse_identity(&row["identity"]).filter(|id| id.kind == kind)?;
            remembered_account(row, identity, row["bound"].as_bool()?)
        })
        .collect::<Option<Vec<_>>>()?;
    let unique = found.iter().enumerate().all(|(index, account)| {
        found[..index]
            .iter()
            .all(|seen| seen.identity != account.identity)
    });
    let hosts = saved["hosts"]
        .as_array()
        .filter(|hosts| unique && hosts.len() == found.len())?
        .iter()
        .map(|host| {
            configured
                .iter()
                .find(|known| known.value() == *host)
                .cloned()
        })
        .collect::<Option<Vec<_>>>()?;
    Some((found, hosts))
}

fn pinned_sources(
    source: &Source,
    kind: &str,
    found: Vec<FoundAccount>,
    copies: &Copies,
    hosts: &[UsageHost],
    entries: &[Source],
    entry_gap: bool,
) -> Vec<(Source, Option<FoundAccount>)> {
    let tool_listed = listed_only_by_its_tool(kind);
    if found.is_empty() {
        return if tool_listed && !copies.is_empty() {
            Vec::new()
        } else {
            vec![(source.clone(), None)]
        };
    }
    let key_entry = |digest: &str| {
        entries.iter().find(|entry| {
            entry.provider == source.provider
                && matches!(&entry.credential, Credential::AacKey { key_id } if key_id == digest)
        })
    };
    let own = tool_listed
        .then(|| {
            found
                .iter()
                .position(|account| account.listed_under_the_source && !account.bound)
        })
        .flatten();
    let entry_row = tool_listed && own.is_none() && entry_gap && copies.is_empty();
    let mut rows: Vec<(Source, Option<FoundAccount>)> = found
        .into_iter()
        .enumerate()
        .filter(|(_, account)| !account.bound)
        .filter_map(|(index, account)| {
            if Some(index) == own {
                return Some((source.clone(), Some(account)));
            }
            let digest = account
                .identity
                .key
                .get(..8)
                .unwrap_or(&account.identity.key)
                .to_owned();
            let entry = key_entry(&digest);
            if entry.is_some_and(|entry| {
                !sources::is_discovered_key_record(entry)
                    || sources::discovered_key_hidden(entry).is_some()
            }) {
                return None;
            }
            let mut pinned = source.clone();
            pinned.id = format!("{}:{digest}", source.id);
            pinned.email = None;
            if tool_listed {
                pinned.label = Some(
                    account
                        .email
                        .clone()
                        .unwrap_or_else(|| "An Antigravity account, not read yet".to_owned()),
                );
            } else {
                pinned.label = Some(format!("Key {digest}"));
            }
            if let Some(host) = hosts.get(index) {
                pinned.platform = host.platform.clone();
                pinned.ssh_host = host.ssh_host.clone();
            }
            if !listed_only_by_its_tool(kind)
                && let Some(metadata) =
                    entry.and_then(|entry| sources::discovered_key_metadata(entry).map(|_| entry))
            {
                pinned.label = metadata
                    .label
                    .clone()
                    .or_else(|| Some(format!("Key {digest}")));
                pinned.email = metadata.email.clone();
            }
            Some((pinned, Some(account)))
        })
        .collect();
    if entry_row {
        rows.insert(0, (source.clone(), None));
    }
    rows
}
fn one_row_per_identity(rows: Vec<Keyed>) -> Vec<Value> {
    let mut dropped = vec![false; rows.len()];
    for index in 0..rows.len() {
        let Some(identity) = rows[index].identity.as_ref().filter(|_| !dropped[index]) else {
            continue;
        };
        for other in index + 1..rows.len() {
            if dropped[other]
                || rows[other].provider != rows[index].provider
                || rows[other].identity.as_ref() != Some(identity)
            {
                continue;
            }
            if rows[index].discovered && !rows[other].discovered {
                dropped[index] = true;
                break;
            }
            dropped[other] = true;
        }
    }
    rows.into_iter()
        .zip(dropped)
        .filter_map(|(keyed, dropped)| (!dropped).then_some(keyed.row))
        .collect()
}

fn cursor_answer(state: &str) -> Option<&'static str> {
    match state {
        "read" => None,
        "key_rejected" => Some("needs_sign_in"),
        _ => Some("provider_error"),
    }
}

impl Producer {
    pub(super) async fn additional(
        &self,
        mut sources: Vec<Source>,
        legacy: bool,
        lists: Lists,
        copies: &Copies,
        now: i64,
        force: bool,
    ) -> Vec<Value> {
        let Lists {
            problem,
            copies_stand_in,
        } = lists;
        use futures_util::{StreamExt, stream};
        let order: Vec<&str> = aac_providers::additional_providers()
            .map(|row| row.id.as_str())
            .collect();
        sources.sort_by_key(|source| {
            order
                .iter()
                .position(|id| *id == source.provider)
                .unwrap_or(order.len())
        });
        let sources = if problem.is_none() {
            self.expand_discovery(sources, legacy, copies).await
        } else {
            sources.into_iter().map(|source| (source, None)).collect()
        };
        let read: Vec<(Source, Option<FoundAccount>, Value)> = stream::iter(sources)
            .filter(|(source, _)| {
                std::future::ready(
                    !(problem.is_some() && copies_stand_in && source.provider == "antigravity"),
                )
            })
            .map(|(source, account)| async move {
                let row = if let Some((status, message)) = problem {
                    let (host, name) = source_host(&source.platform, source.ssh_host.as_deref());
                    let mut row = rows::additional(&source, &host, &name, None);
                    row["status"] = json!(status);
                    row["message"] = json!(message);
                    rows::owner_email(&mut row, &source);
                    row
                } else {
                    self.pinned_row(&source, account.as_ref(), legacy, now, force)
                        .await
                };
                (source, account, row)
            })
            .buffered(3)
            .collect()
            .await;
        if problem.is_none() {
            let failover = self.failover();
            one_row_per_identity(
                read.into_iter()
                    .map(|(source, account, row)| {
                        let mut target =
                            super::failover::additional_target(&self.root, &source, legacy);
                        target.expected_identity = account.map(|account| account.identity);
                        Keyed {
                            provider: source.provider.clone(),
                            discovered: matches!(source.credential, Credential::Discover),
                            identity: failover.reading_identity(&target),
                            row,
                        }
                    })
                    .collect(),
            )
        } else {
            read.into_iter().map(|(_, _, row)| row).collect()
        }
    }

    pub(super) async fn additional_row(
        &self,
        source: &Source,
        legacy: bool,
        now: i64,
        force: bool,
    ) -> Value {
        self.pinned_row(source, None, legacy, now, force).await
    }

    pub(super) async fn expand_discovery(
        &self,
        sources: Vec<Source>,
        legacy: bool,
        copies: &Copies,
    ) -> Vec<(Source, Option<FoundAccount>)> {
        let mut out = Vec::with_capacity(sources.len());
        for source in &sources {
            if sources::is_discovered_key_record(source) {
                continue;
            }
            let Some(kind) = discovered_kind(source) else {
                out.push((source.clone(), None));
                continue;
            };
            let target = super::failover::additional_target(&self.root, source, legacy);
            let failover = self.failover();
            let memory = discovery_memory_key(&failover.key(&target));
            let started = super::now_at_least(0);
            let mut bound = bound_selectors(&sources, source);
            if listed_only_by_its_tool(kind) {
                bound.extend(copies.selectors());
            }
            let known = |selector: &str| {
                copies
                    .identity_of(selector)
                    .map(|key| UsageIdentity {
                        kind: kind.to_owned(),
                        key: key.to_owned(),
                    })
                    .or_else(|| {
                        sources
                            .iter()
                            .filter(|other| *other != source && other.provider == source.provider)
                            .find(|other| saved_selector(other).as_deref() == Some(selector))
                            .and_then(|other| {
                                failover.reading_identity(&super::failover::additional_target(
                                    &self.root, other, legacy,
                                ))
                            })
                    })
            };
            let entry_host = target
                .primary_sources
                .first()
                .map(|primary| primary.host.key())
                .unwrap_or_default();
            let (found, hosts, unread) = match failover
                .discovered_identities_with_hosts(&target, &bound, &bound_hosts(&sources, source))
                .await
            {
                None => (
                    Vec::new(),
                    Vec::new(),
                    vec![Gap {
                        host: entry_host.clone(),
                        selector: "*".to_owned(),
                        named_only: false,
                    }],
                ),
                Some((discovered, hosts)) => {
                    let unread = discovered.unread.clone();
                    (
                        settle_unread(discovered.found, &unread, known),
                        hosts,
                        unread,
                    )
                }
            };
            let configured = self.configured_usage_hosts(&target).await;
            let mut manual: Vec<Option<UsageIdentity>> = sources
                .iter()
                .filter(|other| {
                    *other != source
                        && other.provider == source.provider
                        && saved_selector(other).is_some()
                })
                .map(|other| {
                    failover.reading_identity(&super::failover::additional_target(
                        &self.root, other, legacy,
                    ))
                })
                .collect();
            if listed_only_by_its_tool(kind) {
                manual.extend(copies.keys().map(|key| {
                    Some(UsageIdentity {
                        kind: kind.to_owned(),
                        key: key.clone(),
                    })
                }));
            }
            let (remembered, remembered_hosts) = remembered_discovery(
                self.saved_observation(&memory).await,
                &memory,
                kind,
                &configured,
            )
            .map(|(found, hosts)| (rebind(found, &manual), hosts))
            .unwrap_or_default();
            let entry_selector = super::failover::selector_of(&source.credential);
            let entry_gap = unread.iter().any(|gap| {
                !gap.named_only
                    && gap.host == entry_host
                    && selector_unread(&entry_selector, std::slice::from_ref(&gap.selector))
            });
            let (found, hosts) = the_list(
                found,
                hosts,
                remembered,
                remembered_hosts,
                &unread,
                &entry_selector,
            );
            let found: Vec<FoundAccount> = found
                .into_iter()
                .map(|account| FoundAccount {
                    bound: account.bound || copies.holds(&account.identity.key),
                    ..account
                })
                .collect();
            let record = discovery_record(&memory, &found, &hosts, started);
            self.keep_observation(memory, record).await;
            out.extend(pinned_sources(
                source, kind, found, copies, &hosts, &sources, entry_gap,
            ));
        }
        out
    }

    async fn configured_usage_hosts(
        &self,
        target: &crate::account_usage::coordinator::UsageFailoverTarget,
    ) -> Vec<UsageHost> {
        let mut hosts: Vec<UsageHost> = target
            .primary_sources
            .iter()
            .map(|source| source.host.clone())
            .collect();
        hosts.extend(
            self.agents
                .usage_hosts()
                .await
                .into_iter()
                .map(|host| UsageHost {
                    host: host.id,
                    platform: host.platform.to_owned(),
                    ssh_host: host.alias,
                }),
        );
        hosts
    }

    pub(super) async fn pinned_row(
        &self,
        source: &Source,
        account: Option<&FoundAccount>,
        legacy: bool,
        now: i64,
        force: bool,
    ) -> Value {
        let mut row = self.read_row(source, account, legacy, now, force).await;
        rows::owner_email(&mut row, source);
        row
    }

    async fn read_row(
        &self,
        source: &Source,
        account: Option<&FoundAccount>,
        legacy: bool,
        now: i64,
        force: bool,
    ) -> Value {
        let (host, name) = source_host(&source.platform, source.ssh_host.as_deref());
        let template = || rows::additional(source, &host, &name, None);
        if source.provider == "cursor"
            && let Some(row) = self.cursor_quota(now, template(), force).await
        {
            return row;
        }
        if source.provider == "qwen"
            && let Some(row) = super::web_sessions::collect_qwen(
                &self.root,
                &self.web_sessions,
                source,
                now,
                force,
            )
            .await
        {
            return row;
        }
        if source.provider == "muse"
            && let Some(row) = super::web_sessions::collect_muse(
                &self.root,
                self.home.as_deref(),
                &self.web_sessions,
                source,
                now,
                force,
            )
            .await
        {
            return row;
        }
        let supported = matches!(
            source.credential,
            Credential::Discover
                | Credential::AacKey { .. }
                | Credential::BrowserCapsule { .. }
                | Credential::ConfigHome { .. }
        );
        if !supported {
            return template();
        }
        let mut target = super::failover::additional_target(&self.root, source, legacy);
        target.expected_identity = account.map(|account| account.identity.clone());
        if let (Some(account), Some(primary)) = (account, target.primary_sources.first_mut()) {
            primary.selector = account.selector.clone();
        }
        let mut row = self.failover().collect(&target, &template()).await;
        if source.provider == "opencode-go" {
            let wallet = super::web_sessions::collect_wallet(
                &self.root,
                &self.web_sessions,
                source,
                now,
                force,
            )
            .await;
            super::web_sessions::attach_wallet(&mut row, wallet);
        }
        row
    }

    async fn cursor_quota(&self, now: i64, mut row: Value, force: bool) -> Option<Value> {
        let status = self
            .cursor
            .command(Command::KeyStatus, self.root.clone())
            .await
            .unwrap_or_default();
        if status["present"] == false && status["error"].is_null() {
            let _ = crate::collection_cache::write(
                &self.owners,
                &self.root,
                provider_caches::CURSOR_QUOTA,
                "no-key",
                b"{\"clear\":true}",
            );
            return None;
        }
        let fingerprint = (status["present"] == true)
            .then(|| status["fingerprint"].as_str())
            .flatten()
            .filter(|value| provider_caches::cursor_fingerprint(value));
        if status.is_null() {
            return None;
        }
        let previous = fingerprint.and_then(|fingerprint| {
            provider_caches::cursor_quota(&self.root, fingerprint)
                .ok()
                .flatten()
        });
        if !force
            && let Some(previous) = &previous
            && let Some(checked) = previous["checkedAt"]
                .as_str()
                .and_then(|stamp| aac_views::js::parse_date(stamp).ok().flatten())
            && (0..600_000).contains(&now.saturating_sub(checked))
        {
            let mut cached = previous["account"].clone();
            cached["id"] = row["id"].clone();
            cached["label"] = row["label"].clone();
            return Some(cached);
        }
        let at = aac_num::ecma::to_iso_string(now)?;
        let standing = previous
            .as_ref()
            .and_then(|old| old["refusedWord"].as_str());
        let answer = if fingerprint.is_some() {
            self.cursor
                .command(Command::Quota, self.root.clone())
                .await
                .unwrap_or_default()
        } else {
            Value::Null
        };
        let quota = &answer["quota"];
        let plan = &quota["planUsage"];
        let valid = |field: &str| plan[field].as_f64().filter(|n| n.is_finite() && *n >= 0.0);
        let reset = quota["billingCycleEndMs"]
            .as_i64()
            .and_then(aac_num::ecma::to_iso_string);
        let measure = |key: &str, label: &str, used: f64| {
            json!({
                "key":key,"label":label,"usedPercent":used,"remainingPercent":(100.0-used).max(0.0),
                "resetAt":reset,"windowMinutes":null,"used":null,"limit":null,"unit":null
            })
        };
        row["source"] = json!("Cursor API key");
        row["platform"] = json!(if cfg!(target_os = "macos") {
            "mac"
        } else if cfg!(windows) {
            "windows"
        } else {
            "ubuntu"
        });
        row.as_object_mut()?.remove("host");
        row["fetchedAt"] = json!(at);
        let answer_code = cursor_answer(answer["state"].as_str().unwrap_or(""));
        let accepted = answer_code.is_none()
            && valid("totalPercentUsed").is_some()
            && valid("autoPercentUsed").is_some();
        let refused = if answer_code.is_none() {
            None
        } else if answer["state"] == "key_rejected" {
            Some("cursor_key")
        } else {
            standing
        };
        if let (Some(total), Some(auto)) = (valid("totalPercentUsed"), valid("autoPercentUsed"))
            && accepted
        {
            row["status"] = json!("ok");
            row["message"] = Value::Null;
            row["sampledAt"] = json!(
                answer["readAt"]
                    .as_i64()
                    .and_then(aac_num::ecma::to_iso_string)
                    .unwrap_or_else(|| at.clone())
            );
            row["windows"] = json!([
                measure("plan-reported", "Included usage", total),
                measure("autoPercentUsed", "Cursor models", auto)
            ]);
        } else if let Some(words) = aac_core::usage_words::row_words(answer_code, refused, false) {
            row["status"] = json!(if words.needs_sign_in {
                "needs_sign_in"
            } else {
                "unavailable"
            });
            row["message"] = json!(words.sentence);
            if let Some(badge) = words.badge {
                row["badge"] = json!(badge);
            }
        } else if let Some(old) = previous.as_ref().map(|old| &old["account"]).filter(|old| {
            old["sampledAt"].is_string() && old["windows"].as_array().is_some_and(|w| !w.is_empty())
        }) {
            row["status"] = json!("cached");
            row["sampledAt"] = old["sampledAt"].clone();
            row["windows"] = old["windows"].clone();
            row["message"] = json!(format!(
                "Cursor read failed; showing the cached reading from {}.",
                old["sampledAt"].as_str()?
            ));
        } else {
            row["message"] = json!("Cursor quota could not be read.");
        }
        if let Some(fingerprint) = fingerprint {
            let mut record = json!({"version":1,"fingerprint":fingerprint,"checkedAt":at,
                "account":row});
            if let Some(word) = refused {
                record["refusedWord"] = json!(word);
            }
            let _ = crate::collection_cache::write(
                &self.owners,
                &self.root,
                provider_caches::CURSOR_QUOTA,
                fingerprint.strip_prefix("sha256:")?,
                &aac_views::js_json::write(&record),
            );
        }
        Some(row)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Copies, FoundAccount, Keyed, Lists, UsageHost, UsageIdentity, bound_selectors,
        one_row_per_identity, pinned_sources, rebind, settle_unread, the_list,
    };
    use crate::account_usage::coordinator::{Discovered, Gap};
    use crate::account_usage::sources::{Credential, Source};
    use serde_json::json;

    fn source(id: &str, credential: Credential) -> Source {
        Source {
            id: id.to_owned(),
            provider: "opencode-go".to_owned(),
            platform: "ubuntu".to_owned(),
            ssh_host: None,
            label: Some("OpenCode Go".to_owned()),
            email: None,
            credential,
            created_at: None,
            created_by: None,
            discovered_key: None,
        }
    }

    fn identity(letter: &str) -> UsageIdentity {
        UsageIdentity {
            kind: "opencode-go-credential".to_owned(),
            key: letter.repeat(64),
        }
    }

    fn found(letter: &str, bound: bool) -> FoundAccount {
        FoundAccount {
            identity: identity(letter),
            bound,
            selector: "discover".to_owned(),
            listed_under_the_source: true,
            email: None,
        }
    }

    fn key(id: &str) -> Credential {
        Credential::AacKey {
            key_id: id.to_owned(),
        }
    }

    #[test]
    fn a_remembered_key_is_bound_by_the_entries_configured_now() {
        let remembered = vec![found("a", true), found("b", false), found("c", true)];
        assert_eq!(
            rebind(remembered.clone(), &[Some(identity("b"))]),
            [found("a", false), found("b", true), found("c", false)],
            "every configured entry was read, so only its key is bound"
        );
        assert_eq!(
            rebind(remembered, &[Some(identity("b")), None]),
            [found("a", true), found("b", true), found("c", true)],
            "an entry not read yet may still own a key bound before"
        );
    }

    #[test]
    fn three_distinct_stored_keys_give_three_rows_each_read_once() {
        let sources = [
            source("opencode-go:usage", Credential::Discover),
            source("opencode-go:acct:52f3251b", key("52f3251b")),
            source("opencode-go:acct:2e034ec2", key("2e034ec2")),
        ];
        assert_eq!(
            bound_selectors(&sources, &sources[0]),
            ["aac-key:52f3251b", "aac-key:2e034ec2"]
        );
        let pinned = pinned_sources(
            &sources[0],
            "opencode-go-credential",
            vec![found("a", true), found("b", true), found("c", false)],
            &Copies::default(),
            &[],
            &sources,
            false,
        );
        assert_eq!(pinned.len(), 1);
        assert_eq!(pinned[0].0.id, "opencode-go:usage:cccccccc");
        assert_eq!(pinned[0].0.label.as_deref(), Some("Key cccccccc"));
        assert_eq!(
            pinned[0].1.as_ref().map(|account| account.identity.clone()),
            Some(identity("c"))
        );
        let rows = one_row_per_identity(
            [
                (pinned[0].0.id.as_str(), true, "c"),
                ("opencode-go:acct:52f3251b", false, "b"),
                ("opencode-go:acct:2e034ec2", false, "a"),
            ]
            .into_iter()
            .map(|(id, discovered, letter)| Keyed {
                provider: "opencode-go".to_owned(),
                discovered,
                identity: Some(identity(letter)),
                row: json!({ "id": id }),
            })
            .collect(),
        );
        assert_eq!(
            ids(rows),
            [
                "opencode-go:usage:cccccccc",
                "opencode-go:acct:52f3251b",
                "opencode-go:acct:2e034ec2"
            ]
        );
    }

    #[test]
    fn a_discovery_entry_alone_gives_one_row_per_stored_key() {
        let alone = source("opencode-go:usage", Credential::Discover);
        let pinned = pinned_sources(
            &alone,
            "opencode-go-credential",
            vec![found("a", false), found("b", false), found("c", false)],
            &Copies::default(),
            &[],
            std::slice::from_ref(&alone),
            false,
        );
        let ids: Vec<&str> = pinned.iter().map(|(s, _)| s.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "opencode-go:usage:aaaaaaaa",
                "opencode-go:usage:bbbbbbbb",
                "opencode-go:usage:cccccccc"
            ]
        );
    }

    #[test]
    fn named_keys_add_no_row_and_an_unreadable_store_keeps_the_entry() {
        let entry = source("opencode-go:usage", Credential::Discover);
        assert!(
            pinned_sources(
                &entry,
                "opencode-go-credential",
                vec![found("a", true)],
                &Copies::default(),
                &[],
                std::slice::from_ref(&entry),
                false
            )
            .is_empty()
        );
        let kept = pinned_sources(
            &entry,
            "opencode-go-credential",
            Vec::new(),
            &Copies::default(),
            &[],
            std::slice::from_ref(&entry),
            false,
        );
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].0, entry);
        assert_eq!(kept[0].1, None);
    }

    fn keyed(id: &str, provider: &str, discovered: bool, identity: Option<&str>) -> Keyed {
        Keyed {
            provider: provider.to_owned(),
            discovered,
            identity: identity.map(|key| UsageIdentity {
                kind: "opencode-go-key".to_owned(),
                key: key.repeat(64),
            }),
            row: json!({ "id": id }),
        }
    }

    fn computer(name: &str) -> UsageHost {
        UsageHost {
            host: name.to_owned(),
            platform: "ubuntu".to_owned(),
            ssh_host: None,
        }
    }

    #[test]
    fn a_named_key_that_cannot_be_read_here_still_binds_the_account_that_holds_it() {
        let unread = [Gap {
            host: "b".to_owned(),
            selector: "aac-key:2e034ec2".to_owned(),
            named_only: true,
        }];
        let settled = settle_unread(
            vec![found("a", false), found("b", false)],
            &unread,
            |selector| (selector == "aac-key:2e034ec2").then(|| identity("a")),
        );
        assert_eq!(
            settled,
            [found("a", true), found("b", false)],
            "the key is saved by name on that computer, so its account is not read a second time"
        );
    }

    #[test]
    fn a_named_only_gap_never_keeps_a_remembered_account() {
        let here = computer("a");
        let mut remembered = found("a", false);
        remembered.selector = "aac-key:2e034ec2".to_owned();
        let gaps = [Gap {
            host: here.key(),
            selector: "aac-key:2e034ec2".to_owned(),
            named_only: true,
        }];
        let (list, _) = the_list(
            Vec::new(),
            Vec::new(),
            vec![remembered],
            vec![here],
            &gaps,
            "opencode-go:usage",
        );
        assert!(
            list.is_empty(),
            "a computer asked only for a named key lists nothing for this entry"
        );
    }

    fn ids(rows: Vec<serde_json::Value>) -> Vec<String> {
        rows.iter()
            .map(|row| row["id"].as_str().unwrap_or("").to_owned())
            .collect()
    }

    #[test]
    fn two_entries_of_one_credential_identity_show_one_row() {
        let rows = one_row_per_identity(vec![
            keyed("opencode-go:usage", "opencode-go", true, Some("a")),
            keyed("opencode-go:acct:52f3251b", "opencode-go", false, Some("b")),
            keyed("opencode-go:acct:2e034ec2", "opencode-go", false, Some("a")),
            keyed("zai:acct:1", "zai", false, None),
            keyed("zai:acct:2", "zai", false, None),
            keyed("kimi-code:acct:1", "kimi-code", false, Some("a")),
        ]);
        assert_eq!(
            ids(rows),
            [
                "opencode-go:acct:52f3251b",
                "opencode-go:acct:2e034ec2",
                "zai:acct:1",
                "zai:acct:2",
                "kimi-code:acct:1"
            ]
        );
    }

    #[test]
    fn two_bound_entries_of_one_identity_keep_the_first() {
        let rows = one_row_per_identity(vec![
            keyed("opencode-go:acct:2e034ec2", "opencode-go", false, Some("a")),
            keyed("opencode-go:usage", "opencode-go", true, Some("a")),
            keyed("opencode-go:acct:52f3251b", "opencode-go", false, Some("a")),
        ]);
        assert_eq!(ids(rows), ["opencode-go:acct:2e034ec2"]);
    }

    #[test]
    fn an_unreadable_named_key_stands_in_with_its_last_identity_and_nothing_is_dropped() {
        let discovered = || Discovered {
            found: vec![found("a", false), found("b", true), found("c", false)],
            unread: vec![Gap {
                host: "android".to_owned(),
                selector: "aac-key:2e034ec2".to_owned(),
                named_only: false,
            }],
        };
        let settled = {
            let discovered = discovered();
            settle_unread(discovered.found, &discovered.unread, |selector| {
                (selector == "aac-key:2e034ec2").then(|| identity("a"))
            })
        };
        let entry = source("opencode-go:usage", Credential::Discover);
        let ids: Vec<String> = pinned_sources(
            &entry,
            "opencode-go-credential",
            settled,
            &Copies::default(),
            &[],
            std::slice::from_ref(&entry),
            false,
        )
        .into_iter()
        .map(|(s, _)| s.id)
        .collect();
        assert_eq!(ids, ["opencode-go:usage:cccccccc"]);
        let discovered = discovered();
        assert_eq!(
            settle_unread(discovered.found.clone(), &discovered.unread, |_| None),
            discovered.found,
            "an identity nobody knows binds nothing and drops nothing"
        );
    }

    #[test]
    fn metadata_names_hidden_suppresses_and_adopted_replaces_a_discovered_key() {
        let parent = source("opencode-go:usage", Credential::Discover);
        let mut metadata = source("opencode-go:acct:aaaaaaaa", key("aaaaaaaa"));
        metadata.label = Some("Minae".to_owned());
        metadata.email = Some("minae@example.test".to_owned());
        metadata.discovered_key = Some("metadata".to_owned());
        let mut hidden = source("opencode-go:acct:cccccccc", key("cccccccc"));
        hidden.discovered_key = Some("hidden".to_owned());
        let entries = [parent.clone(), metadata.clone(), hidden];
        let pinned = pinned_sources(
            &parent,
            "opencode-go-credential",
            vec![found("a", false), found("b", false), found("c", false)],
            &Copies::default(),
            &[],
            &entries,
            false,
        );
        assert_eq!(pinned.len(), 2);
        assert_eq!(pinned[0].0.id, "opencode-go:usage:aaaaaaaa");
        assert_eq!(pinned[0].0.label.as_deref(), Some("Minae"));
        assert_eq!(pinned[0].0.email.as_deref(), Some("minae@example.test"));
        assert_eq!(pinned[1].0.id, "opencode-go:usage:bbbbbbbb");
        assert_eq!(pinned[1].0.label.as_deref(), Some("Key bbbbbbbb"));

        let mut adopted = metadata;
        adopted.discovered_key = None;
        adopted.created_at = Some("2026-11-28T00:00:00Z".to_owned());
        adopted.created_by = Some("dashboard".to_owned());
        let entries = [parent.clone(), adopted];
        let pinned = pinned_sources(
            &parent,
            "opencode-go-credential",
            vec![found("a", false), found("b", false)],
            &Copies::default(),
            &[],
            &entries,
            false,
        );
        assert_eq!(pinned.len(), 1);
        assert_eq!(pinned[0].0.id, "opencode-go:usage:bbbbbbbb");
    }

    #[tokio::test]
    async fn unraid_discovers_and_reads_vm_ssh_opencode_go_key_beside_local_keys() {
        use super::{Producer, UsageHost};
        use crate::account_usage::coordinator::{FailoverCoordinator, FailoverDeps};
        use aac_files::registry::Owners;
        use std::sync::{Arc, Mutex};

        struct UnraidAndVm {
            now: std::sync::atomic::AtomicI64,
            collected_hosts: Mutex<Vec<Option<String>>>,
        }

        impl FailoverDeps for UnraidAndVm {
            fn transport<'a>(
                &'a self,
                host: &'a UsageHost,
                request: &'a serde_json::Value,
            ) -> std::pin::Pin<
                Box<dyn std::future::Future<Output = Result<serde_json::Value, ()>> + Send + 'a>,
            > {
                Box::pin(async move {
                    let stored = |locator: &str, selectors: &[&str], letter: &str| {
                        json!({
                            "locator": locator.repeat(64),
                            "selectors": selectors,
                            "revision": "2".repeat(64),
                            "identity": {"kind": "opencode-go-credential", "key": letter.repeat(64)}
                        })
                    };
                    if request["action"] == "inventory" {
                        if host.ssh_host.as_deref() == Some("ubuntu-vm") {
                            return Ok(json!({
                                "version": 1, "action": "inventory",
                                "candidates": [
                                    stored("1", &["discover"], "a"),
                                    stored("2", &["discover"], "c"),
                                ]
                            }));
                        }
                        return Ok(json!({
                            "version": 1, "action": "inventory",
                            "candidates": [
                                stored("9", &["discover", "aac-key:52f3251b"], "a"),
                            ]
                        }));
                    }
                    self.collected_hosts
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(host.ssh_host.clone());
                    let at = aac_num::ecma::to_iso_string(
                        self.now.load(std::sync::atomic::Ordering::Relaxed),
                    )
                    .unwrap_or_else(|| "2026-11-28T21:06:40.000Z".into());
                    Ok(json!({
                        "version": 1, "action": "collect", "candidate": request["candidate"],
                        "failureCode": null,
                        "sample": {
                            "status": "ok",
                            "sampledAt": at,
                            "fetchedAt": at,
                            "windows": [{"key": "weekly", "label": "Weekly", "usedPercent": 19}]
                        }
                    }))
                })
            }

            fn hosts<'a>(
                &'a self,
            ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Vec<UsageHost>> + Send + 'a>>
            {
                Box::pin(async {
                    vec![UsageHost {
                        host: "ubuntu".into(),
                        platform: "ubuntu".into(),
                        ssh_host: Some("ubuntu-vm".into()),
                    }]
                })
            }

            fn now(&self) -> f64 {
                self.now.load(std::sync::atomic::Ordering::Relaxed) as f64
            }
        }

        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonical");
        let owners = Owners::defaults(aac_files::registry::rows().expect("registry"));
        let deps = Arc::new(UnraidAndVm {
            now: std::sync::atomic::AtomicI64::new(1_795_900_000_000),
            collected_hosts: Mutex::default(),
        });
        let mut producer = Producer::new(root, owners.clone());
        producer.failover = Arc::new(FailoverCoordinator::new(deps.clone(), owners));

        let mut meta = source("opencode-go:acct:cccccccc", key("cccccccc"));
        meta.label = Some("Minae".into());
        meta.email = Some("minae@example.test".into());
        meta.discovered_key = Some("metadata".into());

        for discover_ssh in [None, Some("ubuntu-vm")] {
            let now = deps
                .now
                .fetch_add(120_000, std::sync::atomic::Ordering::Relaxed)
                + 120_000;
            let mut discover = source("opencode-go:usage", Credential::Discover);
            discover.ssh_host = discover_ssh.map(str::to_owned);
            let acct2 = source("opencode-go:acct:52f3251b", key("52f3251b"));
            let expanded = producer
                .expand_discovery(
                    vec![discover, acct2, meta.clone()],
                    false,
                    &Copies::default(),
                )
                .await;
            let discovered = expanded
                .iter()
                .find(|(s, _)| s.id == "opencode-go:usage:cccccccc")
                .expect("VM key discovered over SSH");
            assert_eq!(discovered.0.ssh_host.as_deref(), Some("ubuntu-vm"));
            assert_eq!(discovered.0.label.as_deref(), Some("Minae"));
            assert_eq!(discovered.0.email.as_deref(), Some("minae@example.test"));
            assert!(
                !expanded
                    .iter()
                    .any(|(s, _)| s.id == "opencode-go:usage:aaaaaaaa"),
                "bound container key must not duplicate as a discovered row"
            );

            deps.collected_hosts
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
            let row = producer
                .pinned_row(&discovered.0, discovered.1.as_ref(), false, now, true)
                .await;
            assert_eq!(row["id"], "opencode-go:usage:cccccccc");
            assert_eq!(row["status"], "ok");
            assert_eq!(row["label"], "Minae");
            assert_eq!(row["ownerEmail"], "minae@example.test");
            assert_eq!(
                *deps
                    .collected_hosts
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()),
                [Some("ubuntu-vm".to_owned())]
            );
        }
    }

    #[tokio::test]
    async fn unraid_discovers_and_collects_vm_ssh_zai_kimi_and_deduplicates_aac_key() {
        use super::{Producer, UsageHost};
        use crate::account_usage::{
            AccountUsageCache,
            coordinator::{FailoverCoordinator, FailoverDeps},
            producer::CompanionInputs,
        };
        use aac_files::registry::Owners;
        use std::sync::{
            Arc, Mutex,
            atomic::{AtomicBool, AtomicI64, Ordering},
        };

        struct UnraidProviders {
            now: AtomicI64,
            same_zai_key: AtomicBool,
            collected: Mutex<Vec<(String, Option<String>)>>,
        }

        impl FailoverDeps for UnraidProviders {
            fn transport<'a>(
                &'a self,
                host: &'a UsageHost,
                request: &'a serde_json::Value,
            ) -> std::pin::Pin<
                Box<dyn std::future::Future<Output = Result<serde_json::Value, ()>> + Send + 'a>,
            > {
                Box::pin(async move {
                    let provider = request["provider"].as_str().unwrap_or("").to_owned();
                    let stored = |locator: &str, selector: &str, kind: &str, letter: &str| {
                        json!({
                            "locator": locator.repeat(64),
                            "selectors": [selector],
                            "revision": "2".repeat(64),
                            "identity": {"kind": kind, "key": letter.repeat(64)},
                            "email": null,
                            "plan": null
                        })
                    };
                    if request["action"] == "inventory" {
                        if host.ssh_host.as_deref() == Some("ubuntu") {
                            let cand = match provider.as_str() {
                                "zai" => vec![stored("1", "discover", "zai-credential", "a")],
                                "kimi-code" => {
                                    vec![stored("2", "discover", "kimi-code-credential", "b")]
                                }
                                "antigravity" => {
                                    vec![stored("3", "discover", "antigravity-subject", "c")]
                                }
                                _ => vec![],
                            };
                            return Ok(json!({
                                "version": 1, "action": "inventory", "candidates": cand
                            }));
                        }
                        let local = if provider == "zai" {
                            let letter = if self.same_zai_key.load(Ordering::Relaxed) {
                                "a"
                            } else {
                                "e"
                            };
                            vec![stored("9", "aac-key:11223344", "zai-credential", letter)]
                        } else {
                            vec![]
                        };
                        return Ok(json!({
                            "version": 1, "action": "inventory", "candidates": local
                        }));
                    }
                    self.collected
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push((provider.clone(), host.ssh_host.clone()));
                    let at = aac_num::ecma::to_iso_string(self.now.load(Ordering::Relaxed))
                        .unwrap_or_else(|| "2026-11-29T04:00:00.000Z".into());
                    let sample = json!({
                        "status": "ok",
                        "sampledAt": at,
                        "fetchedAt": at,
                        "windows": [{"key": "five_hour", "label": "5-hour", "usedPercent": 17}]
                    });
                    Ok(json!({
                        "version": 1, "action": "collect",
                        "candidate": request["candidate"],
                        "failureCode": null,
                        "sample": sample
                    }))
                })
            }

            fn hosts<'a>(
                &'a self,
            ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Vec<UsageHost>> + Send + 'a>>
            {
                Box::pin(async {
                    vec![UsageHost {
                        host: "ubuntu".into(),
                        platform: "ubuntu".into(),
                        ssh_host: Some("ubuntu".into()),
                    }]
                })
            }

            fn now(&self) -> f64 {
                self.now.load(Ordering::Relaxed) as f64
            }
        }

        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().canonicalize().expect("canonical");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700))
                .expect("root mode");
        }
        let registry_file = root.join("account-usage-accounts.json");
        std::fs::write(
            &registry_file,
            serde_json::to_vec(&json!({
                "version": 2,
                "accounts": [
                    {"id":"zai:usage","provider":"zai","platform":"ubuntu","sshHost":null,"label":null,"credential":{"kind":"discover"},"createdAt":null,"createdBy":"migration"},
                    {"id":"kimi-code:usage","provider":"kimi-code","platform":"ubuntu","sshHost":null,"label":null,"credential":{"kind":"discover"},"createdAt":null,"createdBy":"migration"},
                    {"id":"antigravity:usage","provider":"antigravity","platform":"ubuntu","sshHost":null,"label":null,"credential":{"kind":"discover"},"createdAt":null,"createdBy":"migration"}
                ]
            }))
            .expect("registry json"),
        )
        .expect("write registry");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&registry_file, std::fs::Permissions::from_mode(0o600))
                .expect("registry mode");
        }

        let owners = Owners::defaults(aac_files::registry::rows().expect("registry"));
        let deps = Arc::new(UnraidProviders {
            now: AtomicI64::new(1_795_900_000_000),
            same_zai_key: AtomicBool::new(true),
            collected: Mutex::default(),
        });
        let producer = Producer::new(root.clone(), owners.clone())
            .with_home(None)
            .with_failover(Arc::new(FailoverCoordinator::new(deps.clone(), owners)));

        let discover_source = |provider: &str| Source {
            id: format!("{provider}:usage"),
            provider: provider.to_owned(),
            platform: "ubuntu".to_owned(),
            ssh_host: None,
            label: None,
            email: None,
            credential: Credential::Discover,
            created_at: None,
            created_by: Some("migration".to_owned()),
            discovered_key: None,
        };
        let rows = producer
            .additional(
                vec![
                    discover_source("zai"),
                    discover_source("kimi-code"),
                    discover_source("antigravity"),
                ],
                false,
                Lists {
                    problem: None,
                    copies_stand_in: false,
                },
                &Copies::default(),
                deps.now.load(Ordering::Relaxed),
                false,
            )
            .await;
        for provider in ["zai", "kimi-code", "antigravity"] {
            let id = format!("{provider}:usage");
            let row = rows
                .iter()
                .find(|row| row["id"] == id)
                .unwrap_or_else(|| panic!("missing row {id}"));
            assert_eq!(row["status"], "ok", "{id}: {row}");
            assert_eq!(row["source"], "Verified quota on Ubuntu", "{id}: {row}");
            assert!(
                deps.collected
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .contains(&(provider.to_owned(), Some("ubuntu".to_owned()))),
                "{provider} must collect over VM SSH"
            );
        }

        deps.now.fetch_add(120_000, Ordering::Relaxed);
        deps.collected
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        let cache = AccountUsageCache::default();
        let rechecked = producer
            .recheck(&cache, &CompanionInputs::default(), "zai:usage")
            .await
            .expect("recheck")
            .expect("zai:usage resolves");
        assert_eq!(rechecked["status"], "ok", "{rechecked}");
        assert_eq!(
            *deps.collected.lock().unwrap_or_else(|e| e.into_inner()),
            [("zai".to_owned(), Some("ubuntu".to_owned()))]
        );

        let mut zai_key = discover_source("zai");
        zai_key.id = "zai:acct:11223344".into();
        zai_key.label = Some("Stored Z.ai".into());
        zai_key.credential = key("11223344");
        deps.now.fetch_add(120_000, Ordering::Relaxed);
        let deduped = producer
            .additional(
                vec![discover_source("zai"), zai_key.clone()],
                false,
                Lists {
                    problem: None,
                    copies_stand_in: true,
                },
                &Copies::default(),
                deps.now.load(Ordering::Relaxed),
                false,
            )
            .await;
        assert_eq!(ids(deduped), ["zai:acct:11223344"]);

        deps.same_zai_key.store(false, Ordering::Relaxed);
        deps.now.fetch_add(120_000, Ordering::Relaxed);
        let distinct = producer
            .additional(
                vec![discover_source("zai"), zai_key],
                false,
                Lists {
                    problem: None,
                    copies_stand_in: true,
                },
                &Copies::default(),
                deps.now.load(Ordering::Relaxed),
                false,
            )
            .await;
        assert_eq!(ids(distinct), ["zai:usage", "zai:acct:11223344"]);
    }

    #[cfg(all(test, unix, target_arch = "x86_64"))]
    #[allow(clippy::unwrap_used)]
    mod cursor_refusal {
        use crate::account_usage::cursor::Reader;
        use crate::account_usage::producer::Producer;
        use crate::account_usage::provider_caches;
        use crate::agent_transport::Agents;
        use aac_files::registry::Owners;
        use serde_json::{Value, json};
        use std::os::unix::fs::PermissionsExt as _;
        use std::path::PathBuf;
        use std::sync::Arc;

        const NOW: i64 = 1_795_280_400_000;
        const KEY: &str =
            "The provider no longer accepts the Cursor key; run cursor-key set to replace it.";
        const FINGERPRINT: &str = "sha256:0123456789abcdef";

        fn owners() -> Owners {
            let rows = aac_files::registry::rows().expect("bundled private files");
            let mut files: std::collections::BTreeMap<String, String> = rows
                .iter()
                .map(|row| (row.id.clone(), row.owner.word().to_owned()))
                .collect();
            files.insert(
                provider_caches::CURSOR_QUOTA.to_owned(),
                aac_files::registry::Role::RustService.word().to_owned(),
            );
            Owners::from_boot(rows, &files).expect("the boot answers every row")
        }

        fn badge(row: &Option<Value>) -> Value {
            row.as_ref()
                .and_then(|row| row.get("badge"))
                .cloned()
                .unwrap_or(Value::Null)
        }

        fn said(row: &Option<Value>) -> Value {
            row.as_ref()
                .and_then(|row| row.get("message"))
                .cloned()
                .unwrap_or(Value::Null)
        }

        fn state_of(row: &Option<Value>) -> Value {
            row.as_ref()
                .and_then(|row| row.get("status"))
                .cloned()
                .unwrap_or(Value::Null)
        }

        fn windows(row: &Option<Value>) -> usize {
            row.as_ref()
                .and_then(|row| row["windows"].as_array().map(Vec::len))
                .unwrap_or(0)
        }

        fn template() -> Value {
            json!({"id":"cursor:usage","provider":"cursor","providerLabel":"Cursor","label":"Cursor",
            "status":"unavailable","platform":"ubuntu","host":"ubuntu","windows":[]})
        }

        fn reading(at: i64) -> Value {
            json!({"state":"read","readAt":at,
            "quota":{"planUsage":{"totalPercentUsed":12,"autoPercentUsed":3},"billingCycleEndMs":null}})
        }

        fn no_percentages(at: i64) -> Value {
            json!({"state":"read","readAt":at,
            "quota":{"planUsage":{},"billingCycleStartMs":null,"billingCycleEndMs":null}})
        }

        fn timeout() -> Value {
            json!({"state":"unavailable","cause":"timeout"})
        }

        fn real_429() -> Value {
            json!({"state":"unavailable","cause":"bad_response"})
        }

        struct Lab {
            package: tempfile::TempDir,
            _held: tempfile::TempDir,
            root: PathBuf,
            dir: PathBuf,
        }

        impl Lab {
            fn new() -> Self {
                let package = tempfile::tempdir().unwrap();
                let target = "x86_64-unknown-linux-gnu";
                let dir = package.path().join("dist/native/aac-cursor-account");
                std::fs::create_dir_all(dir.join(target)).unwrap();
                let script = format!(
                    "#!/bin/sh\ncase \"$1\" in key) cat {0}/key.json;; quota) cat {0}/quota.json;; esac\n",
                    dir.display()
                );
                let file = format!("{target}/aac-cursor-account");
                aac_test_support::write_executable(dir.join(&file), &script, 0o755).unwrap();
                std::fs::write(
                    dir.join("manifest.json"),
                    json!({"name":"aac-cursor-account","targets":{target:{
                    "file":file,"size":script.len(),"sha256":aac_core::sha256_hex(script.as_bytes())}}})
                    .to_string(),
                )
                .unwrap();
                let held = tempfile::tempdir().unwrap();
                let root = std::fs::canonicalize(held.path()).unwrap();
                std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
                let lab = Self {
                    package,
                    _held: held,
                    root,
                    dir,
                };
                lab.answer(
                    "key.json",
                    json!({"present":true,"fingerprint":FINGERPRINT}),
                );
                lab
            }

            fn answer(&self, name: &str, value: Value) {
                std::fs::write(self.dir.join(name), format!("{value}\n")).unwrap();
            }

            fn open(&self) -> Producer {
                Producer::shared(
                    self.root.clone(),
                    owners(),
                    Arc::new(Agents::with_default(self.root.clone(), true)),
                    Arc::default(),
                    Arc::new(Reader::at(self.package.path().to_owned())),
                )
            }

            fn record(&self) -> Option<Value> {
                provider_caches::cursor_quota(&self.root, FINGERPRINT).expect("the cache answers")
            }
        }

        #[tokio::test]
        async fn a_refused_cursor_key_keeps_its_words_through_a_429_a_timeout_and_a_restart() {
            let lab = Lab::new();
            lab.answer("quota.json", json!({"state":"key_rejected"}));
            let refused = lab.open().cursor_quota(NOW, template(), true).await;
            assert_eq!(badge(&refused), json!("New key needed"), "{refused:?}");
            assert_eq!(said(&refused), json!(KEY), "{refused:?}");
            assert_eq!(state_of(&refused), json!("needs_sign_in"), "{refused:?}");
            let record = lab.record().expect("the kept refusal");
            assert_eq!(record["refusedWord"], json!("cursor_key"), "{record:?}");

            let restarted = lab
                .open()
                .cursor_quota(NOW + 60_000, template(), false)
                .await;
            assert_eq!(badge(&restarted), json!("New key needed"), "{restarted:?}");
            assert_eq!(said(&restarted), json!(KEY), "{restarted:?}");

            lab.answer("quota.json", real_429());
            let failed = lab
                .open()
                .cursor_quota(NOW + 700_000, template(), true)
                .await;
            assert_eq!(
                badge(&failed),
                json!("New key needed"),
                "the reader's 429 says nothing about the key: {failed:?}"
            );
            assert_eq!(said(&failed), json!(KEY), "{failed:?}");

            lab.answer("quota.json", timeout());
            let timed_out = lab
                .open()
                .cursor_quota(NOW + 1_400_000, template(), true)
                .await;
            assert_eq!(
                badge(&timed_out),
                json!("New key needed"),
                "the key is still the one refused: {timed_out:?}"
            );
            assert_eq!(said(&timed_out), json!(KEY), "{timed_out:?}");

            lab.answer("quota.json", reading(NOW + 2_100_000));
            let read = lab
                .open()
                .cursor_quota(NOW + 2_100_000, template(), true)
                .await;
            assert_eq!(badge(&read), Value::Null, "the key works: {read:?}");
            assert_eq!(state_of(&read), json!("ok"), "{read:?}");

            lab.answer(
                "key.json",
                json!({"present":true,"fingerprint":"sha256:fedcba9876543210"}),
            );
            lab.answer("quota.json", timeout());
            let replaced = lab
                .open()
                .cursor_quota(NOW + 2_160_000, template(), true)
                .await;
            assert_eq!(badge(&replaced), Value::Null, "{replaced:?}");
            assert_ne!(said(&replaced), json!(KEY), "{replaced:?}");

            lab.answer("key.json", json!({"present":false}));
            let gone = lab
                .open()
                .cursor_quota(NOW + 2_800_000, template(), true)
                .await;
            assert_eq!(gone, None, "no key, no row of its own: {gone:?}");
        }

        #[tokio::test]
        async fn a_healthy_cursor_record_writes_the_live_versions_four_fields() {
            let lab = Lab::new();
            lab.answer("quota.json", reading(NOW));
            let row = lab.open().cursor_quota(NOW, template(), true).await;
            assert_eq!(state_of(&row), json!("ok"), "{row:?}");
            let record = lab.record().expect("the kept reading");
            let mut keys: Vec<String> = record
                .as_object()
                .expect("a record of fields")
                .keys()
                .cloned()
                .collect();
            keys.sort();
            assert_eq!(
                keys,
                ["account", "checkedAt", "fingerprint", "version"],
                "live reads a record of exactly these four: {record:?}"
            );
        }

        #[tokio::test]
        async fn a_real_429_after_a_good_reading_keeps_the_cached_numbers() {
            let lab = Lab::new();
            lab.answer("quota.json", reading(NOW));
            let good = lab.open().cursor_quota(NOW, template(), true).await;
            assert_eq!(badge(&good), Value::Null, "{good:?}");
            lab.answer("quota.json", real_429());
            let failed = lab
                .open()
                .cursor_quota(NOW + 700_000, template(), true)
                .await;
            assert_eq!(state_of(&failed), json!("cached"), "{failed:?}");
            assert_eq!(badge(&failed), Value::Null, "{failed:?}");
            assert_eq!(windows(&failed), 2, "{failed:?}");
        }

        #[tokio::test]
        async fn a_cursor_key_that_works_again_ends_the_refusal_without_percentages_too() {
            let lab = Lab::new();
            lab.answer("quota.json", json!({"state":"key_rejected"}));
            let refused = lab.open().cursor_quota(NOW, template(), true).await;
            assert_eq!(badge(&refused), json!("New key needed"), "{refused:?}");

            for step in [700_000_i64, 3_600_000, 86_400_000] {
                lab.answer("quota.json", no_percentages(NOW + step));
                let taken = lab.open().cursor_quota(NOW + step, template(), true).await;
                assert_eq!(badge(&taken), Value::Null, "the key works: {taken:?}");
                assert_eq!(
                    said(&taken),
                    json!("Cursor quota could not be read."),
                    "{taken:?}"
                );
            }

            let never = Lab::new();
            never.answer("quota.json", no_percentages(NOW));
            let first = never.open().cursor_quota(NOW, template(), true).await;
            assert_eq!(badge(&first), Value::Null, "{first:?}");
            assert_eq!(
                said(&first),
                json!("Cursor quota could not be read."),
                "{first:?}"
            );
        }
    }
}
