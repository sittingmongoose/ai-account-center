use super::{
    Calls, Entry, Held, Holder, LoginReply, Pin, Probe, Refuse, Registry, Target, agrees, find,
    is_never_deliver, only, probe, stamp, word,
};
use aac_api::login_delivery::{
    DeliveryAccount, DeliveryReceipt, DeliveryResult, ToolTarget, ToolUse,
};
use aac_core::Cause;
use aac_files::credential::{self, Kind};
use aac_files::tool_key_file::Tool;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

const MAX_TOOLS: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PinTool {
    pub(crate) tool: String,
    pub(crate) state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) fingerprint: Option<String>,
    #[serde(flatten)]
    pub(crate) newer: Map<String, Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Scanned {
    tool: String,
    state: String,
    #[serde(default)]
    fingerprint: Option<String>,
}

fn valid_row(state: &str, fingerprint: Option<&str>) -> bool {
    match state {
        "absent" | "unreadable" => fingerprint.is_none(),
        "key" => fingerprint.is_some_and(credential::valid_fingerprint),
        _ => false,
    }
}

pub(super) fn valid_pin_tools(list: &[PinTool]) -> bool {
    list.len() <= MAX_TOOLS
        && list.iter().all(|row| {
            Tool::admit(&row.tool).is_some() && valid_row(&row.state, row.fingerprint.as_deref())
        })
}

pub(super) fn valid_applied_tools(map: &BTreeMap<String, String>) -> bool {
    map.len() <= MAX_TOOLS
        && map
            .iter()
            .all(|(tool, fp)| Tool::admit(tool).is_some() && credential::valid_fingerprint(fp))
}

pub(super) fn parse_tools(value: Option<&Value>) -> Result<Option<Vec<PinTool>>, ()> {
    let Some(raw) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let list: Vec<Scanned> = serde_json::from_value(raw.clone()).map_err(|_| ())?;
    if list.len() > MAX_TOOLS {
        return Err(());
    }
    let mut out: Vec<PinTool> = Vec::new();
    for row in list {
        if row.state == "not-installed" {
            if row.fingerprint.is_some() {
                return Err(());
            }
            continue;
        }
        if !valid_row(&row.state, row.fingerprint.as_deref()) {
            return Err(());
        }
        if Tool::admit(&row.tool).is_none() || out.iter().any(|seen| seen.tool == row.tool) {
            continue;
        }
        out.push(PinTool {
            tool: row.tool,
            state: row.state,
            fingerprint: row.fingerprint,
            newer: Map::new(),
        });
    }
    out.sort_by(|a, b| a.tool.cmp(&b.tool));
    Ok(Some(out))
}

pub(super) fn record_tools(registry: &mut Registry, computer: &str, tools: Option<Vec<PinTool>>) {
    if let Some(pin) = registry
        .computers
        .iter_mut()
        .find(|p| p.computer == computer)
    {
        pin.tools = tools;
    }
}

fn set_pin_tool(registry: &mut Registry, computer: &str, row: PinTool) {
    if let Some(list) = registry
        .computers
        .iter_mut()
        .find(|p| p.computer == computer)
        .and_then(|pin| pin.tools.as_mut())
    {
        list.retain(|existing| existing.tool != row.tool);
        list.push(row);
        list.sort_by(|a, b| a.tool.cmp(&b.tool));
    }
}

fn use_state(row: &PinTool, holder_fp: Option<&str>) -> &'static str {
    match row.state.as_str() {
        "unreadable" => "unreadable",
        "key" if row.fingerprint.is_some() && row.fingerprint.as_deref() == holder_fp => "applied",
        "key" => "other-key",
        _ => "not-applied",
    }
}

pub(super) fn holder_tools(entry: &Entry, holder: &Holder, pin: Option<&Pin>) -> Vec<ToolUse> {
    if entry.kind != Kind::ApiKey {
        return vec![];
    }
    let Some(rows) = pin.and_then(|p| p.tools.as_ref()) else {
        return vec![];
    };
    rows.iter()
        .filter_map(|row| {
            let tool = Tool::admit(&row.tool).filter(|t| t.provider() == entry.provider)?;
            Some(ToolUse {
                tool: tool.word().to_owned(),
                label: tool.label().to_owned(),
                state: use_state(row, holder.fingerprint.as_deref()).to_owned(),
                fingerprint: row.fingerprint.clone().unwrap_or_default(),
            })
        })
        .collect()
}

pub(super) fn computer_tools(pin: Option<&Pin>) -> Vec<String> {
    pin.and_then(|p| p.tools.as_ref())
        .map(|rows| rows.iter().map(|row| row.tool.clone()).collect())
        .unwrap_or_default()
}

fn unsupported(provider: &str) -> (&'static str, &'static str, &'static str) {
    match provider {
        "zai" => (
            "zcode",
            "ZCode",
            "ZCode keeps its key in a file it rewrites itself, in a format Z.ai does not publish, so AAC cannot place the key safely. Add the key in ZCode.",
        ),
        "kimi-code" => (
            "kimi-code-cli",
            "Kimi Code",
            "Kimi Code signs in its plan with /login; a saved key beside that sign-in stops the tool, so AAC does not write it. Sign in with /login in Kimi Code.",
        ),
        "opencode-go" => (
            "opencode",
            "OpenCode",
            "OpenCode keeps keys in its own database, which only OpenCode may change. Add the key with /connect in OpenCode.",
        ),
        _ => (
            "",
            "",
            "No tool is known to read this key from a file AAC can write safely.",
        ),
    }
}

pub(super) fn tool_targets() -> Vec<ToolTarget> {
    let mut out = Vec::new();
    for row in aac_providers::PROVIDERS.iter().filter(|row| row.key_store) {
        let provider = row.id.as_str();
        let tools = Tool::for_provider(provider);
        out.push(ToolTarget {
            provider: provider.to_owned(),
            tool: "omp".to_owned(),
            label: "OMP".to_owned(),
            supported: false,
            text:
                "OMP keeps keys in its own database, which only OMP may change. Add the key in OMP."
                    .to_owned(),
        });
        if tools.is_empty() {
            let (tool, label, text) = unsupported(provider);
            out.push(ToolTarget {
                provider: provider.to_owned(),
                tool: tool.to_owned(),
                label: label.to_owned(),
                supported: false,
                text: text.to_owned(),
            });
            continue;
        }
        for tool in tools {
            out.push(ToolTarget {
                provider: provider.to_owned(),
                tool: tool.word().to_owned(),
                label: tool.label().to_owned(),
                supported: true,
                text: format!(
                    "AAC can put this key where {} reads it on each computer that holds it, and take it out again. {}",
                    tool.label(),
                    precedence(tool)
                ),
            });
        }
    }
    out.sort_by(|a, b| (&a.provider, &a.tool).cmp(&(&b.provider, &b.tool)));
    out
}

fn precedence(tool: Tool) -> &'static str {
    match tool {
        Tool::MistralVibe => {
            "Vibe reads ~/.vibe/.env; a MISTRAL_API_KEY set in the shell that starts it, or a VIBE_HOME elsewhere, takes precedence."
        }
    }
}

pub(super) fn in_use_names(
    registry: &Registry,
    computer: &str,
    entry: &Entry,
    fp: &str,
) -> Vec<String> {
    if entry.kind != Kind::ApiKey {
        return vec![];
    }
    let recorded = entry.holder(computer).map(|h| &h.applied_tools);
    registry
        .pin(computer)
        .and_then(|pin| pin.tools.as_ref())
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    let tool = Tool::admit(&row.tool).filter(|t| t.provider() == entry.provider)?;
                    (row.state == "key"
                        && row.fingerprint.as_ref().is_some_and(|held| {
                            held == fp || recorded.and_then(|m| m.get(&row.tool)) == Some(held)
                        }))
                    .then(|| tool.label().to_owned())
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn in_use(registry: &Registry, computer: &str, entry: &Entry, fp: &str) -> bool {
    !in_use_names(registry, computer, entry, fp).is_empty()
}

pub(super) fn tool_refusal(computer: &str, names: &[String], outcome: &str) -> DeliveryResult {
    let joined = names.join(", ");
    DeliveryResult {
        computer: computer.to_owned(),
        state: "refused".to_owned(),
        text: format!("{outcome}: still in use by {joined}. Stop using it in {joined} first"),
    }
}

pub(super) fn prune_applied_tools(entry: &mut Entry, computer: &str, tools: &[PinTool]) {
    if let Some(holder) = entry.holders.iter_mut().find(|h| h.computer == computer) {
        holder.applied_tools.retain(|tool, recorded| {
            tools.iter().any(|row| {
                row.tool == *tool
                    && (row.state == "unreadable"
                        || (row.state == "key"
                            && row.fingerprint.as_deref() == Some(recorded.as_str())))
            })
        });
    }
}

fn active_applied_tools(registry: &Registry, entry: &Entry, computer: &str) -> Vec<String> {
    let Some(holder) = entry.holder(computer) else {
        return vec![];
    };
    let scanned = registry.pin(computer).and_then(|pin| pin.tools.as_deref());
    holder
        .applied_tools
        .iter()
        .filter(|(tool, recorded)| match scanned {
            None => true,
            Some(rows) => rows.iter().any(|row| {
                row.tool == **tool
                    && (row.state == "unreadable"
                        || (row.state == "key"
                            && row.fingerprint.as_deref() == Some(recorded.as_str())))
            }),
        })
        .map(|(tool, _)| tool.clone())
        .collect()
}

pub(super) fn has_applied_tools(registry: &Registry, entry: &Entry, computer: &str) -> bool {
    !active_applied_tools(registry, entry, computer).is_empty()
}

pub(super) fn applied_tool_refusal(
    registry: &Registry,
    entry: &Entry,
    computer: &str,
    outcome: &str,
) -> DeliveryResult {
    let names: Vec<String> = active_applied_tools(registry, entry, computer)
        .into_iter()
        .map(|word| Tool::admit(&word).map_or(word, |t| t.label().to_owned()))
        .collect();
    tool_refusal(computer, &names, outcome)
}

pub(super) fn in_use_result(computer: &str) -> DeliveryResult {
    DeliveryResult {
        computer: computer.to_owned(),
        state: "in-use".to_owned(),
        text: "Not removed: a tool there still uses it. Stop using it in that tool first"
            .to_owned(),
    }
}

fn tool_result(label: &str, state: &str, tool: Tool) -> DeliveryResult {
    let name = tool.label();
    let text = match state {
        "applied" => format!("Used by {name} now (restart running {name} sessions to use it)"),
        "unchanged" => format!("Already used by {name}"),
        "unapplied" => format!("Taken out of {name} (restart running {name} sessions to drop it)"),
        "restored" => format!(
            "Taken out of {name}; the key it had before is back (restart running {name} sessions)"
        ),
        "absent" => format!("{name} was not using it"),
        "other-key" => format!(
            "Not changed: {name} holds another key. Confirm replacing that key, or remove it in {name} first"
        ),
        "changed" => format!(
            "Not changed: {name}'s key file changed since the page read it. Check computers, then confirm again"
        ),
        "unreadable" => format!(
            "Not changed: {name}'s key file cannot be read safely (it must be owner-only, one link, plain lines)"
        ),
        "not-installed" => format!("Not changed: {name} is not set up on that computer"),
        "old-agent" => {
            "Not changed: that computer's agent does not report tools yet; update it first"
                .to_owned()
        }
        "refused" => "Refused by the computer".to_owned(),
        "mismatch" => "Not sent: another account or kind is under this login there".to_owned(),
        "unenrolled" => "Not sent: check the computers first, so this one is known".to_owned(),
        "wrong-computer" => "Not sent: another computer answered for this one".to_owned(),
        _ => "Not reached; nothing is known to have changed".to_owned(),
    };
    DeliveryResult {
        computer: label.to_owned(),
        state: state.to_owned(),
        text,
    }
}

fn tool_failed(cause: Cause) -> &'static str {
    match cause {
        Cause::NotInstalled => "not-installed",
        Cause::IdentityMismatch => "mismatch",
        Cause::ConfirmationInvalid => "changed",
        Cause::PermissionDenied | Cause::Damaged => "unreadable",
        Cause::Refused => "refused",
        _ => "unreachable",
    }
}

fn tool_list(body: &Map<String, Value>) -> Result<Vec<Tool>, Refuse> {
    let list = body
        .get("tools")
        .and_then(Value::as_array)
        .ok_or(Refuse::InvalidBody)?;
    if list.is_empty() || list.len() > MAX_TOOLS {
        return Err(Refuse::InvalidBody);
    }
    let mut out: Vec<Tool> = Vec::with_capacity(list.len());
    for item in list {
        let tool = item
            .as_str()
            .and_then(Tool::admit)
            .ok_or(Refuse::InvalidBody)?;
        if out.contains(&tool) {
            return Err(Refuse::InvalidBody);
        }
        out.push(tool);
    }
    Ok(out)
}

struct Request<'a> {
    entry: Entry,
    target: &'a Target,
    computer: String,
    fingerprint: String,
    tools: Vec<Tool>,
}

fn parse_request<'a>(
    registry: &Registry,
    known: &'a [Target],
    body: &Map<String, Value>,
    confirm_word: &str,
) -> Result<Request<'a>, Refuse> {
    let id = word(body, "loginId")?;
    let computer = word(body, "computer")?;
    let fp = word(body, "fingerprint")?;
    let confirm = word(body, "confirm")?;
    let tools = tool_list(body)?;
    let entry = registry.entry(id).ok_or(Refuse::UnknownLogin)?.clone();
    if entry.kind != Kind::ApiKey || tools.iter().any(|t| t.provider() != entry.provider) {
        return Err(Refuse::NotStatic);
    }
    let target = find(known, computer).ok_or(Refuse::UnknownComputer)?;
    if confirm != confirm_word
        || !credential::valid_fingerprint(fp)
        || !agrees(Some(&entry), computer, fp)
    {
        return Err(Refuse::Confirm);
    }
    Ok(Request {
        entry,
        target,
        computer: computer.to_owned(),
        fingerprint: fp.to_owned(),
        tools,
    })
}

fn receipt(entry: &Entry, results: Vec<DeliveryResult>) -> DeliveryReceipt {
    DeliveryReceipt {
        login_id: entry.login_id.clone(),
        fingerprint: entry.fingerprint.clone().unwrap_or_default(),
        results,
    }
}

fn label(computer: &str, tool: Tool) -> String {
    format!("{computer}:{}", tool.word())
}

enum Reached {
    Ready(String),
    Done(Vec<DeliveryResult>),
}

async fn reach(
    calls: &dyn Calls,
    registry: &mut Registry,
    request: &mut Request<'_>,
    at: i64,
    allow_backup_only: bool,
) -> Result<Reached, Refuse> {
    let computer = request.computer.clone();
    let all = |state: &str, tools: &[Tool]| {
        tools
            .iter()
            .map(|tool| tool_result(&label(&computer, *tool), state, *tool))
            .collect::<Vec<_>>()
    };
    let probed = probe(calls, registry, request.target, &mut request.entry).await;
    let entry = &mut request.entry;
    Ok(match probed {
        Probe::Stop(state) => {
            if state == "wrong-computer" {
                entry.mark(&computer, "wrong-computer");
                registry.put_entry(entry.clone());
            }
            Reached::Done(all(state, &request.tools))
        }
        Probe::Ready {
            held: Held::Unreadable,
            ..
        } => {
            entry.hold(&computer, None, None, &stamp(at)?, "unreadable");
            registry.put_entry(entry.clone());
            Reached::Done(all("unreadable", &request.tools))
        }
        Probe::Ready {
            held: Held::OtherAccount,
            ..
        } => {
            entry.hold(&computer, None, None, &stamp(at)?, "other-account");
            registry.put_entry(entry.clone());
            Reached::Done(all("mismatch", &request.tools))
        }
        Probe::Ready {
            held: Held::Has(on_disk, _),
            key,
            ..
        } if on_disk == request.fingerprint => Reached::Ready(key),
        Probe::Ready {
            held: Held::BackupOnly(on_disk, _),
            key,
            ..
        } if allow_backup_only && on_disk == request.fingerprint => Reached::Ready(key),
        Probe::Ready { .. } => Reached::Done(all("changed", &request.tools)),
    })
}

fn scanned_row(registry: &Registry, computer: &str, tool: Tool) -> Option<Option<PinTool>> {
    let rows = registry.pin(computer)?.tools.as_ref()?;
    Some(rows.iter().find(|row| row.tool == tool.word()).cloned())
}

fn set_applied_tool(entry: &mut Entry, computer: &str, tool: Tool, fp: Option<&str>) {
    if let Some(holder) = entry.holders.iter_mut().find(|h| h.computer == computer) {
        match fp {
            Some(fp) => {
                holder
                    .applied_tools
                    .insert(tool.word().to_owned(), fp.to_owned());
            }
            None => {
                holder.applied_tools.remove(tool.word());
            }
        }
    }
}

pub(super) async fn apply_tools(
    calls: &dyn Calls,
    registry: &mut Registry,
    known: &[Target],
    accounts: &[DeliveryAccount],
    body: &Map<String, Value>,
    at: i64,
) -> Result<DeliveryReceipt, Refuse> {
    only(
        body,
        &[
            "loginId",
            "computer",
            "fingerprint",
            "tools",
            "confirm",
            "replace",
        ],
    )?;
    let replace = match body.get("replace") {
        None => None,
        Some(Value::String(fp)) if credential::valid_fingerprint(fp) => Some(fp.clone()),
        Some(_) => return Err(Refuse::InvalidBody),
    };
    let mut request = parse_request(registry, known, body, "apply")?;
    if is_never_deliver(registry, &request.entry.account, accounts) {
        return Err(Refuse::NeverDeliver);
    }
    if replace.is_some() && request.tools.len() != 1 {
        return Err(Refuse::InvalidBody);
    }
    let key = match reach(calls, registry, &mut request, at, false).await? {
        Reached::Done(results) => return Ok(receipt(&request.entry, results)),
        Reached::Ready(key) => key,
    };
    let computer = request.computer.clone();
    let fp = request.fingerprint.clone();
    let previous = request
        .entry
        .holder(&computer)
        .map(|h| h.applied_tools.clone())
        .unwrap_or_default();
    let mut results = Vec::with_capacity(request.tools.len());
    for tool in request.tools.clone() {
        let at_label = label(&computer, tool);
        let expect = match scanned_row(registry, &computer, tool) {
            None => {
                results.push(tool_result(&at_label, "old-agent", tool));
                continue;
            }
            Some(None) => {
                results.push(tool_result(&at_label, "not-installed", tool));
                continue;
            }
            Some(Some(row)) if row.state == "unreadable" => {
                results.push(tool_result(&at_label, "unreadable", tool));
                continue;
            }
            Some(Some(row)) if row.state == "key" => {
                let current = row.fingerprint.unwrap_or_default();
                let ours = previous.get(tool.word()) == Some(&current);
                if current == fp || ours || replace.as_deref() == Some(current.as_str()) {
                    current
                } else {
                    results.push(tool_result(&at_label, "other-key", tool));
                    continue;
                }
            }
            Some(Some(_)) => "absent".to_owned(),
        };
        let mut args = request.entry.args();
        args["fingerprint"] = json!(fp);
        args["tool"] = json!(tool.word());
        args["expect"] = json!(expect);
        args["computer"] = json!(key);
        let state = match calls.call(request.target, "login-apply", args).await {
            LoginReply::Value(value)
                if value["ok"] == true
                    && value["fingerprint"] == fp.as_str()
                    && value["os"].as_str() == Some(request.target.os()) =>
            {
                if value["written"] == "applied" {
                    set_applied_tool(&mut request.entry, &computer, tool, Some(&fp));
                }
                set_pin_tool(
                    registry,
                    &computer,
                    PinTool {
                        tool: tool.word().to_owned(),
                        state: "key".to_owned(),
                        fingerprint: Some(fp.clone()),
                        newer: Map::new(),
                    },
                );
                if value["written"] == "unchanged" {
                    "unchanged"
                } else {
                    "applied"
                }
            }
            LoginReply::Value(_) => "mismatch",
            LoginReply::Failed(cause) => tool_failed(cause),
            LoginReply::NoAnswer => "unreachable",
        };
        results.push(tool_result(&at_label, state, tool));
    }
    registry.put_entry(request.entry.clone());
    Ok(receipt(&request.entry, results))
}

fn now_row(tool: Tool, value: &Value) -> Option<PinTool> {
    let row = &value["now"];
    let state = row["state"].as_str()?;
    let fingerprint = row["fingerprint"].as_str().map(str::to_owned);
    (row["tool"] == tool.word() && valid_row(state, fingerprint.as_deref())).then(|| PinTool {
        tool: tool.word().to_owned(),
        state: state.to_owned(),
        fingerprint,
        newer: Map::new(),
    })
}

pub(super) async fn unapply_tools(
    calls: &dyn Calls,
    registry: &mut Registry,
    known: &[Target],
    body: &Map<String, Value>,
    at: i64,
) -> Result<DeliveryReceipt, Refuse> {
    only(
        body,
        &["loginId", "computer", "fingerprint", "tools", "confirm"],
    )?;
    let mut request = parse_request(registry, known, body, "unapply")?;
    let key = match reach(calls, registry, &mut request, at, true).await? {
        Reached::Done(results) => return Ok(receipt(&request.entry, results)),
        Reached::Ready(key) => key,
    };
    let computer = request.computer.clone();
    let fp = request.fingerprint.clone();
    let mut results = Vec::with_capacity(request.tools.len());
    for tool in request.tools.clone() {
        let at_label = label(&computer, tool);
        let recorded = request
            .entry
            .holder(&computer)
            .and_then(|h| h.applied_tools.get(tool.word()).cloned());
        let expect = match scanned_row(registry, &computer, tool) {
            None => {
                results.push(tool_result(&at_label, "old-agent", tool));
                continue;
            }
            Some(Some(row)) if row.state == "unreadable" => {
                results.push(tool_result(&at_label, "unreadable", tool));
                continue;
            }
            Some(Some(row)) if row.state == "key" => {
                let held = row.fingerprint.unwrap_or_default();
                if held == fp || recorded.as_deref() == Some(held.as_str()) {
                    held
                } else {
                    set_applied_tool(&mut request.entry, &computer, tool, None);
                    results.push(tool_result(&at_label, "other-key", tool));
                    continue;
                }
            }
            Some(_) => recorded.unwrap_or_else(|| fp.clone()),
        };
        let mut args = request.entry.args();
        args["tool"] = json!(tool.word());
        args["expect"] = json!(expect);
        args["computer"] = json!(key);
        let state = match calls.call(request.target, "login-unapply", args).await {
            LoginReply::Value(value)
                if value["ok"] == true && value["os"].as_str() == Some(request.target.os()) =>
            {
                set_applied_tool(&mut request.entry, &computer, tool, None);
                match now_row(tool, &value) {
                    Some(row) => set_pin_tool(registry, &computer, row),
                    None => {
                        if let Some(rows) = registry
                            .computers
                            .iter_mut()
                            .find(|p| p.computer == computer)
                            .and_then(|pin| pin.tools.as_mut())
                        {
                            rows.retain(|row| row.tool != tool.word());
                        }
                    }
                }
                if value["restored"] == true {
                    "restored"
                } else if value["removed"] == true {
                    "unapplied"
                } else {
                    "absent"
                }
            }
            LoginReply::Value(_) => "mismatch",
            LoginReply::Failed(cause) => tool_failed(cause),
            LoginReply::NoAnswer => "unreachable",
        };
        results.push(tool_result(&at_label, state, tool));
    }
    registry.put_entry(request.entry.clone());
    Ok(receipt(&request.entry, results))
}
