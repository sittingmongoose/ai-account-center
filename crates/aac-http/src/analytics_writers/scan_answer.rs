use super::scan_print::{Prints, PrintsVisitor};
use aac_store::scan_row::{Interner, ScanMessage, ScanRow, with_interner};
use indexmap::IndexMap;
use serde::Deserialize;
use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::fmt;

static NULL: Value = Value::Null;
const MAX_GROK_MODELS: usize = 2_048;
const MAX_GROK_HOURLY_MODELS: usize = 8_192;

#[derive(Default)]
pub(super) struct Answer {
    pub version: Value,
    pub reader: Value,
    pub truncated: Value,
    pub kinds: Option<IndexMap<String, KindRead>>,
    pub rows: Vec<ScanRow>,
    pub srows: Vec<ScanRow>,
    pub messages: Vec<ScanMessage>,
    pub messages_cut: bool,
    pub discovery: Value,
    row_kinds: HashSet<String>,
    grok_atomic: Option<String>,
}

pub(super) struct Held {
    bytes: Vec<u8>,
    compressed: bool,
    pub hours_only_retry: bool,
    pub refused: Vec<String>,
}

impl Held {
    pub fn plain(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            compressed: false,
            hours_only_retry: false,
            refused: Vec::new(),
        }
    }

    pub fn refusing(self, refused: Vec<String>) -> Self {
        Self { refused, ..self }
    }

    pub fn refusing_all(refused: Vec<String>) -> Self {
        Self::plain(Vec::new()).refusing(refused)
    }

    pub fn hours_only(bytes: Vec<u8>) -> Self {
        Self {
            hours_only_retry: true,
            ..Self::plain(bytes)
        }
    }

    pub fn squeeze(&mut self) {
        if !self.compressed
            && let Ok(compressed) = zstd::bulk::compress(&self.bytes, 1)
        {
            self.bytes = compressed;
            self.compressed = true;
        }
    }

    pub fn bytes(self) -> std::io::Result<Vec<u8>> {
        if self.compressed {
            zstd::stream::decode_all(&self.bytes[..])
        } else {
            Ok(self.bytes)
        }
    }
}

#[derive(Default)]
pub(super) struct KindRead {
    pub fingerprints: Option<Prints>,
    pub replaced: Vec<String>,
    pub meta: Value,
}

impl Answer {
    /// Read an answer, its row strings and print keys shared through `strings`.
    pub fn parse(bytes: &[u8], strings: &mut Interner) -> serde_json::Result<Answer> {
        let (answer, held) = with_interner(std::mem::take(strings), || {
            let mut answer = serde_json::from_slice::<Answer>(bytes)?;
            let Some(batch) = answer.grok_atomic.take() else {
                return Ok(answer);
            };
            let bad_batch = || de::Error::custom("invalid atomic Grok reply");
            let decoded =
                aac_usage::protocol::read_grok_atomic::<Answer>(&batch).ok_or_else(bad_batch)?;
            let grok = aac_usage::read::grok::KIND;
            if decoded.grok_atomic.is_some()
                || !decoded.kinds.as_ref().is_some_and(|kinds| {
                    kinds.contains_key(grok)
                        && kinds
                            .iter()
                            .all(|(key, read)| key == grok || read.meta["state"] == "pending")
                })
                || decoded
                    .rows
                    .iter()
                    .chain(&decoded.srows)
                    .any(|row| &*row.kind != grok)
                || decoded.messages.iter().any(|msg| &*msg.kind != grok)
            {
                return Err(bad_batch());
            }
            Ok(decoded)
        });
        *strings = held;
        let mut answer = answer?;
        answer.row_kinds = answer
            .rows
            .iter()
            .chain(&answer.srows)
            .map(|row| row.kind.to_string())
            .collect();
        Ok(answer)
    }

    /// An answer given as a value.
    #[cfg(test)]
    pub fn from_value(value: &Value) -> Answer {
        let bytes = serde_json::to_vec(value).unwrap_or_default();
        Answer::parse(&bytes, &mut Interner::default()).unwrap_or_default()
    }

    /// The tool's read fields (`answer["kinds"][kind]` without its prints and replaced files).
    pub fn read(&self, kind: &str) -> &Value {
        self.kinds
            .as_ref()
            .and_then(|kinds| kinds.get(kind))
            .map_or(&NULL, |read| &read.meta)
    }

    /// Whether the answer as read held rows of `kind`.
    pub fn had_rows(&self, kind: &str) -> bool {
        self.row_kinds.contains(kind)
    }

    pub fn grok_fits_projection(&self) -> bool {
        let grok = aac_usage::read::grok::KIND;
        let mut labels = HashSet::new();
        let mut hourly = HashSet::new();
        for row in self.rows.iter().filter(|row| &*row.kind == grok) {
            let model = (&*row.model, row.provider.as_deref());
            labels.insert(model);
            hourly.insert((row.hour.as_deref(), model));
            if labels.len() > MAX_GROK_MODELS || hourly.len() > MAX_GROK_HOURLY_MODELS {
                return false;
            }
        }
        for model in self
            .srows
            .iter()
            .filter(|row| &*row.kind == grok)
            .map(|row| (&*row.model, row.provider.as_deref()))
            .chain(
                self.messages
                    .iter()
                    .filter(|message| &*message.kind == grok)
                    .map(|message| (&*message.model, message.provider.as_deref())),
            )
        {
            labels.insert(model);
            if labels.len() > MAX_GROK_MODELS {
                return false;
            }
        }
        true
    }

    /// Move out the rows and session rows of `kind` whose file `keep` accepts.
    pub fn take_rows(
        &mut self,
        kind: &str,
        keep: impl Fn(&str) -> bool,
    ) -> (Vec<ScanRow>, Vec<ScanRow>) {
        let split = |rows: &mut Vec<ScanRow>| {
            let pick = |row: &ScanRow| &*row.kind == kind && keep(&row.file);
            if rows.iter().all(pick) {
                return std::mem::take(rows);
            }
            let (taken, kept) = std::mem::take(rows).into_iter().partition(pick);
            *rows = kept;
            taken
        };
        (split(&mut self.rows), split(&mut self.srows))
    }

    /// Move out the per-message records of `kind`.
    pub fn take_messages(&mut self, kind: &str) -> Vec<ScanMessage> {
        if self.messages.iter().all(|msg| &*msg.kind == kind) {
            return std::mem::take(&mut self.messages);
        }
        let (taken, kept) = std::mem::take(&mut self.messages)
            .into_iter()
            .partition(|msg| &*msg.kind == kind);
        self.messages = kept;
        taken
    }
}

impl<'de> Deserialize<'de> for Answer {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Answer;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a scanner answer object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Answer, A::Error> {
                let mut answer = Answer::default();
                while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                    match &*key {
                        "version" => answer.version = map.next_value()?,
                        "reader" => answer.reader = map.next_value()?,
                        "truncated" => answer.truncated = map.next_value()?,
                        "discovery" => answer.discovery = map.next_value()?,
                        "grokAtomic" => answer.grok_atomic = map.next_value()?,
                        "kinds" => answer.kinds = map.next_value::<Kinds>()?.0,
                        "rows" => answer.rows = map.next_value::<Rows>()?.0,
                        "srows" => answer.srows = map.next_value::<Rows>()?.0,
                        "messages" => answer.messages = map.next_value::<Msgs>()?.0,
                        "messagesCut" => {
                            answer.messages_cut =
                                matches!(map.next_value::<Value>()?, Value::Bool(true))
                        }
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(answer)
            }
        }
        deserializer.deserialize_map(V)
    }
}

struct Kinds(Option<IndexMap<String, KindRead>>);

impl<'de> Deserialize<'de> for Kinds {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Kinds;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("the scanner's tools")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Kinds, A::Error> {
                let mut kinds = IndexMap::new();
                while let Some(kind) = map.next_key::<String>()? {
                    let read: KindRead = map.next_value()?;
                    kinds.insert(kind, read);
                }
                Ok(Kinds(Some(kinds)))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Kinds, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Kinds(None))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Kinds, E> {
                Ok(Kinds(None))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Kinds, E> {
                Ok(Kinds(None))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Kinds, E> {
                Ok(Kinds(None))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Kinds, E> {
                Ok(Kinds(None))
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Kinds, E> {
                Ok(Kinds(None))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Kinds, E> {
                Ok(Kinds(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

impl<'de> Deserialize<'de> for KindRead {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        fn other(meta: Value) -> KindRead {
            KindRead {
                meta,
                ..KindRead::default()
            }
        }
        impl<'de> Visitor<'de> for V {
            type Value = KindRead;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("one tool's read")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<KindRead, A::Error> {
                let mut read = KindRead::default();
                let mut meta = Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "fingerprints" => read.fingerprints = map.next_value::<OptPrints>()?.0,
                        "replacedFiles" => read.replaced = map.next_value::<Strings>()?.0,
                        _ => {
                            let value: Value = map.next_value()?;
                            meta.insert(key, value);
                        }
                    }
                }
                read.meta = Value::Object(meta);
                Ok(read)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<KindRead, A::Error> {
                let mut items = Vec::new();
                while let Some(item) = seq.next_element::<Value>()? {
                    items.push(item);
                }
                Ok(other(Value::Array(items)))
            }
            fn visit_bool<E: de::Error>(self, value: bool) -> Result<KindRead, E> {
                Ok(other(Value::Bool(value)))
            }
            fn visit_i64<E: de::Error>(self, value: i64) -> Result<KindRead, E> {
                Ok(other(Value::from(value)))
            }
            fn visit_u64<E: de::Error>(self, value: u64) -> Result<KindRead, E> {
                Ok(other(Value::from(value)))
            }
            fn visit_f64<E: de::Error>(self, value: f64) -> Result<KindRead, E> {
                Ok(other(Value::from(value)))
            }
            fn visit_str<E: de::Error>(self, value: &str) -> Result<KindRead, E> {
                Ok(other(Value::from(value)))
            }
            fn visit_unit<E: de::Error>(self) -> Result<KindRead, E> {
                Ok(other(Value::Null))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct OptPrints(Option<Prints>);

impl<'de> Deserialize<'de> for OptPrints {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(PrintsVisitor).map(OptPrints)
    }
}

struct Strings(Vec<String>);

impl<'de> Deserialize<'de> for Strings {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Strings(match Value::deserialize(deserializer)? {
            Value::Array(items) => items
                .into_iter()
                .filter_map(|item| match item {
                    Value::String(text) => Some(text),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }))
    }
}

struct Rows(Vec<ScanRow>);

impl<'de> Deserialize<'de> for Rows {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Rows;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("scanner rows")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Rows, A::Error> {
                let mut rows = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(1 << 16));
                while let Some(row) = seq.next_element::<ScanRow>()? {
                    rows.push(row);
                }
                Ok(Rows(rows))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Rows, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Rows(Vec::new()))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Rows, E> {
                Ok(Rows(Vec::new()))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Rows, E> {
                Ok(Rows(Vec::new()))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Rows, E> {
                Ok(Rows(Vec::new()))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Rows, E> {
                Ok(Rows(Vec::new()))
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Rows, E> {
                Ok(Rows(Vec::new()))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Rows, E> {
                Ok(Rows(Vec::new()))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct Msgs(Vec<ScanMessage>);

impl<'de> Deserialize<'de> for Msgs {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Msgs;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("scanner messages")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Msgs, A::Error> {
                let mut msgs = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(1 << 16));
                while let Some(msg) = seq.next_element::<ScanMessage>()? {
                    msgs.push(msg);
                }
                Ok(Msgs(msgs))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Msgs, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Msgs(Vec::new()))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Msgs, E> {
                Ok(Msgs(Vec::new()))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Msgs, E> {
                Ok(Msgs(Vec::new()))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Msgs, E> {
                Ok(Msgs(Vec::new()))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Msgs, E> {
                Ok(Msgs(Vec::new()))
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Msgs, E> {
                Ok(Msgs(Vec::new()))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Msgs, E> {
                Ok(Msgs(Vec::new()))
            }
        }
        deserializer.deserialize_any(V)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn messages_are_read_typed_and_taken_by_kind() {
        let value = json!({
            "version":2,
            "kinds":{"codex":{"state":"ok","fingerprints":{}}},
            "messages":[
                {"k":"codex","f":"f","key":"0123456789abcdef","at":1794578400500i64,
                 "s":"fedcba9876543210","m":"gpt-6","p":null,"i":10,"o":5,"cr":3,"cw":0,"c":0.0},
                {"k":"claude","f":"g","key":"aaaaaaaaaaaaaaaa","at":1794578400600i64,
                 "s":null,"m":"opus","p":null,"i":1,"o":1,"cr":0,"cw":0,"c":0.0},
                [1]
            ],
            "messagesCut":true,
        });
        let mut answer = Answer::from_value(&value);
        assert!(answer.messages_cut);
        let taken = answer.take_messages("codex");
        assert_eq!(taken.len(), 1);
        assert_eq!(&*taken[0].key, "0123456789abcdef");
        assert_eq!(taken[0].at, Some(1_794_578_400_500));
        assert_eq!(
            answer.messages.len(),
            2,
            "the other kind and the damaged entry stay"
        );
    }

    #[test]
    fn one_bad_part_never_drops_the_whole_answer() {
        let value = json!({
            "version":2,
            "kinds":{
                "codex":{"state":"ok","fingerprints":{
                    "good":{"size":1,"readFrom":0},
                    "odd":{"size":"1","model":7,"readFrom":[0]}}},
                "claude":{"state":"ok","fingerprints":{"f":{"size":2,"readFrom":0}}},
                "muse":7
            },
            "rows":[
                {"k":"codex","f":"f","m":"m","h":"2026-11-03 03","i":5,"n":1,"c":0},
                [1],
                {"k":"claude","f":"g","m":"m","h":"2026-11-03 03","i":7,"n":1,"c":0}
            ],
        });
        let answer = Answer::from_value(&value);
        let kinds = answer.kinds.as_ref().expect("kinds");
        assert_eq!(kinds.len(), 3);
        let codex = &kinds["codex"];
        assert_eq!(codex.meta, json!({"state":"ok"}));
        let prints = codex.fingerprints.as_ref().expect("prints");
        assert_eq!(prints.len(), 2, "both prints are kept");
        let odd = prints["odd"].fields();
        assert_eq!(odd.size.map(|f| f.get()), Some("\"1\""));
        assert_eq!(
            prints["good"]
                .fields()
                .size
                .and_then(|f| f.get().parse::<u64>().ok()),
            Some(1)
        );
        assert_eq!(
            kinds["claude"].fingerprints.as_ref().expect("prints").len(),
            1
        );
        assert_eq!(answer.read("muse"), &json!(7));
        let cost: u64 = answer.rows.iter().map(|r| r.tokens[0]).sum();
        assert_eq!(cost, 12, "the good rows of both tools stay");
        assert!(answer.had_rows("codex") && answer.had_rows("claude"));
    }

    #[test]
    fn the_typed_answer_reads_what_the_value_answer_read() {
        let value = json!({
            "version":2,"truncated":false,"reader":{"name":"aac-usage-scan"},
            "kinds":{
                "codex":{"state":"ok","fingerprints":{"f":{"size":1,"readFrom":0}},
                    "replacedFiles":["f",3],"partial":true,"unreadableRecords":2},
                "cursor":{"state":"pending","fingerprints":[1]},
                "devin":7
            },
            "rows":[{"k":"codex","f":"f","m":"m","h":"2026-11-03 03","i":5,"n":1,"c":0},[1],
                {"k":"omp","f":"g","m":"m","h":"2026-11-03 03"}],
            "srows":{"not":"rows"},
            "discovery":{"kinds":{"codex":{"freshness":{"state":"current"}}}},
            "sessions":{"big":{"cwd":"/private"}},
            "messages":[1,2,3],
        });
        let answer = Answer::from_value(&value);
        assert_eq!(answer.version, 2);
        assert_eq!(answer.reader["name"], "aac-usage-scan");
        assert_eq!(answer.truncated, false);
        let kinds = answer.kinds.as_ref().expect("kinds");
        assert_eq!(
            kinds.keys().collect::<Vec<_>>(),
            ["codex", "cursor", "devin"]
        );
        let codex = &kinds["codex"];
        assert_eq!(codex.replaced, ["f"]);
        assert_eq!(
            codex.meta,
            json!({"state":"ok","partial":true,"unreadableRecords":2})
        );
        assert_eq!(
            codex.fingerprints.as_ref().expect("prints")["f"].text(),
            r#"{"size":1,"readFrom":0}"#
        );
        assert!(kinds["cursor"].fingerprints.is_none());
        assert_eq!(answer.read("cursor")["state"], "pending");
        assert_eq!(answer.read("devin"), &json!(7));
        assert_eq!(answer.read("absent"), &Value::Null);
        assert_eq!(answer.rows.len(), 3);
        assert_eq!(&*answer.rows[1].kind, "");
        assert!(answer.srows.is_empty());
        assert!(answer.had_rows("codex") && answer.had_rows("omp") && !answer.had_rows("devin"));
        assert_eq!(
            answer.discovery["kinds"]["codex"]["freshness"]["state"],
            "current"
        );
        assert!(Answer::parse(b"[1]", &mut Interner::default()).is_err());
        let bare = Answer::from_value(&json!({"kinds":5}));
        assert!(bare.kinds.is_none());
    }
}
