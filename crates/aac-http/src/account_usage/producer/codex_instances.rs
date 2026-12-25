use super::{inventory_complete, reading, rows, valid_candidate};
use aac_files::login_rollback::{CodexPin, Switch};
use serde_json::{Value, json};
use std::{borrow::Cow, collections::BTreeMap};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Saved,
    Instance(BTreeMap<String, CodexPin>),
    Damaged,
}

pub(super) fn mode(read: Option<Result<Option<Switch>, aac_core::Failure>>) -> Mode {
    match read {
        Some(Ok(None)) => Mode::Saved,
        Some(Ok(Some(switch))) => switch.codex.map_or(Mode::Saved, Mode::Instance),
        _ => Mode::Damaged,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Unavailable {
    Damaged,
    Unpinned,
    PinOnly,
    NotListed,
    NoLogin,
    LoginUnreadable,
    Held,
    FallbackListUnreadable,
    FallbackComputersUnreadable(Vec<String>),
    NotListedThen(Box<Unavailable>),
    RouteRefused(aac_status::computers::RouteRefusal),
}

impl Unavailable {
    fn message(&self) -> Cow<'static, str> {
        let message = match self {
            Unavailable::Damaged => {
                "The Central Logins switch file cannot be read, so no Codex login is read."
            }
            Unavailable::Unpinned => {
                "This profile has no step-3 account pin, so AAC does not read it now. Reload to check the Codex accounts. Remove it if Remove is offered. If it is the only account, add another account before you remove it; if it is the default account, it cannot be removed here. Add it again if you want it."
            }
            Unavailable::PinOnly => {
                "Pinned in step 3 but missing from the profile list. Repair it through Add account or remove it."
            }
            Unavailable::NotListed => "The Codex logins on this computer could not be listed.",
            Unavailable::NoLogin => {
                "No T3 Codex instance on this computer is signed in to this account."
            }
            Unavailable::LoginUnreadable => {
                "A Codex login on this computer cannot be read, so AAC does not say this account is signed out."
            }
            Unavailable::Held => {
                "This Codex account is rate limited, so AAC waits before looking for it on other computers."
            }
            Unavailable::FallbackListUnreadable => {
                "The list of fallback computers for Codex could not be read."
            }
            Unavailable::FallbackComputersUnreadable(computers) => {
                return format!(
                    "Codex logins could not be checked on these fallback computers: {}.",
                    computers.join(", ")
                )
                .into();
            }
            Unavailable::NotListedThen(then) => {
                return format!("{} {}", Unavailable::NotListed.message(), then.message()).into();
            }
            Unavailable::RouteRefused(reason) => reason.message(),
        };
        message.into()
    }

    pub(super) fn after_unlisted_primary(self) -> Unavailable {
        match self {
            Unavailable::NoLogin => Unavailable::NotListed,
            then => Unavailable::NotListedThen(Box::new(then)),
        }
    }

    pub(super) fn may_show_last_good(&self) -> bool {
        matches!(
            self,
            Unavailable::NotListed
                | Unavailable::NotListedThen(_)
                | Unavailable::LoginUnreadable
                | Unavailable::Held
                | Unavailable::FallbackListUnreadable
                | Unavailable::FallbackComputersUnreadable(_)
        )
    }
}

pub(super) struct LastGood {
    reading: Value,
    shown: Value,
    host: (String, String),
}

impl LastGood {
    pub(super) fn host(&self) -> &str {
        &self.host.0
    }
}

pub(super) struct Computers {
    pub(super) configured: Option<Vec<(String, String)>>,
}

impl Computers {
    pub(super) fn new(configured: Option<Vec<(String, String)>>) -> Self {
        Self {
            configured: configured.map(display_labels),
        }
    }

    pub(super) fn named(&self, id: &str) -> (String, String) {
        let label = self
            .label(id)
            .unwrap_or_else(|| aac_status::computers::machine_label(id).to_owned());
        (id.to_owned(), label)
    }

    pub(super) fn label(&self, id: &str) -> Option<String> {
        match &self.configured {
            Some(computers) => computers
                .iter()
                .find(|(known, _)| known == id)
                .map(|(_, label)| label.clone()),
            None => aac_status::computers::computer(id)
                .map(|_| aac_status::computers::machine_label(id).to_owned()),
        }
    }
}

fn unreadable(inventory: &Option<Value>) -> Option<&[Value]> {
    inventory
        .as_ref()?
        .get("unreadable")?
        .as_array()
        .map(Vec::as_slice)
        .filter(|keys| !keys.is_empty())
}

pub(super) fn homes_unreadable(inventory: &Option<Value>) -> bool {
    unreadable(inventory).is_some()
}

pub(super) fn identity(pin: &CodexPin) -> Value {
    json!({"kind":"codex-principal-v1","key":pin.identity})
}

pub(super) fn last_good_record(
    key: &str,
    pin: &CodexPin,
    login: &Value,
    reading: &Value,
    host: (&str, &str),
) -> Value {
    reading::saved_record(
        key,
        &identity(pin),
        reading,
        json!({"email":login["email"],"plan":login["plan"]}),
        Some(host),
    )
}

pub(super) fn last_good(
    record: Option<Value>,
    key: &str,
    pin: &CodexPin,
    now: i64,
    computers: &Computers,
    primary: (&str, &str),
) -> Option<LastGood> {
    let saved = reading::saved(record, key, &identity(pin), now)?;
    let host = match saved.host {
        None => (primary.0.to_owned(), primary.1.to_owned()),
        Some((id, _)) if id == primary.0 => (id, primary.1.to_owned()),
        Some((id, _)) => {
            let label = computers.label(&id)?;
            (id, label)
        }
    };
    let email = rows::email(&saved.shown["email"])
        .filter(|email| email.eq_ignore_ascii_case(&pin.email))
        .unwrap_or_else(|| pin.email.clone());
    Some(LastGood {
        shown: json!({"email":email,"plan":saved.shown["plan"]}),
        reading: saved.reading,
        host,
    })
}

pub(super) fn from_computer(row: &mut Value, id: &str, label: &str) {
    row["source"] = json!(format!("Codex T3 login on {label}"));
    row["host"] = json!(id);
    row["hostLabel"] = json!(label);
}

fn selectors(row: &Value) -> impl Iterator<Item = &str> {
    row["selectors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

fn tool_owned(row: &Value) -> bool {
    selectors(row).any(|s| s == "t3" || s == "discover")
        && selectors(row).all(|s| !s.starts_with("codex-profile:") || s == "codex-profile:default")
}

pub(super) fn display_labels(computers: Vec<(String, String)>) -> Vec<(String, String)> {
    let shown: Vec<String> = computers
        .iter()
        .map(|(id, label)| match label.trim() {
            "" => id.clone(),
            label => label.to_owned(),
        })
        .collect();
    computers
        .into_iter()
        .zip(&shown)
        .map(|((id, _), name)| {
            let repeated = shown.iter().filter(|other| *other == name).count() > 1;
            let label = if repeated && *name != id {
                format!("{name} ({id})")
            } else {
                name.clone()
            };
            (id, label)
        })
        .collect()
}

pub(super) fn own_login<'a>(
    inventory: &'a Option<Value>,
    pin: &CodexPin,
) -> Result<&'a Value, Unavailable> {
    let raw = inventory.as_ref().ok_or(Unavailable::NotListed)?;
    if raw["version"] != 1 || raw["action"] != "inventory" || raw["failed"] == true {
        return Err(Unavailable::NotListed);
    }
    let readable: Vec<&Value> = raw["candidates"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| {
            tool_owned(row)
                && valid_candidate(row, "codex")
                && row["identity"]["kind"] == "codex-principal-v1"
                && row["identity"]["key"] == pin.identity.as_str()
        })
        .collect();
    if let Some(login) = raw["logins"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|login| {
            readable
                .iter()
                .find(|row| row["locator"] == login["locator"])
        })
    {
        return Ok(login);
    }
    if let Some(login) = readable.iter().min_by_key(|row| row["locator"].as_str()) {
        return Ok(login);
    }
    if unreadable(inventory).is_some() {
        return Err(Unavailable::LoginUnreadable);
    }
    if !inventory_complete(inventory, "t3") || !inventory_complete(inventory, "discover") {
        return Err(Unavailable::NotListed);
    }
    Err(Unavailable::NoLogin)
}

pub(super) fn active<'a>(
    inventory: &Option<Value>,
    pins: &BTreeMap<String, CodexPin>,
    profiles: impl Iterator<Item = (&'a str, &'a str)>,
) -> Option<String> {
    let own = inventory
        .as_ref()?
        .get("candidates")?
        .as_array()?
        .iter()
        .find(|row| selectors(row).any(|s| s == "discover") && valid_candidate(row, "codex"))?;
    profiles
        .filter(|(name, _)| {
            pins.get(*name)
                .is_some_and(|pin| own["identity"]["key"] == pin.identity.as_str())
        })
        .max_by(|a, b| a.1.cmp(b.1))
        .map(|(name, _)| name.to_owned())
}

const SOURCE: &str = "Codex T3 login on Ubuntu";

pub(super) fn unavailable_row(
    name: &str,
    why: Unavailable,
    pin: Option<&CodexPin>,
    display: Option<&str>,
) -> Value {
    let shown = json!({"email": pin.map(|p| p.email.as_str()), "plan": null});
    let mut row = rows::codex(name, false, false, Some(&shown), None, None, display);
    row["source"] = json!(SOURCE);
    row["message"] = json!(why.message());
    row
}

pub(super) fn the_other_home_this_row_may_offer(
    inventory: Option<&Value>,
    pins: &BTreeMap<String, CodexPin>,
    pin: &CodexPin,
    read: &str,
) -> Option<Value> {
    let shared_address = pins.values().any(|other| {
        other.identity != pin.identity && other.email.eq_ignore_ascii_case(&pin.email)
    });
    inventory?
        .get("homes")?
        .as_array()?
        .iter()
        .find(|home| {
            home["locator"].as_str() != Some(read)
                && home["offers"].as_array().is_some_and(|offers| {
                    offers.iter().any(|offer| {
                        offer["needsSignIn"] == true
                            && offer["identity"].as_str() == Some(pin.identity.as_str())
                            && !(shared_address && offer["proof"] == "name")
                    })
                })
        })
        .map(|home| json!({"key": home["key"], "kind": home["kind"]}))
}

pub(super) fn failure_words(failure: Option<&str>) -> Option<&'static str> {
    match failure {
        Some("renewed-refused") => {
            Some("OpenAI refuses AAC's reading although Codex renewed the login.")
        }
        Some("shared-login") => Some(
            "AAC does not renew this login: two folders on that computer hold one login. \
             Sign in again repairs it.",
        ),
        _ => None,
    }
}

pub(super) fn last_good_row(
    name: &str,
    active: bool,
    cached: &LastGood,
    failure: Option<&str>,
    display: Option<&str>,
    other_home: Option<&Value>,
) -> Value {
    let mut row = rows::codex(
        name,
        active,
        false,
        Some(&cached.shown),
        Some(&cached.reading),
        None,
        display,
    );
    if let Some(words) = failure_words(failure) {
        row["message"] = json!(words);
    }
    if let Some(other) = other_home {
        row["otherHome"] = other.clone();
    }
    from_computer(&mut row, &cached.host.0, &cached.host.1);
    row
}

pub(super) fn read_row(
    name: &str,
    active: bool,
    login: &Value,
    sample: Option<&Value>,
    failure: Option<&str>,
    display: Option<&str>,
) -> Value {
    let refused = failure == Some("needs_sign_in")
        || sample.is_some_and(|reading| reading["status"] == "needs_sign_in");
    let mut row = rows::codex(name, active, refused, Some(login), sample, None, display);
    row["source"] = json!(SOURCE);
    if refused {
        row["message"] = json!(
            "OpenAI no longer accepts this Codex login, so it cannot be renewed. Use Sign in again."
        );
    }
    if let Some(words) = failure_words(failure) {
        row["message"] = json!(words);
    }
    row
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UnpinnedCodexCandidate {
    pub identity: String,
    pub email: String,
    pub plan: Option<String>,
    pub host: String,
    pub host_label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pinned_name: Option<String>,
}

pub(crate) fn collect_unpinned_from_inventory(
    inventory: &Option<Value>,
    pins: &BTreeMap<String, CodexPin>,
    existing_emails: &[String],
    host: &str,
    host_label: &str,
    seen: &mut BTreeMap<String, (String, UnpinnedCodexCandidate)>,
) -> bool {
    if !inventory_complete(inventory, "t3") || !inventory_complete(inventory, "discover") {
        return false;
    }
    let Some(rows) = inventory
        .as_ref()
        .and_then(|raw| raw["candidates"].as_array())
    else {
        return false;
    };
    for row in rows {
        if !tool_owned(row)
            || !valid_candidate(row, "codex")
            || row["identity"]["kind"] != "codex-principal-v1"
        {
            continue;
        }
        let Some(identity) = row["identity"]["key"]
            .as_str()
            .filter(|s| aac_files::login_rollback::valid_codex_identity(s))
        else {
            continue;
        };
        let Some(email) = row["email"]
            .as_str()
            .map(str::trim)
            .filter(|e| aac_files::login_rollback::valid_codex_email(e))
        else {
            continue;
        };
        let Some(locator) = row["locator"].as_str() else {
            continue;
        };
        if pins
            .values()
            .any(|pin| pin.identity == identity || pin.email.eq_ignore_ascii_case(email))
            || existing_emails
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(email))
        {
            continue;
        }
        let plan = row["plan"]
            .as_str()
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_owned);
        let replace = seen
            .get(identity)
            .is_none_or(|(cur_loc, _)| locator < cur_loc.as_str());
        if replace {
            seen.insert(
                identity.to_owned(),
                (
                    locator.to_owned(),
                    UnpinnedCodexCandidate {
                        identity: identity.to_owned(),
                        email: email.to_owned(),
                        plan,
                        host: host.to_owned(),
                        host_label: host_label.to_owned(),
                        pinned_name: None,
                    },
                ),
            );
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(c: char) -> String {
        c.to_string().repeat(64)
    }

    fn login(selectors: &[&str], identity: char, locator: char, email: &str) -> Value {
        json!({"locator":key(locator),"selectors":selectors,
            "identity":{"kind":"codex-principal-v1","key":key(identity)},
            "revision":key('c'),"email":email,"plan":"plus"})
    }

    fn pin(identity: char) -> CodexPin {
        CodexPin {
            identity: key(identity),
            email: "work@example.test".into(),
        }
    }

    fn inventory(rows: Vec<Value>) -> Option<Value> {
        Some(json!({"version":1,"action":"inventory","candidates":rows}))
    }

    fn set_mode(path: &std::path::Path, mode: u32) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
                .expect("fixture mode");
        }
        #[cfg(not(unix))]
        let _ = (path, mode);
    }

    fn write_private(path: &std::path::Path, bytes: &[u8]) {
        std::fs::write(path, bytes).expect("fixture file");
        set_mode(path, 0o600);
    }

    fn homes(entries: Vec<Value>) -> Option<Value> {
        Some(json!({"version":1,"action":"inventory","candidates":[],"homes":entries}))
    }

    fn offer(identity: char, needs_sign_in: bool) -> Value {
        json!({"identity":key(identity),"needsSignIn":needs_sign_in,"proof":"login"})
    }

    fn offer_proven(identity: char, needs_sign_in: bool, proof: &str) -> Value {
        json!({"identity":key(identity),"needsSignIn":needs_sign_in,"proof":proof})
    }

    fn pins_of(entries: &[(char, &str)]) -> BTreeMap<String, CodexPin> {
        entries
            .iter()
            .enumerate()
            .map(|(index, (identity, email))| {
                (
                    format!("account-{index}"),
                    CodexPin {
                        identity: key(*identity),
                        email: (*email).to_owned(),
                    },
                )
            })
            .collect()
    }

    fn home(name: char, locator: char, kind: &str, offers: Vec<Value>) -> Value {
        json!({"key":key(name),"kind":kind,"locator":key(locator),"offers":offers})
    }

    #[test]
    fn the_other_home_is_one_the_agent_offers_to_this_account_and_that_is_not_the_one_read() {
        let listed = homes(vec![
            home('1', 'a', "t3", vec![offer('a', false)]),
            home('2', 'b', "terminal", vec![offer('a', true)]),
        ]);

        let pins = pins_of(&[('a', "work@example.test")]);
        let chosen =
            the_other_home_this_row_may_offer(listed.as_ref(), &pins, &pin('a'), &key('a'));

        assert_eq!(chosen, Some(json!({"key":key('2'),"kind":"terminal"})));
        assert_eq!(
            the_other_home_this_row_may_offer(listed.as_ref(), &pins, &pin('a'), &key('b')),
            None,
            "the home the row was read from is never the other home"
        );
        assert_eq!(
            the_other_home_this_row_may_offer(listed.as_ref(), &pins, &pin('b'), &key('a')),
            None,
            "another account is offered nothing here"
        );
    }

    #[test]
    fn a_home_no_account_claims_is_offered_to_nobody() {
        let listed = homes(vec![home('3', 'c', "t3", vec![])]);
        let pins = pins_of(&[('a', "work@example.test")]);

        assert_eq!(
            the_other_home_this_row_may_offer(listed.as_ref(), &pins, &pin('a'), &key('a')),
            None
        );
    }

    #[test]
    fn a_damaged_login_on_the_computer_is_never_called_signed_out() {
        let listed = Some(json!({
            "version":1,"action":"inventory","candidates":[],"logins":[],
            "unreadable":[key('d')],
        }));

        assert_eq!(
            own_login(&listed, &pin('a')),
            Err(Unavailable::LoginUnreadable)
        );
    }

    #[test]
    fn neighbour_without_damage_the_same_list_is_signed_out() {
        let listed = Some(json!({"version":1,"action":"inventory","candidates":[],"logins":[]}));

        assert_eq!(own_login(&listed, &pin('a')), Err(Unavailable::NoLogin));
    }

    #[test]
    fn a_found_login_never_asks_about_the_damage_beside_it() {
        let listed = Some(json!({
            "version":1,"action":"inventory",
            "candidates":[login(&["t3"], 'a', 'b', "work@example.test")],
            "logins":[{"locator":key('b'),"identity":key('a'),"endsAt":null,
                "refreshTokenPresent":true}],
            "unreadable":[key('d')],
        }));

        assert!(own_login(&listed, &pin('a')).is_ok());
    }

    #[test]
    fn an_unreadable_home_keeps_the_accounts_that_were_found() {
        let listed = Some(json!({
            "version":1,"action":"inventory",
            "candidates":[login(&["t3"], 'a', 'b', "found@example.test")],
            "unreadable":[key('d')],
        }));
        let mut seen = BTreeMap::new();

        let complete = collect_unpinned_from_inventory(
            &listed,
            &BTreeMap::new(),
            &[],
            "ubuntu",
            "Ubuntu",
            &mut seen,
        );

        assert!(complete && seen.len() == 1, "{seen:?}");
        assert!(homes_unreadable(&listed));
    }

    #[test]
    fn the_other_home_drops_a_name_offer_two_pins_share() {
        let listed = homes(vec![home(
            '2',
            'b',
            "terminal",
            vec![offer_proven('a', true, "name")],
        )]);
        let shared = pins_of(&[('a', "work@example.test"), ('b', "work@example.test")]);

        assert_eq!(
            the_other_home_this_row_may_offer(listed.as_ref(), &shared, &pin('a'), &key('a')),
            None
        );
        assert_eq!(
            the_other_home_this_row_may_offer(
                listed.as_ref(),
                &pins_of(&[('a', "work@example.test")]),
                &pin('a'),
                &key('a')
            ),
            Some(json!({"key":key('2'),"kind":"terminal"}))
        );
    }

    #[test]
    fn neighbour_a_login_offer_survives_a_shared_address() {
        let listed = homes(vec![home(
            '2',
            'b',
            "terminal",
            vec![offer_proven('a', true, "login")],
        )]);
        let shared = pins_of(&[('a', "work@example.test"), ('b', "work@example.test")]);

        assert_eq!(
            the_other_home_this_row_may_offer(listed.as_ref(), &shared, &pin('a'), &key('a')),
            Some(json!({"key":key('2'),"kind":"terminal"}))
        );
    }

    #[test]
    fn a_kept_reading_keeps_the_other_home_the_row_offered() {
        let cached = LastGood {
            reading: json!({"status":"cached","sampledAt":key('c'),"windows":[]}),
            shown: json!({"email":"work@example.test","plan":"plus"}),
            host: ("ubuntu".into(), "Ubuntu".into()),
        };
        let other = json!({"key":key('2'),"kind":"terminal"});

        let kept = last_good_row(
            "work",
            false,
            &cached,
            Some("renewed-refused"),
            None,
            Some(&other),
        );
        let plain = last_good_row("work", false, &cached, Some("renewed-refused"), None, None);

        assert_eq!(kept["otherHome"], other);
        assert_eq!(
            kept["message"],
            json!("OpenAI refuses AAC's reading although Codex renewed the login.")
        );
        assert!(plain.get("otherHome").is_none(), "{plain}");
    }

    #[test]
    fn reads_the_t3_instance_login_with_the_pinned_identity() {
        let found = inventory(vec![
            login(&["codex-profile:work"], 'a', '1', "work@example.test"),
            login(&["t3"], 'a', '7', "work@example.test"),
            login(&["t3"], 'a', '5', "work@example.test"),
        ]);
        let chosen = own_login(&found, &pin('a')).expect("the T3 login");
        assert_eq!(
            chosen["locator"],
            key('5'),
            "lowest locator of the T3 logins"
        );
        assert_eq!(chosen["selectors"], json!(["t3"]));
    }

    #[test]
    fn the_agents_list_decides_and_an_answer_without_one_keeps_the_lowest_locator() {
        let rows = vec![
            login(&["discover", "t3"], 'a', '2', "work@example.test"),
            login(&["t3"], 'a', '7', "work@example.test"),
        ];
        let older = inventory(rows.clone());
        assert_eq!(
            own_login(&older, &pin('a')).expect("a login")["locator"],
            key('2')
        );
        let mut listed = inventory(rows);
        if let Some(raw) = listed.as_mut() {
            raw["logins"] = json!([
                {"locator": key('9'), "identity": key('a')},
                {"locator": key('7'), "identity": key('a')},
                {"locator": key('2'), "identity": key('a')},
            ]);
        }
        assert_eq!(
            own_login(&listed, &pin('a')).expect("a login")["locator"],
            key('7'),
            "the first listed login that is a readable row"
        );
    }

    #[test]
    fn a_saved_copy_is_never_used_and_no_login_is_unavailable() {
        let saved = inventory(vec![
            login(&["codex-profile:work"], 'a', '1', "work@example.test"),
            login(&["codex-profile:work", "t3"], 'a', '2', "work@example.test"),
        ]);
        assert_eq!(
            own_login(&saved, &pin('a')),
            Err(Unavailable::NoLogin),
            "a saved copy is never read"
        );
        let row = unavailable_row(
            "work",
            Unavailable::NoLogin,
            Some(&pin('a')),
            Some("My Work"),
        );
        assert_eq!(row["status"], "unavailable");
        assert_eq!(row["label"], "My Work");
        assert_eq!(row["windows"], json!([]));
        assert_eq!(row["email"], "work@example.test");
        assert_eq!(row["source"], SOURCE);
        assert_eq!(
            row["message"],
            "No T3 Codex instance on this computer is signed in to this account."
        );
        assert!(row["fetchedAt"].is_null(), "no invented reading");
    }

    #[test]
    fn another_accounts_login_is_refused() {
        let other = inventory(vec![login(&["t3"], 'b', '1', "work@example.test")]);
        assert_eq!(own_login(&other, &pin('a')), Err(Unavailable::NoLogin));
        let mut wrong_kind = login(&["t3"], 'a', '1', "work@example.test");
        wrong_kind["identity"]["kind"] = json!("claude-account-org-v1");
        assert_eq!(
            own_login(&inventory(vec![wrong_kind]), &pin('a')),
            Err(Unavailable::NoLogin)
        );
    }

    #[test]
    fn the_computers_own_codex_login_counts_and_marks_active() {
        let found = inventory(vec![login(
            &["codex-profile:default", "discover"],
            'a',
            '1',
            "work@example.test",
        )]);
        assert!(own_login(&found, &pin('a')).is_ok());
        let pins = BTreeMap::from([
            ("work".to_owned(), pin('a')),
            ("gmail".to_owned(), pin('b')),
        ]);
        let profiles = [("work", "2026-11-01"), ("gmail", "2026-11-20")];
        assert_eq!(
            active(&found, &pins, profiles.into_iter()),
            Some("work".into())
        );
    }

    #[test]
    fn unlisted_damaged_or_unpinned_read_nothing() {
        assert_eq!(own_login(&None, &pin('a')), Err(Unavailable::NotListed));
        let partial = Some(json!({"version":1,"action":"inventory","candidates":[],
            "incompleteSelectors":["t3"]}));
        assert_eq!(own_login(&partial, &pin('a')), Err(Unavailable::NotListed));
        let failed = aac_core::Failure::new(aac_core::Cause::Damaged, "bad");
        assert_eq!(mode(Some(Err(failed))), Mode::Damaged);
        assert_eq!(mode(None), Mode::Damaged);
        assert_eq!(mode(Some(Ok(None))), Mode::Saved);
        let row = unavailable_row("work", Unavailable::Unpinned, None, None);
        assert_eq!(row["status"], "unavailable");
        assert!(row["email"].is_null());
    }

    #[test]
    fn a_rejected_instance_login_says_so() {
        let chosen = login(&["t3"], 'a', '1', "work@example.test");
        let row = read_row("work", false, &chosen, None, Some("needs_sign_in"), None);
        assert_eq!(row["label"], "work");
        assert_eq!(row["status"], "needs_sign_in");
        assert!(
            row["message"]
                .as_str()
                .unwrap_or_default()
                .contains("Use Sign in again"),
            "{}",
            row["message"]
        );
        let sample = json!({"status":"ok","windows":[{"key":"five_hour","label":"5h","usedPercent":24.0,
            "remainingPercent":76.0,"resetAt":"2026-11-27T20:00:00.000Z","windowMinutes":300}],
            "fetchedAt":"2026-11-27T18:00:00.000Z","sampledAt":"2026-11-27T18:00:00.000Z"});
        let row = read_row("work", true, &chosen, Some(&sample), None, None);
        assert_eq!(row["status"], "ok");
        assert_eq!(row["isActive"], true);
        assert_eq!(row["source"], SOURCE);
    }

    #[test]
    fn collect_unpinned_filters_pinned_identities_and_existing_emails() {
        let found = Some(json!({
            "version": 1,
            "action": "inventory",
            "incompleteSelectors": [],
            "candidates": [
                login(&["t3"], 'a', '1', "pinned@example.test"),
                login(&["t3"], 'b', '2', "existing@example.test"),
                login(&["t3"], 'c', '3', "fresh@example.test"),
                login(&["t3"], 'c', '1', "fresh@example.test"),
                login(&["codex-profile:legacy"], 'd', '4', "non-t3@example.test"),
            ]
        }));
        let pins = BTreeMap::from([("pinned".to_owned(), pin('a'))]);
        let existing_emails = vec!["EXISTING@example.test".to_owned()];
        let mut seen = BTreeMap::new();
        assert!(collect_unpinned_from_inventory(
            &found,
            &pins,
            &existing_emails,
            "ubuntu",
            "Ubuntu VM",
            &mut seen,
        ));
        assert_eq!(seen.len(), 1);
        let (loc, cand) = seen.get(&"c".repeat(64)).expect("fresh candidate");
        assert_eq!(loc, &"1".repeat(64));
        assert_eq!(cand.email, "fresh@example.test");
        assert_eq!(cand.host, "ubuntu");
        assert_eq!(cand.host_label, "Ubuntu VM");
    }

    #[test]
    fn collect_unpinned_returns_false_on_incomplete_t3_or_discover_inventory() {
        let pins = BTreeMap::new();
        for missing in ["t3", "discover"] {
            let found = Some(json!({
                "version": 1,
                "action": "inventory",
                "incompleteSelectors": [missing],
                "candidates": [login(&["t3"], 'c', '1', "fresh@example.test")]
            }));
            let mut seen = BTreeMap::new();
            assert!(!collect_unpinned_from_inventory(
                &found,
                &pins,
                &[],
                "ubuntu",
                "Ubuntu VM",
                &mut seen,
            ));
            assert!(seen.is_empty());
        }
        let mut seen = BTreeMap::new();
        assert!(!collect_unpinned_from_inventory(
            &None,
            &pins,
            &[],
            "ubuntu",
            "Ubuntu VM",
            &mut seen,
        ));
    }

    #[test]
    fn unpinned_row_says_the_only_and_default_account_limits() {
        let row = unavailable_row("work", Unavailable::Unpinned, None, None);
        let message = row["message"].as_str().expect("message");
        assert!(
            message.contains(
                "If it is the only account, add another account before you remove it; if it is the default account, it cannot be removed here."
            ),
            "{message}"
        );
    }

    #[test]
    fn unpinned_and_pin_only_unavailable_rows_match_actual_state_without_invented_usage() {
        let unpinned = unavailable_row("work", Unavailable::Unpinned, None, None);
        assert_eq!(unpinned["status"], "unavailable");
        assert_eq!(
            unpinned["message"],
            "This profile has no step-3 account pin, so AAC does not read it now. Reload to check the Codex accounts. Remove it if Remove is offered. If it is the only account, add another account before you remove it; if it is the default account, it cannot be removed here. Add it again if you want it."
        );
        assert!(
            !unpinned["message"]
                .as_str()
                .expect("message")
                .contains("saved copy was retired")
        );

        let pin = CodexPin {
            identity: key('b'),
            email: "team@example.test".into(),
        };
        let pin_only = unavailable_row("team", Unavailable::PinOnly, Some(&pin), None);
        assert_eq!(pin_only["id"], "codex:team");
        assert_eq!(pin_only["label"], "team");
        assert_eq!(pin_only["email"], "team@example.test");
        assert!(pin_only["plan"].is_null());
        assert_eq!(pin_only["status"], "unavailable");
        assert_eq!(pin_only["windows"], json!([]));
        assert!(pin_only["fetchedAt"].is_null());
        assert!(pin_only["sampledAt"].is_null());
        assert_eq!(pin_only["capabilities"]["codexProfile"], "team");
        assert!(
            pin_only["message"]
                .as_str()
                .expect("message")
                .contains("Pinned in step 3 but missing from the profile list")
        );
    }

    #[tokio::test]
    async fn unpinned_candidates_reports_failed_and_incomplete_fallback_hosts() {
        use crate::account_usage::producer::Producer;
        use crate::agent_transport::Agents;
        use std::sync::Arc;

        let cases: [Result<Value, &'static str>; 2] = [
            Err("transport fixture unavailable"),
            Ok(json!({
                "version": 1,
                "action": "inventory",
                "incompleteSelectors": ["t3"],
                "candidates": []
            })),
        ];
        for fallback in cases {
            let dir = tempfile::tempdir().expect("fixture root");
            let ccs = dir.path().canonicalize().expect("canon").join("ccs");
            std::fs::create_dir_all(&ccs).expect("mkdir");
            set_mode(&ccs, 0o700);
            write_private(
                &ccs.join("computers.json"),
                br#"{"nas-lab":{"label":"Nas lab","os":"linux","sshAlias":"nas-lab"}}"#,
            );
            let sw = Switch {
                version: 1,
                since: "2026-11-29T22:41:20Z".into(),
                codex: Some(BTreeMap::new()),
                claude_renewal_host: Some("ubuntu".into()),
            };
            write_private(
                &ccs.join("logins-step3.json"),
                &serde_json::to_vec_pretty(&sw).expect("encode switch"),
            );
            let agents = Arc::new(Agents::new(ccs.clone()).with_fixture_registry());
            let owners = aac_files::registry::Owners::defaults(
                aac_files::registry::rows().expect("registry"),
            );
            let mut producer =
                Producer::shared(ccs.clone(), owners, agents, Arc::default(), Arc::default())
                    .with_home(None);
            let reply = fallback.clone();
            producer.set_test_codex_inventory_fixture(
                Some("ubuntu"),
                Arc::new(move |_, alias, verb, _| {
                    assert_eq!(verb, "failover-inventory");
                    match alias {
                        None => Ok(json!({
                            "version": 1,
                            "action": "inventory",
                            "incompleteSelectors": [],
                            "candidates": []
                        })),
                        Some("nas-lab") => reply.clone(),
                        _ => panic!("unexpected host"),
                    }
                }),
            );
            let listed = producer
                .unpinned_codex_candidates()
                .await
                .expect("candidates");
            assert_eq!(listed.host, "ubuntu");
            assert!(listed.candidates.is_empty());
            let value = serde_json::to_value(&listed).expect("json");
            assert_eq!(value["partialHosts"], json!(["Nas lab"]));
        }
    }
}
