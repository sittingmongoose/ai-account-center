use crate::reset_rules::{Claim, End, rules};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub type Result<T> = std::result::Result<T, &'static str>;

fn hash(v: &str) -> String {
    Sha256::digest(v.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
fn encode<T: Serialize>(v: &T) -> Result<String> {
    serde_json::to_string(v).map_err(|_| "shape")
}
fn sql<T>(v: rusqlite::Result<T>) -> Result<T> {
    v.map_err(|_| "storage-unavailable")
}
fn opaque(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub use crate::reset_inventory::{Grant, Identity, ReadTicket, Snapshot};
impl Identity {
    pub(crate) fn lock_key(&self) -> Result<String> {
        Ok(hash(&encode(&(&self.provider, &self.account, &self.organization))?))
    }
}
impl ReadTicket {
    fn order(&self) -> Option<i64> {
        self.sequence
            .parse::<i64>()
            .ok()
            .filter(|n| *n > 0 && n.to_string() == self.sequence && opaque(&self.route_key))
    }
}
#[derive(Clone, Copy)]
struct Sent {
    at_ms: i64,
    read_order: i64,
}
impl Snapshot {
    fn order(&self) -> Option<i64> {
        self.read_ticket
            .as_ref()
            .filter(|ticket| ticket.capture_version == 1)
            .and_then(ReadTicket::order)
    }
    fn validate(&self, now: i64) -> Result<()> {
        if self.account_label.len() > 254 || self.account_label.chars().any(|c| c.is_control()) {
            return Err("shape");
        }
        if self.observed_at_ms > now || now - self.observed_at_ms > 30_000 {
            return Err("stale-inventory");
        }
        if rules(&self.identity.provider).is_none() && self.identity.provider != "qwen" {
            return Err("shape");
        }
        if self.grants.len() > 256
            || self.identity.account.is_empty()
            || self.identity.profile.is_empty()
            || self.identity.host.is_empty()
        {
            return Err("shape");
        }
        if self.windows.keys().any(|k| {
            k.is_empty()
                || k.len() > 64
                || !k
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        }) {
            return Err("shape");
        }
        if self
            .windows
            .values()
            .any(|v| !v.is_finite() || !(0.0..=100.0).contains(v))
        {
            return Err("shape");
        }
        let mut ids = std::collections::HashSet::new();
        for g in &self.grants {
            if g.left > 1000 || g.kind.len() > 64 || g.clears.len() > 16 || g.clears.iter().any(|s| s.len() > 64) {
                return Err("shape");
            }
            if let Some(id) = &g.id
                && (id.is_empty()
                    || id.len() > 256
                    || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                    || !ids.insert(id))
            {
                return Err("shape");
            }
        }
        Ok(())
    }
}
fn blocked(s: &Snapshot, g: &Grant, now: i64) -> Option<&'static str> {
    let Some(r) = rules(&s.identity.provider) else {
        return Some("provider-read-only");
    };
    if r.kind(g).is_none() {
        return Some("unknown-grant-kind");
    }
    if g.id.is_none() {
        return Some("exact-grant-unavailable");
    }
    if let Some(reason) = r.grant_id_refusal(g) {
        return Some(reason);
    }
    if !s.executor_ready {
        return Some("credential-host-unavailable");
    }
    if let Some(reason) = r.identity_refusal(s) {
        return Some(reason);
    }
    if g.expires_at_ms.is_some_and(|v| v <= now) || g.left == 0 {
        return Some("grant-unavailable");
    }
    if !g.usable {
        return Some(r.unusable_reason(g));
    }
    r.blocked(s, g)
}
fn public(s: &Snapshot, g: &Grant, key: &str, now: i64) -> Value {
    let kind = rules(&s.identity.provider).and_then(|r| r.kind(g));
    let (label, text) = kind.unwrap_or(("Other reset", "AAC does not know what this refills yet."));
    let known = kind.is_some();
    let words = if known { None } else { g.words.as_deref() };
    let named = rules(&s.identity.provider).and_then(|r| r.label(g));
    let mut row = json!({"grantKey":key,"kind":if known{g.kind.as_str()}else{"unknown"},"label":named.unwrap_or(label),"refillsText":text,"providerWords":words,"resetsLeft":g.left,"expiresAtMs":g.expires_at_ms,"claimable":blocked(s,g,now).is_none(),"claimBlockedReason":blocked(s,g,now)});
    if let Some(refills) = &g.refills {
        row["refills"] = json!(refills);
    }
    row
}
fn public_used(g: &Grant, key: &str, at: i64, source: &str) -> Value {
    let kind = rules("zai").and_then(|r| r.kind(g));
    let (label, text) = kind.unwrap_or(("Other reset", "AAC does not know what this refills yet."));
    let known = kind.is_some();
    let words = if known { None } else { g.words.as_deref() };
    json!({"grantKey":key,"kind":if known{g.kind.as_str()}else{"unknown"},"label":label,"refillsText":text,"providerWords":words,"resetsLeft":0,"expiresAtMs":Value::Null,"lastUsedAtMs":at,"lastUsedSource":source,"claimable":false,"claimBlockedReason":"grant-unavailable"})
}
fn used_row_kind(row: &Value, now: i64) -> Option<String> {
    if row["resetsLeft"].as_u64()? != 0 || row["expiresAtMs"].as_i64().is_some_and(|expires| expires <= now) {
        return None;
    }
    let kind = row["kind"].as_str()?;
    if kind == "unknown" {
        let words = row["providerWords"]
            .as_str()
            .filter(|words| !words.is_empty())
            .or_else(|| row["label"].as_str())
            .unwrap_or("");
        Some(format!("unknown:{words}"))
    } else {
        Some(kind.to_owned())
    }
}
fn collapse_used_rows(rows: Vec<Value>, now: i64) -> Vec<Value> {
    let mut best: std::collections::HashMap<String, (usize, i64, bool)> = std::collections::HashMap::new();
    for (index, row) in rows.iter().enumerate() {
        if row["lastUsedAtMs"].as_i64().is_none() {
            continue;
        }
        let Some(kind) = used_row_kind(row, now) else {
            continue;
        };
        let source = row["lastUsedSource"].as_str().unwrap_or("");
        let group = format!("{kind}\u{0}{source}");
        let at = row["lastUsedAtMs"].as_i64().unwrap_or(i64::MIN);
        let claim = source == "claim";
        let replace = best
            .get(&group)
            .is_none_or(|(_, best_at, best_claim)| (at, claim) > (*best_at, *best_claim));
        if replace {
            best.insert(group, (index, at, claim));
        }
    }
    rows.into_iter()
        .enumerate()
        .filter(|(index, row)| {
            if row["lastUsedAtMs"].as_i64().is_none() {
                return true;
            }
            let Some(kind) = used_row_kind(row, now) else {
                return true;
            };
            let source = row["lastUsedSource"].as_str().unwrap_or("");
            let group = format!("{kind}\u{0}{source}");
            best.get(&group).is_some_and(|best| best.0 == *index)
        })
        .map(|(_, row)| row)
        .collect()
}
fn verification_keys(g: &Grant) -> impl Iterator<Item = &str> {
    let weekly_giveback = (g.kind == "fable" && !g.clears.iter().any(|k| k == "seven_day")).then_some("seven_day");
    g.clears.iter().map(String::as_str).chain(weekly_giveback)
}

fn usage(s: &Snapshot, g: &Grant) -> Vec<Value> {
    verification_keys(g)
        .filter_map(|k| s.windows.get(k).map(|v| json!({"id":k,"usedPercent":v})))
        .collect()
}
fn fingerprint(s: &Snapshot, g: &Grant) -> Result<String> {
    Ok(hash(&encode(&(
        s.identity.clone(),
        g.clone(),
        s.executor_ready,
        &s.source_binding,
        &s.account_label,
    ))?))
}

#[derive(Clone, Copy)]
enum CapturePolicy<'a> {
    Primary,
    Fallback { expected: Option<(&'a str, &'a str)> },
}

pub struct Store {
    db: Connection,
    path: PathBuf,
    clock: fn(i64) -> Result<i64>,
}
impl Store {
    pub fn open_with_clock(path: &Path, clock: fn(i64) -> Result<i64>) -> Result<Self> {
        let mut store = Self::open(path)?;
        store.clock = clock;
        Ok(store)
    }
    pub fn open(path: &Path) -> Result<Self> {
        if let Ok(meta) = std::fs::symlink_metadata(path)
            && (meta.file_type().is_symlink() || !meta.is_file())
        {
            return Err("unsafe-storage");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Some(parent) = path.parent() {
                let meta = std::fs::symlink_metadata(parent).map_err(|_| "unsafe-storage")?;
                if meta.file_type().is_symlink() || meta.permissions().mode() & 0o077 != 0 {
                    return Err("unsafe-storage");
                }
            }
        }
        let mut db = sql(Connection::open(path))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                .map_err(|_| "storage-unavailable")?;
        }
        sql(db.busy_timeout(std::time::Duration::from_secs(5)))?;
        sql(db.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL;"))?;
        let tx = sql(db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate))?;
        sql(tx.execute_batch("CREATE TABLE IF NOT EXISTS aliases(account TEXT PRIMARY KEY, lock_key TEXT NOT NULL, binding_revision INTEGER NOT NULL DEFAULT 0);
            CREATE TABLE IF NOT EXISTS targets(key TEXT PRIMARY KEY, account TEXT NOT NULL, snapshot TEXT NOT NULL, grant_json TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS confirmations(token TEXT PRIMARY KEY, caller TEXT NOT NULL, account TEXT NOT NULL, target TEXT NOT NULL, fingerprint TEXT NOT NULL, expires INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS attempts(key TEXT PRIMARY KEY, account TEXT NOT NULL, target TEXT NOT NULL, before_json TEXT NOT NULL, grant_json TEXT NOT NULL, outcome TEXT NOT NULL, pending INTEGER NOT NULL, created INTEGER NOT NULL, lock_key TEXT NOT NULL, provider_success INTEGER NOT NULL DEFAULT 0);
            CREATE TABLE IF NOT EXISTS zai_sends(attempt TEXT PRIMARY KEY, started_ms INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS agy_sends(attempt TEXT PRIMARY KEY, started_ms INTEGER NOT NULL, read_order INTEGER NOT NULL);
            CREATE UNIQUE INDEX IF NOT EXISTS pending_account ON attempts(lock_key) WHERE pending=1;
            CREATE TABLE IF NOT EXISTS holds(account TEXT PRIMARY KEY, until_ms INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS history(seq INTEGER PRIMARY KEY, at_ms INTEGER NOT NULL, account_hash TEXT NOT NULL, event TEXT NOT NULL, target_hash TEXT NOT NULL, outcome TEXT NOT NULL, details TEXT NOT NULL DEFAULT '{}');
            CREATE TABLE IF NOT EXISTS budgets(account TEXT NOT NULL, at_ms INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS zai_seen_uses(account TEXT NOT NULL, used_at_ms INTEGER NOT NULL, before_ms INTEGER NOT NULL, after_ms INTEGER NOT NULL, PRIMARY KEY(account, used_at_ms));
            CREATE TABLE IF NOT EXISTS zai_reading_state(account TEXT PRIMARY KEY, sampled_at_ms INTEGER NOT NULL, plan TEXT NOT NULL, weekly_used REAL NOT NULL, weekly_reset_ms INTEGER NOT NULL, pack_left REAL NOT NULL, pack_total REAL NOT NULL, pack_expiry_ms INTEGER);
            CREATE TRIGGER IF NOT EXISTS history_no_delete BEFORE DELETE ON history BEGIN SELECT RAISE(ABORT,'permanent audit'); END;
            CREATE TRIGGER IF NOT EXISTS history_no_update BEFORE UPDATE ON history BEGIN SELECT RAISE(ABORT,'permanent audit'); END;"))?;
        let has_binding_revision = {
            let mut stmt = sql(tx.prepare("PRAGMA table_info(aliases)"))?;
            let columns = sql(stmt.query_map([], |r| r.get::<_, String>(1)))?;
            let mut found = false;
            for column in columns {
                found |= sql(column)? == "binding_revision";
            }
            found
        };
        if !has_binding_revision {
            sql(tx.execute_batch("ALTER TABLE aliases ADD COLUMN binding_revision INTEGER NOT NULL DEFAULT 0"))?;
        }
        sql(tx.execute_batch("CREATE TABLE IF NOT EXISTS reset_clock(singleton INTEGER PRIMARY KEY CHECK(singleton=1), value INTEGER NOT NULL);
            INSERT OR IGNORE INTO reset_clock SELECT 1,COALESCE(MAX(seq),0) FROM history;
            CREATE TABLE IF NOT EXISTS reset_revisions(lock_key TEXT PRIMARY KEY, revision INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS claim_tokens(token TEXT PRIMARY KEY, lock_key TEXT NOT NULL, expires INTEGER NOT NULL);
            CREATE INDEX IF NOT EXISTS claim_tokens_account ON claim_tokens(lock_key);
            CREATE TABLE IF NOT EXISTS source_read_clock(singleton INTEGER PRIMARY KEY CHECK(singleton=1), value INTEGER NOT NULL);
            INSERT OR IGNORE INTO source_read_clock VALUES(1,0);
            CREATE TABLE IF NOT EXISTS read_ticket_counters(account TEXT PRIMARY KEY, value INTEGER NOT NULL CHECK(value>0));
            CREATE TABLE IF NOT EXISTS route_read_fences(account TEXT PRIMARY KEY, ticket INTEGER NOT NULL CHECK(ticket>0));
            CREATE TABLE IF NOT EXISTS route_capture_bindings(account TEXT PRIMARY KEY, lock_key TEXT NOT NULL, since_ticket INTEGER NOT NULL, account_changed INTEGER NOT NULL);
            DROP TABLE IF EXISTS route_sources;"))?;
        let missing = {
            let mut stmt = sql(tx.prepare("SELECT c.token,c.expires,t.snapshot FROM confirmations c JOIN targets t ON t.key=c.target WHERE NOT EXISTS(SELECT 1 FROM claim_tokens k WHERE k.token=c.token)"))?;
            let rows = sql(stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))
            }))?;
            let mut missing = vec![];
            for row in rows {
                missing.push(sql(row)?);
            }
            missing
        };
        for (token, expires, snapshot) in missing {
            let canonical = Self::canonical(&serde_json::from_str(&snapshot).map_err(|_| "shape")?)?;
            sql(tx.execute(
                "INSERT INTO claim_tokens VALUES(?,?,?)",
                params![token, canonical, expires],
            ))?;
            Self::advance(&tx, &canonical)?;
        }
        sql(tx.commit())?;
        Ok(Self {
            db,
            path: path.to_path_buf(),
            clock: Ok,
        })
    }
    fn audit(
        tx: &Connection,
        now: i64,
        account: &str,
        event: &str,
        target: &str,
        outcome: &str,
        details: Value,
    ) -> Result<()> {
        sql(tx.execute(
            "INSERT INTO history(at_ms,account_hash,event,target_hash,outcome,details) VALUES(?,?,?,?,?,?)",
            params![now, hash(account), event, hash(target), outcome, encode(&details)?],
        ))?;
        let canonical = if event == "verification" {
            sql(
                tx.query_row("SELECT lock_key FROM attempts WHERE key=?", [target], |r| {
                    r.get::<_, String>(0)
                }),
            )?
        } else {
            let stored: String = sql(tx.query_row("SELECT snapshot FROM targets WHERE key=?", [target], |r| r.get(0)))?;
            Self::canonical(&serde_json::from_str(&stored).map_err(|_| "shape")?)?
        };
        Self::advance(tx, &canonical)?;
        Ok(())
    }
    fn advance(db: &Connection, canonical: &str) -> Result<i64> {
        let revision = sql(db.query_row(
            "UPDATE reset_clock SET value=value+1 WHERE singleton=1 RETURNING value",
            [],
            |r| r.get::<_, i64>(0),
        ))?;
        sql(db.execute(
            "INSERT INTO reset_revisions VALUES(?,?) ON CONFLICT(lock_key) DO UPDATE SET revision=excluded.revision",
            params![canonical, revision],
        ))?;
        Ok(revision)
    }

    fn expire_tokens(db: &Connection, now: i64) -> Result<()> {
        let accounts = {
            let mut stmt = sql(db.prepare("SELECT DISTINCT lock_key FROM claim_tokens WHERE expires<=?"))?;
            let rows = sql(stmt.query_map([now], |r| r.get::<_, String>(0)))?;
            let mut accounts = vec![];
            for row in rows {
                accounts.push(sql(row)?);
            }
            accounts
        };
        sql(db.execute("DELETE FROM confirmations WHERE expires<=?", [now]))?;
        sql(db.execute("DELETE FROM claim_tokens WHERE expires<=?", [now]))?;
        for canonical in accounts {
            Self::advance(db, &canonical)?;
        }
        Ok(())
    }

    fn evidence(db: &Connection, canonical: &str) -> Result<Value> {
        let revision: i64 = sql(db.query_row("SELECT COALESCE((SELECT revision FROM reset_revisions WHERE lock_key=?),(SELECT value FROM reset_clock WHERE singleton=1))", [canonical], |r| r.get(0)))?;
        let latest: Option<(String, String)> = sql(db
            .query_row(
                "SELECT account,key FROM attempts WHERE lock_key=? ORDER BY rowid DESC LIMIT 1",
                [canonical],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional())?;
        let latest = latest
            .map(|(owner, key)| Self::attempt_result(db, &owner, &key))
            .transpose()?;
        let mut stmt = sql(db.prepare("SELECT key,rowid FROM attempts WHERE lock_key=? AND pending=1 ORDER BY rowid"))?;
        let pending = sql(stmt.query_map([canonical], |r| {
            Ok(json!({"attemptKey":r.get::<_,String>(0)?,"attemptOrder":r.get::<_,i64>(1)?.to_string()}))
        }))?;
        let mut entries = vec![];
        for row in pending {
            entries.push(sql(row)?);
        }
        let mut stmt = sql(db.prepare("SELECT token,expires FROM claim_tokens WHERE lock_key=? ORDER BY token"))?;
        let tokens = sql(stmt.query_map([canonical], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))))?;
        let mut keys = vec![];
        let mut until: Option<i64> = None;
        for token in tokens {
            let (key, expiry) = sql(token)?;
            keys.push(key);
            until = Some(until.unwrap_or(expiry).max(expiry));
        }
        Ok(
            json!({"canonicalAccountKey":canonical,"revision":revision.to_string(),"latestAttempt":latest,"pendingAttempts":entries,"claimTokens":{"untilMs":until,"tokenKeys":keys}}),
        )
    }

    fn with_evidence(db: &Connection, canonical: &str, mut value: Value) -> Result<Value> {
        value["evidence"] = Self::evidence(db, canonical)?;
        Ok(value)
    }

    pub fn capture_read<T>(&mut self, account: &str, capture: impl FnOnce() -> Result<T>) -> Result<(T, ReadTicket)> {
        self.capture_inner(account, CapturePolicy::Primary, || Ok((capture()?, None)))
    }

    pub fn capture_identity_read<T>(
        &mut self,
        account: &str,
        capture: impl FnOnce() -> Result<(T, Identity)>,
    ) -> Result<(T, ReadTicket)> {
        self.capture_inner(account, CapturePolicy::Primary, || {
            let (value, identity) = capture()?;
            Ok((value, Some(identity)))
        })
    }

    pub fn capture_fallback_identity_read<T>(
        &mut self,
        account: &str,
        expected: Option<(&str, &str)>,
        capture: impl FnOnce() -> Result<(T, Identity)>,
    ) -> Result<(T, ReadTicket)> {
        self.capture_inner(account, CapturePolicy::Fallback { expected }, || {
            let (value, identity) = capture()?;
            Ok((value, Some(identity)))
        })
    }

    fn capture_lease(db_path: &Path, account: &str) -> Result<aac_files::FileLease> {
        let dir = db_path.parent().ok_or("storage-unavailable")?;
        let lock = dir.join(format!("reset-capture-{}.lock", hash(account)));
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(100);
        loop {
            match aac_files::try_lock_file(&lock) {
                Ok(lease) => return Ok(lease),
                Err(failure) if failure.cause == aac_core::Cause::Busy => {
                    if std::time::Instant::now() >= deadline {
                        return Err("already-running");
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(_) => return Err("storage-unavailable"),
            }
        }
    }

    fn capture_inner<T>(
        &mut self,
        account: &str,
        policy: CapturePolicy<'_>,
        capture: impl FnOnce() -> Result<(T, Option<Identity>)>,
    ) -> Result<(T, ReadTicket)> {
        let _lease = Self::capture_lease(&self.path, account)?;
        let since_before = Self::capture_since_from(&self.db, account)?;
        let (captured, identity) = capture()?;
        let tx = sql(self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate))?;
        let sequence: i64 = sql(tx.query_row(
            "UPDATE source_read_clock SET value=value+1 WHERE singleton=1 AND value<9223372036854775807 RETURNING value",
            [], |r| r.get(0),
        ))?;
        sql(tx.execute(
            "INSERT INTO read_ticket_counters VALUES(?,?) ON CONFLICT(account) DO UPDATE SET value=excluded.value",
            params![account, sequence],
        ))?;
        if let Some(identity) = identity {
            Self::bind_capture(&tx, account, &identity, sequence, since_before, policy)?;
        }
        let ticket = ReadTicket {
            capture_version: 1,
            route_key: hash(account),
            sequence: sequence.to_string(),
        };
        sql(tx.commit())?;
        Ok((captured, ticket))
    }

    pub fn bind_zai_read(&mut self, account: &str, ticket: &ReadTicket, identity: &Identity) -> Result<()> {
        let tx = sql(self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate))?;
        if identity.provider != "zai" || ticket.capture_version != 1 || ticket.route_key != hash(account) {
            return Err("identity-unconfirmed");
        }
        let sequence = ticket.order().ok_or("stale-inventory")?;
        let latest: i64 = sql(tx.query_row(
            "SELECT value FROM read_ticket_counters WHERE account=?",
            [account],
            |r| r.get(0),
        ))?;
        if sequence != latest {
            return Err("stale-inventory");
        }
        let since = Self::capture_since_from(&tx, account)?;
        Self::bind_capture(&tx, account, identity, sequence, since, CapturePolicy::Primary)?;
        sql(tx.commit())
    }

    pub fn mark_send(&mut self, write: &Value, now: i64) -> Result<()> {
        let attempt = write["attemptKey"].as_str().filter(|key| opaque(key)).ok_or("shape")?;
        let account = write["routeAccount"].as_str().ok_or("shape")?;
        let tx = sql(self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate))?;
        let now = (self.clock)(now)?;
        let sent: bool = sql(tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM zai_sends WHERE attempt=?1 UNION ALL SELECT 1 FROM agy_sends WHERE attempt=?1)",
            [attempt],
            |r| r.get(0),
        ))?;
        if sent {
            return Err("already-sent");
        }
        let (before, grant, created): (String, String, i64) = sql(tx.query_row(
            "SELECT before_json,grant_json,created FROM attempts WHERE key=? AND account=? AND pending=1",
            params![attempt, account],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ))?;
        let before: Snapshot = serde_json::from_str(&before).map_err(|_| "shape")?;
        let grant: Grant = serde_json::from_str(&grant).map_err(|_| "shape")?;
        let exact = Write::new(&before, &grant, attempt)?;
        if !matches!(before.identity.provider.as_str(), "zai" | crate::reset_agy::PROVIDER)
            || now < created
            || exact.method != write["method"]
            || exact.body != write["body"]
            || exact.source_binding != write["sourceBinding"]
            || json!(exact.identity) != write["identity"]
            || grant.expires_at_ms.is_some_and(|expiry| expiry <= now)
            || Self::account_canonical_from(&tx, account)? != Some(Self::canonical(&before)?)
        {
            return Err("grant-changed");
        }
        let mark = if before.identity.provider == crate::reset_agy::PROVIDER {
            "INSERT INTO agy_sends SELECT ?,?,value FROM source_read_clock WHERE singleton=1"
        } else {
            "INSERT INTO zai_sends VALUES(?,?)"
        };
        if sql(tx.execute(mark, params![attempt, now]))? != 1 {
            return Err("storage-unavailable");
        }
        sql(tx.commit())
    }

    fn bind_capture(
        db: &Connection,
        account: &str,
        identity: &Identity,
        sequence: i64,
        since_before: Option<i64>,
        policy: CapturePolicy<'_>,
    ) -> Result<()> {
        if rules(&identity.provider).is_none()
            || identity.account.is_empty()
            || identity.profile.is_empty()
            || identity.host.is_empty()
            || (matches!(identity.provider.as_str(), "claude" | "zai") && identity.organization.is_empty())
        {
            return Err("identity-unconfirmed");
        }
        let canonical = identity.lock_key()?;
        let previous = Self::account_canonical_from(db, account)?;
        if let CapturePolicy::Fallback { expected } = policy {
            if let Some((expected_account, expected_organization)) = expected
                && (identity.account != expected_account || identity.organization != expected_organization)
            {
                return Err("stale-inventory");
            }
            if previous.as_ref().is_some_and(|prev| prev != &canonical) {
                return Err("stale-inventory");
            }
        }
        let captured: Option<(String, i64, bool)> = sql(db
            .query_row(
                "SELECT lock_key,since_ticket,account_changed FROM route_capture_bindings WHERE account=?",
                [account],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional())?;
        let since_now = captured.as_ref().map(|(_, since, _)| *since);
        if previous.as_ref() != Some(&canonical) && since_before != since_now {
            return Err("identity-changed");
        }
        let same = previous.as_ref() == Some(&canonical);
        let (since, changed) = match captured {
            Some((key, since, changed)) if key == canonical && same => (since, changed),
            None => (0, previous.is_some() && !same),
            _ => (sequence, previous.is_some() && !same),
        };
        if !same {
            if identity.provider == "zai" && previous.is_none() {
                Self::adopt_zai_route_rows(db, account, &canonical)?;
            }
            let revision = Self::advance(db, &canonical)?;
            sql(db.execute(
                "INSERT INTO aliases VALUES(?,?,?) ON CONFLICT(account) DO UPDATE SET lock_key=excluded.lock_key,binding_revision=excluded.binding_revision",
                params![account, canonical, revision],
            ))?;
        }
        sql(db.execute(
            "INSERT INTO route_capture_bindings VALUES(?,?,?,?) ON CONFLICT(account) DO UPDATE SET lock_key=excluded.lock_key,since_ticket=excluded.since_ticket,account_changed=excluded.account_changed",
            params![account,canonical,since,changed],
        ))?;
        Ok(())
    }

    pub fn inventory(&mut self, account: &str, s: &Snapshot, now: i64, entropy: &str) -> Result<Value> {
        if !opaque(entropy) {
            return Err("entropy");
        }
        let tx = sql(self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate))?;
        let now = (self.clock)(now)?;
        s.validate(now)?;
        let canonical = Self::canonical(s)?;
        let ticket = s.read_ticket.as_ref().ok_or("stale-inventory")?;
        let sequence = ticket.order().ok_or("stale-inventory")?;
        if ticket.capture_version != 1 || ticket.route_key != hash(account) {
            return Err("stale-inventory");
        }
        let (issued, accepted): (i64, i64) = sql(tx.query_row(
            "SELECT COALESCE((SELECT value FROM read_ticket_counters WHERE account=?),0),COALESCE((SELECT ticket FROM route_read_fences WHERE account=?),0)",
            params![account,account], |r| Ok((r.get(0)?,r.get(1)?)),
        ))?;
        if sequence > issued || sequence <= accepted {
            return Err("stale-inventory");
        }
        let capture: Option<(String, i64)> = sql(tx
            .query_row(
                "SELECT lock_key,since_ticket FROM route_capture_bindings WHERE account=?",
                [account],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional())?;
        if let Some((key, since)) = capture
            && (key != canonical || sequence < since)
        {
            return Err("stale-inventory");
        }
        Self::expire_tokens(&tx, now)?;
        sql(tx.execute(
            "INSERT INTO route_read_fences VALUES(?,?) ON CONFLICT(account) DO UPDATE SET ticket=excluded.ticket",
            params![account, sequence],
        ))?;
        let revision = Self::advance(&tx, &canonical)?;
        sql(tx.execute(
            "INSERT INTO aliases(account,lock_key,binding_revision) VALUES(?,?,?) ON CONFLICT(account) DO UPDATE SET lock_key=excluded.lock_key,binding_revision=excluded.binding_revision",
            params![account, canonical, revision],
        ))?;
        sql(tx.execute(
            "UPDATE route_capture_bindings SET account_changed=0 WHERE account=?",
            [account],
        ))?;
        let claimed = if s.identity.provider == "zai" {
            Self::claimed_zai_grants(&tx, &canonical)?
        } else {
            Vec::new()
        };
        let observed: Vec<(Grant, i64)> = if s.identity.provider == "zai" {
            Self::seen_zai_uses(&tx, &canonical, &canonical)?
        } else {
            Vec::new()
        };
        let claim_used: Vec<(Grant, i64, &'static str)> =
            claimed.into_iter().map(|(grant, at)| (grant, at, "claim")).collect();
        let observed_used: Vec<(Grant, i64, &'static str)> =
            observed.into_iter().map(|(grant, at)| (grant, at, "seen")).collect();
        let listed = s.grants.len();
        let mut rows = vec![];
        for (i, g) in s.grants.iter().enumerate() {
            let key = hash(&format!("{entropy}:{i}"));
            sql(tx.execute(
                "INSERT INTO targets VALUES(?,?,?,?)",
                params![key, account, encode(s)?, encode(g)?],
            ))?;
            let mut row = public(s, g, &key, now);
            if (g.left == 0 || !g.usable)
                && let Some(id) = &g.id
            {
                if let Some((_, at, source)) = claim_used.iter().find(|(grant, _, _)| grant.id.as_ref() == Some(id)) {
                    row["lastUsedAtMs"] = json!(*at);
                    row["lastUsedSource"] = json!(*source);
                } else if let Some((_, at, source)) = observed_used
                    .iter()
                    .filter(|(grant, _, _)| grant.id.as_ref() == Some(id))
                    .max_by_key(|(_, at, _)| *at)
                {
                    row["lastUsedAtMs"] = json!(*at);
                    row["lastUsedSource"] = json!(*source);
                }
            }
            rows.push(row);
        }
        let mut absorbed = vec![false; observed_used.len()];
        let attach = observed_used
            .iter()
            .enumerate()
            .max_by_key(|(_, (_, at, _))| *at)
            .map(|(index, (grant, at, source))| (index, *at, *source, grant.kind == "weekly"))
            .filter(|(_, _, _, weekly)| {
                *weekly
                    && rows
                        .iter()
                        .take(listed)
                        .any(|row| row["lastUsedAtMs"].is_null() && row["resetsLeft"] == 0 && row["kind"] == "weekly")
            });
        if let Some((index, at, source, _)) = attach
            && let Some(row) = rows
                .iter_mut()
                .take(listed)
                .find(|row| row["lastUsedAtMs"].is_null() && row["resetsLeft"] == 0 && row["kind"] == "weekly")
        {
            row["lastUsedAtMs"] = json!(at);
            row["lastUsedSource"] = json!(source);
            absorbed[index] = true;
        }
        let mut extra = 0usize;
        for (used_grant, at, source) in claim_used.iter() {
            if (*source == "claim" && used_grant.id.is_none())
                || s.grants.iter().any(|listed| listed.id == used_grant.id)
            {
                continue;
            }
            let key = hash(&format!("{entropy}:{}", listed + extra));
            extra += 1;
            let mut grant = used_grant.clone();
            grant.left = 0;
            grant.usable = false;
            grant.expires_at_ms = None;
            let mut row = public(s, &grant, &key, now);
            row["lastUsedAtMs"] = json!(*at);
            row["lastUsedSource"] = json!(*source);
            rows.push(row);
        }
        for (index, (used_grant, at, source)) in observed_used.iter().enumerate() {
            if absorbed[index] || s.grants.iter().any(|listed| listed.id == used_grant.id) {
                continue;
            }
            let key = hash(&format!("{entropy}:{}", listed + extra));
            extra += 1;
            let mut grant = used_grant.clone();
            grant.left = 0;
            grant.usable = false;
            grant.expires_at_ms = None;
            let mut row = public(s, &grant, &key, now);
            row["lastUsedAtMs"] = json!(*at);
            row["lastUsedSource"] = json!(*source);
            rows.push(row);
        }
        let rows = collapse_used_rows(rows, now);
        let mut response = Self::with_evidence(
            &tx,
            &canonical,
            json!({"status":if s.identity.provider=="qwen"{"unsupported"}else{"ok"},"observedAtMs":s.observed_at_ms,"sourceAgeMs":now-s.observed_at_ms,"canonicalAccountKey":canonical,"bindingRevision":revision.to_string(),"grants":rows}),
        )?;
        response["history"] = Self::history_for(&tx, &canonical)?;
        response["pendingAttempt"] = response["evidence"]["pendingAttempts"][0]["attemptKey"].clone();
        sql(tx.commit())?;
        Ok(response)
    }
    fn claimed_zai_grants(db: &Connection, canonical: &str) -> Result<Vec<(Grant, i64)>> {
        let mut stmt = sql(db.prepare(
            "SELECT grant_json,created FROM attempts WHERE lock_key=? AND outcome='claimed' ORDER BY created ASC,rowid ASC",
        ))?;
        let rows = sql(stmt.query_map([canonical], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))))?;
        let mut claimed: std::collections::HashMap<String, (Grant, i64)> = std::collections::HashMap::new();
        for row in rows {
            let (grant_json, created) = sql(row)?;
            let Ok(grant) = serde_json::from_str::<Grant>(&grant_json) else {
                continue;
            };
            let Some(id) = grant.id.clone() else {
                continue;
            };
            claimed.insert(id, (grant, created));
        }
        let mut out: Vec<(Grant, i64)> = claimed.into_values().collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.1));
        Ok(out)
    }
    fn seen_grant() -> Grant {
        Grant {
            id: None,
            kind: "weekly".into(),
            clears: vec!["seven_day".into(), "five_hour".into()],
            left: 0,
            expires_at_ms: None,
            usable: false,
            words: None,
            variant: None,
            refills: None,
        }
    }
    fn adopt_zai_route_rows(db: &Connection, account: &str, customer: &str) -> Result<()> {
        sql(db.execute(
            "INSERT OR IGNORE INTO zai_seen_uses(account,used_at_ms,before_ms,after_ms) SELECT ?,used_at_ms,before_ms,after_ms FROM zai_seen_uses WHERE account=?",
            params![customer, account],
        ))?;
        sql(db.execute("DELETE FROM zai_seen_uses WHERE account=?", [account]))?;
        sql(db.execute(
            "INSERT OR IGNORE INTO zai_reading_state(account,sampled_at_ms,plan,weekly_used,weekly_reset_ms,pack_left,pack_total,pack_expiry_ms) SELECT ?,sampled_at_ms,plan,weekly_used,weekly_reset_ms,pack_left,pack_total,pack_expiry_ms FROM zai_reading_state WHERE account=?",
            params![customer, account],
        ))?;
        sql(db.execute("DELETE FROM zai_reading_state WHERE account=?", [account]))?;
        Ok(())
    }
    fn claimed_at_press(db: &Connection, canonical: &str, used_at_ms: i64) -> Result<bool> {
        let mut stmt =
            sql(db.prepare("SELECT grant_json,created FROM attempts WHERE lock_key=? AND outcome='claimed'"))?;
        let rows = sql(stmt.query_map([canonical], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))))?;
        let slack = 120_000_i64;
        for row in rows {
            let (grant_json, created) = sql(row)?;
            let Ok(grant) = serde_json::from_str::<Grant>(&grant_json) else {
                continue;
            };
            if grant.kind == "weekly"
                && created >= used_at_ms.saturating_sub(slack)
                && created <= used_at_ms.saturating_add(slack)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
    fn seen_zai_uses(db: &Connection, customer: &str, canonical: &str) -> Result<Vec<(Grant, i64)>> {
        let mut stmt = sql(db.prepare("SELECT used_at_ms FROM zai_seen_uses WHERE account=? ORDER BY used_at_ms ASC"))?;
        let rows = sql(stmt.query_map([customer], |r| r.get::<_, i64>(0)))?;
        let mut out = Vec::new();
        for row in rows {
            let used_at_ms = sql(row)?;
            if !Self::claimed_at_press(db, canonical, used_at_ms)? {
                out.push((Self::seen_grant(), used_at_ms));
            }
        }
        Ok(out)
    }
    fn stored_zai_reading(db: &Connection, customer: &str) -> Result<Option<crate::reset_zai::AmbientReading>> {
        let row = sql(db
            .query_row(
                "SELECT sampled_at_ms,plan,weekly_used,weekly_reset_ms,pack_left,pack_total,pack_expiry_ms FROM zai_reading_state WHERE account=?",
                [customer],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, f64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, f64>(4)?,
                        r.get::<_, f64>(5)?,
                        r.get::<_, Option<i64>>(6)?,
                    ))
                },
            )
            .optional())?;
        Ok(row.map(
            |(sampled_at_ms, plan, weekly_used, weekly_reset_ms, pack_left, pack_total, pack_expiry_ms)| {
                crate::reset_zai::from_fields(
                    sampled_at_ms,
                    &plan,
                    weekly_used,
                    weekly_reset_ms,
                    pack_left,
                    pack_total,
                    pack_expiry_ms,
                )
            },
        ))
    }
    fn zai_customer_key(db: &Connection, account: &str) -> Result<String> {
        Ok(Self::account_canonical_from(db, account)?.unwrap_or_else(|| account.to_owned()))
    }
    pub fn observe_zai_reading(
        &mut self,
        account: &str,
        current: &crate::reset_zai::AmbientReading,
    ) -> Result<Option<crate::reset_zai::SeenUse>> {
        if !crate::reset_zai::complete_reading(current) {
            return Ok(None);
        }
        let tx = sql(self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate))?;
        let customer = Self::zai_customer_key(&tx, account)?;
        let previous = Self::stored_zai_reading(&tx, &customer)?;
        let seen = match crate::reset_zai::step(previous.as_ref(), current) {
            crate::reset_zai::Step::Ignore => {
                sql(tx.commit())?;
                return Ok(None);
            }
            crate::reset_zai::Step::Keep => {
                sql(tx.commit())?;
                return Ok(None);
            }
            crate::reset_zai::Step::Store(seen) => seen,
        };
        if let Some(seen) = seen {
            sql(tx.execute(
                "INSERT OR IGNORE INTO zai_seen_uses VALUES(?,?,?,?)",
                params![customer, seen.used_at_ms, seen.before_ms, seen.after_ms],
            ))?;
        }
        if let Some(fields) = crate::reset_zai::fields(current) {
            sql(tx.execute(
                "INSERT INTO zai_reading_state VALUES(?,?,?,?,?,?,?,?) ON CONFLICT(account) DO UPDATE SET sampled_at_ms=excluded.sampled_at_ms,plan=excluded.plan,weekly_used=excluded.weekly_used,weekly_reset_ms=excluded.weekly_reset_ms,pack_left=excluded.pack_left,pack_total=excluded.pack_total,pack_expiry_ms=excluded.pack_expiry_ms",
                params![
                    customer,
                    current.sampled_at_ms,
                    fields.plan,
                    fields.weekly_used,
                    fields.weekly_reset_ms,
                    fields.pack_left,
                    fields.pack_total,
                    fields.pack_expiry_ms,
                ],
            ))?;
        }
        sql(tx.commit())?;
        Ok(seen)
    }
    pub fn zai_used_inventory(&self, account: &str) -> Result<Value> {
        let tx = sql(self.db.unchecked_transaction())?;
        let canonical = Self::account_canonical_from(&tx, account)?;
        let customer = canonical.clone().unwrap_or_else(|| account.to_owned());
        let observed = Self::seen_zai_uses(&tx, &customer, canonical.as_deref().unwrap_or(""))?;
        let Some(canonical) = canonical else {
            let mut rows = Vec::new();
            for (index, (grant, at)) in observed.iter().enumerate() {
                let key = hash(&format!("used:{account}:{at}:{index}"));
                rows.push(public_used(grant, &key, *at, "seen"));
            }
            let rows = collapse_used_rows(rows, i64::MAX);
            sql(tx.commit())?;
            return Ok(json!(rows));
        };
        let claimed = Self::claimed_zai_grants(&tx, &canonical)?;
        let mut rows = Vec::new();
        for (index, (grant, at, source)) in claimed
            .iter()
            .map(|(grant, at)| (grant, *at, "claim"))
            .chain(observed.iter().map(|(grant, at)| (grant, *at, "seen")))
            .enumerate()
        {
            if source == "claim" && grant.id.is_none() {
                continue;
            }
            let key = hash(&format!("used:{canonical}:{at}:{index}"));
            rows.push(public_used(grant, &key, at, source));
        }
        let rows = collapse_used_rows(rows, i64::MAX);
        sql(tx.commit())?;
        Ok(json!(rows))
    }
    fn canonical(s: &Snapshot) -> Result<String> {
        s.identity.lock_key()
    }
    fn account_canonical(&self, account: &str) -> Result<Option<String>> {
        Self::account_canonical_from(&self.db, account)
    }
    fn capture_since_from(db: &Connection, account: &str) -> Result<Option<i64>> {
        sql(db
            .query_row(
                "SELECT since_ticket FROM route_capture_bindings WHERE account=?",
                [account],
                |r| r.get(0),
            )
            .optional())
    }
    fn account_canonical_from(db: &Connection, account: &str) -> Result<Option<String>> {
        let key: Option<String> = sql(db
            .query_row("SELECT lock_key FROM aliases WHERE account=?", [account], |r| r.get(0))
            .optional())?;
        if key.is_some() {
            return Ok(key);
        }
        let snapshot: Option<String> = sql(db
            .query_row(
                "SELECT before_json FROM attempts WHERE account=? ORDER BY rowid DESC LIMIT 1",
                [account],
                |r| r.get(0),
            )
            .optional())?;
        let snapshot = match snapshot {
            Some(s) => Some(s),
            None => sql(db
                .query_row(
                    "SELECT snapshot FROM targets WHERE account=? ORDER BY rowid DESC LIMIT 1",
                    [account],
                    |r| r.get(0),
                )
                .optional())?,
        };
        snapshot
            .map(|s| Self::canonical(&serde_json::from_str(&s).map_err(|_| "shape")?))
            .transpose()
    }
    fn target(&self, account: &str, key: &str) -> Result<(Snapshot, Grant)> {
        Self::target_from(&self.db, account, key)
    }
    fn target_from(db: &Connection, account: &str, key: &str) -> Result<(Snapshot, Grant)> {
        let (s, g): (String, String) = sql(db.query_row(
            "SELECT snapshot,grant_json FROM targets WHERE key=? AND account=?",
            params![key, account],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ))?;
        Ok((
            serde_json::from_str(&s).map_err(|_| "shape")?,
            serde_json::from_str(&g).map_err(|_| "shape")?,
        ))
    }
    fn selected_from(db: &Connection, account: &str, key: &str, fresh: &Snapshot, now: i64) -> Result<Grant> {
        fresh.validate(now)?;
        let (old, g) = Self::target_from(db, account, key)?;
        if old.identity != fresh.identity {
            return Err("identity-changed");
        }
        let found = fresh
            .grants
            .iter()
            .find(|n| n.id == g.id && n.id.is_some())
            .ok_or("grant-changed")?;
        if fingerprint(&old, &g)? != fingerprint(fresh, found)? {
            return Err("grant-changed");
        }
        if let Some(reason) = blocked(fresh, found, now) {
            return Err(reason);
        }
        Ok(found.clone())
    }
    fn caller(caller: &str) -> Result<()> {
        if caller == "local" || caller.strip_prefix("session:").is_some_and(opaque) {
            Ok(())
        } else {
            Err("browser-session-required")
        }
    }
    pub fn gate(&self, account: &str, key: &str, now: i64, prepare: bool) -> Result<()> {
        let now = (self.clock)(now)?;
        let (snapshot, _) = self.target(account, key)?;
        let canonical = hash(&encode(&(
            &snapshot.identity.provider,
            &snapshot.identity.account,
            &snapshot.identity.organization,
        ))?);
        let hold: Option<i64> = sql(self
            .db
            .query_row("SELECT until_ms FROM holds WHERE account=?", [&canonical], |r| r.get(0))
            .optional())?;
        if hold.is_some_and(|v| v > now) {
            return Err("cooldown");
        }
        let pending: i64 = sql(self.db.query_row(
            "SELECT count(*) FROM attempts WHERE lock_key=? AND pending=1",
            [&canonical],
            |r| r.get(0),
        ))?;
        if pending > 0 {
            return Err("check-again-required");
        }
        if prepare {
            let outstanding: bool = sql(self.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM claim_tokens WHERE lock_key=? AND expires>?)",
                params![canonical, now],
                |r| r.get(0),
            ))?;
            if outstanding {
                return Err("claim-token-outstanding");
            }
            let n: i64 = sql(self.db.query_row(
                "SELECT count(*) FROM budgets WHERE account=? AND at_ms>?",
                params![canonical, now - 60_000],
                |r| r.get(0),
            ))?;
            if n >= 6 {
                return Err("rate-limited");
            }
        } else {
            for (window, max) in [(60_000, 3), (3_600_000, 10)] {
                let n: i64 = sql(self.db.query_row(
                    "SELECT count(*) FROM attempts WHERE lock_key=? AND created>?",
                    params![canonical, now - window],
                    |r| r.get(0),
                ))?;
                if n >= max {
                    return Err("rate-limited");
                }
            }
        }
        Ok(())
    }
    pub fn prepare(
        &mut self,
        account: &str,
        key: &str,
        caller: &str,
        fresh: &Snapshot,
        now: i64,
        token: &str,
    ) -> Result<Value> {
        Self::caller(caller)?;
        if !opaque(token) {
            return Err("entropy");
        }
        let tx = sql(self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate))?;
        let now = (self.clock)(now)?;
        Self::expire_tokens(&tx, now)?;
        let g = Self::selected_from(&tx, account, key, fresh, now)?;
        let fp = fingerprint(fresh, &g)?;
        let lock_key = hash(&encode(&(
            &fresh.identity.provider,
            &fresh.identity.account,
            &fresh.identity.organization,
        ))?);
        let hold: Option<i64> = sql(tx
            .query_row("SELECT until_ms FROM holds WHERE account=?", [&lock_key], |r| r.get(0))
            .optional())?;
        if hold.is_some_and(|v| v > now) {
            return Err("cooldown");
        }
        let count: i64 = sql(tx.query_row(
            "SELECT count(*) FROM budgets WHERE account=? AND at_ms>?",
            params![lock_key, now - 60_000],
            |r| r.get(0),
        ))?;
        if count >= 6 {
            return Err("rate-limited");
        }
        let pending: i64 = sql(tx.query_row(
            "SELECT count(*) FROM attempts WHERE lock_key=? AND pending=1",
            [&lock_key],
            |r| r.get(0),
        ))?;
        if pending > 0 {
            return Err("check-again-required");
        }
        let outstanding: bool = sql(tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM claim_tokens WHERE lock_key=? AND expires>?)",
            params![lock_key, now],
            |r| r.get(0),
        ))?;
        if outstanding {
            return Err("claim-token-outstanding");
        }
        if fresh.identity.provider == "claude" {
            let (old, _) = Self::target_from(&tx, account, key)?;
            let newer_ticket = fresh.read_ticket.as_ref().and_then(ReadTicket::order)
                > old.read_ticket.as_ref().and_then(ReadTicket::order);
            if newer_ticket || fresh.observed_at_ms > old.observed_at_ms {
                sql(tx.execute(
                    "UPDATE targets SET snapshot=?,grant_json=? WHERE key=? AND account=?",
                    params![encode(fresh)?, encode(&g)?, key, account],
                ))?;
            }
        }
        sql(tx.execute(
            "INSERT INTO confirmations VALUES(?,?,?,?,?,?)",
            params![hash(token), hash(caller), account, key, fp, now + 120_000],
        ))?;
        sql(tx.execute(
            "INSERT INTO claim_tokens VALUES(?,?,?)",
            params![hash(token), lock_key, now + 120_000],
        ))?;
        sql(tx.execute("INSERT INTO budgets VALUES(?,?)", params![lock_key, now]))?;
        Self::audit(
            &tx,
            now,
            account,
            "prepare",
            key,
            "prepared",
            json!({"provider":fresh.identity.provider,"kind":g.kind,"grantHash":hash(g.id.as_deref().unwrap_or("")),"callerHash":hash(caller),"callerKind":if caller=="local"{"local"}else{"session"},"identityHash":hash(&encode(&fresh.identity)?),"beforeCount":g.left}),
        )?;
        let response = Self::with_evidence(
            &tx,
            &Self::canonical(fresh)?,
            json!({"account":{"label":fresh.account_label},"confirmationToken":token,"confirmationKey":hash(token),"expiresAtMs":now+120_000,"grant":public(fresh,&g,key,now),"usage":usage(fresh,&g),"costText":"Spends one selected reset. This cannot be undone."}),
        )?;
        sql(tx.commit())?;
        Ok(response)
    }
    #[expect(clippy::too_many_arguments, reason = "Preserve the existing explicit claim boundary")]
    pub fn begin(
        &mut self,
        account: &str,
        key: &str,
        caller: &str,
        token: &str,
        fresh: &Snapshot,
        now: i64,
        attempt: &str,
    ) -> Result<Write> {
        Self::caller(caller)?;
        if !opaque(attempt) {
            return Err("entropy");
        }
        let tx = sql(self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate))?;
        let now = (self.clock)(now)?;
        Self::expire_tokens(&tx, now)?;
        let c: Option<(String, String, String, String, i64)> = sql(tx
            .query_row(
                "SELECT caller,account,target,fingerprint,expires FROM confirmations WHERE token=?",
                [hash(token)],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional())?;
        let canonical: Option<String> = sql(tx
            .query_row("SELECT lock_key FROM claim_tokens WHERE token=?", [hash(token)], |r| {
                r.get(0)
            })
            .optional())?;
        sql(tx.execute("DELETE FROM confirmations WHERE token=?", [hash(token)]))?;
        sql(tx.execute("DELETE FROM claim_tokens WHERE token=?", [hash(token)]))?;
        if let Some(canonical) = canonical {
            Self::advance(&tx, &canonical)?;
        }
        sql(tx.execute_batch("SAVEPOINT reservation"))?;
        let reserved = (|| -> Result<Write> {
            let (who, acct, target, fp, expiry) = c.ok_or("confirmation-invalid")?;
            if who != hash(caller) || acct != account || target != key || expiry <= now {
                return Err("confirmation-invalid");
            }
            let g = Self::selected_from(&tx, account, key, fresh, now)?;
            if fp != fingerprint(fresh, &g)? {
                return Err("grant-changed");
            }
            let write = Write::new(fresh, &g, attempt)?;
            let lock_key = Self::canonical(fresh)?;
            let hold: Option<i64> = sql(tx
                .query_row("SELECT until_ms FROM holds WHERE account=?", [&lock_key], |r| r.get(0))
                .optional())?;
            if hold.is_some_and(|v| v > now) {
                return Err("cooldown");
            }
            for (window, max) in [(60_000, 3), (3_600_000, 10)] {
                let n: i64 = sql(tx.query_row(
                    "SELECT count(*) FROM attempts WHERE lock_key=? AND created>?",
                    params![lock_key, now - window],
                    |r| r.get(0),
                ))?;
                if n >= max {
                    return Err("rate-limited");
                }
            }
            sql(tx.execute(
                "INSERT INTO attempts VALUES(?,?,?,?,?,'claimed-unconfirmed',1,?,?,0)",
                params![attempt, account, key, encode(fresh)?, encode(&g)?, now, lock_key],
            ))?;
            Self::audit(
                &tx,
                now,
                account,
                "attempt",
                key,
                "claimed-unconfirmed",
                json!({"provider":fresh.identity.provider,"kind":g.kind,"grantHash":hash(g.id.as_deref().unwrap_or("")),"callerHash":hash(caller),"callerKind":if caller=="local"{"local"}else{"session"},"identityHash":hash(&encode(&fresh.identity)?),"idempotencyHash":hash(attempt),"beforeCount":g.left,"beforeWindows":fresh.windows}),
            )?;
            Ok(write)
        })();
        if reserved.is_err() {
            sql(tx.execute_batch("ROLLBACK TO reservation"))?;
        }
        sql(tx.execute_batch("RELEASE reservation"))?;
        sql(tx.commit())?;
        reserved
    }
    fn attempt_result(tx: &Connection, account: &str, attempt: &str) -> Result<Value> {
        let (g, stored, previous_success, order, pending, before): (String, String, bool, i64, bool, String) =
            sql(tx.query_row(
                "SELECT grant_json,outcome,provider_success,rowid,pending,before_json FROM attempts WHERE key=? AND account=?",
                params![attempt, account],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            ))?;
        let details: Option<String> = sql(tx
            .query_row(
                "SELECT details FROM history WHERE event='verification' AND target_hash=? ORDER BY seq DESC LIMIT 1",
                [hash(attempt)],
                |r| r.get(0),
            )
            .optional())?;
        let details: Value = details
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or(Value::Null);
        let grant: Grant = serde_json::from_str(&g).map_err(|_| "shape")?;
        let before: Value = serde_json::from_str(&before).unwrap_or(Value::Null);
        let sent_usage: Vec<Value> = verification_keys(&grant)
            .filter_map(|k| before["windows"][k].as_f64().map(|v| json!({"id":k,"usedPercent":v})))
            .collect();
        let fell_only = details["provider"] == "codex";
        let mut unobserved = Vec::new();
        let windows: Vec<Value> = if stored == "claimed" {
            verification_keys(&grant)
                .filter_map(|k| {
                    match (
                        details["beforeWindows"][k].as_f64(),
                        details["afterWindows"][k].as_f64(),
                    ) {
                        (Some(before), Some(after)) if !fell_only || after < before => {
                            Some(json!({"id":k,"usedPercent":after}))
                        }
                        (None, _) | (_, None)
                            if details["provider"] == "claude" && matches!(grant.kind.as_str(), "full" | "fable") =>
                        {
                            unobserved.push(k);
                            None
                        }
                        _ => None,
                    }
                })
                .collect()
        } else {
            vec![]
        };
        let mut receipt = json!({"attemptKey":attempt,"attemptOrder":order.to_string(),"pending":pending,"outcome":stored,"verification":if stored=="claimed"{"confirmed"}else{"unconfirmed"},"providerSuccess":previous_success,"windows":windows,"sentUsage":sent_usage});
        if let Some(at) = details["weeklyResetAtMs"].as_i64() {
            receipt["weeklyResetAtMs"] = json!(at);
        }
        for told in ["answerLost", "stillLeft"] {
            if !details[told].is_null() {
                receipt[told] = details[told].clone();
            }
        }
        if !unobserved.is_empty() {
            receipt["unobservedWindows"] = json!(unobserved);
        }
        if stored == "not-sent"
            && let Some(reason) = details["refusalReason"]
                .as_str()
                .filter(|r| refusal_reason(&details["provider"], r))
        {
            receipt["refusalReason"] = json!(reason);
        }
        Ok(receipt)
    }
    fn committed_result(tx: &Connection, account: &str, attempt: &str) -> Result<Value> {
        let canonical: String = sql(tx.query_row(
            "SELECT lock_key FROM attempts WHERE key=? AND account=?",
            params![attempt, account],
            |r| r.get(0),
        ))?;
        Self::with_evidence(tx, &canonical, Self::attempt_result(tx, account, attempt)?)
    }
    pub fn finish(
        &mut self,
        account: &str,
        attempt: &str,
        outcome: Outcome,
        after: Option<&Snapshot>,
        now: i64,
        retry_after_ms: Option<i64>,
    ) -> Result<Value> {
        self.finish_refused(account, attempt, outcome, after, now, retry_after_ms, None)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn finish_refused(
        &mut self,
        account: &str,
        attempt: &str,
        outcome: Outcome,
        after: Option<&Snapshot>,
        now: i64,
        retry_after_ms: Option<i64>,
        reason: Option<&str>,
    ) -> Result<Value> {
        let tx = sql(self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate))?;
        let now = (self.clock)(now)?;
        Self::expire_tokens(&tx, now)?;
        let (before, g, pending, previous_success): (String, String, bool, bool) = sql(tx.query_row(
            "SELECT before_json,grant_json,pending,provider_success FROM attempts WHERE key=? AND account=?",
            params![attempt, account],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        ))?;
        if !pending {
            let response = Self::committed_result(&tx, account, attempt)?;
            sql(tx.commit())?;
            return Ok(response);
        }
        let before: Snapshot = serde_json::from_str(&before).map_err(|_| "shape")?;
        let g: Grant = serde_json::from_str(&g).map_err(|_| "shape")?;
        let provider_said_spent = previous_success || matches!(outcome, Outcome::Reset | Outcome::PriorSuccess);
        let agy = before.identity.provider == crate::reset_agy::PROVIDER;
        let sent = if agy {
            Self::agy_sent(&tx, attempt)?
        } else if before.identity.provider == "zai" {
            Self::zai_sent(&tx, attempt)?
        } else {
            None
        };
        let never_sent = agy && sent.is_none();
        let after = if before.identity.provider == "zai" {
            let current: Option<i64> = sql(tx
                .query_row(
                    "SELECT value FROM read_ticket_counters WHERE account=?",
                    [account],
                    |r| r.get(0),
                )
                .optional())?;
            let same_account = Self::account_canonical_from(&tx, account)? == Some(Self::canonical(&before)?);
            let route = hash(account);
            after.filter(|a| {
                same_account
                    && sent.is_some_and(|sent| a.observed_at_ms >= sent.at_ms)
                    && a.read_ticket.as_ref().is_some_and(|ticket| {
                        ticket.route_key == route && ticket.order().is_some_and(|order| Some(order) == current)
                    })
            })
        } else {
            after.filter(|a| !agy || sent.is_some_and(|sent| a.order() > Some(sent.read_order)))
        };
        let end = after
            .filter(|_| matches!(outcome, Outcome::Reset | Outcome::Ambiguous | Outcome::PriorSuccess))
            .filter(|a| newer_snapshot(&before, a, now))
            .zip(rules(&before.identity.provider))
            .map_or(Ok(End::Open), |(a, r)| -> Result<End> {
                let claim = Claim {
                    before: &before,
                    grant: &g,
                    said_yes: provider_said_spent,
                    waited_ms: sent.map_or(0, |sent| a.observed_at_ms.saturating_sub(sent.at_ms)),
                    missed_at_ms: if agy {
                        Self::missed_before(&tx, attempt, a)?
                    } else {
                        None
                    },
                };
                Ok(r.end(&claim, a))
            })?;
        let (result, pending) = if never_sent {
            ("not-sent", false)
        } else {
            match end {
                End::Claimed { .. } => ("claimed", false),
                End::NotApplied { .. } => ("not-applied", false),
                End::Used { .. } => ("already-used", false),
                End::Expired => ("no-credit", false),
                End::Open | End::Missed => match outcome {
                    Outcome::Reset | Outcome::Ambiguous => ("claimed-unconfirmed", true),
                    Outcome::Nothing => ("nothing-to-reset", false),
                    Outcome::NoCredit => ("no-credit", false),
                    Outcome::AlreadyUsed => ("already-used", false),
                    Outcome::PriorSuccess => ("claimed-unconfirmed", true),
                    Outcome::Cooldown => ("cooldown", false),
                    Outcome::RateLimited => ("rate-limited", false),
                    Outcome::SignedOut => ("signed-out", false),
                    Outcome::IdentityChanged => ("identity-changed", false),
                    Outcome::Unavailable => ("unavailable", false),
                    Outcome::NotSent if previous_success => ("claimed-unconfirmed", true),
                    Outcome::NotSent => ("not-sent", false),
                },
            }
        };
        let provider_success = provider_said_spent;
        let changed = sql(tx.execute(
            "UPDATE attempts SET outcome=?,pending=?,provider_success=? WHERE key=? AND account=? AND pending=1",
            params![result, pending, provider_success, attempt, account],
        ))?;
        if changed == 0 {
            let response = Self::committed_result(&tx, account, attempt)?;
            sql(tx.commit())?;
            return Ok(response);
        }
        if matches!(outcome, Outcome::Cooldown | Outcome::RateLimited) {
            let delay = retry_after_ms.unwrap_or(60_000).clamp(1_000, 86_400_000);
            sql(tx.execute("INSERT INTO holds VALUES(?,?) ON CONFLICT(account) DO UPDATE SET until_ms=max(until_ms,excluded.until_ms)",params![before.identity.lock_key()?,now+delay]))?;
        }
        Self::audit(&tx, now, account, "verification", attempt, result, {
            let mut details = json!({"provider":before.identity.provider,"kind":g.kind,"grantHash":hash(g.id.as_deref().unwrap_or("")),"idempotencyHash":hash(attempt),"providerSuccess":provider_success,"providerOutcome":outcome.word(),"verified":matches!(end, End::Claimed { still_left: None }),"beforeCount":g.left,"afterCount":after.and_then(|a|a.grants.iter().find(|n|n.id==g.id).map(|n|n.left)),"beforeWindows":before.windows,"afterWindows":after.map(|a|&a.windows)});
            match end {
                End::Missed => {
                    details["goneOrder"] = json!(after.and_then(Snapshot::order));
                    details["goneAtMs"] = json!(after.map(|a| a.observed_at_ms));
                }
                End::Used { .. } | End::Expired => details["answerLost"] = json!(true),
                _ => {}
            }
            if let End::Claimed { still_left: Some(left) }
            | End::NotApplied { still_left: Some(left) }
            | End::Used { still_left: Some(left) } = end
            {
                details["stillLeft"] = json!(left);
            }
            if matches!(end, End::Claimed { .. })
                && before.identity.provider == "zai"
                && let Some(at) = after.and_then(|a| a.weekly_reset_at_ms)
            {
                details["weeklyResetAtMs"] = json!(at);
            }
            if result == "not-sent"
                && let Some(reason) = reason.filter(|r| refusal_reason(&details["provider"], r))
            {
                details["refusalReason"] = json!(reason);
            }
            details
        })?;
        let response = Self::committed_result(&tx, account, attempt)?;
        sql(tx.commit())?;
        Ok(response)
    }
    fn zai_sent(tx: &Connection, attempt: &str) -> Result<Option<Sent>> {
        sql(tx
            .query_row("SELECT started_ms FROM zai_sends WHERE attempt=?", [attempt], |r| {
                Ok(Sent {
                    at_ms: r.get(0)?,
                    read_order: 0,
                })
            })
            .optional())
    }
    fn agy_sent(tx: &Connection, attempt: &str) -> Result<Option<Sent>> {
        sql(tx
            .query_row(
                "SELECT MIN(s.started_ms,COALESCE((SELECT MIN(at_ms) FROM history WHERE event='verification' AND target_hash=?2),s.started_ms)),s.read_order FROM agy_sends s WHERE s.attempt=?1",
                params![attempt, hash(attempt)],
                |r| {
                    Ok(Sent {
                        at_ms: r.get(0)?,
                        read_order: r.get(1)?,
                    })
                },
            )
            .optional())
    }
    fn missed_before(tx: &Connection, attempt: &str, after: &Snapshot) -> Result<Option<i64>> {
        let mut rows =
            sql(tx.prepare("SELECT details FROM history WHERE event='verification' AND target_hash=? ORDER BY seq"))?;
        let stored = sql(rows.query_map([hash(attempt)], |r| r.get::<_, String>(0)))?;
        for details in stored {
            let details: Value = serde_json::from_str(&sql(details)?).map_err(|_| "shape")?;
            if details["goneOrder"]
                .as_i64()
                .is_some_and(|earlier| Some(earlier) < after.order())
            {
                return Ok(details["goneAtMs"].as_i64());
            }
        }
        Ok(None)
    }
    pub fn pending(&self, account: &str, now: i64) -> Result<Value> {
        let tx = sql(rusqlite::Transaction::new_unchecked(
            &self.db,
            rusqlite::TransactionBehavior::Immediate,
        ))?;
        let now = (self.clock)(now)?;
        Self::expire_tokens(&tx, now)?;
        let canonical = Self::account_canonical_from(&tx, account)?;
        let binding: Option<i64> = sql(tx
            .query_row("SELECT binding_revision FROM aliases WHERE account=?", [account], |r| {
                r.get(0)
            })
            .optional())?;
        let mut response = json!({"attemptKey":null,"pendingAttempt":null,"history":[],"canonicalAccountKey":canonical,"bindingRevision":canonical.as_ref().map(|_|binding.unwrap_or(0).to_string())});
        if let Some(canonical) = canonical {
            response = Self::with_evidence(&tx, &canonical, response)?;
            response["attemptKey"] = response["evidence"]["pendingAttempts"][0]["attemptKey"].clone();
            response["pendingAttempt"] = response["attemptKey"].clone();
            response["history"] = Self::history_for(&tx, &canonical)?;
        }
        let changed: bool = sql(tx.query_row(
            "SELECT COALESCE((SELECT account_changed FROM route_capture_bindings WHERE account=?),0)",
            [account],
            |r| r.get(0),
        ))?;
        if changed {
            response["reason"] = json!("account-changed-usage-unavailable");
        }
        sql(tx.commit())?;
        Ok(response)
    }
    pub fn check(&mut self, account: &str, attempt: &str, after: &Snapshot, now: i64) -> Result<Value> {
        let canonical = self.account_canonical(account)?;
        let owner: String = sql(self.db.query_row(
            "SELECT account FROM attempts WHERE key=? AND (lock_key=? OR (account=? AND ? IS NULL))",
            params![attempt, canonical, account, canonical],
            |r| r.get(0),
        ))?;
        self.finish(&owner, attempt, Outcome::Ambiguous, Some(after), now, None)
    }
    pub fn history(&self, account: &str) -> Result<Value> {
        let tx = sql(self.db.unchecked_transaction())?;
        let Some(canonical) = Self::account_canonical_from(&tx, account)? else {
            return Ok(json!([]));
        };
        let response = Self::history_for(&tx, &canonical)?;
        sql(tx.commit())?;
        Ok(response)
    }
    pub fn attempt_snapshot(&self, account: &str, attempt: &str) -> Result<Option<Snapshot>> {
        let before: Option<String> = sql(self
            .db
            .query_row(
                "SELECT before_json FROM attempts WHERE key=? AND account=?",
                params![attempt, account],
                |r| r.get(0),
            )
            .optional())?;
        before
            .map(|s| serde_json::from_str(&s).map_err(|_| "shape"))
            .transpose()
    }
    pub fn reusable_claude_snapshot(&self, account: &str, key: &str, max_age_ms: i64) -> Result<Option<Snapshot>> {
        self.reusable_claude_snapshot_at(account, key, wall_now()?, max_age_ms)
    }
    pub fn reusable_claude_snapshot_at(
        &self,
        account: &str,
        key: &str,
        now: i64,
        max_age_ms: i64,
    ) -> Result<Option<Snapshot>> {
        if !account.starts_with("claude:") || max_age_ms <= 0 || !opaque(key) {
            return Ok(None);
        }
        let now = (self.clock)(now)?;
        let stored: Option<(String, String)> = sql(self
            .db
            .query_row(
                "SELECT snapshot,grant_json FROM targets WHERE key=? AND account=?",
                params![key, account],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional())?;
        let Some((snapshot_json, grant_json)) = stored else {
            return Ok(None);
        };
        let snapshot: Snapshot = serde_json::from_str(&snapshot_json).map_err(|_| "shape")?;
        let grant: Grant = serde_json::from_str(&grant_json).map_err(|_| "shape")?;
        if snapshot.identity.provider != "claude"
            || snapshot.validate(now).is_err()
            || now - snapshot.observed_at_ms > max_age_ms
        {
            return Ok(None);
        }
        let Some(ticket) = snapshot.read_ticket.as_ref() else {
            return Ok(None);
        };
        let Some(sequence) = ticket.order() else {
            return Ok(None);
        };
        if ticket.capture_version != 1 || ticket.route_key != hash(account) {
            return Ok(None);
        }
        let (issued, accepted): (i64, i64) = sql(self.db.query_row(
            "SELECT COALESCE((SELECT value FROM read_ticket_counters WHERE account=?),0),COALESCE((SELECT ticket FROM route_read_fences WHERE account=?),0)",
            params![account, account],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ))?;
        if sequence != issued || sequence < accepted {
            return Ok(None);
        }
        let canonical = Self::canonical(&snapshot)?;
        let capture: Option<(String, i64, bool)> = sql(self
            .db
            .query_row(
                "SELECT lock_key,since_ticket,account_changed FROM route_capture_bindings WHERE account=?",
                [account],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional())?;
        if let Some((lock_key, since_ticket, account_changed)) = capture
            && (lock_key != canonical || account_changed || sequence < since_ticket)
        {
            return Ok(None);
        }
        let alias: Option<String> = sql(self
            .db
            .query_row("SELECT lock_key FROM aliases WHERE account=?", [account], |r| r.get(0))
            .optional())?;
        if alias.as_ref().is_some_and(|lock_key| lock_key != &canonical) {
            return Ok(None);
        }
        if blocked(&snapshot, &grant, now).is_some() {
            return Ok(None);
        }
        let hold: Option<i64> = sql(self
            .db
            .query_row("SELECT until_ms FROM holds WHERE account=?", [&canonical], |r| r.get(0))
            .optional())?;
        if hold.is_some_and(|until| until > now) {
            return Ok(None);
        }
        let pending: i64 = sql(self.db.query_row(
            "SELECT count(*) FROM attempts WHERE lock_key=? AND pending=1",
            [&canonical],
            |r| r.get(0),
        ))?;
        if pending > 0 {
            return Ok(None);
        }
        Ok(Some(snapshot))
    }
    pub fn route_binding(&self, account: &str) -> Result<Option<(String, i64)>> {
        sql(self
            .db
            .query_row(
                "SELECT lock_key,binding_revision FROM aliases WHERE account=?",
                [account],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional())
    }
    pub fn reusable_claude_inventory(&self, account: &str, max_age_ms: i64) -> Result<Option<Value>> {
        self.reusable_claude_inventory_at(account, wall_now()?, max_age_ms)
    }
    pub fn reusable_claude_inventory_at(&self, account: &str, now: i64, max_age_ms: i64) -> Result<Option<Value>> {
        if !account.starts_with("claude:") || max_age_ms <= 0 {
            return Ok(None);
        }
        let tx = sql(rusqlite::Transaction::new_unchecked(
            &self.db,
            rusqlite::TransactionBehavior::Immediate,
        ))?;
        let now = (self.clock)(now)?;
        Self::expire_tokens(&tx, now)?;
        let latest_json: Option<String> = sql(tx
            .query_row(
                "SELECT snapshot FROM targets WHERE account=? ORDER BY rowid DESC LIMIT 1",
                [account],
                |r| r.get(0),
            )
            .optional())?;
        let Some(latest_json) = latest_json else {
            sql(tx.commit())?;
            return Ok(None);
        };
        let snapshot: Snapshot = serde_json::from_str(&latest_json).map_err(|_| "shape")?;
        if snapshot.identity.provider != "claude"
            || snapshot.grants.is_empty()
            || snapshot.validate(now).is_err()
            || now - snapshot.observed_at_ms > max_age_ms
        {
            sql(tx.commit())?;
            return Ok(None);
        }
        let Some(ticket) = snapshot.read_ticket.as_ref() else {
            sql(tx.commit())?;
            return Ok(None);
        };
        let Some(sequence) = ticket.order() else {
            sql(tx.commit())?;
            return Ok(None);
        };
        if ticket.capture_version != 1 || ticket.route_key != hash(account) {
            sql(tx.commit())?;
            return Ok(None);
        }
        let (issued, accepted): (i64, i64) = sql(tx.query_row(
            "SELECT COALESCE((SELECT value FROM read_ticket_counters WHERE account=?),0),COALESCE((SELECT ticket FROM route_read_fences WHERE account=?),0)",
            params![account, account],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ))?;
        if sequence != issued || sequence < accepted {
            sql(tx.commit())?;
            return Ok(None);
        }
        let canonical = Self::canonical(&snapshot)?;
        let capture: Option<(String, i64, bool)> = sql(tx
            .query_row(
                "SELECT lock_key,since_ticket,account_changed FROM route_capture_bindings WHERE account=?",
                [account],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional())?;
        if let Some((lock_key, since_ticket, account_changed)) = capture
            && (lock_key != canonical || account_changed || sequence < since_ticket)
        {
            sql(tx.commit())?;
            return Ok(None);
        }
        let alias: Option<(String, i64)> = sql(tx
            .query_row(
                "SELECT lock_key,binding_revision FROM aliases WHERE account=?",
                [account],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional())?;
        let Some((alias_key, binding_revision)) = alias else {
            sql(tx.commit())?;
            return Ok(None);
        };
        if alias_key != canonical {
            sql(tx.commit())?;
            return Ok(None);
        }
        let hold: Option<i64> = sql(tx
            .query_row("SELECT until_ms FROM holds WHERE account=?", [&canonical], |r| r.get(0))
            .optional())?;
        if hold.is_some_and(|until| until > now) {
            sql(tx.commit())?;
            return Ok(None);
        }
        let completed_since = {
            let mut stmt =
                sql(tx.prepare("SELECT key,pending,provider_success FROM attempts WHERE lock_key=? AND created>=?"))?;
            let rows = sql(stmt.query_map(params![canonical, snapshot.observed_at_ms], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?, r.get::<_, bool>(2)?))
            }))?;
            let mut completed = false;
            for row in rows {
                let (attempt_key, pending, provider_success) = sql(row)?;
                if !pending || provider_success {
                    completed = true;
                    break;
                }
                let verified_row: bool = sql(tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM history WHERE event='verification' AND target_hash=?)",
                    [hash(&attempt_key)],
                    |r| r.get(0),
                ))?;
                if verified_row {
                    completed = true;
                    break;
                }
            }
            completed
        };
        if completed_since {
            sql(tx.commit())?;
            return Ok(None);
        }
        let matched = {
            let mut stmt =
                sql(tx.prepare("SELECT key,snapshot,grant_json FROM targets WHERE account=? ORDER BY rowid ASC"))?;
            let query = sql(stmt.query_map([account], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
            }))?;
            let mut matched = vec![];
            for row in query {
                let (key, row_snap_json, grant_json) = sql(row)?;
                let row_snap: Snapshot = serde_json::from_str(&row_snap_json).map_err(|_| "shape")?;
                if row_snap.read_ticket == snapshot.read_ticket {
                    let grant: Grant = serde_json::from_str(&grant_json).map_err(|_| "shape")?;
                    matched.push((key, grant));
                }
            }
            matched
        };
        if matched.len() != snapshot.grants.len() {
            sql(tx.commit())?;
            return Ok(None);
        }
        let rows: Vec<Value> = matched
            .iter()
            .map(|(key, grant)| public(&snapshot, grant, key, now))
            .collect();
        let mut response = Self::with_evidence(
            &tx,
            &canonical,
            json!({
                "status": "ok",
                "observedAtMs": snapshot.observed_at_ms,
                "sourceAgeMs": now - snapshot.observed_at_ms,
                "canonicalAccountKey": canonical,
                "bindingRevision": binding_revision.to_string(),
                "grants": rows,
            }),
        )?;
        response["history"] = Self::history_for(&tx, &canonical)?;
        response["pendingAttempt"] = response["evidence"]["pendingAttempts"][0]["attemptKey"].clone();
        sql(tx.commit())?;
        Ok(Some(response))
    }
    pub fn ledger_inventory(&self, account: &str, max_age_ms: i64) -> Result<Value> {
        self.ledger_inventory_at(account, wall_now()?, max_age_ms)
    }
    pub fn ledger_inventory_at(&self, account: &str, now: i64, max_age_ms: i64) -> Result<Value> {
        if account.starts_with("claude:")
            && let Some(reused) = self.reusable_claude_inventory_at(account, now, max_age_ms)?
        {
            return Ok(reused);
        }
        let mut response = self.pending(account, now)?;
        response["status"] = json!("ledger");
        response["grants"] = json!([]);
        Ok(response)
    }
    fn history_for(db: &Connection, canonical: &str) -> Result<Value> {
        let mut targets = std::collections::HashSet::new();
        let mut stmt = sql(db.prepare("SELECT key,snapshot FROM targets"))?;
        let rows = sql(stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))))?;
        for row in rows {
            let (key, snapshot) = sql(row)?;
            let snapshot: Snapshot = serde_json::from_str(&snapshot).map_err(|_| "shape")?;
            if Self::canonical(&snapshot)? == canonical {
                targets.insert(hash(&key));
            }
        }
        let mut attempts = std::collections::HashSet::new();
        let mut stmt = sql(db.prepare("SELECT key,target FROM attempts WHERE lock_key=?"))?;
        let rows = sql(stmt.query_map([canonical], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))))?;
        for row in rows {
            let (key, target) = sql(row)?;
            attempts.insert(hash(&key));
            targets.insert(hash(&target));
        }
        let mut stmt = sql(db.prepare("SELECT at_ms,event,target_hash,outcome,details,seq FROM history ORDER BY seq"))?;
        let rows = sql(stmt.query_map([], |r| {
            Ok(json!({"sequence":r.get::<_,i64>(5)?.to_string(),"atMs":r.get::<_,i64>(0)?,"event":r.get::<_,String>(1)?,"targetHash":r.get::<_,String>(2)?,"outcome":r.get::<_,String>(3)?,"details":serde_json::from_str::<Value>(&r.get::<_,String>(4)?).unwrap_or(Value::Null)}))
        }))?;
        let mut events = vec![];
        for row in rows {
            let event = sql(row)?;
            let key = event["targetHash"].as_str().unwrap_or("");
            let owned = match event["event"].as_str() {
                Some("prepare" | "attempt") => targets.contains(key),
                Some("verification") => attempts.contains(key),
                _ => false,
            };
            if owned {
                events.push(event);
            }
        }
        Ok(Value::Array(events))
    }
}
#[derive(Clone, Copy)]
pub enum Outcome {
    Reset,
    Ambiguous,
    Nothing,
    NoCredit,
    AlreadyUsed,
    PriorSuccess,
    Cooldown,
    RateLimited,
    SignedOut,
    IdentityChanged,
    Unavailable,
    NotSent,
}
const REFUSAL_REASONS: &[&str] = &[
    "identity-unconfirmed",
    "signed-out",
    "rate-limited",
    "no-matching-code-login",
    "ambiguous-code-login",
];
fn refusal_reason(provider: &Value, reason: &str) -> bool {
    REFUSAL_REASONS.contains(&reason)
        || provider == "claude"
            && matches!(
                reason,
                "identity-changed"
                    | "grant-unavailable"
                    | "no-weekly-usage"
                    | "no-fable-usage"
                    | "refill-windows-unconfirmed"
                    | "reset-ineligible-surface"
                    | "reset-ineligible-cli-version"
                    | "reset-ineligible-config-off"
                    | "reset-ineligible-tier"
                    | "reset-ineligible-seat"
                    | "reset-ineligible-mobile"
                    | "reset-ineligible-tenure"
                    | "reset-ineligible-other-experiment"
                    | "reset-ineligible-other"
            )
        || provider == "zai" && matches!(reason, "claim-unproven" | "grant-changed" | "identity-changed")
        || provider == crate::reset_agy::PROVIDER
            && matches!(
                reason,
                "already-running"
                    | "grant-changed"
                    | "identity-changed"
                    | "grant-unavailable"
                    | "agy-too-old"
                    | "credential-host-unavailable"
            )
        || provider == "codex"
            && matches!(
                reason,
                "step3-reset-renewal-due"
                    | "step3-reset-unavailable"
                    | "identity-changed"
                    | "grant-changed"
                    | "exact-grant-unavailable"
            )
}
impl Outcome {
    fn word(self) -> &'static str {
        match self {
            Self::Reset => "reset",
            Self::Ambiguous => "unconfirmed",
            Self::Nothing => "nothing-to-reset",
            Self::NoCredit => "no-credit",
            Self::AlreadyUsed => "already-used",
            Self::PriorSuccess => "already-redeemed",
            Self::Cooldown => "cooldown",
            Self::RateLimited => "rate-limited",
            Self::SignedOut => "signed-out",
            Self::IdentityChanged => "identity-changed",
            Self::Unavailable => "unavailable",
            Self::NotSent => "not-sent",
        }
    }
}
#[derive(Debug)]
pub struct Write {
    pub method: &'static str,
    pub body: Value,
    pub identity: Identity,
    pub source_binding: String,
}
impl Write {
    fn new(s: &Snapshot, g: &Grant, key: &str) -> Result<Self> {
        let (method, body) = rules(&s.identity.provider)
            .ok_or("provider-read-only")?
            .write(s, g, key)?;
        Ok(Self {
            method,
            body,
            identity: s.identity.clone(),
            source_binding: s.source_binding.clone(),
        })
    }
}
fn newer_snapshot(before: &Snapshot, after: &Snapshot, now: i64) -> bool {
    let before_order = before
        .read_ticket
        .as_ref()
        .filter(|ticket| ticket.capture_version == 1)
        .map_or(Some(0), ReadTicket::order);
    let newer = matches!((before_order, after.order()), (Some(before), Some(after)) if after > before);
    after.validate(now).is_ok()
        && rules(&before.identity.provider).is_some_and(|r| r.same_account(&before.identity, &after.identity))
        && newer
}

fn wall_now() -> Result<i64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| "clock")?
        .as_millis()
        .try_into()
        .map_err(|_| "clock")
}

pub const SERVICE_OPS: [&str; 8] = [
    "pending",
    "inventory",
    "prepareGate",
    "claimGate",
    "prepare",
    "begin",
    "finish",
    "check",
];

pub fn service_call(db_path: &Path, body: &[u8]) -> Result<Value> {
    let mut input: serde_json::Map<String, Value> = serde_json::from_slice(body).map_err(|_| "shape")?;
    let op = input.remove("op").ok_or("shape")?;
    let op = op.as_str().ok_or("shape")?;
    let exact = |input: &serde_json::Map<String, Value>, keys: &[&str]| {
        input.len() == keys.len() && keys.iter().all(|k| input.get(*k).is_some_and(Value::is_string))
    };
    if input.contains_key("dbPath") {
        return Err("shape");
    }
    let path = Value::String(db_path.to_str().ok_or("unsafe-storage")?.into());
    match op {
        "sourceCodexRead" => {
            if !exact(&input, &["routeAccount", "home", "expectedAccount", "profile", "host"]) {
                return Err("shape");
            }
            input.insert("dbPath".into(), path);
            input.insert("write".into(), Value::Null);
            crate::reset_source::dispatch(&Value::Object(input).to_string())
        }
        "sourceClaudeRead" => {
            if input.len() != 2
                || !input.get("routeAccount").is_some_and(Value::is_string)
                || !input.contains_key("command")
            {
                return Err("shape");
            }
            input.insert("dbPath".into(), path);
            crate::reset_claude_source::dispatch(&Value::Object(input).to_string())
        }
        _ => {
            let entropy = input.get("entropy").and_then(Value::as_str).ok_or("shape")?;
            if !SERVICE_OPS.contains(&op) || !opaque(entropy) {
                return Err("shape");
            }
            input.insert("op".into(), Value::String(op.into()));
            input.insert("dbPath".into(), path);
            dispatch(&Value::Object(input).to_string())
        }
    }
}

pub fn dispatch(args: &str) -> Result<Value> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Input {
        db_path: String,
        op: String,
        account: String,
        now_ms: i64,
        #[serde(default)]
        key: String,
        #[serde(default)]
        caller: String,
        #[serde(default)]
        token: String,
        #[serde(default)]
        entropy: String,
        snapshot: Option<Snapshot>,
        outcome: Option<String>,
        retry_after_ms: Option<i64>,
        #[serde(default)]
        reason: Option<String>,
    }
    let a: Input = serde_json::from_str(args).map_err(|_| "shape")?;
    let _request_clock = a.now_ms;
    let mut s = Store::open_with_clock(Path::new(&a.db_path), |_| wall_now())?;
    let now_ms = wall_now()?;
    let snapshot = || a.snapshot.as_ref().ok_or("inventory-unavailable");
    match a.op.as_str() {
        "prepareGate" | "claimGate" => {
            s.gate(&a.account, &a.key, now_ms, a.op == "prepareGate")?;
            Ok(json!({"ok":true}))
        }
        "inventory" => s.inventory(&a.account, snapshot()?, now_ms, &a.entropy),
        "prepare" => s.prepare(&a.account, &a.key, &a.caller, snapshot()?, now_ms, &a.entropy),
        "begin" => {
            let w = s.begin(&a.account, &a.key, &a.caller, &a.token, snapshot()?, now_ms, &a.entropy)?;
            Ok(
                json!({"method":w.method,"body":w.body,"identity":w.identity,"sourceBinding":w.source_binding,"attemptKey":a.entropy,"routeAccount":a.account}),
            )
        }
        "finish" => {
            let o = match a.outcome.as_deref() {
                Some("reset") => Outcome::Reset,
                Some("nothingToReset") => Outcome::Nothing,
                Some("noCredit") => Outcome::NoCredit,
                Some("alreadyRedeemed") => Outcome::PriorSuccess,
                Some("already-used") => Outcome::AlreadyUsed,
                Some("cooldown") => Outcome::Cooldown,
                Some("rate-limited") => Outcome::RateLimited,
                Some("signed-out") => Outcome::SignedOut,
                Some("identity-changed") => Outcome::IdentityChanged,
                Some("unavailable") => Outcome::Unavailable,
                Some("not-sent") => Outcome::NotSent,
                _ => Outcome::Ambiguous,
            };
            s.finish_refused(
                &a.account,
                &a.key,
                o,
                a.snapshot.as_ref(),
                now_ms,
                a.retry_after_ms,
                a.reason.as_deref(),
            )
        }
        "check" => s.check(&a.account, &a.key, snapshot()?, now_ms),
        "history" => s.history(&a.account),
        "pending" => s.pending(&a.account, now_ms),
        _ => Err("unknown-method"),
    }
}
