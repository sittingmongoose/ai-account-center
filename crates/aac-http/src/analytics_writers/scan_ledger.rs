use super::scan_answer::Answer;
use super::scan_print::{Print, Prints};
use aac_usage::ledger::{
    BUCKETS, Buckets, Digests, SENT_BUDGET_BYTES, entry_bucket, ledger_id, print_hash,
};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;

pub(super) struct Ledger {
    id: String,
    ack: Option<(Digests, Buckets)>,
}

impl Ledger {
    pub fn of(instance: &str, state: Option<&Value>) -> Self {
        let id = ledger_id(instance);
        let ack = state
            .map(|state| &state["settledLedger"])
            .filter(|ack| ack["id"] == id.as_str())
            .and_then(|ack| {
                Some((
                    Digests::from_wire(ack["digests"].as_str()?)?,
                    Buckets::from_wire(ack["held"].as_str()?)?,
                ))
            });
        Ledger { id, ack }
    }
}

pub(super) enum Plan {
    Full(Value),
    Held(Value),
}

pub(super) fn plan(
    ledger: &Ledger,
    settled: &[(&Arc<str>, &Print)],
    json_len: impl Fn(&str) -> usize,
    pack: impl Fn(&[(&Arc<str>, &Print)]) -> Option<String>,
) -> Option<Plan> {
    let mut digests = Digests::default();
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); BUCKETS];
    let mut sizes = vec![0usize; BUCKETS];
    for (index, (key, print)) in settled.iter().enumerate() {
        let fields = print.fields();
        let path_key = fields
            .path_key
            .and_then(|raw| serde_json::from_str::<Cow<'_, str>>(raw.get()).ok());
        let bucket = entry_bucket(key, path_key.as_deref());
        digests.add(
            bucket,
            print_hash(
                key,
                print.text(),
                fields.settled_checked_slot.map(RawValue::get),
            ),
        );
        members[bucket].push(index);
        sizes[bucket] += json_len(key) + print.text().len() + 2;
    }
    let mut ask = json!({"id": ledger.id, "digests": digests.to_wire()});
    let packable = sizes.iter().sum::<usize>() + 2 <= aac_usage::prior::MAX_SETTLED_BYTES;
    if ledger.ack.is_none() && packable {
        return Some(Plan::Full(ask));
    }
    let mut sent = Buckets::default();
    let mut used = 0usize;
    let mut prints: Vec<(&Arc<str>, &Print)> = Vec::new();
    for bucket in 0..BUCKETS {
        let held = ledger.ack.as_ref().is_some_and(|(acked, held)| {
            held.contains(bucket) && acked.get(bucket) == digests.get(bucket)
        });
        if held || members[bucket].is_empty() && digests.get(bucket) == 0 {
            continue;
        }
        if used > 0 && used + sizes[bucket] > SENT_BUDGET_BYTES {
            continue;
        }
        used += sizes[bucket];
        sent.insert(bucket);
        prints.extend(members[bucket].iter().map(|index| settled[*index]));
    }
    ask["sent"] = json!(sent.to_wire());
    if !prints.is_empty() {
        ask["packed"] = json!(pack(&prints)?);
    }
    Some(Plan::Held(ask))
}

fn take_unlisted(answer: &mut Answer, kind: &str) -> Option<HashSet<Arc<str>>> {
    let read = answer.kinds.as_mut()?.get_mut(kind)?;
    let meta = read.meta.as_object_mut()?;
    let confirmed = meta.shift_remove("confirmedUnlisted") == Some(Value::Bool(true));
    let gone = meta.shift_remove("gone");
    if !confirmed {
        return None;
    }
    Some(
        gone.as_ref()
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(Arc::from)
            .collect(),
    )
}

pub(super) fn expand_unlisted<E>(
    answer: &mut Answer,
    kind: &str,
    mut held: impl FnMut(&mut dyn FnMut(&Arc<str>, &Print)) -> Result<(), E>,
) -> Result<(), E> {
    let Some(gone) = take_unlisted(answer, kind) else {
        return Ok(());
    };
    let Some(read) = answer.kinds.as_mut().and_then(|kinds| kinds.get_mut(kind)) else {
        return Ok(());
    };
    let fresh = read.fingerprints.get_or_insert_with(Prints::default);
    let mut confirmed: Vec<Arc<str>> = Vec::new();
    held(&mut |key, print| {
        if print.is_object() && !gone.contains(key) && !fresh.contains_key(key) {
            confirmed.push(Arc::clone(key));
        }
    })?;
    for key in confirmed {
        fresh.insert(key, Print::settled_confirmed());
    }
    Ok(())
}
