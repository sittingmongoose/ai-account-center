use aac_usage::tree_fixture;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("make") if args.len() == 3 => {
            let drawn = tree_fixture::make(Path::new(&args[1]), parse(&args[2]));
            println!("HOME {}", args[1]);
            for feature in &drawn.features {
                println!("FEATURE {feature}");
            }
            for (role, path, tokens) in &drawn.placed {
                println!("PLACED {role} {} {tokens}", path.display());
            }
            0
        }
        Some("mutate") if args.len() == 5 => {
            let changes = tree_fixture::mutate(Path::new(&args[1]), parse(&args[2]), parse32(&args[3]), &args[4]);
            for change in changes {
                println!("CHANGE {change}");
            }
            0
        }
        Some("bulk") if args.len() == 3 => {
            tree_fixture::bulk(Path::new(&args[1]), parse(&args[2]) as usize);
            0
        }
        Some("restore") if args.len() == 2 => {
            tree_fixture::restore(Path::new(&args[1]));
            0
        }
        Some("book-diff") if args.len() == 4 => {
            book_diff(Path::new(&args[1]), Path::new(&args[2]), Path::new(&args[3]))
        }
        _ => {
            eprintln!(
                "tree-drop make <home> <seed> | bulk <home> <count> | mutate <home> <seed> <pass> <kind> | restore <home> | book-diff <lived> <fresh> <home>"
            );
            2
        }
    };
    std::process::exit(code);
}

fn parse(text: &str) -> u64 {
    text.parse().unwrap_or(0)
}

fn parse32(text: &str) -> u32 {
    text.parse().unwrap_or(0)
}

const MAGIC: &[u8] = b"aac-usage-book-v2\n";
const NONE: u32 = u32::MAX;

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> &'a [u8] {
        let slice = &self.bytes[self.at..self.at + count];
        self.at += count;
        slice
    }

    fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }

    fn u32(&mut self) -> u32 {
        let bytes = self.take(4);
        u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    }

    fn u64(&mut self) -> u64 {
        let bytes = self.take(8);
        u64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ])
    }

    fn i128(&mut self) -> i128 {
        let bytes: [u8; 16] = self.take(16).try_into().unwrap();
        i128::from_le_bytes(bytes)
    }

    fn bytes(&mut self) -> Vec<u8> {
        let count = self.u32() as usize;
        self.take(count).to_vec()
    }
}

#[cfg(not(windows))]
fn name_of(bytes: &[u8]) -> OsString {
    use std::os::unix::ffi::OsStringExt;
    OsString::from_vec(bytes.to_vec())
}

#[cfg(windows)]
fn name_of(bytes: &[u8]) -> OsString {
    use std::os::windows::ffi::OsStringExt;
    let mut units: Vec<u16> = Vec::with_capacity(bytes.len() / 2);
    let mut index = 0;
    while index + 1 < bytes.len() {
        units.push(u16::from_le_bytes([bytes[index], bytes[index + 1]]));
        index += 2;
    }
    OsString::from_wide(&units)
}

struct Folder {
    parent: u32,
    name: OsString,
}

struct Book {
    paths: BTreeMap<u32, String>,
    logs: BTreeSet<(String, String)>,
}

fn decode(path: &Path, home: &Path) -> Option<Book> {
    let bytes = fs::read(path).ok()?;
    if bytes.len() <= MAGIC.len() + 16 || !bytes.starts_with(MAGIC) {
        return None;
    }
    let mut reader = Reader {
        bytes: &bytes[MAGIC.len()..bytes.len() - 16],
        at: 0,
    };
    let saved_home = reader.bytes();
    if name_of(&saved_home) != home.as_os_str() {
        return None;
    }
    let _home_root = reader.u32();
    let _omp_root = reader.u32();
    let _log_root = reader.u32();
    let count = reader.u32();
    let mut folders: BTreeMap<u32, Folder> = BTreeMap::new();
    let mut order: Vec<u32> = Vec::new();
    for _ in 0..count {
        let id = reader.u32();
        let parent = reader.u32();
        let _first = reader.u32();
        let _next = reader.u32();
        let _stamp = reader.u64();
        let _entries = reader.u32();
        let _flags = reader.u8();
        let _kind = reader.u8();
        let name = name_of(&reader.bytes());
        folders.insert(id, Folder { parent, name });
        order.push(id);
    }
    let mut paths: BTreeMap<u32, String> = BTreeMap::new();
    for id in &order {
        let mut chain: Vec<&OsString> = Vec::new();
        let mut cursor = *id;
        let mut ended = false;
        for _ in 0..64 {
            let folder = folders.get(&cursor)?;
            chain.push(&folder.name);
            if folder.parent == NONE {
                ended = true;
                break;
            }
            cursor = folder.parent;
        }
        if !ended {
            return None;
        }
        let mut joined = PathBuf::new();
        for name in chain.into_iter().rev() {
            joined.push(name);
        }
        let full = if joined.is_absolute() {
            joined
        } else {
            home.join(joined)
        };
        paths.insert(*id, full.to_string_lossy().into_owned());
    }
    let logs = reader.u32();
    let mut found: BTreeSet<(String, String)> = BTreeSet::new();
    for _ in 0..logs {
        let folder = reader.u32();
        let _changed = reader.i128();
        let _device = reader.u64();
        let _inode = reader.u64();
        let _size = reader.u64();
        let session = String::from_utf8_lossy(&reader.bytes()).into_owned();
        let name = name_of(&reader.bytes());
        let base = paths.get(&folder)?.clone();
        let full = Path::new(&base).join(&name).to_string_lossy().into_owned();
        found.insert((full, session));
    }
    Some(Book { paths, logs: found })
}

fn book_diff(lived: &Path, fresh: &Path, home: &Path) -> i32 {
    let Some(lived) = decode(lived, home) else {
        println!("BOOKDIFF lived book unreadable");
        return 1;
    };
    let Some(fresh) = decode(fresh, home) else {
        println!("BOOKDIFF fresh book unreadable");
        return 1;
    };
    let lived_folders: BTreeSet<&String> = lived.paths.values().collect();
    let fresh_folders: BTreeSet<&String> = fresh.paths.values().collect();
    let lived_logs = &lived.logs;
    let fresh_logs = &fresh.logs;
    println!(
        "BOOKFOLDERS lived={} fresh={}",
        lived_folders.len(),
        fresh_folders.len()
    );
    println!("BOOKLOGS lived={} fresh={}", lived_logs.len(), fresh_logs.len());
    let mut differences = 0;
    let base = home.to_string_lossy().to_string();
    for (label, folders) in [
        ("lived", lived_folders.difference(&fresh_folders)),
        ("fresh", fresh_folders.difference(&lived_folders)),
    ] {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for path in folders {
            let rest = path.strip_prefix(&base).unwrap_or(path);
            let key: Vec<&str> = rest
                .split(std::path::MAIN_SEPARATOR)
                .filter(|part| !part.is_empty())
                .take(2)
                .collect();
            *counts.entry(key.join("/")).or_default() += 1;
        }
        for (key, count) in counts {
            println!("BOOKONLY {label} {key} {count}");
        }
    }
    for path in lived_folders.difference(&fresh_folders).take(20) {
        println!("BOOKDIFF folder-only-lived {path}");
        differences += 1;
    }
    for path in fresh_folders.difference(&lived_folders).take(20) {
        println!("BOOKDIFF folder-only-fresh {path}");
        differences += 1;
    }
    for (path, session) in lived_logs.difference(fresh_logs).take(20) {
        println!("BOOKDIFF log-only-lived {path} {session}");
        differences += 1;
    }
    for (path, session) in fresh_logs.difference(lived_logs).take(20) {
        println!("BOOKDIFF log-only-fresh {path} {session}");
        differences += 1;
    }
    if differences > 0 { 1 } else { 0 }
}
