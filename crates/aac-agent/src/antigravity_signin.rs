use crate::agy_usage::AGY_FILE_TOKEN_STORAGE_ENV;
use crate::{
    antigravity_profile,
    failover_special::{
        SpecialEnv, antigravity_logins_of, antigravity_native_is_of, antigravity_registry,
        inventory_with,
        t3::{self, Account},
    },
};
use aac_core::{
    Cause, Failure, UtcMs, sha256_hex,
    signin::{ErrorCode, Remark, valid_job_id},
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

fn sign_in_script() -> String {
    format!(
        "\
trap 'rm -rf -- \"$1\"; exit 143' HUP INT TERM
HOME=\"$1\" XDG_CONFIG_HOME=\"$1/.config\" XDG_DATA_HOME=\"$1/.local/share\" \
XDG_CACHE_HOME=\"$1/.cache\" XDG_STATE_HOME=\"$1/.local/state\" XDG_RUNTIME_DIR=\"$1\" \
DBUS_SESSION_BUS_ADDRESS=\"unix:path=$1/no-bus\" BROWSER=/bin/true \
{AGY_FILE_TOKEN_STORAGE_ENV}=true AGY_UNIFIED_LOGIN=false AGY_CLI_DISABLE_AUTO_UPDATE=true \
TERM=dumb NO_COLOR=1 \"$2\" login --no-browser
status=$?
[ \"$status\" -eq 0 ] || rm -rf -- \"$1\"
exit \"$status\""
    )
}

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
            if signin.discard().is_err() {
                eprintln!("{}", aac_core::signin::LEFT_STAGED_HOME);
            }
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
            "argv": ["/bin/sh", "-c", sign_in_script(), "sh", staging, agy],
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
        let not_renewed = match &self.identity {
            None => None,
            Some(wanted) => {
                let reading = self.reading(env, wanted).await;
                let signin = self.clone();
                let credential = credential.clone().into_bytes();
                let identity = identity.clone();
                tokio::task::spawn_blocking(move || {
                    signin.replace(&reading, &account, &identity, &staged, &credential)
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
            "notRenewed": not_renewed.map(Remark::word),
        }))
    }

    async fn reading(&self, env: &SpecialEnv<'_>, identity: &str) -> Reading {
        crate::failover_special::prepare("antigravity", &self.home, &self.ccs, env).await;
        let found = inventory_with("antigravity", &self.home, "ubuntu", Some(&self.ccs), env);
        Reading {
            login: antigravity_logins_of(&found.candidates, identity)
                .first()
                .and_then(|login| login["_location"].as_str())
                .map(str::to_owned),
            incomplete: found.read_failures > 0,
        }
    }

    fn replace(
        &self,
        reading: &Reading,
        account: &Account,
        identity: &Value,
        staged: &[u8],
        credential: &[u8],
    ) -> Result<Option<Remark>, ErrorCode> {
        let unreadable = ErrorCode::AgyLoginsUnreadable;
        let row = reading.login.as_deref();
        let chosen = row
            .and_then(|location| location.strip_prefix("t3:"))
            .map(str::to_owned)
            .or_else(|| t3::unconfirmed_folder_of(&self.home, &account.email, &account.identity));
        let folder = chosen
            .as_deref()
            .map(|folder| t3::login_folder(&self.home, folder));
        let saved = match row {
            Some(location) => location.starts_with("saved:"),
            None => {
                folder.is_none()
                    && saved_profile(&self.ccs, &account.identity)
                        .map_err(|()| unreadable)?
                        .is_some()
            }
        };
        let native = antigravity_native_is_of(&self.home, &account.email, &account.identity);
        if row.is_none() && folder.is_none() && !saved && native != Ok(true) && reading.incomplete {
            return Err(unreadable);
        }
        let mut renewed = None;
        if let Some(folder) = &folder {
            replace_token(folder, &account.email, staged)?;
            if let Some(place) = &chosen {
                account.remember(&self.home, &self.ccs, place);
            }
            renewed = Some("t3:");
        } else if saved {
            renew_saved(&self.ccs, &account.identity, identity, credential)?;
            renewed = Some("saved:");
        }
        let mut agy_left = false;
        if native == Ok(true) {
            match replace_token(&self.home.join(NATIVE_FOLDER), &account.email, staged) {
                Ok(()) => {
                    account.remember(&self.home, &self.ccs, t3::NATIVE_PLACE);
                    if row == Some("native") {
                        renewed = Some("native");
                    }
                }
                Err(code) if renewed.is_none() => return Err(code),
                Err(_) => agy_left = true,
            }
        }
        let row_left = folder.is_none()
            && row.is_some_and(|row| !renewed.is_some_and(|kind| row.starts_with(kind)));
        Ok(if row_left {
            Some(Remark::OtherLoginKept)
        } else {
            agy_left.then_some(Remark::AgyOwnLoginNotUpdated)
        })
    }
}

struct Reading {
    login: Option<String>,
    incomplete: bool,
}

fn replace_token(folder: &Path, email: &str, staged: &[u8]) -> Result<(), ErrorCode> {
    let still_of_the_account = |current: &[u8]| {
        serde_json::from_slice::<Value>(current).is_ok_and(|current| {
            current["auth_method"] == "consumer"
                && current["id_token_email"]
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::failover_special::IdentityTransport;
    use std::{
        fs,
        future::Future,
        io::{BufRead, BufReader, Write},
        os::unix::{
            fs::{DirBuilderExt, PermissionsExt},
            process::CommandExt,
        },
        pin::Pin,
        process::{Command, Stdio},
    };

    const HOMES: &str = ".t3/userdata/providers/antigravity";
    const JOB: &str = "job_0123456789abcdef";

    struct Google;

    impl IdentityTransport for Google {
        fn userinfo<'a>(
            &'a self,
            access_token: &'a str,
        ) -> Pin<Box<dyn Future<Output = Option<Value>> + Send + 'a>> {
            let answer = match access_token {
                "new-access" => Some(("1234", "Person@Example.com")),
                "other-access" => Some(("9999", "other@example.com")),
                _ => None,
            }
            .map(|(sub, email)| json!({"sub": sub, "email": email, "email_verified": true}));
            Box::pin(async move { answer })
        }
    }

    fn identity() -> String {
        sha256_hex(json!(["antigravity", "person@example.com", "1234"]).to_string())
    }

    fn login(email: &str, access: &str) -> String {
        json!({"auth_method": "consumer", "id_token_email": email, "token": {
            "access_token": access, "refresh_token": format!("refresh-of-{access}"),
            "token_type": "Bearer", "expiry": "2026-12-30T00:00:00Z", "expires_in": 3599}})
        .to_string()
    }

    fn folder(path: &Path, mode: u32) {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(mode)
            .create(path)
            .unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn private(path: &Path, text: &[u8]) {
        folder(path.parent().unwrap(), 0o700);
        fs::write(path, text).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }

    struct World {
        _scope: tempfile::TempDir,
        home: PathBuf,
        ccs: PathBuf,
    }

    impl World {
        fn new() -> Self {
            let scope = tempfile::tempdir().unwrap();
            let home = scope.path().canonicalize().unwrap();
            folder(&home, 0o700);
            let ccs = home.join(".ccs");
            folder(&ccs, 0o700);
            Self {
                _scope: scope,
                home,
                ccs,
            }
        }

        fn install_agy(&self, access: &str) {
            let issued = self.home.join("issued.json");
            let email = if access == "other-access" {
                "other@example.com"
            } else {
                "Person@Example.com"
            };
            private(&issued, login(email, access).as_bytes());
            let agy = self.home.join(".local/bin/agy");
            folder(agy.parent().unwrap(), 0o755);
            let script = format!(
                "#!/bin/sh\n[ \"$1 $2\" = 'login --no-browser' ] || exit 2\n\
                 printf '%s\\n' 'https://accounts.google.com/o/oauth2/auth?fixture=1'\n\
                 read -r code\n[ \"$code\" = good ] || exit 1\numask 077\n\
                 mkdir -p \"$HOME/.gemini/antigravity-cli\"\n\
                 cat '{}' >\"$HOME/{STAGED_TOKEN}\"\n",
                issued.display()
            );
            aac_test_support::write_executable(&agy, script, 0o700).unwrap();
        }

        fn t3_login(&self, name: &str, email: &str, access: &str) -> PathBuf {
            let file = self
                .home
                .join(HOMES)
                .join(sha256_hex(name))
                .join("antigravity-acp")
                .join(TOKEN_NAME);
            private(&file, login(email, access).as_bytes());
            file
        }

        fn native_login(&self, email: &str, access: &str) -> PathBuf {
            let file = self.home.join(NATIVE_FOLDER).join(TOKEN_NAME);
            private(&file, login(email, access).as_bytes());
            file
        }

        async fn ask(&self, action: &str, identity: Option<&str>) -> Value {
            let mut args = json!({"action": action, "jobId": JOB, "account": "a".repeat(64),
                "homeDir": self.home, "ccsDir": self.ccs});
            if let Some(identity) = identity {
                args["identity"] = json!(identity);
            }
            let env = SpecialEnv {
                identity: Some(&Google),
                ..SpecialEnv::default()
            };
            run_with(&args, &env).await.unwrap()
        }

        fn run_the_sign_in(prepared: &Value, code: &str) -> bool {
            let argv: Vec<String> = serde_json::from_value(prepared["argv"].clone()).unwrap();
            let mut child = Command::new(&argv[0])
                .args(&argv[1..])
                .env("PATH", "/usr/bin:/bin")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .unwrap();
            writeln!(child.stdin.take().unwrap(), "{code}").unwrap();
            child.wait().unwrap().success()
        }

        async fn signed_in(&self, access: &str, identity: Option<&str>) -> Value {
            self.install_agy(access);
            let prepared = self.ask("prepare", identity).await;
            assert_eq!(prepared["status"], "ok", "{prepared}");
            assert!(Self::run_the_sign_in(&prepared, "good"));
            self.ask("install", identity).await
        }

        fn staged_homes(&self) -> usize {
            fs::read_dir(self.ccs.join("agy-signin")).map_or(0, |entries| entries.count())
        }
    }

    fn text(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[tokio::test]
    async fn a_sign_in_replaces_the_t3_login_of_the_same_account_and_nothing_else() {
        let world = World::new();
        let mine = world.t3_login("one", "Person@Example.com", "old-access");
        let theirs = world.t3_login("two", "other@example.com", "their-access");
        let native = world.native_login("other@example.com", "native-access");

        let answer = world.signed_in("new-access", Some(&identity())).await;

        assert_eq!(answer["status"], "ok", "{answer}");
        assert_eq!(answer["notRenewed"], Value::Null);
        assert_eq!(answer["email"], "person@example.com");
        assert_eq!(text(&mine), login("Person@Example.com", "new-access"));
        assert_eq!(
            fs::metadata(&mine).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(text(&theirs), login("other@example.com", "their-access"));
        assert_eq!(text(&native), login("other@example.com", "native-access"));
        let sent = STANDARD
            .decode(answer["credential"].as_str().unwrap())
            .unwrap();
        aac_files::antigravity_store::parse_credential(&sent).unwrap();
        assert!(
            String::from_utf8(sent)
                .unwrap()
                .contains("refresh-of-new-access")
        );
        assert_eq!(world.staged_homes(), 0);
    }

    #[tokio::test]
    async fn another_account_is_refused_and_every_login_stays_byte_for_byte() {
        let world = World::new();
        let mine = world.t3_login("one", "Person@Example.com", "old-access");
        let native = world.native_login("Person@Example.com", "old-native");

        let answer = world.signed_in("other-access", Some(&identity())).await;

        assert_eq!(
            answer,
            json!({"status": "refused", "code": "identity_mismatch"})
        );
        assert_eq!(text(&mine), login("Person@Example.com", "old-access"));
        assert_eq!(text(&native), login("Person@Example.com", "old-native"));
        assert_eq!(world.staged_homes(), 0);
    }

    #[tokio::test]
    async fn a_login_google_does_not_confirm_is_not_installed() {
        let world = World::new();
        let mine = world.t3_login("one", "Person@Example.com", "old-access");

        let answer = world.signed_in("unknown-access", Some(&identity())).await;

        assert_eq!(
            answer,
            json!({"status": "refused", "code": "account_unconfirmed"})
        );
        assert_eq!(text(&mine), login("Person@Example.com", "old-access"));
        assert_eq!(world.staged_homes(), 0);
    }

    #[tokio::test]
    async fn a_wrong_code_leaves_no_staged_home() {
        let world = World::new();
        let mine = world.t3_login("one", "Person@Example.com", "old-access");
        world.install_agy("new-access");
        let prepared = world.ask("prepare", Some(&identity())).await;
        assert_eq!(world.staged_homes(), 1);

        assert!(!World::run_the_sign_in(&prepared, "bad"));

        assert_eq!(world.staged_homes(), 0);
        let answer = world.ask("install", Some(&identity())).await;
        assert_eq!(
            answer,
            json!({"status": "refused", "code": "unexpected_output"})
        );
        assert_eq!(text(&mine), login("Person@Example.com", "old-access"));
    }

    #[tokio::test]
    async fn a_stopped_sign_in_removes_its_own_staged_home() {
        let world = World::new();
        world.install_agy("new-access");
        let prepared = world.ask("prepare", None).await;
        let argv: Vec<String> = serde_json::from_value(prepared["argv"].clone()).unwrap();
        let mut child = Command::new(&argv[0])
            .args(&argv[1..])
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .process_group(0)
            .spawn()
            .unwrap();
        let mut page = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut page)
            .unwrap();
        assert_eq!(world.staged_homes(), 1);

        nix::sys::signal::killpg(
            nix::unistd::Pid::from_raw(i32::try_from(child.id()).unwrap()),
            nix::sys::signal::Signal::SIGTERM,
        )
        .unwrap();
        child.wait().unwrap();

        assert_eq!(world.staged_homes(), 0);
    }

    #[tokio::test]
    async fn a_new_account_changes_no_login_on_the_computer() {
        let world = World::new();
        let mine = world.t3_login("one", "Person@Example.com", "old-access");

        let answer = world.signed_in("new-access", None).await;

        assert_eq!(answer["status"], "ok", "{answer}");
        assert_eq!(text(&mine), login("Person@Example.com", "old-access"));
        assert_eq!(world.staged_homes(), 0);
    }

    #[tokio::test]
    async fn without_a_t3_login_the_saved_copy_is_renewed() {
        let world = World::new();
        let old = b"old saved copy";
        let fingerprint = sha256_hex(old);
        let instance = world.ccs.join("antigravity-instances/alpha/ubuntu");
        private(&instance.join(format!("credential-{fingerprint}.bin")), old);
        private(
            &world
                .ccs
                .join("antigravity-profiles/registry-000000000001.json"),
            json!({"version": 1, "revision": 1, "active": null, "transaction": null,
                "profiles": [{"id": "alpha", "email": "person@example.com",
                    "identityKey": identity(), "credential": {"fingerprint": fingerprint}}]})
            .to_string()
            .as_bytes(),
        );

        let answer = world.signed_in("new-access", Some(&identity())).await;

        assert_eq!(answer["status"], "ok", "{answer}");
        let saved = antigravity_registry(&world.ccs).unwrap().unwrap();
        assert_eq!(saved["revision"], 2);
        let renewed = saved["profiles"][0]["credential"]["fingerprint"]
            .as_str()
            .unwrap();
        let copy = fs::read(instance.join(format!("credential-{renewed}.bin"))).unwrap();
        assert!(
            String::from_utf8(copy)
                .unwrap()
                .contains("refresh-of-new-access")
        );
        assert_eq!(world.staged_homes(), 0);
    }

    #[tokio::test]
    async fn the_live_login_of_the_same_account_is_renewed_but_never_through_a_link() {
        let world = World::new();
        let mine = world.t3_login("one", "Person@Example.com", "old-access");
        let native = world.native_login("Person@Example.com", "old-native");

        let answer = world.signed_in("new-access", Some(&identity())).await;

        assert_eq!(answer["notRenewed"], Value::Null, "{answer}");
        assert_eq!(text(&native), login("Person@Example.com", "new-access"));

        let elsewhere = world.home.join("elsewhere");
        private(&elsewhere, login("Person@Example.com", "linked").as_bytes());
        let prepared = world.ask("prepare", Some(&identity())).await;
        assert!(World::run_the_sign_in(&prepared, "good"));
        fs::remove_file(&native).unwrap();
        fs::remove_file(&mine).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &mine).unwrap();
        let answer = world.ask("install", Some(&identity())).await;
        assert_eq!(
            answer,
            json!({"status": "refused", "code": "agy_logins_unreadable"})
        );
        assert_eq!(text(&elsewhere), login("Person@Example.com", "linked"));
        assert_eq!(world.staged_homes(), 0);
    }

    #[tokio::test]
    async fn a_computer_without_agy_is_said_before_anything_is_staged() {
        let world = World::new();

        let answer = world.ask("prepare", Some(&identity())).await;

        assert_eq!(answer, json!({"status": "refused", "code": "agy_missing"}));
        assert_eq!(world.staged_homes(), 0);
    }

    fn of_kind(email: &str, access: &str, refresh: &str, method: &str) -> String {
        json!({"auth_method": method, "id_token_email": email, "token": {
            "access_token": access, "refresh_token": refresh,
            "token_type": "Bearer", "expiry": "2026-12-30T00:00:00Z", "expires_in": 3599}})
        .to_string()
    }

    fn reading_order(name: &str) -> String {
        sha256_hex(format!("antigravity:t3:{}", sha256_hex(name)))
    }

    fn two_folders() -> (&'static str, &'static str) {
        let mut names = ["alpha", "bravo", "charlie", "delta"];
        names.sort_by_key(|name| reading_order(name));
        (names[0], names[1])
    }

    impl World {
        async fn row_reads(&self) -> Option<String> {
            let env = SpecialEnv {
                identity: Some(&Google),
                ..SpecialEnv::default()
            };
            let signin = SignIn {
                job: JOB.to_owned(),
                account: "a".repeat(64),
                identity: Some(identity()),
                home: self.home.clone(),
                ccs: self.ccs.clone(),
            };
            signin.reading(&env, &identity()).await.login
        }

        fn omp_login(&self) {
            let database = self.home.join(".omp/agent/agent.db");
            folder(database.parent().unwrap(), 0o700);
            let connection = rusqlite::Connection::open(&database).unwrap();
            connection
                .execute(
                    "CREATE TABLE auth_credentials(provider TEXT, credential_type TEXT, \
                     data TEXT, disabled_cause TEXT)",
                    [],
                )
                .unwrap();
            let data = json!({"access": "omp-access", "refresh": "omp-refresh",
                "email": "person@example.com", "subject": "1234"});
            connection
                .execute(
                    "INSERT INTO auth_credentials VALUES('google-antigravity', 'oauth', ?1, NULL)",
                    [data.to_string()],
                )
                .unwrap();
            drop(connection);
            fs::set_permissions(&database, fs::Permissions::from_mode(0o600)).unwrap();
        }
    }

    async fn replaced_of_two(confirmed_sorts_first: bool) {
        let world = World::new();
        let (first, second) = two_folders();
        let (confirmed, unconfirmed) = if confirmed_sorts_first {
            (first, second)
        } else {
            (second, first)
        };
        let shown = world.t3_login(confirmed, "Person@Example.com", "new-access");
        private(
            &shown,
            of_kind(
                "Person@Example.com",
                "new-access",
                "held-by-the-row",
                "consumer",
            )
            .as_bytes(),
        );
        let other = world.t3_login(unconfirmed, "Person@Example.com", "unknown-to-google");
        let row = Some(format!("t3:{}", sha256_hex(confirmed)));
        assert_eq!(world.row_reads().await, row);

        let answer = world.signed_in("new-access", Some(&identity())).await;

        assert_eq!(answer["notRenewed"], Value::Null, "{answer}");
        assert_eq!(text(&shown), login("Person@Example.com", "new-access"));
        assert_eq!(
            text(&other),
            login("Person@Example.com", "unknown-to-google")
        );
        assert_eq!(world.row_reads().await, row);
    }

    #[tokio::test]
    async fn the_login_the_row_reads_is_replaced_though_another_folder_sorts_first() {
        replaced_of_two(false).await;
    }

    #[tokio::test]
    async fn the_login_the_row_reads_is_replaced_when_it_sorts_first() {
        replaced_of_two(true).await;
    }

    async fn agys_own_after_a_sign_in(method: &str) -> String {
        let world = World::new();
        world.t3_login("one", "Person@Example.com", "old-access");
        let native = world.native_login("Person@Example.com", "old-native");
        private(
            &native,
            of_kind("Person@Example.com", "old-native", "kept", method).as_bytes(),
        );

        let answer = world.signed_in("new-access", Some(&identity())).await;

        assert_eq!(answer["notRenewed"], Value::Null, "{answer}");
        text(&native)
    }

    #[tokio::test]
    async fn a_login_of_another_kind_is_never_overwritten() {
        assert_eq!(
            agys_own_after_a_sign_in("gcp").await,
            of_kind("Person@Example.com", "old-native", "kept", "gcp")
        );
    }

    #[tokio::test]
    async fn a_consumer_login_of_agys_own_is_renewed() {
        assert_eq!(
            agys_own_after_a_sign_in("consumer").await,
            login("Person@Example.com", "new-access")
        );
    }

    #[tokio::test]
    async fn a_t3_login_of_another_kind_is_never_overwritten() {
        let world = World::new();
        let other = world.t3_login("one", "Person@Example.com", "old-access");
        let kept = of_kind("Person@Example.com", "old-access", "kept", "gcp");
        private(&other, kept.as_bytes());

        let answer = world.signed_in("new-access", Some(&identity())).await;

        assert_eq!(answer["status"], "ok", "{answer}");
        assert_eq!(text(&other), kept);
    }

    async fn signed_in_beside(broken: bool, mine: bool) -> (Value, Option<String>) {
        let world = World::new();
        let held = mine.then(|| world.t3_login("one", "Person@Example.com", "old-access"));
        let beside = world
            .home
            .join(HOMES)
            .join(sha256_hex("elsewhere"))
            .join("antigravity-acp");
        folder(&beside, 0o700);
        if broken {
            private(&beside.join(TOKEN_NAME), b"");
        }
        let answer = world.signed_in("new-access", Some(&identity())).await;
        (answer, held.map(|held| text(&held)))
    }

    #[tokio::test]
    async fn another_folders_broken_login_does_not_refuse_the_sign_in() {
        let (answer, held) = signed_in_beside(true, true).await;

        assert_eq!(answer["status"], "ok", "{answer}");
        assert_eq!(held, Some(login("Person@Example.com", "new-access")));
    }

    #[tokio::test]
    async fn a_broken_login_refuses_when_none_of_the_account_is_found() {
        let (answer, _) = signed_in_beside(true, false).await;

        assert_eq!(
            answer,
            json!({"status": "refused", "code": "agy_logins_unreadable"})
        );
    }

    #[tokio::test]
    async fn a_computer_without_a_login_of_the_account_takes_the_sign_in() {
        let (answer, _) = signed_in_beside(false, false).await;

        assert_eq!(answer["status"], "ok", "{answer}");
        assert_eq!(answer["notRenewed"], Value::Null);
    }

    #[tokio::test]
    async fn agys_own_login_left_behind_is_said_after_the_rows_login_was_renewed() {
        let world = World::new();
        let mine = world.t3_login("one", "Person@Example.com", "old-access");
        let native = world.native_login("Person@Example.com", "old-native");
        let locked = native.parent().unwrap();
        fs::set_permissions(locked, fs::Permissions::from_mode(0o500)).unwrap();

        let answer = world.signed_in("new-access", Some(&identity())).await;

        fs::set_permissions(locked, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            answer["notRenewed"], "agy_own_login_not_updated",
            "{answer}"
        );
        assert_eq!(text(&mine), login("Person@Example.com", "new-access"));
        assert_eq!(text(&native), login("Person@Example.com", "old-native"));
    }

    #[tokio::test]
    async fn a_row_read_from_another_tools_login_is_not_reported_as_renewed() {
        let world = World::new();
        world.omp_login();
        let database = fs::read(world.home.join(".omp/agent/agent.db")).unwrap();
        let row = world.row_reads().await.unwrap();
        assert!(row.starts_with("omp:"), "{row}");

        let answer = world.signed_in("new-access", Some(&identity())).await;

        assert_eq!(answer["status"], "ok", "{answer}");
        assert_eq!(answer["notRenewed"], "other_login_kept");
        assert_eq!(
            fs::read(world.home.join(".omp/agent/agent.db")).unwrap(),
            database
        );
    }

    #[tokio::test]
    async fn a_signed_out_t3_login_beside_another_tools_login_is_renewed_and_then_read() {
        let world = World::new();
        world.omp_login();
        let mine = world.t3_login("one", "Person@Example.com", "unknown-to-google");

        let answer = world.signed_in("new-access", Some(&identity())).await;

        assert_eq!(answer["notRenewed"], Value::Null, "{answer}");
        assert_eq!(text(&mine), login("Person@Example.com", "new-access"));
        assert_eq!(
            world.row_reads().await,
            Some(format!("t3:{}", sha256_hex("one")))
        );
    }

    #[tokio::test]
    async fn another_tools_login_beside_the_rows_t3_login_changes_nothing_in_the_answer() {
        let world = World::new();
        world.omp_login();
        let mine = world.t3_login("one", "Person@Example.com", "new-access");

        let answer = world.signed_in("new-access", Some(&identity())).await;

        assert_eq!(answer["notRenewed"], Value::Null, "{answer}");
        assert_eq!(text(&mine), login("Person@Example.com", "new-access"));
    }

    fn remembered(world: &World, place: &str, access_of_the_login: &str, access_seen: &str) {
        remembered_all(world, &[(place, access_of_the_login, access_seen)]);
    }

    fn remembered_all(world: &World, answers: &[(&str, &str, &str)]) {
        let mut proofs = serde_json::Map::new();
        for (place, access_of_the_login, access_seen) in answers {
            proofs.insert(
                sha256_hex(format!(
                    "antigravity-t3:{place}:refresh-of-{access_of_the_login}"
                )),
                json!({
                    "email": "person@example.com",
                    "subject": "1234",
                    "access": sha256_hex(format!("antigravity-t3-access:{access_seen}")),
                    "verifiedAt": "2026-12-20T00:00:00Z",
                }),
            );
        }
        private(
            &world
                .home
                .join(".cache/ai-account-center/antigravity-t3-identities.json"),
            json!({"version": 2, "proofs": proofs})
                .to_string()
                .as_bytes(),
        );
    }

    fn answers_kept(world: &World) -> Vec<String> {
        let file = world
            .home
            .join(".cache/ai-account-center/antigravity-t3-identities.json");
        let body: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        let mut kept: Vec<String> = body["proofs"]
            .as_object()
            .map(|proofs| proofs.keys().cloned().collect())
            .unwrap_or_default();
        kept.sort();
        kept
    }

    fn a_sign_in_still_staged(world: &World, name: &str, access: &str) {
        let home = profile_staging::prepare_signin(
            &world.ccs,
            SignInTool::Antigravity,
            &sha256_hex(name),
            JOB,
        )
        .expect("staged home");
        private(
            &home.join(STAGED_TOKEN),
            login("Person@Example.com", access).as_bytes(),
        );
    }

    #[tokio::test]
    async fn the_answer_of_a_sign_in_still_staged_outlives_another_sign_ins_clean_up() {
        let world = World::new();
        world.t3_login("one", "Person@Example.com", "old-access");
        a_sign_in_still_staged(&world, "first", "first-access");
        a_sign_in_still_staged(&world, "second", "second-access");
        let gone = sha256_hex("gone");
        remembered_all(
            &world,
            &[
                ("native", "first-access", "first-access"),
                ("native", "second-access", "second-access"),
                (gone.as_str(), "gone-access", "gone-access"),
            ],
        );

        let answer = world.signed_in("new-access", Some(&identity())).await;

        assert_eq!(answer["status"], "ok", "{answer}");
        let kept = answers_kept(&world);
        let answer_of =
            |access: &str| sha256_hex(format!("antigravity-t3:native:refresh-of-{access}"));
        assert!(kept.contains(&answer_of("first-access")), "{kept:?}");
        assert!(kept.contains(&answer_of("second-access")), "{kept:?}");
        assert!(!kept.contains(&answer_of("gone-access")), "{kept:?}");
    }

    async fn the_confirmed_folder_is_replaced(access_seen: &str) {
        let world = World::new();
        let (first, second) = two_folders();
        let leftover = world.t3_login(first, "Person@Example.com", "leftover-access");
        let used = world.t3_login(second, "Person@Example.com", "used-access");
        remembered(&world, &sha256_hex(second), "used-access", access_seen);

        let answer = world.signed_in("new-access", Some(&identity())).await;

        assert_eq!(answer["status"], "ok", "{answer}");
        assert_eq!(text(&used), login("Person@Example.com", "new-access"));
        assert_eq!(
            text(&leftover),
            login("Person@Example.com", "leftover-access")
        );
    }

    #[tokio::test]
    async fn a_folder_confirmed_earlier_comes_before_one_nobody_confirmed() {
        the_confirmed_folder_is_replaced("an-older-access").await;
    }

    #[tokio::test]
    async fn a_folder_confirmed_for_its_present_token_is_replaced() {
        the_confirmed_folder_is_replaced("used-access").await;
    }

    #[tokio::test]
    async fn a_clean_up_that_fails_does_not_replace_the_installs_answer() {
        let world = World::new();
        let mine = world.t3_login("one", "Person@Example.com", "old-access");
        world.install_agy("new-access");
        let prepared = world.ask("prepare", Some(&identity())).await;
        assert!(World::run_the_sign_in(&prepared, "good"));
        let staged = fs::read_dir(world.ccs.join("agy-signin"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let kept = staged.join("kept");
        private(&kept.join("file"), b"x");
        fs::set_permissions(&kept, fs::Permissions::from_mode(0o500)).unwrap();

        let answer = world.ask("install", Some(&identity())).await;

        fs::set_permissions(&kept, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(answer["status"], "ok", "{answer}");
        assert_eq!(text(&mine), login("Person@Example.com", "new-access"));
    }

    fn age(path: &Path, minutes: u64) {
        let when = std::time::SystemTime::now() - std::time::Duration::from_secs(minutes * 60);
        fs::File::open(path).unwrap().set_modified(when).unwrap();
    }

    fn routine_pass(world: &World) {
        let _ = crate::failover_special::SpecialAdapter::new().inventory_for(
            "antigravity",
            "ubuntu",
            &world.home,
            &world.ccs,
        );
    }

    async fn left_a_sign_in_behind(world: &World, minutes: u64) {
        world.install_agy("new-access");
        let prepared = world.ask("prepare", Some(&identity())).await;
        assert!(World::run_the_sign_in(&prepared, "good"));
        let staged = fs::read_dir(world.ccs.join("agy-signin"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        age(&staged, minutes);
        assert_eq!(world.staged_homes(), 1);
    }

    #[tokio::test]
    async fn a_sign_in_left_behind_nobody_fetched_is_swept_by_a_routine_pass() {
        let world = World::new();
        left_a_sign_in_behind(&world, 31).await;

        routine_pass(&world);

        assert_eq!(world.staged_homes(), 0);
    }

    #[tokio::test]
    async fn a_sign_in_left_behind_at_its_last_minute_survives_a_routine_pass() {
        let world = World::new();
        left_a_sign_in_behind(&world, 14).await;

        routine_pass(&world);

        assert_eq!(world.staged_homes(), 1);
    }

    struct SilentGoogle;

    impl IdentityTransport for SilentGoogle {
        fn userinfo<'a>(
            &'a self,
            _access_token: &'a str,
        ) -> Pin<Box<dyn Future<Output = Option<Value>> + Send + 'a>> {
            Box::pin(async { None })
        }
    }

    async fn listed_with(google: &dyn IdentityTransport) -> usize {
        let world = World::new();
        world.t3_login("one", "Person@Example.com", "old-access");
        let answer = world.signed_in("new-access", Some(&identity())).await;
        assert_eq!(answer["status"], "ok", "{answer}");
        let env = SpecialEnv {
            identity: Some(google),
            ..SpecialEnv::default()
        };
        crate::failover_special::prepare("antigravity", &world.home, &world.ccs, &env).await;
        let found = inventory_with("antigravity", &world.home, "ubuntu", Some(&world.ccs), &env);
        antigravity_logins_of(&found.candidates, &identity()).len()
    }

    #[tokio::test]
    async fn the_answer_a_sign_in_took_lists_the_folder_it_wrote() {
        assert_eq!(
            listed_with(&SilentGoogle).await,
            1,
            "the account the sign-in just confirmed is listed while Google is silent"
        );
    }

    #[tokio::test]
    async fn that_folder_is_listed_when_google_answers_too() {
        assert_eq!(listed_with(&Google).await, 1);
    }

    fn answers_of(world: &World) -> Value {
        fs::read_to_string(
            world
                .home
                .join(".cache/ai-account-center/antigravity-t3-identities.json"),
        )
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| json!({"version": 2, "proofs": {}}))
    }

    fn answer_for(place: &str, access: &str) -> String {
        sha256_hex(format!("antigravity-t3:{place}:refresh-of-{access}"))
    }

    #[tokio::test]
    async fn both_logins_a_sign_in_writes_keep_its_answer_and_are_one_account() {
        let world = World::new();
        let t3 = world.t3_login("one", "Person@Example.com", "old-access");
        let native = world.native_login("Person@Example.com", "native-access");

        let answer = world.signed_in("new-access", Some(&identity())).await;

        assert_eq!(answer["status"], "ok", "{answer}");
        assert_eq!(text(&t3), login("Person@Example.com", "new-access"));
        assert_eq!(text(&native), login("Person@Example.com", "new-access"));
        let answers = answers_of(&world);
        for place in [sha256_hex("one"), "native".to_owned()] {
            let key = answer_for(&place, "new-access");
            assert!(
                answers["proofs"].get(&key).is_some(),
                "the answer of place {place} is kept: {answers}"
            );
        }
        let found = inventory_with(
            "antigravity",
            &world.home,
            "ubuntu",
            Some(&world.ccs),
            &SpecialEnv::default(),
        );
        assert_eq!(found.candidates.len(), 2, "both files are read: {found:?}");
        let keys: std::collections::BTreeSet<&str> = found
            .candidates
            .iter()
            .filter_map(|candidate| candidate["identity"]["key"].as_str())
            .collect();
        assert_eq!(keys.len(), 1, "two files, one account: {found:?}");
    }

    async fn signs_in_beside_agys_own_file(text: &str) -> Value {
        let world = World::new();
        private(
            &world.home.join(NATIVE_FOLDER).join(TOKEN_NAME),
            text.as_bytes(),
        );
        world.signed_in("new-access", Some(&identity())).await
    }

    #[tokio::test]
    async fn a_login_of_another_kind_refuses_no_sign_in() {
        let answer = signs_in_beside_agys_own_file(
            r#"{"auth_method":"gcp","token":{"access_token":"g","refresh_token":"r","token_type":"Bearer","expiry":"2026-12-30T00:00:00Z"}}"#,
        )
        .await;

        assert_eq!(answer["status"], "ok", "{answer}");
    }

    #[tokio::test]
    async fn a_file_that_cannot_be_read_still_refuses_a_sign_in() {
        let answer = signs_in_beside_agys_own_file("{").await;

        assert_ne!(answer["status"], "ok", "{answer}");
    }

    #[tokio::test]
    async fn a_place_a_sign_in_did_not_write_gets_no_answer() {
        let world = World::new();
        let t3 = world.t3_login("one", "Person@Example.com", "old-access");

        let answer = world.signed_in("new-access", Some(&identity())).await;

        assert_eq!(answer["status"], "ok", "{answer}");
        assert_eq!(text(&t3), login("Person@Example.com", "new-access"));
        let answers = answers_of(&world);
        assert!(
            answers["proofs"]
                .get(answer_for(&sha256_hex("one"), "new-access"))
                .is_some(),
            "the folder it wrote is answered: {answers}"
        );
        assert!(
            answers["proofs"]
                .get(answer_for("native", "new-access"))
                .is_none(),
            "agy's own login was not written, so it gets no answer: {answers}"
        );
    }
}
