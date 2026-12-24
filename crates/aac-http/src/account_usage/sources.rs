//! Additional-provider registry admission for the native collector.
use crate::last_readable::{LastReadable, Listed};
use aac_files::read::{Ancestors, Mode, Owner, Read};
use aac_providers::{PROVIDERS, ProviderId};
use aac_views::decline::Decline;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Each source names an existing credential by an opaque selector.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Credential {
    /// Discover the migrated account with the provider's ordinary reader.
    Discover,
    /// AAC-owned key slot.
    AacKey {
        /// Opaque eight-hex slot id.
        key_id: String,
    },
    /// Qwen console session captured by the browser bridge.
    BrowserCapsule {
        /// Default capsule or an opaque eight-hex id.
        capsule_id: String,
    },
    /// Scoped config home.
    ConfigHome {
        /// Opaque eight-hex id.
        home_id: String,
    },
    /// Antigravity runtime profile.
    AntigravityProfile {
        /// Profile name from the Antigravity registry.
        profile_id: String,
    },
}

/// The source selector passed to the account readers.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Source {
    /// Stable account id.
    pub id: String,
    /// Provider id from the common table.
    pub provider: String,
    /// Helper OS platform, independent of the selected desktop.
    pub platform: String,
    /// Configured SSH alias. None means local.
    pub ssh_host: Option<String>,
    /// Label the owner chose.
    pub label: Option<String>,
    /// An email the owner typed for an account whose provider reports none. Display only:
    /// never an identity, attribution, sign-in or match key, and never over a provider email.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// Credential selector.
    pub credential: Credential,
    /// Original creation stamp.
    pub created_at: Option<String>,
    /// Origin of the registry entry.
    pub created_by: Option<String>,
    /// Display/hide state for one externally discovered OpenCode Go key before Replace key
    /// adopts it: `"metadata"` holds its owner name/email, `"hidden"` suppresses it in AAC
    /// without touching the other app's store. Absent on normal accounts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovered_key: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Registry {
    version: u32,
    accounts: Vec<Source>,
}

/// A proven absent or ready registry. An unreadable or unproved registry is a decline.
pub enum Sources {
    /// There is no v2 file. The caller can resolve v1.
    Legacy,
    /// Valid v2 data, including an explicitly empty account list.
    V2(Vec<Source>),
}

fn hex8(s: &str) -> bool {
    s.len() == 8
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn alias(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn additional(word: &str) -> Option<ProviderId> {
    PROVIDERS
        .iter()
        .find(|p| {
            p.dashboard
                && !matches!(p.id, ProviderId::Codex | ProviderId::Claude)
                && p.id.as_str() == word
        })
        .map(|p| p.id)
}

pub(crate) fn is_additional_account_id(id: &str) -> bool {
    let Some((provider, selector)) = id.split_once(':') else {
        return false;
    };
    additional(provider).is_some()
        && (selector == "usage" || selector.strip_prefix("acct:").is_some_and(hex8))
}

pub(crate) fn discovered_key_metadata(source: &Source) -> Option<&str> {
    discovered_key_state(source, "metadata")
}

pub(crate) fn discovered_key_hidden(source: &Source) -> Option<&str> {
    discovered_key_state(source, "hidden")
}

pub(crate) fn is_discovered_key_record(source: &Source) -> bool {
    source.discovered_key.is_some()
}

fn discovered_key_state<'a>(source: &'a Source, state: &str) -> Option<&'a str> {
    if source.provider != "opencode-go" || source.discovered_key.as_deref() != Some(state) {
        return None;
    }
    let Credential::AacKey { key_id } = &source.credential else {
        return None;
    };
    (source.id == format!("opencode-go:acct:{key_id}")).then_some(key_id.as_str())
}

pub(crate) fn valid_label(label: &str) -> bool {
    (1..=48).contains(&label.chars().count())
        && label
            .chars()
            .any(|c| !crate::claude_account_store::is_js_space(c))
        && printable(label)
}

pub(crate) fn valid_owner_email(email: &str) -> bool {
    let Some((local, domain)) = email.split_once('@') else {
        return false;
    };
    let Some((name, suffix)) = domain.rsplit_once('.') else {
        return false;
    };
    email.chars().count() <= 254
        && !local.is_empty()
        && !name.is_empty()
        && !suffix.is_empty()
        && !domain.contains('@')
        && !email.chars().any(|c| {
            c.is_whitespace() || c.is_control() || crate::claude_account_store::is_js_space(c)
        })
        && printable(email)
}

fn printable(text: &str) -> bool {
    use std::sync::LazyLock;
    static UNPRINTABLE: LazyLock<Option<regex::Regex>> =
        LazyLock::new(|| regex::Regex::new(r"[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]").ok());
    UNPRINTABLE
        .as_ref()
        .is_some_and(|pattern| !pattern.is_match(text))
}

impl Source {
    fn check(&self, provider: ProviderId) -> Result<Option<(&'static str, &str)>, Decline> {
        let discover = format!("{}:usage", self.provider);
        let prefix = format!("{}:acct:", self.provider);
        if (self.id != discover && !self.id.strip_prefix(&prefix).is_some_and(hex8))
            || !["mac", "windows", "ubuntu"].contains(&self.platform.as_str())
            || self.ssh_host.as_deref().is_some_and(|s| !alias(s))
            || self.label.as_deref().is_some_and(|s| !valid_label(s))
            || self.email.as_deref().is_some_and(|s| !valid_owner_email(s))
            || self
                .created_by
                .as_deref()
                .is_some_and(|s| !["migration", "dashboard"].contains(&s))
        {
            return Err(Decline::Shape);
        }
        if let Some(stamp) = &self.created_at
            && (!stamp.contains('T')
                || !stamp.as_bytes().get(16).is_some_and(|b| *b == b':')
                || aac_views::js::parse_date(stamp)
                    .map_err(|_| Decline::Date)?
                    .is_none())
        {
            return Err(Decline::Date);
        }
        if let Some(state) = self.discovered_key.as_deref() {
            let valid = provider == ProviderId::OpencodeGo
                && matches!(state, "metadata" | "hidden")
                && self.created_at.is_none()
                && self.created_by.is_none()
                && matches!(&self.credential, Credential::AacKey { key_id } if self.id == format!("opencode-go:acct:{key_id}"));
            if !valid {
                return Err(Decline::Shape);
            }
        }
        match &self.credential {
            Credential::Discover
                if self.id == discover && self.created_by.as_deref() != Some("dashboard") =>
            {
                Ok((provider == ProviderId::Qwen).then_some(("capsule", "default")))
            }
            Credential::AacKey { key_id } if provider.row().key_store && hex8(key_id) => {
                Ok(Some(("key", key_id)))
            }
            Credential::BrowserCapsule { capsule_id }
                if provider == ProviderId::Qwen
                    && (capsule_id == "default" || hex8(capsule_id)) =>
            {
                Ok(Some(("capsule", capsule_id)))
            }
            Credential::ConfigHome { home_id }
                if matches!(provider, ProviderId::Muse | ProviderId::KimiCode) && hex8(home_id) =>
            {
                Ok(Some(("home", home_id)))
            }
            Credential::AntigravityProfile { profile_id }
                if provider == ProviderId::Antigravity
                    && (1..=48).contains(&profile_id.len())
                    && profile_id.as_bytes()[0].is_ascii_lowercase()
                    && profile_id.bytes().all(|b| {
                        b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b)
                    }) =>
            {
                Ok(Some(("profile", profile_id)))
            }
            _ => Err(Decline::Shape),
        }
    }
}

/// Parse the bounded v2 file before any registry-backed action.
pub fn parse_registry(bytes: &[u8]) -> Result<Vec<Source>, Decline> {
    let registry: Registry = crate::json_object::from_slice(bytes, &["version", "accounts"])
        .map_err(|_| Decline::Shape)?;
    if registry.version != 2 || registry.accounts.len() > 64 {
        return Err(Decline::Shape);
    }
    let mut ids = BTreeSet::new();
    let mut references = BTreeSet::new();
    let mut per_provider = BTreeMap::new();
    for source in &registry.accounts {
        let provider = additional(&source.provider).ok_or(Decline::Shape)?;
        let count = per_provider.entry(source.provider.as_str()).or_insert(0);
        *count += 1;
        if *count > 16
            || !ids.insert(source.id.as_str())
            || source
                .check(provider)?
                .is_some_and(|reference| !references.insert((source.provider.as_str(), reference)))
        {
            return Err(Decline::Shape);
        }
    }
    Ok(registry.accounts)
}

/// Read the active registry under the boot root through the shared file policy. A damaged
/// v2 file declines and never turns into a legacy or an empty registry.
pub fn read_registry(root: &Path) -> Result<Sources, Decline> {
    let (file, policy) =
        crate::registered::file(root, "account-registry").ok_or(Decline::Internal)?;
    let policy = policy
        .mode(Mode::Private)
        .owner(Owner::Mine)
        .ancestors(Ancestors::NoLinkBelow(root));
    match aac_files::read::read(&file, &policy) {
        Read::Absent => Ok(Sources::Legacy),
        Read::Bytes(bytes, _) => parse_registry(&bytes).map(Sources::V2),
        _ => Err(Decline::Unsupported),
    }
}

#[derive(Clone)]
pub(crate) struct AccountList {
    pub(crate) sources: Vec<Source>,
    pub(crate) legacy: bool,
}

static ACCOUNT_LISTS: LastReadable<AccountList> = LastReadable::new();

type Problem = (&'static str, &'static str);

fn current(root: &Path) -> Result<Option<AccountList>, Problem> {
    match read_registry(root) {
        Ok(Sources::V2(sources)) => Ok(Some(AccountList {
            sources,
            legacy: false,
        })),
        Ok(Sources::Legacy) => {
            let (sources, valid, present) = legacy_list(Some(root));
            if !valid {
                Err(("error", "Account usage source configuration is invalid."))
            } else if present {
                Ok(Some(AccountList {
                    sources,
                    legacy: true,
                }))
            } else {
                Ok(None)
            }
        }
        Err(_) => Err(("unavailable", "Account list could not be read safely.")),
    }
}

fn empty_list() -> AccountList {
    AccountList {
        sources: legacy(None).0,
        legacy: true,
    }
}

pub(crate) fn listed(root: &Path) -> Listed<AccountList, Problem> {
    ACCOUNT_LISTS.listed(root, empty_list, |_| current(root))
}

pub(crate) fn account_removed(root: &Path) {
    ACCOUNT_LISTS.after_removal(root, empty_list, |_| current(root));
}

pub(crate) fn legacy(root: Option<&Path>) -> (Vec<Source>, bool) {
    let (sources, valid, _) = legacy_list(root);
    (sources, valid)
}

fn legacy_list(root: Option<&Path>) -> (Vec<Source>, bool, bool) {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Override {
        provider: String,
        platform: String,
        ssh_host: Option<String>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Manifest {
        version: u32,
        sources: Vec<Override>,
    }
    let read = root.map(|root| {
        let file = root.join("account-usage-sources.json");
        let policy =
            aac_files::read::ReadPolicy::capped(32 * 1024).ancestors(Ancestors::NoLinkBelow(root));
        aac_files::read::read(&file, &policy)
    });
    let order: Vec<&str> = aac_providers::additional_providers()
        .map(|row| row.id.as_str())
        .collect();
    let present = matches!(&read, Some(Read::Bytes(..)));
    let mut valid = matches!(&read, None | Some(Read::Absent));
    let mut overrides = BTreeMap::new();
    let config = match read {
        Some(Read::Bytes(bytes, _)) => serde_json::from_slice::<Manifest>(&bytes).ok(),
        _ => None,
    };
    if let Some(config) = config.filter(|c| c.version == 1 && c.sources.len() <= order.len()) {
        valid = true;
        for row in config.sources {
            if !order.contains(&row.provider.as_str())
                || !["mac", "windows", "ubuntu"].contains(&row.platform.as_str())
                || row.ssh_host.as_deref().is_some_and(|s| !alias(s))
                || overrides.insert(row.provider.clone(), row).is_some()
            {
                overrides.clear();
                valid = false;
                break;
            }
        }
    }
    let sources = order
        .into_iter()
        .map(|provider| {
            let entry = overrides.remove(provider);
            Source {
                id: format!("{provider}:usage"),
                provider: provider.into(),
                platform: entry
                    .as_ref()
                    .map_or_else(|| "ubuntu".into(), |row| row.platform.clone()),
                ssh_host: entry.and_then(|row| row.ssh_host),
                label: None,
                email: None,
                credential: Credential::Discover,
                created_at: None,
                created_by: None,
                discovered_key: None,
            }
        })
        .collect();
    (sources, valid, present)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn default_qwen_capsule_cannot_be_reused_by_a_second_registry_row() {
        let migrated = json!({"id":"qwen:usage","provider":"qwen","platform":"ubuntu","credential":{"kind":"discover"}});
        let capsule = json!({"id":"qwen:acct:1234abcd","provider":"qwen","platform":"mac","credential":{"kind":"browser-capsule","capsuleId":"default"}});
        let bytes =
            |rows| serde_json::to_vec(&json!({"version":2,"accounts":rows})).expect("fixture");
        assert_eq!(
            parse_registry(&bytes(vec![migrated.clone()]))
                .expect("migration")
                .len(),
            1
        );
        assert_eq!(
            parse_registry(&bytes(vec![migrated, capsule])),
            Err(Decline::Shape)
        );
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn a_registry_entry_takes_an_optional_owner_email() {
        let bytes =
            |rows| serde_json::to_vec(&json!({"version":2,"accounts":rows})).expect("fixture");
        let entry = json!({"id":"opencode-go:acct:0123abcd","provider":"opencode-go","platform":"ubuntu",
            "label":"Account 2","credential":{"kind":"aac-key","keyId":"0123abcd"}});
        let plain = parse_registry(&bytes(vec![entry.clone()])).expect("plain");
        assert_eq!(plain[0].email, None);
        assert!(
            serde_json::to_value(&plain[0])
                .unwrap()
                .get("email")
                .is_none()
        );
        let mut named = entry.clone();
        named["email"] = json!("go@example.com");
        let parsed = parse_registry(&bytes(vec![named])).expect("named");
        assert_eq!(parsed[0].email.as_deref(), Some("go@example.com"));
        assert_eq!(
            serde_json::to_value(&parsed[0]).unwrap()["email"],
            "go@example.com"
        );
        for bad in ["nope", "a b@example.com", "a@b"] {
            let mut broken = entry.clone();
            broken["email"] = json!(bad);
            assert_eq!(
                parse_registry(&bytes(vec![broken])),
                Err(Decline::Shape),
                "{bad}"
            );
        }
        assert!(valid_owner_email("first.last+tag@sub.example.co"));
        assert!(!valid_owner_email("me@example.com\u{200b}"));
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn discovered_key_state_is_optional_and_validated() {
        let bytes =
            |rows| serde_json::to_vec(&json!({"version":2,"accounts":rows})).expect("fixture");
        let base = json!({
            "id":"opencode-go:acct:0123abcd","provider":"opencode-go","platform":"ubuntu",
            "label":"Minae","email":"minae@example.test",
            "credential":{"kind":"aac-key","keyId":"0123abcd"}
        });
        let plain = parse_registry(&bytes(vec![base.clone()])).expect("normal key");
        assert!(!is_discovered_key_record(&plain[0]));
        assert!(
            serde_json::to_value(&plain[0])
                .unwrap()
                .get("discoveredKey")
                .is_none()
        );

        let mut meta = base.clone();
        meta["discoveredKey"] = json!("metadata");
        let parsed = parse_registry(&bytes(vec![meta])).expect("metadata");
        assert_eq!(discovered_key_metadata(&parsed[0]), Some("0123abcd"));
        assert_eq!(discovered_key_hidden(&parsed[0]), None);
        assert!(is_discovered_key_record(&parsed[0]));

        let mut hidden = base.clone();
        hidden["discoveredKey"] = json!("hidden");
        let parsed = parse_registry(&bytes(vec![hidden])).expect("hidden");
        assert_eq!(discovered_key_hidden(&parsed[0]), Some("0123abcd"));
        assert_eq!(discovered_key_metadata(&parsed[0]), None);

        for invalid in [
            json!({"id":"opencode-go:acct:0123abcd","provider":"opencode-go","platform":"ubuntu","credential":{"kind":"aac-key","keyId":"0123abcd"},"discoveredKey":"bogus"}),
            json!({"id":"opencode-go:acct:0123abcd","provider":"opencode-go","platform":"ubuntu","credential":{"kind":"aac-key","keyId":"0123abcd"},"createdBy":"dashboard","discoveredKey":"metadata"}),
            json!({"id":"zai:acct:0123abcd","provider":"zai","platform":"ubuntu","credential":{"kind":"aac-key","keyId":"0123abcd"},"discoveredKey":"metadata"}),
            json!({"id":"opencode-go:usage","provider":"opencode-go","platform":"ubuntu","credential":{"kind":"discover"},"discoveredKey":"hidden"}),
        ] {
            assert_eq!(parse_registry(&bytes(vec![invalid])), Err(Decline::Shape));
        }
    }
}
