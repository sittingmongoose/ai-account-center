use crate::{api, util};
use aac_files::read::{Read, ReadPolicy};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::env;
use std::path::{Path, PathBuf};
use std::time::Duration;

const MAX_AUTH: u64 = 64 * 1024;

pub(super) struct Session {
    pub account: String,
    pub cookie: String,
    expires: i64,
}

impl Session {
    fn from_token(token: &str) -> Option<Self> {
        if token.len() > 16_384
            || token.split('.').count() != 3
            || !token.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            return None;
        }
        let payload = util::base64url_decode(token.split('.').nth(1)?)?;
        let claims: Value = serde_json::from_slice(&payload).ok()?;
        let expires = claims.get("exp")?.as_i64()?;
        let user = claims.get("sub")?.as_str()?.rsplit('|').next()?.trim();
        if user.is_empty() || user.len() > 512 {
            return None;
        }
        let account = api::account_hash(token)?;
        let mut cookie = String::from("WorkosCursorSessionToken=");
        use std::fmt::Write;
        for byte in format!("{user}::{token}").bytes() {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                cookie.push(char::from(byte));
            } else {
                write!(cookie, "%{byte:02X}").ok()?;
            }
        }
        Some(Self {
            account,
            cookie,
            expires,
        })
    }
}

fn desktop_file(config: &Path) -> PathBuf {
    config.join("Cursor/User/globalStorage/state.vscdb")
}

fn paths() -> (Option<PathBuf>, Option<PathBuf>) {
    match env::consts::OS {
        "windows" => {
            let config = env::var_os("APPDATA").map(PathBuf::from);
            (
                config.as_deref().map(desktop_file),
                config.map(|path| path.join("cursor/auth.json")),
            )
        }
        "macos" => (
            env::home_dir().map(|home| desktop_file(&home.join("Library/Application Support"))),
            None,
        ),
        _ => {
            let config = env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .or_else(|| env::home_dir().map(|home| home.join(".config")));
            (
                config.as_deref().map(desktop_file),
                config.map(|path| path.join("cursor/auth.json")),
            )
        }
    }
}

fn desktop(path: &Path) -> Option<String> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    db.busy_timeout(Duration::from_secs(2)).ok()?;
    db.execute_batch("PRAGMA query_only=ON;").ok()?;
    db.query_row(
        "SELECT value FROM ItemTable WHERE key = 'cursorAuth/accessToken' AND length(value) <= 16384",
        [],
        |row| Ok(std::str::from_utf8(row.get_ref(0)?.as_bytes()?).ok().map(str::to_owned)),
    )
    .ok()?
}

fn cli(path: &Path) -> Option<String> {
    let Read::Bytes(bytes, _) = aac_files::read::read(path, &ReadPolicy::capped(MAX_AUTH)) else {
        return None;
    };
    let auth: Value = serde_json::from_slice(&bytes).ok()?;
    auth.get("accessToken")?.as_str().map(str::to_owned)
}

fn grok_file(grok_home: Option<std::ffi::OsString>, home: Option<PathBuf>) -> Option<PathBuf> {
    grok_home
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| home.map(|home| home.join(".grok")))
        .map(|root| root.join("auth.json"))
}

fn grok_session(path: &Path) -> Option<String> {
    let Read::Bytes(bytes, _) = aac_files::read::read(path, &ReadPolicy::capped(MAX_AUTH)) else {
        return None;
    };
    let auth: Value = serde_json::from_slice(&bytes).ok()?;
    auth.get("cursor::session")?.get("key")?.as_str().map(str::to_owned)
}

fn identity(token: &str) -> Option<(String, String)> {
    let payload = util::base64url_decode(token.split('.').nth(1)?)?;
    let claims: Value = serde_json::from_slice(&payload).ok()?;
    let text = |key: &str| {
        claims
            .get(key)?
            .as_str()
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    Some((text("iss")?, text("sub")?))
}

pub(super) fn load(test_root: Option<&Path>, now: i64) -> Result<Option<Session>, ()> {
    let (desktop_path, cli_path, grok_path) = match test_root {
        Some(root) => (
            Some(desktop_file(root)),
            Some(root.join("auth.json")),
            Some(root.join(".grok").join("auth.json")),
        ),
        None => {
            let (desktop_path, cli_path) = paths();
            (
                desktop_path,
                cli_path,
                grok_file(env::var_os("GROK_HOME"), env::home_dir()),
            )
        }
    };
    let live = |session: &Session| session.expires > now / 1000;
    let mut expired_or_invalid = false;
    let mut cursor = Vec::new();
    for token in [
        desktop_path.as_deref().and_then(desktop),
        cli_path.as_deref().and_then(cli),
    ]
    .into_iter()
    .flatten()
    {
        match Session::from_token(&token) {
            Some(session) => {
                expired_or_invalid |= !live(&session);
                cursor.push((token, session));
            }
            None => expired_or_invalid = true,
        }
    }
    let expected = cursor
        .iter()
        .filter(|(_, session)| live(session))
        .max_by_key(|(_, session)| session.expires)
        .or_else(|| cursor.iter().max_by_key(|(_, session)| session.expires));
    let Some((anchor, anchor_session)) = expected else {
        return if expired_or_invalid { Err(()) } else { Ok(None) };
    };
    let grok = identity(anchor)
        .and_then(|expected| {
            let token = grok_path.as_deref().and_then(grok_session)?;
            (identity(&token) == Some(expected)).then_some(token)
        })
        .and_then(|token| Session::from_token(&token))
        .filter(|session| live(session) && session.account == anchor_session.account);
    let anchor = Session::from_token(anchor).filter(live);
    match [anchor, grok]
        .into_iter()
        .flatten()
        .max_by_key(|session| session.expires)
    {
        Some(session) => Ok(Some(session)),
        None => Err(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    const NOW: i64 = 1_794_067_200_000;
    const PAST: i64 = NOW / 1000 - 3_600;
    const SOON: i64 = NOW / 1000 + 3 * 86_400;
    const LATER: i64 = NOW / 1000 + 60 * 86_400;
    const ISSUER: &str = "https://issuer.example.invalid";

    fn token(sub: &str, iss: &str, exp: i64) -> String {
        let claims = json!({"sub": sub, "iss": iss, "exp": exp, "type": "session"}).to_string();
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut payload = String::new();
        for chunk in claims.as_bytes().chunks(3) {
            let n = chunk
                .iter()
                .enumerate()
                .fold(0u32, |n, (i, b)| n | (u32::from(*b) << (16 - 8 * i)));
            for i in 0..chunk.len() + 1 {
                payload.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
            }
        }
        format!("e30.{payload}.synthetic_signature")
    }

    fn raw_token(claims: Value) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let claims = claims.to_string();
        let mut payload = String::new();
        for chunk in claims.as_bytes().chunks(3) {
            let n = chunk
                .iter()
                .enumerate()
                .fold(0u32, |n, (i, b)| n | (u32::from(*b) << (16 - 8 * i)));
            for i in 0..chunk.len() + 1 {
                payload.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
            }
        }
        format!("e30.{payload}.synthetic_signature")
    }

    fn desktop_signin(root: &Path, token: &str) {
        let path = desktop_file(root);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let db = Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE IF NOT EXISTS ItemTable (key TEXT PRIMARY KEY, value BLOB);")
            .unwrap();
        db.execute(
            "INSERT OR REPLACE INTO ItemTable VALUES ('cursorAuth/accessToken', ?1)",
            [token],
        )
        .unwrap();
    }

    fn cli_signin(root: &Path, token: &str) {
        fs::write(root.join("auth.json"), json!({"accessToken": token}).to_string()).unwrap();
    }

    fn grok_signin(root: &Path, token: &str) {
        fs::create_dir_all(root.join(".grok")).unwrap();
        let file = json!({"cursor::session": {"key": token, "refresh_token": "synthetic", "auth_mode": "synthetic"}});
        fs::write(root.join(".grok/auth.json"), file.to_string()).unwrap();
    }

    fn expiry(root: &Path) -> Result<Option<(String, i64)>, ()> {
        load(Some(root), NOW).map(|found| found.map(|session| (session.account, session.expires)))
    }

    #[test]
    fn an_expired_cli_token_reads_on_through_the_grok_build_session_of_the_same_user() {
        let root = tempfile::tempdir().unwrap();
        cli_signin(root.path(), &token("auth0|user_A", ISSUER, PAST));
        let fresh = token("auth0|user_A", ISSUER, LATER);
        grok_signin(root.path(), &fresh);
        assert_eq!(
            expiry(root.path()),
            Ok(Some((api::account_hash(&fresh).unwrap(), LATER)))
        );
    }

    #[test]
    fn the_later_of_a_live_cli_token_and_a_live_grok_session_is_used() {
        let root = tempfile::tempdir().unwrap();
        cli_signin(root.path(), &token("auth0|user_A", ISSUER, SOON));
        grok_signin(root.path(), &token("auth0|user_A", ISSUER, LATER));
        assert_eq!(expiry(root.path()).unwrap().unwrap().1, LATER);
    }

    #[test]
    fn a_grok_session_for_another_user_is_ignored() {
        let root = tempfile::tempdir().unwrap();
        cli_signin(root.path(), &token("auth0|user_A", ISSUER, PAST));
        grok_signin(root.path(), &token("auth0|user_B", ISSUER, LATER));
        assert_eq!(expiry(root.path()), Err(()));
        cli_signin(root.path(), &token("auth0|user_A", ISSUER, SOON));
        assert_eq!(expiry(root.path()).unwrap().unwrap().1, SOON);
    }

    #[test]
    fn a_grok_session_from_another_issuer_is_ignored() {
        let root = tempfile::tempdir().unwrap();
        cli_signin(root.path(), &token("auth0|user_A", ISSUER, PAST));
        grok_signin(
            root.path(),
            &token("auth0|user_A", "https://other.example.invalid", LATER),
        );
        assert_eq!(expiry(root.path()), Err(()));
    }

    #[test]
    fn a_grok_session_with_no_cursor_sign_in_to_match_is_ignored() {
        let root = tempfile::tempdir().unwrap();
        grok_signin(root.path(), &token("auth0|user_A", ISSUER, LATER));
        assert_eq!(expiry(root.path()), Ok(None));
    }

    #[test]
    fn both_expired_is_needs_sign_in() {
        let root = tempfile::tempdir().unwrap();
        cli_signin(root.path(), &token("auth0|user_A", ISSUER, PAST));
        grok_signin(root.path(), &token("auth0|user_A", ISSUER, PAST - 60));
        assert_eq!(expiry(root.path()), Err(()));
    }

    #[test]
    fn an_unreadable_or_foreign_grok_file_is_skipped() {
        let root = tempfile::tempdir().unwrap();
        let live = token("auth0|user_A", ISSUER, SOON);
        cli_signin(root.path(), &live);
        fs::create_dir_all(root.path().join(".grok")).unwrap();
        for body in [
            "not json",
            "{}",
            "{\"cursor::session\": {\"key\": 7}}",
            "{\"cursor::session\": {\"key\": \"a.b\"}}",
        ] {
            fs::write(root.path().join(".grok/auth.json"), body).unwrap();
            assert_eq!(
                expiry(root.path()),
                Ok(Some((api::account_hash(&live).unwrap(), SOON))),
                "{body}"
            );
        }
        fs::remove_file(root.path().join(".grok/auth.json")).unwrap();
        fs::create_dir(root.path().join(".grok/auth.json")).unwrap();
        assert_eq!(expiry(root.path()).unwrap().unwrap().1, SOON);
    }

    #[test]
    fn a_grok_session_never_moves_analytics_to_another_cursor_account() {
        let root = tempfile::tempdir().unwrap();
        let desktop = token("auth0|user_A", ISSUER, SOON);
        desktop_signin(root.path(), &desktop);
        cli_signin(root.path(), &token("auth0|user_B", ISSUER, PAST));
        grok_signin(root.path(), &token("auth0|user_B", ISSUER, LATER));
        assert_eq!(
            expiry(root.path()),
            Ok(Some((api::account_hash(&desktop).unwrap(), SOON))),
            "the live desktop account stays the account"
        );
    }

    #[test]
    fn a_grok_session_renews_only_the_expected_account_among_expired_sign_ins() {
        let root = tempfile::tempdir().unwrap();
        desktop_signin(root.path(), &token("auth0|user_A", ISSUER, PAST - 600));
        cli_signin(root.path(), &token("auth0|user_B", ISSUER, PAST));
        grok_signin(root.path(), &token("auth0|user_A", ISSUER, LATER));
        assert_eq!(
            expiry(root.path()),
            Err(()),
            "the expected account is the latest Cursor sign-in, not the one Grok Build holds"
        );
        let fresh = token("auth0|user_B", ISSUER, LATER);
        grok_signin(root.path(), &fresh);
        assert_eq!(
            expiry(root.path()),
            Ok(Some((api::account_hash(&fresh).unwrap(), LATER)))
        );
    }

    #[test]
    fn a_grok_session_needs_a_named_issuer_on_both_tokens() {
        for (name, cursor_iss, grok_iss) in [
            ("both absent", None, None),
            ("both non-string", Some(json!(7)), Some(json!(7))),
            ("both empty", Some(json!("")), Some(json!(""))),
            ("cursor absent", None, Some(json!(ISSUER))),
            ("grok absent", Some(json!(ISSUER)), None),
        ] {
            let root = tempfile::tempdir().unwrap();
            let claims = |iss: &Option<Value>, exp: i64| {
                let mut claims = json!({"sub": "auth0|user_A", "exp": exp, "type": "session"});
                if let Some(iss) = iss {
                    claims["iss"] = iss.clone();
                }
                raw_token(claims)
            };
            cli_signin(root.path(), &claims(&cursor_iss, PAST));
            grok_signin(root.path(), &claims(&grok_iss, LATER));
            assert_eq!(expiry(root.path()), Err(()), "{name}");
        }
    }

    #[test]
    fn the_grok_build_file_is_under_grok_home_or_the_home_folder() {
        let home = std::env::temp_dir().join("home-u");
        let grok_home = std::env::temp_dir().join("grok-home");
        assert_eq!(
            grok_file(Some(grok_home.clone().into_os_string()), Some(home.clone())),
            Some(grok_home.join("auth.json"))
        );
        assert_eq!(
            grok_file(Some("relative/grok".into()), Some(home.clone())),
            Some(home.join(".grok").join("auth.json"))
        );
        assert_eq!(
            grok_file(Some("".into()), Some(home.clone())),
            Some(home.join(".grok").join("auth.json"))
        );
        assert_eq!(
            grok_file(None, Some(home.clone())),
            Some(home.join(".grok").join("auth.json"))
        );
        assert_eq!(grok_file(None, None), None);
    }

    #[cfg(windows)]
    #[test]
    fn on_windows_grok_home_and_the_user_profile_folder_are_used() {
        assert_eq!(
            grok_file(Some(r"D:\grok".into()), Some(PathBuf::from(r"C:\Users\u"))),
            Some(PathBuf::from(r"D:\grok\auth.json"))
        );
        assert_eq!(
            grok_file(None, Some(PathBuf::from(r"C:\Users\u"))),
            Some(PathBuf::from(r"C:\Users\u\.grok\auth.json"))
        );
    }
}
