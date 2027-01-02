mod parse;
use crate::{files, proof};
use aac_core::{Cause, Failure, UtcMs};
use aac_files::read::{Ancestors, ReadPolicy};
use aac_providers::{PLAN_RETRY_AFTER, ProviderId};
use serde_json::{Value, json};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const CAP: usize = 1_048_576;
struct Response {
    status: u16,
    retry: Option<String>,
    body: Vec<u8>,
}
trait Http {
    async fn get(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
    ) -> Result<Response, ()>;
}
struct Client {
    client: reqwest::Client,
    deadline: Instant,
    endpoint: Option<String>,
}
impl Http for Client {
    async fn get(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
    ) -> Result<Response, ()> {
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(());
        }
        let destination = self.endpoint.as_deref().unwrap_or(url);
        let request = if let Some(body) = body {
            self.client.post(destination).body(body.to_vec())
        } else {
            self.client.get(destination)
        };
        let mut request = request.timeout(remaining.min(Duration::from_secs(4)));
        if !headers
            .iter()
            .any(|(n, _)| n.eq_ignore_ascii_case("accept"))
        {
            request = request.header("Accept", "application/json");
        }
        if !headers
            .iter()
            .any(|(n, _)| n.eq_ignore_ascii_case("user-agent"))
        {
            request = request.header("User-Agent", "CCS-Accounts/1.0");
        }
        if self.endpoint.is_some() {
            request = request.header("x-aac-fixture-url", url);
        }
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let mut response = request.send().await.map_err(|_| ())?;
        let status = response.status().as_u16();
        let retry = response
            .headers()
            .get("retry-after")
            .and_then(|h| h.to_str().ok())
            .map(str::to_owned);
        let mut body = Vec::new();
        if status == 403 || (200..=299).contains(&status) {
            loop {
                match response.chunk().await {
                    Ok(Some(chunk)) => {
                        let take = chunk.len().min(CAP + 1 - body.len());
                        body.extend_from_slice(&chunk[..take]);
                        if body.len() > CAP {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(_) if status == 403 => break,
                    Err(_) => return Err(()),
                }
            }
        }
        Ok(Response {
            status,
            retry,
            body,
        })
    }
}
fn bounded_json(bytes: &[u8], cap: usize) -> Option<Value> {
    (bytes.len() <= cap)
        .then(|| serde_json::from_slice::<Value>(bytes).ok())
        .flatten()
}
fn load(home: &Path, path: &Path) -> Option<Value> {
    let policy = ReadPolicy::capped(CAP as u64).ancestors(Ancestors::NoLinkBelow(home));
    match files::read_with(path, &policy) {
        files::Regular::Missing => None,
        files::Regular::Read(bytes, _) => bounded_json(&bytes, CAP),
        _ => {
            proof::reject();
            None
        }
    }
}
fn key_credential(provider: &str, home: &Path, selector: &Value) -> Value {
    #[cfg(not(unix))]
    {
        let _ = (provider, home, selector);
        proof::fallback()
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if provider == "qwen" {
            return proof::fallback();
        }
        let Some(id) = selector["keyId"].as_str().filter(|s| {
            s.len() == 8
                && s.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        }) else {
            return proof::fallback();
        };
        let directory = home.join(".ccs/account-usage/keys");
        let Ok(info) = std::fs::symlink_metadata(&directory) else {
            return Value::Null;
        };
        if !info.is_dir() || info.mode() & 0o077 != 0 {
            return Value::Null;
        }
        let path = directory.join(format!("{provider}-{id}.json"));
        let private = ReadPolicy::capped(4096).mode(aac_files::read::Mode::Private);
        let files::Regular::Read(bytes, _) = files::read_with(&path, &private) else {
            return Value::Null;
        };
        let Some(record) = bounded_json(&bytes, 4096) else {
            return Value::Null;
        };
        if record["version"].is_boolean() {
            return proof::fallback();
        }
        let Some(obj) = record.as_object() else {
            return Value::Null;
        };
        let Some(secret) = record["secret"].as_str().filter(|s| {
            (8..=512).contains(&s.len()) && s.bytes().all(|c| (0x21..=0x7e).contains(&c))
        }) else {
            return Value::Null;
        };
        if record["version"] != 1
            || record["provider"] != provider
            || record["keyId"] != id
            || obj.keys().any(|k| {
                ![
                    "version",
                    "provider",
                    "keyId",
                    "secret",
                    "fingerprint",
                    "last4",
                    "createdAt",
                ]
                .contains(&k.as_str())
            })
        {
            return Value::Null;
        }
        if let Some(f) = record.get("fingerprint")
            && f != &json!(format!("sha256:{}", &aac_core::sha256_hex(secret)[..16]))
        {
            return Value::Null;
        }
        json!({"secret":secret,"source":"Dashboard key"})
    }
}
fn email_address(value: Option<&str>) -> Option<&str> {
    value.filter(|s| {
        if s.len() > 254 || s.matches('@').count() != 1 {
            return false;
        }
        let mut parts = s.split('@');
        let local = parts.next().unwrap_or("");
        let domain = parts.next().unwrap_or("");
        let clean = |x: &str| {
            !x.is_empty()
                && !x
                    .bytes()
                    .any(|b| b.is_ascii_whitespace() || b < 0x20 || b == b'@')
        };
        clean(local) && clean(domain) && domain.contains('.')
    })
}
fn omp_credentials(provider: &str, home: &Path, out: &mut Vec<Value>) {
    let db = home.join(".omp/agent/agent.db");
    if !db.is_file() {
        return;
    }
    let omp_provider = if provider == "qwen" {
        "alibaba-token-plan"
    } else {
        provider
    };
    let Ok(connection) = rusqlite::Connection::open_with_flags(
        &db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    ) else {
        proof::reject();
        return;
    };
    let _ = connection.execute_batch("PRAGMA query_only=ON");
    let mut statement = match connection.prepare("SELECT credential_type,data FROM auth_credentials WHERE provider=? AND disabled_cause IS NULL ORDER BY id DESC LIMIT 20") {
        Ok(statement) => statement, Err(_) => { proof::reject(); return; }
    };
    let rows = statement.query_map([omp_provider], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    });
    let Ok(rows) = rows else {
        proof::reject();
        return;
    };
    for row in rows.take(20) {
        let Ok((kind, contents)) = row else {
            proof::reject();
            continue;
        };
        if contents.len() > CAP {
            continue;
        }
        let data = serde_json::from_str::<Value>(&contents).unwrap_or(Value::Null);
        if !data.is_object() {
            proof::reject();
            continue;
        }
        let secret = data["key"]
            .as_str()
            .filter(|s| valid_secret(s))
            .or_else(|| data["access"].as_str().filter(|s| valid_secret(s)));
        if let Some(secret) = secret {
            let email = email_address(data["email"].as_str());
            let expires = if provider == "kimi-code" && kind == "oauth" {
                match &data["expires"] {
                    Value::Number(n) => n.as_f64(),
                    Value::String(s) => s.trim().parse::<f64>().ok(),
                    _ => None,
                }
                .filter(|n| n.is_finite() && *n >= 0.)
            } else {
                None
            };
            out.push(json!({"secret":secret,"source":"OMP","email":email,"expires":expires}));
        }
    }
}
fn read_binary_capped(path: &Path, cap: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > cap as u64 {
        proof::reject();
        return None;
    }
    let mut bytes = Vec::new();
    if file
        .by_ref()
        .take(cap as u64 + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > cap
    {
        proof::reject();
        return None;
    }
    Some(bytes)
}
#[derive(Clone)]
struct SafariCookie {
    name: String,
    value: String,
    domain: String,
    path: String,
    expiry: f64,
    host_only: bool,
}
fn safari_string(record: &[u8], at: usize) -> Result<String, ()> {
    let start = u32::from_le_bytes(
        record
            .get(at..at + 4)
            .ok_or(())?
            .try_into()
            .map_err(|_| ())?,
    ) as usize;
    if start < 56 || start >= record.len() {
        return Err(());
    }
    let end = record[start..]
        .iter()
        .position(|b| *b == 0)
        .map(|n| start + n)
        .ok_or(())?;
    if end - start > 8192 {
        return Err(());
    }
    String::from_utf8(record[start..end].to_vec()).map_err(|_| ())
}
fn four(bytes: &[u8]) -> Option<[u8; 4]> {
    bytes.try_into().ok()
}
fn safari_cookies(contents: &[u8], allowed: &[&str], now: f64) -> Vec<SafariCookie> {
    if contents.len() > 16 * CAP || contents.len() < 8 || &contents[..4] != b"cook" {
        return vec![];
    }
    let pages = u32::from_be_bytes(four(&contents[4..8]).unwrap_or_default()) as usize;
    if pages > 4096 || 8 + pages * 4 > contents.len() {
        return vec![];
    }
    let mut pos = 8 + pages * 4;
    let mut result = vec![];
    let mut total = 0usize;
    for page_index in 0..pages {
        let size = u32::from_be_bytes(
            four(&contents[8 + page_index * 4..12 + page_index * 4]).unwrap_or_default(),
        ) as usize;
        if size < 12 || pos + size > contents.len() {
            return vec![];
        }
        let page = &contents[pos..pos + size];
        pos += size;
        if page[..4] != [0, 0, 1, 0] {
            return vec![];
        }
        let count = u32::from_le_bytes(four(&page[4..8]).unwrap_or_default()) as usize;
        total += count;
        let header_end = 12 + count * 4;
        if count > 10000
            || total > 20000
            || header_end > page.len()
            || page[header_end - 4..header_end] != [0, 0, 0, 0]
        {
            return vec![];
        }
        let mut seen = std::collections::BTreeSet::new();
        for index in 0..count {
            let offset =
                u32::from_le_bytes(four(&page[8 + index * 4..12 + index * 4]).unwrap_or_default())
                    as usize;
            if !seen.insert(offset) || offset < header_end || offset + 56 > page.len() {
                return vec![];
            }
            let record_size =
                u32::from_le_bytes(four(&page[offset..offset + 4]).unwrap_or_default()) as usize;
            if record_size < 56 || offset + record_size > page.len() {
                return vec![];
            }
            let record = &page[offset..offset + record_size];
            let parsed = (|| {
                let raw = safari_string(record, 16)
                    .map_err(|_| true)?
                    .to_ascii_lowercase();
                let domain = raw.trim_start_matches('.').to_owned();
                if !allowed.contains(&domain.as_str()) {
                    return Err(false);
                }
                let expiry = f64::from_le_bytes(
                    record
                        .get(40..48)
                        .ok_or(true)?
                        .try_into()
                        .map_err(|_| true)?,
                );
                if !expiry.is_finite()
                    || expiry < 0.
                    || (expiry != 0. && expiry + 978307200. <= now)
                {
                    return Err(false);
                }
                let name = safari_string(record, 20).map_err(|_| true)?;
                let path = safari_string(record, 24).map_err(|_| true)?;
                let value = safari_string(record, 28).map_err(|_| true)?;
                let valid_name = !name.is_empty()
                    && name.len() <= 256
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
                if !valid_name
                    || value.is_empty()
                    || value.bytes().any(|b| matches!(b, b';' | b'\r' | b'\n' | 0))
                {
                    return Err(false);
                }
                if !path.starts_with('/')
                    || !["/tool/user/info.json", "/data/api.json", "/cn-beijing"]
                        .iter()
                        .any(|r| {
                            *r == path
                                || r.starts_with(&(path.trim_end_matches('/').to_owned() + "/"))
                        })
                {
                    return Err(false);
                }
                Ok(SafariCookie {
                    name,
                    value,
                    domain,
                    path,
                    expiry,
                    host_only: !raw.starts_with('.'),
                })
            })();
            match parsed {
                Ok(cookie) => result.push(cookie),
                Err(true) => return vec![],
                Err(false) => {}
            }
        }
    }
    result
}
fn safari_qwen(home: &Path, out: &mut Vec<Value>) {
    let path =
        home.join("Library/Containers/com.apple.Safari/Data/Library/Cookies/Cookies.binarycookies");
    let Some(contents) = read_binary_capped(&path, 16 * CAP) else {
        return;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.);
    for (region, allowed) in [
        (
            "intl",
            vec![
                "qwencloud.com",
                "home.qwencloud.com",
                "cs-data.qwencloud.com",
            ],
        ),
        (
            "cn",
            vec![
                "aliyun.com",
                "console.aliyun.com",
                "bailian.console.aliyun.com",
                "bailian-cs.console.aliyun.com",
            ],
        ),
    ] {
        let mut cookies = safari_cookies(&contents, &allowed, now);
        cookies.sort_by(|a, b| {
            b.domain
                .len()
                .cmp(&a.domain.len())
                .then(b.path.len().cmp(&a.path.len()))
                .then(b.expiry.total_cmp(&a.expiry))
        });
        let header_for = |host: &str, request: &str| {
            let mut selected: Vec<(String, String)> = Vec::new();
            let mut names = std::collections::HashSet::new();
            for c in &cookies {
                let domain =
                    host == c.domain || (!c.host_only && host.ends_with(&format!(".{}", c.domain)));
                let path = request == c.path
                    || request.starts_with(&(c.path.trim_end_matches('/').to_owned() + "/"));
                if domain && path && names.insert(c.name.clone()) {
                    selected.push((c.name.clone(), c.value.clone()));
                }
            }
            selected
                .into_iter()
                .map(|(n, v)| format!("{n}={v}"))
                .collect::<Vec<_>>()
                .join("; ")
        };
        let (console, gateway, request) = if region == "intl" {
            (
                "home.qwencloud.com",
                "cs-data.qwencloud.com",
                "/tool/user/info.json",
            )
        } else {
            (
                "bailian.console.aliyun.com",
                "bailian-cs.console.aliyun.com",
                "/cn-beijing",
            )
        };
        let header = header_for(console, request);
        let gateway_header = header_for(gateway, "/data/api.json");
        if header.is_empty() || header.len() > 32768 || gateway_header.len() > 32768 {
            continue;
        }
        let base = if region == "intl" {
            "ap-southeast-1"
        } else {
            "cn-beijing"
        };
        out.push(json!({"secret":json!({"cookie":header,"gatewayCookie":gateway_header,"baseUrl":format!("https://token-plan.{base}.maas.aliyuncs.com/compatible-mode/v1")}).to_string(),"source":"Safari console","email":null,"expires":null}));
    }
}
fn valid_secret(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32768 && !s.contains('\0')
}
#[cfg(windows)]
fn windows_unprotect(ciphertext: &[u8]) -> Option<String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CryptUnprotectData};
    #[allow(unsafe_code)]
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: ciphertext.len() as u32,
            pbData: ciphertext.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        if CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            1,
            &mut output,
        ) == 0
        {
            return None;
        }
        if output.cbData > 131072 || output.pbData.is_null() {
            LocalFree(output.pbData as _);
            return None;
        }
        let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData as _);
        String::from_utf8(bytes).ok()
    }
}
#[cfg(not(windows))]
fn windows_unprotect(_ciphertext: &[u8]) -> Option<String> {
    None
}
fn qwen_capsule(home: &Path, selector: &Value) -> Option<(String, String, Option<String>)> {
    let id = selector["capsuleId"].as_str().unwrap_or("default");
    if !(id == "default"
        || (id.len() == 8
            && id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))))
    {
        return None;
    }
    let name = if id == "default" {
        "qwen-console-session.json".into()
    } else {
        format!("qwen-console-session-{id}.json")
    };
    let path = home.join(".ccs/account-usage").join(name);
    let capsule = load(home, &path)?;
    if !capsule.is_object() || !matches!(capsule["region"].as_str(), Some("intl" | "cn")) {
        proof::reject();
        return None;
    }
    let v2 = capsule["version"] == 2;
    let encoded = capsule[if v2 { "cookiesDPAPI" } else { "cookieDPAPI" }].as_str()?;
    if encoded.is_empty() || encoded.len() > if v2 { 196608 } else { 65536 } {
        proof::reject();
        return None;
    }
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    let decrypted = windows_unprotect(&bytes);
    if decrypted.is_none() {
        proof::reject();
        return None;
    }
    let decrypted = decrypted?;
    let (cookie, gateway) = if v2 {
        let packed = serde_json::from_str::<Value>(&decrypted).ok()?;
        if !packed.is_object() || packed["gatewayCookie"].as_str().is_none() {
            proof::reject();
            return None;
        }
        (
            packed["consoleCookie"].as_str().map(str::to_owned),
            Some(
                packed["gatewayCookie"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            ),
        )
    } else {
        (Some(decrypted), None)
    };
    let cookie = cookie?;
    let bad = |s: &str| s.len() > 32768 || s.bytes().any(|b| matches!(b, b'\r' | b'\n' | 0));
    if cookie.is_empty() || bad(&cookie) || gateway.as_deref().is_some_and(bad) {
        proof::reject();
        return None;
    }
    Some((
        cookie,
        capsule["region"].as_str().unwrap_or_default().to_owned(),
        gateway,
    ))
}
fn credential_candidates(
    provider: &str,
    home: &Path,
    selector: &Value,
    isolated: bool,
) -> Vec<Value> {
    if selector["kind"] == "aac-key" {
        let one = key_credential(provider, home, selector);
        return if one.is_null() { vec![] } else { vec![one] };
    }
    let is_discover = selector
        .get("kind")
        .and_then(Value::as_str)
        .is_none_or(|k| k == "discover");
    if provider == "qwen"
        && is_discover
        && let Ok(Some(stored)) =
            aac_files::web_session::load(&home.join(".ccs"), aac_files::web_session::Surface::Qwen)
        && let Some((cookie, gateway_cookie, region)) = stored.secret.qwen_parts()
    {
        let base_url = if region == "cn" {
            "https://token-plan.cn-beijing.maas.aliyuncs.com/compatible-mode/v1"
        } else {
            "https://token-plan.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1"
        };
        let packed = json!({
            "cookie": cookie,
            "gatewayCookie": gateway_cookie,
            "baseUrl": base_url,
        });
        return vec![json!({
            "secret": packed.to_string(),
            "source": "Pasted Qwen console session",
            "email": null,
            "expires": null,
        })];
    }
    if !is_discover {
        if selector["kind"] == "browser-capsule"
            && provider == "qwen"
            && let Some((cookie, region, gateway)) = qwen_capsule(home, selector)
        {
            let base = if region == "intl" {
                "ap-southeast-1"
            } else {
                "cn-beijing"
            };
            let mut packed = json!({"cookie":cookie,"baseUrl":format!("https://token-plan.{base}.maas.aliyuncs.com/compatible-mode/v1")});
            if let Some(gateway) = gateway {
                packed["gatewayCookie"] = json!(gateway);
            }
            return vec![
                json!({"secret":packed.to_string(),"source":"Brave console","email":null,"expires":null}),
            ];
        }
        return vec![];
    }
    let mut candidates = Vec::new();
    if provider == "qwen" {
        safari_qwen(home, &mut candidates);
    }
    let auth = load(home, &home.join(".local/share/opencode/auth.json"));
    let aliases: &[&str] = match provider {
        "kimi-code" => &["kimi-for-coding", "kimi-code"],
        "zai" => &["zai", "zai-coding-plan"],
        "qwen" => &["alibaba-token-plan"],
        _ => &["opencode-go"],
    };
    for alias in aliases {
        let item = &auth.as_ref().unwrap_or(&Value::Null)[alias];
        if item["type"] == "api" && item["key"].as_str().is_some_and(valid_secret) {
            candidates.push(json!({"secret":item["key"].as_str().unwrap_or_default(),"source":"OpenCode","email":null,"expires":null}));
        }
    }
    omp_credentials(provider, home, &mut candidates);
    if provider == "qwen" {
        let settings = load(home, &home.join(".qwen/settings.json"));
        if let Some(secret) = settings
            .as_ref()
            .and_then(|v| v["env"]["BAILIAN_TOKEN_PLAN_API_KEY"].as_str())
            .filter(|s| valid_secret(s))
        {
            candidates
                .push(json!({"secret":secret,"source":"Qwen Code","email":null,"expires":null}));
        }
    }
    if !isolated {
        let names: &[&str] = match provider {
            "kimi-code" => &["KIMI_CODE_API_KEY", "KIMI_API_KEY"],
            "zai" => &["ZAI_API_KEY", "ZHIPU_API_KEY"],
            "qwen" => &["BAILIAN_TOKEN_PLAN_API_KEY"],
            _ => &["OPENCODE_GO_API_KEY", "OPENCODE_API_KEY"],
        };
        for name in names {
            if let Ok(s) = std::env::var(name)
                && valid_secret(&s)
            {
                candidates.push(
                    json!({"secret":s,"source":"User environment","email":null,"expires":null}),
                );
            }
        }
    }
    if provider == "qwen"
        && let Some((cookie, region, gateway)) = qwen_capsule(home, &json!({"capsuleId":"default"}))
    {
        let base = if region == "intl" {
            "ap-southeast-1"
        } else {
            "cn-beijing"
        };
        let mut token = None;
        if let Some(first) = candidates.first().and_then(|c| c["secret"].as_str()) {
            if let Ok(packed) = serde_json::from_str::<Value>(first) {
                token = packed["token"].as_str().map(str::to_owned);
            } else {
                token = Some(first.to_owned());
            }
        }
        let mut packed = json!({"cookie":cookie,"baseUrl":format!("https://token-plan.{base}.maas.aliyuncs.com/compatible-mode/v1")});
        if let Some(token) = token.filter(|t| valid_secret(t)) {
            packed["token"] = json!(token);
        }
        if let Some(gateway) = gateway {
            packed["gatewayCookie"] = json!(gateway);
        }
        candidates.insert(0,json!({"secret":packed.to_string(),"source":"Brave console","email":null,"expires":null}));
    }
    candidates
}
fn error(status: &str, message: &str) -> Value {
    json!({"status":status,"message":aac_core::scrub(message)})
}
fn retry(value: Option<&str>, now: f64) -> f64 {
    let seconds = value
        .filter(|s| s.len() <= 128)
        .and_then(|s| {
            let s = proof::strip(s);
            if s.len() <= 12 && !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) {
                s.parse::<f64>().ok()
            } else {
                chrono::DateTime::parse_from_rfc2822(s)
                    .ok()
                    .map(|d| d.timestamp() as f64 - now)
            }
        })
        .unwrap_or(PLAN_RETRY_AFTER.default_s as f64);
    seconds.clamp(
        PLAN_RETRY_AFTER.floor_s as f64,
        PLAN_RETRY_AFTER.ceiling_s as f64,
    )
}
/// The OpenCode Go usage address AAC asks.
pub const OPENCODE_GO_URL: &str = "https://opencode.ai/zen/go/v1/usage";
/// The words one refused usage request carries.
pub struct Refusal {
    /// Whether the provider rejected the credential itself rather than the request.
    pub credential_rejected: bool,
    /// The status a refused reading takes.
    pub status: &'static str,
    /// The one sentence the account's row shows.
    pub message: &'static str,
    /// The structured failover failure code, where the refusal has one.
    pub failure_code: Option<&'static str>,
    /// Whether the refusal carries Retry-After seconds.
    pub retry_after: bool,
    /// Whether the provider said the key itself has expired.
    pub expired: bool,
}
fn expired_key(body: &[u8]) -> bool {
    bounded_json(body, CAP).is_some_and(|value| {
        value
            .get("error")
            .and_then(|error| error.get("code"))
            .and_then(Value::as_str)
            == Some("api_key_expired")
    })
}
fn entitlement_error(body: &[u8]) -> bool {
    bounded_json(body, CAP).is_some_and(|value| {
        value
            .get("error")
            .and_then(|error| error.get("type"))
            .and_then(Value::as_str)
            == Some("EntitlementError")
    })
}
/// The refusal a usage answer carries, or None when it is a reading.
pub fn refusal(url: &str, status: u16, body: &[u8]) -> Option<Refusal> {
    match status {
        401 => Some(Refusal {
            credential_rejected: true,
            status: "needs_sign_in",
            message: "The saved credential was rejected by the usage service.",
            failure_code: None,
            retry_after: false,
            expired: expired_key(body),
        }),
        403 if entitlement_error(body) => Some(Refusal {
            credential_rejected: false,
            status: "error",
            message: "The configured account subscription is inactive.",
            failure_code: Some("inactive_subscription"),
            retry_after: false,
            expired: false,
        }),
        403 if url == OPENCODE_GO_URL => Some(Refusal {
            credential_rejected: false,
            status: "error",
            message: "OpenCode Go usage access is unavailable; the saved key's sign-in status could not be verified.",
            failure_code: Some("provider_error"),
            retry_after: false,
            expired: false,
        }),
        403 if url.starts_with("https://api.fireworks.ai/") => Some(Refusal {
            credential_rejected: true,
            status: "needs_sign_in",
            message: "The saved credential was rejected by the usage service.",
            failure_code: None,
            retry_after: false,
            expired: false,
        }),
        404 if url.starts_with("https://api.fireworks.ai/") => Some(Refusal {
            credential_rejected: false,
            status: "error",
            message: "The usage service could not complete the request.",
            failure_code: Some("not_found"),
            retry_after: false,
            expired: false,
        }),
        403 => Some(Refusal {
            credential_rejected: false,
            status: "needs_sign_in",
            message: "The saved account cannot access this plan's usage.",
            failure_code: None,
            retry_after: false,
            expired: false,
        }),
        429 => Some(Refusal {
            credential_rejected: false,
            status: "error",
            message: "The usage service asked to slow down; try again later.",
            failure_code: Some("rate_limited"),
            retry_after: true,
            expired: false,
        }),
        300..=399 | 400.. => Some(Refusal {
            credential_rejected: false,
            status: "error",
            message: "The usage service could not complete the request.",
            failure_code: None,
            retry_after: false,
            expired: false,
        }),
        _ => None,
    }
}
async fn fetch(
    client: &impl Http,
    url: &str,
    headers: &[(&str, &str)],
    now: i64,
) -> Result<Value, Value> {
    fetch_body(client, url, headers, now, None).await
}
async fn fetch_body(
    client: &impl Http,
    url: &str,
    headers: &[(&str, &str)],
    now: i64,
    body: Option<&[u8]>,
) -> Result<Value, Value> {
    let response = client.get(url, headers, body).await.map_err(|_| {
        error(
            "error",
            "The usage service is unavailable or returned an invalid response.",
        )
    })?;
    if response.status == 429 {
        let parsed = proof::scope(|| json!(retry(response.retry.as_deref(), now as f64)));
        if parsed == proof::fallback() {
            return Err(parsed);
        }
    }
    if let Some(refusal) = refusal(url, response.status, &response.body) {
        return Err(error(refusal.status, refusal.message));
    }
    if response.body.len() > CAP {
        return Err(error(
            "error",
            "The usage service returned an oversized response.",
        ));
    }
    let v = bounded_json(&response.body, CAP).unwrap_or(Value::Null);
    if !v.is_object() {
        return Err(error(
            "error",
            "The usage service is unavailable or returned an invalid response.",
        ));
    }
    Ok(v)
}
fn publish(mut value: Value) -> Value {
    fn check(value: &mut Value) {
        match value {
            Value::String(raw) => {
                let checked = aac_core::scrub(raw);
                *raw = if checked.as_str() == raw
                    && !matches!(checked.as_str(), "[redacted]" | "[detail exceeded limit]")
                {
                    checked.as_str().to_owned()
                } else {
                    "error".into()
                };
            }
            Value::Array(rows) => rows.iter_mut().for_each(check),
            Value::Object(row) => row.values_mut().for_each(check),
            _ => {}
        }
    }
    let email = value["email"]
        .as_str()
        .and_then(|email| email_address(Some(email)))
        .filter(|email| aac_core::scrub_usage_email(email).as_str() == *email)
        .map(str::to_owned);
    let label_is_email = email.as_ref().is_some_and(|email| value["label"] == *email);
    check(&mut value);
    if let Some(email) = email {
        value["email"] = json!(email);
        if label_is_email {
            value["label"] = json!(email);
        }
    }
    value
}
pub(crate) async fn run(args: &Value) -> Result<Value, Failure> {
    match run_inner(args).await.map(publish) {
        Ok(value) if value == proof::fallback() => {
            Err(Failure::new(Cause::Refused, "unsupported quota request"))
        }
        other => other,
    }
}
async fn run_inner(args: &Value) -> Result<Value, Failure> {
    let Some(obj) = args.as_object() else {
        return Ok(proof::fallback());
    };
    if obj.keys().any(|k| {
        ![
            "provider",
            "platform",
            "home",
            "credential",
            "account",
            "endpoint",
            "now",
        ]
        .contains(&k.as_str())
    }) {
        return Ok(proof::fallback());
    }
    let provider = args["provider"].as_str().unwrap_or("");
    let Some(row) = aac_providers::provider(provider).filter(|p| p.quota) else {
        return Err(Failure::new(Cause::Refused, "unsupported quota provider"));
    };
    if !matches!(
        row.id,
        ProviderId::KimiCode | ProviderId::Qwen | ProviderId::Zai | ProviderId::OpencodeGo
    ) {
        return Ok(proof::fallback());
    }
    let label = row.label;
    let platform = args["platform"]
        .as_str()
        .unwrap_or(if cfg!(target_os = "macos") {
            "mac"
        } else if cfg!(windows) {
            "windows"
        } else {
            "ubuntu"
        });
    let place = match platform {
        "mac" => "Mac",
        "windows" => "Windows",
        "ubuntu" => "Ubuntu",
        _ => return Ok(proof::fallback()),
    };
    let isolated = args.get("home").is_some();
    let home = args["home"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).ok())
        .unwrap_or_default();
    if proof::scope(|| json!(files::canonical_home(&home))) == proof::fallback() {
        return Ok(proof::fallback());
    }
    #[allow(unused_mut)]
    let mut now = UtcMs::now()?.get() as i64 / 1000;
    #[allow(unused_mut)]
    let mut endpoint = None;
    if args.get("endpoint").is_some() || args.get("now").is_some() {
        #[cfg(not(feature = "parity-fixtures"))]
        return Ok(proof::fallback());
        #[cfg(feature = "parity-fixtures")]
        {
            if !isolated {
                return Ok(proof::fallback());
            }
            if let Some(raw) = args["endpoint"].as_str() {
                let Ok(url) = reqwest::Url::parse(raw) else {
                    return Ok(proof::fallback());
                };
                if url.scheme() != "http"
                    || url.host_str() != Some("127.0.0.1")
                    || !url.username().is_empty()
                    || url.password().is_some()
                {
                    return Ok(proof::fallback());
                }
                endpoint = Some(raw.to_owned());
            }
            now = args["now"].as_i64().unwrap_or(now);
        }
    }
    if (args.get("account").is_some() && !args["credential"].is_object())
        || (args["credential"]
            .get("kind")
            .and_then(Value::as_str)
            .is_some_and(|k| k != "discover")
            && args.get("account").is_none())
    {
        return Ok(proof::fallback());
    }
    let selected = {
        let (provider, home, selector) = (
            provider.to_owned(),
            home.clone(),
            args["credential"].clone(),
        );
        crate::blocking(move || {
            Ok(proof::scope(|| {
                json!(credential_candidates(
                    &provider,
                    Path::new(&home),
                    &selector,
                    isolated
                ))
            }))
        })
        .await?
    };
    if selected == proof::fallback() {
        return Ok(selected);
    }
    let mut result = json!({"id":format!("plan-{provider}-{platform}"),"provider":provider,"providerLabel":label,"label":label,"email":null,"plan":null,"platform":platform,"source":format!("Local credential store on {place}"),"status":"unavailable","message":null,"fetchedAt":null,"sampledAt":null,"isActive":false,"windows":[],"capabilities":{"codexProfile":null,"claudeProfileId":null,"claudePlatforms":[]}});
    if let Some(account) = args.get("account") {
        let Some(id) = account.as_str() else {
            return Ok(proof::fallback());
        };
        let prefix = format!("{provider}:acct:");
        if id != format!("{provider}:usage")
            && !id.strip_prefix(&prefix).is_some_and(|s| {
                s.len() == 8
                    && s.bytes()
                        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            })
        {
            return Ok(proof::fallback());
        }
        result["id"] = json!(id);
    }
    let candidates = selected.as_array().cloned().unwrap_or_default();
    if candidates.is_empty() {
        result["message"] = json!(if args["credential"]
            .get("kind")
            .and_then(Value::as_str)
            .is_some_and(|k| k != "discover")
        {
            "The stored credential for this account could not be read."
        } else {
            "No saved credential was found in this computer's existing account stores."
        });
        return Ok(result);
    }
    let selected = if provider == "qwen" {
        candidates
            .iter()
            .find(|item| {
                item["secret"]
                    .as_str()
                    .and_then(|s| serde_json::from_str::<Value>(s).ok())
                    .is_some_and(|p| p["cookie"].as_str().is_some_and(|c| !c.trim().is_empty()))
            })
            .unwrap_or(&candidates[0])
            .clone()
    } else if provider == "kimi-code" {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64() * 1000.)
            .unwrap_or(0.);
        candidates
            .iter()
            .find(|item| {
                item["expires"]
                    .as_f64()
                    .is_none_or(|e| (if e > 100000000000. { e } else { e * 1000. }) > now_ms)
            })
            .unwrap_or(&candidates[0])
            .clone()
    } else {
        candidates[0].clone()
    };
    let Some(secret) = selected["secret"].as_str() else {
        return Ok(proof::fallback());
    };
    if let Some(expires) = selected["expires"].as_f64() {
        let seconds = if expires > 100000000000. {
            expires / 1000.
        } else {
            expires
        };
        let current = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.);
        if seconds <= current {
            result["source"] = json!(format!(
                "{} on {place}",
                selected["source"].as_str().unwrap_or("")
            ));
            result["email"] = selected["email"].clone();
            result["label"] = selected["email"]
                .as_str()
                .map_or(result["providerLabel"].clone(), |s| json!(s));
            result["status"] = json!("needs_sign_in");
            result["message"] = json!(
                "The saved Kimi Code sign-in has expired; its owning application must renew it."
            );
            result["fetchedAt"] = json!(
                chrono::DateTime::from_timestamp(now, 0)
                    .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
            );
            return Ok(result);
        }
    }
    result["source"] = json!(format!(
        "{} on {place}",
        selected["source"].as_str().unwrap_or("")
    ));
    result["email"] = selected["email"].clone();
    if let Some(email) = selected["email"].as_str() {
        result["label"] = json!(email);
    }
    let client = Client {
        client: reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| Failure::new(Cause::Bug, "HTTP client unavailable"))?,
        deadline: Instant::now() + Duration::from_secs(7),
        endpoint,
    };
    let bearer = format!("Bearer {secret}");
    let installation = aac_core::sha256_hex(home.as_bytes());
    let session = format!("ccs-usage-{}", &installation[..32]);
    let (url, headers) = match provider {
        "kimi-code" => (
            "https://api.kimi.com/coding/v1/usages",
            vec![("Authorization", bearer.as_str())],
        ),
        "zai" => (
            "https://api.z.ai/api/monitor/usage/quota/limit",
            vec![
                ("Authorization", secret),
                ("Content-Type", "application/json"),
            ],
        ),
        _ => (
            OPENCODE_GO_URL,
            vec![
                ("Authorization", bearer.as_str()),
                ("x-opencode-session", session.as_str()),
            ],
        ),
    };
    let outcome = if provider == "qwen" {
        qwen(&client, secret, now).await
    } else {
        match fetch(&client, url, &headers, now).await {
            Ok(payload) => proof::scope(|| parse::parse(provider, &payload)),
            Err(e) => e,
        }
    };
    if outcome == proof::fallback() {
        return Ok(outcome);
    }
    let stamp = chrono::DateTime::from_timestamp(now, 0)
        .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    result["fetchedAt"] = json!(stamp);
    if outcome.get("windows").is_some() {
        result["status"] = json!("ok");
        result["plan"] = outcome["plan"].clone();
        result["windows"] = outcome["windows"].clone();
        result["sampledAt"] = json!(stamp);
        if provider == "zai" {
            match fetch(
                &client,
                "https://api.z.ai/api/biz/customer-package-reset/list?targetType=PERSONAL",
                &[("Authorization", bearer.as_str())],
                now,
            )
            .await
            {
                Ok(payload) => {
                    let packs = proof::scope(|| parse::packs(&payload, now));
                    if packs == proof::fallback() {
                        return Ok(packs);
                    }
                    if let Some(packs) = packs.as_array() {
                        if let Some(windows) = result["windows"].as_array_mut() {
                            windows.extend(packs.iter().cloned());
                        }
                    } else {
                        result["message"] =
                            json!("Account usage is current; reset pack inventory is unavailable.");
                    }
                }
                Err(e) if e == proof::fallback() => return Ok(e),
                Err(_) => {
                    result["message"] =
                        json!("Account usage is current; reset pack inventory is unavailable.")
                }
            }
        }
    } else {
        result["status"] = outcome["status"].clone();
        result["message"] = outcome["message"].clone();
    }
    Ok(result)
}

fn form(pairs: &[(&str, String)]) -> String {
    let mut url =
        reqwest::Url::parse("http://localhost/").unwrap_or_else(|_| unreachable!("constant URL"));
    {
        let mut q = url.query_pairs_mut();
        for (k, v) in pairs {
            q.append_pair(k, v);
        }
    }
    url.query().unwrap_or("").to_owned()
}
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| (b as char).to_digit(16);
            if let (Some(a), Some(b)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((a * 16 + b) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
async fn fetch_text(
    client: &impl Http,
    url: &str,
    headers: &[(&str, &str)],
    _now: i64,
) -> Result<String, Value> {
    let response = client
        .get(url, headers, None)
        .await
        .map_err(|_| proof::fallback())?;
    if let Some(refusal) = refusal(url, response.status, &response.body) {
        return Err(error(refusal.status, refusal.message));
    }
    if response.body.len() > CAP {
        return Err(error(
            "error",
            "The usage service returned an oversized response.",
        ));
    }
    String::from_utf8(response.body).map_err(|_| {
        error(
            "error",
            "The usage service is unavailable or returned an invalid response.",
        )
    })
}
async fn qwen(client: &impl Http, secret: &str, now: i64) -> Value {
    let packed: Value = serde_json::from_str(secret).unwrap_or(Value::Null);
    let Some(cookie) = packed["cookie"].as_str().filter(|s| !s.trim().is_empty()) else {
        return error(
            "unavailable",
            "The saved Qwen API key has no console session; live token-plan usage requires its existing console cookie.",
        );
    };
    if cookie.len() > 32768 || cookie.bytes().any(|c| matches!(c, 0 | 10 | 13)) {
        return error("unavailable", "The saved Qwen console session is invalid.");
    }
    let base = packed
        .get("baseUrl")
        .and_then(Value::as_str)
        .unwrap_or("https://token-plan.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1")
        .trim_end_matches('/');
    let region = match base {
        "https://token-plan.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1" => "intl",
        "https://token-plan.cn-beijing.maas.aliyuncs.com/compatible-mode/v1" => "cn",
        _ => {
            return error(
                "unavailable",
                "The saved Qwen token-plan region is unsupported.",
            );
        }
    };
    let gateway_value = if packed.get("gatewayCookie").is_some() {
        &packed["gatewayCookie"]
    } else {
        &packed["cookie"]
    };
    let Some(gateway_cookie) = gateway_value
        .as_str()
        .filter(|s| s.len() <= 32768 && !s.bytes().any(|c| matches!(c, 0 | 10 | 13)))
    else {
        return error("unavailable", "The saved Qwen gateway session is invalid.");
    };
    let (origin, referer, action, gateway, cloud_region, cornerstone, token) = if region == "intl" {
        let info = match fetch(
            client,
            "https://home.qwencloud.com/tool/user/info.json",
            &[("Cookie", cookie)],
            now,
        )
        .await
        {
            Ok(v) => v,
            Err(e) => return e,
        };
        let Some(token) = info["data"]["secToken"].as_str().map(str::to_owned) else {
            return error(
                "needs_sign_in",
                "The saved Qwen console session has expired or is incomplete.",
            );
        };
        (
            "https://home.qwencloud.com",
            "https://home.qwencloud.com/analytics/token-plan/individual",
            "IntlBroadScopeAspnGateway",
            "https://cs-data.qwencloud.com/data/api.json",
            "ap-southeast-1",
            json!({"domain":"home.qwencloud.com","consoleSite":"QWENCLOUD","console":"ONE_CONSOLE","xsp_lang":"en-US","protocol":"V2","productCode":"p_efm"}),
            token,
        )
    } else {
        let referer = "https://bailian.console.aliyun.com/cn-beijing?tab=plan";
        let page = match fetch_text(
            client,
            referer,
            &[("Cookie", cookie), ("Accept", "text/html")],
            now,
        )
        .await
        {
            Ok(v) => v,
            Err(e) => return e,
        };
        let token = page.find("SEC_TOKEN:").and_then(|at| {
            let rest = page[at + 10..].trim_start_matches([' ', '\t', '\r', '\n']);
            rest.strip_prefix('"')
                .and_then(|rest| rest.find('"').map(|end| rest[..end].to_owned()))
        });
        let Some(token) = token else {
            return error(
                "needs_sign_in",
                "The saved Qwen console session has expired or is incomplete.",
            );
        };
        let trace = format!(
            "{:x}",
            aac_core::sha256_hex(format!("{now}:{page}").as_bytes())
                .as_bytes()
                .iter()
                .take(16)
                .fold(0u128, |a, b| a << 8 | *b as u128)
        );
        let trace = format!(
            "{}-{}-{}-{}-{}",
            &trace[0..8],
            &trace[8..12],
            &trace[12..16],
            &trace[16..20],
            &trace[20..32]
        );
        (
            "https://bailian.console.aliyun.com",
            referer,
            "BroadScopeAspnGateway",
            "https://bailian-cs.console.aliyun.com/data/api.json",
            "cn-beijing",
            json!({"feTraceId":trace,"feURL":format!("{referer}#/efm/subscription/token-plan/personal"),"protocol":"V2","console":"ONE_CONSOLE","productCode":"p_efm","switchUserType":3,"domain":"bailian.console.aliyun.com","consoleSite":"BAILIAN_ALIYUN","userNickName":"","userPrincipalName":"","xsp_lang":"zh-CN"}),
            token,
        )
    };
    if token.is_empty() || token.len() > 16384 {
        return error(
            "needs_sign_in",
            "The saved Qwen console session has expired or is incomplete.",
        );
    }
    let mut headers = vec![
        ("Content-Type", "application/x-www-form-urlencoded"),
        ("Origin", origin),
        ("Referer", referer),
        ("X-Requested-With", "XMLHttpRequest"),
    ];
    if !gateway_cookie.is_empty() {
        headers.push(("Cookie", gateway_cookie));
    }
    let mut csrf = None;
    for part in gateway_cookie.split(';') {
        let mut pieces = part.trim().splitn(2, '=');
        let name = pieces.next().unwrap_or("");
        let value = pieces.next().unwrap_or("");
        if matches!(name, "login_aliyunid_csrf" | "csrf")
            && !value.bytes().any(|b| matches!(b, b'\r' | b'\n'))
        {
            let decoded = percent_decode(value);
            if decoded.bytes().any(|b| matches!(b, b'\r' | b'\n' | 0)) {
                return error("unavailable", "The saved Qwen console session is invalid.");
            }
            csrf = Some(decoded);
            break;
        }
    }
    let csrf_text;
    if let Some(value) = csrf {
        csrf_text = value;
        headers.push(("x-xsrf-token", &csrf_text));
        headers.push(("x-csrf-token", &csrf_text));
    }
    let mut payloads = Vec::new();
    for suffix in ["usage", "addon/list", "subscription", "quota-config"] {
        let endpoint = format!("zeldaHttp.apikeyMgr./tokenplan/personal/api/v2/{suffix}");
        let mut data = json!({"cornerstoneParam":cornerstone});
        if suffix == "subscription" && region == "intl" {
            data["commodityCode"] = json!("sfm_tokenplansolo_public_intl");
        }
        if suffix == "addon/list" {
            data["commodityCode"] = json!(format!(
                "sfm_tokenplansoloaddon_public_{}",
                if region == "intl" { "intl" } else { "cn" }
            ));
            data["status"] = json!(["ACTIVE"]);
            data["pageNum"] = json!(1);
            data["pageSize"] = json!(10);
        }
        let params = json!({"Api":endpoint,"Data":data,"V":"1.0"});
        let query = form(&[
            ("product", "sfm_bailian".into()),
            ("action", action.into()),
            ("api", endpoint),
        ]);
        let body = form(&[
            ("product", "sfm_bailian".into()),
            ("action", action.into()),
            ("region", cloud_region.into()),
            ("sec_token", token.clone()),
            ("params", params.to_string()),
        ]);
        let url = format!("{gateway}?{query}");
        match fetch_body(client, &url, &headers, now, Some(body.as_bytes())).await {
            Ok(v) => payloads.push(v),
            Err(e) if suffix == "usage" || e == proof::fallback() => return e,
            Err(_) => payloads.push(Value::Null),
        }
    }
    proof::scope(|| parse::qwen(&payloads))
}

#[cfg(test)]
mod table_tests {
    use super::*;

    fn ask(provider: &str) -> Result<Value, Failure> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime");
        runtime.block_on(run_inner(
            &json!({"provider": provider, "home": "/nonexistent-aac-l4"}),
        ))
    }

    #[test]
    fn an_unproven_quota_request_is_refused_never_a_python_fallback() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime");
        let answer = runtime.block_on(run(&json!({"provider": "kimi-code", "extra": 1})));
        assert!(
            matches!(answer, Err(ref failure) if failure.cause == Cause::Refused),
            "{answer:?}"
        );
    }

    #[test]
    fn synthetic_quota_row_declines_and_unknown_ids_are_refused() {
        assert!(ask("retired-provider").is_err());
        assert!(ask("claude").is_err(), "a provider without quota: true");
        let synthetic = ask("zz-synthetic");
        if aac_providers::SYNTHETIC {
            assert_eq!(synthetic.ok(), Some(proof::fallback()));
        } else {
            assert!(synthetic.is_err());
        }
    }

    #[test]
    fn retry_after_policy_is_the_tables() {
        assert_eq!(retry(None, 0.0), 600.0);
        assert_eq!(retry(Some("5"), 0.0), 30.0);
        assert_eq!(retry(Some("999999"), 0.0), 86400.0);
        assert_eq!(retry(Some("120"), 0.0), 120.0);
    }
}

#[cfg(test)]
mod publication_tests {
    use super::*;
    #[test]
    fn account_email_keeps_identity_without_exempting_credentials_or_other_fields() {
        let email = "reader@example.test";
        let safe = publish(json!({"email":email,"label":email,"message":email}));
        assert_eq!(safe["email"], email);
        assert_eq!(safe["label"], email);
        assert_eq!(safe["message"], "error");
        let secret_address = format!("sk-ant-{}@example.test", "a".repeat(32));
        let refused = publish(json!({"email":secret_address,"label":secret_address}));
        assert_eq!(refused["email"], "error");
        assert_eq!(refused["label"], "error");
    }

    #[test]
    fn every_text_field_passes_the_shared_scrub_and_uncheckable_text_is_dropped() {
        let raw = json!({"message":"{\"access_token\":\"fixture-dummy-token\"}","windows":[{"label":"x".repeat(4097)}],"source":"[redacted]","status":"error"});
        let published = publish(raw);
        assert_eq!(published["message"], "error");
        assert_eq!(published["windows"][0]["label"], "error");
        assert_eq!(published["status"], "error");
        assert_eq!(published["source"], "error");
        assert!(!published.to_string().contains("fixture-dummy-token"));
    }

    #[test]
    fn quota_read_uses_pasted_qwen_web_session_without_python_fallback() {
        let dir = aac_test_support::tempfile::tempdir().expect("tempdir");
        let ccs = dir.path().join(".ccs");
        let raw_cookie = "login_aliyunid_ticket=fixture-ticket; login_aliyunid_csrf=tok%2B1%3D%3D";
        let parsed = aac_files::web_session::parse_pasted(
            aac_files::web_session::Surface::Qwen,
            raw_cookie,
            &aac_files::web_session::PasteOptions {
                region: Some("intl".into()),
                ..Default::default()
            },
            "2026-11-26T12:00:00Z",
        )
        .expect("parse");
        aac_files::web_session::save_as_agent(&ccs, aac_files::web_session::Surface::Qwen, &parsed)
            .expect("save");
        let found = credential_candidates("qwen", dir.path(), &json!({"kind": "discover"}), true)
            .into_iter()
            .next()
            .expect("pasted candidate");
        assert_eq!(found["source"], "Pasted Qwen console session");
        assert!(
            found["secret"]
                .as_str()
                .is_some_and(|s| s.contains("fixture-ticket"))
        );
        assert_ne!(found, proof::fallback());
    }
}

#[cfg(test)]
mod refusal_tests {
    use super::*;

    struct Answer {
        status: u16,
        retry: Option<String>,
        body: Vec<u8>,
    }

    impl Http for Answer {
        async fn get(
            &self,
            _url: &str,
            _headers: &[(&str, &str)],
            _body: Option<&[u8]>,
        ) -> Result<Response, ()> {
            Ok(Response {
                status: self.status,
                retry: self.retry.clone(),
                body: self.body.clone(),
            })
        }
    }

    fn read(status: u16, body: &str) -> Result<Value, Value> {
        let answer = Answer {
            status,
            retry: None,
            body: body.as_bytes().to_vec(),
        };
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime")
            .block_on(fetch_body(&answer, OPENCODE_GO_URL, &[], 0, None))
    }

    const ENTITLEMENT: &str = r#"{"type":"error","error":{"type":"EntitlementError","message":"OpenCode Go subscription required."}}"#;

    #[test]
    fn an_entitlement_refusal_reports_an_ended_subscription_without_repeating_the_provider() {
        let refused = read(403, ENTITLEMENT).expect_err("a refused reading");
        assert_eq!(
            refused["message"],
            "The configured account subscription is inactive."
        );
        assert_eq!(refused["status"], "error");
        assert!(!refused.to_string().contains("subscription required"));
        let words = refusal(OPENCODE_GO_URL, 403, ENTITLEMENT.as_bytes()).expect("a refusal");
        assert_eq!(words.failure_code, Some("inactive_subscription"));
        assert!(!words.retry_after);
        assert!(
            !words.credential_rejected,
            "an ended plan is not a rejected credential"
        );
        let elsewhere = refusal(
            "https://api.kimi.com/coding/v1/usages",
            403,
            ENTITLEMENT.as_bytes(),
        )
        .expect("a refusal");
        assert_eq!(
            elsewhere.message, "The configured account subscription is inactive.",
            "the sentence is true for any address, not only OpenCode Go"
        );
        assert_eq!(elsewhere.failure_code, Some("inactive_subscription"));
    }

    #[test]
    fn a_403_without_an_entitlement_error_keeps_todays_sentence() {
        let other = r#"{"type":"error","error":{"type":"Forbidden","message":"no"}}"#;
        assert_eq!(
            read(403, other).expect_err("a refused reading")["message"],
            "OpenCode Go usage access is unavailable; the saved key's sign-in status could not be verified."
        );
        let answer = Answer {
            status: 403,
            retry: None,
            body: other.as_bytes().to_vec(),
        };
        let elsewhere = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime")
            .block_on(fetch_body(
                &answer,
                "https://api.kimi.com/coding/v1/usages",
                &[],
                0,
                None,
            ))
            .expect_err("a refused reading");
        assert_eq!(
            elsewhere["message"],
            "The saved account cannot access this plan's usage."
        );
        assert_eq!(elsewhere["status"], "needs_sign_in");
    }

    #[test]
    fn only_the_documented_expired_code_says_the_key_expired() {
        const EXPIRED: &str =
            r#"{"error":{"code":"api_key_expired","message":"API key expired."}}"#;
        let expired = refusal(OPENCODE_GO_URL, 401, EXPIRED.as_bytes()).expect("a refusal");
        assert!(expired.credential_rejected, "the provider rejected the key");
        assert!(expired.expired, "the body names the expired key");
        assert_eq!(expired.status, "needs_sign_in");
        let other = r#"{"error":{"code":"invalid_api_key","message":"no"}}"#;
        assert!(
            !refusal(OPENCODE_GO_URL, 401, other.as_bytes())
                .expect("a refusal")
                .expired,
            "another 401 code keeps today's words"
        );
        assert!(
            !refusal(OPENCODE_GO_URL, 401, b"")
                .expect("a refusal")
                .expired,
            "an empty body keeps today's words"
        );
        assert!(
            !refusal(OPENCODE_GO_URL, 401, br#"{"error":{"code":"api_key_exp"#)
                .expect("a refusal")
                .expired,
            "a cut-off body keeps today's words"
        );
        let oversized = format!(
            "{{\"error\":{{\"code\":\"api_key_expired\"}},\"pad\":\"{}\"}}",
            "x".repeat(CAP + 1)
        );
        assert!(
            !refusal(OPENCODE_GO_URL, 401, oversized.as_bytes())
                .expect("a refusal")
                .expired,
            "a body over the reader's cap keeps today's words"
        );
        assert!(
            !refusal(OPENCODE_GO_URL, 403, EXPIRED.as_bytes())
                .expect("a refusal")
                .expired,
            "only a 401 carries this"
        );
    }

    #[test]
    fn a_401_still_names_the_rejected_credential_and_a_429_still_asks_to_slow_down() {
        let rejected = read(401, "").expect_err("a refused reading");
        assert!(
            refusal(OPENCODE_GO_URL, 401, b"")
                .expect("a refusal")
                .credential_rejected,
            "the provider rejected the credential itself"
        );
        assert!(
            !refusal(OPENCODE_GO_URL, 403, b"")
                .expect("a refusal")
                .credential_rejected,
            "a 403 is not proof of a dead key"
        );
        let fireworks_403 =
            refusal("https://api.fireworks.ai/verifyApiKey", 403, b"").expect("403 refusal");
        assert!(fireworks_403.credential_rejected);
        assert_eq!(fireworks_403.status, "needs_sign_in");
        assert_eq!(rejected["status"], "needs_sign_in");
        assert_eq!(
            rejected["message"],
            "The saved credential was rejected by the usage service."
        );
        let busy = read(429, "").expect_err("a refused reading");
        assert_eq!(busy["status"], "error");
        assert_eq!(
            busy["message"],
            "The usage service asked to slow down; try again later."
        );
    }

    #[test]
    fn a_usage_answer_is_read_as_a_reading() {
        let body = r#"{"usage":{"rolling":{"status":"ok","percent":30,"resetsAt":"2026-11-21T15:00:00.000Z"},"weekly":{"status":"rate-limited","percent":100,"resetsAt":"2026-11-23T00:00:00.000Z"},"monthly":{"status":"ok","percent":50,"resetsAt":"2026-12-01T00:00:00.000Z"}}}"#;
        let answer = read(200, body).expect("a reading");
        assert_eq!(answer["usage"]["monthly"]["percent"], 50);
        assert_ne!(answer, proof::fallback());
    }
}

#[cfg(all(test, feature = "parity-fixtures", unix))]
mod stand_in_tests {
    use super::*;
    use std::io::{Read as _, Write as _};
    use std::os::unix::fs::PermissionsExt;

    fn serve_once(response: Vec<u8>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("address");
        std::thread::spawn(move || {
            let Ok((mut socket, _)) = listener.accept() else {
                return;
            };
            let mut request = [0u8; 4096];
            let _ = socket.read(&mut request);
            let _ = socket.write_all(&response);
            let _ = socket.flush();
        });
        format!("http://{addr}/usage")
    }

    fn answer(status: &str, body: &str) -> Vec<u8> {
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    }

    fn row_for(endpoint: String) -> Value {
        let dir = tempfile::tempdir().expect("home");
        let home = dir.path().canonicalize().expect("canonical home");
        let keys = home.join(".ccs/account-usage/keys");
        std::fs::create_dir_all(&keys).expect("keys folder");
        std::fs::set_permissions(&keys, std::fs::Permissions::from_mode(0o700))
            .expect("folder mode");
        let key = keys.join("opencode-go-aaaaaaaa.json");
        std::fs::write(
            &key,
            json!({
                "version":1, "provider":"opencode-go", "keyId":"aaaaaaaa",
                "secret":"sk-opencode-go-fixture-aaaaaaaa"
            })
            .to_string(),
        )
        .expect("key file");
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).expect("key mode");
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime")
            .block_on(run_inner(&json!({
                "provider":"opencode-go","platform":"ubuntu","home":home.to_string_lossy(),
                "endpoint":endpoint,"now":1_791_979_200_i64,
                "credential":{"kind":"aac-key","keyId":"aaaaaaaa"},
                "account":"opencode-go:acct:aaaaaaaa"
            })))
            .expect("row")
    }

    #[test]
    fn a_stand_in_entitlement_refusal_reaches_the_row_sentence() {
        let body = r#"{"type":"error","error":{"type":"EntitlementError","message":"OpenCode Go subscription required."}}"#;
        let row = row_for(serve_once(answer("403 Forbidden", body)));
        assert_eq!(row["status"], "error", "{row}");
        assert_eq!(
            row["message"],
            "The configured account subscription is inactive."
        );
    }

    #[test]
    fn a_stand_in_403_without_an_entitlement_error_keeps_todays_sentence() {
        let body = r#"{"type":"error","error":{"type":"Forbidden","message":"no"}}"#;
        let row = row_for(serve_once(answer("403 Forbidden", body)));
        assert_eq!(
            row["message"],
            "OpenCode Go usage access is unavailable; the saved key's sign-in status could not be verified."
        );
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod rev1_quota_body {
    use super::*;
    use std::io::{Read as _, Write as _};

    #[derive(Clone, Copy)]
    enum Body {
        Whole,
        Huge,
        BrokenOff,
        Stalled,
    }

    fn serve(status: &'static str, extra: &'static str, body: Body) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let Ok((mut socket, _)) = listener.accept() else {
                return;
            };
            let mut request = [0u8; 4096];
            let _ = socket.read(&mut request);
            let length = match body {
                Body::Whole => 2,
                Body::Huge => 2 * 1024 * 1024,
                Body::BrokenOff | Body::Stalled => 100,
            };
            let head = format!(
                "HTTP/1.1 {status}\r\n{extra}Content-Length: {length}\r\nConnection: close\r\n\r\n"
            );
            let _ = socket.write_all(head.as_bytes());
            match body {
                Body::Whole => {
                    let _ = socket.write_all(b"{}");
                }
                Body::Huge => {
                    let _ = socket.write_all(&vec![b'x'; 2 * 1024 * 1024]);
                }
                Body::BrokenOff => {
                    let _ = socket.write_all(b"{\"err");
                }
                Body::Stalled => {
                    let _ = socket.write_all(b"{\"err");
                    let _ = socket.flush();
                    std::thread::sleep(std::time::Duration::from_secs(9));
                }
            }
            let _ = socket.flush();
        });
        format!("http://{address}/usage")
    }

    fn run<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    fn ask(status: &'static str, extra: &'static str, body: Body) -> Value {
        let client = Client {
            client: reqwest::Client::new(),
            deadline: Instant::now() + Duration::from_secs(7),
            endpoint: Some(serve(status, extra, body)),
        };
        let started = Instant::now();
        let answer = run(fetch_body(&client, OPENCODE_GO_URL, &[], 0, None));
        println!("elapsed {:?}", started.elapsed());
        answer.expect_err("refused")
    }

    fn rejected(body: Body) {
        let error = ask("401 Unauthorized", "", body);
        assert_eq!(
            error["message"],
            "The saved credential was rejected by the usage service."
        );
    }

    fn limited(body: Body) {
        let error = ask("429 Too Many Requests", "Retry-After: 120\r\n", body);
        assert_eq!(
            error["message"],
            "The usage service asked to slow down; try again later."
        );
    }

    #[test]
    fn rev1_b1_quota_401_with_a_broken_off_body_is_still_refused() {
        rejected(Body::BrokenOff);
    }
    #[test]
    fn rev1_b1_quota_401_with_a_stalled_body_is_still_refused() {
        rejected(Body::Stalled);
    }
    #[test]
    fn rev1_b1_quota_429_with_a_broken_off_body_still_asks_to_slow_down() {
        limited(Body::BrokenOff);
    }
    #[test]
    fn rev1_b2_quota_401_with_a_whole_body_is_refused() {
        rejected(Body::Whole);
    }
    #[test]
    fn rev1_b2_quota_401_with_a_huge_body_is_refused() {
        rejected(Body::Huge);
    }
    #[test]
    fn rev1_b2_quota_429_with_a_whole_body_asks_to_slow_down() {
        limited(Body::Whole);
    }
}
