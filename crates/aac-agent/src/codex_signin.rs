use crate::{
    codex_reset::installed_codex,
    failover::{
        SignInHome, WhatAHomeHolds, aac_may_write_here, codex_login_file, codex_sign_in_home,
        the_home_a_page_named_while_it_still_offers_that_account, what_a_home_holds,
        what_the_file_holds,
    },
};
use aac_core::{
    Cause, Failure, UtcMs,
    signin::{ErrorCode, valid_job_id},
};
use aac_files::{
    profile_staging::{self, SignInTool},
    profile_writes,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;

const SIGN_IN_SCRIPT: &str = "\
trap 'rm -rf -- \"$1\"; exit 143' HUP INT TERM
CODEX_HOME=\"$1\" PATH=\"${2%/*}:$PATH\" TERM=dumb NO_COLOR=1 \"$2\" -c 'cli_auth_credentials_store=\"file\"' login --device-auth
status=$?
[ \"$status\" -eq 0 ] || rm -rf -- \"$1\"
exit \"$status\"";

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Prepare,
    Install,
    Discard,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Args {
    action: Action,
    job_id: String,
    identity: String,
    email: String,
    home_key: Option<String>,
    home_dir: Option<PathBuf>,
    ccs_dir: Option<PathBuf>,
    /// Set only when another Codex account of this computer has the same address: a name then
    /// cannot tell the two apart.
    shares_the_address: Option<bool>,
}

struct SignIn {
    job: String,
    identity: String,
    email: String,
    home_key: Option<String>,
    shares_the_address: bool,
    home: PathBuf,
    ccs: PathBuf,
}

fn invalid() -> Failure {
    Failure::new(Cause::Refused, "invalid Codex sign-in request")
}

fn refused(code: ErrorCode) -> Value {
    json!({"status": "refused", "code": code.word()})
}

pub(crate) fn run(args: &Value) -> Result<Value, Failure> {
    let args = Args::deserialize(args).map_err(|_| invalid())?;
    let home = args
        .home_dir
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .filter(|path| path.is_absolute())
        .ok_or_else(invalid)?;
    let ccs = args.ccs_dir.unwrap_or_else(|| home.join(".ccs"));
    let lower_hex = args
        .identity
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !valid_job_id(&args.job_id) || args.identity.len() != 64 || !lower_hex || !ccs.is_absolute()
    {
        return Err(invalid());
    }
    let signin = SignIn {
        job: args.job_id,
        identity: args.identity,
        email: args.email,
        home_key: args.home_key,
        shares_the_address: args.shares_the_address == Some(true),
        home,
        ccs,
    };
    match args.action {
        Action::Prepare => signin.prepare(),
        Action::Install => {
            let answer = signin.install();
            let _ = signin.discard();
            Ok(answer)
        }
        Action::Discard => {
            signin.discard()?;
            Ok(json!({"status": "ok"}))
        }
    }
}

impl SignIn {
    fn target(&self) -> Result<PathBuf, ErrorCode> {
        if let Some(key) = self.home_key.as_deref() {
            return the_home_a_page_named_while_it_still_offers_that_account(
                &self.home,
                &self.ccs,
                key,
                &self.identity,
            )
            .ok_or(ErrorCode::InstanceMissing);
        }
        match codex_sign_in_home(
            &self.home,
            &self.ccs,
            &self.identity,
            &self.email,
            self.shares_the_address,
        ) {
            SignInHome::Found(folder) => Ok(folder),
            SignInHome::Unknown => Err(ErrorCode::InstanceMissing),
            SignInHome::Unreadable => Err(ErrorCode::LoginsUnreadable),
        }
    }

    fn discard(&self) -> Result<(), Failure> {
        profile_staging::discard_signin(&self.ccs, SignInTool::Codex, &self.identity, &self.job)?;
        Ok(())
    }

    fn prepare(&self) -> Result<Value, Failure> {
        profile_staging::sweep_signins(
            &self.ccs,
            SignInTool::Codex,
            Some(&self.identity),
            UtcMs::now()?.get(),
        )?;
        match self.target() {
            Ok(folder) => {
                if !aac_may_write_here(&what_a_home_holds(&folder, &self.ccs), Some(&self.identity))
                {
                    return Ok(refused(ErrorCode::InstanceMissing));
                }
            }
            Err(code) => return Ok(refused(code)),
        }
        let path = std::env::var_os("PATH");
        let Some(codex) = installed_codex(&self.home, path.as_deref()) else {
            return Ok(refused(ErrorCode::CodexMissing));
        };
        let staging = profile_staging::prepare_signin(
            &self.ccs,
            SignInTool::Codex,
            &self.identity,
            &self.job,
        )?;
        let (Some(staging), Some(codex)) = (staging.to_str(), codex.to_str()) else {
            self.discard()?;
            return Ok(refused(ErrorCode::WriteFailed));
        };
        Ok(json!({
            "status": "ok",
            "argv": ["/bin/sh", "-c", SIGN_IN_SCRIPT, "sh", staging, codex],
        }))
    }

    fn install(&self) -> Value {
        let staged =
            profile_staging::signin_path(&self.ccs, SignInTool::Codex, &self.identity, &self.job)
                .ok()
                .and_then(|folder| {
                    aac_files::read_bounded(
                        &folder.join("auth.json"),
                        profile_writes::MAX_PROFILE_BYTES,
                    )
                    .ok()
                });
        let Some(staged) = staged else {
            return refused(ErrorCode::UnexpectedOutput);
        };
        let Some(login) = codex_login_file(&staged).filter(|login| login.renewable) else {
            return refused(ErrorCode::UnexpectedOutput);
        };
        if login.identity != self.identity {
            return refused(ErrorCode::IdentityMismatch);
        }
        let target = match self.target() {
            Ok(folder) => folder,
            Err(code) => return refused(code),
        };
        let replaced = profile_writes::replace_codex_login(&target, |current| {
            let holds = what_the_file_holds(current);
            if !aac_may_write_here(&holds, Some(&self.identity)) {
                return None;
            }
            match (current, &holds) {
                (Some(current), WhatAHomeHolds::Held(_)) => {
                    with_saved_accounts(staged.clone(), current)
                }
                _ => Some(staged.clone()),
            }
        });
        match replaced {
            Ok(true) => json!({"status": "ok", "email": login.email, "plan": login.plan}),
            Ok(false) => refused(ErrorCode::InstanceMissing),
            Err(_) => refused(ErrorCode::WriteFailed),
        }
    }
}

fn with_saved_accounts(staged: Vec<u8>, current: &[u8]) -> Option<Vec<u8>> {
    let current: Value = serde_json::from_slice(current).ok()?;
    let Some(others) = current.get("other_sessions") else {
        return Some(staged);
    };
    let mut login: Value = serde_json::from_slice(&staged).ok()?;
    login
        .as_object_mut()?
        .insert("other_sessions".into(), others.clone());
    serde_json::to_vec_pretty(&login).ok()
}

#[cfg(all(test, unix))]
mod tests {
    use super::SIGN_IN_SCRIPT;
    use crate::signin_session::process::relay_argv;
    use aac_core::signin::{MAX_COMMAND_ARGUMENT_BYTES, command_argument};

    #[test]
    fn the_longest_relayed_sign_in_line_is_one_allowed_argument() {
        let longest_path = format!("/{}", "a".repeat(4095));
        let argv = [
            "/bin/sh",
            "-c",
            SIGN_IN_SCRIPT,
            "sh",
            &longest_path,
            &longest_path,
        ]
        .map(str::to_owned)
        .to_vec();
        let line = relay_argv(true, argv)
            .iter()
            .map(|word| format!("'{}'", word.replace('\'', "'\\''")))
            .collect::<Vec<_>>()
            .join(" ");
        assert!(command_argument(&line), "{}", line.len());
        assert!(
            line.len() + 2048 < MAX_COMMAND_ARGUMENT_BYTES,
            "{} of {MAX_COMMAND_ARGUMENT_BYTES}",
            line.len()
        );
    }
}
