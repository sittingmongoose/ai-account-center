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
const MAGIC: &[u8; 8] = b"AACLDG2\n";
const SEAL_BYTES: usize = 32;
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
    pub next: Option<usize>,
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
        let next = value
            .get("next")
            .and_then(serde_json::Value::as_u64)
            .and_then(|next| usize::try_from(next).ok())
            .filter(|next| *next < BUCKETS);
        Some(LedgerAsk {
            id,
            digests,
            sent,
            next,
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
struct EntryFields<'a> {
    #[serde(rename = "pathKey", borrow, default)]
    path_key: Option<Cow<'a, str>>,
    #[serde(rename = "settledCheckedSlot", borrow, default, deserialize_with = "present")]
    settled_checked_slot: Option<&'a RawValue>,
}

fn present<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<&'de RawValue>, D::Error> {
    <&RawValue>::deserialize(deserializer).map(Some)
}

fn entry_hash(key: &str, raw: &str) -> Option<(usize, u64)> {
    let fields: EntryFields<'_> = serde_json::from_str(raw).ok()?;
    let bucket = entry_bucket(key, fields.path_key.as_deref());
    Some((
        bucket,
        print_hash(key, raw, fields.settled_checked_slot.map(RawValue::get)),
    ))
}

pub struct Verified<'j> {
    bucket: usize,
    digest: u64,
    json: &'j [u8],
}

pub fn verify(bucket: usize, digest: u64, json: &[u8]) -> Option<Verified<'_>> {
    let entries: HashMap<Cow<'_, str>, &RawValue> = serde_json::from_slice(json).ok()?;
    let mut sum = 0u64;
    for (key, raw) in &entries {
        let (home, hash) = entry_hash(key, raw.get())?;
        if home != bucket {
            return None;
        }
        sum = sum.wrapping_add(hash);
    }
    (!entries.is_empty() && sum == digest).then_some(Verified { bucket, digest, json })
}

type BucketEntries<'a> = Vec<Vec<(Cow<'a, str>, &'a RawValue)>>;

fn split_by_bucket(json: &[u8]) -> Option<BucketEntries<'_>> {
    let entries: HashMap<Cow<'_, str>, &RawValue> = serde_json::from_slice(json).ok()?;
    let mut buckets: BucketEntries<'_> = vec![Vec::new(); BUCKETS];
    for (key, raw) in entries {
        let field: EntryFields<'_> = serde_json::from_str(raw.get()).ok()?;
        let bucket = entry_bucket(&key, field.path_key.as_deref());
        buckets[bucket].push((key, raw));
    }
    Some(buckets)
}

fn bucket_json(entries: &[(Cow<'_, str>, &RawValue)], out: &mut Vec<u8>) -> Option<()> {
    out.clear();
    for (key, raw) in entries {
        out.push(if out.is_empty() { b'{' } else { b',' });
        serde_json::to_writer(&mut *out, key).ok()?;
        out.push(b':');
        out.extend_from_slice(raw.get().as_bytes());
    }
    out.push(b'}');
    Some(())
}

pub struct KindLedger {
    pub id: String,
    pub digests: Digests,
    pub held: Buckets,
    pub missing: Buckets,
    pub sent: Option<Buckets>,
    pub next: Option<usize>,
    pub checked: Box<[u64; BUCKETS]>,
    store: Option<Store>,
}

impl KindLedger {
    pub fn by_exception(&self) -> bool {
        self.sent.is_some()
    }

    fn record_checked(&mut self, slot: u64, complete: bool, withheld: &Buckets) {
        let Some(store) = &self.store else {
            return;
        };
        let mut checked = self.checked.clone();
        for (bucket, value) in checked.iter_mut().enumerate() {
            let held = self.held.contains(bucket);
            if complete && held && !withheld.contains(bucket) {
                *value = slot;
            } else if !held || withheld.contains(bucket) || self.sent.is_some_and(|sent| sent.contains(bucket)) {
                *value = 0;
            }
        }
        if checked != self.checked && store.save_checked(&checked) {
            self.checked = checked;
        }
    }
}

pub struct CheckedCommit {
    kind: String,
    ledger: KindLedger,
    slot: u64,
    complete: bool,
    changed: Vec<(String, usize)>,
}

impl CheckedCommit {
    pub fn new(kind: &str, ledger: KindLedger, slot: u64, complete: bool, changed: Vec<(String, usize)>) -> Self {
        CheckedCommit {
            kind: kind.to_owned(),
            ledger,
            slot,
            complete,
            changed,
        }
    }

    pub fn commit(mut self, delivered: impl Fn(&str, &str) -> bool) {
        let mut withheld = Buckets::default();
        for (key, bucket) in &self.changed {
            if !delivered(&self.kind, key) {
                withheld.insert(*bucket);
            }
        }
        self.ledger.record_checked(self.slot, self.complete, &withheld);
    }
}

pub fn prepare(index: Option<&Path>, prior: &mut PriorState, kinds: &[String]) -> HashMap<String, KindLedger> {
    let asks = std::mem::take(&mut prior.ledger);
    let mut out = HashMap::new();
    for (kind, mut ask) in asks {
        if !kinds.contains(&kind) {
            continue;
        }
        let mut store = index.and_then(|index| Store::open(index, &ask.id, &kind));
        let checked = store.as_ref().map_or_else(|| Box::new([0; BUCKETS]), Store::checked);
        let mut held = Buckets::default();
        let mut missing = Buckets::default();
        let target = prior.kinds.entry(kind.clone()).or_default();
        let digest = |bucket: usize| ask.digests.get(bucket);
        match ask.sent {
            Some(sent) => {
                prior.settled_packed_kinds.insert(kind.clone());
                let json = match ask.packed.take() {
                    Some(packed) => crate::prior::decode_settled(&packed),
                    None => Some(b"{}".to_vec()),
                };
                let split = json.as_deref().and_then(split_by_bucket);
                let mut text = Vec::new();
                for bucket in sent.iter() {
                    let saved = match split.as_ref().map(|split| split[bucket].as_slice()) {
                        Some([]) if digest(bucket) == 0 => store.as_ref().is_some_and(|store| store.remove(bucket)),
                        Some(entries) if !entries.is_empty() && bucket_json(entries, &mut text).is_some() => {
                            let Some(content) = verify(bucket, digest(bucket), &text)
                                .filter(|_| crate::prior::unpack_settled_json_into(&text, target).is_some())
                            else {
                                missing.insert(bucket);
                                continue;
                            };
                            store.as_mut().is_some_and(|store| store.save(&content))
                        }
                        _ => {
                            missing.insert(bucket);
                            continue;
                        }
                    };
                    if saved {
                        held.insert(bucket);
                    }
                }
                drop(split);
                drop(json);
                drop(text);
                for bucket in (0..BUCKETS).filter(|bucket| !sent.contains(*bucket)) {
                    if digest(bucket) == 0 {
                        if let Some(store) = &store {
                            store.remove(bucket);
                        }
                        held.insert(bucket);
                    } else if store
                        .as_mut()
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
                    let holds = match &mut store {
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
        if let Some(store) = &mut store {
            store.codec = Codec::default();
        }
        out.insert(
            kind,
            KindLedger {
                id: ask.id,
                digests: ask.digests,
                held,
                missing,
                sent: ask.sent,
                next: ask.next,
                checked,
                store,
            },
        );
    }
    out
}

#[derive(Default)]
struct Codec {
    file: Vec<u8>,
    json: Vec<u8>,
    frame: Vec<u8>,
    decompressor: Option<zstd::bulk::Decompressor<'static>>,
    compressor: Option<zstd::bulk::Compressor<'static>>,
}

impl Codec {
    fn decompress(&mut self, frame: &[u8]) -> Option<()> {
        let size = zstd::zstd_safe::get_frame_content_size(frame).ok().flatten()?;
        if size > MAX_BUCKET_BYTES {
            return None;
        }
        self.json.clear();
        self.json.reserve(size as usize);
        let decompressor = match &mut self.decompressor {
            Some(decompressor) => decompressor,
            slot => slot.insert(zstd::bulk::Decompressor::new().ok()?),
        };
        let written = decompressor.decompress_to_buffer(frame, &mut self.json).ok()?;
        (written as u64 == size).then_some(())
    }

    fn compress(&mut self, json: &[u8]) -> Option<()> {
        let compressor = match &mut self.compressor {
            Some(compressor) => compressor,
            slot => {
                let mut compressor = zstd::bulk::Compressor::new(3).ok()?;
                compressor
                    .set_parameter(zstd::zstd_safe::CParameter::ChecksumFlag(true))
                    .ok()?;
                slot.insert(compressor)
            }
        };
        self.frame.clear();
        self.frame.reserve(zstd::zstd_safe::compress_bound(json.len()));
        compressor.compress_to_buffer(json, &mut self.frame).ok()?;
        Some(())
    }
}

pub struct Store {
    dir: PathBuf,
    id: String,
    kind: String,
    codec: Codec,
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
        Some(Store {
            dir,
            id: id.to_owned(),
            kind: kind.to_owned(),
            codec: Codec::default(),
        })
    }

    fn bucket_path(&self, bucket: usize) -> PathBuf {
        self.dir.join(format!("{bucket:02x}"))
    }

    fn seal(id: &str, kind: &str, bucket: usize, digest: u64, json: &[u8]) -> [u8; SEAL_BYTES] {
        let mut hash = Sha256::new();
        hash.update(MAGIC);
        hash.update(id.as_bytes());
        hash.update([0]);
        hash.update(kind.as_bytes());
        hash.update([0]);
        hash.update((bucket as u64).to_le_bytes());
        hash.update(digest.to_le_bytes());
        hash.update(json);
        hash.finalize().into()
    }

    fn read_bucket(&mut self, bucket: usize, digest: u64) -> Option<&[u8]> {
        let path = self.bucket_path(bucket);
        let meta = fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > MAX_BUCKET_BYTES {
            return None;
        }
        let Store { id, kind, codec, .. } = self;
        let mut file = std::mem::take(&mut codec.file);
        file.clear();
        let read = fs::File::open(&path)
            .ok()
            .and_then(|handle| handle.take(MAX_BUCKET_BYTES).read_to_end(&mut file).ok());
        let trusted = read.and_then(|_| {
            let body = file.strip_prefix(MAGIC.as_slice())?;
            let (stored, body) = body.split_first_chunk::<8>()?;
            let (seal, frame) = body.split_first_chunk::<SEAL_BYTES>()?;
            if u64::from_le_bytes(*stored) != digest {
                return None;
            }
            codec.decompress(frame)?;
            (Self::seal(id, kind, bucket, digest, &codec.json) == *seal).then_some(())
        });
        codec.file = file;
        trusted?;
        verify(bucket, digest, &codec.json)?;
        Some(&codec.json)
    }

    pub fn matches(&mut self, bucket: usize, digest: u64) -> bool {
        self.read_bucket(bucket, digest).is_some()
    }

    pub fn load_into(&mut self, bucket: usize, digest: u64, target: &mut PriorKindMap) -> bool {
        let Some(json) = self.read_bucket(bucket, digest) else {
            return false;
        };
        crate::prior::unpack_settled_json_into(json, target).is_some()
    }

    pub fn save(&mut self, content: &Verified<'_>) -> bool {
        let Verified { bucket, digest, json } = *content;
        if self.codec.compress(json).is_none() {
            return false;
        }
        let seal = Self::seal(&self.id, &self.kind, bucket, digest, json);
        let codec = &mut self.codec;
        codec.file.clear();
        codec.file.extend_from_slice(MAGIC);
        codec.file.extend_from_slice(&digest.to_le_bytes());
        codec.file.extend_from_slice(&seal);
        codec.file.extend_from_slice(&codec.frame);
        replace_file(&self.bucket_path(bucket), &self.codec.file)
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
