use crate::{
    db::Index,
    engine::{Engine, LogId, Projector},
    error::{Error, Result},
    event::Event,
    fail,
    log::Finding,
    msgpack,
};
use redb::{ReadableTable, WriteTransaction};
use serde::{Deserialize, Serialize};

const RECORDED: Index = redb::TableDefinition::new("login_events_recorded");
pub const BATCH_LIMIT: usize = 128;
pub const WINDOW_MS: i64 = 30 * 86_400_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Transition {
    Delivered,
    Removed,
    Applied,
    Expiring,
}

impl Transition {
    fn word(self) -> &'static str {
        match self {
            Self::Delivered => "login.delivered",
            Self::Removed => "login.removed",
            Self::Applied => "login.applied",
            Self::Expiring => "login.expiring",
        }
    }

    fn parse(word: &str) -> Option<Self> {
        match word {
            "login.delivered" => Some(Self::Delivered),
            "login.removed" => Some(Self::Removed),
            "login.applied" => Some(Self::Applied),
            "login.expiring" => Some(Self::Expiring),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    ClaudeToken,
    ApiKey,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Fact {
    pub login_id: String,
    pub kind: Kind,
    pub account: String,
    pub computer: String,
    pub fingerprint: String,
    pub expires_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Record {
    pub transition: Transition,
    pub observed_at_ms: u64,
    pub operation: Option<String>,
    pub fact: Fact,
}

fn hex(value: &str, length: usize) -> bool {
    value.len() == length && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn account_key(account: &str) -> String {
    crate::fsx::sha256_hex(account.as_bytes())
}

pub fn ending_soon(expires_at: Option<&str>, now: i64) -> bool {
    expires_at
        .and_then(end_ms)
        .is_some_and(|end| end > now && end <= now.saturating_add(WINDOW_MS))
}

pub fn ended(expires_at: Option<&str>, now: i64) -> bool {
    expires_at.and_then(end_ms).is_some_and(|end| end <= now)
}

fn end_ms(stamp: &str) -> Option<i64> {
    if stamp.len() != 20 || !stamp.is_ascii() || !stamp.ends_with('Z') {
        return None;
    }
    let at = aac_num::ecma::parse_instant(stamp)?;
    let canonical = aac_num::ecma::to_iso_string(at)?;
    (canonical.get(..19) == stamp.get(..19)).then_some(at)
}

impl Fact {
    pub fn valid(&self) -> bool {
        hex(&self.login_id, 8)
            && hex(&self.account, 64)
            && (1..=64).contains(&self.computer.len())
            && self
                .computer
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            && self.fingerprint.strip_prefix("sha256:").is_some_and(|fp| hex(fp, 16))
            && self.expires_at.as_deref().is_none_or(|stamp| end_ms(stamp).is_some())
    }
}

impl Record {
    fn key(&self) -> Result<String> {
        let valid_operation = match self.transition {
            Transition::Expiring => {
                self.operation.is_none()
                    && i64::try_from(self.observed_at_ms)
                        .is_ok_and(|now| ending_soon(self.fact.expires_at.as_deref(), now))
            }
            _ => self.operation.as_deref().is_some_and(|id| hex(id, 32)),
        };
        if !valid_operation || !self.fact.valid() {
            fail!("invalid", "invalid login event fields");
        }
        let key = serde_json::to_vec(&(self.transition, &self.operation, &self.fact))?;
        Ok(crate::fsx::sha256_hex(&key))
    }
}

const FACT_FIELDS: [&str; 6] = ["loginId", "kind", "account", "computer", "fingerprint", "expiresAt"];

fn replayed_fact(payload: serde_json::Value) -> Option<Fact> {
    let serde_json::Value::Object(mut fields) = payload else {
        return None;
    };
    fields.retain(|key, _| FACT_FIELDS.contains(&key.as_str()));
    serde_json::from_value(serde_json::Value::Object(fields)).ok()
}

pub(crate) struct LoginProjector;

impl Projector for LoginProjector {
    fn name(&self) -> &'static str {
        "login_events"
    }

    fn version(&self) -> u32 {
        1
    }

    fn reads(&self, log: LogId) -> bool {
        matches!(log, LogId::Ledger)
    }

    fn reset(&self, txn: &WriteTransaction) -> Result<()> {
        txn.delete_table(RECORDED)?;
        txn.open_table(RECORDED)?;
        Ok(())
    }

    fn apply(&self, txn: &WriteTransaction, _: LogId, event: &Event) -> Result<Vec<Finding>> {
        if Transition::parse(&event.event_type).is_none() {
            return Ok(Vec::new());
        }
        let Some(key) = event.idempotency_key.as_deref().filter(|key| hex(key, 64)) else {
            fail!("invalid", "login event has an invalid idempotency key");
        };
        let fact = replayed_fact(msgpack::to_json(&event.payload))
            .ok_or_else(|| Error::new("invalid", "invalid login event payload"))?;
        if !fact.valid() {
            fail!("invalid", "invalid login event fields");
        }
        txn.open_table(RECORDED)?.insert(key.as_bytes(), ())?;
        Ok(Vec::new())
    }
}

pub fn record(engine: &Engine, records: &[Record]) -> Result<usize> {
    if records.len() > BATCH_LIMIT {
        fail!("too_large", "login event batch too large");
    }
    engine.commit(LogId::Ledger, |batch| {
        for record in records {
            let key = record.key()?;
            let already_recorded = batch.txn.open_table(RECORDED)?.get(key.as_bytes())?.is_some();
            if !already_recorded {
                let payload = msgpack::from_json(&serde_json::to_value(&record.fact)?)?;
                let mut event = Event::new(record.transition.word(), record.observed_at_ms, payload);
                event.idempotency_key = Some(key);
                batch.push(event)?;
            }
        }
        Ok(batch.len())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record_for(transition: Transition) -> Record {
        Record {
            transition,
            observed_at_ms: 1_796_169_600_000,
            operation: (transition != Transition::Expiring).then(|| "0123456789abcdef0123456789abcdef".into()),
            fact: Fact {
                login_id: "01234567".into(),
                kind: Kind::ClaudeToken,
                account: account_key("claude:fixture"),
                computer: "linux-test".into(),
                fingerprint: "sha256:0000000000000000".into(),
                expires_at: Some("2026-12-30T00:00:00Z".into()),
            },
        }
    }

    #[test]
    fn login_events_are_sanitized_and_retries_survive_reopening() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "aac-login-events-{}-{}",
            std::process::id(),
            crate::engine::now_ms()
        ));
        let path = dir.to_string_lossy();
        let rows = [
            record_for(Transition::Delivered),
            record_for(Transition::Removed),
            record_for(Transition::Applied),
            record_for(Transition::Expiring),
        ];
        let engine = crate::ops::open_engine(&path, None, None)?;
        let mut invalid = rows[0].clone();
        invalid.fact.account = "raw-account-id".into();
        assert!(record(&engine, &[rows[0].clone(), invalid]).is_err());
        assert_eq!(record(&engine, &rows)?, 4);
        assert_eq!(record(&engine, &rows)?, 0);
        engine.close()?;
        drop(engine);
        {
            let (ledger, _) = crate::log::Log::open(&dir.join("log").join("ledger"), "ledger", "l")?;
            let mut found = Vec::new();
            ledger.read_after(None, |event| {
                if Transition::parse(&event.event_type).is_some() {
                    found.push((event.event_type, msgpack::to_json(&event.payload)));
                }
                Ok(())
            })?;
            let expected: Vec<_> = rows
                .iter()
                .map(|row| Ok((row.transition.word().to_owned(), serde_json::to_value(&row.fact)?)))
                .collect::<Result<_>>()?;
            assert_eq!(found, expected);
        }
        std::fs::remove_file(dir.join("aac.redb"))?;
        let engine = crate::ops::open_engine(&path, None, None)?;
        assert_eq!(record(&engine, &rows)?, 0);
        engine.close()?;
        drop(engine);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn a_login_event_written_by_a_later_release_with_an_added_field_still_replays() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "aac-login-events-later-{}-{}",
            std::process::id(),
            crate::engine::now_ms()
        ));
        let path = dir.to_string_lossy().into_owned();
        let row = record_for(Transition::Delivered);
        let key = row.key()?;
        let mut payload = serde_json::to_value(&row.fact)?;
        payload["addedLater"] = serde_json::json!("a field a newer release writes");
        let engine = crate::ops::open_engine(&path, None, None)?;
        let committed = engine.commit(LogId::Ledger, |batch| {
            let mut event = Event::new(row.transition.word(), row.observed_at_ms, msgpack::from_json(&payload)?);
            event.idempotency_key = Some(key.clone());
            batch.push(event)?;
            Ok(batch.len())
        });
        let deduplicated = committed
            .as_ref()
            .ok()
            .map(|_| record(&engine, std::slice::from_ref(&row)));
        engine.close()?;
        drop(engine);
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(committed?, 1);
        assert_eq!(deduplicated.transpose()?, Some(0));
        Ok(())
    }
}
