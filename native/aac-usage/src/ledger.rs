use crate::prior::{CompactHash, PriorKindMap, PriorPrint, PriorState};
use base64::{Engine as _, engine::general_purpose::STANDARD_NO_PAD};
use serde::Deserialize;
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const BUCKETS: usize = 256;
pub const SENT_BUDGET_BYTES: usize = 4 * 1024 * 1024;
const DIR_NAME: &str = "analytics-settled-ledger-v1";
const MAGIC: &[u8; 8] = b"AACLDG1\n";
const CHECKED_MAGIC: &[u8; 8] = b"AACLCK1\n";
const MAX_BUCKET_BYTES: u64 = crate::prior::MAX_SETTLED_BYTES as u64;
const KEPT_LEDGERS: usize = 4;
const USED_FILE: &str = "used";

fn fnv_bucket(text: &str) -> usize {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in text.bytes() {
        hash = (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
    }
    (hash % BUCKETS as u32) as usize
}

pub fn hash_bucket(hash: &CompactHash) -> usize {
    match hash {
        CompactHash::Sha256(bytes) => usize::from(bytes[0]),
        CompactHash::Other(text) => fnv_bucket(text),
    }
}

pub fn entry_bucket(key: &str, path_key: Option<&str>) -> usize {
    hash_bucket(&CompactHash::from_text(path_key.unwrap_or(key)))
}

pub fn print_bucket(key: &CompactHash, print: &PriorPrint) -> usize {
    match print.path_key_hash() {
        Some(path_key) => hash_bucket(&path_key),
        None => hash_bucket(key),
    }
}

pub fn print_hash(key: &str, text: &str, slot: Option<&str>) -> u64 {
    let mut hash = Sha256::new();
    hash.update(key.as_bytes());
    hash.update([0]);
    let start = text.as_ptr() as usize;
    let span = slot.and_then(|slot| {
        let from = (slot.as_ptr() as usize).checked_sub(start)?;
        let to = from.checked_add(slot.len())?;
        (to <= text.len() && text.is_char_boundary(from) && text.is_char_boundary(to)).then_some((from, to))
    });
    match span {
        Some((from, to)) => {
            hash.update(&text.as_bytes()[..from]);
            hash.update(&text.as_bytes()[to..]);
        }
        None => hash.update(text.as_bytes()),
    }
    let digest = hash.finalize();
    u64::from_le_bytes(digest[..8].try_into().unwrap_or([0; 8]))
}

pub fn ledger_id(instance: &str) -> String {
    crate::util::sha256_hex(format!("aac-settled-ledger-v1:{instance}").as_bytes())[..32].to_owned()
}

pub fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Digests(Box<[u64; BUCKETS]>);

impl Default for Digests {
    fn default() -> Self {
        Digests(Box::new([0; BUCKETS]))
    }
}

impl Digests {
    pub fn add(&mut self, bucket: usize, hash: u64) {
        self.0[bucket] = self.0[bucket].wrapping_add(hash);
    }

    pub fn get(&self, bucket: usize) -> u64 {
        self.0[bucket]
    }

    pub fn set(&mut self, bucket: usize, digest: u64) {
        self.0[bucket] = digest;
    }

    pub fn to_wire(&self) -> String {
        let bytes: Vec<u8> = self.0.iter().flat_map(|digest| digest.to_le_bytes()).collect();
        STANDARD_NO_PAD.encode(bytes)
    }

    pub fn from_wire(text: &str) -> Option<Self> {
        let bytes = STANDARD_NO_PAD.decode(text).ok()?;
        if bytes.len() != BUCKETS * 8 {
            return None;
        }
        let mut out = Digests::default();
        for (bucket, chunk) in bytes.as_chunks::<8>().0.iter().enumerate() {
            out.0[bucket] = u64::from_le_bytes(*chunk);
        }
        Some(out)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Buckets([u64; BUCKETS / 64]);

impl Buckets {
    pub fn all() -> Self {
        Buckets([u64::MAX; BUCKETS / 64])
    }

    pub fn insert(&mut self, bucket: usize) {
        self.0[bucket / 64] |= 1 << (bucket % 64);
    }

    pub fn contains(&self, bucket: usize) -> bool {
        self.0[bucket / 64] & (1 << (bucket % 64)) != 0
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|word| *word == 0)
    }

    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        (0..BUCKETS).filter(|bucket| self.contains(*bucket))
    }

    pub fn to_wire(&self) -> String {
        let bytes: Vec<u8> = self.0.iter().flat_map(|word| word.to_le_bytes()).collect();
        STANDARD_NO_PAD.encode(bytes)
    }

    pub fn from_wire(text: &str) -> Option<Self> {
        let bytes = STANDARD_NO_PAD.decode(text).ok()?;
        if bytes.len() != BUCKETS / 8 {
            return None;
        }
        let mut out = Buckets::default();
        for (word, chunk) in bytes.as_chunks::<8>().0.iter().enumerate() {
            out.0[word] = u64::from_le_bytes(*chunk);
        }
        Some(out)
    }
}

#[derive(Clone, Debug)]
pub struct LedgerAsk {
    pub id: String,
    pub digests: Digests,
    pub sent: Option<Buckets>,
    pub packed: Option<String>,
}

impl LedgerAsk {
    pub fn from_value(value: &serde_json::Value) -> Option<Self> {
        let id = value.get("id")?.as_str().filter(|id| valid_id(id))?.to_owned();
        let digests = Digests::from_wire(value.get("digests")?.as_str()?)?;
        let sent = match value.get("sent") {
            None => None,
            Some(sent) => Some(Buckets::from_wire(sent.as_str()?)?),
        };
        let packed = match value.get("packed") {
            None => None,
            Some(packed) => Some(packed.as_str()?.to_owned()),
        };
        Some(LedgerAsk {
            id,
            digests,
            sent,
            packed,
        })
    }

    pub fn from_map(map: &serde_json::Map<String, serde_json::Value>) -> HashMap<String, Self> {
        map.iter()
            .filter_map(|(kind, value)| Some((kind.clone(), Self::from_value(value)?)))
            .collect()
    }
}

#[derive(Deserialize)]
struct PathKeyField<'a> {
    #[serde(rename = "pathKey", borrow, default)]
    path_key: Option<Cow<'a, str>>,
}

fn split_by_bucket(json: &[u8]) -> Option<Vec<Vec<u8>>> {
    let entries: HashMap<Cow<'_, str>, &RawValue> = serde_json::from_slice(json).ok()?;
    let mut buckets: Vec<Vec<u8>> = vec![Vec::new(); BUCKETS];
    for (key, raw) in &entries {
        let field: PathKeyField<'_> = serde_json::from_str(raw.get()).ok()?;
        let bucket = &mut buckets[entry_bucket(key, field.path_key.as_deref())];
        bucket.push(if bucket.is_empty() { b'{' } else { b',' });
        serde_json::to_writer(&mut *bucket, key).ok()?;
        bucket.push(b':');
        bucket.extend_from_slice(raw.get().as_bytes());
    }
    for bucket in &mut buckets {
        if !bucket.is_empty() {
            bucket.push(b'}');
        }
    }
    Some(buckets)
}

pub struct KindLedger {
    pub id: String,
    pub digests: Digests,
    pub held: Buckets,
    pub missing: Buckets,
    pub sent: Option<Buckets>,
    pub checked: Box<[u64; BUCKETS]>,
    store: Option<Store>,
}

impl KindLedger {
    pub fn by_exception(&self) -> bool {
        self.sent.is_some()
    }

    pub fn record_checked(&mut self, slot: u64, complete: bool) {
        let Some(store) = &self.store else {
            return;
        };
        let mut checked = self.checked.clone();
        for (bucket, value) in checked.iter_mut().enumerate() {
            if complete && self.held.contains(bucket) {
                *value = slot;
            } else if !self.held.contains(bucket) || self.sent.is_some_and(|sent| sent.contains(bucket)) {
                *value = 0;
            }
        }
        if checked != self.checked && store.save_checked(&checked) {
            self.checked = checked;
        }
    }
}

pub fn prepare(index: Option<&Path>, prior: &mut PriorState, kinds: &[String]) -> HashMap<String, KindLedger> {
    let asks = std::mem::take(&mut prior.ledger);
    let mut out = HashMap::new();
    for (kind, ask) in asks {
        if !kinds.contains(&kind) {
            continue;
        }
        let store = index.and_then(|index| Store::open(index, &ask.id, &kind));
        let checked = store.as_ref().map_or_else(|| Box::new([0; BUCKETS]), Store::checked);
        let mut held = Buckets::default();
        let mut missing = Buckets::default();
        let target = prior.kinds.entry(kind.clone()).or_default();
        let digest = |bucket: usize| ask.digests.get(bucket);
        match ask.sent {
            Some(sent) => {
                prior.settled_packed_kinds.insert(kind.clone());
                let json = match &ask.packed {
                    Some(packed) => crate::prior::decode_settled(packed),
                    None => Some(b"{}".to_vec()),
                };
                let split = json.as_deref().and_then(split_by_bucket);
                let unpacked = match (&json, &split) {
                    (Some(json), Some(_)) => crate::prior::unpack_settled_json_into(json, target).is_some(),
                    _ => false,
                };
                for bucket in sent.iter() {
                    let entries = split.as_ref().map(|split| split[bucket].as_slice());
                    let consistent = entries.is_some_and(|entries| !entries.is_empty() || digest(bucket) == 0);
                    if !unpacked || !consistent {
                        missing.insert(bucket);
                        continue;
                    }
                    let saved = match (&store, entries) {
                        (Some(store), Some([])) => store.remove(bucket),
                        (Some(store), Some(entries)) => store.save(bucket, digest(bucket), entries),
                        _ => false,
                    };
                    if saved {
                        held.insert(bucket);
                    }
                }
                for bucket in (0..BUCKETS).filter(|bucket| !sent.contains(*bucket)) {
                    if digest(bucket) == 0 {
                        if let Some(store) = &store {
                            store.remove(bucket);
                        }
                        held.insert(bucket);
                    } else if store
                        .as_ref()
                        .is_some_and(|store| store.load_into(bucket, digest(bucket), target))
                    {
                        held.insert(bucket);
                    } else {
                        missing.insert(bucket);
                    }
                }
            }
            None => {
                for bucket in 0..BUCKETS {
                    let holds = match &store {
                        Some(store) if digest(bucket) == 0 => store.remove(bucket),
                        Some(store) => store.matches(bucket, digest(bucket)),
                        None => digest(bucket) == 0,
                    };
                    if holds {
                        held.insert(bucket);
                    }
                }
            }
        }
        out.insert(
            kind,
            KindLedger {
                id: ask.id,
                digests: ask.digests,
                held,
                missing,
                sent: ask.sent,
                checked,
                store,
            },
        );
    }
    out
}

pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn root(index: &Path) -> PathBuf {
        index.with_file_name(DIR_NAME)
    }

    pub fn open(index: &Path, id: &str, kind: &str) -> Option<Self> {
        if !valid_id(id) || !crate::protocol::KINDS.contains(&kind) {
            return None;
        }
        let root = Self::root(index);
        let owner = root.join(id);
        let dir = owner.join(kind);
        private_dirs(&dir).ok()?;
        if fs::symlink_metadata(&dir).ok()?.file_type().is_symlink() {
            return None;
        }
        let _ = private_write(&owner.join(USED_FILE), &now_ms().to_le_bytes());
        prune(&root, id);
        Some(Store { dir })
    }

    fn bucket_path(&self, bucket: usize) -> PathBuf {
        self.dir.join(format!("{bucket:02x}"))
    }

    pub fn matches(&self, bucket: usize, digest: u64) -> bool {
        let mut head = [0u8; MAGIC.len() + 8];
        let Ok(meta) = fs::symlink_metadata(self.bucket_path(bucket)) else {
            return false;
        };
        meta.is_file()
            && fs::File::open(self.bucket_path(bucket))
                .and_then(|mut file| file.read_exact(&mut head))
                .is_ok()
            && head.starts_with(MAGIC)
            && head[MAGIC.len()..] == digest.to_le_bytes()
    }

    fn read_bucket(&self, bucket: usize, digest: u64) -> Option<Vec<u8>> {
        let path = self.bucket_path(bucket);
        let meta = fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > MAX_BUCKET_BYTES {
            return None;
        }
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        fs::File::open(&path)
            .ok()?
            .take(MAX_BUCKET_BYTES)
            .read_to_end(&mut bytes)
            .ok()?;
        let body = bytes.strip_prefix(MAGIC.as_slice())?;
        let (stored, frame) = body.split_first_chunk::<8>()?;
        if u64::from_le_bytes(*stored) != digest {
            return None;
        }
        let mut json = Vec::new();
        let decoder = zstd::stream::read::Decoder::new(frame).ok()?;
        decoder.take(MAX_BUCKET_BYTES + 1).read_to_end(&mut json).ok()?;
        if json.len() as u64 > MAX_BUCKET_BYTES {
            return None;
        }
        serde_json::from_slice::<serde::de::IgnoredAny>(&json).ok()?;
        Some(json)
    }

    pub fn load_into(&self, bucket: usize, digest: u64, target: &mut PriorKindMap) -> bool {
        let Some(json) = self.read_bucket(bucket, digest) else {
            return false;
        };
        crate::prior::unpack_settled_json_into(&json, target).is_some()
    }

    pub fn save(&self, bucket: usize, digest: u64, json: &[u8]) -> bool {
        let Ok(mut encoder) = zstd::stream::write::Encoder::new(Vec::new(), 3) else {
            return false;
        };
        if encoder.include_checksum(true).is_err() || encoder.write_all(json).is_err() {
            return false;
        }
        let Ok(frame) = encoder.finish() else {
            return false;
        };
        let mut bytes = Vec::with_capacity(MAGIC.len() + 8 + frame.len());
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&digest.to_le_bytes());
        bytes.extend_from_slice(&frame);
        replace_file(&self.bucket_path(bucket), &bytes)
    }

    pub fn remove(&self, bucket: usize) -> bool {
        match fs::remove_file(self.bucket_path(bucket)) {
            Ok(()) => true,
            Err(error) => error.kind() == std::io::ErrorKind::NotFound,
        }
    }

    pub fn checked(&self) -> Box<[u64; BUCKETS]> {
        let mut out = Box::new([0u64; BUCKETS]);
        let Ok(bytes) = fs::read(self.dir.join("checked")) else {
            return out;
        };
        let Some(body) = bytes.strip_prefix(CHECKED_MAGIC.as_slice()) else {
            return out;
        };
        if body.len() != BUCKETS * 8 {
            return out;
        }
        for (bucket, chunk) in body.as_chunks::<8>().0.iter().enumerate() {
            out[bucket] = u64::from_le_bytes(*chunk);
        }
        out
    }

    pub fn save_checked(&self, checked: &[u64; BUCKETS]) -> bool {
        let mut bytes = Vec::with_capacity(CHECKED_MAGIC.len() + BUCKETS * 8);
        bytes.extend_from_slice(CHECKED_MAGIC);
        for slot in checked {
            bytes.extend_from_slice(&slot.to_le_bytes());
        }
        replace_file(&self.dir.join("checked"), &bytes)
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

fn prune(root: &Path, keep: &str) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut owners: Vec<(u64, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| valid_id(name) && name != keep)
        })
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| {
            let used = fs::read(entry.path().join(USED_FILE))
                .ok()
                .and_then(|bytes| bytes.get(..8).and_then(|b| b.try_into().ok()).map(u64::from_le_bytes))
                .unwrap_or(0);
            (used, entry.path())
        })
        .collect();
    if owners.len() < KEPT_LEDGERS {
        return;
    }
    owners.sort_by_key(|owner| std::cmp::Reverse(owner.0));
    for (_, path) in owners.into_iter().skip(KEPT_LEDGERS - 1) {
        let _ = fs::remove_dir_all(path);
    }
}

fn private_dirs(dir: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

fn private_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_data()
}

fn replace_file(path: &Path, bytes: &[u8]) -> bool {
    let temp = path.with_extension(format!("new-{}", std::process::id()));
    if private_write(&temp, bytes).is_err() || fs::rename(&temp, path).is_err() {
        let _ = fs::remove_file(&temp);
        return false;
    }
    true
}
