use crate::secret_policy::find_secret;

const EMAIL: &str = "an email address";
const USERINFO: &str = "URL userinfo";

pub const ACCOUNT_PROVIDERS: [&str; 11] = [
    "codex",
    "claude",
    "antigravity",
    "muse",
    "cursor",
    "kimi-code",
    "qwen",
    "zai",
    "opencode-go",
    "mistral",
    "nexus",
];

const INTERNAL_TLDS: [&str; 10] = [
    "localhost",
    "localdomain",
    "local",
    "internal",
    "intranet",
    "lan",
    "home",
    "corp",
    "private",
    "arpa",
];

pub fn looks_secret(text: &str) -> bool {
    find_secret(text).is_some_and(|kind| kind != EMAIL)
}

pub fn account_id_looks_secret(id: &str) -> bool {
    match find_secret(id) {
        None | Some(EMAIL) => false,
        Some(USERINFO) => !provider_and_address(id),
        Some(_) => true,
    }
}

fn provider_and_address(id: &str) -> bool {
    if id.len() > 128 || id.matches(':').count() != 1 || id.matches('@').count() != 1 {
        return false;
    }
    let Some((provider, address)) = id.split_once(':') else {
        return false;
    };
    let Some((local, domain)) = address.split_once('@') else {
        return false;
    };
    ACCOUNT_PROVIDERS.contains(&provider)
        && local_part(local)
        && dns_name(domain)
        && find_secret(address) == Some(EMAIL)
}

fn local_part(local: &str) -> bool {
    !local.is_empty()
        && local.len() <= 64
        && local.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
        && !local.starts_with('.')
        && !local.ends_with('.')
        && !local.contains("..")
}

fn dns_name(domain: &str) -> bool {
    let labels: Vec<&str> = domain.split('.').collect();
    let Some(top) = labels.last() else {
        return false;
    };
    domain.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && !label.starts_with('-')
                && !label.ends_with('-')
                && !label.eq_ignore_ascii_case("localhost")
        })
        && top.len() >= 2
        && top.bytes().all(|b| b.is_ascii_alphabetic())
        && !INTERNAL_TLDS.iter().any(|t| top.eq_ignore_ascii_case(t))
}

#[cfg(test)]
mod tests {
    use super::{EMAIL, USERINFO, account_id_looks_secret, looks_secret};
    use serde_json::Value as Json;

    #[test]
    fn the_email_scan_is_the_policys_last_rule_and_userinfo_comes_just_before_it() {
        let policy = crate::secret_policy::load_secret_policy();
        let kinds: Vec<&str> = policy["patterns"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["kind"].as_str().unwrap())
            .collect();
        assert_eq!(kinds.last(), Some(&EMAIL));
        assert_eq!(policy["patterns"].as_array().unwrap().last().unwrap()["scan"], "email");
        let first_userinfo = kinds.iter().position(|k| *k == USERINFO).unwrap();
        assert!(
            kinds[first_userinfo..].iter().all(|k| *k == USERINFO || *k == EMAIL),
            "{kinds:?}"
        );
    }

    #[test]
    fn credential_shapes_are_found_and_ordinary_text_is_not() {
        for secret in [
            "Bearer abcdefgh1234567890",
            "Authorization: Token 0123456789abcdef0123",
            "x Basic YWxhZGRpbjpvcGVu",
            "sk-ant-api03-abcdefghijklmnop",
            "key sk-abcdefghijklmnopqrstuvwxyz012345",
            "xoxb-1234567890-abc",
            "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
            "github_pat_11ABCDEFGHIJKLMNOPQRST",
            "glpat-abcdefghijklmnopqr",
            "AIzaabcdefghijklmnopqrstuvwxyz012345678",
            "AKIAABCDEFGHIJKLMNOP",
            "eyJabcdefgh.eyJabcdefgh.sig",
            "url?access_token=abcdefgh",
            "secret%3Dabcdefgh",
            "aacd_abcdefghijklmnop",
            "-----BEGIN RSA PRIVATE KEY-----",
            "vm.sk-abcdefghijklmnopqrstuvwx",
            "https://agent:synthetic-password123@localhost/path",
            "Basic c3ludGhldGljOnBhc3N3b3JkMTIz",
            "person@example.com sk-abcdefghijklmnopqrstuvwx",
            "claude:person@example.com",
        ] {
            assert!(looks_secret(secret), "{secret}");
        }
        for ordinary in [
            "Claude quota on Mac",
            "Codex token quota",
            "Tokens per day",
            "Bearer token",
            "five_hour",
            "[\"seven_day_opus\",\"rate_limit\",null]",
            "claude-opus-4-5-20251101",
            "sk-short",
            "task-runner",
            "Token requests",
            "Token budget for the week",
            "task-0123456789abcdef0123456789abcdef",
            "risk-0123456789abcdef0123456789abcdef",
            "mask_0123456789abcdef0123456789abcdef_ghp_",
            "Basic plan",
            "Bearer of the weekly quota",
            "secret=short",
            "eyJabc.eyJabc.",
            "person@example.com",
        ] {
            assert!(!looks_secret(ordinary), "{ordinary}");
        }
    }

    #[test]
    fn account_ids_follow_the_shared_table() {
        let cases: Vec<Json> =
            serde_json::from_str(include_str!("../../../tests/fixtures/usage-account-id-cases.json")).unwrap();
        assert!(cases.len() >= 40, "{}", cases.len());
        for case in &cases {
            let id = case["id"].as_str().unwrap();
            let accepted = case["accepted"].as_bool().unwrap();
            assert_eq!(!account_id_looks_secret(id), accepted, "{}: {id:?}", case["name"]);
            if !looks_secret(id) {
                assert!(accepted, "{}: {id:?}", case["name"]);
            }
        }
    }
}
