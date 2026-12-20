use crate::proof;
use aac_core::{Cause, Failure};
use aac_files::claude_profile_settings::{self, Applied, Inspect, Unapplied};
use aac_files::credential::{self, CredentialFile, Kind, Record, Refusal, Summary, Written};
use aac_files::tool_key_file::{self, Tool};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const REFUSED_ROTATING: &str = "rotating sign-ins are never delivered";
const REFUSED_KIND: &str = "not a static login";
const IDENTITY: &str = "login identity differs";
const CHANGED: &str = "login changed since it was confirmed";
const BACKUP_IDENTITY: &str = "login backup identity differs";
const BACKUP_CHANGED: &str = "login backup changed since it was confirmed";

fn refused(detail: &'static str) -> Failure {
    Failure::new(Cause::Refused, detail)
}

fn refusal(why: Refusal) -> Failure {
    match why {
        Refusal::Rotating => refused(REFUSED_ROTATING),
        Refusal::Unknown => refused(REFUSED_KIND),
    }
}

fn keys(args: &Value, allowed: &[&str], required: &[&str]) -> Result<(), Failure> {
    let object = args
        .as_object()
        .ok_or_else(|| refused("invalid login request"))?;
    if !proof::proven(args)
        || object.keys().any(|k| !allowed.contains(&k.as_str()))
        || required.iter().any(|k| !object.contains_key(*k))
    {
        return Err(refused("invalid login request"));
    }
    Ok(())
}

fn text<'a>(args: &'a Value, key: &str) -> Result<&'a str, Failure> {
    args[key]
        .as_str()
        .ok_or_else(|| refused("invalid login request"))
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

fn roots(args: &Value) -> Result<(PathBuf, PathBuf), Failure> {
    if let Some(home) = args.get("home") {
        let home = PathBuf::from(home.as_str().ok_or_else(|| refused("invalid home"))?);
        if !home.is_absolute() {
            return Err(refused("invalid home"));
        }
        let ccs = home.join(".ccs");
        return Ok((home, ccs));
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .ok_or_else(|| refused("no home folder"))?;
    if !home.is_absolute() {
        return Err(refused("invalid home"));
    }
    let root = aac_files::login_rollback::selected_ccs_root(&home, &environment_roots(), None)?;
    if !root.is_absolute() {
        return Err(refused("invalid home"));
    }
    Ok((home, root))
}

fn root(args: &Value) -> Result<PathBuf, Failure> {
    Ok(roots(args)?.1)
}

fn kind_and_provider(args: &Value) -> Result<(Kind, String), Failure> {
    let kind = Kind::admit(text(args, "kind")?).map_err(refusal)?;
    let provider = text(args, "provider")?;
    let fits = match kind {
        Kind::ClaudeToken => provider == "claude",
        Kind::ApiKey => aac_providers::provider(provider).is_some_and(|p| p.key_store),
    };
    if !fits {
        return Err(refused(REFUSED_KIND));
    }
    Ok((kind, provider.to_owned()))
}

fn identity(args: &Value) -> Result<(String, Kind, String, String), Failure> {
    let (kind, provider) = kind_and_provider(args)?;
    let login_id = text(args, "loginId")?;
    let account = text(args, "account")?;
    if !credential::valid_login_id(login_id) || !credential::valid_account(account) {
        return Err(refused("invalid login request"));
    }
    Ok((login_id.to_owned(), kind, provider, account.to_owned()))
}

fn same(summary: &Summary, (id, kind, provider, account): &(String, Kind, String, String)) -> bool {
    &summary.login_id == id
        && summary.kind == *kind
        && &summary.provider == provider
        && &summary.account == account
}

fn now_stamp(args: &Value) -> Result<String, Failure> {
    let millis = match args.get("nowMs") {
        Some(now) => now.as_i64().ok_or_else(|| refused("invalid clock"))?,
        None => i64::try_from(aac_core::UtcMs::now()?.get()).map_err(|_| refused("clock"))?,
    };
    chrono::DateTime::from_timestamp_millis(millis - millis.rem_euclid(1000))
        .map(|at| at.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .ok_or_else(|| refused("invalid clock"))
}

fn claim(
    root: &std::path::Path,
    provider: &str,
    login_id: &str,
) -> Result<CredentialFile, Failure> {
    let start = std::time::Instant::now();
    loop {
        match CredentialFile::claim_as_agent(root, provider, login_id) {
            Err(e)
                if e.cause == Cause::Busy
                    && start.elapsed() < std::time::Duration::from_secs(2) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            other => return other,
        }
    }
}

fn os() -> &'static str {
    std::env::consts::OS
}

pub(crate) fn run(verb: &str, args: &Value) -> Result<Value, Failure> {
    match verb {
        "login-inventory" => inventory(args),
        "login-put" => put(args),
        "login-remove" => remove(args),
        "login-copy" => copy(args),
        "login-apply" if args.get("tool").is_some() => tool_apply(args),
        "login-unapply" if args.get("tool").is_some() => tool_unapply(args),
        "login-apply" => apply(args),
        "login-unapply" => unapply(args),
        _ => Err(refused("unsupported agent verb")),
    }
}

fn host() -> String {
    #[cfg(unix)]
    let name = {
        let mut buf = [0u8; 256];
        #[allow(unsafe_code)]
        let ok = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0;
        let end = buf.iter().position(|b| *b == 0).unwrap_or(0);
        ok.then(|| String::from_utf8_lossy(&buf[..end]).into_owned())
    };
    #[cfg(not(unix))]
    let name = std::env::var("COMPUTERNAME").ok();
    name.filter(|n| credential::valid_host(n))
        .unwrap_or_else(|| "unnamed".into())
}

fn computer_at(ccs: &Path) -> Result<credential::ComputerId, Failure> {
    Ok(credential::ComputerId {
        key: credential::computer_key(ccs)?,
        host: host(),
    })
}

fn computer(args: &Value) -> Result<credential::ComputerId, Failure> {
    computer_at(&root(args)?)
}

fn same_computer(args: &Value) -> Result<(), Failure> {
    let wanted = text(args, "computer")?;
    if !credential::valid_computer_key(wanted) || computer(args)?.key != wanted {
        return Err(Failure::new(Cause::IdentityMismatch, "another computer"));
    }
    Ok(())
}

fn inventory_login_id(name: &str) -> String {
    name.strip_suffix(".json")
        .and_then(|stem| stem.rsplit_once('-'))
        .map(|(_, id)| id)
        .filter(|id| credential::valid_login_id(id))
        .unwrap_or("?")
        .to_owned()
}

fn push_unreadable(unreadable: &mut Vec<String>, id: String) {
    if !unreadable.contains(&id) {
        unreadable.push(id);
    }
}

fn inventory(args: &Value) -> Result<Value, Failure> {
    keys(args, &["home"], &[])?;
    let (home, ccs) = roots(args)?;
    let computer = computer_at(&ccs)?;
    let listed = credential::list(&ccs)?;
    let mut logins = Vec::new();
    let mut unreadable = Vec::new();
    for (name, summary) in listed {
        match summary {
            Ok(summary) => logins.push(summary),
            Err(_) => push_unreadable(&mut unreadable, inventory_login_id(&name)),
        }
    }
    let mut previous = Vec::new();
    match credential::list_previous(&ccs) {
        Ok(prev_listed) => {
            for (name, summary) in prev_listed {
                match summary {
                    Ok(summary) => previous.push(summary),
                    Err(_) => push_unreadable(&mut unreadable, inventory_login_id(&name)),
                }
            }
        }
        Err(_) => push_unreadable(&mut unreadable, "?".to_owned()),
    }
    let mut profiles = Vec::new();
    let mut profile_folders = serde_json::Map::new();
    for dir in crate::signin::claude_profile_dirs(&home, &ccs) {
        if dir.name == "default" && !claude_profile_settings::profile_present(&dir.path) {
            continue;
        }
        profile_folders.insert(
            dir.name.clone(),
            Value::String(claude_profile_settings::folder_key(&dir.path)),
        );
        let item = match claude_profile_settings::inspect(&dir.root, &dir.path) {
            Inspect::Absent => json!({"name": dir.name, "state": "absent"}),
            Inspect::Token(fp) => {
                json!({"name": dir.name, "state": "token", "fingerprint": fp})
            }
            Inspect::Unreadable => json!({"name": dir.name, "state": "unreadable"}),
        };
        profiles.push(item);
    }
    let tools: Vec<Value> = Tool::ALL
        .into_iter()
        .map(|tool| tool_row(&home, tool))
        .collect();
    Ok(json!({
        "os": os(),
        "computer": computer,
        "logins": logins,
        "previous": previous,
        "unreadable": unreadable,
        "profiles": profiles,
        "profileFolders": profile_folders,
        "tools": tools,
    }))
}

fn put(args: &Value) -> Result<Value, Failure> {
    keys(
        args,
        &[
            "loginId",
            "kind",
            "provider",
            "account",
            "secret",
            "expiresAt",
            "expect",
            "expectBackup",
            "home",
            "nowMs",
            "computer",
        ],
        &[
            "computer",
            "loginId",
            "kind",
            "provider",
            "account",
            "secret",
            "expiresAt",
            "expect",
        ],
    )?;
    let wanted = identity(args)?;
    same_computer(args)?;
    let secret = text(args, "secret")?;
    credential::admit_secret(wanted.1, secret).map_err(refusal)?;
    let expires_at = match &args["expiresAt"] {
        Value::Null => None,
        Value::String(at) if credential::valid_stamp(at) => Some(at.clone()),
        _ => return Err(refused("invalid login end")),
    };
    let expect = text(args, "expect")?;
    if expect != "absent" && !credential::valid_fingerprint(expect) {
        return Err(refused("invalid login request"));
    }
    let expect_backup = match args.get("expectBackup") {
        None => None,
        Some(value) => {
            let fp = value
                .as_str()
                .filter(|fp| credential::valid_fingerprint(fp))
                .ok_or_else(|| refused("invalid login request"))?;
            if expect != "absent" {
                return Err(refused("invalid login request"));
            }
            Some(fp)
        }
    };
    let fingerprint = credential::fingerprint(secret);
    let record = Record::new(
        Summary {
            login_id: wanted.0.clone(),
            kind: wanted.1,
            provider: wanted.2.clone(),
            account: wanted.3.clone(),
            fingerprint: fingerprint.clone(),
            expires_at,
            written_at: now_stamp(args)?,
        },
        secret.to_owned(),
    )
    .map_err(refusal)?;
    let file = claim(&root(args)?, &wanted.2, &wanted.0)?;
    let written = if let Some(expected_backup) = expect_backup {
        file.replace_with_backup(&record, |current, previous| match (current, previous) {
            (Some(current), _) if !same(&current.summary, &wanted) => {
                Err(Failure::new(Cause::IdentityMismatch, IDENTITY))
            }
            (Some(_), _) => Err(Failure::new(Cause::ConfirmationInvalid, CHANGED)),
            (None, None) => Err(Failure::new(Cause::ConfirmationInvalid, BACKUP_CHANGED)),
            (None, Some(previous)) if !same(&previous.summary, &wanted) => {
                Err(Failure::new(Cause::IdentityMismatch, BACKUP_IDENTITY))
            }
            (None, Some(previous)) if previous.summary.fingerprint != expected_backup => {
                Err(Failure::new(Cause::ConfirmationInvalid, BACKUP_CHANGED))
            }
            (None, Some(_)) => Ok(()),
        })?
    } else {
        file.replace(&record, |current| match (current, expect) {
            (None, "absent") => Ok(()),
            (None, _) => Err(Failure::new(Cause::ConfirmationInvalid, CHANGED)),
            (Some(current), _) if !same(&current.summary, &wanted) => {
                Err(Failure::new(Cause::IdentityMismatch, IDENTITY))
            }
            (Some(current), "absent")
                if current.summary.fingerprint == fingerprint
                    && current.summary.expires_at == record.summary.expires_at =>
            {
                Ok(())
            }
            (Some(current), expect) if current.summary.fingerprint == expect => Ok(()),
            (Some(_), _) => Err(Failure::new(Cause::ConfirmationInvalid, CHANGED)),
        })?
    };
    let written = match written {
        Written::Created => "created",
        Written::Replaced => "replaced",
        Written::Unchanged => "unchanged",
    };
    Ok(json!({"ok": true, "fingerprint": fingerprint, "written": written, "os": os()}))
}

fn remove(args: &Value) -> Result<Value, Failure> {
    keys(
        args,
        &[
            "loginId", "kind", "provider", "account", "expect", "home", "computer",
        ],
        &[
            "loginId", "kind", "provider", "account", "expect", "computer",
        ],
    )?;
    let wanted = identity(args)?;
    same_computer(args)?;
    let expect = text(args, "expect")?;
    if !credential::valid_fingerprint(expect) {
        return Err(refused("invalid login request"));
    }
    let file = claim(&root(args)?, &wanted.2, &wanted.0)?;
    let removed = file.remove(|current| {
        if !same(&current.summary, &wanted) {
            Err(Failure::new(Cause::IdentityMismatch, IDENTITY))
        } else if current.summary.fingerprint != expect {
            Err(Failure::new(Cause::ConfirmationInvalid, CHANGED))
        } else {
            Ok(())
        }
    })?;
    Ok(json!({"ok": true, "removed": removed, "os": os()}))
}

fn copy(args: &Value) -> Result<Value, Failure> {
    keys(
        args,
        &[
            "loginId",
            "kind",
            "provider",
            "account",
            "fingerprint",
            "home",
            "computer",
        ],
        &[
            "loginId",
            "kind",
            "provider",
            "account",
            "fingerprint",
            "computer",
        ],
    )?;
    let wanted = identity(args)?;
    same_computer(args)?;
    let fingerprint = text(args, "fingerprint")?;
    if !credential::valid_fingerprint(fingerprint) {
        return Err(refused("invalid login request"));
    }
    let file = claim(&root(args)?, &wanted.2, &wanted.0)?;
    let record = file
        .read()?
        .ok_or_else(|| Failure::new(Cause::ConfirmationInvalid, CHANGED))?;
    if !same(&record.summary, &wanted) {
        return Err(Failure::new(Cause::IdentityMismatch, IDENTITY));
    }
    if record.summary.fingerprint != fingerprint {
        return Err(Failure::new(Cause::ConfirmationInvalid, CHANGED));
    }
    credential::admit_secret(record.summary.kind, record.secret()).map_err(refusal)?;
    Ok(json!({
        "ok": true,
        "expiresAt": record.summary.expires_at,
        "secret": record.secret(),
        "os": os(),
    }))
}

fn apply(args: &Value) -> Result<Value, Failure> {
    keys(
        args,
        &[
            "computer",
            "loginId",
            "kind",
            "provider",
            "account",
            "fingerprint",
            "profile",
            "folder",
            "expect",
            "home",
        ],
        &[
            "computer",
            "loginId",
            "kind",
            "provider",
            "account",
            "fingerprint",
            "profile",
            "expect",
        ],
    )?;
    let wanted = identity(args)?;
    if wanted.1 != Kind::ClaudeToken {
        return Err(refused(REFUSED_KIND));
    }
    same_computer(args)?;
    let fingerprint = text(args, "fingerprint")?;
    if !credential::valid_fingerprint(fingerprint) {
        return Err(refused("invalid login request"));
    }
    let profile = text(args, "profile")?;
    if !aac_files::login_rollback::valid_name(profile) {
        return Err(refused("invalid login request"));
    }
    let wanted_folder = match args.get("folder") {
        None => None,
        Some(value) => Some(
            value
                .as_str()
                .filter(|f| claude_profile_settings::valid_folder_key(f))
                .ok_or_else(|| refused("invalid login request"))?,
        ),
    };
    let expect = text(args, "expect")?;
    if expect != "absent" && !credential::valid_fingerprint(expect) {
        return Err(refused("invalid login request"));
    }
    let (home, ccs) = roots(args)?;
    let target = crate::signin::find_claude_profile_dir(&home, &ccs, profile)
        .ok_or_else(|| refused("unknown Claude profile"))?;
    if !claude_profile_settings::profile_present(&target.path) {
        return Err(refused("unknown Claude profile"));
    }
    let target_folder = claude_profile_settings::folder_key(&target.path);
    if wanted_folder.is_some_and(|expected| expected != target_folder) {
        return Err(Failure::new(
            Cause::ConfirmationInvalid,
            "profile folder changed since it was confirmed",
        ));
    }
    let file = claim(&ccs, &wanted.2, &wanted.0)?;
    let record = file
        .read()?
        .ok_or_else(|| Failure::new(Cause::ConfirmationInvalid, CHANGED))?;
    if !same(&record.summary, &wanted) {
        return Err(Failure::new(Cause::IdentityMismatch, IDENTITY));
    }
    if record.summary.fingerprint != fingerprint {
        return Err(Failure::new(Cause::ConfirmationInvalid, CHANGED));
    }
    credential::admit_secret(Kind::ClaudeToken, record.secret()).map_err(refusal)?;
    let applied = claude_profile_settings::apply(
        &ccs,
        &target.root,
        &target.path,
        &target.name,
        record.secret(),
        expect,
    )?;
    let written = match applied {
        Applied::Applied => "applied",
        Applied::Unchanged => "unchanged",
    };
    let has_signin = claude_profile_settings::has_signin_file(&target.root, &target.path);
    Ok(json!({
        "ok": true,
        "fingerprint": fingerprint,
        "written": written,
        "hasSignin": has_signin,
        "folder": target_folder,
        "os": os(),
    }))
}

fn unapply(args: &Value) -> Result<Value, Failure> {
    keys(
        args,
        &[
            "computer", "loginId", "kind", "provider", "account", "profile", "folder", "expect",
            "home",
        ],
        &[
            "computer", "loginId", "kind", "provider", "account", "profile", "expect",
        ],
    )?;
    let wanted = identity(args)?;
    if wanted.1 != Kind::ClaudeToken {
        return Err(refused(REFUSED_KIND));
    }
    same_computer(args)?;
    let profile = text(args, "profile")?;
    if !aac_files::login_rollback::valid_name(profile) {
        return Err(refused("invalid login request"));
    }
    let wanted_folder = match args.get("folder") {
        None => None,
        Some(value) => Some(
            value
                .as_str()
                .filter(|f| claude_profile_settings::valid_folder_key(f))
                .ok_or_else(|| refused("invalid login request"))?,
        ),
    };
    let expect = text(args, "expect")?;
    if !credential::valid_fingerprint(expect) {
        return Err(refused("invalid login request"));
    }
    let (home, ccs) = roots(args)?;
    let file = claim(&ccs, &wanted.2, &wanted.0)?;
    if let Some(record) = file.read()?
        && !same(&record.summary, &wanted)
    {
        return Err(Failure::new(Cause::IdentityMismatch, IDENTITY));
    }
    let Some(target) = crate::signin::find_claude_profile_dir(&home, &ccs, profile) else {
        let mut reply = json!({
            "ok": true,
            "removed": false,
            "os": os(),
        });
        if let Some(folder) = wanted_folder {
            reply["folder"] = json!(folder);
        }
        return Ok(reply);
    };
    let target_folder = claude_profile_settings::folder_key(&target.path);
    if wanted_folder.is_some_and(|expected| expected != target_folder) {
        return Err(Failure::new(
            Cause::ConfirmationInvalid,
            "profile folder changed since it was confirmed",
        ));
    }
    let outcome =
        claude_profile_settings::unapply(&ccs, &target.root, &target.path, &target.name, expect)?;
    let removed = matches!(outcome, Unapplied::Removed);
    Ok(json!({
        "ok": true,
        "removed": removed,
        "folder": target_folder,
        "os": os(),
    }))
}

fn tool_row(home: &Path, tool: Tool) -> Value {
    match tool_key_file::inspect(home, tool) {
        tool_key_file::Inspect::NotInstalled => {
            json!({"tool": tool.word(), "state": "not-installed"})
        }
        tool_key_file::Inspect::Absent => json!({"tool": tool.word(), "state": "absent"}),
        tool_key_file::Inspect::Key(fp) => {
            json!({"tool": tool.word(), "state": "key", "fingerprint": fp})
        }
        tool_key_file::Inspect::Unreadable => json!({"tool": tool.word(), "state": "unreadable"}),
    }
}

fn tool_for(args: &Value, provider: &str) -> Result<Tool, Failure> {
    Tool::admit(text(args, "tool")?)
        .filter(|tool| tool.provider() == provider)
        .ok_or_else(|| refused("no such tool for this login"))
}

fn tool_apply(args: &Value) -> Result<Value, Failure> {
    keys(
        args,
        &[
            "computer",
            "loginId",
            "kind",
            "provider",
            "account",
            "fingerprint",
            "tool",
            "expect",
            "home",
        ],
        &[
            "computer",
            "loginId",
            "kind",
            "provider",
            "account",
            "fingerprint",
            "tool",
            "expect",
        ],
    )?;
    let wanted = identity(args)?;
    if wanted.1 != Kind::ApiKey {
        return Err(refused(REFUSED_KIND));
    }
    let tool = tool_for(args, &wanted.2)?;
    same_computer(args)?;
    let fingerprint = text(args, "fingerprint")?;
    let expect = text(args, "expect")?;
    if !credential::valid_fingerprint(fingerprint)
        || (expect != "absent" && !credential::valid_fingerprint(expect))
    {
        return Err(refused("invalid login request"));
    }
    let (home, ccs) = roots(args)?;
    let file = claim(&ccs, &wanted.2, &wanted.0)?;
    let record = file
        .read()?
        .ok_or_else(|| Failure::new(Cause::ConfirmationInvalid, CHANGED))?;
    if !same(&record.summary, &wanted) {
        return Err(Failure::new(Cause::IdentityMismatch, IDENTITY));
    }
    if record.summary.fingerprint != fingerprint {
        return Err(Failure::new(Cause::ConfirmationInvalid, CHANGED));
    }
    credential::admit_secret(Kind::ApiKey, record.secret()).map_err(refusal)?;
    let written = match tool_key_file::apply(&ccs, &home, tool, record.secret(), expect)? {
        tool_key_file::Applied::Applied => "applied",
        tool_key_file::Applied::Unchanged => "unchanged",
    };
    Ok(json!({
        "ok": true,
        "fingerprint": fingerprint,
        "written": written,
        "os": os(),
    }))
}

fn tool_unapply(args: &Value) -> Result<Value, Failure> {
    keys(
        args,
        &[
            "computer", "loginId", "kind", "provider", "account", "tool", "expect", "home",
        ],
        &[
            "computer", "loginId", "kind", "provider", "account", "tool", "expect",
        ],
    )?;
    let wanted = identity(args)?;
    if wanted.1 != Kind::ApiKey {
        return Err(refused(REFUSED_KIND));
    }
    let tool = tool_for(args, &wanted.2)?;
    same_computer(args)?;
    let expect = text(args, "expect")?;
    if !credential::valid_fingerprint(expect) {
        return Err(refused("invalid login request"));
    }
    let (home, ccs) = roots(args)?;
    let file = claim(&ccs, &wanted.2, &wanted.0)?;
    if let Some(record) = file.read()? {
        if !same(&record.summary, &wanted) {
            return Err(Failure::new(Cause::IdentityMismatch, IDENTITY));
        }
        if record.summary.fingerprint != expect
            && !tool_key_file::written_by_aac(&ccs, tool, expect)?
        {
            return Err(Failure::new(Cause::ConfirmationInvalid, CHANGED));
        }
    }
    let outcome = tool_key_file::unapply(&ccs, &home, tool, expect)?;
    Ok(json!({
        "ok": true,
        "removed": !matches!(outcome, tool_key_file::Unapplied::Absent),
        "restored": matches!(outcome, tool_key_file::Unapplied::Restored),
        "now": tool_row(&home, tool),
        "os": os(),
    }))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const TOKEN: &str = "sk-ant-oat01-TESTONLY-agent-token-0000000000000";
    const OTHER: &str = "sk-ant-oat01-TESTONLY-agent-token-1111111111111";

    fn home() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn key(home: &tempfile::TempDir) -> String {
        credential::computer_key(&home.path().join(".ccs")).unwrap()
    }

    fn put_args(home: &tempfile::TempDir, secret: &str, expect: &str) -> Value {
        json!({"loginId":"0a1b2c3d","kind":"claude-token","provider":"claude",
            "account":"claude:test","secret":secret,"expiresAt":"2027-11-27T00:00:00Z",
            "expect":expect,"home":home.path().to_str().unwrap(),"nowMs":1_795_000_000_000i64,
            "computer":key(home)})
    }

    fn ident(home: &tempfile::TempDir) -> Value {
        json!({"loginId":"0a1b2c3d","kind":"claude-token","provider":"claude",
            "account":"claude:test","home":home.path().to_str().unwrap(),"computer":key(home)})
    }

    #[test]
    fn login_verbs_select_the_dashboard_root() {
        const CHILD: &str = "AAC_L4_LOGIN_ROOT_CHILD";
        const TEST_HOME: &str = "AAC_L4_LOGIN_ROOT_HOME";
        if let Some(case) = std::env::var_os(CHILD) {
            let home = PathBuf::from(std::env::var_os(TEST_HOME).unwrap());
            let inventory_args = if case == "override" {
                json!({"home": home.to_str().unwrap()})
            } else {
                json!({})
            };
            let inventory = run("login-inventory", &inventory_args).unwrap();
            let computer = inventory["computer"]["key"].as_str().unwrap();
            let mut put = json!({"loginId":"0a1b2c3d","kind":"claude-token","provider":"claude",
                "account":"claude:test","secret":TOKEN,"expiresAt":"2027-11-27T00:00:00Z",
                "expect":"absent","nowMs":1_795_000_000_000i64,"computer":computer});
            if case == "override" {
                put["home"] = json!(home.to_str().unwrap());
            }
            run("login-put", &put).unwrap();
            return;
        }

        let exe = std::env::current_exe().unwrap();
        for case in ["direct", "legacy", "override"] {
            let dir = tempfile::tempdir().unwrap();
            let home = dir.path().join("home");
            let legacy = dir.path().join("legacy");
            let direct = dir.path().join("direct");
            let mut command = std::process::Command::new(&exe);
            command
                .arg("logins::tests::login_verbs_select_the_dashboard_root")
                .arg("--exact")
                .env(CHILD, case)
                .env(TEST_HOME, &home)
                .env("HOME", &home)
                .env("USERPROFILE", &home)
                .env_remove("CCS_DIR")
                .env_remove("CCS_HOME");
            match case {
                "direct" => {
                    command.env("CCS_DIR", &direct).env("CCS_HOME", &legacy);
                }
                "legacy" => {
                    command.env("CCS_HOME", &legacy);
                }
                _ => {
                    command.env("CCS_DIR", &direct).env("CCS_HOME", &legacy);
                }
            }
            let output = command.output().unwrap();
            assert!(
                output.status.success(),
                "{case}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("test result: ok. 1 passed"),
                "{case} did not run exactly one test: {}",
                String::from_utf8_lossy(&output.stdout)
            );
            let login = |root: &std::path::Path| root.join("logins").join("claude-0a1b2c3d.json");
            let home_login = login(&home.join(".ccs"));
            let legacy_login = login(&legacy);
            let legacy_ccs_login = login(&legacy.join(".ccs"));
            let direct_login = login(&direct);
            match case {
                "direct" => {
                    assert!(direct_login.exists(), "CCS_DIR is the AAC folder itself");
                    assert!(!legacy_login.exists());
                    assert!(!legacy_ccs_login.exists());
                    assert!(!home_login.exists());
                }
                "legacy" => {
                    assert!(legacy_ccs_login.exists(), "legacy CCS_HOME gains .ccs");
                    assert!(!legacy_login.exists());
                    assert!(!home_login.exists());
                }
                _ => {
                    assert!(home_login.exists(), "the explicit home override still wins");
                    assert!(!direct_login.exists());
                    assert!(!legacy_login.exists());
                    assert!(!legacy_ccs_login.exists());
                }
            }
        }
    }

    #[test]
    fn every_verb_refuses_rotating_sign_ins_by_type() {
        let home = home();
        for kind in credential::ROTATING_KINDS {
            let mut args = put_args(&home, TOKEN, "absent");
            args["kind"] = json!(kind);
            let error = run("login-put", &args).unwrap_err();
            assert_eq!(error.cause, Cause::Refused);
            assert_eq!(error.detail.as_str(), REFUSED_ROTATING, "{kind}");
            let mut args = ident(&home);
            args["kind"] = json!(kind);
            args["fingerprint"] = json!(credential::fingerprint(TOKEN));
            assert_eq!(
                run("login-copy", &args).unwrap_err().detail.as_str(),
                REFUSED_ROTATING
            );
            args.as_object_mut().unwrap().remove("fingerprint");
            args["expect"] = json!(credential::fingerprint(TOKEN));
            assert_eq!(
                run("login-remove", &args).unwrap_err().detail.as_str(),
                REFUSED_ROTATING
            );
        }
        for secret in [
            "sk-ant-ort01-TESTONLY-refresh-0000",
            r#"{"refreshToken":"x"}"#,
        ] {
            let error = run("login-put", &put_args(&home, secret, "absent")).unwrap_err();
            assert_eq!(error.detail.as_str(), REFUSED_ROTATING);
        }
        let mut args = put_args(&home, "zai.TESTONLY.key0000", "absent");
        args["kind"] = json!("api-key");
        args["provider"] = json!("codex");
        assert_eq!(
            run("login-put", &args).unwrap_err().detail.as_str(),
            REFUSED_KIND
        );
        assert!(!home.path().join(".ccs/logins").exists());
    }

    #[test]
    fn own_logins_stay_out_of_login_inventory_and_apply() {
        let home = home();
        let own_dir = home.path().join(".ccs/claude-own-logins/gmail");
        std::fs::create_dir_all(&own_dir).unwrap();
        std::fs::write(
            own_dir.join(".credentials.json"),
            json!({"claudeAiOauth":{"accessToken":"own-access","refreshToken":"own-refresh","expiresAt":9000000000000u64}}).to_string(),
        )
        .unwrap();
        std::fs::write(
            own_dir.join(".claude.json"),
            json!({"oauthAccount":{"emailAddress":"owner@example.test","accountUuid":"11111111-1111-1111-1111-111111111111","organizationUuid":"22222222-2222-2222-2222-222222222222"}}).to_string(),
        )
        .unwrap();
        let inventory = run(
            "login-inventory",
            &json!({"home": home.path().to_str().unwrap()}),
        )
        .unwrap();
        let names: Vec<String> = inventory["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|row| row["name"].as_str().map(str::to_owned))
            .collect();
        assert!(
            !names.iter().any(|name| name == "gmail"),
            "own folder never joins login-inventory: {names:?}"
        );
        assert!(
            inventory["profileFolders"].get("gmail").is_none(),
            "own folder has no profile folder key: {}",
            inventory["profileFolders"]
        );
        run("login-put", &put_args(&home, TOKEN, "absent")).unwrap();
        let fp = credential::fingerprint(TOKEN);
        let err = run("login-apply", &apply_args(&home, "gmail", &fp, "absent")).unwrap_err();
        assert!(
            !own_dir.join("settings.json").exists(),
            "login-apply never writes into the own store: {err:?}"
        );
    }

    #[test]
    fn no_answer_but_copy_carries_the_secret() {
        let home = home();
        let put = run("login-put", &put_args(&home, TOKEN, "absent")).unwrap();
        assert_eq!(put["written"], "created");
        let inventory = run(
            "login-inventory",
            &json!({"home": home.path().to_str().unwrap()}),
        )
        .unwrap();
        assert_eq!(inventory["logins"].as_array().unwrap().len(), 1);
        assert_eq!(
            inventory["logins"][0]["fingerprint"],
            credential::fingerprint(TOKEN)
        );
        for answer in [&put, &inventory] {
            let text = answer.to_string();
            assert!(!text.contains("TESTONLY"), "{text}");
            assert!(!text.contains("sk-ant"), "{text}");
        }
        let mut args = ident(&home);
        args["fingerprint"] = json!(credential::fingerprint(TOKEN));
        let copy = run("login-copy", &args).unwrap();
        assert_eq!(copy["secret"], TOKEN);
        let mut args = ident(&home);
        args["expect"] = json!(credential::fingerprint(TOKEN));
        let removed = run("login-remove", &args).unwrap();
        assert_eq!(removed["removed"], true);
        assert!(!removed.to_string().contains("TESTONLY"));
    }

    #[test]
    fn compare_before_replace_and_identity_guard() {
        let home = home();
        run("login-put", &put_args(&home, TOKEN, "absent")).unwrap();
        run("login-put", &put_args(&home, TOKEN, "absent")).unwrap();
        let error = run("login-put", &put_args(&home, OTHER, "absent")).unwrap_err();
        assert_eq!(error.cause, Cause::ConfirmationInvalid);
        let fp = credential::fingerprint(TOKEN);
        let answer = run("login-put", &put_args(&home, OTHER, &fp)).unwrap();
        assert_eq!(answer["written"], "replaced");
        let error = run("login-put", &put_args(&home, TOKEN, &fp)).unwrap_err();
        assert_eq!(error.cause, Cause::ConfirmationInvalid);
        let mut args = put_args(&home, TOKEN, &credential::fingerprint(OTHER));
        args["account"] = json!("claude:someone-else");
        assert_eq!(
            run("login-put", &args).unwrap_err().cause,
            Cause::IdentityMismatch
        );
        let mut args = ident(&home);
        args["account"] = json!("claude:someone-else");
        args["fingerprint"] = json!(credential::fingerprint(OTHER));
        assert_eq!(
            run("login-copy", &args).unwrap_err().cause,
            Cause::IdentityMismatch
        );
        let mut args = ident(&home);
        args["expect"] = json!(fp);
        assert_eq!(
            run("login-remove", &args).unwrap_err().cause,
            Cause::ConfirmationInvalid
        );
        let mut args = ident(&home);
        args["extra"] = json!("x");
        assert!(run("login-inventory", &args).is_err());
    }

    #[test]
    fn a_failure_never_carries_the_secret() {
        let home = home();
        run("login-put", &put_args(&home, TOKEN, "absent")).unwrap();
        let error = run("login-put", &put_args(&home, OTHER, "absent")).unwrap_err();
        let text = serde_json::to_string(&error).unwrap();
        assert!(!text.contains("TESTONLY"), "{text}");
    }

    #[test]
    fn another_computer_refuses_before_touching_a_file() {
        let intended = home();
        let wrong = home();
        let mut args = put_args(&intended, TOKEN, "absent");
        args["home"] = json!(wrong.path().to_str().unwrap());
        assert_eq!(
            run("login-put", &args).unwrap_err().cause,
            Cause::IdentityMismatch
        );
        assert!(!wrong.path().join(".ccs/logins").exists());
        run("login-put", &put_args(&wrong, TOKEN, "absent")).unwrap();
        for (verb, extra) in [
            (
                "login-copy",
                ("fingerprint", credential::fingerprint(TOKEN)),
            ),
            ("login-remove", ("expect", credential::fingerprint(TOKEN))),
        ] {
            let mut args = ident(&intended);
            args["home"] = json!(wrong.path().to_str().unwrap());
            args[extra.0] = json!(extra.1);
            assert_eq!(
                run(verb, &args).unwrap_err().cause,
                Cause::IdentityMismatch,
                "{verb}"
            );
        }
        assert!(
            wrong
                .path()
                .join(".ccs/logins/claude-0a1b2c3d.json")
                .exists()
        );
        let inventory = run(
            "login-inventory",
            &json!({"home": wrong.path().to_str().unwrap()}),
        )
        .unwrap();
        assert_eq!(inventory["computer"]["key"], key(&wrong));
        assert_ne!(inventory["computer"]["key"], key(&intended));
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_file_is_named_not_hidden() {
        use std::os::unix::fs::PermissionsExt;
        let home = home();
        run("login-put", &put_args(&home, TOKEN, "absent")).unwrap();
        let path = home.path().join(".ccs/logins/claude-0a1b2c3d.json");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let inventory = run(
            "login-inventory",
            &json!({"home": home.path().to_str().unwrap()}),
        )
        .unwrap();
        assert_eq!(inventory["logins"].as_array().unwrap().len(), 0);
        assert_eq!(inventory["unreadable"], json!(["0a1b2c3d"]));
    }

    #[test]
    fn a_repeat_delivery_keeps_the_previous_generation() {
        let home = home();
        run("login-put", &put_args(&home, TOKEN, "absent")).unwrap();
        let mut replacement = put_args(&home, OTHER, &credential::fingerprint(TOKEN));
        replacement["nowMs"] = json!(1_795_000_001_000i64);
        run("login-put", &replacement).unwrap();
        let path = home
            .path()
            .join(".ccs/logins/previous/claude-0a1b2c3d.json");
        let before = std::fs::read(&path).unwrap();
        let mut repeat = put_args(&home, OTHER, &credential::fingerprint(OTHER));
        repeat["nowMs"] = json!(1_795_000_002_000i64);
        let receipt = run("login-put", &repeat).unwrap();
        assert_eq!(receipt["written"], "unchanged");
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn competing_writes_have_one_winner() {
        use std::sync::{Arc, Barrier};
        let home = home();
        run("login-put", &put_args(&home, TOKEN, "absent")).unwrap();
        let expect = credential::fingerprint(TOKEN);
        let one = put_args(&home, OTHER, &expect);
        let two = put_args(
            &home,
            "sk-ant-oat01-TESTONLY-agent-token-2222222222222",
            &expect,
        );
        let gate = Arc::new(Barrier::new(3));
        let (g1, g2) = (gate.clone(), gate.clone());
        let h1 = std::thread::spawn(move || {
            g1.wait();
            run("login-put", &one)
        });
        let h2 = std::thread::spawn(move || {
            g2.wait();
            run("login-put", &two)
        });
        gate.wait();
        let outcomes = [h1.join().unwrap(), h2.join().unwrap()];
        assert_eq!(outcomes.iter().filter(|r| r.is_ok()).count(), 1);
        assert_eq!(
            outcomes
                .iter()
                .filter_map(|r| r.as_ref().err())
                .next()
                .unwrap()
                .cause,
            Cause::ConfirmationInvalid
        );
    }

    #[test]
    fn a_stale_absent_retry_with_another_end_is_refused() {
        let home = home();
        run("login-put", &put_args(&home, TOKEN, "absent")).unwrap();
        let mut second = put_args(&home, OTHER, &credential::fingerprint(TOKEN));
        second["expiresAt"] = json!("2028-11-19T00:00:00Z");
        run("login-put", &second).unwrap();
        let path = home
            .path()
            .join(".ccs/logins/previous/claude-0a1b2c3d.json");
        let before = std::fs::read(&path).unwrap();
        let mut stale = put_args(&home, OTHER, "absent");
        stale["expiresAt"] = Value::Null;
        assert_eq!(
            run("login-put", &stale).unwrap_err().cause,
            Cause::ConfirmationInvalid
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let inventory = run(
            "login-inventory",
            &json!({"home": home.path().to_str().unwrap()}),
        )
        .unwrap();
        assert_eq!(inventory["logins"][0]["expiresAt"], "2028-11-19T00:00:00Z");
        let mut same = put_args(&home, OTHER, "absent");
        same["expiresAt"] = json!("2028-11-19T00:00:00Z");
        assert_eq!(run("login-put", &same).unwrap()["written"], "unchanged");
    }

    #[cfg(unix)]
    #[test]
    fn f1_login_remove_erases_backup_and_inventory_surfaces_previous_copies() {
        use std::os::unix::fs::PermissionsExt;
        let home = home();
        run("login-put", &put_args(&home, TOKEN, "absent")).unwrap();
        run(
            "login-put",
            &put_args(&home, OTHER, &credential::fingerprint(TOKEN)),
        )
        .unwrap();
        let live = home.path().join(".ccs/logins/claude-0a1b2c3d.json");
        let backup = home
            .path()
            .join(".ccs/logins/previous/claude-0a1b2c3d.json");
        assert!(live.exists());
        assert!(backup.exists());

        let inv = run(
            "login-inventory",
            &json!({"home": home.path().to_str().unwrap()}),
        )
        .unwrap();
        assert_eq!(inv["previous"].as_array().unwrap().len(), 1);
        assert_eq!(
            inv["previous"][0]["fingerprint"],
            credential::fingerprint(TOKEN)
        );
        assert!(!inv.to_string().contains("TESTONLY"));

        let mut rm = ident(&home);
        rm["expect"] = json!(credential::fingerprint(OTHER));
        let removed = run("login-remove", &rm).unwrap();
        assert_eq!(removed["removed"], true);
        assert!(!live.exists());
        assert!(!backup.exists());

        let after = run(
            "login-inventory",
            &json!({"home": home.path().to_str().unwrap()}),
        )
        .unwrap();
        assert!(after["logins"].as_array().unwrap().is_empty());
        assert!(after["previous"].as_array().unwrap().is_empty());
        assert!(after["unreadable"].as_array().unwrap().is_empty());

        run("login-put", &put_args(&home, TOKEN, "absent")).unwrap();
        run(
            "login-put",
            &put_args(&home, OTHER, &credential::fingerprint(TOKEN)),
        )
        .unwrap();
        std::fs::remove_file(&live).unwrap();
        let orphaned = run(
            "login-inventory",
            &json!({"home": home.path().to_str().unwrap()}),
        )
        .unwrap();
        assert!(orphaned["logins"].as_array().unwrap().is_empty());
        assert_eq!(orphaned["previous"].as_array().unwrap().len(), 1);
        let mut rm_orphan = ident(&home);
        rm_orphan["expect"] = json!(credential::fingerprint(TOKEN));
        assert_eq!(run("login-remove", &rm_orphan).unwrap()["removed"], true);
        assert!(!backup.exists());

        run("login-put", &put_args(&home, TOKEN, "absent")).unwrap();
        run(
            "login-put",
            &put_args(&home, OTHER, &credential::fingerprint(TOKEN)),
        )
        .unwrap();
        std::fs::set_permissions(&backup, std::fs::Permissions::from_mode(0o644)).unwrap();
        let bad_inv = run(
            "login-inventory",
            &json!({"home": home.path().to_str().unwrap()}),
        )
        .unwrap();
        assert_eq!(bad_inv["unreadable"], json!(["0a1b2c3d"]));
        let mut rm_bad = ident(&home);
        rm_bad["expect"] = json!(credential::fingerprint(OTHER));
        assert_eq!(
            run("login-remove", &rm_bad).unwrap_err().cause,
            Cause::Refused
        );
        assert!(live.exists());
        assert!(backup.exists());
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

    fn apply_args(home: &tempfile::TempDir, profile: &str, fp: &str, expect: &str) -> Value {
        json!({
            "loginId": "0a1b2c3d",
            "kind": "claude-token",
            "provider": "claude",
            "account": "claude:test",
            "fingerprint": fp,
            "profile": profile,
            "expect": expect,
            "home": home.path().to_str().unwrap(),
            "computer": key(home),
        })
    }

    fn unapply_args(home: &tempfile::TempDir, profile: &str, expect: &str) -> Value {
        json!({
            "loginId": "0a1b2c3d",
            "kind": "claude-token",
            "provider": "claude",
            "account": "claude:test",
            "profile": profile,
            "expect": expect,
            "home": home.path().to_str().unwrap(),
            "computer": key(home),
        })
    }

    #[test]
    fn login_apply_and_unapply_write_only_token_and_preserve_settings() {
        let home = home();
        let profile = home.path().join(".claude-t3/work");
        std::fs::create_dir_all(&profile).unwrap();
        let settings = profile.join("settings.json");
        write_0600(&settings, br#"{"theme":"dark","env":{"KEEP":"yes"}}"#);
        run("login-put", &put_args(&home, TOKEN, "absent")).unwrap();
        let fp = credential::fingerprint(TOKEN);

        let inv = run(
            "login-inventory",
            &json!({"home": home.path().to_str().unwrap()}),
        )
        .unwrap();
        assert_eq!(
            inv["profiles"],
            json!([{"name": "work", "state": "absent"}])
        );

        let applied = run("login-apply", &apply_args(&home, "work", &fp, "absent")).unwrap();
        assert_eq!(applied["ok"], true);
        assert_eq!(applied["written"], "applied");
        assert_eq!(applied["fingerprint"], fp);
        assert_eq!(applied["hasSignin"], false);
        assert!(!applied.to_string().contains("TESTONLY"));
        assert!(!applied.to_string().contains("sk-ant"));

        let parsed: Value = serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
        assert_eq!(parsed["theme"], "dark");
        assert_eq!(parsed["env"]["KEEP"], "yes");
        assert_eq!(parsed["env"]["CLAUDE_CODE_OAUTH_TOKEN"], TOKEN);

        let inv_after = run(
            "login-inventory",
            &json!({"home": home.path().to_str().unwrap()}),
        )
        .unwrap();
        assert_eq!(
            inv_after["profiles"],
            json!([{"name": "work", "state": "token", "fingerprint": fp}])
        );
        assert!(!inv_after.to_string().contains("TESTONLY"));

        let creds = profile.join(".credentials.json");
        write_0600(&creds, br#"{"claudeAiOauth":{}}"#);
        let repeat = run("login-apply", &apply_args(&home, "work", &fp, &fp)).unwrap();
        assert_eq!(repeat["written"], "unchanged");
        assert_eq!(repeat["hasSignin"], true);
        assert!(creds.exists());

        let removed = run("login-unapply", &unapply_args(&home, "work", &fp)).unwrap();
        assert_eq!(removed["ok"], true);
        assert_eq!(removed["removed"], true);
        assert!(!removed.to_string().contains("TESTONLY"));

        let after: Value = serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
        assert_eq!(after["theme"], "dark");
        assert_eq!(after["env"]["KEEP"], "yes");
        assert!(after["env"].get("CLAUDE_CODE_OAUTH_TOKEN").is_none());

        let again = run("login-unapply", &unapply_args(&home, "work", &fp)).unwrap();
        assert_eq!(again["removed"], false);
    }

    #[test]
    fn login_apply_refuses_foreign_token_and_unapply_leaves_different_token_alone() {
        let home = home();
        let profile = home.path().join(".claude-t3/work");
        std::fs::create_dir_all(&profile).unwrap();
        let settings = profile.join("settings.json");
        write_0600(
            &settings,
            &serde_json::to_vec(&json!({"env": {"CLAUDE_CODE_OAUTH_TOKEN": OTHER}, "keep": 1}))
                .unwrap(),
        );
        run("login-put", &put_args(&home, TOKEN, "absent")).unwrap();
        let fp = credential::fingerprint(TOKEN);

        let err = run("login-apply", &apply_args(&home, "work", &fp, "absent")).unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);
        assert!(!serde_json::to_string(&err).unwrap().contains("TESTONLY"));

        let err = run("login-unapply", &unapply_args(&home, "work", &fp)).unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);

        let after: Value = serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap();
        assert_eq!(after["env"]["CLAUDE_CODE_OAUTH_TOKEN"], OTHER);
        assert_eq!(after["keep"], 1);
    }

    #[cfg(unix)]
    #[test]
    fn login_apply_refuses_symlinked_and_group_readable_settings() {
        use std::os::unix::fs::PermissionsExt;
        let home = home();
        let profile = home.path().join(".claude-t3/work");
        std::fs::create_dir_all(&profile).unwrap();
        run("login-put", &put_args(&home, TOKEN, "absent")).unwrap();
        let fp = credential::fingerprint(TOKEN);
        let settings = profile.join("settings.json");

        let target = home.path().join("outside.json");
        write_0600(&target, b"{}");
        std::os::unix::fs::symlink(&target, &settings).unwrap();
        let inv = run(
            "login-inventory",
            &json!({"home": home.path().to_str().unwrap()}),
        )
        .unwrap();
        assert_eq!(
            inv["profiles"],
            json!([{"name": "work", "state": "unreadable"}])
        );
        let err = run("login-apply", &apply_args(&home, "work", &fp, "absent")).unwrap_err();
        assert_eq!(err.cause, Cause::PermissionDenied);
        assert_eq!(std::fs::read(&target).unwrap(), b"{}");
        std::fs::remove_file(&settings).unwrap();

        std::fs::write(&settings, b"{}").unwrap();
        std::fs::set_permissions(&settings, std::fs::Permissions::from_mode(0o644)).unwrap();
        let inv = run(
            "login-inventory",
            &json!({"home": home.path().to_str().unwrap()}),
        )
        .unwrap();
        assert_eq!(
            inv["profiles"],
            json!([{"name": "work", "state": "unreadable"}])
        );
        let err = run("login-apply", &apply_args(&home, "work", &fp, "absent")).unwrap_err();
        assert_eq!(err.cause, Cause::PermissionDenied);
        assert_eq!(
            std::fs::symlink_metadata(&settings)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o644
        );
    }

    #[test]
    fn login_apply_and_unapply_enforce_kind_computer_and_profile_rules() {
        let dir = home();
        let other = home();
        let profile = dir.path().join(".claude-t3/work");
        std::fs::create_dir_all(&profile).unwrap();
        run("login-put", &put_args(&dir, TOKEN, "absent")).unwrap();
        let fp = credential::fingerprint(TOKEN);

        for kind in credential::ROTATING_KINDS {
            let mut a = apply_args(&dir, "work", &fp, "absent");
            a["kind"] = json!(kind);
            assert_eq!(
                run("login-apply", &a).unwrap_err().detail.as_str(),
                REFUSED_ROTATING
            );
            let mut u = unapply_args(&dir, "work", &fp);
            u["kind"] = json!(kind);
            assert_eq!(
                run("login-unapply", &u).unwrap_err().detail.as_str(),
                REFUSED_ROTATING
            );
        }

        let mut api = apply_args(&dir, "work", &fp, "absent");
        api["kind"] = json!("api-key");
        api["provider"] = json!("zai");
        assert_eq!(
            run("login-apply", &api).unwrap_err().detail.as_str(),
            REFUSED_KIND
        );

        let mut wrong_computer = apply_args(&dir, "work", &fp, "absent");
        wrong_computer["computer"] = json!(key(&other));
        assert_eq!(
            run("login-apply", &wrong_computer).unwrap_err().cause,
            Cause::IdentityMismatch
        );

        let unknown = apply_args(&dir, "nonexistent", &fp, "absent");
        assert_eq!(
            run("login-apply", &unknown).unwrap_err().cause,
            Cause::Refused
        );

        let traversal = apply_args(&dir, "../escape", &fp, "absent");
        assert_eq!(
            run("login-apply", &traversal).unwrap_err().cause,
            Cause::Refused
        );

        let missing_default = dir.path().join(".claude");
        assert!(!missing_default.exists());
        let default_req = apply_args(&dir, "default", &fp, "absent");
        assert_eq!(
            run("login-apply", &default_req).unwrap_err().cause,
            Cause::Refused
        );
        assert!(!missing_default.exists());
    }
    const MISTRAL_KEY: &str = "TESTONLYagentmistralkey0000000000";
    const MISTRAL_OTHER: &str = "TESTONLYagentmistralkey1111111111";

    fn key_put_args(home: &tempfile::TempDir, provider: &str, secret: &str) -> Value {
        json!({"loginId":"5e6f7a8b","kind":"api-key","provider":provider,
            "account":format!("{provider}:test"),"secret":secret,"expiresAt":null,
            "expect":"absent","home":home.path().to_str().unwrap(),"nowMs":1_795_000_000_000i64,
            "computer":key(home)})
    }

    fn tool_args(
        home: &tempfile::TempDir,
        provider: &str,
        fp: Option<&str>,
        expect: &str,
    ) -> Value {
        let mut args = json!({"loginId":"5e6f7a8b","kind":"api-key","provider":provider,
            "account":format!("{provider}:test"),"tool":"mistral-vibe","expect":expect,
            "home":home.path().to_str().unwrap(),"computer":key(home)});
        if let Some(fp) = fp {
            args["fingerprint"] = json!(fp);
        }
        args
    }

    fn vibe_env(home: &tempfile::TempDir) -> std::path::PathBuf {
        let folder = home.path().join(".vibe");
        std::fs::create_dir_all(&folder).unwrap();
        folder.join(".env")
    }

    fn tools(home: &tempfile::TempDir) -> Value {
        run(
            "login-inventory",
            &json!({"home": home.path().to_str().unwrap()}),
        )
        .unwrap()["tools"]
            .clone()
    }

    #[test]
    fn login_tool_apply_writes_the_key_line_and_unapply_puts_back_what_was_there() {
        let home = home();
        assert_eq!(
            tools(&home),
            json!([{"tool": "mistral-vibe", "state": "not-installed"}])
        );
        let env = vibe_env(&home);
        let before =
            format!("# mine\nVIBE_ACTIVE_MODEL=devstral\nMISTRAL_API_KEY='{MISTRAL_OTHER}'\n");
        write_0600(&env, before.as_bytes());
        run("login-put", &key_put_args(&home, "mistral", MISTRAL_KEY)).unwrap();
        let fp = credential::fingerprint(MISTRAL_KEY);
        let other = credential::fingerprint(MISTRAL_OTHER);
        assert_eq!(
            tools(&home),
            json!([{"tool": "mistral-vibe", "state": "key", "fingerprint": other}])
        );

        let err = run(
            "login-apply",
            &tool_args(&home, "mistral", Some(&fp), "absent"),
        )
        .unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);
        assert_eq!(std::fs::read_to_string(&env).unwrap(), before);

        let applied = run(
            "login-apply",
            &tool_args(&home, "mistral", Some(&fp), &other),
        )
        .unwrap();
        assert_eq!(applied["ok"], true);
        assert_eq!(applied["written"], "applied");
        assert_eq!(applied["fingerprint"], fp);
        assert!(!applied.to_string().contains("TESTONLY"));
        assert_eq!(
            std::fs::read_to_string(&env).unwrap(),
            format!("# mine\nVIBE_ACTIVE_MODEL=devstral\nMISTRAL_API_KEY='{MISTRAL_KEY}'\n")
        );
        let listed = tools(&home);
        assert_eq!(
            listed,
            json!([{"tool": "mistral-vibe", "state": "key", "fingerprint": fp}])
        );
        assert!(!listed.to_string().contains("TESTONLY"));

        let again = run("login-apply", &tool_args(&home, "mistral", Some(&fp), &fp)).unwrap();
        assert_eq!(again["written"], "unchanged");

        let err = run("login-unapply", &tool_args(&home, "mistral", None, &other)).unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);

        let removed = run("login-unapply", &tool_args(&home, "mistral", None, &fp)).unwrap();
        assert_eq!(removed["ok"], true);
        assert_eq!(removed["removed"], true);
        assert_eq!(removed["restored"], true);
        assert_eq!(
            removed["now"],
            json!({"tool": "mistral-vibe", "state": "key", "fingerprint": other})
        );
        assert!(!removed.to_string().contains("TESTONLY"));
        assert_eq!(std::fs::read_to_string(&env).unwrap(), before);
    }

    #[test]
    fn login_tool_apply_needs_an_api_key_of_the_tool_provider_on_this_computer() {
        let home = home();
        let env = vibe_env(&home);
        write_0600(&env, b"A=1\n");
        run("login-put", &put_args(&home, TOKEN, "absent")).unwrap();
        let mut claude = ident(&home);
        claude["fingerprint"] = json!(credential::fingerprint(TOKEN));
        claude["tool"] = json!("mistral-vibe");
        claude["expect"] = json!("absent");
        let err = run("login-apply", &claude).unwrap_err();
        assert_eq!(err.cause, Cause::Refused);

        run("login-put", &key_put_args(&home, "zai", MISTRAL_KEY)).unwrap();
        let fp = credential::fingerprint(MISTRAL_KEY);
        let err = run("login-apply", &tool_args(&home, "zai", Some(&fp), "absent")).unwrap_err();
        assert_eq!(err.cause, Cause::Refused);

        run("login-put", &key_put_args(&home, "mistral", MISTRAL_KEY)).unwrap();
        let mut other_computer = tool_args(&home, "mistral", Some(&fp), "absent");
        other_computer["computer"] = json!("0".repeat(32));
        assert!(run("login-apply", &other_computer).is_err());

        let mut unknown = tool_args(&home, "mistral", Some(&fp), "absent");
        unknown["tool"] = json!("opencode");
        assert_eq!(
            run("login-apply", &unknown).unwrap_err().cause,
            Cause::Refused
        );

        let stale = credential::fingerprint(MISTRAL_OTHER);
        let err = run(
            "login-apply",
            &tool_args(&home, "mistral", Some(&stale), "absent"),
        )
        .unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);
        assert_eq!(std::fs::read(&env).unwrap(), b"A=1\n");
    }

    #[test]
    fn login_tool_apply_refuses_where_the_tool_is_not_set_up() {
        let home = home();
        run("login-put", &key_put_args(&home, "mistral", MISTRAL_KEY)).unwrap();
        let fp = credential::fingerprint(MISTRAL_KEY);
        let err = run(
            "login-apply",
            &tool_args(&home, "mistral", Some(&fp), "absent"),
        )
        .unwrap_err();
        assert_eq!(err.cause, Cause::NotInstalled);
        assert!(!home.path().join(".vibe").exists());
        let gone = run("login-unapply", &tool_args(&home, "mistral", None, &fp)).unwrap();
        assert_eq!(gone["removed"], false);
    }

    #[test]
    fn login_unapply_returns_absent_when_profile_folder_was_deleted() {
        let home = home();
        let profile = home.path().join(".claude-t3").join("work");
        std::fs::create_dir_all(&profile).unwrap();
        let settings = profile.join("settings.json");
        write_0600(&settings, br#"{"theme":"dark"}"#);
        run("login-put", &put_args(&home, TOKEN, "absent")).unwrap();
        let fp = credential::fingerprint(TOKEN);
        let applied = run("login-apply", &apply_args(&home, "work", &fp, "absent")).unwrap();
        assert_eq!(applied["written"], "applied");
        std::fs::remove_dir_all(&profile).unwrap();

        let gone = run("login-unapply", &unapply_args(&home, "work", &fp)).unwrap();
        assert_eq!(gone["ok"], true);
        assert_eq!(gone["removed"], false);
    }

    #[test]
    fn r73_m3_login_put_verifies_backup_identity_and_fingerprint_under_lease() {
        const THIRD: &str = "sk-ant-oat01-TESTONLY-agent-token-2222222222222";
        let home = home();
        let fp_token = credential::fingerprint(TOKEN);
        let fp_other = credential::fingerprint(OTHER);
        let fp_third = credential::fingerprint(THIRD);
        let live = home.path().join(".ccs/logins/claude-0a1b2c3d.json");
        let backup = home
            .path()
            .join(".ccs/logins/previous/claude-0a1b2c3d.json");
        let backup_aside = home.path().join("saved-backup.json");

        run("login-put", &put_args(&home, TOKEN, "absent")).unwrap();
        run("login-put", &put_args(&home, OTHER, &fp_token)).unwrap();
        std::fs::remove_file(&live).unwrap();
        assert!(!live.exists() && backup.exists());

        let mut bad_expect = put_args(&home, THIRD, &fp_token);
        bad_expect["expectBackup"] = json!(fp_token);
        assert_eq!(
            run("login-put", &bad_expect).unwrap_err().cause,
            Cause::Refused
        );

        let mut bad_fp = put_args(&home, THIRD, "absent");
        bad_fp["expectBackup"] = json!("not-a-fingerprint");
        assert_eq!(run("login-put", &bad_fp).unwrap_err().cause, Cause::Refused);

        let mut wrong_fp = put_args(&home, THIRD, "absent");
        wrong_fp["expectBackup"] = json!(fp_other);
        let err = run("login-put", &wrong_fp).unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);
        assert!(
            err.detail.as_str().contains("backup"),
            "{}",
            err.detail.as_str()
        );
        assert!(!live.exists());

        let mut wrong_acct = put_args(&home, THIRD, "absent");
        wrong_acct["account"] = json!("claude:someone-else");
        wrong_acct["expectBackup"] = json!(fp_token);
        let err = run("login-put", &wrong_acct).unwrap_err();
        assert_eq!(err.cause, Cause::IdentityMismatch);
        assert!(!live.exists());

        std::fs::rename(&backup, &backup_aside).unwrap();
        let mut missing_backup = put_args(&home, THIRD, "absent");
        missing_backup["expectBackup"] = json!(fp_token);
        let err = run("login-put", &missing_backup).unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);
        assert!(!live.exists());
        std::fs::rename(&backup_aside, &backup).unwrap();

        run("login-put", &put_args(&home, OTHER, "absent")).unwrap();
        let mut live_appeared = put_args(&home, THIRD, "absent");
        live_appeared["expectBackup"] = json!(fp_token);
        let err = run("login-put", &live_appeared).unwrap_err();
        assert_eq!(err.cause, Cause::ConfirmationInvalid);
        std::fs::remove_file(&live).unwrap();

        let mut ok_args = put_args(&home, THIRD, "absent");
        ok_args["expectBackup"] = json!(fp_token);
        let answer = run("login-put", &ok_args).unwrap();
        assert_eq!(answer["ok"], true);
        assert_eq!(answer["written"], "created");
        assert_eq!(answer["fingerprint"], fp_third);
        assert!(live.exists());
    }

    #[test]
    fn r74_login_inventory_and_apply_emit_ignorable_folder_keys_and_guard_folder_drift() {
        let home = home();
        let profile = home.path().join(".claude-t3").join("work");
        std::fs::create_dir_all(&profile).unwrap();
        let expected_folder = claude_profile_settings::folder_key(&profile);
        let other_folder =
            claude_profile_settings::folder_key(&home.path().join(".ccs/instances/work"));
        assert_ne!(expected_folder, other_folder);

        let inv = run(
            "login-inventory",
            &json!({"home": home.path().to_str().unwrap()}),
        )
        .unwrap();
        assert_eq!(inv["profileFolders"]["work"], expected_folder);
        let profiles = inv["profiles"].as_array().unwrap();
        for item in profiles {
            let obj = item.as_object().unwrap();
            assert!(
                obj.keys()
                    .all(|k| matches!(k.as_str(), "name" | "state" | "fingerprint")),
                "{obj:?}"
            );
        }

        run("login-put", &put_args(&home, TOKEN, "absent")).unwrap();
        let fp = credential::fingerprint(TOKEN);

        let mut wrong_apply = apply_args(&home, "work", &fp, "absent");
        wrong_apply["folder"] = json!(other_folder);
        assert_eq!(
            run("login-apply", &wrong_apply).unwrap_err().cause,
            Cause::ConfirmationInvalid
        );
        assert!(!profile.join("settings.json").exists());

        let mut ok_apply = apply_args(&home, "work", &fp, "absent");
        ok_apply["folder"] = json!(expected_folder);
        let applied = run("login-apply", &ok_apply).unwrap();
        assert_eq!(applied["ok"], true);
        assert_eq!(applied["written"], "applied");
        assert_eq!(applied["folder"], expected_folder);

        let mut wrong_unapply = unapply_args(&home, "work", &fp);
        wrong_unapply["folder"] = json!(other_folder);
        assert_eq!(
            run("login-unapply", &wrong_unapply).unwrap_err().cause,
            Cause::ConfirmationInvalid
        );
        assert!(profile.join("settings.json").exists());

        let mut ok_unapply = unapply_args(&home, "work", &fp);
        ok_unapply["folder"] = json!(expected_folder);
        let unapplied = run("login-unapply", &ok_unapply).unwrap();
        assert_eq!(unapplied["ok"], true);
        assert_eq!(unapplied["removed"], true);
        assert_eq!(unapplied["folder"], expected_folder);
        assert!(!profile.join("settings.json").exists());
    }
}
