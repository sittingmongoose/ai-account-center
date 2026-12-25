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

pub(crate) fn rev_note(line: String) {
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open("/tmp/rev-trace.log") {
        let at = aac_core::UtcMs::now().map_or(0, |now| now.get());
        let _ = writeln!(file, "{at} pid={} {line}", std::process::id());
    }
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
    rev_note(format!("agent start {} staged={}", match args.action { Action::Prepare => "prepare", Action::Install => "install", Action::Discard => "discard" }, signin.staged().is_some()));
    match args.action {
        Action::Prepare => signin.prepare(),
        Action::Install => {
            let answer = signin.install(env).await;
            rev_note(format!("agent install answered {}", match &answer { Ok(_) => "ok".to_owned(), Err(code) => code.word().to_owned() }));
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
        assert_eq!(answer["liveUpdated"], true);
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

        assert_eq!(answer["liveUpdated"], true, "{answer}");
        assert_eq!(text(&native), login("Person@Example.com", "new-access"));

        let elsewhere = world.home.join("elsewhere");
        private(&elsewhere, login("Person@Example.com", "linked").as_bytes());
        let prepared = world.ask("prepare", Some(&identity())).await;
        assert!(World::run_the_sign_in(&prepared, "good"));
        fs::remove_file(&mine).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &mine).unwrap();
        let answer = world.ask("install", Some(&identity())).await;
        assert_eq!(answer["status"], "refused", "{answer}");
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

    fn locator(name: &str) -> String {
        sha256_hex(format!("antigravity:t3:{}", sha256_hex(name)))
    }

    fn two_folders() -> (&'static str, &'static str) {
        let mut names = ["alpha", "bravo", "charlie", "delta"];
        names.sort_by_key(|name| locator(name));
        (names[0], names[1])
    }

    fn with_refresh(email: &str, access: &str, refresh: &str, method: &str) -> String {
        json!({"auth_method": method, "id_token_email": email, "token": {
            "access_token": access, "refresh_token": refresh,
            "token_type": "Bearer", "expiry": "2026-12-30T00:00:00Z", "expires_in": 3599}})
        .to_string()
    }

    async fn shown_by_the_reading(world: &World) -> Vec<String> {
        let env = SpecialEnv {
            identity: Some(&Google),
            ..SpecialEnv::default()
        };
        crate::failover_special::prepare("antigravity", &world.home, &env).await;
        crate::failover_special::inventory_with(
            "antigravity",
            &world.home,
            "ubuntu",
            Some(&world.ccs),
            &env,
        )
        .candidates
        .iter()
        .filter(|row| row["selectors"][0] == "t3")
        .map(|row| row["locator"].as_str().unwrap().to_owned())
        .collect()
    }

    async fn replaced_of_two(proven_sorts_first: bool) -> (bool, bool) {
        let world = World::new();
        let (first, second) = two_folders();
        let (proven, unproven) = if proven_sorts_first {
            (first, second)
        } else {
            (second, first)
        };
        let shown = world.t3_login(proven, "Person@Example.com", "new-access");
        private(
            &shown,
            with_refresh("Person@Example.com", "new-access", "held-by-the-row", "consumer")
                .as_bytes(),
        );
        let other = world.t3_login(unproven, "Person@Example.com", "unknown-to-google");
        let before = (text(&shown), text(&other));
        assert_eq!(shown_by_the_reading(&world).await, vec![locator(proven)]);

        let answer = world.signed_in("new-access", Some(&identity())).await;
        assert_eq!(answer["status"], "ok", "{answer}");
        (text(&shown) != before.0, text(&other) != before.1)
    }

    #[tokio::test]
    async fn rev_order_fault_the_login_the_row_reads_is_the_one_replaced() {
        let (row_login_replaced, other_replaced) = replaced_of_two(false).await;
        assert!(
            row_login_replaced && !other_replaced,
            "row_login_replaced={row_login_replaced} unread_folder_replaced={other_replaced}"
        );
    }

    #[tokio::test]
    async fn rev_order_neighbour_a_proven_login_sorting_first_is_replaced() {
        assert_eq!(replaced_of_two(true).await, (true, false));
    }

    async fn prepare_beside(token: Option<&[u8]>) -> Value {
        let world = World::new();
        world.t3_login("one", "Person@Example.com", "old-access");
        let beside = world
            .home
            .join(HOMES)
            .join(sha256_hex("elsewhere"))
            .join("antigravity-acp");
        folder(&beside, 0o700);
        if let Some(bytes) = token {
            private(&beside.join(TOKEN_NAME), bytes);
        }
        world.install_agy("new-access");
        world.ask("prepare", Some(&identity())).await
    }

    #[tokio::test]
    async fn rev_broken_fault_an_empty_token_in_another_folder_does_not_block() {
        let answer = prepare_beside(Some(b"")).await;
        assert_eq!(answer["status"], "ok", "{answer}");
    }

    #[tokio::test]
    async fn rev_broken_neighbour_a_folder_without_a_token_does_not_block() {
        let answer = prepare_beside(None).await;
        assert_eq!(answer["status"], "ok", "{}", answer["status"]);
    }

    async fn native_after_sign_in(method: &str) -> bool {
        let world = World::new();
        world.t3_login("one", "Person@Example.com", "old-access");
        let native = world.native_login("Person@Example.com", "old-native");
        private(
            &native,
            with_refresh("Person@Example.com", "old-native", "kept", method).as_bytes(),
        );
        let before = text(&native);
        let answer = world.signed_in("new-access", Some(&identity())).await;
        assert_eq!(answer["status"], "ok", "{answer}");
        text(&native) == before
    }

    #[tokio::test]
    async fn rev_kind_fault_a_login_of_another_kind_is_left_alone() {
        assert!(native_after_sign_in("gcp").await, "the other kind of login was overwritten");
    }

    #[tokio::test]
    async fn rev_kind_neighbour_a_consumer_login_is_renewed() {
        assert!(!native_after_sign_in("consumer").await);
    }

    async fn homes_after_a_reading(minutes_old: u64) -> usize {
        let world = World::new();
        world.install_agy("new-access");
        let prepared = world.ask("prepare", None).await;
        let staging = prepared["argv"][4].as_str().unwrap().to_owned();
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(minutes_old * 60);
        fs::File::open(&staging).unwrap().set_modified(then).unwrap();
        crate::failover_special::SpecialAdapter::new()
            .inventory_for("antigravity", "ubuntu", &world.home, &world.ccs)
            .unwrap();
        world.staged_homes()
    }

    #[tokio::test]
    async fn rev_sweep_neighbour_a_running_sign_in_home_survives_a_reading() {
        assert_eq!(homes_after_a_reading(16).await, 1);
    }

    #[tokio::test]
    async fn rev_sweep_fault_an_abandoned_home_goes_with_a_reading() {
        assert_eq!(homes_after_a_reading(31).await, 0);
    }

    fn page_of(printed: &str) -> Option<String> {
        let mut parser = crate::signin_session::parser::Parser::new(
            crate::signin_session::parser::Options {
                allowed_origins: vec!["https://accounts.google.com".into()],
                expects_user_code: false,
                keep_query: true,
            },
        );
        for chunk in printed.as_bytes().chunks(97) {
            parser.push(std::str::from_utf8(chunk).unwrap());
        }
        parser.verification().map(|found| found.url)
    }

    const REAL_PAGE: &str = "https://accounts.google.com/o/oauth2/auth?access_type=offline&client_id=1071006060591-tmhssin2h21lcre235vtolojh4g403ep.apps.googleusercontent.com&code_challenge=X&code_challenge_method=S256&prompt=consent&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback&response_type=code&scope=https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fcloud-platform+https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fuserinfo.email+openid&state=X";

    #[test]
    fn rev_output_neighbour_the_words_real_agy_prints_give_the_page() {
        let printed = format!(
            "Open this URL in a browser to sign in with Google:\n\n  {REAL_PAGE}\n\nPaste the authorization code (or full callback URL) and press Enter:\n"
        );
        assert_eq!(page_of(&printed).as_deref(), Some(REAL_PAGE));
    }

    #[test]
    fn rev_output_fault_another_origin_is_never_shown() {
        let printed = "Open:\n\n  https://accounts.google.com.example.test/o?x=1\n\n";
        assert_eq!(page_of(printed), None);
    }
}
