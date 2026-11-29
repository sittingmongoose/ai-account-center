//! Package-owned computers; never accepts host aliases, paths or commands from callers.
use serde_json::{Map, Value, json};
use std::{path::Path, sync::LazyLock};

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

/// Effective SSH route resolved for one stable computer id across `<ccs>/computers.json`,
/// `<ccs>/config.yaml`, and the packaged `computers.json` fallback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectiveSshRoute {
    /// Stable computer id (e.g. `"ubuntu"`).
    pub id: String,
    /// Normalized host OS (`"linux"`, `"mac"`, `"windows"`).
    pub os: String,
    /// Effective SSH target passed after `--` (explicit `transport.host` or `sshAlias`).
    pub target: String,
    /// Explicit `transport.host` override (`-o Hostname=...`), when present.
    pub host: Option<String>,
    /// Explicit `transport.user` override (`-o User=...`), when present.
    pub user: Option<String>,
    /// Explicit `transport.port` override (`-o Port=...`), when present.
    pub port: Option<u16>,
    /// Explicit `transport.key` override (`-i ...`), when present.
    pub key: Option<String>,
    /// Global `agentTransportSsh.identityFile` from `config.yaml`, when present.
    pub identity_file: Option<String>,
    /// Global `agentTransportSsh.knownHostsFile` from `config.yaml`, when present.
    pub known_hosts_file: Option<String>,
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

fn parse_yaml_scalar(raw: &str) -> Value {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "null" || trimmed == "~" {
        return Value::Null;
    }
    if let Some(inner) = trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        return Value::String(inner.to_owned());
    }
    if let Some(inner) = trimmed.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        return Value::String(inner.replace("''", "'"));
    }
    let clean = trimmed.split_once(" #").map_or(trimmed, |(before, _)| before.trim());
    if clean.is_empty() || clean == "null" || clean == "~" {
        return Value::Null;
    }
    if clean == "true" {
        return Value::Bool(true);
    }
    if clean == "false" {
        return Value::Bool(false);
    }
    if let Ok(n) = clean.parse::<u64>() {
        return json!(n);
    }
    Value::String(clean.to_owned())
}

#[derive(Default)]
struct ConfigOverlay {
    identity_file: Option<String>,
    known_hosts_file: Option<String>,
    computers: Option<Value>,
}

fn parse_config_overlay(bytes: &[u8]) -> Result<ConfigOverlay, &'static str> {
    let mut out = ConfigOverlay::default();
    if let Ok(value) = serde_json::from_slice::<Value>(bytes) {
        let Some(obj) = value.as_object() else {
            return Err("config-damaged");
        };
        if let Some(ssh) = obj.get("agentTransportSsh") {
            out.identity_file = ssh
                .get("identityFile")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            out.known_hosts_file = ssh
                .get("knownHostsFile")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
        }
        out.computers = obj.get("computers").cloned();
        return Ok(out);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "config-damaged")?;
    let mut section: Option<&str> = None;
    let mut comp_map: Option<Map<String, Value>> = None;
    let mut comp_list: Option<Vec<Value>> = None;
    let mut cur_id: Option<(String, usize)> = None;
    let mut cur_list_indent: Option<usize> = None;
    let mut in_transport: Option<usize> = None;

    let set_field = |entry: &mut Map<String, Value>, key: &str, val: Value, transport: bool| {
        if transport {
            if !entry.get("transport").is_some_and(Value::is_object) {
                entry.insert("transport".into(), Value::Object(Map::new()));
            }
            if let Some(t) = entry.get_mut("transport").and_then(Value::as_object_mut) {
                t.insert(key.to_owned(), val);
            }
        } else {
            entry.insert(key.to_owned(), val);
        }
    };

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start_matches(' ').len();
        if indent == 0 {
            section = None;
            cur_id = None;
            cur_list_indent = None;
            in_transport = None;
            if let Some((key, rest)) = trimmed.split_once(':') {
                let rest = rest.trim();
                match key.trim() {
                    "agentTransportSsh" if rest.is_empty() => section = Some("agentTransportSsh"),
                    "computers" if rest.is_empty() => section = Some("computers"),
                    "computers" if rest == "[]" => comp_list = Some(Vec::new()),
                    "computers" if rest == "{}" => comp_map = Some(Map::new()),
                    _ => {}
                }
            }
            continue;
        }
        match section {
            Some("agentTransportSsh") => {
                if let Some((key, val)) = trimmed.split_once(':') {
                    let parsed = parse_yaml_scalar(val);
                    match key.trim() {
                        "identityFile" => {
                            out.identity_file = parsed.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
                        }
                        "knownHostsFile" => {
                            out.known_hosts_file = parsed.as_str().filter(|s| !s.is_empty()).map(str::to_owned);
                        }
                        _ => {}
                    }
                }
            }
            Some("computers") => {
                if let Some(t_indent) = in_transport
                    && indent <= t_indent
                {
                    in_transport = None;
                }
                if trimmed == "-" || trimmed.starts_with("- ") {
                    in_transport = None;
                    cur_id = None;
                    cur_list_indent = Some(indent);
                    let list = comp_list.get_or_insert_with(Vec::new);
                    let mut entry = Map::new();
                    if let Some(rest) = trimmed.strip_prefix("- ").map(str::trim)
                        && let Some((key, val)) = rest.split_once(':')
                    {
                        let key = key.trim();
                        if key == "transport" && val.trim().is_empty() {
                            in_transport = Some(indent + 2);
                        } else {
                            set_field(&mut entry, key, parse_yaml_scalar(val), false);
                        }
                    }
                    list.push(Value::Object(entry));
                    continue;
                }
                if let Some(list_indent) = cur_list_indent
                    && indent > list_indent
                    && let Some(list) = comp_list.as_mut()
                    && let Some(entry) = list.last_mut().and_then(Value::as_object_mut)
                {
                    if let Some((key, val)) = trimmed.split_once(':') {
                        let key = key.trim();
                        if in_transport.is_some() {
                            set_field(entry, key, parse_yaml_scalar(val), true);
                        } else if key == "transport" && val.trim().is_empty() {
                            in_transport = Some(indent);
                        } else {
                            set_field(entry, key, parse_yaml_scalar(val), false);
                        }
                    }
                    continue;
                }
                if let Some((_, c_indent)) = &cur_id
                    && indent <= *c_indent
                {
                    cur_id = None;
                    in_transport = None;
                }
                if cur_id.is_none() {
                    if let Some((key, rest)) = trimmed.split_once(':')
                        && rest.trim().is_empty()
                    {
                        let id = key.trim().trim_matches(['"', '\'']).to_owned();
                        comp_map
                            .get_or_insert_with(Map::new)
                            .entry(id.clone())
                            .or_insert_with(|| Value::Object(Map::new()));
                        cur_id = Some((id, indent));
                    }
                } else if let Some((ref id, _)) = cur_id
                    && let Some(entry) = comp_map
                        .as_mut()
                        .and_then(|m| m.get_mut(id))
                        .and_then(Value::as_object_mut)
                    && let Some((key, val)) = trimmed.split_once(':')
                {
                    let key = key.trim();
                    if in_transport.is_some() {
                        set_field(entry, key, parse_yaml_scalar(val), true);
                    } else if key == "transport" && val.trim().is_empty() {
                        in_transport = Some(indent);
                    } else {
                        set_field(entry, key, parse_yaml_scalar(val), false);
                    }
                }
            }
            _ => {}
        }
    }
    out.computers = comp_list.map(Value::Array).or_else(|| comp_map.map(Value::Object));
    Ok(out)
}

fn to_computer_map(value: Value) -> Result<Map<String, Value>, &'static str> {
    if let Some(map) = value.as_object() {
        let mut out = Map::new();
        for (id, fields) in map {
            let obj = fields.as_object().ok_or("computers-damaged")?.clone();
            out.insert(id.clone(), Value::Object(obj));
        }
        return Ok(out);
    }
    if let Some(rows) = value.as_array() {
        let mut out = Map::new();
        for row in rows {
            let obj = row.as_object().ok_or("computers-damaged")?.clone();
            let id = obj
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or("computers-damaged")?
                .to_owned();
            if out.insert(id, Value::Object(obj)).is_some() {
                return Err("computers-damaged");
            }
        }
        return Ok(out);
    }
    Err("computers-damaged")
}

fn valid_ssh_host(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && !value.starts_with('-')
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value.bytes().all(|c| c.is_ascii_alphanumeric() || b".:_-".contains(&c))
}

fn valid_ssh_user(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && !value.starts_with('-')
        && value.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}

/// Resolve the effective SSH route for stable computer `id` through the single effective computer
/// configuration (`<ccs>/computers.json` or packaged `computers.json`, overlaid with
/// `<ccs>/config.yaml` `computers` and `agentTransportSsh`). Requires an admitted SSH route.
pub fn resolve_ssh_route(ccs: &Path, id: &str) -> Result<EffectiveSshRoute, &'static str> {
    let base_value = match read_hardened(&ccs.join("computers.json"), 1024 * 1024) {
        Ok(Some(bytes)) => serde_json::from_slice::<Value>(&bytes).map_err(|_| "computers-damaged")?,
        Ok(None) => COMPUTERS.clone(),
        Err(()) => return Err("computers-damaged"),
    };
    let overlay = match read_hardened(&ccs.join("config.yaml"), 4 * 1024 * 1024) {
        Ok(Some(bytes)) => parse_config_overlay(&bytes)?,
        Ok(None) => ConfigOverlay::default(),
        Err(()) => return Err("config-damaged"),
    };

    let effective_map = match overlay.computers {
        None => to_computer_map(base_value)?,
        Some(Value::Array(rows)) => to_computer_map(Value::Array(rows))?,
        Some(Value::Object(explicit)) => {
            if explicit.values().any(|v| !v.is_object()) {
                return Err("computers-damaged");
            }
            let partial = !explicit.is_empty()
                && explicit
                    .values()
                    .any(|v| v.get("label").is_none() || v.get("os").is_none());
            if partial {
                let mut merged = to_computer_map(base_value)?;
                for (entry_id, patch) in explicit {
                    let patch_obj = patch.as_object().ok_or("computers-damaged")?;
                    match merged.get_mut(&entry_id).and_then(Value::as_object_mut) {
                        Some(existing) => {
                            for (key, val) in patch_obj {
                                if key == "transport"
                                    && let (Some(dst), Some(src)) = (
                                        existing.get_mut("transport").and_then(Value::as_object_mut),
                                        val.as_object(),
                                    )
                                    && src.get("kind").and_then(Value::as_str) != Some("local")
                                {
                                    for (tk, tv) in src {
                                        dst.insert(tk.clone(), tv.clone());
                                    }
                                } else {
                                    existing.insert(key.clone(), val.clone());
                                }
                            }
                        }
                        None => {
                            merged.insert(entry_id, patch);
                        }
                    }
                }
                merged
            } else {
                to_computer_map(Value::Object(explicit))?
            }
        }
        Some(_) => return Err("computers-damaged"),
    };

    let row = effective_map
        .get(id)
        .and_then(Value::as_object)
        .ok_or("computer-not-found")?;
    let os = match row.get("os").and_then(Value::as_str) {
        Some("linux") => "linux".to_owned(),
        Some("mac" | "macos") => "mac".to_owned(),
        Some("windows") => "windows".to_owned(),
        _ => return Err("computers-damaged"),
    };
    let ssh_alias = row
        .get("sshAlias")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let (target, host, user, port, key) = if let Some(transport) = row.get("transport") {
        let Some(t) = transport.as_object() else {
            return Err("no-ssh-route");
        };
        match t.get("kind").and_then(Value::as_str) {
            None | Some("ssh") => {}
            Some(_) => return Err("no-ssh-route"),
        }
        let host = t
            .get("host")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let user = t
            .get("user")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let port = match t.get("port") {
            None | Some(Value::Null) => None,
            Some(v) => {
                let p = v
                    .as_u64()
                    .and_then(|n| u16::try_from(n).ok())
                    .filter(|n| *n > 0)
                    .ok_or("ssh-policy-refused")?;
                Some(p)
            }
        };
        let key = t
            .get("key")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let target = host.clone().or(ssh_alias).ok_or("no-ssh-route")?;
        (target, host, user, port, key)
    } else {
        let target = ssh_alias.ok_or("no-ssh-route")?;
        (target, None, None, None, None)
    };

    if !valid_ssh_host(&target) {
        return Err("ssh-policy-refused");
    }
    if let Some(ref h) = host
        && !valid_ssh_host(h)
    {
        return Err("ssh-policy-refused");
    }
    if let Some(ref u) = user
        && !valid_ssh_user(u)
    {
        return Err("ssh-policy-refused");
    }

    Ok(EffectiveSshRoute {
        id: id.to_owned(),
        os,
        target,
        host,
        user,
        port,
        key,
        identity_file: overlay.identity_file,
        known_hosts_file: overlay.known_hosts_file,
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
        assert_eq!(packaged.target, "ubuntu-vm");

        // 2. Private <ccs>/computers.json replaces packaged endpoint.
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
        assert_eq!(from_private.target, "replacement-vm");

        // 3. Partial YAML config.yaml override overlays private computers.json and sets transport/ssh.
        std::fs::write(
            ccs.join("config.yaml"),
            "agentTransportSsh:\n  identityFile: /keys/id\n  knownHostsFile: /keys/known_hosts\ncomputers:\n  ubuntu:\n    sshAlias: yaml-renamed-vm\n    transport:\n      user: ops\n      port: 2222\n",
        )
        .unwrap();
        let from_yaml = resolve_ssh_route(ccs, "ubuntu").unwrap();
        assert_eq!(from_yaml.target, "yaml-renamed-vm");
        assert_eq!(from_yaml.user.as_deref(), Some("ops"));
        assert_eq!(from_yaml.port, Some(2222));
        assert_eq!(from_yaml.identity_file.as_deref(), Some("/keys/id"));
        assert_eq!(from_yaml.known_hosts_file.as_deref(), Some("/keys/known_hosts"));

        // 4. Local transport or null sshAlias refuses off-host with no-ssh-route.
        std::fs::write(
            ccs.join("config.yaml"),
            "computers:\n  ubuntu:\n    sshAlias: null\n    transport:\n      kind: local\n",
        )
        .unwrap();
        assert_eq!(resolve_ssh_route(ccs, "ubuntu").err(), Some("no-ssh-route"));

        // 5. Damaged private computers.json refuses fail-closed instead of falling back to packaged.
        let _ = std::fs::remove_file(ccs.join("config.yaml"));
        std::fs::write(ccs.join("computers.json"), b"{not json").unwrap();
        assert_eq!(resolve_ssh_route(ccs, "ubuntu").err(), Some("computers-damaged"));
    }
}
