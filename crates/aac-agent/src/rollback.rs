use crate::failover;
use aac_files::login_rollback::{
    self as rollback, CodexPin, Kind, Manifest, Places, Planned, Refused, Switch,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, PartialEq, Eq)]
struct Request {
    codex: bool,
    claude: Vec<String>,
    claude_accounts: BTreeMap<String, String>,
    renewal_host: Option<String>,
    data_root: Option<String>,
    dry_run: bool,
}

fn parse(args: &[OsString]) -> Result<Request, String> {
    let mut request = Request::default();
    let mut words = args
        .iter()
        .map(|a| a.to_str().ok_or("arguments must be UTF-8"));
    while let Some(word) = words.next() {
        match word? {
            "--codex" if !request.codex => request.codex = true,
            "--dry-run" if !request.dry_run => request.dry_run = true,
            "--data-root" if request.data_root.is_none() => {
                let root = words
                    .next()
                    .ok_or("--data-root takes a non-empty UTF-8 path")??;
                if root.is_empty() {
                    return Err("--data-root takes a non-empty UTF-8 path".into());
                }
                request.data_root = Some(root.to_owned());
            }
            "--claude" if request.claude.is_empty() => {
                let list = words.next().ok_or("--claude needs profile names")??;
                for item in list.split(',') {
                    let (profile, account) = match item.split_once('=') {
                        Some((profile, account)) => (profile, Some(account)),
                        None => (item, None),
                    };
                    if !rollback::valid_name(profile)
                        || account.is_some_and(|a| !rollback::valid_name(a))
                        || request.claude.iter().any(|p| p == profile)
                    {
                        return Err("--claude takes profile names like default=work,party".into());
                    }
                    request.claude.push(profile.to_owned());
                    if let Some(account) = account {
                        request
                            .claude_accounts
                            .insert(profile.to_owned(), account.to_owned());
                    }
                }
            }
            "--claude-renewal-host" if request.renewal_host.is_none() => {
                let host = words.next().ok_or("--claude-renewal-host needs a name")??;
                if !rollback::valid_name(host) {
                    return Err("--claude-renewal-host takes a computer name".into());
                }
                request.renewal_host = Some(host.to_owned());
            }
            other => return Err(format!("unknown or repeated argument: {other}")),
        }
    }
    if !request.codex && request.claude.is_empty() && request.renewal_host.is_none() {
        return Err(
            "say what to quarantine: --codex, --claude <profiles>, --claude-renewal-host <name>"
                .into(),
        );
    }
    Ok(request)
}

fn small_json(path: &Path, cap: u64) -> Result<Option<Value>, ()> {
    use aac_files::read::{self, Read, ReadPolicy};
    match read::read(path, &ReadPolicy::capped(cap)) {
        Read::Absent => Ok(None),
        Read::Bytes(bytes, _) => serde_json::from_slice(&bytes).map(Some).map_err(|_| ()),
        _ => Err(()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Placement {
    Local(String),
    OffHost,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RenewalHost {
    name: String,
    ssh: Option<String>,
    here: bool,
}

type RenewalSettings = (Vec<RenewalHost>, Vec<String>);

fn this_os() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else {
        "linux"
    }
}

fn this_computer(explicit: Option<&str>, os: &str) -> Option<String> {
    let rows = aac_status::computers::registry().as_object()?;
    if let Some(value) = explicit.map(str::trim).filter(|value| !value.is_empty()) {
        return rows.iter().find_map(|(id, row)| {
            (row["os"] == os
                && (id.eq_ignore_ascii_case(value)
                    || row["machineId"]
                        .as_str()
                        .is_some_and(|machine| machine.eq_ignore_ascii_case(value))))
            .then(|| id.clone())
        });
    }
    rows.iter()
        .find_map(|(id, row)| (row["os"] == os && row["legacy"] == true).then(|| id.clone()))
}

fn placement(explicit: Option<&str>, os: &str) -> Placement {
    match this_computer(explicit, os) {
        Some(id) => Placement::Local(id),
        None => Placement::OffHost,
    }
}

fn configured_placement() -> Placement {
    placement(
        std::env::var("AAC_DASHBOARD_COMPUTER").ok().as_deref(),
        this_os(),
    )
}

fn renewal_settings_at(places: &Places, placement: &Placement) -> Result<RenewalSettings, String> {
    let value = match small_json(
        &places.ccs.join("claude-renew").join("config.json"),
        1 << 20,
    ) {
        Ok(Some(value)) => value,
        Ok(None) => {
            return Err(
                "the Claude renewal settings are not on this computer, so the renewal computer cannot be checked; run this on the dashboard computer"
                    .into(),
            );
        }
        Err(()) => return Err("the Claude renewal settings cannot be read".into()),
    };
    let hosts: Vec<RenewalHost> = value["hosts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|host| {
            let name = host["name"].as_str().filter(|n| rollback::valid_name(n))?;
            let ssh = host["ssh"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let here = matches!(placement, Placement::Local(local) if local == name);
            Some(RenewalHost {
                name: name.to_owned(),
                ssh,
                here,
            })
        })
        .collect();
    if hosts.is_empty() {
        return Err("the Claude renewal settings name no computer".into());
    }
    let ignore = value["ignoreProfiles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    Ok((hosts, ignore))
}

#[cfg(test)]
type LocalRenewalHosts = (Vec<(String, bool)>, Vec<String>);

#[cfg(test)]
fn renewal_settings(places: &Places, placement: &Placement) -> Result<LocalRenewalHosts, String> {
    let (hosts, ignore) = renewal_settings_at(places, placement)?;
    Ok((
        hosts.into_iter().map(|h| (h.name, h.here)).collect(),
        ignore,
    ))
}

fn renewal_signins(
    places: &Places,
    host: &str,
    ignore: &[String],
) -> Result<Vec<(String, Option<String>)>, String> {
    let state = match small_json(&places.ccs.join("claude-renew").join("state.json"), 8 << 20) {
        Ok(Some(state)) => state,
        Ok(None) => Value::Null,
        Err(()) => return Err("the Claude renewal state cannot be read".into()),
    };
    let mut found: Vec<(String, Option<String>)> = state["profiles"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, saved)| {
            let (h, profile) = key.split_once('/')?;
            (h == host && rollback::valid_name(profile) && !ignore.iter().any(|i| i == profile))
                .then(|| {
                    (
                        profile.to_owned(),
                        saved["email"].as_str().map(str::to_owned),
                    )
                })
        })
        .collect();
    if found.is_empty() {
        return Err(format!(
            "the Claude renewal has not read any sign-in on {host} yet, so its renewed and cut profiles cannot be named; let it run once, then try again"
        ));
    }
    found.sort();
    Ok(found)
}

fn kept_and_cut(signins: &[(String, Option<String>)]) -> (Vec<String>, Vec<(String, String)>) {
    let mut first: BTreeMap<&str, &str> = BTreeMap::new();
    let (mut kept, mut cut) = (Vec::new(), Vec::new());
    for (profile, email) in signins {
        match email.as_deref().map(|e| (e, first.get(e).copied())) {
            Some((_, Some(renewed))) => cut.push((profile.clone(), renewed.to_owned())),
            Some((e, None)) => {
                first.insert(e, profile);
                kept.push(profile.clone());
            }
            None => kept.push(profile.clone()),
        }
    }
    (kept, cut)
}

fn claude_folder(places: &Places, profile: &str) -> PathBuf {
    if profile == "default" {
        places.home.join(".claude")
    } else {
        places.home.join(".claude-t3").join(profile)
    }
}

fn claude_email(places: &Places, profile: &str) -> Option<String> {
    let path = if profile == "default" {
        places.home.join(".claude.json")
    } else {
        claude_folder(places, profile).join(".claude.json")
    };
    small_json(&path, 8 << 20).ok()??["oauthAccount"]["emailAddress"]
        .as_str()
        .map(str::to_owned)
}

fn claude_accounts_for_email(
    places: &Places,
    profile: &str,
    email: Option<&str>,
    named: Option<&str>,
) -> Vec<String> {
    if let Some(account) = named {
        return vec![format!("claude:{account}")];
    }
    let listed: Vec<(String, String)> =
        match small_json(&places.ccs.join("claude-desktop-profiles.json"), 1 << 20) {
            Ok(Some(list)) if list["version"] == 1 => list["profiles"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| {
                    Some((
                        p["id"].as_str()?.to_owned(),
                        p["email"].as_str()?.to_owned(),
                    ))
                })
                .collect(),
            _ => vec![],
        };
    let mut accounts = Vec::new();
    let other_email = listed
        .iter()
        .any(|(id, e)| id == profile && email.is_some_and(|mine| mine != e));
    if !other_email {
        accounts.push(format!("claude:{profile}"));
    }
    if let Some(email) = email {
        for (id, e) in &listed {
            let account = format!("claude:{id}");
            if e == email && !accounts.contains(&account) {
                accounts.push(account);
            }
        }
    }
    accounts
}

fn claude_accounts(places: &Places, profile: &str, named: Option<&str>) -> Vec<String> {
    if named.is_some() {
        return claude_accounts_for_email(places, profile, None, named);
    }
    let email = claude_email(places, profile);
    claude_accounts_for_email(places, profile, email.as_deref(), None)
}

struct PinnedRemoteLogins {
    logins: Vec<aac_files::credential::Summary>,
    unreadable: Vec<String>,
}

fn expected_agent_os(os: &str) -> &'static str {
    match os {
        "mac" => "macos",
        "windows" => "windows",
        _ => "linux",
    }
}

fn verify_pinned_remote_logins(
    registry: &Value,
    host: &str,
    expected_os: &str,
    reply: &Value,
) -> Result<PinnedRemoteLogins, String> {
    let check = "run Check computers under Static logins, then try again";
    if reply["os"].as_str() != Some(expected_os) {
        return Err(format!(
            "{host}: another operating system answered for the renewal host; {check}"
        ));
    }
    let id = serde_json::from_value::<aac_files::credential::ComputerId>(reply["computer"].clone())
        .ok()
        .filter(|id| {
            aac_files::credential::valid_computer_key(&id.key)
                && aac_files::credential::valid_host(&id.host)
        })
        .ok_or_else(|| {
            format!("{host}: the renewal host did not return a valid computer identity; {check}")
        })?;
    let computers = registry["computers"].as_array().into_iter().flatten();
    if computers
        .clone()
        .any(|pin| pin["computer"] != host && pin["key"] == id.key.as_str())
    {
        return Err(format!(
            "{host}: a computer pinned to another target answered for the renewal host; {check}"
        ));
    }
    let pin = computers
        .into_iter()
        .find(|pin| pin["computer"] == host)
        .ok_or_else(|| {
            format!(
                "{host}: the renewal host is not enrolled in the static logins registry; {check}"
            )
        })?;
    if pin["key"] != id.key.as_str() || pin["host"] != id.host.as_str() {
        return Err(format!(
            "{host}: another computer answered for the pinned renewal host; {check}"
        ));
    }
    let logins =
        serde_json::from_value::<Vec<aac_files::credential::Summary>>(reply["logins"].clone())
            .map_err(|_| {
                format!("{host}: the renewal host returned an unreadable static login summary")
            })?;
    let unreadable =
        serde_json::from_value::<Vec<String>>(reply["unreadable"].clone()).map_err(|_| {
            format!("{host}: the renewal host returned an unreadable static login summary")
        })?;
    Ok(PinnedRemoteLogins { logins, unreadable })
}

fn live_claude_token_on_pinned_host(
    registry: &Value,
    remote: &PinnedRemoteLogins,
    host: &str,
    profile: &str,
    accounts: &[String],
) -> Result<String, String> {
    let check = "deliver one under Static logins, run Check computers, then try again";
    let account_words = if accounts.is_empty() {
        "its account".to_owned()
    } else {
        accounts.join(" or ")
    };
    if remote.unreadable.iter().any(|id| id == "?") {
        return Err(format!(
            "{host}/{profile}: a static login file on {host} could not be read cleanly; {check}"
        ));
    }
    let mut saw_unreadable_match = false;
    for summary in &remote.logins {
        if summary.kind != aac_files::credential::Kind::ClaudeToken
            || summary.provider != "claude"
            || !accounts.contains(&summary.account)
        {
            continue;
        }
        if remote.unreadable.iter().any(|id| id == &summary.login_id) {
            saw_unreadable_match = true;
            continue;
        }
        let registry_matches = registry["logins"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|entry| {
                entry["loginId"] == summary.login_id.as_str()
                    && entry["kind"] == "claude-token"
                    && entry["provider"] == "claude"
                    && entry["account"] == summary.account.as_str()
                    && entry["fingerprint"] == summary.fingerprint.as_str()
                    && entry["holders"].as_array().into_iter().flatten().any(|h| {
                        h["computer"] == host
                            && h["fingerprint"] == summary.fingerprint.as_str()
                            && h["seen"] == "seen"
                    })
            });
        if registry_matches {
            return Ok(summary.login_id.clone());
        }
    }
    for entry in registry["logins"].as_array().into_iter().flatten() {
        if entry["kind"] == "claude-token"
            && entry["provider"] == "claude"
            && entry["account"]
                .as_str()
                .is_some_and(|a| accounts.iter().any(|wanted| wanted == a))
            && entry["loginId"]
                .as_str()
                .is_some_and(|id| remote.unreadable.iter().any(|u| u == id))
        {
            saw_unreadable_match = true;
        }
    }
    if saw_unreadable_match {
        return Err(format!(
            "{host}/{profile}: the static Claude token for {account_words} on {host} is unreadable; {check}"
        ));
    }
    Err(format!(
        "{host}/{profile}: no live delivered Claude token for {account_words} reads cleanly on {host} matching the static logins registry; {check}"
    ))
}

fn registry_shows(places: &Places, login_id: &str, fingerprint: &str) -> Result<(), String> {
    let registry = match small_json(&places.ccs.join("logins-registry.json"), 262_144) {
        Ok(Some(registry)) => registry,
        Ok(None) => return Ok(()),
        Err(()) => return Err("the static logins registry on this computer cannot be read".into()),
    };
    let check = "run Check computers under Static logins, then try again";
    let key = small_json(&places.ccs.join("login-computer.json"), 4096)
        .ok()
        .flatten()
        .and_then(|k| k["key"].as_str().map(str::to_owned))
        .ok_or_else(|| {
            format!("this computer has no login key, so the registry cannot name it; {check}")
        })?;
    let computer = registry["computers"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|pin| pin["key"] == key.as_str())
        .and_then(|pin| pin["computer"].as_str())
        .ok_or_else(|| {
            format!("the static logins registry does not list this computer; {check}")
        })?;
    let entry = registry["logins"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|e| e["loginId"] == login_id);
    let clean = entry.is_some_and(|e| {
        e["fingerprint"] == fingerprint
            && e["holders"].as_array().into_iter().flatten().any(|h| {
                h["computer"] == computer && h["fingerprint"] == fingerprint && h["seen"] == "seen"
            })
    });
    if clean {
        Ok(())
    } else {
        Err(format!(
            "the static logins registry does not show login {login_id} delivered to {computer} with one clean read; {check}"
        ))
    }
}

fn static_token(places: &Places, profile: &str, named: Option<&str>) -> Result<String, String> {
    let accounts = claude_accounts(places, profile, named);
    let listed = aac_files::credential::list(&places.ccs)
        .map_err(|_| format!("{profile}: the static logins on this computer cannot be listed"))?;
    let tokens: Vec<_> = listed
        .iter()
        .filter_map(|(_, read)| read.as_ref().ok())
        .filter(|s| s.kind == aac_files::credential::Kind::ClaudeToken)
        .collect();
    let mut reasons = Vec::new();
    for token in tokens.iter().filter(|s| accounts.contains(&s.account)) {
        match registry_shows(places, &token.login_id, &token.fingerprint) {
            Ok(()) => return Ok(token.login_id.clone()),
            Err(why) => reasons.push(format!("{}: {why}", token.login_id)),
        }
    }
    if reasons.is_empty() {
        let held: Vec<&str> = tokens.iter().map(|s| s.account.as_str()).collect();
        return Err(format!(
            "{profile}: no delivered Claude token for {} reads cleanly on this computer (Claude tokens here: {}); deliver one under Static logins and use it on that instance first, or name its account as {profile}=<account>",
            if accounts.is_empty() {
                "its account".to_owned()
            } else {
                accounts.join(" or ")
            },
            if held.is_empty() {
                "none".to_owned()
            } else {
                held.join(", ")
            },
        ));
    }
    Err(format!(
        "{profile}: no delivered Claude token reads cleanly in the static logins registry ({})",
        reasons.join("; ")
    ))
}

#[cfg(test)]
fn check_claude(places: &Places, request: &Request) -> (Vec<String>, Result<(), String>) {
    check_claude_at(places, request, &configured_placement())
}

fn check_claude_at(
    places: &Places,
    request: &Request,
    placement: &Placement,
) -> (Vec<String>, Result<(), String>) {
    check_claude_at_with(places, request, placement, |route| {
        remote_login_inventory(places, route)
    })
}

fn check_claude_at_with<F>(
    places: &Places,
    request: &Request,
    placement: &Placement,
    mut fetch_remote_logins: F,
) -> (Vec<String>, Result<(), String>)
where
    F: FnMut(&aac_status::computers::EffectiveSshRoute) -> Result<Value, String>,
{
    let mut lines = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    let named = |p: &str| request.claude_accounts.get(p).map(String::as_str);
    let mut renewed: Vec<String> = Vec::new();
    let mut cut_here: Vec<String> = Vec::new();
    let mut renewal_here = false;
    if let Some(host) = &request.renewal_host {
        let (hosts, ignore) = match renewal_settings_at(places, placement) {
            Ok(found) => found,
            Err(why) => return (lines, Err(why)),
        };
        let Some(entry) = hosts.iter().find(|h| h.name == *host) else {
            let names: Vec<&str> = hosts.iter().map(|h| h.name.as_str()).collect();
            return (
                lines,
                Err(format!(
                    "{host} is not a computer in the Claude renewal settings (they name {}); switching on with it would pause Claude renewal everywhere",
                    names.join(", ")
                )),
            );
        };
        if matches!(placement, Placement::OffHost) && entry.ssh.is_none() {
            return (
                lines,
                Err(format!(
                    "{host} has no ssh route in the Claude renewal settings, so an off-host dashboard would skip it and pause Claude renewal everywhere"
                )),
            );
        }
        let offhost_route = if matches!(placement, Placement::OffHost) {
            match aac_status::computers::resolve_ssh_route(&places.ccs, host) {
                Ok(route) => Some(route),
                Err(why) => {
                    return (
                        lines,
                        Err(format!(
                            "{host}: off-host route refused ({}): {}",
                            why.code(),
                            why.message()
                        )),
                    );
                }
            }
        } else {
            None
        };
        renewal_here = entry.here;
        let signins = match renewal_signins(places, host, &ignore) {
            Ok(found) => found,
            Err(why) => return (lines, Err(why)),
        };
        let emails: BTreeMap<&str, &str> = signins
            .iter()
            .filter_map(|(profile, email)| Some((profile.as_str(), email.as_deref()?)))
            .collect();
        let (kept, cut) = kept_and_cut(&signins);
        lines.push(format!(
            "Claude renewal on {host} keeps: {}",
            kept.join(", ")
        ));
        let offhost_verified: Option<Result<(Value, PinnedRemoteLogins), String>> = if !renewal_here
            && matches!(placement, Placement::OffHost)
            && !cut.is_empty()
        {
            Some((|| {
                let check = "deliver one under Static logins, run Check computers, then try again";
                let registry = match small_json(&places.ccs.join("logins-registry.json"), 262_144) {
                    Ok(Some(registry)) => registry,
                    Ok(None) => {
                        return Err(format!(
                            "{host}: the static logins registry is absent; {check}"
                        ));
                    }
                    Err(()) => {
                        return Err(format!("{host}: the static logins registry cannot be read"));
                    }
                };
                let route = offhost_route
                    .as_ref()
                    .ok_or_else(|| format!("{host}: off-host route refused (no-ssh-route)"))?;
                let reply = fetch_remote_logins(route)?;
                let pinned = verify_pinned_remote_logins(
                    &registry,
                    host,
                    expected_agent_os(&route.os),
                    &reply,
                )?;
                Ok((registry, pinned))
            })())
        } else {
            None
        };
        for (profile, renews) in &cut {
            let what = format!("{host}/{profile} (same account as {host}/{renews}, not renewed)");
            if renewal_here {
                if request.claude.contains(profile) {
                    lines.push(format!("  cut        {what}: listed for quarantine"));
                    cut_here.push(profile.clone());
                } else if !claude_folder(places, profile).exists() {
                    lines.push(format!(
                        "  cut        {what}: no profile folder here, nothing signs out"
                    ));
                } else {
                    match static_token(places, profile, None) {
                        Ok(id) => lines.push(format!("  cut        {what}: on static token {id}")),
                        Err(why) => {
                            lines.push(format!("  cut        {what}: refused"));
                            problems.push(format!(
                                "{why}; or list {profile} with --claude to quarantine its sign-in"
                            ));
                        }
                    }
                }
            } else if matches!(placement, Placement::OffHost) {
                let accounts = claude_accounts_for_email(
                    places,
                    profile,
                    emails.get(profile.as_str()).copied(),
                    None,
                );
                let checked = match &offhost_verified {
                    Some(Ok((registry, remote))) => {
                        live_claude_token_on_pinned_host(registry, remote, host, profile, &accounts)
                    }
                    Some(Err(why)) => Err(why.clone()),
                    None => Err(format!(
                        "{host}/{profile}: no live static login summary could be read on {host}"
                    )),
                };
                match checked {
                    Ok(id) => lines.push(format!("  cut        {what}: on static token {id}")),
                    Err(why) => {
                        lines.push(format!("  cut        {what}: refused"));
                        problems.push(why);
                    }
                }
            } else {
                problems.push(format!(
                    "{what} can be checked only on {host}, which is not this computer"
                ));
                lines.push(format!("  cut        {what}: refused, not this computer"));
            }
        }
        renewed = kept;
    }
    for profile in &request.claude {
        if request.renewal_host.is_some() {
            if !renewal_here {
                problems.push(
                    "--claude goes with --claude-renewal-host only on the renewal computer itself"
                        .into(),
                );
                break;
            }
            if renewed.contains(profile) {
                problems.push(format!(
                    "{profile} is renewed on the renewal computer, which keeps that sign-in"
                ));
                continue;
            }
            if !cut_here.contains(profile) {
                problems.push(format!(
                    "{profile} is not a cut profile of the renewal computer; run --claude on the other computers"
                ));
                continue;
            }
        }
        match static_token(places, profile, named(profile)) {
            Ok(id) => lines.push(format!("  token      {profile}: on static token {id}")),
            Err(why) => problems.push(why),
        }
    }
    let verdict = if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    };
    (lines, verdict)
}

fn environment_roots() -> BTreeMap<String, String> {
    ["CCS_DIR", "CCS_HOME"]
        .iter()
        .filter_map(|key| {
            std::env::var_os(key).and_then(|value| {
                value
                    .to_str()
                    .map(|value| ((*key).to_owned(), value.to_owned()))
            })
        })
        .collect()
}

fn places(data_root: Option<&str>) -> Result<Places, String> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .ok_or("no home folder")?;
    places_from(home, &environment_roots(), data_root)
}

fn places_from(
    home: PathBuf,
    environment: &BTreeMap<String, String>,
    data_root: Option<&str>,
) -> Result<Places, String> {
    if !home.is_absolute() {
        return Err("the home folder must be absolute".into());
    }
    let ccs = rollback::selected_ccs_root(&home, environment, data_root)
        .map_err(|failure| failure.detail.as_str().to_owned())?;
    if !ccs.is_absolute() {
        return Err("the AAC folder must be absolute".into());
    }
    printable_root(&ccs, cfg!(windows))?;
    Ok(Places { home, ccs })
}

fn printable_root(ccs: &Path, windows: bool) -> Result<(), String> {
    if windows && ccs.to_string_lossy().contains('%') {
        return Err(
            "the AAC folder path contains %, which a printed Windows restore command cannot carry; use a folder without %"
                .into(),
        );
    }
    Ok(())
}

fn parse_data_root(args: &[OsString]) -> Result<Option<String>, String> {
    match args {
        [] => Ok(None),
        [flag, root] if flag == "--data-root" => root
            .to_str()
            .filter(|root| !root.is_empty())
            .map(|root| Some(root.to_owned()))
            .ok_or_else(|| "--data-root takes a non-empty UTF-8 path".into()),
        _ => Err("use --data-root <path> as the only argument".into()),
    }
}

fn shell_quote(text: &str, windows: bool) -> String {
    if windows {
        format!("\"{}\"", text.replace('"', ""))
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

fn restore_command_for(exe: &str, ccs: &Path, windows: bool) -> String {
    format!(
        "{} --logins-restore --data-root {}",
        shell_quote(exe, windows),
        shell_quote(&ccs.to_string_lossy(), windows)
    )
}

fn restore_command(places: &Places) -> String {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "aac-agent".into());
    restore_command_for(&exe, &places.ccs, cfg!(windows))
}

fn now_stamp() -> Result<String, String> {
    let millis = aac_core::UtcMs::now()
        .map_err(|_| "no clock".to_owned())?
        .get();
    let millis = i64::try_from(millis).map_err(|_| "no clock".to_owned())?;
    chrono::DateTime::from_timestamp_millis(millis - millis.rem_euclid(1000))
        .map(|at| at.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .ok_or_else(|| "no clock".to_owned())
}

fn codex_names(places: &Places) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(places.ccs.join("codex-instances"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
        .filter(|name| rollback::valid_name(name))
        .collect();
    if let Some(registry) = aac_files::codex_registry::read(&places.ccs.join("codex-profiles.yaml"))
    {
        names.extend(registry.list().into_iter().map(str::to_owned));
    }
    names.sort();
    names.dedup();
    names
}

pub(crate) fn codex_pins(
    inventory: &Value,
    names: &[String],
) -> Option<BTreeMap<String, CodexPin>> {
    let candidates = inventory["candidates"].as_array()?;
    if inventory["version"] != 1
        || inventory["action"] != "inventory"
        || inventory["failed"] == true
        || inventory["incompleteSelectors"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
    {
        return None;
    }
    let selectors = |row: &Value| -> Vec<String> {
        row["selectors"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    let pin = |row: &Value| -> Option<CodexPin> {
        (row["identity"]["kind"] == "codex-principal-v1").then_some(())?;
        let pin = CodexPin {
            identity: row["identity"]["key"].as_str()?.to_owned(),
            email: row["email"].as_str()?.to_owned(),
        };
        let probe = Switch {
            version: 1,
            since: "2026-01-01T00:00:00Z".into(),
            codex: Some(BTreeMap::from([("x".to_owned(), pin.clone())])),
            claude_renewal_host: None,
        };
        probe.valid().then_some(pin)
    };
    let mut pins = BTreeMap::new();
    for name in names {
        let wanted = format!("codex-profile:{name}");
        let saved = candidates.iter().find(|row| {
            let s = selectors(row);
            s.contains(&wanted) && !s.iter().any(|w| w == "discover" || w == "t3")
        });
        let own = (name == "default")
            .then(|| {
                candidates
                    .iter()
                    .find(|row| selectors(row).iter().any(|w| w == "discover"))
            })
            .flatten();
        if let Some(found) = saved.or(own).and_then(pin) {
            pins.insert(name.clone(), found);
        }
    }
    Some(pins)
}

fn inventory(places: &Places) -> Value {
    failover::run(&json!({
        "version": 1,
        "action": "inventory",
        "provider": "codex",
        "homeDir": places.home.to_string_lossy(),
        "ccsDir": places.ccs.to_string_lossy(),
    }))
    .unwrap_or(Value::Null)
}

const REMOTE_INVENTORY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);
const REMOTE_INVENTORY_MAX_BYTES: usize = 1024 * 1024;

fn offhost_codex_t3_route(
    places: &Places,
) -> Result<aac_status::computers::EffectiveSshRoute, String> {
    let id = aac_status::computers::t3_codex_computer_id();
    aac_status::computers::resolve_ssh_route(&places.ccs, id).map_err(|why| {
        format!(
            "the T3 Codex computer ({id}) route was refused ({}): {}",
            why.code(),
            why.message()
        )
    })
}

fn valid_hex64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn package_root_for_agent_exe(exe: &Path) -> Option<PathBuf> {
    fn direct(exe: &Path) -> Option<PathBuf> {
        let p1 = exe.parent()?;
        let p2 = p1.parent()?;
        if p1.file_name()? == "native" && p2.file_name()? == "dist" {
            return Some(p2.parent()?.to_owned());
        }
        let p3 = p2.parent()?;
        if p2.file_name()? == "agent" && p3.file_name()? == "dist" {
            return Some(p3.parent()?.to_owned());
        }
        None
    }
    direct(exe).or_else(|| std::fs::canonicalize(exe).ok().and_then(|c| direct(&c)))
}

fn pinned_agent_sha256(os: &str) -> Result<String, String> {
    let catalog_path = if let Some(path) = std::env::var_os("AAC_AGENT_CATALOG") {
        let path = PathBuf::from(path);
        if !path.is_absolute() {
            return Err("AAC_AGENT_CATALOG must be an absolute path".into());
        }
        path
    } else {
        let package = std::env::var_os("AAC_AGENT_PACKAGE_ROOT")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| {
                std::env::current_exe()
                    .ok()
                    .and_then(|e| package_root_for_agent_exe(&e))
            })
            .ok_or_else(|| {
                "cannot find the AAC package root to verify the pinned agent catalog".to_owned()
            })?;
        package.join("config").join("agent-artifacts.json")
    };
    let catalog = small_json(&catalog_path, 65536)
        .map_err(|()| "the pinned agent catalog cannot be read".to_owned())?
        .ok_or_else(|| "the pinned agent catalog is absent".to_owned())?;
    let artifacts = catalog["artifacts"]
        .as_array()
        .filter(|a| a.len() <= 16)
        .ok_or_else(|| "the pinned agent catalog is invalid".to_owned())?;
    artifacts
        .iter()
        .find(|a| {
            matches!(
                (os, a["target"].as_str()),
                (
                    "linux",
                    Some("x86_64-unknown-linux-gnu" | "x86_64-unknown-linux-musl")
                ) | ("mac", Some("aarch64-apple-darwin" | "x86_64-apple-darwin"))
                    | ("windows", Some("x86_64-pc-windows-msvc"))
            )
        })
        .and_then(|a| a["sha256"].as_str())
        .filter(|s| valid_hex64(s))
        .map(str::to_owned)
        .ok_or_else(|| format!("the pinned agent catalog has no valid {os} agent hash"))
}

fn remote_agent_run_command(os: &str, sha256: &str) -> String {
    match os {
        "windows" => {
            use base64::Engine;
            let script = [
                "$ErrorActionPreference = 'Stop'".to_owned(),
                "$ProgressPreference = 'SilentlyContinue'".to_owned(),
                "$f = Join-Path $env:LOCALAPPDATA 'ai-account-center\\bin\\aac-agent.exe'"
                    .to_owned(),
                format!(
                    "if (!(Test-Path -LiteralPath $f -PathType Leaf) -or (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash.ToLowerInvariant() -ne '{sha256}') {{ exit 87 }}"
                ),
                "& $f".to_owned(),
                "exit $LASTEXITCODE".to_owned(),
            ]
            .join("; ");
            let utf16: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
            format!(
                "powershell.exe -NoProfile -NonInteractive -EncodedCommand {}",
                base64::engine::general_purpose::STANDARD.encode(utf16)
            )
        }
        "mac" => format!(
            r#"f="$HOME/.cache/ai-account-center/bin/aac-agent"; [ -f "$f" ] && [ ! -L "$f" ] && [ "$(/usr/bin/shasum -a 256 "$f" | cut -d ' ' -f 1)" = '{sha256}' ] || exit 87; exec "$f""#
        ),
        _ => format!(
            r#"f="$HOME/.cache/ai-account-center/bin/aac-agent"; [ -f "$f" ] && [ ! -L "$f" ] && [ "$(sha256sum "$f" | cut -d ' ' -f 1)" = '{sha256}' ] || exit 87; exec "$f""#
        ),
    }
}

fn expand_ssh_option_path(home: &Path, raw: &str) -> Result<String, String> {
    let expanded = match raw.strip_prefix("~/") {
        Some(rest) => home.join(rest).to_string_lossy().into_owned(),
        None => raw.to_owned(),
    };
    let absolute = Path::new(&expanded).is_absolute();
    let normalized = if cfg!(windows) {
        expanded.replace('\\', "/")
    } else {
        expanded
    };
    if !absolute || normalized.contains(['\r', '\n', '%', '"', '\\']) {
        return Err("invalid ssh path setting in config".into());
    }
    Ok(normalized)
}

fn remote_agent_call(
    places: &Places,
    route: &aac_status::computers::EffectiveSshRoute,
    verb: &str,
    call_id: &str,
    args: Value,
    label: &str,
) -> Result<Value, String> {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};

    let host_id = &route.id;
    let target = &route.alias;
    let deadline = std::time::Instant::now() + REMOTE_INVENTORY_TIMEOUT;
    let path_env = std::env::var_os("PATH").unwrap_or_default();

    let sha256 = pinned_agent_sha256(&route.os)?;
    let known_hosts_raw = std::env::var("AAC_AGENT_KNOWN_HOSTS_FILE")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| route.known_hosts_file.clone())
        .unwrap_or_else(|| {
            places
                .home
                .join(".ssh")
                .join("known_hosts")
                .to_string_lossy()
                .into_owned()
        });
    let known_hosts = expand_ssh_option_path(&places.home, &known_hosts_raw)?;
    let identity_raw = std::env::var("AAC_AGENT_IDENTITY_FILE")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| route.identity_file.clone());

    let (_, capability_args) =
        aac_status::ssh_policy::capabilities(&path_env, Some(deadline), |_| {}).map_err(|_| {
            format!("ssh capability probe failed before checking {label} on {host_id} ({target})")
        })?;

    let mut argv = vec!["-T".to_owned()];
    for opt in aac_status::ssh_policy::SSH_ISOLATION {
        argv.push("-o".to_owned());
        argv.push(opt.to_owned());
    }
    argv.extend(capability_args);
    argv.push("-o".to_owned());
    argv.push(format!("UserKnownHostsFile=\"{known_hosts}\""));
    if let Some(id_raw) = identity_raw {
        let id_path = expand_ssh_option_path(&places.home, &id_raw)?;
        argv.push("-i".to_owned());
        argv.push(id_path);
        argv.push("-o".to_owned());
        argv.push("IdentitiesOnly=yes".to_owned());
    }
    let remote_cmd = remote_agent_run_command(&route.os, &sha256);
    argv.extend([
        "-o".to_owned(),
        "ServerAliveInterval=5".to_owned(),
        "-o".to_owned(),
        "ServerAliveCountMax=3".to_owned(),
        "--".to_owned(),
        target.to_owned(),
        remote_cmd,
    ]);

    let ssh_bin = aac_status::ssh_policy::verify_launch(&path_env, &argv, Some(deadline), |_| {})
        .map_err(|_| {
        format!(
            "ssh executable verification failed before checking {label} on {host_id} ({target})"
        )
    })?;
    let mut cmd = Command::new(&ssh_bin);
    aac_status::ssh_policy::ssh_environment(&mut cmd, Some(&path_env));
    let mut child = cmd
        .args(&argv)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| format!("could not launch ssh to check {label} on {host_id} ({target})"))?;
    let remaining_ms = deadline
        .saturating_duration_since(std::time::Instant::now())
        .as_millis()
        .clamp(1, REMOTE_INVENTORY_TIMEOUT.as_millis()) as u64;
    let frame = json!({
        "protocol": 1,
        "verb": verb,
        "id": call_id,
        "deadlineMs": remaining_ms,
        "args": args,
    })
    .to_string()
        + "\n";
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(frame.as_bytes());
        let _ = stdin.flush();
    }
    let mut stdout = child.stdout.take().ok_or_else(|| {
        let _ = child.kill();
        let _ = child.wait();
        format!("could not read ssh output from {host_id} ({target})")
    })?;
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        let mut total = 0usize;
        let cap = REMOTE_INVENTORY_MAX_BYTES + 1;
        loop {
            match stdout.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if total < cap {
                        let keep = (cap - total).min(n);
                        total += keep;
                        if tx.send(buf[..keep].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        }
    });
    let mut bytes = Vec::new();
    let status = loop {
        while let Ok(chunk) = rx.try_recv() {
            bytes.extend_from_slice(&chunk);
        }
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let Some(status) = status else {
        return Err(format!(
            "timed out checking {label} on {host_id} ({target}) over ssh"
        ));
    };
    loop {
        let now = std::time::Instant::now();
        if now >= deadline {
            break;
        }
        let step = deadline
            .saturating_duration_since(now)
            .min(std::time::Duration::from_millis(20));
        match rx.recv_timeout(step) {
            Ok(chunk) => bytes.extend_from_slice(&chunk),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    if bytes.len() > REMOTE_INVENTORY_MAX_BYTES {
        return Err(format!(
            "the {label} response from {host_id} ({target}) exceeded the size limit"
        ));
    }
    if !status.success() {
        let code = status.code().unwrap_or(-1);
        if code == 87 {
            return Err(format!(
                "the pinned aac-agent binary on {host_id} ({target}) is missing or does not match the catalog hash"
            ));
        }
        return Err(format!(
            "could not check {label} on {host_id} ({target}) over ssh (exit {code})"
        ));
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| format!("invalid response checking {label} on {host_id} ({target})"))?;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Ok(aac_protocol::Event::Result { id, value, .. }) =
            serde_json::from_str::<aac_protocol::Event>(line)
            && id == call_id
        {
            return Ok(value);
        }
    }
    Err(format!(
        "no {label} result returned by {host_id} ({target}) over ssh"
    ))
}

fn remote_codex_inventory(
    places: &Places,
    route: &aac_status::computers::EffectiveSshRoute,
) -> Result<Value, String> {
    remote_agent_call(
        places,
        route,
        "failover-inventory",
        "quarantine-codex",
        json!({
            "version": 1,
            "action": "inventory",
            "provider": "codex",
        }),
        "T3 Codex logins",
    )
}

fn remote_login_inventory(
    places: &Places,
    route: &aac_status::computers::EffectiveSshRoute,
) -> Result<Value, String> {
    remote_agent_call(
        places,
        route,
        "login-inventory",
        "quarantine-claude",
        json!({}),
        "static logins",
    )
}

fn is_tool_owned_codex(row: &Value) -> bool {
    let selectors: Vec<&str> = row["selectors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    selectors.iter().any(|s| *s == "t3" || *s == "discover")
        && selectors
            .iter()
            .all(|s| !s.starts_with("codex-profile:") || *s == "codex-profile:default")
}

fn codex_t3_inventory_complete(inventory: &Value) -> bool {
    if inventory["version"] != 1
        || inventory["action"] != "inventory"
        || inventory["failed"] == true
        || !inventory["candidates"].is_array()
    {
        return false;
    }
    !inventory["incompleteSelectors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|s| s == "t3" || s == "discover" || s == "*")
}

fn verify_codex_t3_logins(
    pins: &BTreeMap<String, CodexPin>,
    unpinned: &[String],
    t3_inventory: &Value,
    host: &str,
    ssh_host: Option<&str>,
) -> (Vec<String>, Result<(), String>) {
    let mut lines = Vec::new();
    let mut problems = Vec::new();
    let where_label = match ssh_host {
        Some(alias) => format!("{host} ({alias})"),
        None => host.to_owned(),
    };
    for name in unpinned {
        lines.push(format!(
            "  codex t3   {name}: refused (saved copy unpinned)"
        ));
        problems.push(format!(
            "{name}: its saved Codex copy could not be read, so no account can be pinned"
        ));
    }
    if pins.is_empty() {
        let verdict = if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; "))
        };
        return (lines, verdict);
    }
    if !codex_t3_inventory_complete(t3_inventory) {
        problems.push(format!(
            "the T3 Codex logins on {where_label} could not be listed completely"
        ));
        return (lines, Err(problems.join("; ")));
    }
    let candidates = t3_inventory["candidates"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    for (name, pin) in pins {
        let selected = candidates
            .iter()
            .filter(|row| {
                is_tool_owned_codex(row)
                    && row["locator"].as_str().is_some_and(valid_hex64)
                    && row["revision"].as_str().is_some_and(valid_hex64)
                    && row["identity"]["kind"] == "codex-principal-v1"
                    && row["identity"]["key"] == pin.identity.as_str()
            })
            .min_by(|a, b| a["locator"].as_str().cmp(&b["locator"].as_str()));
        match selected {
            Some(row)
                if row["email"]
                    .as_str()
                    .is_some_and(|e| e.eq_ignore_ascii_case(&pin.email)) =>
            {
                lines.push(format!(
                    "  codex t3   {name}: matched tool-owned login on {where_label}"
                ));
            }
            Some(_) => {
                lines.push(format!(
                    "  codex t3   {name}: refused (selected T3 Codex login email differs from pin on {where_label})"
                ));
                problems.push(format!(
                    "{name}: the selected tool-owned T3 Codex login on {where_label} has a different email from the saved profile's pin"
                ));
            }
            None => {
                lines.push(format!(
                    "  codex t3   {name}: refused (no matching T3 Codex login on {where_label})"
                ));
                problems.push(format!(
                    "{name}: no tool-owned T3 Codex login on {where_label} matches this profile's pinned account"
                ));
            }
        }
    }
    let verdict = if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    };
    (lines, verdict)
}

fn label(kind: Kind) -> &'static str {
    match kind {
        Kind::CodexSaved => "codex saved copy  ",
        Kind::ClaudeSignin => "claude sign-in    ",
    }
}

fn say(out: &mut impl std::io::Write, line: &str) {
    let _ = writeln!(out, "{line}");
}

pub(crate) struct Prepared {
    planned: Vec<Planned>,
    switch: Option<Switch>,
    unpinned: Vec<String>,
}

pub(crate) fn prepare(
    places: &Places,
    codex: bool,
    claude: &[String],
    renewal_host: Option<&str>,
    inventory: &Value,
    since: &str,
) -> Result<Prepared, String> {
    let mut planned = Vec::new();
    let mut pins = None;
    let mut unpinned = Vec::new();
    if codex {
        let names = codex_names(places);
        let found = codex_pins(inventory, &names).ok_or(
            "the Codex logins on this computer could not be read here, so no account can be pinned; nothing was moved",
        )?;
        for name in &names {
            if !found.contains_key(name) {
                unpinned.push(name.clone());
            }
            planned.push(Planned {
                kind: Kind::CodexSaved,
                profile: name.clone(),
            });
        }
        pins = Some(found);
    }
    planned.extend(claude.iter().map(|profile| Planned {
        kind: Kind::ClaudeSignin,
        profile: profile.clone(),
    }));
    let switch = (pins.is_some() || renewal_host.is_some()).then(|| Switch {
        version: 1,
        since: since.to_owned(),
        codex: pins,
        claude_renewal_host: renewal_host.map(str::to_owned),
    });
    Ok(Prepared {
        planned,
        switch,
        unpinned,
    })
}

fn quarantine(args: &[OsString], out: &mut impl std::io::Write) -> i32 {
    let request = match parse(args) {
        Ok(request) => request,
        Err(why) => {
            say(out, &format!("Refused: {why}. Nothing was moved."));
            return 2;
        }
    };
    let (places, since) =
        match places(request.data_root.as_deref()).and_then(|p| now_stamp().map(|at| (p, at))) {
            Ok(found) => found,
            Err(why) => {
                say(out, &format!("Refused: {why}. Nothing was moved."));
                return 1;
            }
        };
    let placement = configured_placement();
    let (lines, verdict) = check_claude_at(&places, &request, &placement);
    for line in &lines {
        say(out, line);
    }
    if let Err(why) = verdict {
        say(out, &format!("Refused: {why}. Nothing was moved."));
        return 1;
    }
    let inventory = if request.codex {
        inventory(&places)
    } else {
        Value::Null
    };
    let prepared = match prepare(
        &places,
        request.codex,
        &request.claude,
        request.renewal_host.as_deref(),
        &inventory,
        &since,
    ) {
        Ok(prepared) => prepared,
        Err(why) => {
            say(out, &format!("Refused: {why}."));
            return 1;
        }
    };
    if request.codex {
        let empty = BTreeMap::new();
        let pins = prepared
            .switch
            .as_ref()
            .and_then(|s| s.codex.as_ref())
            .unwrap_or(&empty);
        if !pins.is_empty() || !prepared.unpinned.is_empty() {
            let (codex_lines, codex_verdict) = match &placement {
                Placement::Local(local_host) => {
                    verify_codex_t3_logins(pins, &prepared.unpinned, &inventory, local_host, None)
                }
                Placement::OffHost => match offhost_codex_t3_route(&places).and_then(|route| {
                    remote_codex_inventory(&places, &route).map(|remote| (route, remote))
                }) {
                    Ok((route, remote_inv)) => verify_codex_t3_logins(
                        pins,
                        &prepared.unpinned,
                        &remote_inv,
                        &route.id,
                        Some(&route.alias),
                    ),
                    Err(why) => (Vec::new(), Err(why)),
                },
            };
            for line in &codex_lines {
                say(out, line);
            }
            if let Err(why) = codex_verdict {
                say(out, &format!("Refused: {why}. Nothing was moved."));
                return 1;
            }
        }
    }
    if request.dry_run {
        say(out, "Dry run: nothing is moved.");
        for item in &prepared.planned {
            let there = match item.kind {
                Kind::CodexSaved => places.codex_copy(&item.profile),
                Kind::ClaudeSignin => places.claude_signin(&item.profile),
            }
            .is_some_and(|p| std::fs::symlink_metadata(p).is_ok());
            say(
                out,
                &format!(
                    "  {} {} {}",
                    if there { "would move" } else { "absent    " },
                    label(item.kind),
                    item.profile
                ),
            );
        }
        report_switch(out, prepared.switch.as_ref(), &prepared.unpinned);
        return 0;
    }
    let command = restore_command(&places);
    match rollback::quarantine(
        &places,
        &prepared.planned,
        prepared.switch.as_ref(),
        &since,
        &command,
    ) {
        Ok(done) => {
            say(
                out,
                &format!(
                    "Quarantined {} file(s) into {} (0700). Nothing was deleted.",
                    done.moved.len(),
                    places.folder().display()
                ),
            );
            for m in &done.moved {
                say(
                    out,
                    &format!("  moved      {} {}", label(m.kind), m.profile),
                );
            }
            for (kind, profile) in &done.absent {
                say(out, &format!("  absent     {} {}", label(*kind), profile));
            }
            if done.switched {
                report_switch(out, prepared.switch.as_ref(), &prepared.unpinned);
            }
            if done.moved.is_empty() && !done.switched {
                say(out, "Nothing to quarantine on this computer.");
                return 0;
            }
            say(out, "To put everything back on this computer, run:");
            say(out, &format!("  {command}"));
            0
        }
        Err(refused) => {
            let why = match refused {
                Refused::AlreadyInPlace => {
                    "a quarantine is already in place on this computer; restore it first (aac-agent --logins-status shows it)".to_owned()
                }
                Refused::BadName(name) => format!("{name} is not a profile name"),
                Refused::Unsafe(kind, profile) => format!(
                    "the {}for {profile} is a link, has a second hard link or is not this user's file",
                    label(kind)
                ),
                Refused::MoveFailed(kind, profile) => format!(
                    "the {}for {profile} could not be moved (another disk?)",
                    label(kind)
                ),
                Refused::Failure(failure) => failure.detail.as_str().to_owned(),
            };
            let recovery = rollback::read_manifest(&places.ccs).ok().flatten();
            if let Some(manifest) = recovery {
                say(
                    out,
                    &format!(
                        "Refused: {why}. {} file(s) stay quarantined in {}; to put them back, run: {}",
                        manifest.moved.len(),
                        places.folder().display(),
                        manifest.restore
                    ),
                );
            } else {
                say(out, &format!("Refused: {why}. Nothing was moved."));
            }
            1
        }
    }
}

fn report_switch(out: &mut impl std::io::Write, switch: Option<&Switch>, unpinned: &[String]) {
    let Some(switch) = switch else { return };
    if let Some(pins) = &switch.codex {
        say(
            out,
            &format!(
                "Switch: Codex accounts are read only through a T3 instance's own login ({} account(s) pinned by identity).",
                pins.len()
            ),
        );
        for name in unpinned {
            say(
                out,
                &format!(
                    "  {name}: its login could not be read, so no account is pinned; it will show as unavailable"
                ),
            );
        }
    }
    if let Some(host) = &switch.claude_renewal_host {
        say(
            out,
            &format!("Switch: Claude renewal only on {host}, one sign-in per account."),
        );
    }
}

fn restore(out: &mut impl std::io::Write, data_root: Option<&str>) -> i32 {
    let places = match places(data_root) {
        Ok(places) => places,
        Err(why) => {
            say(out, &format!("Refused: {why}. Nothing changed."));
            return 1;
        }
    };
    let at = match now_stamp() {
        Ok(at) => at,
        Err(why) => {
            say(out, &format!("Refused: {why}. Nothing changed."));
            return 1;
        }
    };
    match rollback::restore(&places, &at) {
        Ok(done) => {
            for m in &done.back {
                say(
                    out,
                    &format!("  back       {} {}", label(m.kind), m.profile),
                );
            }
            for (m, kept) in &done.kept {
                say(
                    out,
                    &format!(
                        "  kept       {} {}: {}",
                        label(m.kind),
                        m.profile,
                        kept.reason()
                    ),
                );
            }
            if done.switch_removed {
                say(
                    out,
                    "Switch off: Codex reads and Claude renewal are as before step 3.",
                );
            }
            if done.back.is_empty() && done.kept.is_empty() && !done.switch_removed {
                say(out, "Nothing to restore on this computer.");
            }
            if done.kept.is_empty() {
                0
            } else {
                say(
                    out,
                    &format!(
                        "{} file(s) stay in {}; the record lists them.",
                        done.kept.len(),
                        places.folder().display()
                    ),
                );
                1
            }
        }
        Err(failure) => {
            say(
                out,
                &format!("Refused: {}. Nothing changed.", failure.detail.as_str()),
            );
            1
        }
    }
}

fn status(out: &mut impl std::io::Write, data_root: Option<&str>) -> i32 {
    let places = match places(data_root) {
        Ok(places) => places,
        Err(why) => {
            say(out, &format!("Refused: {why}."));
            return 1;
        }
    };
    let manifest: Result<Option<Manifest>, _> = rollback::read_manifest(&places.ccs);
    let switch = rollback::read_switch(&places.ccs);
    if matches!((&manifest, &switch), (Ok(None), Ok(None))) {
        say(out, "No quarantine and no switch on this computer.");
    }
    match manifest {
        Ok(Some(m)) => {
            say(
                out,
                &format!(
                    "Quarantine since {}: {} file(s).",
                    m.at,
                    m.moved.len() + m.set_aside.len()
                ),
            );
            for moved in &m.moved {
                say(
                    out,
                    &format!("  held       {} {}", label(moved.kind), moved.profile),
                );
            }
            for entry in &m.set_aside {
                say(
                    out,
                    &format!(
                        "  set aside  {} {} (since {})",
                        label(entry.moved.kind),
                        entry.moved.profile,
                        entry.at
                    ),
                );
            }
            say(out, &format!("Restore: {}", m.restore));
        }
        Ok(None) => {}
        Err(_) => say(
            out,
            "The quarantine record cannot be read (nothing was changed).",
        ),
    }
    match switch {
        Ok(Some(s)) => report_switch(out, Some(&s), &[]),
        Ok(None) => {}
        Err(_) => say(
            out,
            "The step 3 switch cannot be read: Codex rows show unavailable and Claude renewal is paused.",
        ),
    }
    0
}

#[derive(Debug, Default, PartialEq, Eq)]
struct PinCodexRequest {
    name: String,
    email: Option<String>,
    data_root: Option<String>,
    dry_run: bool,
}

fn parse_pin_codex(args: &[OsString]) -> Result<PinCodexRequest, String> {
    let mut name: Option<String> = None;
    let mut email: Option<String> = None;
    let mut data_root: Option<String> = None;
    let mut dry_run = false;
    let mut words = args
        .iter()
        .map(|a| a.to_str().ok_or("arguments must be UTF-8"));
    while let Some(word) = words.next() {
        let word = word?;
        match word {
            "--dry-run" if !dry_run => dry_run = true,
            "--data-root" if data_root.is_none() => {
                let root = words
                    .next()
                    .ok_or("--data-root takes a non-empty UTF-8 path")??;
                if root.is_empty() {
                    return Err("--data-root takes a non-empty UTF-8 path".into());
                }
                data_root = Some(root.to_owned());
            }
            "--email" if email.is_none() => {
                let value = words.next().ok_or("--email takes an email address")??;
                if !rollback::valid_codex_email(value) {
                    return Err("--email takes a valid email address".into());
                }
                email = Some(value.to_owned());
            }
            flag if flag.starts_with('-') => {
                return Err(format!("unknown or repeated argument: {flag}"));
            }
            positional if name.is_none() => {
                if !rollback::valid_name(positional)
                    || aac_files::codex_registry::profile_name_error(positional).is_err()
                {
                    return Err(format!("invalid Codex profile name: {positional}"));
                }
                name = Some(positional.to_owned());
            }
            other => return Err(format!("unexpected argument: {other}")),
        }
    }
    let Some(name) = name else {
        return Err(
            "usage: aac-agent --logins-pin-codex <profile-name> [--email <email>] [--data-root <path>] [--dry-run]"
                .into(),
        );
    };
    Ok(PinCodexRequest {
        name,
        email,
        data_root,
        dry_run,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DiscoveredCodex {
    identity: String,
    email: String,
    plan: Option<String>,
    locator: String,
}

fn registry_emails(registry: &aac_files::codex_registry::Registry) -> Vec<String> {
    registry
        .profiles
        .iter()
        .filter_map(|(_, meta)| {
            meta.iter()
                .find(|(k, _)| k == "email")
                .and_then(|(_, v)| match v {
                    aac_files::codex_registry::Field::Str(text) if !text.is_empty() => {
                        Some(text.clone())
                    }
                    _ => None,
                })
        })
        .collect()
}

fn unpinned_codex_candidates(
    t3_inventory: &Value,
    existing_pins: &BTreeMap<String, CodexPin>,
    existing_emails: &[String],
    where_label: &str,
) -> Result<Vec<DiscoveredCodex>, String> {
    if !codex_t3_inventory_complete(t3_inventory) {
        return Err(format!(
            "the T3 Codex logins on {where_label} could not be listed completely"
        ));
    }
    let candidates = t3_inventory["candidates"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut by_identity: BTreeMap<String, DiscoveredCodex> = BTreeMap::new();
    for row in candidates {
        if !is_tool_owned_codex(row) {
            continue;
        }
        let Some(locator) = row["locator"].as_str().filter(|s| valid_hex64(s)) else {
            continue;
        };
        if !row["revision"].as_str().is_some_and(valid_hex64) {
            continue;
        }
        if row["identity"]["kind"] != "codex-principal-v1" {
            continue;
        }
        let Some(identity) = row["identity"]["key"].as_str().filter(|s| valid_hex64(s)) else {
            continue;
        };
        let Some(email) = row["email"]
            .as_str()
            .map(str::trim)
            .filter(|e| rollback::valid_codex_email(e))
        else {
            continue;
        };
        let plan = row["plan"]
            .as_str()
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_owned);
        let replace = by_identity
            .get(identity)
            .is_none_or(|cur| locator < cur.locator.as_str());
        if replace {
            by_identity.insert(
                identity.to_owned(),
                DiscoveredCodex {
                    identity: identity.to_owned(),
                    email: email.to_owned(),
                    plan,
                    locator: locator.to_owned(),
                },
            );
        }
    }
    let mut out: Vec<DiscoveredCodex> = by_identity
        .into_values()
        .filter(|cand| {
            !existing_pins.values().any(|pin| {
                pin.identity == cand.identity || pin.email.eq_ignore_ascii_case(&cand.email)
            }) && !existing_emails
                .iter()
                .any(|email| email.eq_ignore_ascii_case(&cand.email))
        })
        .collect();
    out.sort_by(|a, b| {
        a.email
            .to_ascii_lowercase()
            .cmp(&b.email.to_ascii_lowercase())
            .then_with(|| a.identity.cmp(&b.identity))
    });
    Ok(out)
}

fn select_codex_candidate(
    candidates: &[DiscoveredCodex],
    email_filter: Option<&str>,
    where_label: &str,
) -> Result<DiscoveredCodex, String> {
    if let Some(wanted) = email_filter {
        let matches: Vec<&DiscoveredCodex> = candidates
            .iter()
            .filter(|c| c.email.eq_ignore_ascii_case(wanted))
            .collect();
        return match matches.as_slice() {
            [only] => Ok((*only).clone()),
            [] => Err(format!(
                "no unpinned T3 Codex login for {wanted} was found on {where_label}"
            )),
            _ => Err(format!(
                "multiple distinct unpinned T3 Codex logins share email {wanted} on {where_label}"
            )),
        };
    }
    match candidates {
        [only] => Ok(only.clone()),
        [] => Err(format!(
            "no unpinned T3 Codex login was found on {where_label}; sign in to the T3 Codex instance first"
        )),
        many => {
            let emails: Vec<&str> = many.iter().map(|c| c.email.as_str()).collect();
            Err(format!(
                "multiple unpinned T3 Codex logins found on {where_label} ({}); pass --email <email> to choose one",
                emails.join(", ")
            ))
        }
    }
}

fn codex_folder_or_quarantine_reason(
    ccs: &Path,
    name: &str,
) -> Result<Option<&'static str>, &'static str> {
    let folder = ccs.join("codex-instances").join(name);
    match aac_files::read::entry_exists(&folder) {
        Ok(true) => {
            return Ok(Some(
                "an existing codex-instances folder already uses that profile name",
            ));
        }
        Ok(false) => {}
        Err(_) => return Err("codex-instances could not be checked safely"),
    }
    match rollback::has_quarantined_codex(ccs, name) {
        Ok(true) => Ok(Some(
            "a quarantined saved copy in disabled-rollback already uses that profile name",
        )),
        Ok(false) => Ok(None),
        Err(_) => Err("disabled-rollback/manifest.json could not be read safely"),
    }
}

fn pin_error_reason(err: rollback::PinError) -> &'static str {
    match err {
        rollback::PinError::NameInUse => "that profile name is already pinned",
        rollback::PinError::DuplicateIdentity => "that Codex account is already pinned",
        rollback::PinError::Step3Off => "Central Logins step 3 is not enabled",
        rollback::PinError::CodexNotSwitched => "step 3 Codex pinning is not enabled",
        rollback::PinError::TooMany => "step 3 already holds the maximum number of pins",
        rollback::PinError::BadName => "profile name is not valid",
        rollback::PinError::BadPin => "candidate identity or email is not valid",
        rollback::PinError::Failure(failure) => match failure.cause {
            aac_core::Cause::Busy => "logins-step3.json is busy right now",
            aac_core::Cause::Damaged => "logins-step3.json cannot be read safely",
            _ => "logins-step3.json could not be updated safely",
        },
    }
}

fn pin_codex_with_inventory(
    places: &Places,
    request: &PinCodexRequest,
    t3_inventory: &Value,
    where_label: &str,
    stamp: &str,
    out: &mut impl std::io::Write,
) -> i32 {
    pin_codex_with_inventory_ops(
        places,
        request,
        t3_inventory,
        where_label,
        stamp,
        out,
        |metadata, ccs, bytes| metadata.writer().codex_metadata(ccs, bytes),
        rollback::pin_codex_with,
        rollback::unpin_codex_with,
    )
}

#[allow(clippy::too_many_arguments)]
fn pin_codex_with_inventory_ops<FReg, FPin, FUnpin>(
    places: &Places,
    request: &PinCodexRequest,
    t3_inventory: &Value,
    where_label: &str,
    stamp: &str,
    out: &mut impl std::io::Write,
    mut write_registry: FReg,
    mut write_pin: FPin,
    mut unpin_fn: FUnpin,
) -> i32
where
    FReg: FnMut(&aac_files::profile_writes::CodexLease, &Path, &[u8]) -> std::io::Result<()>,
    FPin: FnMut(
        &Path,
        &aac_files::OwnedStore,
        &str,
        CodexPin,
    ) -> Result<rollback::Switch, rollback::PinError>,
    FUnpin: FnMut(
        &Path,
        &aac_files::OwnedStore,
        &str,
    ) -> Result<Option<rollback::Switch>, aac_core::Failure>,
{
    let switch = match rollback::read_switch(&places.ccs) {
        Ok(Some(sw)) => sw,
        Ok(None) => {
            say(
                out,
                "Refused: Central Logins step 3 is not enabled on this computer. Nothing changed.",
            );
            return 1;
        }
        Err(_) => {
            say(
                out,
                "Refused: the step 3 switch cannot be read safely. Nothing changed.",
            );
            return 1;
        }
    };
    let Some(existing_pins) = switch.codex.as_ref() else {
        say(
            out,
            "Refused: step 3 Codex identity pinning is not enabled in logins-step3.json. Nothing changed.",
        );
        return 1;
    };
    match codex_folder_or_quarantine_reason(&places.ccs, &request.name) {
        Ok(Some(why)) => {
            say(out, &format!("Refused: {why}. Nothing changed."));
            return 1;
        }
        Err(why) => {
            say(out, &format!("Refused: {why}. Nothing changed."));
            return 1;
        }
        Ok(None) => {}
    }
    let reg_path = places.ccs.join("codex-profiles.yaml");
    let current_registry = match aac_files::read::entry_exists(&reg_path) {
        Ok(false) => aac_files::codex_registry::Registry::empty(),
        Ok(true) => match aac_files::codex_registry::read(&reg_path) {
            Some(reg) => reg,
            None => {
                say(
                    out,
                    "Refused: codex-profiles.yaml could not be read safely. Nothing changed.",
                );
                return 1;
            }
        },
        Err(_) => {
            say(
                out,
                "Refused: codex-profiles.yaml could not be checked safely. Nothing changed.",
            );
            return 1;
        }
    };
    if current_registry.has(&request.name) {
        say(
            out,
            &format!(
                "Refused: Codex profile {} already exists in codex-profiles.yaml. Nothing changed.",
                request.name
            ),
        );
        return 1;
    }
    if current_registry.profiles.len() >= 16 {
        say(
            out,
            "Refused: Codex already has the maximum of 16 profiles. Nothing changed.",
        );
        return 1;
    }
    let existing_emails = registry_emails(&current_registry);
    let complete_pins: BTreeMap<String, CodexPin> = existing_pins
        .iter()
        .filter(|(name, _)| current_registry.has(name))
        .map(|(name, pin)| (name.clone(), pin.clone()))
        .collect();
    let candidates = match unpinned_codex_candidates(
        t3_inventory,
        &complete_pins,
        &existing_emails,
        where_label,
    ) {
        Ok(found) => found,
        Err(why) => {
            say(out, &format!("Refused: {why}. Nothing changed."));
            return 1;
        }
    };
    let chosen = match select_codex_candidate(&candidates, request.email.as_deref(), where_label) {
        Ok(chosen) => chosen,
        Err(why) => {
            say(out, &format!("Refused: {why}. Nothing changed."));
            return 1;
        }
    };
    let planned_repair = match existing_pins.get(&request.name) {
        Some(existing)
            if existing.identity == chosen.identity
                && existing.email.eq_ignore_ascii_case(&chosen.email) =>
        {
            true
        }
        Some(_) => {
            say(
                out,
                &format!(
                    "Refused: Codex profile {} is already pinned to a different account. Nothing changed.",
                    request.name
                ),
            );
            return 1;
        }
        None => {
            if let Some((other_name, _)) = existing_pins.iter().find(|(_, pin)| {
                pin.identity == chosen.identity || pin.email.eq_ignore_ascii_case(&chosen.email)
            }) {
                say(
                    out,
                    &format!(
                        "Refused: that Codex account is already pinned as profile {other_name}. Use --logins-pin-codex {other_name} to repair it, or remove codex:{other_name} first. Nothing changed."
                    ),
                );
                return 1;
            }
            false
        }
    };
    let id_short = &chosen.identity[..12];
    if request.dry_run {
        say(out, "Dry run: nothing is changed.");
        let verb = if planned_repair {
            "would repair"
        } else {
            "would pin "
        };
        say(
            out,
            &format!(
                "  {} codex:{} ({}{}, identity {}...) from T3 login on {}",
                verb,
                request.name,
                chosen.email,
                chosen
                    .plan
                    .as_deref()
                    .map(|p| format!(", {p}"))
                    .unwrap_or_default(),
                id_short,
                where_label
            ),
        );
        return 0;
    }
    let metadata = match aac_files::profile_writes::CodexLease::registry(&places.ccs) {
        Ok(lease) => lease,
        Err(_) => {
            say(
                out,
                "Refused: could not lock codex-profiles.yaml. Nothing changed.",
            );
            return 1;
        }
    };
    let _manifest_store = match aac_files::registry::claim_as_agent(
        rollback::MANIFEST_ROW,
        &places.ccs,
        None,
    ) {
        Ok(store) => store,
        Err(failure) => {
            say(
                out,
                &format!(
                    "Refused: could not lock disabled-rollback/manifest.json ({}). Nothing changed.",
                    failure.detail.as_str()
                ),
            );
            return 1;
        }
    };
    let switch_store =
        match aac_files::registry::claim_as_agent(rollback::SWITCH_ROW, &places.ccs, None) {
            Ok(store) => store,
            Err(failure) => {
                say(
                    out,
                    &format!(
                        "Refused: could not lock logins-step3.json ({}). Nothing changed.",
                        failure.detail.as_str()
                    ),
                );
                return 1;
            }
        };
    match codex_folder_or_quarantine_reason(&places.ccs, &request.name) {
        Ok(Some(why)) => {
            say(out, &format!("Refused: {why}. Nothing changed."));
            return 1;
        }
        Err(why) => {
            say(out, &format!("Refused: {why}. Nothing changed."));
            return 1;
        }
        Ok(None) => {}
    }
    let mut locked_registry = match aac_files::read::entry_exists(&reg_path) {
        Ok(false) => aac_files::codex_registry::Registry::empty(),
        Ok(true) => match aac_files::codex_registry::read(&reg_path) {
            Some(reg) => reg,
            None => {
                say(
                    out,
                    "Refused: codex-profiles.yaml could not be read safely. Nothing changed.",
                );
                return 1;
            }
        },
        Err(_) => {
            say(
                out,
                "Refused: codex-profiles.yaml could not be checked safely. Nothing changed.",
            );
            return 1;
        }
    };
    if locked_registry.has(&request.name) || locked_registry.profiles.len() >= 16 {
        say(
            out,
            "Refused: codex-profiles.yaml changed while locking. Nothing changed.",
        );
        return 1;
    }
    if registry_emails(&locked_registry)
        .iter()
        .any(|e| e.eq_ignore_ascii_case(&chosen.email))
    {
        say(
            out,
            &format!(
                "Refused: {} is already saved in codex-profiles.yaml. Nothing changed.",
                chosen.email
            ),
        );
        return 1;
    }
    let locked_pins = match rollback::read_switch(&places.ccs) {
        Ok(Some(sw)) => match sw.codex {
            Some(pins) => pins,
            None => {
                say(
                    out,
                    "Refused: step 3 Codex identity pinning is not enabled in logins-step3.json. Nothing changed.",
                );
                return 1;
            }
        },
        Ok(None) => {
            say(
                out,
                "Refused: Central Logins step 3 is not enabled on this computer. Nothing changed.",
            );
            return 1;
        }
        Err(_) => {
            say(
                out,
                "Refused: the step 3 switch cannot be read safely. Nothing changed.",
            );
            return 1;
        }
    };
    let repair = match locked_pins.get(&request.name) {
        Some(existing)
            if existing.identity == chosen.identity
                && existing.email.eq_ignore_ascii_case(&chosen.email) =>
        {
            true
        }
        Some(_) => {
            say(
                out,
                "Refused: logins-step3.json changed while locking. Nothing changed.",
            );
            return 1;
        }
        None => {
            if let Some((other_name, _)) = locked_pins.iter().find(|(_, pin)| {
                pin.identity == chosen.identity || pin.email.eq_ignore_ascii_case(&chosen.email)
            }) {
                say(
                    out,
                    &format!(
                        "Refused: that Codex account is already pinned as profile {other_name}. Use --logins-pin-codex {other_name} to repair it, or remove codex:{other_name} first. Nothing changed."
                    ),
                );
                return 1;
            }
            if locked_pins.len() >= 64 {
                say(
                    out,
                    "Refused: step 3 already holds the maximum number of pins. Nothing changed.",
                );
                return 1;
            }
            false
        }
    };
    let Some(prior_registry) = aac_files::codex_registry::emit(&locked_registry) else {
        say(
            out,
            "Refused: codex-profiles.yaml could not be prepared safely. Nothing changed.",
        );
        return 1;
    };
    let fields = vec![
        (
            "email".into(),
            aac_files::codex_registry::Field::Str(chosen.email.clone()),
        ),
        (
            "plan_type".into(),
            chosen.plan.clone().map_or(
                aac_files::codex_registry::Field::Null,
                aac_files::codex_registry::Field::Str,
            ),
        ),
    ];
    let Some(next_registry) = locked_registry
        .create(&request.name, stamp, fields)
        .ok()
        .and_then(|()| aac_files::codex_registry::emit(&locked_registry))
    else {
        say(
            out,
            "Refused: codex-profiles.yaml could not be prepared safely. Nothing changed.",
        );
        return 1;
    };
    if write_registry(&metadata, &places.ccs, next_registry.as_bytes()).is_err() {
        say(
            out,
            "Refused: codex-profiles.yaml could not be updated safely. Nothing changed.",
        );
        return 1;
    }
    if repair {
        say(
            out,
            &format!(
                "Repaired codex:{} ({}{}, identity {}...) in codex-profiles.yaml from existing pin on {}.",
                request.name,
                chosen.email,
                chosen
                    .plan
                    .as_deref()
                    .map(|p| format!(", {p}"))
                    .unwrap_or_default(),
                id_short,
                where_label
            ),
        );
        return 0;
    }
    let pin = CodexPin {
        identity: chosen.identity.clone(),
        email: chosen.email.clone(),
    };
    if let Err(err) = write_pin(&places.ccs, &switch_store, &request.name, pin) {
        let why = pin_error_reason(err);
        match rollback::read_switch(&places.ccs) {
            Ok(Some(sw))
                if sw
                    .codex
                    .as_ref()
                    .is_some_and(|pins| pins.contains_key(&request.name)) =>
            {
                if unpin_fn(&places.ccs, &switch_store, &request.name).is_err() {
                    match rollback::read_switch(&places.ccs) {
                        Ok(Some(after_unpin))
                            if after_unpin
                                .codex
                                .as_ref()
                                .is_some_and(|pins| pins.contains_key(&request.name)) =>
                        {
                            say(
                                out,
                                &format!(
                                    "Refused: {why}; logins-step3.json still contains {} and could not be rolled back, so codex-profiles.yaml was kept in sync.",
                                    request.name
                                ),
                            );
                        }
                        Err(_) => {
                            say(
                                out,
                                &format!(
                                    "Refused: {why}; logins-step3.json could not be verified after rollback failed, so codex-profiles.yaml still lists {}.",
                                    request.name
                                ),
                            );
                        }
                        Ok(_) => {
                            if write_registry(&metadata, &places.ccs, prior_registry.as_bytes())
                                .is_ok()
                            {
                                say(out, &format!("Refused: {why}. Nothing changed."));
                            } else {
                                say(
                                    out,
                                    &format!(
                                        "Refused: {why}; logins-step3.json was unpinned, but codex-profiles.yaml could not be restored and still lists {} (unpinned).",
                                        request.name
                                    ),
                                );
                            }
                        }
                    }
                } else if write_registry(&metadata, &places.ccs, prior_registry.as_bytes()).is_ok()
                {
                    say(out, &format!("Refused: {why}. Nothing changed."));
                } else {
                    say(
                        out,
                        &format!(
                            "Refused: {why}; codex-profiles.yaml could not be restored and may still list {} (unpinned).",
                            request.name
                        ),
                    );
                }
            }
            Err(_) => {
                say(
                    out,
                    &format!(
                        "Refused: {why}; logins-step3.json could not be verified for rollback, so codex-profiles.yaml was kept.",
                    ),
                );
            }
            Ok(_) => {
                if write_registry(&metadata, &places.ccs, prior_registry.as_bytes()).is_ok() {
                    say(out, &format!("Refused: {why}. Nothing changed."));
                } else {
                    say(
                        out,
                        &format!(
                            "Refused: {why}; codex-profiles.yaml could not be restored and may still list {} (unpinned).",
                            request.name
                        ),
                    );
                }
            }
        }
        return 1;
    }
    say(
        out,
        &format!(
            "Pinned codex:{} ({}{}, identity {}...) from T3 login on {}.",
            request.name,
            chosen.email,
            chosen
                .plan
                .as_deref()
                .map(|p| format!(", {p}"))
                .unwrap_or_default(),
            id_short,
            where_label
        ),
    );
    0
}

fn pin_codex(args: &[OsString], out: &mut impl std::io::Write) -> i32 {
    let request = match parse_pin_codex(args) {
        Ok(request) => request,
        Err(why) => {
            say(out, &format!("Refused: {why}"));
            return 2;
        }
    };
    let (places, stamp) =
        match places(request.data_root.as_deref()).and_then(|p| now_stamp().map(|at| (p, at))) {
            Ok(found) => found,
            Err(why) => {
                say(out, &format!("Refused: {why}. Nothing changed."));
                return 1;
            }
        };
    let placement = configured_placement();
    let (t3_inventory, where_label) = match &placement {
        Placement::Local(local_host) => (inventory(&places), local_host.clone()),
        Placement::OffHost => match offhost_codex_t3_route(&places).and_then(|route| {
            remote_codex_inventory(&places, &route).map(|inv| {
                let label = format!("{} ({})", route.id, route.alias);
                (inv, label)
            })
        }) {
            Ok(found) => found,
            Err(why) => {
                say(out, &format!("Refused: {why}. Nothing changed."));
                return 1;
            }
        },
    };
    pin_codex_with_inventory(&places, &request, &t3_inventory, &where_label, &stamp, out)
}

/// `--logins-quarantine`, `--logins-restore`, `--logins-status`, `--logins-pin-codex`; `None` for any other flag.
pub fn subcommand(flag: &str, args: &[OsString]) -> Option<i32> {
    let mut out = std::io::stdout().lock();
    Some(match flag {
        "--logins-quarantine" => quarantine(args, &mut out),
        "--logins-pin-codex" => pin_codex(args, &mut out),
        "--logins-restore" => match parse_data_root(args) {
            Ok(root) => restore(&mut out, root.as_deref()),
            Err(why) => {
                say(&mut out, &format!("Refused: {why}"));
                2
            }
        },
        "--logins-status" => match parse_data_root(args) {
            Ok(root) => status(&mut out, root.as_deref()),
            Err(why) => {
                say(&mut out, &format!("Refused: {why}"));
                2
            }
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn words(text: &str) -> Vec<OsString> {
        text.split_whitespace().map(OsString::from).collect()
    }

    #[test]
    fn arguments_are_explicit() {
        assert_eq!(
            parse(&words("--codex --claude-renewal-host ubuntu")).unwrap(),
            Request {
                codex: true,
                claude: vec![],
                renewal_host: Some("ubuntu".into()),
                dry_run: false,
                ..Request::default()
            }
        );
        assert_eq!(
            parse(&words("--claude default,party --dry-run"))
                .unwrap()
                .claude,
            ["default", "party"]
        );
        for bad in [
            "",
            "--dry-run",
            "--claude",
            "--claude ../x",
            "--codex --codex",
            "--claude a,a",
            "--claude a=../x",
            "--claude =x",
            "--purge",
        ] {
            assert!(parse(&words(bad)).is_err(), "{bad}");
        }
        let both = parse(&words(
            "--claude default=work,tokentest --claude-renewal-host ubuntu",
        ))
        .unwrap();
        assert_eq!(both.claude, ["default", "tokentest"]);
        assert_eq!(both.claude_accounts["default"], "work");
        assert!(!both.claude_accounts.contains_key("tokentest"));
    }

    #[test]
    fn restore_and_status_accept_data_root() {
        assert_eq!(parse_data_root(&[]).unwrap(), None);
        assert_eq!(
            parse_data_root(&[
                OsString::from("--data-root"),
                OsString::from("/tmp/aac root")
            ])
            .unwrap(),
            Some("/tmp/aac root".into())
        );
        assert!(parse_data_root(&words("--data-root")).is_err());
        assert!(parse_data_root(&words("--other /tmp/aac")).is_err());
    }

    #[test]
    fn the_restore_command_carries_the_selected_root() {
        assert_eq!(
            restore_command_for(
                "/opt/aac/aac-agent",
                Path::new("/data/aac root/it's"),
                false
            ),
            "'/opt/aac/aac-agent' --logins-restore --data-root '/data/aac root/it'\\''s'"
        );
        assert_eq!(
            restore_command_for(
                r"C:\Program Files\AAC\aac-agent.exe",
                Path::new(r"C:\aac alt & co"),
                true
            ),
            r#""C:\Program Files\AAC\aac-agent.exe" --logins-restore --data-root "C:\aac alt & co""#
        );
        let places = Places {
            home: PathBuf::from("/home/test"),
            ccs: PathBuf::from("/data/aac root"),
        };
        assert!(
            restore_command(&places).ends_with(if cfg!(windows) {
                " --logins-restore --data-root \"/data/aac root\""
            } else {
                " --logins-restore --data-root '/data/aac root'"
            }),
            "{}",
            restore_command(&places)
        );
    }

    #[test]
    fn the_agent_commands_select_the_dashboard_root() {
        let root = if cfg!(windows) {
            "C:/fixture"
        } else {
            "/fixture"
        };
        let at = |rel: &str| format!("{root}/{rel}");
        let home = PathBuf::from(at("home"));
        let env = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect()
        };
        let ccs = |e: &BTreeMap<String, String>, root: Option<&str>| {
            places_from(home.clone(), e, root).unwrap().ccs
        };
        assert_eq!(ccs(&env(&[]), None), home.join(".ccs"));
        assert_eq!(
            ccs(&env(&[("CCS_DIR", &at("aac-data"))]), None),
            PathBuf::from(at("aac-data"))
        );
        assert_eq!(
            ccs(&env(&[("CCS_HOME", &at("alternate-home"))]), None),
            PathBuf::from(at("alternate-home")).join(".ccs")
        );
        assert_eq!(
            ccs(
                &env(&[("CCS_DIR", &at("aac-data")), ("CCS_HOME", &at("x"))]),
                None
            ),
            PathBuf::from(at("aac-data"))
        );
        assert_eq!(
            ccs(&env(&[("CCS_DIR", ""), ("CCS_HOME", "")]), None),
            home.join(".ccs")
        );
        assert_eq!(
            ccs(&env(&[("CCS_DIR", &at("aac-data"))]), Some(&at("printed"))),
            PathBuf::from(at("printed"))
        );
    }

    #[test]
    fn the_dashboard_computer_is_local_even_with_an_ssh_alias() {
        assert_eq!(this_computer(None, "linux").as_deref(), Some("ubuntu"));
        let machine = aac_status::computers::registry()["ubuntu"]["machineId"]
            .as_str()
            .expect("the registry row names its machine")
            .to_owned();
        assert_eq!(
            placement(Some(&machine), "linux"),
            Placement::Local("ubuntu".to_owned())
        );
        assert_eq!(
            placement(Some("nas1"), "linux"),
            Placement::Local("nas1".to_owned())
        );
        assert_eq!(placement(Some("none"), "linux"), Placement::OffHost);
        assert_eq!(
            placement(None, "linux"),
            Placement::Local("ubuntu".to_owned()),
            "the legacy Linux computer is this one when the switch is unset"
        );
    }

    const TOKEN: &str = "sk-ant-oat01-TESTONLY-rollback-token-000000000000";

    fn fixture() -> (tempfile::TempDir, Places) {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let places = Places {
            ccs: home.join(".ccs"),
            home,
        };
        let renew = places.ccs.join("claude-renew");
        std::fs::create_dir_all(&renew).unwrap();
        #[cfg(unix)]
        for private in [&places.home, &places.ccs] {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(private, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        std::fs::write(
            renew.join("config.json"),
            r#"{"hosts":[{"name":"ubuntu","os":"linux","ssh":"ubuntu-vm"},{"name":"nas1","os":"linux","ssh":"test-nas1"},{"name":"mac","os":"mac","ssh":"test-mac"}],"ignoreProfiles":["retired"]}"#,
        )
        .unwrap();
        std::fs::write(
            renew.join("state.json"),
            r#"{"version":1,"profiles":{
                "ubuntu/default":{"email":"own@example.test"},
                "ubuntu/gmail":{"email":"gmail@example.test"},
                "ubuntu/tokentest":{"email":"own@example.test"},
                "ubuntu/retired":{"email":"own@example.test"},
                "nas1/party":{"email":"party@example.test"},
                "nas1/second":{"email":"party@example.test"}}}"#,
        )
        .unwrap();
        std::fs::write(
            places.ccs.join("claude-desktop-profiles.json"),
            r#"{"version":1,"profiles":[{"id":"work","email":"own@example.test"},{"id":"party","email":"party@example.test"}]}"#,
        )
        .unwrap();
        for (profile, email) in [
            ("default", "own@example.test"),
            ("gmail", "gmail@example.test"),
            ("tokentest", "own@example.test"),
            ("party", "party@example.test"),
        ] {
            let folder = claude_folder(&places, profile);
            std::fs::create_dir_all(&folder).unwrap();
            let state = if profile == "default" {
                places.home.join(".claude.json")
            } else {
                folder.join(".claude.json")
            };
            std::fs::write(
                state,
                format!(r#"{{"oauthAccount":{{"emailAddress":"{email}"}}}}"#),
            )
            .unwrap();
        }
        (dir, places)
    }

    fn deliver_secret(places: &Places, login_id: &str, account: &str, secret: &str) {
        let key = aac_files::credential::computer_key(&places.ccs).unwrap();
        crate::logins::run(
            "login-put",
            &json!({"loginId":login_id,"kind":"claude-token","provider":"claude",
                "account":account,"secret":secret,"expiresAt":"2027-11-27T00:00:00Z",
                "expect":"absent","home":places.home.to_str().unwrap(),
                "nowMs":1_795_000_000_000i64,"computer":key}),
        )
        .unwrap();
    }

    fn deliver(places: &Places, login_id: &str, account: &str) {
        deliver_secret(places, login_id, account, TOKEN);
    }

    fn request(claude: &[&str], host: Option<&str>) -> Request {
        let mut request = Request {
            renewal_host: host.map(str::to_owned),
            ..Request::default()
        };
        for item in claude {
            match item.split_once('=') {
                Some((p, a)) => {
                    request.claude.push(p.to_owned());
                    request.claude_accounts.insert(p.to_owned(), a.to_owned());
                }
                None => request.claude.push((*item).to_owned()),
            }
        }
        request
    }

    #[test]
    fn the_renewal_computer_must_be_in_the_renewal_settings() {
        let (_dir, places) = fixture();
        let (_, verdict) = check_claude(&places, &request(&[], Some("ubunto")));
        let why = verdict.unwrap_err();
        assert!(
            why.contains("ubunto is not a computer in the Claude renewal settings (they name ubuntu, nas1, mac)"),
            "{why}"
        );
        assert!(why.contains("pause Claude renewal everywhere"), "{why}");
        std::fs::remove_file(places.ccs.join("claude-renew/config.json")).unwrap();
        let (_, verdict) = check_claude(&places, &request(&[], Some("ubuntu")));
        assert!(
            verdict
                .unwrap_err()
                .contains("renewal settings are not on this computer")
        );
        std::fs::write(places.ccs.join("claude-renew/config.json"), "{").unwrap();
        let (_, verdict) = check_claude(&places, &request(&[], Some("ubuntu")));
        assert!(verdict.unwrap_err().contains("cannot be read"));
    }

    #[test]
    fn renewal_settings_place_the_aliased_dashboard_computer_here() {
        let (_dir, places) = fixture();
        let (hosts, ignore) =
            renewal_settings(&places, &Placement::Local("ubuntu".to_owned())).unwrap();
        assert_eq!(
            hosts,
            vec![
                ("ubuntu".to_owned(), true),
                ("nas1".to_owned(), false),
                ("mac".to_owned(), false)
            ]
        );
        assert_eq!(ignore, vec!["retired".to_owned()]);
        let (hosts, _) = renewal_settings(&places, &Placement::OffHost).unwrap();
        assert!(
            hosts.iter().all(|(_, here)| !here),
            "an off-host dashboard reaches every computer over SSH: {hosts:?}"
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_second_profile_on_the_renewal_computer_is_named_and_refused() {
        let (_dir, places) = fixture();
        let (lines, verdict) = check_claude(&places, &request(&[], Some("ubuntu")));
        let text = lines.join("\n");
        assert!(
            text.contains("Claude renewal on ubuntu keeps: default, gmail"),
            "{text}"
        );
        assert!(
            text.contains(
                "cut        ubuntu/tokentest (same account as ubuntu/default, not renewed): refused"
            ),
            "{text}"
        );
        assert!(
            !text.contains("retired"),
            "ignored profiles are left alone: {text}"
        );
        let why = verdict.unwrap_err();
        assert!(
            why.contains("tokentest: no delivered Claude token"),
            "{why}"
        );
        assert!(why.contains("or list tokentest with --claude"), "{why}");
        assert!(!why.contains("@"), "no email in the output: {why}");

        let (_, verdict) = check_claude(&places, &request(&["gmail"], Some("ubuntu")));
        assert!(
            verdict
                .unwrap_err()
                .contains("gmail is renewed on the renewal computer")
        );

        let (lines, verdict) = check_claude(&places, &request(&["tokentest"], Some("ubuntu")));
        assert!(lines.join("\n").contains(
            "tokentest (same account as ubuntu/default, not renewed): listed for quarantine"
        ));
        assert!(verdict.is_err());

        deliver(&places, "0a1b2c3d", "claude:work");
        let (lines, verdict) = check_claude(&places, &request(&[], Some("ubuntu")));
        assert_eq!(verdict, Ok(()));
        assert!(lines.join("\n").contains(
            "tokentest (same account as ubuntu/default, not renewed): on static token 0a1b2c3d"
        ));
        let (_, verdict) = check_claude(&places, &request(&["tokentest"], Some("ubuntu")));
        assert_eq!(verdict, Ok(()));

        let (lines, verdict) = check_claude(&places, &request(&[], Some("nas1")));
        assert!(
            lines
                .join("\n")
                .contains("nas1/second (same account as nas1/party")
        );
        assert!(
            verdict
                .unwrap_err()
                .contains("can be checked only on nas1, which is not this computer")
        );
        let (_, verdict) = check_claude(&places, &request(&["party"], Some("mac")));
        let why = verdict.unwrap_err();
        assert!(
            why.contains("not read any sign-in on mac")
                || why.contains("only on the renewal computer"),
            "{why}"
        );
    }

    #[test]
    fn claude_quarantine_needs_a_static_token_in_use_here() {
        let (_dir, places) = fixture();
        let (_, verdict) = check_claude(&places, &request(&["party"], None));
        let why = verdict.unwrap_err();
        assert!(
            why.contains("party: no delivered Claude token for claude:party reads cleanly on this computer (Claude tokens here: none)"),
            "{why}"
        );
        deliver(&places, "1a1b2c3d", "claude:gmail");
        let why = check_claude(&places, &request(&["party"], None))
            .1
            .unwrap_err();
        assert!(why.contains("(Claude tokens here: claude:gmail)"), "{why}");
        deliver(&places, "2a1b2c3d", "claude:party");
        let (lines, verdict) = check_claude(&places, &request(&["party"], None));
        assert_eq!(verdict, Ok(()));
        assert!(
            lines
                .join("\n")
                .contains("token      party: on static token 2a1b2c3d")
        );

        let why = check_claude(&places, &request(&["default"], None))
            .1
            .unwrap_err();
        assert!(why.contains("claude:default or claude:work"), "{why}");
        assert_eq!(
            check_claude(&places, &request(&["default=gmail"], None)).1,
            Ok(())
        );
        std::fs::write(
            claude_folder(&places, "party").join(".claude.json"),
            r#"{"oauthAccount":{"emailAddress":"gmail@example.test"}}"#,
        )
        .unwrap();
        let why = check_claude(&places, &request(&["party"], None))
            .1
            .unwrap_err();
        assert!(!why.contains("claude:party "), "{why}");
        std::fs::write(
            claude_folder(&places, "party").join(".claude.json"),
            r#"{"oauthAccount":{"emailAddress":"party@example.test"}}"#,
        )
        .unwrap();

        let key = aac_files::credential::computer_key(&places.ccs).unwrap();
        let fp = aac_files::credential::fingerprint(TOKEN);
        let registry = |pin: &str, seen: &str| {
            json!({"version":1,"checkedAt":null,"computers":[{"computer":"ubuntu","key":pin,"host":"vm","enrolledAt":"2026-11-27T00:00:00Z","seen":null}],
                "notes":[],"logins":[{"loginId":"2a1b2c3d","kind":"claude-token","provider":"claude","account":"claude:party",
                "fingerprint":fp,"expiresAt":null,"createdAt":"2026-11-27T00:00:00Z",
                "holders":[{"computer":"ubuntu","fingerprint":fp,"deliveredAt":"2026-11-27T00:00:00Z","seen":seen}]}]})
            .to_string()
        };
        let path = places.ccs.join("logins-registry.json");
        std::fs::write(&path, registry(&"f".repeat(32), "seen")).unwrap();
        let why = check_claude(&places, &request(&["party"], None))
            .1
            .unwrap_err();
        assert!(why.contains("does not list this computer"), "{why}");
        std::fs::write(&path, registry(&key, "unreadable")).unwrap();
        let why = check_claude(&places, &request(&["party"], None))
            .1
            .unwrap_err();
        assert!(
            why.contains("does not show login 2a1b2c3d delivered to ubuntu with one clean read"),
            "{why}"
        );
        std::fs::write(&path, registry(&key, "seen")).unwrap();
        assert_eq!(check_claude(&places, &request(&["party"], None)).1, Ok(()));
        std::fs::write(&path, "{").unwrap();
        let why = check_claude(&places, &request(&["party"], None))
            .1
            .unwrap_err();
        assert!(
            why.contains("registry on this computer cannot be read"),
            "{why}"
        );
    }

    fn row(selectors: &[&str], key: char, email: &str) -> Value {
        json!({"locator":"a".repeat(64),"selectors":selectors,
            "identity":{"kind":"codex-principal-v1","key":key.to_string().repeat(64)},
            "revision":"c".repeat(64),"email":email,"plan":"plus"})
    }

    #[test]
    fn pins_come_from_the_saved_copy_identity() {
        let inventory = json!({"version":1,"action":"inventory","candidates":[
            row(&["codex-profile:work"], 'a', "work@example.test"),
            row(&["discover","codex-profile:default"], 'b', "own@example.test"),
            row(&["t3"], 'c', "party@example.test"),
        ]});
        let names = ["default", "party", "work"].map(String::from);
        let pins = codex_pins(&inventory, &names).unwrap();
        assert_eq!(pins["work"].identity, "a".repeat(64));
        assert_eq!(pins["default"].identity, "b".repeat(64));
        assert!(
            !pins.contains_key("party"),
            "a T3 login is never a saved copy"
        );
        assert!(codex_pins(&json!({"fallback":"python"}), &names).is_none());
        let incomplete = json!({"version":1,"action":"inventory","candidates":[],"incompleteSelectors":["codex-profile:*"]});
        assert!(codex_pins(&incomplete, &names).is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn quarantined_logins_are_out_of_every_readers_reach_until_restored() {
        use base64::Engine;
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let places = Places {
            home: home.clone(),
            ccs: home.join(".ccs"),
        };
        let encode = |value: &Value| {
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(serde_json::to_vec(value).unwrap())
        };
        let claims = json!({"email":"work@example.test","https://api.openai.com/auth":{"chatgpt_account_id":"fixture-account","chatgpt_user_id":"fixture-user","chatgpt_plan_type":"plus"},"sub":"fixture-subject","iss":"fixture-issuer"});
        let id_token = format!(
            "{}.{}.c2ln",
            encode(&json!({"alg":"none"})),
            encode(&claims)
        );
        let auth = json!({"tokens":{"id_token":id_token,"access_token":"TESTONLY-codex-access","account_id":"fixture-account"}});
        let write = |path: &std::path::Path, bytes: &[u8]| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
        };
        let saved = places.codex_copy("work").unwrap();
        write(&saved, &serde_json::to_vec(&auth).unwrap());
        let t3 = home.join(".codex-t3/work/auth.json");
        write(&t3, &serde_json::to_vec(&auth).unwrap());
        for profile in ["party", "me"] {
            write(
                &places.claude_signin(profile).unwrap(),
                br#"{"claudeAiOauth":{"accessToken":"TESTONLY-claude","expiresAt":1900000000000}}"#,
            );
            write(
                &home.join(format!(".claude-t3/{profile}/.claude.json")),
                format!(r#"{{"oauthAccount":{{"accountUuid":"00000000-0000-4000-8000-00000000000{}","organizationUuid":"00000000-0000-4000-8000-0000000000aa","emailAddress":"{profile}@example.test"}}}}"#, if profile == "me" { 1 } else { 2 }).as_bytes(),
            );
        }
        let codex_before = inventory(&places);
        let claude_inventory = || {
            failover::run(
                &json!({"version":1,"action":"inventory","provider":"claude",
                "homeDir":home.to_string_lossy(),"ccsDir":places.ccs.to_string_lossy()}),
            )
            .unwrap()
        };
        let claude_before = claude_inventory();
        assert_eq!(
            codex_before["candidates"].as_array().map(Vec::len),
            Some(2),
            "{codex_before}"
        );
        assert_eq!(
            claude_before["candidates"].as_array().map(Vec::len),
            Some(2),
            "{claude_before}"
        );

        let prepared = prepare(
            &places,
            true,
            &["party".into(), "me".into()],
            None,
            &codex_before,
            "2026-11-27T18:00:00Z",
        )
        .unwrap();
        let switch = prepared.switch.clone().unwrap();
        let t3_identity = codex_before["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["selectors"] == json!(["t3"]))
            .unwrap()["identity"]["key"]
            .clone();
        assert_eq!(
            json!(switch.codex.as_ref().unwrap()["work"].identity),
            t3_identity,
            "the pin is the account's identity"
        );
        let done = rollback::quarantine(
            &places,
            &prepared.planned,
            prepared.switch.as_ref(),
            "2026-11-27T18:00:00Z",
            "restore",
        )
        .unwrap();
        assert_eq!(done.moved.len(), 3);

        let codex_after = inventory(&places);
        let rows = codex_after["candidates"].as_array().unwrap();
        assert_eq!(
            rows.len(),
            1,
            "only the T3 instance's own login is left: {codex_after}"
        );
        assert_eq!(rows[0]["selectors"], json!(["t3"]));
        assert_eq!(
            claude_inventory()["candidates"].as_array().map(Vec::len),
            Some(0)
        );
        assert!(t3.exists(), "the T3 instance's own login is never touched");
        let held = std::fs::read_dir(places.folder()).unwrap().count();
        assert!(held >= 4, "three moved files and the record");
        let manifest = std::fs::read_to_string(places.folder().join("manifest.json")).unwrap();
        let switch_text = std::fs::read_to_string(places.ccs.join("logins-step3.json")).unwrap();
        for text in [&manifest, &switch_text] {
            assert!(!text.contains("TESTONLY"), "no secret in step 3 files");
        }

        let mut registry = aac_files::codex_registry::Registry::empty();
        registry
            .create("work", "2026-11-27T18:00:00Z", vec![])
            .unwrap();
        write(
            &places.ccs.join("codex-profiles.yaml"),
            aac_files::codex_registry::emit(&registry)
                .unwrap()
                .as_bytes(),
        );
        let back = rollback::restore(&places, "2026-11-27T18:00:00Z").unwrap();
        assert_eq!(back.back.len(), 3);
        assert_eq!(inventory(&places), codex_before);
        assert_eq!(claude_inventory(), claude_before);
    }
    #[test]
    fn an_older_bad_token_does_not_block_a_newer_clean_one() {
        let (_dir, places) = fixture();
        let stale = "sk-ant-oat01-TESTONLY-rollback-token-stale-000000000";
        let fresh_secret = "sk-ant-oat01-TESTONLY-rollback-token-fresh-000000000";
        deliver_secret(&places, "00000001", "claude:work", stale);
        deliver_secret(&places, "00000002", "claude:work", fresh_secret);
        let key = aac_files::credential::computer_key(&places.ccs).unwrap();
        let fresh = aac_files::credential::fingerprint(fresh_secret);
        std::fs::write(
            places.ccs.join("logins-registry.json"),
            json!({"version":1,"checkedAt":null,"computers":[{"computer":"ubuntu","key":key,"host":"vm","enrolledAt":"2026-11-27T00:00:00Z","seen":null}],
                "notes":[],"logins":[{"loginId":"00000002","kind":"claude-token","provider":"claude","account":"claude:work",
                "fingerprint":fresh,"expiresAt":null,"createdAt":"2026-11-27T00:00:00Z",
                "holders":[{"computer":"ubuntu","fingerprint":fresh,"deliveredAt":"2026-11-27T00:00:00Z","seen":"seen"}]}]})
            .to_string(),
        )
        .unwrap();
        assert_eq!(
            static_token(&places, "default", None).as_deref(),
            Ok("00000002")
        );
    }

    #[test]
    fn windows_root_with_percent_is_refused_before_anything_moves() {
        let root = Path::new(r"C:\fixture\%USERNAME%\aac-data");
        let refused = printable_root(root, true).unwrap_err();
        assert!(refused.contains("contains %"), "{refused}");
        assert!(printable_root(Path::new(r"C:\fixture\aac-data"), true).is_ok());
        assert!(printable_root(Path::new("/fixture/%x/aac-data"), false).is_ok());
    }

    #[test]
    fn status_names_the_set_aside_files_too() {
        let (_dir, places) = fixture();
        let folder = places.ccs.join("disabled-rollback");
        std::fs::create_dir_all(&folder).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let record = json!({
            "version": 1,
            "at": "2026-12-14T19:00:00Z",
            "restore": "aac-agent --logins-restore",
            "moved": [],
            "setAside": [{
                "moved": {
                    "id": "0001",
                    "kind": "codex-saved",
                    "profile": "work",
                    "from": places.ccs.join("codex-instances/work/auth.json").to_string_lossy(),
                    "size": 10,
                    "digest": "f".repeat(16)
                },
                "at": "2026-12-14T19:30:00Z"
            }]
        });
        let path = folder.join("manifest.json");
        std::fs::write(&path, serde_json::to_vec_pretty(&record).unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }

        let mut out: Vec<u8> = Vec::new();
        assert_eq!(status(&mut out, Some(places.ccs.to_str().unwrap())), 0);
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("1 file(s)"), "{text}");
        assert!(
            text.contains("set aside") && text.contains("work (since 2026-12-14T19:30:00Z)"),
            "{text}"
        );
    }

    #[test]
    fn quarantine_accepts_data_root_like_restore_and_status() {
        let parsed = parse(&[
            OsString::from("--codex"),
            OsString::from("--data-root"),
            OsString::from("/tmp/aac root"),
            OsString::from("--dry-run"),
        ])
        .unwrap();
        assert!(parsed.codex);
        assert_eq!(parsed.data_root.as_deref(), Some("/tmp/aac root"));
        assert!(parsed.dry_run);
        for bad in [
            "--codex --data-root",
            "--codex --data-root ''",
            "--data-root /tmp/aac",
            "--codex --data-root /a --data-root /b",
        ] {
            let argv: Vec<OsString> = if bad.contains("''") {
                vec![
                    OsString::from("--codex"),
                    OsString::from("--data-root"),
                    OsString::from(""),
                ]
            } else {
                words(bad)
            };
            assert!(parse(&argv).is_err(), "{bad}");
        }
    }

    #[test]
    fn offhost_renewal_host_checks_registry_and_requires_ssh() {
        let (_dir, places) = fixture();
        let (lines, verdict) = check_claude_at_with(
            &places,
            &request(&[], Some("ubuntu")),
            &Placement::OffHost,
            |_| unreachable!("registry absent must fail before remote SSH"),
        );
        let text = lines.join("\n");
        assert!(
            text.contains("Claude renewal on ubuntu keeps: default, gmail"),
            "{text}"
        );
        assert!(
            text.contains(
                "cut        ubuntu/tokentest (same account as ubuntu/default, not renewed): refused"
            ),
            "{text}"
        );
        let why = verdict.unwrap_err();
        assert!(!why.contains("which is not this computer"), "{why}");
        assert!(!why.contains('@'), "no email in output: {why}");
        assert!(why.contains("static logins registry is absent"), "{why}");

        let fp = aac_files::credential::fingerprint(TOKEN);
        let vm_key = "a".repeat(32);
        std::fs::write(
            places.ccs.join("logins-registry.json"),
            json!({
                "version": 1,
                "checkedAt": "2026-11-29T14:00:00Z",
                "computers": [{"computer": "ubuntu", "key": vm_key, "host": "vm", "enrolledAt": "2026-11-29T00:00:00Z", "seen": null}],
                "notes": [],
                "logins": [{
                    "loginId": "0a1b2c3d",
                    "kind": "claude-token",
                    "provider": "claude",
                    "account": "claude:work",
                    "fingerprint": fp,
                    "expiresAt": null,
                    "createdAt": "2026-11-29T00:00:00Z",
                    "holders": [{"computer": "ubuntu", "fingerprint": fp, "deliveredAt": "2026-11-29T00:00:00Z", "seen": "seen"}]
                }]
            })
            .to_string(),
        )
        .unwrap();

        let (_, stale_verdict) = check_claude_at_with(
            &places,
            &request(&[], Some("ubuntu")),
            &Placement::OffHost,
            |_| {
                Ok(json!({
                    "os": "linux",
                    "computer": {"key": vm_key, "host": "vm"},
                    "logins": [],
                    "unreadable": []
                }))
            },
        );
        assert!(
            stale_verdict.is_err(),
            "H3: absent file on renewal host must refuse despite stale registry"
        );

        let (_, wrong_key) = check_claude_at_with(
            &places,
            &request(&[], Some("ubuntu")),
            &Placement::OffHost,
            |_| {
                Ok(json!({
                    "os": "linux",
                    "computer": {"key": "b".repeat(32), "host": "vm"},
                    "logins": [{
                        "loginId": "0a1b2c3d",
                        "kind": "claude-token",
                        "provider": "claude",
                        "account": "claude:work",
                        "fingerprint": fp,
                        "expiresAt": null,
                        "writtenAt": "2026-11-29T00:00:00Z"
                    }],
                    "unreadable": []
                }))
            },
        );
        assert!(wrong_key.unwrap_err().contains("another computer answered"));

        let (lines, verdict) = check_claude_at_with(
            &places,
            &request(&[], Some("ubuntu")),
            &Placement::OffHost,
            |route| {
                assert_eq!(route.id, "ubuntu");
                assert_eq!(route.alias, "ubuntu-vm");
                Ok(json!({
                    "os": "linux",
                    "computer": {"key": vm_key, "host": "vm"},
                    "logins": [{
                        "loginId": "0a1b2c3d",
                        "kind": "claude-token",
                        "provider": "claude",
                        "account": "claude:work",
                        "fingerprint": fp,
                        "expiresAt": null,
                        "writtenAt": "2026-11-29T00:00:00Z"
                    }],
                    "unreadable": []
                }))
            },
        );
        assert_eq!(verdict, Ok(()));
        assert!(
            lines.join("\n").contains("ubuntu/tokentest (same account as ubuntu/default, not renewed): on static token 0a1b2c3d")
        );

        std::fs::write(
            places.ccs.join("claude-renew/config.json"),
            r#"{"hosts":[{"name":"ubuntu","os":"linux"}]}"#,
        )
        .unwrap();
        let (_, verdict) = check_claude_at_with(
            &places,
            &request(&[], Some("ubuntu")),
            &Placement::OffHost,
            |_| unreachable!(),
        );
        assert!(
            verdict.unwrap_err().contains("has no ssh route"),
            "off-host renewal host must carry an ssh route"
        );
    }

    #[test]
    fn codex_t3_verification_refuses_missing_saved_only_or_unpinned_and_accepts_tool_owned() {
        let pin = |c: char| CodexPin {
            identity: c.to_string().repeat(64),
            email: "work@example.test".into(),
        };
        let pins = BTreeMap::from([("work".to_owned(), pin('a'))]);

        let saved_only = json!({
            "version": 1,
            "action": "inventory",
            "candidates": [
                row(&["codex-profile:work"], 'a', "work@example.test"),
                row(&["codex-profile:work", "t3"], 'a', "work@example.test"),
            ]
        });
        let (_, verdict) =
            verify_codex_t3_logins(&pins, &[], &saved_only, "ubuntu", Some("ubuntu-vm"));
        let why = verdict.unwrap_err();
        assert!(
            why.contains("work: no tool-owned T3 Codex login on ubuntu (ubuntu-vm)"),
            "{why}"
        );
        assert!(!why.contains('@'), "no email in refusal: {why}");

        let incomplete = json!({
            "version": 1,
            "action": "inventory",
            "candidates": [row(&["t3"], 'a', "work@example.test")],
            "incompleteSelectors": ["t3"]
        });
        let (_, verdict) =
            verify_codex_t3_logins(&pins, &[], &incomplete, "ubuntu", Some("ubuntu-vm"));
        assert!(
            verdict
                .unwrap_err()
                .contains("could not be listed completely")
        );

        let good = json!({
            "version": 1,
            "action": "inventory",
            "candidates": [row(&["t3"], 'a', "work@example.test")]
        });
        let (lines, verdict) =
            verify_codex_t3_logins(&pins, &[], &good, "ubuntu", Some("ubuntu-vm"));
        assert_eq!(verdict, Ok(()));
        assert!(
            lines
                .join("\n")
                .contains("codex t3   work: matched tool-owned login on ubuntu (ubuntu-vm)")
        );
        assert!(!lines.join("\n").contains('@'));

        let (_, verdict) = verify_codex_t3_logins(
            &pins,
            &["broken".to_owned()],
            &good,
            "ubuntu",
            Some("ubuntu-vm"),
        );
        assert!(
            verdict
                .unwrap_err()
                .contains("broken: its saved Codex copy could not be read")
        );
    }

    #[test]
    fn ssh_settings_parse_yaml_and_json_and_refuse_computers_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let ccs = dir.path();
        let yaml = br#"
version: 10
agentTransport: on
agentTransportSsh:
  identityFile: /home/node/.ssh/id_ed25519 # key
  knownHostsFile: '/home/node/.ssh/known_hosts'
"#;
        std::fs::write(ccs.join("config.yaml"), yaml).unwrap();
        let parsed = aac_status::computers::resolve_ssh_route(ccs, "ubuntu").unwrap();
        assert_eq!(
            parsed,
            aac_status::computers::EffectiveSshRoute {
                id: "ubuntu".into(),
                os: "linux".into(),
                alias: "ubuntu-vm".into(),
                identity_file: Some("/home/node/.ssh/id_ed25519".into()),
                known_hosts_file: Some("/home/node/.ssh/known_hosts".into()),
            }
        );

        let json_cfg = json!({
            "agentTransportSsh": {
                "identityFile": "/a/key",
                "knownHostsFile": "/a/known_hosts"
            }
        })
        .to_string();
        std::fs::write(ccs.join("config.yaml"), json_cfg).unwrap();
        let parsed_json = aac_status::computers::resolve_ssh_route(ccs, "ubuntu").unwrap();
        assert_eq!(parsed_json.alias, "ubuntu-vm");
        assert_eq!(parsed_json.identity_file.as_deref(), Some("/a/key"));
        assert_eq!(
            parsed_json.known_hosts_file.as_deref(),
            Some("/a/known_hosts")
        );

        std::fs::write(
            ccs.join("config.yaml"),
            "computers:\n- id: ubuntu\n  label: Replacement VM\n  os: linux\n  transport:\n    kind: ssh\n    host: replacement-vm\n    key: /b/key\n",
        )
        .unwrap();
        assert_eq!(
            aac_status::computers::resolve_ssh_route(ccs, "ubuntu").err(),
            Some(aac_status::computers::RouteRefusal::ComputerTableOverride)
        );
    }

    #[test]
    fn codex_t3_verification_checks_both_pin_fields_on_selected_lowest_locator_login() {
        let pin = CodexPin {
            identity: "a".repeat(64),
            email: "saved-old@example.test".into(),
        };
        let pins = BTreeMap::from([("work".to_owned(), pin)]);

        let mismatched_email = json!({
            "version": 1,
            "action": "inventory",
            "candidates": [row(&["t3"], 'a', "vm-new@example.test")]
        });
        let (_, verdict) =
            verify_codex_t3_logins(&pins, &[], &mismatched_email, "ubuntu", Some("ubuntu-vm"));
        let why = verdict.expect_err("M1: email mismatch on pinned principal must refuse");
        assert!(
            !why.contains('@'),
            "M1: refusal must not print email: {why}"
        );

        let mut low = row(&["t3"], 'a', "vm-new@example.test");
        low["locator"] = json!("1".repeat(64));
        let mut high = row(&["t3"], 'a', "saved-old@example.test");
        high["locator"] = json!("9".repeat(64));
        let lowest_mismatches = json!({
            "version": 1,
            "action": "inventory",
            "candidates": [high, low]
        });
        assert!(
            verify_codex_t3_logins(&pins, &[], &lowest_mismatches, "ubuntu", Some("ubuntu-vm"))
                .1
                .is_err(),
            "M1: dry run must check the same lowest-locator login the reset host selects"
        );

        let mut low_ok = row(&["t3"], 'a', "SAVED-OLD@example.test");
        low_ok["locator"] = json!("1".repeat(64));
        let mut high_other = row(&["t3"], 'a', "other@example.test");
        high_other["locator"] = json!("9".repeat(64));
        let lowest_matches = json!({
            "version": 1,
            "action": "inventory",
            "candidates": [high_other, low_ok]
        });
        assert_eq!(
            verify_codex_t3_logins(&pins, &[], &lowest_matches, "ubuntu", Some("ubuntu-vm")).1,
            Ok(())
        );
    }

    #[test]
    fn package_root_resolves_agent_and_native_layouts() {
        assert_eq!(
            package_root_for_agent_exe(Path::new(
                "/app/dist/agent/x86_64-unknown-linux-gnu/aac-agent"
            )),
            Some(PathBuf::from("/app"))
        );
        assert_eq!(
            package_root_for_agent_exe(Path::new("/app/dist/native/aac-agent")),
            Some(PathBuf::from("/app"))
        );
        assert_eq!(
            package_root_for_agent_exe(Path::new(
                "/home/user/.cache/ai-account-center/bin/aac-agent"
            )),
            None
        );
    }

    #[test]
    fn parse_pin_codex_validates_flags_and_names() {
        assert_eq!(
            parse_pin_codex(&words("extra --dry-run")).unwrap(),
            PinCodexRequest {
                name: "extra".into(),
                email: None,
                data_root: None,
                dry_run: true,
            }
        );
        assert_eq!(
            parse_pin_codex(&words(
                "extra --email user@example.test --data-root /tmp/ccs"
            ))
            .unwrap(),
            PinCodexRequest {
                name: "extra".into(),
                email: Some("user@example.test".into()),
                data_root: Some("/tmp/ccs".into()),
                dry_run: false,
            }
        );
        for bad in [
            "",
            "--dry-run",
            "../bad",
            "a b",
            "ok --email not-an-email",
            "ok --unknown",
            "ok --dry-run --dry-run",
        ] {
            assert!(parse_pin_codex(&words(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn pin_codex_auto_picks_single_unpinned_and_handles_ambiguity_and_dry_run() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let places = Places {
            home: root.join("home"),
            ccs: root.join("ccs"),
        };
        std::fs::create_dir_all(&places.ccs).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&places.ccs, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let existing_id = "a".repeat(64);
        let new_id_1 = "b".repeat(64);
        let new_id_2 = "c".repeat(64);
        let mut pins = BTreeMap::new();
        pins.insert(
            "existing".into(),
            CodexPin {
                identity: existing_id.clone(),
                email: "existing@example.test".into(),
            },
        );
        let sw = Switch {
            version: 1,
            since: "2026-11-29T22:41:20Z".into(),
            codex: Some(pins),
            claude_renewal_host: Some("ubuntu".into()),
        };
        let sw_path = places.ccs.join("logins-step3.json");
        std::fs::write(&sw_path, serde_json::to_vec_pretty(&sw).unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&sw_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let mut reg = aac_files::codex_registry::Registry::empty();
        reg.create(
            "existing",
            "2026-11-01T00:00:00Z",
            vec![(
                "email".into(),
                aac_files::codex_registry::Field::Str("existing@example.test".into()),
            )],
        )
        .unwrap();
        let reg_path = places.ccs.join("codex-profiles.yaml");
        std::fs::write(&reg_path, aac_files::codex_registry::emit(&reg).unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&reg_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }

        let inv_single = json!({
            "version": 1,
            "action": "inventory",
            "candidates": [
                {
                    "locator": "1".repeat(64),
                    "selectors": ["t3"],
                    "identity": { "kind": "codex-principal-v1", "key": existing_id },
                    "revision": "2".repeat(64),
                    "email": "existing@example.test",
                    "plan": "pro"
                },
                {
                    "locator": "3".repeat(64),
                    "selectors": ["t3"],
                    "identity": { "kind": "codex-principal-v1", "key": new_id_1 },
                    "revision": "4".repeat(64),
                    "email": "new1@example.test",
                    "plan": "pro"
                }
            ]
        });

        let mut out = Vec::new();
        let rc = pin_codex_with_inventory(
            &places,
            &PinCodexRequest {
                name: "new1".into(),
                email: None,
                data_root: None,
                dry_run: true,
            },
            &inv_single,
            "ubuntu",
            "2026-12-14T19:00:00Z",
            &mut out,
        );
        assert_eq!(rc, 0, "{}", String::from_utf8_lossy(&out));
        assert!(String::from_utf8_lossy(&out).contains("would pin  codex:new1"));
        assert!(
            !aac_files::codex_registry::read(&reg_path)
                .unwrap()
                .has("new1")
        );

        out.clear();
        let rc = pin_codex_with_inventory(
            &places,
            &PinCodexRequest {
                name: "new1".into(),
                email: None,
                data_root: None,
                dry_run: false,
            },
            &inv_single,
            "ubuntu",
            "2026-12-14T19:00:00Z",
            &mut out,
        );
        assert_eq!(rc, 0, "{}", String::from_utf8_lossy(&out));
        let sw_after = rollback::read_switch(&places.ccs).unwrap().unwrap();
        assert_eq!(sw_after.codex.as_ref().unwrap()["new1"].identity, new_id_1);
        let reg_after = aac_files::codex_registry::read(&reg_path).unwrap();
        assert!(reg_after.has("new1"));

        let inv_multi = json!({
            "version": 1,
            "action": "inventory",
            "candidates": [
                {
                    "locator": "5".repeat(64),
                    "selectors": ["t3"],
                    "identity": { "kind": "codex-principal-v1", "key": new_id_2 },
                    "revision": "6".repeat(64),
                    "email": "new2@example.test",
                    "plan": "plus"
                },
                {
                    "locator": "7".repeat(64),
                    "selectors": ["t3"],
                    "identity": { "kind": "codex-principal-v1", "key": "d".repeat(64) },
                    "revision": "8".repeat(64),
                    "email": "new3@example.test",
                    "plan": "pro"
                }
            ]
        });
        out.clear();
        let rc = pin_codex_with_inventory(
            &places,
            &PinCodexRequest {
                name: "new2".into(),
                email: None,
                data_root: None,
                dry_run: false,
            },
            &inv_multi,
            "ubuntu",
            "2026-12-14T19:05:00Z",
            &mut out,
        );
        assert_eq!(rc, 1);
        assert!(String::from_utf8_lossy(&out).contains("pass --email"));

        out.clear();
        let rc = pin_codex_with_inventory(
            &places,
            &PinCodexRequest {
                name: "new2".into(),
                email: Some("NEW2@example.test".into()),
                data_root: None,
                dry_run: false,
            },
            &inv_multi,
            "ubuntu",
            "2026-12-14T19:05:00Z",
            &mut out,
        );
        assert_eq!(rc, 0, "{}", String::from_utf8_lossy(&out));
        assert_eq!(
            rollback::read_switch(&places.ccs)
                .unwrap()
                .unwrap()
                .codex
                .unwrap()["new2"]
                .email,
            "new2@example.test"
        );
    }

    fn setup_step3_pin_fixture(root: &Path, extra_profiles: &[(&str, &str)]) -> (Places, PathBuf) {
        let places = Places {
            ccs: root.join(".ccs"),
            home: root.to_path_buf(),
        };
        std::fs::create_dir_all(&places.ccs).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&places.ccs, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let mut pins = BTreeMap::new();
        pins.insert(
            "existing".into(),
            CodexPin {
                identity: "a".repeat(64),
                email: "existing@example.test".into(),
            },
        );
        let sw = rollback::Switch {
            version: 1,
            since: "2026-11-29T22:41:20Z".into(),
            codex: Some(pins),
            claude_renewal_host: Some("ubuntu".into()),
        };
        let sw_path = places.ccs.join("logins-step3.json");
        std::fs::write(&sw_path, serde_json::to_vec_pretty(&sw).unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&sw_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let mut reg = aac_files::codex_registry::Registry::empty();
        reg.create(
            "existing",
            "2026-11-01T00:00:00Z",
            vec![(
                "email".into(),
                aac_files::codex_registry::Field::Str("existing@example.test".into()),
            )],
        )
        .unwrap();
        for (name, email) in extra_profiles {
            reg.create(
                name,
                "2026-11-02T00:00:00Z",
                vec![(
                    "email".into(),
                    aac_files::codex_registry::Field::Str((*email).into()),
                )],
            )
            .unwrap();
        }
        let reg_path = places.ccs.join("codex-profiles.yaml");
        std::fs::write(&reg_path, aac_files::codex_registry::emit(&reg).unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&reg_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        (places, reg_path)
    }

    fn single_t3_inventory(identity: &str, email: &str) -> Value {
        json!({
            "version": 1,
            "action": "inventory",
            "incompleteSelectors": [],
            "candidates": [
                {
                    "locator": "3".repeat(64),
                    "selectors": ["t3"],
                    "identity": { "kind": "codex-principal-v1", "key": identity },
                    "revision": "4".repeat(64),
                    "email": email,
                    "plan": "pro"
                }
            ]
        })
    }

    #[test]
    fn pin_codex_cli_rolls_back_registry_when_switch_write_fails() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (places, reg_path) = setup_step3_pin_fixture(&root, &[]);
        let inv = single_t3_inventory(&"b".repeat(64), "fresh@example.test");
        let mut out = Vec::new();
        let rc = pin_codex_with_inventory_ops(
            &places,
            &PinCodexRequest {
                name: "fresh".into(),
                email: None,
                data_root: None,
                dry_run: false,
            },
            &inv,
            "ubuntu",
            "2026-12-14T19:00:00Z",
            &mut out,
            |metadata, ccs, bytes| metadata.writer().codex_metadata(ccs, bytes),
            |_, _, _, _| {
                Err(rollback::PinError::Failure(aac_core::Failure::new(
                    aac_core::Cause::Busy,
                    "locked",
                )))
            },
            rollback::unpin_codex_with,
        );
        assert_eq!(rc, 1);
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("busy right now"), "{text}");
        assert!(text.contains("Nothing changed."), "{text}");
        assert!(
            !aac_files::codex_registry::read(&reg_path)
                .unwrap()
                .has("fresh")
        );
        assert!(
            !rollback::read_switch(&places.ccs)
                .unwrap()
                .unwrap()
                .codex
                .unwrap()
                .contains_key("fresh")
        );
    }

    #[test]
    fn pin_codex_cli_reports_failed_rollback_honestly_without_orphan_pin() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (places, reg_path) = setup_step3_pin_fixture(&root, &[]);
        let inv = single_t3_inventory(&"b".repeat(64), "fresh@example.test");
        let mut writes = 0usize;
        let mut out = Vec::new();
        let rc = pin_codex_with_inventory_ops(
            &places,
            &PinCodexRequest {
                name: "fresh".into(),
                email: None,
                data_root: None,
                dry_run: false,
            },
            &inv,
            "ubuntu",
            "2026-12-14T19:00:00Z",
            &mut out,
            |metadata, ccs, bytes| {
                writes += 1;
                if writes == 1 {
                    metadata.writer().codex_metadata(ccs, bytes)
                } else {
                    Err(std::io::Error::other("enospc"))
                }
            },
            |_, _, _, _| {
                Err(rollback::PinError::Failure(aac_core::Failure::new(
                    aac_core::Cause::NotWritable,
                    "enospc",
                )))
            },
            rollback::unpin_codex_with,
        );
        assert_eq!(rc, 1);
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("could not be restored"), "{text}");
        assert!(text.contains("may still list fresh (unpinned)"), "{text}");
        assert!(!text.contains("was rolled back"), "{text}");
        assert!(!text.contains("Nothing changed."), "{text}");
        assert!(
            aac_files::codex_registry::read(&reg_path)
                .unwrap()
                .has("fresh")
        );
        assert!(
            !rollback::read_switch(&places.ccs)
                .unwrap()
                .unwrap()
                .codex
                .unwrap()
                .contains_key("fresh")
        );
    }

    #[test]
    fn pin_codex_cli_refuses_quarantined_name_and_existing_instance_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (places, _) = setup_step3_pin_fixture(&root, &[]);
        let inv = single_t3_inventory(&"b".repeat(64), "fresh@example.test");

        let folder = places.ccs.join("codex-instances/foldername");
        std::fs::create_dir_all(&folder).unwrap();
        let mut out = Vec::new();
        let rc = pin_codex_with_inventory(
            &places,
            &PinCodexRequest {
                name: "foldername".into(),
                email: None,
                data_root: None,
                dry_run: false,
            },
            &inv,
            "ubuntu",
            "2026-12-14T19:00:00Z",
            &mut out,
        );
        assert_eq!(rc, 1);
        assert!(String::from_utf8_lossy(&out).contains("codex-instances"));

        let manifest = rollback::Manifest {
            version: 1,
            at: "2026-11-29T22:41:20Z".into(),
            restore: "aac-agent --logins-restore".into(),
            moved: vec![rollback::Moved {
                id: "0001".into(),
                kind: rollback::Kind::CodexSaved,
                profile: "quarantined".into(),
                from: places
                    .ccs
                    .join("codex-instances/quarantined/auth.json")
                    .to_string_lossy()
                    .into_owned(),
                size: 10,
                digest: "f".repeat(16),
            }],
            set_aside: Vec::new(),
        };
        let mpath = places.ccs.join("disabled-rollback/manifest.json");
        std::fs::create_dir_all(mpath.parent().unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                mpath.parent().unwrap(),
                std::fs::Permissions::from_mode(0o700),
            )
            .unwrap();
        }
        std::fs::write(&mpath, serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&mpath, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        out.clear();
        let rc = pin_codex_with_inventory(
            &places,
            &PinCodexRequest {
                name: "quarantined".into(),
                email: None,
                data_root: None,
                dry_run: false,
            },
            &inv,
            "ubuntu",
            "2026-12-14T19:00:00Z",
            &mut out,
        );
        assert_eq!(rc, 1);
        assert!(String::from_utf8_lossy(&out).contains("quarantined"));
    }

    #[test]
    fn pin_codex_cli_refuses_incomplete_inventory_cap_and_duplicate_registry_email() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (places, _) = setup_step3_pin_fixture(&root, &[("saved2", "dup@example.test")]);

        let incomplete = json!({
            "version": 1,
            "action": "inventory",
            "incompleteSelectors": ["t3"],
            "candidates": []
        });
        let mut out = Vec::new();
        let rc = pin_codex_with_inventory(
            &places,
            &PinCodexRequest {
                name: "fresh".into(),
                email: None,
                data_root: None,
                dry_run: false,
            },
            &incomplete,
            "ubuntu",
            "2026-12-14T19:00:00Z",
            &mut out,
        );
        assert_eq!(rc, 1);
        assert!(String::from_utf8_lossy(&out).contains("could not be listed completely"));

        let dup_email_inv = single_t3_inventory(&"b".repeat(64), "DUP@example.test");
        out.clear();
        let rc = pin_codex_with_inventory(
            &places,
            &PinCodexRequest {
                name: "fresh".into(),
                email: None,
                data_root: None,
                dry_run: false,
            },
            &dup_email_inv,
            "ubuntu",
            "2026-12-14T19:00:00Z",
            &mut out,
        );
        assert_eq!(rc, 1);
        assert!(String::from_utf8_lossy(&out).contains("no unpinned T3 Codex login"));

        let dir_cap = tempfile::tempdir().unwrap();
        let root_cap = dir_cap.path().canonicalize().unwrap();
        let extra: Vec<(String, String)> = (1..16)
            .map(|i| (format!("p{i}"), format!("p{i}@example.test")))
            .collect();
        let extra_refs: Vec<(&str, &str)> = extra
            .iter()
            .map(|(n, e)| (n.as_str(), e.as_str()))
            .collect();
        let (places_cap, _) = setup_step3_pin_fixture(&root_cap, &extra_refs);
        let fresh_inv = single_t3_inventory(&"c".repeat(64), "seventeenth@example.test");
        out.clear();
        let rc = pin_codex_with_inventory(
            &places_cap,
            &PinCodexRequest {
                name: "p16".into(),
                email: None,
                data_root: None,
                dry_run: false,
            },
            &fresh_inv,
            "ubuntu",
            "2026-12-14T19:00:00Z",
            &mut out,
        );
        assert_eq!(rc, 1);
        assert!(String::from_utf8_lossy(&out).contains("maximum of 16 profiles"));
    }

    #[test]
    fn pin_codex_cli_repairs_orphan_pin_and_refuses_mismatched_name() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (places, reg_path) = setup_step3_pin_fixture(&root, &[]);
        let orphan_id = "b".repeat(64);
        rollback::pin_codex_as_agent(
            &places.ccs,
            "extra",
            CodexPin {
                identity: orphan_id.clone(),
                email: "extra@example.test".into(),
            },
        )
        .unwrap();
        assert!(
            !aac_files::codex_registry::read(&reg_path)
                .unwrap()
                .has("extra")
        );

        let inv = single_t3_inventory(&orphan_id, "extra@example.test");
        let mut out = Vec::new();
        let rc = pin_codex_with_inventory(
            &places,
            &PinCodexRequest {
                name: "othername".into(),
                email: None,
                data_root: None,
                dry_run: false,
            },
            &inv,
            "ubuntu",
            "2026-12-14T19:00:00Z",
            &mut out,
        );
        assert_eq!(rc, 1);
        let refusal = String::from_utf8_lossy(&out);
        assert!(
            refusal.contains("already pinned as profile extra"),
            "{refusal}"
        );

        out.clear();
        let rc = pin_codex_with_inventory(
            &places,
            &PinCodexRequest {
                name: "extra".into(),
                email: None,
                data_root: None,
                dry_run: true,
            },
            &inv,
            "ubuntu",
            "2026-12-14T19:00:00Z",
            &mut out,
        );
        assert_eq!(rc, 0);
        assert!(String::from_utf8_lossy(&out).contains("would repair codex:extra"));
        assert!(
            !aac_files::codex_registry::read(&reg_path)
                .unwrap()
                .has("extra")
        );

        out.clear();
        let rc = pin_codex_with_inventory(
            &places,
            &PinCodexRequest {
                name: "extra".into(),
                email: None,
                data_root: None,
                dry_run: false,
            },
            &inv,
            "ubuntu",
            "2026-12-14T19:00:00Z",
            &mut out,
        );
        assert_eq!(rc, 0);
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("Repaired codex:extra"), "{text}");
        assert!(
            aac_files::codex_registry::read(&reg_path)
                .unwrap()
                .has("extra")
        );
        assert_eq!(
            rollback::read_switch(&places.ccs)
                .unwrap()
                .unwrap()
                .codex
                .unwrap()["extra"]
                .identity,
            orphan_id
        );
    }

    #[test]
    fn pin_codex_cli_handles_post_rename_sync_error_and_unpin_failure() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (places, reg_path) = setup_step3_pin_fixture(&root, &[]);
        let inv = single_t3_inventory(&"b".repeat(64), "fresh@example.test");

        let mut out = Vec::new();
        let rc = pin_codex_with_inventory_ops(
            &places,
            &PinCodexRequest {
                name: "fresh".into(),
                email: None,
                data_root: None,
                dry_run: false,
            },
            &inv,
            "ubuntu",
            "2026-12-14T19:00:00Z",
            &mut out,
            |metadata, ccs, bytes| metadata.writer().codex_metadata(ccs, bytes),
            |ccs, store, name, pin| {
                rollback::pin_codex_with(ccs, store, name, pin).unwrap();
                Err(rollback::PinError::Failure(aac_core::Failure::new(
                    aac_core::Cause::NotWritable,
                    "folder sync failed",
                )))
            },
            rollback::unpin_codex_with,
        );
        assert_eq!(rc, 1);
        assert!(String::from_utf8_lossy(&out).contains("Nothing changed."));
        assert!(
            !aac_files::codex_registry::read(&reg_path)
                .unwrap()
                .has("fresh")
        );
        assert!(
            !rollback::read_switch(&places.ccs)
                .unwrap()
                .unwrap()
                .codex
                .unwrap()
                .contains_key("fresh")
        );

        out.clear();
        let rc = pin_codex_with_inventory_ops(
            &places,
            &PinCodexRequest {
                name: "fresh".into(),
                email: None,
                data_root: None,
                dry_run: false,
            },
            &inv,
            "ubuntu",
            "2026-12-14T19:00:00Z",
            &mut out,
            |metadata, ccs, bytes| metadata.writer().codex_metadata(ccs, bytes),
            |ccs, store, name, pin| {
                rollback::pin_codex_with(ccs, store, name, pin).unwrap();
                Err(rollback::PinError::Failure(aac_core::Failure::new(
                    aac_core::Cause::NotWritable,
                    "folder sync failed",
                )))
            },
            |_, _, _| {
                Err(aac_core::Failure::new(
                    aac_core::Cause::NotWritable,
                    "enospc",
                ))
            },
        );
        assert_eq!(rc, 1);
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("still contains fresh"), "{text}");
        assert!(text.contains("kept in sync"), "{text}");
        assert!(!text.contains("Nothing changed."), "{text}");
        assert!(
            aac_files::codex_registry::read(&reg_path)
                .unwrap()
                .has("fresh")
        );
        assert!(
            rollback::read_switch(&places.ccs)
                .unwrap()
                .unwrap()
                .codex
                .unwrap()
                .contains_key("fresh")
        );

        let dir2 = tempfile::tempdir().unwrap();
        let root2 = dir2.path().canonicalize().unwrap();
        let (places2, reg_path2) = setup_step3_pin_fixture(&root2, &[]);
        out.clear();
        let rc = pin_codex_with_inventory_ops(
            &places2,
            &PinCodexRequest {
                name: "fresh".into(),
                email: None,
                data_root: None,
                dry_run: false,
            },
            &inv,
            "ubuntu",
            "2026-12-14T19:00:00Z",
            &mut out,
            |metadata, ccs, bytes| metadata.writer().codex_metadata(ccs, bytes),
            |ccs, store, name, pin| {
                rollback::pin_codex_with(ccs, store, name, pin).unwrap();
                Err(rollback::PinError::Failure(aac_core::Failure::new(
                    aac_core::Cause::NotWritable,
                    "folder sync failed",
                )))
            },
            |ccs, store, name| {
                rollback::unpin_codex_with(ccs, store, name).unwrap();
                Err(aac_core::Failure::new(
                    aac_core::Cause::NotWritable,
                    "unpin folder sync failed",
                ))
            },
        );
        assert_eq!(rc, 1);
        let text2 = String::from_utf8_lossy(&out);
        assert!(text2.contains("Nothing changed."), "{text2}");
        assert!(!text2.contains("still contains"), "{text2}");
        assert!(
            !aac_files::codex_registry::read(&reg_path2)
                .unwrap()
                .has("fresh")
        );
        assert!(
            !rollback::read_switch(&places2.ccs)
                .unwrap()
                .unwrap()
                .codex
                .unwrap()
                .contains_key("fresh")
        );

        let mut writes = 0usize;
        out.clear();
        let rc = pin_codex_with_inventory_ops(
            &places2,
            &PinCodexRequest {
                name: "fresh".into(),
                email: None,
                data_root: None,
                dry_run: false,
            },
            &inv,
            "ubuntu",
            "2026-12-14T19:00:00Z",
            &mut out,
            |metadata, ccs, bytes| {
                writes += 1;
                if writes == 1 {
                    metadata.writer().codex_metadata(ccs, bytes)
                } else {
                    Err(std::io::Error::other("enospc"))
                }
            },
            |ccs, store, name, pin| {
                rollback::pin_codex_with(ccs, store, name, pin).unwrap();
                Err(rollback::PinError::Failure(aac_core::Failure::new(
                    aac_core::Cause::NotWritable,
                    "folder sync failed",
                )))
            },
            |ccs, store, name| {
                rollback::unpin_codex_with(ccs, store, name).unwrap();
                Err(aac_core::Failure::new(
                    aac_core::Cause::NotWritable,
                    "unpin folder sync failed",
                ))
            },
        );
        assert_eq!(rc, 1);
        let text3 = String::from_utf8_lossy(&out);
        assert!(text3.contains("was unpinned"), "{text3}");
        assert!(text3.contains("still lists fresh (unpinned)"), "{text3}");
        assert!(
            aac_files::codex_registry::read(&reg_path2)
                .unwrap()
                .has("fresh")
        );
        assert!(
            !rollback::read_switch(&places2.ccs)
                .unwrap()
                .unwrap()
                .codex
                .unwrap()
                .contains_key("fresh")
        );
    }

    #[test]
    fn pin_codex_cli_holds_manifest_lease_against_restore_before_registry_write() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (places, _) = setup_step3_pin_fixture(&root, &[]);
        let auth_path = places.ccs.join("codex-instances/fresh/auth.json");
        std::fs::create_dir_all(auth_path.parent().unwrap()).unwrap();
        std::fs::write(&auth_path, b"{\"tokens\":\"old-fresh-login\"}").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&auth_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        rollback::quarantine(
            &places,
            &[Planned {
                kind: Kind::CodexSaved,
                profile: "fresh".into(),
            }],
            None,
            "2026-12-14T19:00:00Z",
            "aac-agent --logins-restore",
        )
        .unwrap();
        let manifest_path = places.ccs.join("disabled-rollback/manifest.json");
        let manifest_bytes = std::fs::read(&manifest_path).unwrap();
        std::fs::remove_file(&manifest_path).unwrap();
        std::fs::remove_dir(auth_path.parent().unwrap()).unwrap();
        let inv = single_t3_inventory(&"b".repeat(64), "fresh@example.test");
        let mut restore_refused = false;
        let mut out = Vec::new();
        let rc = pin_codex_with_inventory_ops(
            &places,
            &PinCodexRequest {
                name: "fresh".into(),
                email: None,
                data_root: None,
                dry_run: false,
            },
            &inv,
            "ubuntu",
            "2026-12-14T19:00:00Z",
            &mut out,
            |metadata, ccs, bytes| {
                std::fs::write(&manifest_path, &manifest_bytes).unwrap();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(
                        &manifest_path,
                        std::fs::Permissions::from_mode(0o600),
                    )
                    .unwrap();
                }
                restore_refused = rollback::restore(&places, "2026-12-14T19:00:00Z").is_err();
                metadata.writer().codex_metadata(ccs, bytes)
            },
            rollback::pin_codex_with,
            rollback::unpin_codex_with,
        );
        assert_eq!(rc, 0, "{}", String::from_utf8_lossy(&out));
        assert!(restore_refused);
        assert!(!auth_path.exists());
        assert!(places.ccs.join("disabled-rollback/0001.moved").exists());
    }
}
