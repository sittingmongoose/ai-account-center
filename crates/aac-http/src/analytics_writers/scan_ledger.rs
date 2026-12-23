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
    ack: Option<Ack>,
}

struct Ack {
    digests: Digests,
    held: Buckets,
    sent: Buckets,
    next: Option<usize>,
}

impl Ledger {
    pub fn of(instance: &str, state: Option<&Value>) -> Self {
        let id = ledger_id(instance);
        let ack = state
            .map(|state| &state["settledLedger"])
            .filter(|ack| ack["id"] == id.as_str())
            .and_then(|ack| {
                Some(Ack {
                    digests: Digests::from_wire(ack["digests"].as_str()?)?,
                    held: Buckets::from_wire(ack["held"].as_str()?)?,
                    sent: match ack.get("sent") {
                        None => Buckets::default(),
                        Some(sent) => Buckets::from_wire(sent.as_str()?)?,
                    },
                    next: ack["next"]
                        .as_u64()
                        .and_then(|next| usize::try_from(next).ok())
                        .filter(|next| *next < BUCKETS),
                })
            });
        Ledger { id, ack }
    }
}

fn bucket_and_hash(key: &str, print: &Print) -> (usize, u64) {
    let fields = print.fields();
    let path_key = fields
        .path_key
        .and_then(|raw| serde_json::from_str::<Cow<'_, str>>(raw.get()).ok());
    (
        entry_bucket(key, path_key.as_deref()),
        print_hash(
            key,
            print.text(),
            fields.settled_checked_slot.map(RawValue::get),
        ),
    )
}

pub(super) fn digests(prints: &Prints) -> Digests {
    let mut digests = Digests::default();
    for (key, print) in prints.iter() {
        let (bucket, hash) = bucket_and_hash(key, print);
        digests.add(bucket, hash);
    }
    digests
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Form {
    Full,
    Held { budget: usize },
}

pub(super) struct Plan<'p, 'a> {
    ledger: &'p Ledger,
    settled: &'p [(&'a Arc<str>, &'a Print)],
    digests: Digests,
    members: Vec<Vec<usize>>,
    sizes: Vec<usize>,
}

impl<'p, 'a> Plan<'p, 'a> {
    pub fn new(
        ledger: &'p Ledger,
        settled: &'p [(&'a Arc<str>, &'a Print)],
        json_len: impl Fn(&str) -> usize,
    ) -> Self {
        let mut digests = Digests::default();
        let mut members: Vec<Vec<usize>> = vec![Vec::new(); BUCKETS];
        let mut sizes = vec![0usize; BUCKETS];
        for (index, (key, print)) in settled.iter().enumerate() {
            let (bucket, hash) = bucket_and_hash(key, print);
            digests.add(bucket, hash);
            members[bucket].push(index);
            sizes[bucket] += json_len(key) + print.text().len() + 2;
        }
        Plan {
            ledger,
            settled,
            digests,
            members,
            sizes,
        }
    }

    pub fn forms(&self) -> Vec<Form> {
        let mut forms = Vec::with_capacity(3);
        if self.ledger.ack.is_none() {
            forms.push(Form::Full);
        }
        forms.push(Form::Held {
            budget: SENT_BUDGET_BYTES,
        });
        forms.push(Form::Held { budget: 0 });
        forms
    }

    fn held(&self, bucket: usize) -> bool {
        self.ledger.ack.as_ref().is_some_and(|ack| {
            ack.held.contains(bucket) && ack.digests.get(bucket) == self.digests.get(bucket)
        })
    }

    fn first_bucket(&self) -> usize {
        self.ledger.ack.as_ref().map_or(0, |ack| {
            ack.next.unwrap_or_else(|| {
                ack.sent
                    .iter()
                    .last()
                    .map_or(0, |last| (last + 1) % BUCKETS)
            })
        })
    }

    pub fn ask(
        &self,
        form: Form,
        pack: impl Fn(&[(&'a Arc<str>, &'a Print)]) -> Option<String>,
    ) -> Option<Value> {
        let mut ask = json!({"id": self.ledger.id, "digests": self.digests.to_wire()});
        let Form::Held { budget } = form else {
            return Some(ask);
        };
        let mut sent = Buckets::default();
        let mut used = 0usize;
        let mut prints: Vec<(&'a Arc<str>, &'a Print)> = Vec::new();
        let first = self.first_bucket();
        let mut next = None;
        for bucket in (first..BUCKETS).chain(0..first) {
            if self.held(bucket) || self.members[bucket].is_empty() && self.digests.get(bucket) == 0
            {
                continue;
            }
            if used > 0 && used + self.sizes[bucket] > budget {
                next.get_or_insert(bucket);
                continue;
            }
            used += self.sizes[bucket];
            sent.insert(bucket);
            prints.extend(
                self.members[bucket]
                    .iter()
                    .map(|index| self.settled[*index]),
            );
        }
        ask["sent"] = json!(sent.to_wire());
        ask["next"] = json!(next.unwrap_or(first));
        if !prints.is_empty() {
            ask["packed"] = json!(pack(&prints)?);
        }
        Some(ask)
    }
}

pub(super) fn take_unlisted(answer: &mut Answer, kind: &str) -> Option<HashSet<Arc<str>>> {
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
