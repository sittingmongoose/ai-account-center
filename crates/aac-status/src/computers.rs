//! Package-owned computers; never accepts host aliases, paths or commands from callers.
use serde_json::Value;
use std::{fmt, path::Path, sync::LazyLock};

static COMPUTERS: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../web-dashboard/public/computers.json"))
        .expect("packaged computer registry")
});

/// The packaged registry in its shipped order (`DASHBOARD_HOSTS` is its key list).
pub fn registry() -> &'static Value {
    &COMPUTERS
}

/// The stable computer id of the legacy Linux T3 Codex host (`"ubuntu"` in the packaged table).
#[must_use]
pub fn t3_codex_computer_id() -> &'static str {
    COMPUTERS
        .as_object()
        .and_then(|rows| {
            rows.iter()
                .find(|(_, row)| row["os"] == "linux" && row["legacy"] == Value::Bool(true))
                .map(|(id, _)| id.as_str())
        })
        .unwrap_or("ubuntu")
}

/// Plain SSH route resolved for one stable computer id for off-host Central Logins step 3.
///
/// Accepted ONLY when:
/// - `<ccs>/config.yaml` has no `computers` override (no YAML sequence/mapping override),
/// - `<ccs>/computers.json` (or packaged fallback) is a plain object table whose entry for `id`
///   has a plain SSH alias (`[A-Za-z0-9.-]`, no `transport` / `Hostname` override, no IPv6), and
/// - `<ccs>/claude-renew/config.json`, when present, resolves that computer to the exact same
///   plain SSH alias.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectiveSshRoute {
    /// Stable computer id (e.g. `"ubuntu"`).
    pub id: String,
    /// Normalized host OS (`"linux"`, `"mac"`, `"windows"`).
    pub os: String,
    /// Plain OpenSSH alias passed after `--` (never a `Hostname=` override, never IPv6).
    pub alias: String,
    /// Global `agentTransportSsh.identityFile` from `config.yaml`, when present.
    pub identity_file: Option<String>,
    /// Global `agentTransportSsh.knownHostsFile` from `config.yaml`, when present.
    pub known_hosts_file: Option<String>,
}

/// Plain reason an off-host step-3 SSH route was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteRefusal {
    ConfigDamaged,
    ComputerTableOverride,
    ComputersDamaged,
    ComputerNotFound,
    NoSshRoute,
    HostnameOverride,
    Ipv6Unsupported,
    InvalidSshAlias,
    RenewalConfigDamaged,
    RenewalAliasMismatch,
}

impl RouteRefusal {
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::ConfigDamaged => "config-damaged",
            Self::ComputerTableOverride => "computer-table-override",
            Self::ComputersDamaged => "computers-damaged",
            Self::ComputerNotFound => "computer-not-found",
            Self::NoSshRoute => "no-ssh-route",
            Self::HostnameOverride => "hostname-override",
            Self::Ipv6Unsupported => "ipv6-unsupported",
            Self::InvalidSshAlias => "invalid-ssh-alias",
            Self::RenewalConfigDamaged => "renewal-config-damaged",
            Self::RenewalAliasMismatch => "renewal-alias-mismatch",
        }
    }

    #[must_use]
    pub fn message(self) -> &'static str {
        match self {
            Self::ConfigDamaged => "config.yaml could not be read or parsed.",
            Self::ComputerTableOverride => {
                "Off-host step 3 refuses computers overrides in config.yaml; use one plain SSH alias."
            }
            Self::ComputersDamaged => "The computer table could not be read or parsed.",
            Self::ComputerNotFound => "The T3 computer is not listed in the computer table.",
            Self::NoSshRoute => "This computer has no plain SSH alias configured for off-host access.",
            Self::HostnameOverride => {
                "Off-host step 3 refuses transport or Hostname overrides; use one plain SSH alias."
            }
            Self::Ipv6Unsupported => "Off-host step 3 does not support IPv6 SSH routes; use a plain SSH alias.",
            Self::InvalidSshAlias => "The configured SSH alias is not a plain SSH alias.",
            Self::RenewalConfigDamaged => "The Claude renewal configuration could not be read or parsed.",
            Self::RenewalAliasMismatch => {
                "The dashboard SSH alias and Claude renewal SSH alias for this computer do not match."
            }
        }
    }
}

impl fmt::Display for RouteRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

fn read_hardened(path: &Path, cap: u64) -> Result<Option<Vec<u8>>, ()> {
    use aac_files::read::{Read, ReadPolicy, read};
    let mut outcome = Read::Unproved;
    for _ in 0..3 {
        outcome = read(path, &ReadPolicy::capped(cap));
        if !matches!(outcome, Read::Unproved) {
            break;
        }
    }
    match outcome {
        Read::Bytes(bytes, _) => Ok(Some(bytes)),
        Read::Absent => Ok(None),
        _ => Err(()),
    }
}

#[derive(Default)]
struct GlobalSshSettings {
    identity_file: Option<String>,
    known_hosts_file: Option<String>,
}

/// The scalar the `serde_yaml` loader in `aac-config` reads back for one `key: <value>` line,
/// so a quoted path behaves the same there and here. A `#` starts a comment only outside a
/// quoted scalar and only after whitespace: `"/k/key #1"` keeps its `#`, while `/k/key # note`
/// drops the note. Empty, `null` and `~` mean "not set"; a value the loader could not read at
/// all (an unterminated quote, a stray word after one) is damage, not absence.
fn parse_yaml_string(raw: &str) -> Result<Option<String>, ()> {
    let trimmed = raw.trim();
    let decoded = match trimmed.as_bytes().first() {
        None => return Ok(None),
        Some(b'"') => double_quoted(&trimmed[1..])?,
        Some(b'\'') => single_quoted(&trimmed[1..])?,
        Some(_) => {
            let plain = plain_scalar(trimmed);
            if plain.is_empty() || plain == "null" || plain == "~" {
                return Ok(None);
            }
            plain.to_owned()
        }
    };
    Ok((!decoded.is_empty()).then_some(decoded))
}

/// The double-quoted scalar after its opening quote, with YAML's escapes decoded.
fn double_quoted(input: &str) -> Result<String, ()> {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.char_indices();
    while let Some((at, ch)) = chars.next() {
        match ch {
            '"' => {
                after_quoted(&input[at + 1..])?;
                return Ok(out);
            }
            '\\' => {
                let (_, escape) = chars.next().ok_or(())?;
                out.push(escaped(escape, &mut chars)?);
            }
            control if control.is_control() => return Err(()),
            other => out.push(other),
        }
    }
    Err(())
}

/// The single-quoted scalar after its opening quote, where `''` is one literal quote.
fn single_quoted(input: &str) -> Result<String, ()> {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.char_indices();
    while let Some((at, ch)) = chars.next() {
        if ch != '\'' {
            out.push(ch);
            continue;
        }
        if input[at + 1..].starts_with('\'') {
            chars.next();
            out.push('\'');
            continue;
        }
        after_quoted(&input[at + 1..])?;
        return Ok(out);
    }
    Err(())
}

/// A plain scalar runs to the first `#` that follows whitespace; it has no way to hold one.
fn plain_scalar(trimmed: &str) -> &str {
    for (at, byte) in trimmed.bytes().enumerate() {
        if byte == b'#' && (at == 0 || matches!(trimmed.as_bytes()[at - 1], b' ' | b'\t')) {
            return trimmed[..at].trim_end();
        }
    }
    trimmed.trim_end()
}

/// What may follow a closing quote: the end of the value, or whitespace and a comment.
fn after_quoted(rest: &str) -> Result<(), ()> {
    if rest.is_empty() {
        return Ok(());
    }
    let trimmed = rest.trim_start_matches([' ', '\t']);
    if trimmed.len() == rest.len() {
        // No separator at all (`"a"b`): the YAML loader reads no such scalar.
        return Err(());
    }
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return Ok(());
    }
    Err(())
}

/// One YAML double-quoted escape, reading any hex digits from the same iterator.
fn escaped(escape: char, rest: &mut impl Iterator<Item = (usize, char)>) -> Result<char, ()> {
    Ok(match escape {
        '0' => '\0',
        'a' => '\u{7}',
        'b' => '\u{8}',
        't' => '\t',
        'n' => '\n',
        'v' => '\u{b}',
        'f' => '\u{c}',
        'r' => '\r',
        'e' => '\u{1b}',
        ' ' => ' ',
        '"' => '"',
        '/' => '/',
        '\\' => '\\',
        'N' => '\u{85}',
        '_' => '\u{a0}',
        'L' => '\u{2028}',
        'P' => '\u{2029}',
        'x' => hex_char(rest, 2)?,
        'u' => hex_char(rest, 4)?,
        'U' => hex_char(rest, 8)?,
        _ => return Err(()),
    })
}

fn hex_char(rest: &mut impl Iterator<Item = (usize, char)>, digits: u32) -> Result<char, ()> {
    let mut value = 0u32;
    for _ in 0..digits {
        let (_, digit) = rest.next().ok_or(())?;
        value = value
            .checked_mul(16)
            .and_then(|value| value.checked_add(digit.to_digit(16)?))
            .ok_or(())?;
    }
    char::from_u32(value).ok_or(())
}

fn yaml_mapping_pair(trimmed: &str) -> Option<(&str, &str)> {
    if let Some(after_open) = trimmed.strip_prefix('"') {
        let close = after_open.find('"')?;
        let key = &after_open[..close];
        let rest = after_open[close + 1..].trim_start();
        let val = rest.strip_prefix(':')?;
        return Some((key, val));
    }
    if let Some(after_open) = trimmed.strip_prefix('\'') {
        let close = after_open.find('\'')?;
        let key = &after_open[..close];
        let rest = after_open[close + 1..].trim_start();
        let val = rest.strip_prefix(':')?;
        return Some((key, val));
    }
    let (key, val) = trimmed.split_once(':')?;
    Some((key.trim(), val))
}

fn extract_ssh_object(ssh: &Value) -> Result<GlobalSshSettings, RouteRefusal> {
    if ssh.is_null() {
        return Ok(GlobalSshSettings::default());
    }
    let Some(obj) = ssh.as_object() else {
        return Err(RouteRefusal::ConfigDamaged);
    };
    let read_opt = |field: &str| -> Result<Option<String>, RouteRefusal> {
        match obj.get(field) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok((!s.is_empty()).then(|| s.clone())),
            Some(_) => Err(RouteRefusal::ConfigDamaged),
        }
    };
    Ok(GlobalSshSettings {
        identity_file: read_opt("identityFile")?,
        known_hosts_file: read_opt("knownHostsFile")?,
    })
}

/// Inspect `<ccs>/config.yaml` without building a YAML computer-table resolver: refuse ANY
/// `computers` override (YAML sequence, YAML mapping, JSON, flow), refuse unparseable/ambiguous
/// root syntax, and extract only global `agentTransportSsh.{identityFile, knownHostsFile}`.
fn read_config_ssh_settings(bytes: &[u8]) -> Result<GlobalSshSettings, RouteRefusal> {
    let text = std::str::from_utf8(bytes).map_err(|_| RouteRefusal::ConfigDamaged)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.trim().is_empty() {
        return Ok(GlobalSshSettings::default());
    }
    if let Ok(value) = serde_json::from_str::<Value>(text) {
        let Some(obj) = value.as_object() else {
            return Err(RouteRefusal::ConfigDamaged);
        };
        if obj.contains_key("computers") {
            return Err(RouteRefusal::ComputerTableOverride);
        }
        return match obj.get("agentTransportSsh") {
            Some(ssh) => extract_ssh_object(ssh),
            None => Ok(GlobalSshSettings::default()),
        };
    }

    let mut out = GlobalSshSettings::default();
    let mut root_indent: Option<usize> = None;
    let mut saw_doc_start = false;
    let mut saw_doc_end = false;
    let mut in_ssh_section = false;

    for line in text.lines() {
        if line.starts_with('\t') {
            return Err(RouteRefusal::ConfigDamaged);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if saw_doc_end {
            return Err(RouteRefusal::ConfigDamaged);
        }
        if trimmed == "..." {
            saw_doc_end = true;
            in_ssh_section = false;
            continue;
        }
        if trimmed == "---" {
            if root_indent.is_some() || saw_doc_start {
                return Err(RouteRefusal::ConfigDamaged);
            }
            saw_doc_start = true;
            continue;
        }
        let indent = line.len() - line.trim_start_matches(' ').len();
        let root = match root_indent {
            Some(r) => r,
            None => {
                if trimmed.starts_with('{') || trimmed.starts_with('[') {
                    if text.contains("computers:") || text.contains("\"computers\"") || text.contains("'computers'") {
                        return Err(RouteRefusal::ComputerTableOverride);
                    }
                    return Err(RouteRefusal::ConfigDamaged);
                }
                root_indent = Some(indent);
                indent
            }
        };
        if indent <= root {
            in_ssh_section = false;
            if trimmed.starts_with('-')
                || trimmed.starts_with('?')
                || trimmed.starts_with("<<")
                || trimmed.starts_with('&')
                || trimmed.starts_with('*')
                || trimmed.starts_with('!')
            {
                return Err(RouteRefusal::ConfigDamaged);
            }
            let Some((key, val)) = yaml_mapping_pair(trimmed) else {
                return Err(RouteRefusal::ConfigDamaged);
            };
            if key == "computers" {
                return Err(RouteRefusal::ComputerTableOverride);
            }
            if key == "<<" {
                return Err(RouteRefusal::ConfigDamaged);
            }
            if key == "agentTransportSsh" {
                let clean = val
                    .trim()
                    .split_once(" #")
                    .map_or(val.trim(), |(before, _)| before.trim());
                if clean.is_empty() {
                    in_ssh_section = true;
                } else if clean == "null" || clean == "~" || clean == "{}" {
                    // Explicit empty/null global SSH block.
                } else if clean.starts_with('{') {
                    let parsed: Value = serde_json::from_str(clean).map_err(|_| RouteRefusal::ConfigDamaged)?;
                    out = extract_ssh_object(&parsed)?;
                } else {
                    return Err(RouteRefusal::ConfigDamaged);
                }
            }
        } else if in_ssh_section && let Some((key, val)) = yaml_mapping_pair(trimmed) {
            match key {
                "identityFile" => {
                    out.identity_file = parse_yaml_string(val).map_err(|()| RouteRefusal::ConfigDamaged)?;
                }
                "knownHostsFile" => {
                    out.known_hosts_file = parse_yaml_string(val).map_err(|()| RouteRefusal::ConfigDamaged)?;
                }
                _ => {}
            }
        }
    }
    Ok(out)
}

fn looks_like_ipv6(value: &str) -> bool {
    value.contains(':') || value.contains('[') || value.contains(']')
}

fn valid_plain_ssh_alias(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value.bytes().all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c))
}

fn normalize_os(raw: &str) -> Option<&'static str> {
    match raw {
        "linux" => Some("linux"),
        "mac" | "macos" => Some("mac"),
        "windows" => Some("windows"),
        _ => None,
    }
}

fn validate_plain_alias(raw: &str) -> Result<String, RouteRefusal> {
    let alias = raw.trim();
    if alias.is_empty() {
        return Err(RouteRefusal::NoSshRoute);
    }
    if looks_like_ipv6(alias) {
        return Err(RouteRefusal::Ipv6Unsupported);
    }
    if !valid_plain_ssh_alias(alias) {
        return Err(RouteRefusal::InvalidSshAlias);
    }
    Ok(alias.to_owned())
}

fn verify_renewal_alias(ccs: &Path, id: &str, expected_os: &str, expected_alias: &str) -> Result<(), RouteRefusal> {
    let bytes = match read_hardened(&ccs.join("claude-renew").join("config.json"), 1024 * 1024) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Ok(()),
        Err(()) => return Err(RouteRefusal::RenewalConfigDamaged),
    };
    let doc: Value = serde_json::from_slice(&bytes).map_err(|_| RouteRefusal::RenewalConfigDamaged)?;
    let Some(hosts) = doc.get("hosts").and_then(Value::as_array) else {
        return Err(RouteRefusal::RenewalConfigDamaged);
    };
    let mut matched = None;
    for host in hosts {
        let Some(obj) = host.as_object() else {
            return Err(RouteRefusal::RenewalConfigDamaged);
        };
        if obj.get("name").and_then(Value::as_str) == Some(id) {
            if matched.is_some() {
                return Err(RouteRefusal::RenewalConfigDamaged);
            }
            matched = Some(obj);
        }
    }
    let Some(entry) = matched else {
        return Ok(());
    };
    if let Some(os_raw) = entry.get("os").and_then(Value::as_str)
        && normalize_os(os_raw) != Some(expected_os)
    {
        return Err(RouteRefusal::RenewalAliasMismatch);
    }
    let renewal_alias = match entry.get("ssh") {
        None | Some(Value::Null) => return Err(RouteRefusal::RenewalAliasMismatch),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Err(RouteRefusal::RenewalAliasMismatch);
            }
            validate_plain_alias(trimmed)?
        }
        Some(_) => return Err(RouteRefusal::RenewalConfigDamaged),
    };
    if renewal_alias != expected_alias {
        return Err(RouteRefusal::RenewalAliasMismatch);
    }
    Ok(())
}

/// Resolve the single accepted plain SSH route for stable computer `id` off-host.
///
/// Refuses any `config.yaml` `computers` override (including YAML sequences/mappings), any
/// `transport` / `Hostname` override, any IPv6 route, any unparseable computer table, and any
/// mismatch with `<ccs>/claude-renew/config.json`.
pub fn resolve_ssh_route(ccs: &Path, id: &str) -> Result<EffectiveSshRoute, RouteRefusal> {
    let global_ssh = match read_hardened(&ccs.join("config.yaml"), 4 * 1024 * 1024) {
        Ok(Some(bytes)) => read_config_ssh_settings(&bytes)?,
        Ok(None) => GlobalSshSettings::default(),
        Err(()) => return Err(RouteRefusal::ConfigDamaged),
    };
    let table = match read_hardened(&ccs.join("computers.json"), 1024 * 1024) {
        Ok(Some(bytes)) => serde_json::from_slice::<Value>(&bytes).map_err(|_| RouteRefusal::ComputersDamaged)?,
        Ok(None) => COMPUTERS.clone(),
        Err(()) => return Err(RouteRefusal::ComputersDamaged),
    };
    let Some(map) = table.as_object() else {
        return Err(RouteRefusal::ComputersDamaged);
    };
    // Match `aac-config` validation on the computer map so damaged tables fail closed everywhere.
    for row in map.values() {
        let Some(obj) = row.as_object() else {
            return Err(RouteRefusal::ComputersDamaged);
        };
        let label_ok = obj
            .get("label")
            .and_then(Value::as_str)
            .is_some_and(|l| !l.is_empty() && l.len() <= 160 && !l.chars().any(char::is_control));
        let os_ok = obj.get("os").and_then(Value::as_str).and_then(normalize_os).is_some();
        if !label_ok || !os_ok {
            return Err(RouteRefusal::ComputersDamaged);
        }
    }
    let row = map
        .get(id)
        .and_then(Value::as_object)
        .ok_or(RouteRefusal::ComputerNotFound)?;
    let os = row
        .get("os")
        .and_then(Value::as_str)
        .and_then(normalize_os)
        .ok_or(RouteRefusal::ComputersDamaged)?
        .to_owned();
    if let Some(transport) = row.get("transport")
        && !transport.is_null()
    {
        let Some(t) = transport.as_object() else {
            return Err(RouteRefusal::ComputersDamaged);
        };
        if t.get("kind").and_then(Value::as_str) == Some("local") {
            return Err(RouteRefusal::NoSshRoute);
        }
        if t.get("host").and_then(Value::as_str).is_some_and(looks_like_ipv6) {
            return Err(RouteRefusal::Ipv6Unsupported);
        }
        return Err(RouteRefusal::HostnameOverride);
    }
    if row.get("hostname").is_some_and(|v| !v.is_null()) || row.get("host").is_some_and(|v| !v.is_null()) {
        return Err(RouteRefusal::HostnameOverride);
    }
    let alias = match row.get("sshAlias") {
        None | Some(Value::Null) => return Err(RouteRefusal::NoSshRoute),
        Some(Value::String(s)) => validate_plain_alias(s)?,
        Some(_) => return Err(RouteRefusal::ComputersDamaged),
    };
    verify_renewal_alias(ccs, id, &os, &alias)?;

    Ok(EffectiveSshRoute {
        id: id.to_owned(),
        os,
        alias,
        identity_file: global_ssh.identity_file,
        known_hosts_file: global_ssh.known_hosts_file,
    })
}

fn find_computer<'a>(registry: &'a Value, machine: &str) -> Option<&'a Value> {
    registry
        .as_object()?
        .values()
        .find(|row| row["machineId"].as_str() == Some(machine))
}

pub fn computer(machine: &str) -> Option<&'static Value> {
    find_computer(&COMPUTERS, machine)
}

pub fn known_machine(machine: &str, remote_only: bool) -> bool {
    computer(machine).is_some_and(|row| !remote_only || row["sshAlias"].is_string())
}

/// Every registered computer in its shipped order: `(machineId, os, sshAlias)`.
#[must_use]
pub fn machine_rows() -> Vec<(&'static str, &'static str, Option<&'static str>)> {
    COMPUTERS
        .as_object()
        .map(|rows| {
            rows.values()
                .filter_map(|row| {
                    Some((
                        row["machineId"].as_str()?,
                        row["os"].as_str()?,
                        row["sshAlias"].as_str(),
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `MACHINE_IDS`: the machine ids in the registry's order.
#[must_use]
pub fn machine_ids() -> Vec<&'static str> {
    machine_rows().into_iter().map(|row| row.0).collect()
}

/// `MACHINE_LABELS`: the machine's `machineLabel`.
#[must_use]
pub fn machine_labels() -> Vec<(&'static str, &'static str)> {
    COMPUTERS
        .as_object()
        .map(|rows| {
            rows.values()
                .filter_map(|row| Some((row["machineId"].as_str()?, row["machineLabel"].as_str()?)))
                .collect()
        })
        .unwrap_or_default()
}

/// Match an exact registry id, machine id, alias or hostname, ignoring case.
#[must_use]
pub fn exact_computer(name: &str) -> Option<&'static str> {
    let lower = name.to_lowercase();
    COMPUTERS.as_object()?.iter().find_map(|(id, row)| {
        let machine = row["machineId"].as_str()?;
        let exact = id.to_lowercase() == lower
            || machine.to_lowercase() == lower
            || row["sshAlias"]
                .as_str()
                .is_some_and(|alias| alias.to_lowercase() == lower)
            || row["names"].as_array().is_some_and(|names| {
                names
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|value| value.to_lowercase() == lower)
            });
        exact.then_some(machine)
    })
}

/// `namedComputer`: an exact id, alias or name, else the first non-legacy computer
/// whose name the host contains.
#[must_use]
pub fn named_computer(name: &str) -> Option<&'static str> {
    if let Some(machine) = exact_computer(name) {
        return Some(machine);
    }
    let lower = name.to_lowercase();
    let mut fallback: Vec<_> = COMPUTERS.as_object()?.iter().collect();
    fallback.sort_by_key(|(_, row)| row["legacy"] == Value::Bool(true));
    fallback
        .into_iter()
        .find(|(_, row)| {
            row["names"].as_array().is_some_and(|names| {
                names
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|value| lower.contains(&value.to_lowercase()))
            })
        })
        .and_then(|(_, row)| row["machineId"].as_str())
}

/// `localComputer`: this host and platform's computer id, else the platform's default host.
#[must_use]
pub fn local_computer(host: &str, platform: &str) -> &'static str {
    let kind = match platform {
        "windows" | "win32" => "windows",
        "mac" | "darwin" | "macos" => "mac",
        _ => "linux",
    };
    match named_computer(host) {
        Some(id) if computer(id).is_some_and(|row| row["os"] == kind) => id,
        _ if kind == "linux" => "vm",
        _ => kind,
    }
}

pub fn machine_label(machine: &str) -> &str {
    computer(machine)
        .and_then(|row| row["sentenceLabel"].as_str())
        .unwrap_or(machine)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_sixth_linux_row_needs_no_new_allowlist() {
        let mut registry = COMPUTERS.clone();
        registry["future"] = serde_json::json!({"machineId":"future", "os":"linux", "sshAlias":"future-linux", "sentenceLabel":"Future Linux"});
        let row = find_computer(&registry, "future").unwrap();
        assert_eq!(row["os"], "linux");
        assert!(row["sshAlias"].is_string());
    }

    #[test]
    fn registry_covers_alexis_and_rejects_unlisted_machines() {
        assert!(known_machine("alexis", true));
        // The VM has an SSH route too (`ubuntu-vm`), for a dashboard that runs elsewhere.
        assert!(known_machine("vm", true));
        assert!(known_machine("vm", false));
        assert!(!known_machine("unregistered", false));
        assert_eq!(machine_label("alexis"), "Alexis PC");
        assert!(crate::validate::is_writer_name("alexis.fixture"));
        assert!(
            crate::pins::parse_remote_pins("alexis", "[]")
                .unwrap()
                .pinned
                .is_empty()
        );
    }

    #[test]
    fn resolve_ssh_route_follows_private_computers_json_and_config_yaml_and_refuses_no_ssh() {
        let dir = tempfile::tempdir().unwrap();
        let ccs = dir.path();

        // 1. Default packaged fallback.
        let packaged = resolve_ssh_route(ccs, t3_codex_computer_id()).unwrap();
        assert_eq!(packaged.id, "ubuntu");
        assert_eq!(packaged.os, "linux");
        assert_eq!(packaged.alias, "ubuntu-vm");

        // 2. Private <ccs>/computers.json plain alias replaces packaged endpoint.
        std::fs::write(
            ccs.join("computers.json"),
            serde_json::json!({
                "ubuntu": {
                    "label": "Replacement VM",
                    "os": "linux",
                    "sshAlias": "replacement-vm",
                    "machineId": "vm"
                }
            })
            .to_string(),
        )
        .unwrap();
        let from_private = resolve_ssh_route(ccs, "ubuntu").unwrap();
        assert_eq!(from_private.alias, "replacement-vm");

        // 3. Global agentTransportSsh settings in config.yaml (without computers override) work.
        std::fs::write(
            ccs.join("config.yaml"),
            "agentTransportSsh:\n  identityFile: /keys/id\n  knownHostsFile: /keys/known_hosts\n",
        )
        .unwrap();
        let with_ssh = resolve_ssh_route(ccs, "ubuntu").unwrap();
        assert_eq!(with_ssh.alias, "replacement-vm");
        assert_eq!(with_ssh.identity_file.as_deref(), Some("/keys/id"));
        assert_eq!(with_ssh.known_hosts_file.as_deref(), Some("/keys/known_hosts"));

        // 4. Any computers override in config.yaml refuses cleanly.
        std::fs::write(
            ccs.join("config.yaml"),
            "computers:\n  ubuntu:\n    sshAlias: yaml-renamed-vm\n",
        )
        .unwrap();
        assert_eq!(
            resolve_ssh_route(ccs, "ubuntu").err(),
            Some(RouteRefusal::ComputerTableOverride)
        );

        // 5. Null sshAlias or local transport refuses off-host with NoSshRoute.
        let _ = std::fs::remove_file(ccs.join("config.yaml"));
        std::fs::write(
            ccs.join("computers.json"),
            serde_json::json!({"ubuntu": {"label": "Ubuntu", "os": "linux", "sshAlias": null}}).to_string(),
        )
        .unwrap();
        assert_eq!(resolve_ssh_route(ccs, "ubuntu").err(), Some(RouteRefusal::NoSshRoute));

        // 6. Damaged private computers.json refuses fail-closed instead of falling back to packaged.
        std::fs::write(ccs.join("computers.json"), b"{not json").unwrap();
        assert_eq!(
            resolve_ssh_route(ccs, "ubuntu").err(),
            Some(RouteRefusal::ComputersDamaged)
        );
    }

    #[test]
    fn resolve_ssh_route_refuses_yaml_sequence_hostname_override_ipv6_and_renewal_mismatch() {
        // 1. Review Finding 2: column-zero YAML sequence replacement table in config.yaml -> refuse.
        let d1 = tempfile::tempdir().unwrap();
        std::fs::write(
            d1.path().join("config.yaml"),
            "computers:\n- id: ubuntu\n  label: Replacement VM\n  os: linux\n  transport:\n    kind: ssh\n    host: replacement-vm\n    key: /keys/id\n",
        )
        .unwrap();
        assert_eq!(
            resolve_ssh_route(d1.path(), "ubuntu").err(),
            Some(RouteRefusal::ComputerTableOverride),
            "YAML sequence table in config.yaml must be refused"
        );

        // 2. Hostname / transport override in private computers.json -> refuse.
        let d2 = tempfile::tempdir().unwrap();
        std::fs::write(
            d2.path().join("computers.json"),
            serde_json::json!({
                "ubuntu": {
                    "label": "Replacement VM",
                    "os": "linux",
                    "sshAlias": "ubuntu-vm",
                    "transport": {"kind": "ssh", "host": "replacement-vm", "key": "/keys/id"}
                }
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(
            resolve_ssh_route(d2.path(), "ubuntu").err(),
            Some(RouteRefusal::HostnameOverride),
            "Hostname / transport override in computers.json must be refused"
        );

        // 3. IPv6 routes (unbracketed, bracketed, and in transport.host) -> refuse.
        for ipv6 in ["2001:db8::1", "[::1]"] {
            let d3 = tempfile::tempdir().unwrap();
            std::fs::write(
                d3.path().join("computers.json"),
                serde_json::json!({
                    "ubuntu": {"label": "Ubuntu", "os": "linux", "sshAlias": ipv6}
                })
                .to_string(),
            )
            .unwrap();
            assert_eq!(
                resolve_ssh_route(d3.path(), "ubuntu").err(),
                Some(RouteRefusal::Ipv6Unsupported),
                "IPv6 route {ipv6} must be refused"
            );
        }
        let d3t = tempfile::tempdir().unwrap();
        std::fs::write(
            d3t.path().join("computers.json"),
            serde_json::json!({
                "ubuntu": {"label": "Ubuntu", "os": "linux", "transport": {"kind": "ssh", "host": "[::1]"}}
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(
            resolve_ssh_route(d3t.path(), "ubuntu").err(),
            Some(RouteRefusal::Ipv6Unsupported),
        );

        // 4. Review Finding 3: Claude renewal alias != dashboard alias -> refuse.
        let d4 = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d4.path().join("claude-renew")).unwrap();
        std::fs::write(
            d4.path().join("computers.json"),
            serde_json::json!({
                "ubuntu": {"label": "Replacement VM", "os": "linux", "sshAlias": "replacement-vm"}
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            d4.path().join("claude-renew/config.json"),
            r#"{"hosts":[{"name":"ubuntu","os":"linux","ssh":"ubuntu-vm"}]}"#,
        )
        .unwrap();
        assert_eq!(
            resolve_ssh_route(d4.path(), "ubuntu").err(),
            Some(RouteRefusal::RenewalAliasMismatch),
            "renewal alias differing from dashboard alias must be refused"
        );

        // 4b. Damaged renewal config refuses fail-closed; array computers.json refuses.
        std::fs::write(d4.path().join("claude-renew/config.json"), b"{bad").unwrap();
        assert_eq!(
            resolve_ssh_route(d4.path(), "ubuntu").err(),
            Some(RouteRefusal::RenewalConfigDamaged)
        );
        let d_arr = tempfile::tempdir().unwrap();
        std::fs::write(
            d_arr.path().join("computers.json"),
            r#"[{"id":"ubuntu","label":"Ubuntu","os":"linux","sshAlias":"ubuntu-vm"}]"#,
        )
        .unwrap();
        assert_eq!(
            resolve_ssh_route(d_arr.path(), "ubuntu").err(),
            Some(RouteRefusal::ComputersDamaged)
        );

        // 5. Plain matching case (packaged ubuntu-vm == renewal ubuntu-vm, and private matching) -> works.
        let d5 = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d5.path().join("claude-renew")).unwrap();
        std::fs::write(
            d5.path().join("claude-renew/config.json"),
            r#"{"hosts":[{"name":"ubuntu","os":"linux","ssh":"ubuntu-vm"}]}"#,
        )
        .unwrap();
        let ok = resolve_ssh_route(d5.path(), "ubuntu").expect("plain matching alias must succeed");
        assert_eq!(ok.alias, "ubuntu-vm");

        std::fs::write(
            d5.path().join("computers.json"),
            serde_json::json!({
                "ubuntu": {"label": "Replacement VM", "os": "linux", "sshAlias": "replacement-vm"}
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            d5.path().join("claude-renew/config.json"),
            r#"{"hosts":[{"name":"ubuntu","os":"linux","ssh":"replacement-vm"}]}"#,
        )
        .unwrap();
        let ok2 = resolve_ssh_route(d5.path(), "ubuntu").expect("matching private plain alias must succeed");
        assert_eq!(ok2.alias, "replacement-vm");
    }

    #[test]
    fn quoted_ssh_paths_read_the_way_the_yaml_loader_reads_them() {
        // Astra review finding 2: `serde_yaml` keeps a `#` inside quotes and drops a comment
        // after the closing quote, so both fields must decode to the plain path either way.
        let cases = [
            ("\"/mnt/aac/ssh/id_ed25519\"", "/mnt/aac/ssh/id_ed25519"),
            ("\"/mnt/aac/ssh/id_ed25519\" # mounted key", "/mnt/aac/ssh/id_ed25519"),
            ("'/mnt/aac/ssh/id_ed25519'", "/mnt/aac/ssh/id_ed25519"),
            ("'/mnt/aac/ssh/id_ed25519' # mounted key", "/mnt/aac/ssh/id_ed25519"),
            ("\"/mnt/aac/keys/key #1\"", "/mnt/aac/keys/key #1"),
            ("'/mnt/aac/keys/key #1' # note", "/mnt/aac/keys/key #1"),
            ("\"/mnt/aac/id\\u005fed25519\"", "/mnt/aac/id_ed25519"),
            ("'/mnt/aac/it''s/key'", "/mnt/aac/it's/key"),
            ("/mnt/aac/ssh/id_ed25519 # note", "/mnt/aac/ssh/id_ed25519"),
            ("/mnt/aac/ssh/id_ed25519", "/mnt/aac/ssh/id_ed25519"),
        ];
        for (raw, expected) in cases {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(
                dir.path().join("config.yaml"),
                format!("agentTransportSsh:\n  identityFile: {raw}\n  knownHostsFile: {raw}\n"),
            )
            .unwrap();
            let route = resolve_ssh_route(dir.path(), "ubuntu").unwrap();
            assert_eq!(route.identity_file.as_deref(), Some(expected), "{raw}");
            assert_eq!(route.known_hosts_file.as_deref(), Some(expected), "{raw}");
        }

        // Absent and null values stay unset; a value the loader could not read is damage.
        for raw in ["\"\"", "''", "null", "~"] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(
                dir.path().join("config.yaml"),
                format!("agentTransportSsh:\n  identityFile: {raw}\n"),
            )
            .unwrap();
            let route = resolve_ssh_route(dir.path(), "ubuntu").unwrap();
            assert_eq!(route.identity_file, None, "{raw}");
        }
        for raw in [
            "\"/mnt/aac/ssh/id_ed25519",
            "\"/mnt/aac/ssh\" junk",
            "'/mnt/aac/ssh' 'x'",
        ] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(
                dir.path().join("config.yaml"),
                format!("agentTransportSsh:\n  knownHostsFile: {raw}\n"),
            )
            .unwrap();
            assert_eq!(
                resolve_ssh_route(dir.path(), "ubuntu").err(),
                Some(RouteRefusal::ConfigDamaged),
                "{raw}"
            );
        }
    }
}
