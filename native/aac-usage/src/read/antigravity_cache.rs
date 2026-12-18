use super::{Candidate, DbRead};
use crate::read::fast_hash::DualXxh64;
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const ENTRY_MAGIC: &[u8; 8] = b"AACAGYE1";
const MANIFEST_MAGIC: &[u8; 8] = b"AACAGYM2";
const MAX_ENTRY_BYTES: u64 = 512 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 64 * 1024 * 1024;
const KEPT_MANIFESTS: usize = 4;
const ENTRY_SUFFIX: &str = ".agy";
const MANIFEST_NAME: &str = "manifests.bin";
const TEMP_SUFFIX: &str = ".next";

pub(super) fn key_hash(key: &str) -> u64 {
    let mut hash = DualXxh64::new();
    hash.update(key.as_bytes());
    hash.finish_u128().0
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Line {
    pub key: String,
    pub text: String,
    pub size: u64,
    pub newest: i64,
}

#[derive(Clone)]
pub(super) struct Header {
    pub line: Line,
    pub conversation: bool,
    pub session: String,
    pub max_stamp: Option<f64>,
    pub names: Vec<((u64, String), usize)>,
    pub hashes: Vec<u64>,
}

pub(super) struct Entry {
    pub header: Header,
    bytes: Vec<u8>,
    body: usize,
}

pub(super) struct Fresh<'a> {
    pub line: &'a Line,
    pub session: &'a str,
    pub read: Option<&'a DbRead>,
}

struct Writer(Vec<u8>);

impl Writer {
    fn u8(&mut self, value: u8) {
        self.0.push(value);
    }
    fn u32(&mut self, value: u32) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }
    fn u64(&mut self, value: u64) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }
    fn f64(&mut self, value: f64) {
        self.0.extend_from_slice(&value.to_bits().to_le_bytes());
    }
    fn str(&mut self, value: &str) {
        self.u32(value.len() as u32);
        self.0.extend_from_slice(value.as_bytes());
    }
    fn sealed(mut self) -> Vec<u8> {
        let sum = Sha256::digest(&self.0);
        self.0.extend_from_slice(&sum);
        self.0
    }
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let slice = self.data.get(self.at..end)?;
        self.at = end;
        Some(slice)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|b| u32::from_le_bytes(b.try_into().expect("four bytes")))
    }
    fn u64(&mut self) -> Option<u64> {
        self.take(8)
            .map(|b| u64::from_le_bytes(b.try_into().expect("eight bytes")))
    }
    fn f64(&mut self) -> Option<f64> {
        self.u64().map(f64::from_bits)
    }
    fn str(&mut self) -> Option<&'a str> {
        let len = self.u32()? as usize;
        std::str::from_utf8(self.take(len)?).ok()
    }
    fn count(&mut self, min_item: usize) -> Option<usize> {
        let n = self.u32()? as usize;
        (n.checked_mul(min_item)? <= self.data.len() - self.at).then_some(n)
    }
}

fn unsealed(bytes: &[u8], magic: &[u8; 8]) -> Option<usize> {
    let body = bytes.len().checked_sub(32)?;
    if body < magic.len() || &bytes[..magic.len()] != magic {
        return None;
    }
    (Sha256::digest(&bytes[..body]).as_slice() == &bytes[body..]).then_some(body)
}

fn read_capped(path: &Path, cap: u64) -> Option<Vec<u8>> {
    if fs::symlink_metadata(path).ok()?.file_type().is_symlink() {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path).ok()?.take(cap + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= cap).then_some(bytes)
}

fn private_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    options
}

fn write_replacing(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    let temp = dir.join(format!("{name}{TEMP_SUFFIX}"));
    let mut file = private_options().open(&temp)?;
    file.set_len(0)?;
    file.write_all(bytes)?;
    drop(file);
    fs::rename(temp, dir.join(name))
}

impl Entry {
    fn encode(home: &str, fresh: &Fresh<'_>, hashes: &[u64], max_stamp: Option<f64>) -> Vec<u8> {
        let mut out = Writer(ENTRY_MAGIC.to_vec());
        out.str(home);
        out.str(&fresh.line.key);
        out.str(&fresh.line.text);
        out.u64(fresh.line.size);
        out.u64(fresh.line.newest as u64);
        out.u8(u8::from(fresh.read.is_some()));
        out.str(fresh.session);
        out.f64(max_stamp.unwrap_or(f64::NAN));
        let mut names: HashMap<&(u64, String), usize> = HashMap::new();
        if let Some((_, read)) = fresh.read {
            for name in read {
                *names.entry(name).or_default() += 1;
            }
        }
        let mut names: Vec<(&(u64, String), usize)> = names.into_iter().collect();
        names.sort();
        out.u32(names.len() as u32);
        for ((id, name), count) in names {
            out.u64(*id);
            out.str(name);
            out.u64(count as u64);
        }
        out.u32(hashes.len() as u32);
        for hash in hashes {
            out.u64(*hash);
        }
        let candidates = fresh.read.map_or(&[][..], |(candidates, _)| candidates.as_slice());
        let mut models: Vec<&str> = Vec::new();
        let mut model_ids: HashMap<&str, u32> = HashMap::new();
        for candidate in candidates {
            for model in [candidate.t3_model.as_str(), candidate.static_model.as_str()] {
                model_ids.entry(model).or_insert_with(|| {
                    models.push(model);
                    (models.len() - 1) as u32
                });
            }
        }
        out.u32(models.len() as u32);
        for model in &models {
            out.str(model);
        }
        out.u32(candidates.len() as u32);
        for candidate in candidates {
            out.u32(candidate.keys.len() as u32);
            for key in &candidate.keys {
                out.str(key);
            }
            out.f64(candidate.stamp);
            out.u8(candidate.quality);
            for token in candidate.tokens {
                out.u64(token);
            }
            out.u32(model_ids[candidate.t3_model.as_str()]);
            out.u32(model_ids[candidate.static_model.as_str()]);
            out.u64(candidate.ids.0);
            out.u64(candidate.ids.1);
        }
        out.sealed()
    }

    fn decode(bytes: Vec<u8>, home: &str, key: &str) -> Option<Entry> {
        let end = unsealed(&bytes, ENTRY_MAGIC)?;
        let mut input = Reader {
            data: &bytes[..end],
            at: ENTRY_MAGIC.len(),
        };
        if input.str()? != home || input.str()? != key {
            return None;
        }
        let line = Line {
            key: key.to_string(),
            text: input.str()?.to_string(),
            size: input.u64()?,
            newest: input.u64()? as i64,
        };
        let conversation = match input.u8()? {
            0 => false,
            1 => true,
            _ => return None,
        };
        let session = input.str()?.to_string();
        let stamp = input.f64()?;
        let max_stamp = (!stamp.is_nan()).then_some(stamp);
        let mut names = Vec::new();
        for _ in 0..input.count(20)? {
            let id = input.u64()?;
            let name = input.str()?.to_string();
            names.push(((id, name), usize::try_from(input.u64()?).ok()?));
        }
        let mut hashes = Vec::new();
        for _ in 0..input.count(8)? {
            hashes.push(input.u64()?);
        }
        let body = input.at;
        Some(Entry {
            header: Header {
                line,
                conversation,
                session,
                max_stamp,
                names,
                hashes,
            },
            body,
            bytes: {
                let mut bytes = bytes;
                bytes.truncate(end);
                bytes
            },
        })
    }

    pub fn candidates(&self) -> Option<Vec<Candidate>> {
        let mut input = Reader {
            data: &self.bytes,
            at: self.body,
        };
        let mut models = Vec::new();
        for _ in 0..input.count(4)? {
            models.push(input.str()?);
        }
        let model = |index: u32| models.get(index as usize).map(|m| m.to_string());
        let count = input.count(69)?;
        let mut candidates = Vec::with_capacity(count);
        for _ in 0..count {
            let mut keys = Vec::new();
            for _ in 0..input.count(4)? {
                keys.push(input.str()?.to_string());
            }
            let stamp = input.f64()?;
            let quality = input.u8()?;
            let tokens = [input.u64()?, input.u64()?, input.u64()?, input.u64()?];
            let t3_model = model(input.u32()?)?;
            let static_model = model(input.u32()?)?;
            let ids = (input.u64()?, input.u64()?);
            candidates.push(Candidate {
                keys,
                stamp,
                quality,
                tokens,
                t3_model,
                static_model,
                ids,
            });
        }
        (input.at == self.bytes.len()).then_some(candidates)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Doubt {
    pub bound_ms: i64,
    pub keys: BTreeSet<String>,
}

type Manifests = Vec<(String, BTreeSet<String>)>;

pub(super) struct Cache {
    dir: PathBuf,
    home: String,
    _lock: File,
    manifests: Manifests,
    doubt: Option<Doubt>,
    prune_listed: Option<HashSet<String>>,
}

impl Drop for Cache {
    fn drop(&mut self) {
        if let Some(listed) = self.prune_listed.take() {
            self.prune(&listed);
        }
    }
}

impl Cache {
    pub fn open(dir: Option<&Path>, home: &str) -> Option<Cache> {
        let dir = dir?;
        if fs::symlink_metadata(dir).is_ok_and(|m| m.file_type().is_symlink()) {
            return None;
        }
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(dir).ok()?;
        let lock = private_options().open(dir.join("lock")).ok()?;
        lock.try_lock().ok()?;
        let (manifests, doubt) = read_capped(&dir.join(MANIFEST_NAME), MAX_MANIFEST_BYTES)
            .and_then(|bytes| Self::decode_manifests(&bytes, home))
            .unwrap_or_default();
        Some(Cache {
            dir: dir.to_path_buf(),
            home: home.to_string(),
            _lock: lock,
            manifests,
            doubt,
            prune_listed: None,
        })
    }

    fn decode_manifests(bytes: &[u8], home: &str) -> Option<(Manifests, Option<Doubt>)> {
        let end = unsealed(bytes, MANIFEST_MAGIC)?;
        let mut input = Reader {
            data: &bytes[..end],
            at: MANIFEST_MAGIC.len(),
        };
        if input.str()? != home {
            return None;
        }
        let mut manifests = Vec::new();
        for _ in 0..input.count(8)? {
            let head = input.str()?.to_string();
            let mut members = BTreeSet::new();
            for _ in 0..input.count(4)? {
                members.insert(input.str()?.to_string());
            }
            manifests.push((head, members));
        }
        let doubt = match input.u8()? {
            0 => None,
            1 => {
                let bound_ms = input.u64()? as i64;
                let mut keys = BTreeSet::new();
                for _ in 0..input.count(4)? {
                    keys.insert(input.str()?.to_string());
                }
                Some(Doubt { bound_ms, keys })
            }
            _ => return None,
        };
        (input.at == end).then_some((manifests, doubt))
    }

    fn write_manifests(&mut self, manifests: Manifests, doubt: Option<Doubt>) {
        let mut out = Writer(MANIFEST_MAGIC.to_vec());
        out.str(&self.home);
        out.u32(manifests.len() as u32);
        for (head, members) in &manifests {
            out.str(head);
            out.u32(members.len() as u32);
            for member in members {
                out.str(member);
            }
        }
        match &doubt {
            None => out.u8(0),
            Some(doubt) => {
                out.u8(1);
                out.u64(doubt.bound_ms as u64);
                out.u32(doubt.keys.len() as u32);
                for key in &doubt.keys {
                    out.str(key);
                }
            }
        }
        if write_replacing(&self.dir, MANIFEST_NAME, &out.sealed()).is_ok() {
            self.manifests = manifests;
            self.doubt = doubt;
        }
    }

    pub fn doubt(&self) -> Option<&Doubt> {
        self.doubt.as_ref()
    }

    pub fn set_doubt(&mut self, doubt: Option<Doubt>) {
        if doubt != self.doubt {
            self.write_manifests(self.manifests.clone(), doubt);
        }
    }

    pub fn members(&self, head: impl Fn(&str) -> bool) -> Option<&BTreeSet<String>> {
        self.manifests.iter().find(|(h, _)| head(h)).map(|(_, members)| members)
    }

    fn entry_path(&self, key: &str) -> Option<PathBuf> {
        (key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| self.dir.join(format!("{key}{ENTRY_SUFFIX}")))
    }

    pub fn entry(&self, key: &str) -> Option<Entry> {
        let bytes = read_capped(&self.entry_path(key)?, MAX_ENTRY_BYTES)?;
        Entry::decode(bytes, &self.home, key)
    }

    pub fn header(&self, key: &str) -> Option<Header> {
        self.entry(key).map(|entry| entry.header)
    }

    pub fn store(&self, fresh: &Fresh<'_>) -> (Option<Header>, bool) {
        let Some(path) = self.entry_path(&fresh.line.key) else {
            return (None, false);
        };
        let mut hashes: Vec<u64> = fresh
            .read
            .map(|(candidates, _)| {
                candidates
                    .iter()
                    .flat_map(|c| c.keys.iter().map(|k| key_hash(k)))
                    .collect()
            })
            .unwrap_or_default();
        hashes.sort_unstable();
        hashes.dedup();
        let max_stamp = fresh.read.and_then(|(candidates, _)| {
            candidates
                .iter()
                .map(|c| c.stamp)
                .fold(None, |max: Option<f64>, s| Some(max.map_or(s, |m| m.max(s))))
        });
        let bytes = Entry::encode(&self.home, fresh, &hashes, max_stamp);
        let written = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .is_some_and(|name| write_replacing(&self.dir, &name, &bytes).is_ok());
        let header = Entry::decode(bytes, &self.home, &fresh.line.key).map(|entry| entry.header);
        (header, written)
    }

    pub fn head_matching(&self, head: impl Fn(&str) -> bool) -> Option<String> {
        self.manifests.iter().find(|(h, _)| head(h)).map(|(h, _)| h.clone())
    }

    pub fn record(&mut self, head: &str, prior_head: Option<&str>, members: BTreeSet<String>) {
        let mut kept: Manifests = vec![(head.to_string(), members)];
        if let Some(prior) = prior_head.filter(|prior| *prior != head)
            && let Some(manifest) = self.manifests.iter().find(|(h, _)| h == prior)
        {
            kept.push(manifest.clone());
        }
        for manifest in &self.manifests {
            if kept.len() >= KEPT_MANIFESTS {
                break;
            }
            if !kept.iter().any(|(h, _)| *h == manifest.0) {
                kept.push(manifest.clone());
            }
        }
        self.write_manifests(kept, self.doubt.clone());
    }

    pub fn prune_when_done(&mut self, listed: HashSet<String>) {
        self.prune_listed = Some(listed);
    }

    fn prune(&self, listed: &HashSet<String>) {
        let Ok(names) = fs::read_dir(&self.dir) else {
            return;
        };
        for name in names.flatten() {
            let name = name.file_name().to_string_lossy().into_owned();
            if name.ends_with(TEMP_SUFFIX) {
                let _ = fs::remove_file(self.dir.join(&name));
                continue;
            }
            let Some(key) = name.strip_suffix(ENTRY_SUFFIX) else {
                continue;
            };
            let kept = listed.contains(key) || self.manifests.iter().any(|(_, members)| members.contains(key));
            if !kept {
                let _ = fs::remove_file(self.dir.join(&name));
            }
        }
    }
}
