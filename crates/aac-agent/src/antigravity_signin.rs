use crate::{
    antigravity_profile,
    failover_special::{
        SpecialEnv, antigravity_native_is_of, antigravity_registry,
        t3::{self, Account},
    },
};
use aac_core::{
    Cause, Failure, UtcMs, sha256_hex,
    signin::{ErrorCode, valid_job_id},
};
use aac_files::{
    profile_staging::{self, SignInTool},
    profile_writes::{self, AntigravityMaintenanceLease},
    read,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SIGN_IN_SCRIPT: &str = "\
trap 'rm -rf -- \"$1\"; exit 143' HUP INT TERM
HOME=\"$1\" XDG_CONFIG_HOME=\"$1/.config\" XDG_DATA_HOME=\"$1/.local/share\" \
XDG_CACHE_HOME=\"$1/.cache\" XDG_STATE_HOME=\"$1/.local/state\" XDG_RUNTIME_DIR=\"$1\" \
DBUS_SESSION_BUS_ADDRESS=\"unix:path=$1/no-bus\" BROWSER=/bin/true \
AGY_CLI_FORCE_FILE_TOKEN_STORAGE=true AGY_UNIFIED_LOGIN=false AGY_CLI_DISABLE_AUTO_UPDATE=true \
TERM=dumb NO_COLOR=1 \"$2\" login --no-browser
status=$?
[ \"$status\" -eq 0 ] || rm -rf -- \"$1\"
exit \"$status\"";

const STAGED_TOKEN: &str = ".gemini/antigravity-cli/antigravity-oauth-token";
const NATIVE_FOLDER: &str = ".gemini/antigravity-cli";
const TOKEN_NAME: &str = "antigravity-oauth-token";
const TOKEN_CAP: u64 = 16_384;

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
    account: String,
    identity: Option<String>,
    home_dir: Option<PathBuf>,
    ccs_dir: Option<PathBuf>,
}

#[derive(Clone)]
struct SignIn {
    job: String,
    account: String,
    identity: Option<String>,
    home: PathBuf,
    ccs: PathBuf,
}

fn invalid() -> Failure {
    Failure::new(Cause::Refused, "invalid Antigravity sign-in request")
}

fn refused(code: ErrorCode) -> Value {
    json!({"status": "refused", "code": code.word()})
}

fn digest(word: &str) -> bool {
    word.len() == 64
        && word
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) async fn run(args: &Value) -> Result<Value, Failure> {
    run_with(args, &SpecialEnv::default()).await
}

async fn run_with(args: &Value, env: &SpecialEnv<'_>) -> Result<Value, Failure> {
    let args = Args::deserialize(args).map_err(|_| invalid())?;
    let home = args
        .home_dir
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .filter(|path| path.is_absolute())
        .ok_or_else(invalid)?;
    let ccs = args.ccs_dir.unwrap_or_else(|| home.join(".ccs"));
    if !valid_job_id(&args.job_id)
        || !digest(&args.account)
        || !args.identity.as_deref().is_none_or(digest)
        || !ccs.is_absolute()
    {
        return Err(invalid());
    }
    let signin = SignIn {
        job: args.job_id,
        account: args.account,
        identity: args.identity,
        home,
        ccs,
    };
    match args.action {
        Action::Prepare => signin.prepare(),
        Action::Install => {
            let answer = signin.install(env).await;
            signin.discard()?;
            Ok(answer.unwrap_or_else(refused))
        }
        Action::Discard => {
            signin.discard()?;
            Ok(json!({"status": "ok"}))
        }
    }
}

impl SignIn {
    fn discard(&self) -> Result<(), Failure> {
        profile_staging::discard_signin(
            &self.ccs,
            SignInTool::Antigravity,
            &self.account,
            &self.job,
        )?;
        Ok(())
    }

    fn prepare(&self) -> Result<Value, Failure> {
        profile_staging::sweep_signins(
            &self.ccs,
            SignInTool::Antigravity,
            Some(&self.account),
            UtcMs::now()?.get(),
        )?;
        let agy = crate::agy_usage::agy_binary(&self.home, None)
            .filter(|path| crate::agy_usage::validate_agy_binary(path));
        let Some(agy) = agy else {
            return Ok(refused(ErrorCode::AgyMissing));
        };
        if let Some(identity) = &self.identity
            && t3::folders_of(&self.home, "", identity).is_none()
        {
            return Ok(refused(ErrorCode::AgyLoginsUnreadable));
        }
        let staging = profile_staging::prepare_signin(
            &self.ccs,
            SignInTool::Antigravity,
            &self.account,
            &self.job,
        )?;
        let (Some(staging), Some(agy)) = (staging.to_str(), agy.to_str()) else {
            self.discard()?;
            return Ok(refused(ErrorCode::WriteFailed));
        };
        Ok(json!({
            "status": "ok",
            "argv": ["/bin/sh", "-c", SIGN_IN_SCRIPT, "sh", staging, agy],
        }))
    }

    fn staged(&self) -> Option<Vec<u8>> {
        let file = profile_staging::signin_path(
            &self.ccs,
            SignInTool::Antigravity,
            &self.account,
            &self.job,
        )
        .ok()?
        .join(STAGED_TOKEN);
        let policy = read::ReadPolicy::capped(TOKEN_CAP)
            .mode(read::Mode::Private)
            .owner(read::Owner::Mine)
            .ancestors(read::Ancestors::NoLinkBelow(&self.ccs));
        match read::read(&file, &policy) {
            read::Read::Bytes(bytes, _) => Some(bytes),
            _ => None,
        }
    }

    async fn install(&self, env: &SpecialEnv<'_>) -> Result<Value, ErrorCode> {
        let staged = self.staged().ok_or(ErrorCode::UnexpectedOutput)?;
        let credential = serde_json::from_slice(&staged)
            .ok()
            .and_then(|value| t3::agy_token(&value))
            .ok_or(ErrorCode::UnexpectedOutput)?;
        let account = t3::account_of(&self.home, env, &staged)
            .await
            .ok_or(ErrorCode::AccountUnconfirmed)?;
        if self
            .identity
            .as_ref()
            .is_some_and(|wanted| *wanted != account.identity)
        {
            return Err(ErrorCode::IdentityMismatch);
        }
        let identity = json!({
            "email": account.email,
            "subject": account.subject,
            "verifiedAt": account.verified_at,
            "source": "provider-userinfo",
        });
        let live_updated = match &self.identity {
            None => true,
            Some(_) => {
                let signin = self.clone();
                let credential = credential.clone().into_bytes();
                let identity = identity.clone();
                tokio::task::spawn_blocking(move || {
                    signin.replace(&account, &identity, &staged, &credential)
                })
                .await
                .map_err(|_| ErrorCode::WriteFailed)??
            }
        };
        Ok(json!({
            "status": "ok",
            "email": identity["email"],
            "subject": identity["subject"],
            "verifiedAt": identity["verifiedAt"],
            "credential": STANDARD.encode(credential),
            "liveUpdated": live_updated,
        }))
    }

    /// Puts the new sign-in in place of the login this computer's reading shows for the account,
    /// and of the live login of the same account. Everything is looked up before anything is
    /// written. `Ok(false)`: the first was replaced and the live login could not be.
    fn replace(
        &self,
        account: &Account,
        identity: &Value,
        staged: &[u8],
        credential: &[u8],
    ) -> Result<bool, ErrorCode> {
        let folders = t3::folders_of(&self.home, &account.email, &account.identity)
            .ok_or(ErrorCode::AgyLoginsUnreadable)?;
        let native = antigravity_native_is_of(&self.home, &account.email, &account.identity)
            .map_err(|()| ErrorCode::AgyLoginsUnreadable)?;
        let saved = if folders.is_empty() {
            saved_profile(&self.ccs, &account.identity)
                .map_err(|()| ErrorCode::AgyLoginsUnreadable)?
        } else {
            None
        };
        let mut replaced = false;
        if let Some(folder) = folders.first() {
            replace_token(folder, &account.email, staged)?;
            account.remember(&self.home);
            replaced = true;
        } else if saved.is_some() {
            renew_saved(&self.ccs, &account.identity, identity, credential)?;
            replaced = true;
        }
        if native
            && let Err(code) = replace_token(&self.home.join(NATIVE_FOLDER), &account.email, staged)
        {
            return if replaced { Ok(false) } else { Err(code) };
        }
        Ok(true)
    }
}

fn replace_token(folder: &Path, email: &str, staged: &[u8]) -> Result<(), ErrorCode> {
    let still_of_the_account = |current: &[u8]| {
        serde_json::from_slice::<Value>(current).is_ok_and(|current| {
            current["id_token_email"]
                .as_str()
                .is_none_or(|named| named.eq_ignore_ascii_case(email))
        })
    };
    match profile_writes::replace_login(folder, TOKEN_NAME, &[], |current| {
        current
            .is_some_and(still_of_the_account)
            .then(|| staged.to_vec())
    }) {
        Ok(true) => Ok(()),
        _ => Err(ErrorCode::WriteFailed),
    }
}

fn saved_row(profile: &Value, identity: &str) -> bool {
    profile["identityKey"] == identity && profile["id"].is_string()
}

fn saved_profile(ccs: &Path, identity: &str) -> Result<Option<String>, ()> {
    let Some(document) = antigravity_registry(ccs)? else {
        return Ok(None);
    };
    let found = document["profiles"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|profile| saved_row(profile, identity));
    let Some((id, fingerprint)) = found.and_then(|profile| {
        Some((
            profile["id"].as_str()?,
            profile["credential"]["fingerprint"]
                .as_str()
                .filter(|word| digest(word))?,
        ))
    }) else {
        return Ok(None);
    };
    let file = ccs
        .join("antigravity-instances")
        .join(id)
        .join("ubuntu")
        .join(format!("credential-{fingerprint}.bin"));
    let held = read::entry_exists(&file).map_err(|_| ())?;
    Ok(held.then(|| id.to_owned()))
}

fn renew_saved(
    ccs: &Path,
    identity: &str,
    proven: &Value,
    credential: &[u8],
) -> Result<(), ErrorCode> {
    let failed = ErrorCode::WriteFailed;
    let holder = profile_writes::antigravity_holder_record().ok_or(failed)?;
    let lease = AntigravityMaintenanceLease::claim(ccs, holder.as_bytes()).map_err(|_| failed)?;
    let mut document = antigravity_registry(ccs).ok().flatten().ok_or(failed)?;
    let profile = document["profiles"]
        .as_array_mut()
        .and_then(|rows| rows.iter_mut().find(|row| saved_row(row, identity)))
        .ok_or(failed)?;
    let id = profile["id"].as_str().ok_or(failed)?.to_owned();
    let previous = profile["credential"]["fingerprint"]
        .as_str()
        .map(str::to_owned);
    let saved_at = UtcMs::now()
        .ok()
        .and_then(|now| i64::try_from(now.get()).ok())
        .and_then(aac_num::ecma::to_iso_string)
        .ok_or(failed)?;
    profile["credential"] = antigravity_profile::credential_record(proven, credential, &saved_at);
    let fingerprint = sha256_hex(credential);
    lease
        .writer()
        .antigravity_credential(ccs, &id, &fingerprint, credential)
        .map_err(|_| failed)?;
    let next = antigravity_profile::next_generation(document).ok_or(failed)?;
    let bytes = serde_json::to_vec(&next).map_err(|_| failed)?;
    antigravity_profile::write_generation(ccs, &lease, &next, &bytes).ok_or(failed)?;
    let _ = lease
        .writer()
        .antigravity_prune(ccs, &id, &fingerprint, previous.as_deref());
    Ok(())
}
