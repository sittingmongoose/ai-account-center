//! Guarded reset claims. Inputs are PRIVATE collector snapshots, never browser bodies.
//! The executor seam must prove identity on the credential host before returning a snapshot.
//! No timer, switch handler or inventory read can dispatch a write.
use crate::reset_rules::rules;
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
impl ReadTicket {
    fn order(&self) -> Option<i64> {
        self.sequence
            .parse::<i64>()
            .ok()
            .filter(|n| *n > 0 && n.to_string() == self.sequence && opaque(&self.route_key))
    }
}
impl Snapshot {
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
        return Some(r.unusable_reason());
    }
    r.blocked(s, g)
}
fn public(s: &Snapshot, g: &Grant, key: &str, now: i64) -> Value {
    let kind = rules(&s.identity.provider).and_then(|r| r.kind(g));
    let (label, text) = kind.unwrap_or(("Other reset", "AAC does not know what this refills yet."));
    let known = kind.is_some();
    // An unmapped kind keeps the provider's own (sanitised) words so it can be shown as the provider names it.
    let words = if known { None } else { g.words.as_deref() };
    json!({"grantKey":key,"kind":if known{g.kind.as_str()}else{"unknown"},"label":label,"refillsText":text,"providerWords":words,"resetsLeft":g.left,"expiresAtMs":g.expires_at_ms,"claimable":blocked(s,g,now).is_none(),"claimBlockedReason":blocked(s,g,now)})
}
/// Fable also returns usage to the overall weekly allowance even when it's absent from `clears`.
fn verification_keys(g: &Grant) -> impl Iterator<Item = &str> {
    let weekly_giveback = (g.kind == "fable" && !g.clears.iter().any(|k| k == "seven_day")).then_some("seven_day");
    g.clears.iter().map(String::as_str).chain(weekly_giveback)
}

/// How much of each limit the grant targets is used in this read: the same read its confirmation is bound to.
fn usage(s: &Snapshot, g: &Grant) -> Vec<Value> {
    verification_keys(g)
        .filter_map(|k| s.windows.get(k).map(|v| json!({"id":k,"usedPercent":v})))
        .collect()
}
fn fingerprint(s: &Snapshot, g: &Grant) -> Result<String> {
    // Binds what decides spend safety: the identity, the exact grant (id, kind, the window keys it refills, count,
    // expiry, availability), the executor and the saved-source binding. The fresh eligibility check handles
    // usage requirements separately, so ordinary usage changes do not invalidate an eligible confirmation.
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

/// Entropy comes only from the trusted Node crypto adapter, never request parameters.
/// Each call must supply fresh 32-byte CSPRNG hex. It is not written to audit history.
pub struct Store {
    db: Connection,
    // The claims file this store opened; per-account capture leases live beside it.
    path: PathBuf,
    // Direct Store tests inject their explicit clock; production refreshes after every lock.
    clock: fn(i64) -> Result<i64>,
}
impl Store {
    /// Trusted execution clocks are sampled after acquiring each transaction. Direct
    /// Store callers can inject deterministic clocks; the public ABI always uses wall time.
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
        // Caller creates a dedicated owner-only directory under getCcsDir(), not a share.
        let mut db = sql(Connection::open(path))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                .map_err(|_| "storage-unavailable")?;
        }
        sql(db.busy_timeout(std::time::Duration::from_secs(5)))?;
        sql(db.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL;
            CREATE TABLE IF NOT EXISTS aliases(account TEXT PRIMARY KEY, lock_key TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS targets(key TEXT PRIMARY KEY, account TEXT NOT NULL, snapshot TEXT NOT NULL, grant_json TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS confirmations(token TEXT PRIMARY KEY, caller TEXT NOT NULL, account TEXT NOT NULL, target TEXT NOT NULL, fingerprint TEXT NOT NULL, expires INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS attempts(key TEXT PRIMARY KEY, account TEXT NOT NULL, target TEXT NOT NULL, before_json TEXT NOT NULL, grant_json TEXT NOT NULL, outcome TEXT NOT NULL, pending INTEGER NOT NULL, created INTEGER NOT NULL, lock_key TEXT NOT NULL, provider_success INTEGER NOT NULL DEFAULT 0);
            CREATE TABLE IF NOT EXISTS zai_sends(attempt TEXT PRIMARY KEY, started_ms INTEGER NOT NULL);
            CREATE UNIQUE INDEX IF NOT EXISTS pending_account ON attempts(lock_key) WHERE pending=1;
            CREATE TABLE IF NOT EXISTS holds(account TEXT PRIMARY KEY, until_ms INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS history(seq INTEGER PRIMARY KEY, at_ms INTEGER NOT NULL, account_hash TEXT NOT NULL, event TEXT NOT NULL, target_hash TEXT NOT NULL, outcome TEXT NOT NULL, details TEXT NOT NULL DEFAULT '{}');
            CREATE TABLE IF NOT EXISTS budgets(account TEXT NOT NULL, at_ms INTEGER NOT NULL);
            CREATE TRIGGER IF NOT EXISTS history_no_delete BEFORE DELETE ON history BEGIN SELECT RAISE(ABORT,'permanent audit'); END;
            CREATE TRIGGER IF NOT EXISTS history_no_update BEFORE UPDATE ON history BEGIN SELECT RAISE(ABORT,'permanent audit'); END;"))?;
        // Serialize the additive migration with all other connections. The clock is private
        // protocol metadata; audit rows and attempt identities remain immutable.
        let tx = sql(db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate))?;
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
        // Old timestamp fences are deliberately retired. Ticketless in-flight reads
        // cannot pass inventory; existing immutable targets/attempts remain readable.
        // Recover tokens issued before this additive migration from their immutable target,
        // never from a saved profile's current alias binding.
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

    /// Execution and recovery use the same server clock and expiry boundary. Expiration is
    /// ordered evidence too: a stale read cannot restore or erase a newer token obligation.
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

    /// A complete account snapshot, read inside the same transaction as the enclosing response.
    /// Counters are decimal strings so JavaScript never rounds a revision or attempt order.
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

    /// Capture the saved login first, outside any transaction, then allocate its
    /// read order and bind the identity in one immediate transaction that opens
    /// only after the callback returns. The callback must do only bounded
    /// credential capture, never provider I/O, and must not open its own store.
    /// One capture per route account runs at a time across the step and its
    /// binding record (the per-account capture lease); a concurrent capture for
    /// the same account is refused as `already-running` instead of racing the
    /// binding, while other accounts and the store's other writers proceed.
    /// Process exit or unwinding still rolls an open transaction back, and the
    /// kernel releases the lease with the process.
    pub fn capture_read<T>(&mut self, account: &str, capture: impl FnOnce() -> Result<T>) -> Result<(T, ReadTicket)> {
        self.capture_inner(account, CapturePolicy::Primary, || Ok((capture()?, None)))
    }

    /// Saved-login identity is authoritative before quotas are available. A failed
    /// provider RPC must recover this account's obligations, never the previous login's.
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

    /// Fallback-host capture: once a route already has a captured identity (either earlier in
    /// the same read via `expected` or already bound on the route), the fallback host must
    /// match that exact account and organization or fail closed as `stale-inventory` without
    /// issuing a ticket or replacing the route binding.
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

    /// The per-account capture lease: one empty private lock file per route account beside
    /// the claims file, named by the account's hash so no account text reaches the folder.
    /// Held from before the capture step until its ticket/binding transaction commits, so
    /// no two captures for one account can interleave their step and record.
    fn capture_lease(db_path: &Path, account: &str) -> Result<std::fs::File> {
        let dir = db_path.parent().ok_or("storage-unavailable")?;
        let lock = dir.join(format!("reset-capture-{}.lock", hash(account)));
        // A few short retries absorb a lock released microseconds ago (a prior capture on
        // another connection) without weakening the refusal: a real concurrent capture
        // holds the lease for its whole bounded helper run.
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(100);
        loop {
            match aac_files::try_lock_file(&lock) {
                Ok(file) => return Ok(file),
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
        // The bounded credential capture runs before the exclusive section, so a
        // stalled helper cannot delay the store's unrelated writers. The binding's
        // forward-only revision snapshot taken here is what bind_capture compares inside
        // the transaction: if any newer capture moved the binding while this one ran, this
        // older capture is refused instead of rolling the newer binding back.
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

    /// Bind a Z.ai read after the provider supplies the identity, only if no newer read
    /// has started on the route. Its credential capture and ticket precede provider I/O.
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

    /// Mark the one Z.ai dispatch immediately before its POST. Only an existing pending
    /// attempt with an identical ledger-authored write can be marked, and only once.
    pub fn mark_zai_send(&mut self, write: &Value, now: i64) -> Result<()> {
        let attempt = write["attemptKey"].as_str().filter(|key| opaque(key)).ok_or("shape")?;
        let account = write["routeAccount"].as_str().ok_or("shape")?;
        let tx = sql(self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate))?;
        let now = (self.clock)(now)?;
        let (before, grant, created): (String, String, i64) = sql(tx.query_row(
            "SELECT before_json,grant_json,created FROM attempts WHERE key=? AND account=? AND pending=1",
            params![attempt, account],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ))?;
        let before: Snapshot = serde_json::from_str(&before).map_err(|_| "shape")?;
        let grant: Grant = serde_json::from_str(&grant).map_err(|_| "shape")?;
        let exact = Write::new(&before, &grant, attempt)?;
        if before.identity.provider != "zai"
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
        sql(tx.execute("INSERT INTO zai_sends VALUES(?,?)", params![attempt, now]))?;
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
        let canonical = Self::canonical_identity(identity)?;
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
        // The capture ran outside the transaction. The binding's forward-only read-ticket
        // revision detects any newer capture, even one that returned the route to its original
        // canonical (X -> Y -> X): comparing canonical values alone cannot see that change, so
        // this older capture must not replace the newer binding with its own read.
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
        // Refusal precedes every revision, alias and target mutation, including expiry pruning.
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
        // Keep old targets so an open confirmation cannot silently select another grant.
        let mut rows = vec![];
        for (i, g) in s.grants.iter().enumerate() {
            let key = hash(&format!("{entropy}:{i}"));
            sql(tx.execute(
                "INSERT INTO targets VALUES(?,?,?,?)",
                params![key, account, encode(s)?, encode(g)?],
            ))?;
            rows.push(public(s, g, &key, now));
        }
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
    fn canonical(s: &Snapshot) -> Result<String> {
        Self::canonical_identity(&s.identity)
    }
    fn canonical_identity(identity: &Identity) -> Result<String> {
        Ok(hash(&encode(&(
            &identity.provider,
            &identity.account,
            &identity.organization,
        ))?))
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
        // Pre-alias-schema attempts and inventory targets remain discoverable after upgrade.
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
    /// Refuse known holds/limits before the adapter performs any provider read.
    /// The main prepare/begin transaction still rechecks them after the fresh read.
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
        // Cooldown wins over budgets, pending and outstanding tokens, matching
        // gate(prepare=true): a held account is refused as "cooldown" before any
        // confirmation is issued.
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
    /// Atomically consumes confirmation and durably reserves the account BEFORE any I/O.
    /// A crashed/ambiguous attempt stays pending forever until a read proves its result.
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
        // Invalid confirmations are still consumed. Roll back only a failed reservation,
        // then commit its burn; successful consumption and pending reservation commit together.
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
        // The target windows' usage in the read the claim was reserved on, just before the send. It is history,
        // never current usage; usage may have moved since the confirmation was shown.
        let before: Value = serde_json::from_str(&before).unwrap_or(Value::Null);
        let sent_usage: Vec<Value> = verification_keys(&grant)
            .filter_map(|k| before["windows"][k].as_f64().map(|v| json!({"id":k,"usedPercent":v})))
            .collect();
        // A Codex claim is confirmed by the credit alone, so its receipt names only the limits that fell.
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
    /// Called after provider send; errors and unknown bodies MUST map to Ambiguous.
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
    /// `finish` carrying the refusal reason a proven no-send named. Only one fixed
    /// allowlisted code reaches the receipt; unknown words are dropped, never provider text.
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
        // OpenAI itself answered `reset` or `alreadyRedeemed` for this attempt, now or earlier.
        let provider_said_spent = previous_success || matches!(outcome, Outcome::Reset | Outcome::PriorSuccess);
        let sent_at: Option<i64> = if before.identity.provider == "zai" {
            sql(tx
                .query_row("SELECT started_ms FROM zai_sends WHERE attempt=?", [attempt], |r| {
                    r.get(0)
                })
                .optional())?
        } else {
            None
        };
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
                    && sent_at.is_some_and(|sent| a.observed_at_ms >= sent)
                    && a.read_ticket.as_ref().is_some_and(|ticket| {
                        ticket.route_key == route && ticket.order().is_some_and(|order| Some(order) == current)
                    })
            })
        } else {
            after
        };
        let verified = matches!(outcome, Outcome::Reset | Outcome::Ambiguous | Outcome::PriorSuccess)
            && after.is_some_and(|a| verify(&before, &g, a, now, provider_said_spent));
        let unspent = matches!(outcome, Outcome::Ambiguous)
            && !provider_said_spent
            && sent_at.zip(after).is_some_and(|(sent, a)| {
                newer_snapshot(&before, a, now)
                    && rules(&before.identity.provider)
                        .is_some_and(|r| r.unspent(&before, &g, a, a.observed_at_ms.saturating_sub(sent)))
            });
        let (result, pending) = if verified {
            ("claimed", false)
        } else if unspent {
            ("not-applied", false)
        } else {
            match outcome {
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
            sql(tx.execute("INSERT INTO holds VALUES(?,?) ON CONFLICT(account) DO UPDATE SET until_ms=max(until_ms,excluded.until_ms)",params![hash(&encode(&(&before.identity.provider,&before.identity.account,&before.identity.organization))?),now+delay]))?;
        }
        Self::audit(&tx, now, account, "verification", attempt, result, {
            let mut details = json!({"provider":before.identity.provider,"kind":g.kind,"grantHash":hash(g.id.as_deref().unwrap_or("")),"idempotencyHash":hash(attempt),"providerSuccess":provider_success,"providerOutcome":outcome.word(),"verified":verified,"beforeCount":g.left,"afterCount":after.and_then(|a|a.grants.iter().find(|n|n.id==g.id).map(|n|n.left)),"beforeWindows":before.windows,"afterWindows":after.map(|a|&a.windows)});
            if verified
                && before.identity.provider == "zai"
                && let Some(at) = after.and_then(|a| a.weekly_reset_at_ms)
            {
                details["weeklyResetAtMs"] = json!(at);
            }
            // The reason is kept only for a settled no-send; earlier provider
            // success for the same attempt keeps its own answer.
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
    /// The route account's unresolved attempt, if any: the browser needs its key to check it again after a reload or
    /// from another signed-in session. Reading it sends nothing and consumes nothing.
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
    /// Read-only at the provider: this method has no Write return path.
    pub fn check(&mut self, account: &str, attempt: &str, after: &Snapshot, now: i64) -> Result<Value> {
        let canonical = self.account_canonical(account)?;
        let owner: String = sql(self.db.query_row(
            "SELECT account FROM attempts WHERE key=? AND (lock_key=? OR (account=? AND ? IS NULL))",
            params![attempt, canonical, account, canonical],
            |r| r.get(0),
        ))?;
        // verify() still compares the full original identity and source binding.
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
    /// The immutable `before_json` snapshot committed when `begin` reserved `attempt`.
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
    fn history_for(db: &Connection, canonical: &str) -> Result<Value> {
        // Route names can be reused for another login. Audit ownership comes from the
        // immutable target snapshot (prepare/attempt) or reserved attempt (verification).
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
/// The fixed reasons a proven no-send can name in its receipt and audit details.
/// Only these codes cross the helper boundary; provider text never becomes a reason.
const REFUSAL_REASONS: &[&str] = &[
    "identity-unconfirmed",
    "signed-out",
    "rate-limited",
    "no-matching-code-login",
    "ambiguous-code-login",
];
fn refusal_reason(provider: &Value, reason: &str) -> bool {
    REFUSAL_REASONS.contains(&reason)
        || provider == "zai" && matches!(reason, "claim-unproven" | "grant-changed" | "identity-changed")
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
/// Private transport request. Never serialize into an HTTP response or log.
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
fn verify(before: &Snapshot, g: &Grant, after: &Snapshot, now: i64, provider_said_spent: bool) -> bool {
    newer_snapshot(before, after, now)
        && rules(&before.identity.provider).is_some_and(|r| r.verify(before, g, after, provider_said_spent))
}

fn newer_snapshot(before: &Snapshot, after: &Snapshot, now: i64) -> bool {
    let after_order = after
        .read_ticket
        .as_ref()
        .filter(|ticket| ticket.capture_version == 1)
        .and_then(ReadTicket::order);
    // Retained attempts without a ticket precede the new source-read epoch.
    let before_order = before
        .read_ticket
        .as_ref()
        .filter(|ticket| ticket.capture_version == 1)
        .map_or(Some(0), ReadTicket::order);
    let newer = matches!((before_order, after_order), (Some(before), Some(after)) if after > before);
    after.validate(now).is_ok() && after.identity == before.identity && newer
}

fn wall_now() -> Result<i64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| "clock")?
        .as_millis()
        .try_into()
        .map_err(|_| "clock")
}

/// The ledger operations the reset claim route performs. `history` stays native-only.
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

/// The private Rust service's claims-file call (M5 lane K). The front door sends the same
/// request as the native ABI minus `dbPath`: the claims file is the one the service owns and
/// holds the writer lease for, never a path from the wire. Besides the ledger operations, the
/// two ticketed source reads also write this file (the read ticket is allocated inside the
/// capture transaction), so they move with it: `sourceCodexRead` is `resetCodexSource` without a
/// write and `sourceClaudeRead` is `resetClaudeSource`. Each runs the native function unchanged.
/// A source write never touches the file and stays with the front door.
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

/// Native ABI used only by the internal adapter. Errors are fixed codes, never raw provider bodies.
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
    // The request timestamp never authorizes execution. Each transaction samples the
    // trusted clock after acquiring its lock, including pending recovery.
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
