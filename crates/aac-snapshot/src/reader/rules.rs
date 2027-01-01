use super::*;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom, Write};

const BEGIN: &str = "<!-- aac-usage rules: start (managed by `aac-usage install-rules`; edits inside are overwritten) -->";
#[cfg(test)]
const END: &str = "<!-- aac-usage rules: end -->";
const RULE_VERSION: &str = "agent-sections-v1";
const RULE_OPENING: &str = "<!-- agent-sections: v1 start -->";
const RULE_CLOSING: &str = "<!-- agent-sections: v1 end -->";
const RULE_HISTORY: &str = ".agent-rules-history-v1";
const RULE_BACKUP: &str = "backup.json";
const RULE_DONE: &str = "done";
const RULE_CANCELLED: &str = "cancelled";
const RULE_LOCK: &str = "writing";
const RULE_WRITER: &str = "writer-v1";
const RULE_VERBS: [&str; 3] = ["install", "adopt", "undo"];
const RULE_MIRROR: &str = "initialize-t3-mirror";
const SLOT: &str = "aac-usage rules";
const ROUTED_NOTE: &str =
    " (migrated home without a managed block; run t3-rules-sync or restore the original)";
const CURSOR_LINE: &str = "Cursor keeps user rules in its settings: paste `aac-usage rules` into Settings > Rules > User Rules.";
const RULE_STARTS: [(&str, &str); 8] = [
    (
        "t3-rules",
        "<!-- t3-rules: start (global rules for agents running in T3 Code; edit in ~/.claude-t3/CLAUDE.md, then run t3-rules-sync) -->",
    ),
    (
        "pm-mail rules",
        "<!-- pm-mail rules: start (managed by `pm-mail install-rules`; edits inside are overwritten) -->",
    ),
    ("aac-usage rules", BEGIN),
    (
        "agent-rules",
        "<!-- agent-rules: start (managed by `agent-rules install` in the Cursor share Inbox folder; edits inside are overwritten) -->",
    ),
    (
        "browser-check",
        "<!-- browser-check: start (managed by browser-check/install.py) -->",
    ),
    (
        "review-rules",
        "<!-- review-rules: start (managed by `agent-rules install` in the Cursor share Inbox folder; edits inside are overwritten) -->",
    ),
    (
        "status-reports",
        "<!-- status-reports: start (managed by `agent-rules install` in the Cursor share Inbox folder; edits inside are overwritten) -->",
    ),
    (
        "code-rules",
        "<!-- code-rules: start (managed by `agent-rules install` in the Cursor share Inbox folder; edits inside are overwritten) -->",
    ),
];

fn rule_end(name: &str) -> String {
    format!("<!-- {name}: end -->")
}

fn rule_start(name: &str) -> Option<&'static str> {
    RULE_STARTS
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, start)| *start)
}

pub(super) fn text(explicit: Option<&Path>) -> String {
    text_with(explicit, false)
}

pub(super) fn printed(explicit: Option<&Path>) -> String {
    text_with(explicit, true)
}

fn inline_code(text: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        if c == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    let fence = "`".repeat(longest + 1);
    if text.starts_with('`') || text.ends_with('`') {
        format!("{fence} {text} {fence}")
    } else {
        format!("{fence}{text}{fence}")
    }
}

fn powershell_quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}') {
            out.push(c);
            out.push(c);
        } else {
            out.push(c);
        }
    }
    out
}

fn text_with(explicit: Option<&Path>, mapped: bool) -> String {
    let folder = snapshot_folder(explicit);
    let cmd = run_cmd(folder.as_deref());
    let entries = folder
        .as_deref()
        .and_then(|p| load(p, "locations.json").ok())
        .unwrap_or(Value::Null);
    let places = rows(&entries, "locations")
        .iter()
        .take(8)
        .filter_map(|v| {
            let name = v["where"].as_str()?.trim();
            let place = v["path"].as_str()?.trim();
            (!name.is_empty()
                && !place.is_empty()
                && name.chars().chain(place.chars()).all(|c| c >= ' '))
            .then(|| {
                let (name, place) = if mapped {
                    (ascii(name), ascii(place))
                } else {
                    (name.to_owned(), place.to_owned())
                };
                let label = if name.contains('`') {
                    inline_code(&name)
                } else {
                    name
                };
                format!("{} on {label}", inline_code(&place))
            })
        })
        .collect::<Vec<_>>();
    let where_text = if places.is_empty() {
        String::new()
    } else {
        format!(" ({})", places.join(", "))
    };
    fill_parts(
        include_str!("rules.txt"),
        &[("__LOCATIONS__", &where_text), ("__COMMAND__", &cmd)],
    )
}

fn fill_parts(template: &str, parts: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    loop {
        let next = parts
            .iter()
            .filter_map(|(token, value)| rest.find(token).map(|at| (at, *token, *value)))
            .min_by_key(|(at, _, _)| *at);
        let Some((at, token, value)) = next else {
            out.push_str(rest);
            return out;
        };
        out.push_str(&rest[..at]);
        out.push_str(value);
        rest = &rest[at + token.len()..];
    }
}

fn run_cmd(folder: Option<&Path>) -> String {
    let Some(folder) = folder else {
        let base = if cfg!(windows) {
            "python <folder>\\aac-usage"
        } else {
            "python3 <folder>/aac-usage"
        };
        return format!(
            "{} (<folder> is the shared folder the dashboard writes to)",
            inline_code(base)
        );
    };
    let reader = path_text(&super::folder_and_name(folder, "aac-usage"));
    if cfg!(windows) {
        let powershell = format!("python '{}'", powershell_quote(&reader));
        let bash = format!(
            "python '{}'",
            reader.replace('\\', "/").replace('\'', "'\\''")
        );
        format!(
            "{} in PowerShell (from Git Bash: {})",
            inline_code(&powershell),
            inline_code(&bash)
        )
    } else {
        inline_code(&format!("python3 '{}'", reader.replace('\'', "'\\''")))
    }
}

fn require(condition: bool, reason: impl Into<String>) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(reason.into())
    }
}

fn error_text(error: &std::io::Error) -> String {
    if cfg!(windows) {
        if let Some(code) = error.raw_os_error() {
            let raw = error.to_string();
            let suffix = format!(" (os error {code})");
            let message = raw.strip_suffix(&suffix).unwrap_or(&raw);
            let message = message.strip_suffix('.').unwrap_or(message);
            return format!("[WinError {code}] {message}");
        }
        return error.to_string();
    }
    if let Some(code) = error.raw_os_error() {
        let raw = error.to_string();
        let suffix = format!(" (os error {code})");
        if let Some(message) = raw.strip_suffix(&suffix) {
            return format!("{message} (os error {code})");
        }
        return raw;
    }
    error.to_string()
}

fn io_string(error: std::io::Error) -> String {
    error_text(&error)
}

fn utf8_decode(raw: &[u8]) -> Result<String, String> {
    match std::str::from_utf8(raw) {
        Ok(text) => Ok(text.to_string()),
        Err(_) => Err(utf8_error_message(raw)),
    }
}

fn utf8_error_message(raw: &[u8]) -> String {
    let mut at = 0usize;
    while at < raw.len() {
        let first = raw[at];
        if first < 0x80 {
            at += 1;
            continue;
        }
        let (needed, low, high): (usize, u8, u8) = match first {
            0xc2..=0xdf => (2, 0x80, 0xbf),
            0xe0 => (3, 0xa0, 0xbf),
            0xe1..=0xec => (3, 0x80, 0xbf),
            0xed => (3, 0x80, 0x9f),
            0xee..=0xef => (3, 0x80, 0xbf),
            0xf0 => (4, 0x90, 0xbf),
            0xf1..=0xf3 => (4, 0x80, 0xbf),
            0xf4 => (4, 0x80, 0x8f),
            _ => return decode_error(first, at, at + 1, "invalid start byte"),
        };
        let mut span = 1usize;
        let mut failed = false;
        while span < needed {
            let Some(next) = raw.get(at + span) else {
                return decode_error(first, at, raw.len(), "unexpected end of data");
            };
            let (lo, hi) = if span == 1 { (low, high) } else { (0x80, 0xbf) };
            if *next < lo || *next > hi {
                failed = true;
                break;
            }
            span += 1;
        }
        if failed {
            return decode_error(first, at, at + span, "invalid continuation byte");
        }
        at += needed;
    }
    "Expected a UTF-8 rules file without NUL".to_string()
}

fn decode_error(first: u8, start: usize, end: usize, reason: &str) -> String {
    if end.saturating_sub(start) == 1 {
        format!("'utf-8' codec can't decode byte 0x{first:02x} in position {start}: {reason}")
    } else {
        format!(
            "'utf-8' codec can't decode bytes in position {start}-{}: {reason}",
            end - 1
        )
    }
}

fn encode_error(points: &[u32]) -> String {
    let Some(start) = points.iter().position(|p| (0xd800..=0xdfff).contains(p)) else {
        return "Expected a UTF-8 rules file without NUL".to_string();
    };
    let mut end = start;
    while end + 1 < points.len() && (0xd800..=0xdfff).contains(&points[end + 1]) {
        end += 1;
    }
    if end == start {
        format!(
            "'utf-8' codec can't encode character '\\u{:04x}' in position {start}: surrogates not allowed",
            points[start]
        )
    } else {
        format!(
            "'utf-8' codec can't encode characters in position {start}-{end}: surrogates not allowed"
        )
    }
}

fn points_to_string(points: &[u32]) -> Result<String, String> {
    if points.iter().any(|p| (0xd800..=0xdfff).contains(p)) {
        return Err(encode_error(points));
    }
    let mut out = String::new();
    for point in points {
        match char::from_u32(*point) {
            Some(c) => out.push(c),
            None => return Err(encode_error(points)),
        }
    }
    Ok(out)
}

fn checked_text(raw: &[u8]) -> Result<String, String> {
    require(!raw.contains(&0), "Expected a UTF-8 rules file without NUL")?;
    utf8_decode(raw)
}

fn checked_str(text: &str) -> Result<(), String> {
    require(
        !text.contains('\0'),
        "Expected a UTF-8 rules file without NUL",
    )
}

fn path_points(path: &Path) -> Vec<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        surrogateescape_decode(path.as_os_str().as_bytes())
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide = path.as_os_str().encode_wide().collect::<Vec<_>>();
        let mut points = Vec::new();
        let mut index = 0;
        while index < wide.len() {
            let unit = u32::from(wide[index]);
            if (0xd800..=0xdbff).contains(&unit)
                && wide
                    .get(index + 1)
                    .is_some_and(|next| (0xdc00..=0xdfff).contains(&u32::from(*next)))
            {
                points.push(
                    0x10000 + ((unit - 0xd800) << 10) + (u32::from(wide[index + 1]) - 0xdc00),
                );
                index += 2;
            } else {
                points.push(unit);
                index += 1;
            }
        }
        points
    }
    #[cfg(not(any(unix, windows)))]
    {
        path.to_string_lossy().chars().map(|c| c as u32).collect()
    }
}

#[cfg(unix)]
fn surrogateescape_decode(raw: &[u8]) -> Vec<u32> {
    let mut points = Vec::new();
    let mut rest = raw;
    while !rest.is_empty() {
        match std::str::from_utf8(rest) {
            Ok(text) => {
                points.extend(text.chars().map(|c| c as u32));
                break;
            }
            Err(error) => {
                let valid = error.valid_up_to();
                let (head, tail) = rest.split_at(valid);
                if let Ok(text) = std::str::from_utf8(head) {
                    points.extend(text.chars().map(|c| c as u32));
                }
                let bad = error.error_len().unwrap_or(tail.len()).min(tail.len());
                let bad = if bad == 0 { 1 } else { bad };
                for byte in &tail[..bad] {
                    points.push(0xdc00 + u32::from(*byte));
                }
                rest = &tail[bad..];
            }
        }
    }
    points
}

fn points_to_path(points: &[u32]) -> Result<PathBuf, String> {
    #[cfg(unix)]
    {
        let mut bytes = Vec::new();
        for point in points {
            if (0xdc80..=0xdcff).contains(point) {
                bytes.push(u8::try_from(point - 0xdc00).unwrap_or(0));
            } else if (0xd800..=0xdfff).contains(point) {
                return Err(encode_error(points));
            } else {
                let Some(c) = char::from_u32(*point) else {
                    return Err(encode_error(points));
                };
                let mut buffer = [0u8; 4];
                bytes.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
            }
        }
        use std::os::unix::ffi::OsStringExt;
        Ok(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
    }
    #[cfg(windows)]
    {
        let mut wide = Vec::new();
        for point in points {
            if *point > 0xffff {
                let value = point - 0x10000;
                wide.push(u16::try_from(0xd800 + (value >> 10)).unwrap_or(0));
                wide.push(u16::try_from(0xdc00 + (value & 0x3ff)).unwrap_or(0));
            } else {
                wide.push(u16::try_from(*point).unwrap_or(0));
            }
        }
        use std::os::windows::ffi::OsStringExt;
        Ok(PathBuf::from(std::ffi::OsString::from_wide(&wide)))
    }
    #[cfg(not(any(unix, windows)))]
    {
        Ok(PathBuf::from(points_to_string(points)?))
    }
}

fn path_text(path: &Path) -> String {
    let mut out = String::new();
    for point in path_points(path) {
        if (0xd800..=0xdfff).contains(&point) {
            out.push_str(&format!("\\u{point:04x}"));
        } else if let Some(c) = char::from_u32(point) {
            out.push(c);
        }
    }
    out
}

fn points_text(points: &[u32]) -> String {
    let mut out = String::new();
    for point in points {
        if (0xd800..=0xdfff).contains(point) {
            out.push_str(&format!("\\u{point:04x}"));
        } else if let Some(c) = char::from_u32(*point) {
            out.push(c);
        }
    }
    out
}

fn is_link_meta(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_symlink() || is_reparse_point(meta)
}

#[cfg(windows)]
fn is_reparse_point(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x400 != 0
}

#[cfg(not(windows))]
fn is_reparse_point(_meta: &std::fs::Metadata) -> bool {
    false
}

fn is_link_path(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => is_link_meta(&meta),
        Err(_) => false,
    }
}

type Pin = (u64, u64, u32, u32);

#[cfg(windows)]
fn pin_links(links: u64) -> Result<u32, String> {
    u32::try_from(links).map_err(|_| "File link count is out of range".to_string())
}

#[cfg(windows)]
fn pin_opened(file: &std::fs::File, meta: &std::fs::Metadata) -> Result<Pin, String> {
    let (volume, index, link_count) = aac_files::opened_identity(file).map_err(io_string)?;
    let links = pin_links(link_count)?;
    let mode = if meta.is_dir() {
        0o777
    } else if meta.permissions().readonly() {
        0o444
    } else {
        0o666
    };
    Ok((volume, index, links, mode))
}

fn meta_pin(path: &Path, meta: &std::fs::Metadata) -> Result<Pin, String> {
    #[cfg(unix)]
    {
        let _ = path;
        use std::os::unix::fs::MetadataExt;
        Ok((
            meta.dev(),
            meta.ino(),
            u32::try_from(meta.nlink()).unwrap_or(u32::MAX),
            meta.mode() & 0o7777,
        ))
    }
    #[cfg(windows)]
    {
        let file = aac_files::open_no_follow(path, meta.is_dir()).map_err(io_string)?;
        pin_opened(&file, meta)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (path, meta);
        Ok((0, 0, 1, 0o666))
    }
}

fn lstat(path: &Path) -> Result<Option<std::fs::Metadata>, String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_string(error)),
    }
}

fn py_path_eq(first: &Path, second: &Path) -> bool {
    if cfg!(windows) {
        let norm = |path: &Path| {
            path_text(path)
                .replace('/', "\\")
                .trim_end_matches('\\')
                .to_lowercase()
        };
        let a = norm(first);
        let b = norm(second);
        a == b
            || (a.len() == 2 && a.as_bytes().get(1) == Some(&b':') && b == format!("{a}\\"))
            || (b.len() == 2 && b.as_bytes().get(1) == Some(&b':') && a == format!("{b}\\"))
    } else {
        first.as_os_str() == second.as_os_str()
    }
}

#[cfg(unix)]
fn py_resolve(path: &Path) -> PathBuf {
    use std::ffi::OsString;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let raw = path.as_os_str().as_bytes().to_vec();
    let mut rest: Vec<Option<Vec<u8>>> = raw
        .split(|b| *b == b'/')
        .map(|part| Some(part.to_vec()))
        .collect();
    rest.reverse();
    let mut part_count = rest.len();
    let mut resolved: Vec<u8> = if raw.first() == Some(&b'/') {
        b"/".to_vec()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.as_os_str().as_bytes().to_vec())
            .unwrap_or_else(|_| b"/".to_vec())
    };
    let mut seen: HashMap<Vec<u8>, Option<Vec<u8>>> = HashMap::new();
    let join = |base: &[u8], name: &[u8]| -> Vec<u8> {
        if base == b"/" {
            let mut out = base.to_vec();
            out.extend_from_slice(name);
            out
        } else {
            let mut out = base.to_vec();
            out.push(b'/');
            out.extend_from_slice(name);
            out
        }
    };
    while part_count > 0 {
        let Some(name) = rest.pop() else { break };
        let Some(name) = name else {
            if let Some(Some(link)) = rest.pop() {
                seen.insert(link, Some(resolved.clone()));
            }
            continue;
        };
        part_count -= 1;
        if name.is_empty() || name == b"." {
            continue;
        }
        if name == b".." {
            resolved = match resolved.iter().rposition(|b| *b == b'/') {
                Some(0) | None => b"/".to_vec(),
                Some(at) => resolved[..at].to_vec(),
            };
            continue;
        }
        let newpath = join(&resolved, &name);
        let newpath_buf = PathBuf::from(OsString::from_vec(newpath.clone()));
        let meta = std::fs::symlink_metadata(&newpath_buf);
        let Ok(meta) = meta else {
            resolved = newpath;
            continue;
        };
        if !meta.file_type().is_symlink() {
            resolved = newpath;
            continue;
        }
        if let Some(cached) = seen.get(&newpath) {
            resolved = cached.clone().unwrap_or(newpath);
            continue;
        }
        let Ok(target) = std::fs::read_link(&newpath_buf) else {
            resolved = newpath;
            continue;
        };
        let target_bytes = target.as_os_str().as_bytes().to_vec();
        if target_bytes.first() == Some(&b'/') {
            resolved = b"/".to_vec();
        }
        seen.insert(newpath.clone(), None);
        rest.push(Some(newpath));
        rest.push(None);
        let mut parts: Vec<Option<Vec<u8>>> = target_bytes
            .split(|b| *b == b'/')
            .map(|part| Some(part.to_vec()))
            .collect();
        parts.reverse();
        part_count += parts.len();
        rest.extend(parts);
    }
    PathBuf::from(OsString::from_vec(resolved))
}

#[cfg(windows)]
fn strip_verbatim(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy().to_string();
    if let Some(rest) = text.strip_prefix("\\\\?\\UNC\\") {
        return PathBuf::from(format!("\\\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix("\\\\?\\") {
        return PathBuf::from(rest);
    }
    path
}

#[cfg(windows)]
fn py_resolve(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut current = absolute;
    for _ in 0..64 {
        let mut prefix = current.clone();
        let mut tail: Vec<std::ffi::OsString> = Vec::new();
        loop {
            if std::fs::symlink_metadata(&prefix).is_ok() {
                break;
            }
            let Some(parent) = prefix.parent().map(Path::to_path_buf) else {
                break;
            };
            if parent == prefix {
                break;
            }
            if let Some(name) = prefix.file_name() {
                tail.push(name.to_os_string());
            }
            prefix = parent;
        }
        if is_link_path(&prefix) {
            let Ok(target) = std::fs::read_link(&prefix) else {
                return current;
            };
            let mut next = if target.is_absolute() {
                target
            } else {
                prefix
                    .parent()
                    .map(|parent| parent.join(&target))
                    .unwrap_or(target)
            };
            for name in tail.iter().rev() {
                next.push(name);
            }
            current = next;
            continue;
        }
        let mut out = std::fs::canonicalize(&prefix)
            .map(strip_verbatim)
            .unwrap_or(prefix);
        for name in tail.iter().rev() {
            if name == ".." {
                out.pop();
            } else if name != "." {
                out.push(name);
            }
        }
        let mut normalized = PathBuf::new();
        for component in out.components() {
            match component {
                std::path::Component::ParentDir => {
                    normalized.pop();
                }
                std::path::Component::CurDir => {}
                other => normalized.push(other.as_os_str()),
            }
        }
        if normalized.as_os_str().is_empty() {
            return out;
        }
        if let Some(prefix_part) = out.components().next() {
            let head = PathBuf::from(prefix_part.as_os_str());
            if !normalized.starts_with(&head) {
                return out;
            }
        }
        return normalized;
    }
    current
}

#[cfg(not(any(unix, windows)))]
fn py_resolve(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn has_parent_component(path: &Path) -> bool {
    path.components()
        .any(|component| component == std::path::Component::ParentDir)
}

fn lexists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

fn stem_of(name: &str) -> Vec<u8> {
    name.bytes().filter(|b| *b != b' ' && *b != b'-').collect()
}

fn stem_matches_at(bytes: &[u8], mut at: usize, stem: &[u8]) -> bool {
    for (index, want) in stem.iter().enumerate() {
        if index > 0 {
            while bytes
                .get(at)
                .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b'_' | b'-'))
            {
                at += 1;
            }
        }
        match bytes.get(at) {
            Some(got) if got.eq_ignore_ascii_case(want) => at += 1,
            _ => return false,
        }
    }
    match bytes.get(at) {
        None => true,
        Some(b) => matches!(b, b':' | b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'-'),
    }
}

fn reserved_search(text: &str, only_boundary: bool) -> bool {
    let bytes = text.as_bytes();
    let mut stems: Vec<Vec<u8>> = Vec::new();
    if only_boundary {
        stems.push(stem_of("agent-sections"));
    } else {
        for (name, _) in RULE_STARTS {
            stems.push(stem_of(name));
        }
        for extra in ["agent-sections", "agent-core", "pm-instructions"] {
            stems.push(stem_of(extra));
        }
    }
    let mut at = 0usize;
    while at + 4 <= bytes.len() {
        if bytes[at..].starts_with(b"<!--") {
            let mut pos = at + 4;
            while bytes
                .get(pos)
                .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
            {
                pos += 1;
            }
            if stems.iter().any(|stem| stem_matches_at(bytes, pos, stem)) {
                return true;
            }
        }
        at += 1;
    }
    false
}

fn py_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

fn guide_match_ends(text: &str) -> Vec<usize> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut ends = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        let matched = (|| {
            let mut at = index;
            for want in ['<', '!', '-', '-'] {
                if chars.get(at).map(|(_, c)| *c) != Some(want) {
                    return None;
                }
                at += 1;
            }
            while chars.get(at).is_some_and(|(_, c)| py_space(*c)) {
                at += 1;
            }
            for literal in ["agent-core", "pm-instructions"] {
                let mut probe = at;
                let mut ok = true;
                for want in literal.chars() {
                    match chars.get(probe) {
                        Some((_, c)) if c.eq_ignore_ascii_case(&want) => probe += 1,
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                }
                if !ok {
                    continue;
                }
                let boundary = match chars.get(probe) {
                    None => true,
                    Some((_, c)) => py_space(*c) || matches!(c, ':' | '>' | '-'),
                };
                if boundary {
                    return Some(probe);
                }
            }
            None
        })();
        match matched {
            Some(end) => {
                ends.push(end);
                index = if end > index { end } else { index + 1 };
            }
            None => index += 1,
        }
    }
    ends
}

fn starter(line: &str) -> Option<(String, String, bool)> {
    let rest = line.strip_prefix("<!-- ")?;
    let (kind, rest) = rest
        .strip_prefix("agent-core")
        .map(|rest| ("agent-core", rest))
        .or_else(|| {
            rest.strip_prefix("pm-instructions")
                .map(|rest| ("pm-instructions", rest))
        })?;
    let rest = rest.strip_prefix(": ")?;
    let (version, tail) = {
        let mut end = 0usize;
        for (at, c) in rest.char_indices() {
            let ok = c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-');
            if !ok {
                break;
            }
            end = at + c.len_utf8();
        }
        if end == 0
            || !rest[..end]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric())
        {
            return None;
        }
        (&rest[..end], &rest[end..])
    };
    match tail {
        " -->" => Some((kind.to_string(), version.to_string(), false)),
        " start -->" => Some((kind.to_string(), version.to_string(), true)),
        _ => None,
    }
}

fn rule_route(text: &str) -> Result<Option<&'static str>, String> {
    let ends = guide_match_ends(text);
    if ends.is_empty() {
        return Ok(None);
    }
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lines = rule_lines(body);
    let first = lines.first().map(|line| line.text.as_str()).unwrap_or("");
    let matched = starter(first);
    require(
        matched.is_some() && ends.len() == 2,
        "Incomplete or misplaced guide markers",
    )?;
    let Some((kind, version, start)) = matched else {
        return Err("Incomplete or misplaced guide markers".to_string());
    };
    let project = kind == "pm-instructions";
    let closing = format!("<!-- {kind}: {version} end -->");
    let found = lines.iter().skip(1).any(|line| line.text == closing);
    let last_ok = !project || lines.last().is_some_and(|line| line.text == closing);
    require(
        start == project && found && last_ok,
        "Mismatched guide markers",
    )?;
    Ok(Some(if project {
        "routed to Puppet Master guides"
    } else {
        "routed to local agent guides"
    }))
}

struct LineSlice {
    text: String,
    begin: usize,
    past: usize,
    eol: String,
}

fn rule_lines(data: &str) -> Vec<LineSlice> {
    let bytes = data.as_bytes();
    let mut lines = Vec::new();
    let mut at = 0usize;
    while at < bytes.len() {
        let mut probe = at;
        while probe < bytes.len() && bytes[probe] != b'\r' && bytes[probe] != b'\n' {
            probe += 1;
        }
        if probe >= bytes.len() {
            lines.push(LineSlice {
                text: data[at..].to_string(),
                begin: at,
                past: bytes.len(),
                eol: String::new(),
            });
            at = bytes.len();
        } else {
            let width = if bytes[probe] == b'\r' && bytes.get(probe + 1) == Some(&b'\n') {
                2
            } else {
                1
            };
            lines.push(LineSlice {
                text: data[at..probe].to_string(),
                begin: at,
                past: probe + width,
                eol: data[probe..probe + width].to_string(),
            });
            at = probe + width;
        }
    }
    lines
}

fn all_lines(data: &str) -> Vec<(String, usize, usize, String)> {
    rule_lines(data)
        .into_iter()
        .map(|line| (line.text, line.begin, line.past, line.eol))
        .collect()
}

fn rule_header(text: &str) -> Result<(String, String, String), String> {
    checked_str(text)?;
    let offset = if text.starts_with('\u{feff}') { 3 } else { 0 };
    let lines = all_lines(&text[offset..]);
    let first = lines.first();
    let eol = first
        .filter(|line| !line.3.is_empty())
        .map(|line| line.3.clone())
        .unwrap_or_else(|| "\n".to_string());
    if first.is_none() || first.is_some_and(|line| line.0.trim_end_matches([' ', '\t']) != "---") {
        return Ok((text[..offset].to_string(), text[offset..].to_string(), eol));
    }
    for line in lines.iter().skip(1) {
        let trimmed = line.0.trim_end_matches([' ', '\t']);
        if trimmed == "---" || trimmed == "..." {
            let position = offset + line.2;
            let header = text[..position].to_string();
            require(
                !reserved_search(&header, false),
                "Managed marker inside a YAML header",
            )?;
            return Ok((header, text[position..].to_string(), eol));
        }
    }
    Err("Unclosed YAML front matter".to_string())
}

fn normalize_eols(content: &str, eol: &str) -> String {
    let mut out = String::new();
    let mut rest = content;
    loop {
        let found = rest.char_indices().find(|(_, c)| *c == '\r' || *c == '\n');
        let Some((at, c)) = found else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..at]);
        out.push_str(eol);
        let width = if c == '\r' && rest[at..].starts_with("\r\n") {
            2
        } else {
            1
        };
        rest = &rest[at + width..];
    }
    out
}

fn rule_block(name: &str, content: &str, eol: &str) -> Result<String, String> {
    require(
        rule_start(name).is_some() && matches!(eol, "\n" | "\r" | "\r\n"),
        "Unknown slot or line ending",
    )?;
    require(
        !content.trim_matches([' ', '\t', '\r', '\n']).is_empty()
            && !content.contains("<!--")
            && !content.contains('\0'),
        "Invalid managed body",
    )?;
    let mut body = normalize_eols(content, eol);
    if !body.ends_with(eol) {
        body.push_str(eol);
    }
    Ok(format!(
        "{}{eol}{body}{}{eol}",
        rule_start(name).unwrap_or(""),
        rule_end(name)
    ))
}

type Slots = Vec<(String, String)>;

fn slot_get<'a>(slots: &'a Slots, name: &str) -> Option<&'a String> {
    slots
        .iter()
        .find(|(known, _)| known == name)
        .map(|(_, value)| value)
}

fn slot_set(slots: &mut Slots, name: &str, value: String) {
    if let Some(entry) = slots.iter_mut().find(|(known, _)| known == name) {
        entry.1 = value;
    } else {
        slots.push((name.to_string(), value));
    }
}

fn slots_equal(first: &Slots, second: &Slots) -> bool {
    first.len() == second.len()
        && first
            .iter()
            .all(|(name, value)| slot_get(second, name) == Some(value))
}

fn rule_section(slots: &Slots, eol: &str) -> Result<String, String> {
    if slots.is_empty() {
        return Ok(String::new());
    }
    require(
        slots.iter().all(|(name, _)| rule_start(name).is_some()),
        "Unknown slot",
    )?;
    let mut out = String::new();
    out.push_str(RULE_OPENING);
    out.push_str(eol);
    for (name, _) in RULE_STARTS {
        if let Some(value) = slot_get(slots, name) {
            out.push_str(value);
        }
    }
    out.push_str(RULE_CLOSING);
    out.push_str(eol);
    out.push_str(eol);
    Ok(out)
}

fn rule_split(text: &str) -> Result<(String, Slots, String, String), String> {
    let (header, remainder, header_eol) = rule_header(text)?;
    let mut slots: Slots = Vec::new();
    if !remainder.starts_with(RULE_OPENING) {
        require(
            !reserved_search(&remainder, true),
            "Stray agent-sections delimiter",
        )?;
        return Ok((header, slots, remainder, header_eol));
    }
    let lines = rule_lines(&remainder);
    let Some(opening) = lines.first() else {
        return Err("Damaged section opening".to_string());
    };
    let eol = opening.eol.clone();
    require(
        opening.text == RULE_OPENING && !eol.is_empty(),
        "Damaged section opening",
    )?;
    let mut index = 1usize;
    loop {
        let Some(line) = lines.get(index) else {
            return Err("Unclosed managed section".to_string());
        };
        require(line.eol == eol, "Damaged section line ending")?;
        if line.text == RULE_CLOSING {
            let mut past = line.past;
            require(
                !slots.is_empty() && remainder[past..].starts_with(&eol),
                "Damaged section closing",
            )?;
            past += eol.len();
            let suffix = remainder[past..].to_string();
            require(
                !reserved_search(&suffix, true),
                "Stray agent-sections delimiter",
            )?;
            require(
                rule_section(&slots, &eol)? == remainder[..past],
                "Managed section in the wrong order",
            )?;
            return Ok((header, slots, suffix, eol));
        }
        let name = RULE_STARTS
            .iter()
            .find(|(_, start)| *start == line.text)
            .map(|(name, _)| *name);
        require(
            name.is_some() && name.is_some_and(|n| slot_get(&slots, n).is_none()),
            "Unknown or duplicate managed slot",
        )?;
        let Some(name) = name else {
            return Err("Unknown or duplicate managed slot".to_string());
        };
        let begin = line.begin;
        let end_marker = rule_end(name);
        let mut nonblank = false;
        index += 1;
        let slot_end = loop {
            let Some(row) = lines.get(index) else {
                return Err("Incomplete managed slot".to_string());
            };
            require(row.eol == eol, "Damaged slot line ending")?;
            if row.text == end_marker {
                require(nonblank, "Empty managed body")?;
                break row.past;
            }
            require(
                !row.text.contains("<!--"),
                "Stray delimiter inside a managed slot",
            )?;
            nonblank |= !row.text.trim_matches([' ', '\t']).is_empty();
            index += 1;
        };
        slot_set(&mut slots, name, remainder[begin..slot_end].to_string());
        index += 1;
    }
}

fn rule_join(header: &str, slots: &Slots, suffix: &str, eol: &str) -> Result<String, String> {
    let mut header = header.to_string();
    if !slots.is_empty()
        && !header.is_empty()
        && header != "\u{feff}"
        && !header.ends_with('\n')
        && !header.ends_with('\r')
    {
        header.push_str(eol);
    }
    let result = format!("{header}{}{suffix}", rule_section(slots, eol)?);
    let parsed = rule_split(&result)?;
    require(
        parsed.0 == header && slots_equal(&parsed.1, slots) && parsed.2 == suffix,
        "Assembly did not preserve all file boundaries",
    )?;
    Ok(result)
}

fn rule_authorized(
    text: &str,
    prior: Option<&str>,
) -> Result<(String, Slots, String, String), String> {
    let (header, slots, suffix, eol) = rule_split(text)?;
    let (old_slots, old_suffix): (Slots, Option<String>) = match prior {
        None => (Vec::new(), None),
        Some(prior) => {
            let (_, old_slots, old_suffix, _) = rule_split(prior)?;
            (old_slots, Some(old_suffix))
        }
    };
    require(
        slots_equal(&slots, &old_slots),
        "Unowned or edited managed section. Check agent-rules history and recover",
    )?;
    let reserved_ok = !reserved_search(&suffix, false)
        || (!slots.is_empty() && old_suffix.as_deref() == Some(suffix.as_str()));
    require(
        reserved_ok,
        "Unverified legacy marker. Review the exact file and ranges with agent-rules adopt",
    )?;
    Ok((header, slots, suffix, eol))
}

fn rule_edit(
    text: &str,
    edits: &[(String, Option<String>)],
    prior: Option<&str>,
) -> Result<String, String> {
    require(
        !edits.is_empty() && edits.iter().all(|(name, _)| rule_start(name).is_some()),
        "Missing or unknown slot",
    )?;
    let (header, mut slots, suffix, eol) = rule_authorized(text, prior)?;
    for (name, body) in edits {
        match body {
            None => slots.retain(|(known, _)| known != name),
            Some(body) => {
                let block = rule_block(name, body, &eol)?;
                slot_set(&mut slots, name, block);
            }
        }
    }
    let new = rule_join(&header, &slots, &suffix, &eol)?;
    if slots.is_empty() && reserved_search(&suffix, false) {
        return Err("Removal would leave ambiguous examples. Review the legacy file".to_string());
    }
    Ok(new)
}

#[derive(Clone, Debug, PartialEq)]
enum Json {
    Null,
    Bool,
    Num,
    Text(Vec<u32>),
    List(Vec<Json>),
    Object(Vec<(Vec<u32>, Json)>),
}

struct JsonParser {
    chars: Vec<char>,
}

impl JsonParser {
    fn fail(&self, message: &str, pos: usize) -> String {
        let upto = &self.chars[..pos.min(self.chars.len())];
        let line = upto.iter().filter(|c| **c == '\n').count() + 1;
        let col = match upto.iter().rposition(|c| *c == '\n') {
            Some(at) => pos - at,
            None => pos + 1,
        };
        format!("{message}: line {line} column {col} (char {pos})")
    }

    fn peek(&self, at: usize) -> Option<char> {
        self.chars.get(at).copied()
    }

    fn skip_ws(&self, mut at: usize) -> usize {
        while self
            .peek(at)
            .is_some_and(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
        {
            at += 1;
        }
        at
    }

    fn parse(&self) -> Result<Json, String> {
        if self.peek(0) == Some('\u{feff}') {
            return Err(self.fail("Unexpected UTF-8 BOM (decode using utf-8-sig)", 0));
        }
        let (value, end) = self.value(self.skip_ws(0))?;
        let end = self.skip_ws(end);
        if end < self.chars.len() {
            return Err(self.fail("Extra data", end));
        }
        Ok(value)
    }

    fn value(&self, at: usize) -> Result<(Json, usize), String> {
        let Some(first) = self.peek(at) else {
            return Err(self.fail("Expecting value", at));
        };
        match first {
            '"' => {
                let (points, end) = self.string(at)?;
                Ok((Json::Text(points), end))
            }
            '{' => self.object(at),
            '[' => self.array(at),
            't' => self.literal(at, "true", Json::Bool),
            'f' => self.literal(at, "false", Json::Bool),
            'n' => self.literal(at, "null", Json::Null),
            'N' => self.literal(at, "NaN", Json::Num),
            'I' => self.literal(at, "Infinity", Json::Num),
            '-' => {
                if self.text_at(at, "-Infinity") {
                    Ok((Json::Num, at + 9))
                } else {
                    self.number(at)
                }
            }
            '0'..='9' => self.number(at),
            _ => Err(self.fail("Expecting value", at)),
        }
    }

    fn text_at(&self, at: usize, want: &str) -> bool {
        want.chars()
            .enumerate()
            .all(|(offset, c)| self.peek(at + offset) == Some(c))
    }

    fn literal(&self, at: usize, want: &str, value: Json) -> Result<(Json, usize), String> {
        if self.text_at(at, want) {
            Ok((value, at + want.chars().count()))
        } else {
            Err(self.fail("Expecting value", at))
        }
    }

    fn number(&self, at: usize) -> Result<(Json, usize), String> {
        let mut pos = at;
        if self.peek(pos) == Some('-') {
            pos += 1;
        }
        match self.peek(pos) {
            Some('0') => pos += 1,
            Some('1'..='9') => {
                while self.peek(pos).is_some_and(|c| c.is_numeric()) {
                    pos += 1;
                }
            }
            _ => return Err(self.fail("Expecting value", at)),
        }
        if self.peek(pos) == Some('.') && self.peek(pos + 1).is_some_and(|c| c.is_numeric()) {
            pos += 1;
            while self.peek(pos).is_some_and(|c| c.is_numeric()) {
                pos += 1;
            }
        }
        if matches!(self.peek(pos), Some('e' | 'E')) {
            let mut probe = pos + 1;
            if matches!(self.peek(probe), Some('+' | '-')) {
                probe += 1;
            }
            if self.peek(probe).is_some_and(|c| c.is_numeric()) {
                pos = probe;
                while self.peek(pos).is_some_and(|c| c.is_numeric()) {
                    pos += 1;
                }
            }
        }
        Ok((Json::Num, pos))
    }

    fn hex4(&self, at: usize) -> Option<u32> {
        let mut value = 0u32;
        for offset in 0..4 {
            let digit = self.peek(at + offset)?.to_digit(16)?;
            value = value * 16 + digit;
        }
        Some(value)
    }

    fn string(&self, at: usize) -> Result<(Vec<u32>, usize), String> {
        let mut points = Vec::new();
        let mut pos = at + 1;
        loop {
            let Some(c) = self.peek(pos) else {
                return Err(self.fail("Unterminated string starting at", at));
            };
            match c {
                '"' => return Ok((points, pos + 1)),
                '\\' => {
                    let Some(esc) = self.peek(pos + 1) else {
                        return Err(self.fail("Unterminated string starting at", at));
                    };
                    match esc {
                        '"' => points.push(0x22),
                        '\\' => points.push(0x5c),
                        '/' => points.push(0x2f),
                        'b' => points.push(0x08),
                        'f' => points.push(0x0c),
                        'n' => points.push(0x0a),
                        'r' => points.push(0x0d),
                        't' => points.push(0x09),
                        'u' => {
                            let Some(mut unit) = self.hex4(pos + 2) else {
                                return Err(self.fail("Invalid \\uXXXX escape", pos + 1));
                            };
                            let mut consumed = 6usize;
                            if (0xd800..=0xdbff).contains(&unit)
                                && self.peek(pos + 6) == Some('\\')
                                && self.peek(pos + 7) == Some('u')
                                && let Some(low) = self.hex4(pos + 8)
                                && (0xdc00..=0xdfff).contains(&low)
                            {
                                unit = 0x10000 + ((unit - 0xd800) << 10) + (low - 0xdc00);
                                consumed = 12;
                            }
                            points.push(unit);
                            pos += consumed;
                            continue;
                        }
                        _ => return Err(self.fail("Invalid \\escape", pos)),
                    }
                    pos += 2;
                }
                c if (c as u32) < 0x20 => {
                    return Err(self.fail("Invalid control character at", pos));
                }
                c => {
                    points.push(c as u32);
                    pos += 1;
                }
            }
        }
    }

    fn array(&self, at: usize) -> Result<(Json, usize), String> {
        let mut items = Vec::new();
        let mut pos = self.skip_ws(at + 1);
        if self.peek(pos) == Some(']') {
            return Ok((Json::List(items), pos + 1));
        }
        loop {
            let (value, end) = self.value(pos)?;
            items.push(value);
            pos = self.skip_ws(end);
            match self.peek(pos) {
                Some(',') => {
                    let comma = pos;
                    let next = self.skip_ws(pos + 1);
                    if self.peek(next) == Some(']') {
                        return Err(self.fail("Illegal trailing comma before end of array", comma));
                    }
                    pos = next;
                }
                Some(']') => return Ok((Json::List(items), pos + 1)),
                _ => return Err(self.fail("Expecting ',' delimiter", pos)),
            }
        }
    }

    fn object(&self, at: usize) -> Result<(Json, usize), String> {
        let mut pairs = Vec::new();
        let mut pos = self.skip_ws(at + 1);
        if self.peek(pos) == Some('}') {
            return Ok((Json::Object(pairs), pos + 1));
        }
        loop {
            if self.peek(pos) != Some('"') {
                return Err(self.fail("Expecting property name enclosed in double quotes", pos));
            }
            let (key, end) = self.string(pos)?;
            pos = self.skip_ws(end);
            if self.peek(pos) != Some(':') {
                return Err(self.fail("Expecting ':' delimiter", pos));
            }
            pos = self.skip_ws(pos + 1);
            let (value, end) = self.value(pos)?;
            pairs.push((key, value));
            pos = self.skip_ws(end);
            match self.peek(pos) {
                Some(',') => {
                    let comma = pos;
                    let next = self.skip_ws(pos + 1);
                    if self.peek(next) == Some('}') {
                        return Err(self.fail("Illegal trailing comma before end of object", comma));
                    }
                    pos = next;
                }
                Some('}') => return Ok((Json::Object(pairs), pos + 1)),
                _ => return Err(self.fail("Expecting ',' delimiter", pos)),
            }
        }
    }
}

fn json_escape(points: &[u32], out: &mut Vec<u32>) {
    out.push(0x22);
    for point in points {
        match point {
            0x22 => out.extend([0x5c, 0x22]),
            0x5c => out.extend([0x5c, 0x5c]),
            0x0a => out.extend([0x5c, u32::from('n')]),
            0x0d => out.extend([0x5c, u32::from('r')]),
            0x09 => out.extend([0x5c, u32::from('t')]),
            0x08 => out.extend([0x5c, u32::from('b')]),
            0x0c => out.extend([0x5c, u32::from('f')]),
            0x00..=0x1f => {
                out.push(0x5c);
                out.push(u32::from('u'));
                for digit in format!("{point:04x}").chars() {
                    out.push(digit as u32);
                }
            }
            other => out.push(*other),
        }
    }
    out.push(0x22);
}

fn str_points(text: &str) -> Vec<u32> {
    text.chars().map(|c| c as u32).collect()
}

#[derive(Clone, Debug, PartialEq)]
struct Row {
    name: Vec<u32>,
    before: Option<String>,
    after: Option<String>,
}

fn is_sep(point: u32) -> bool {
    if cfg!(windows) {
        point == u32::from('/') || point == u32::from('\\')
    } else {
        point == u32::from('/')
    }
}

fn split_parts(points: &[u32]) -> Vec<Vec<u32>> {
    let mut parts = Vec::new();
    let mut current = Vec::new();
    for point in points {
        if is_sep(*point) {
            parts.push(std::mem::take(&mut current));
        } else {
            current.push(*point);
        }
    }
    parts.push(current);
    parts
}

fn pure_is_absolute(points: &[u32]) -> bool {
    if cfg!(windows) {
        if points.len() >= 2 && is_sep(points[0]) && is_sep(points[1]) {
            let parts = split_parts(points);
            let named: Vec<&Vec<u32>> = parts.iter().filter(|part| !part.is_empty()).collect();
            return named.len() >= 2;
        }
        points.len() >= 3
            && char::from_u32(points[0]).is_some_and(|c| c.is_ascii_alphabetic())
            && points[1] == u32::from(':')
            && is_sep(points[2])
    } else {
        points.first() == Some(&u32::from('/'))
    }
}

fn pure_normalized(points: &[u32]) -> Vec<u32> {
    if cfg!(windows) {
        let sep = u32::from('\\');
        let unc = points.len() >= 2 && is_sep(points[0]) && is_sep(points[1]);
        let parts = split_parts(points);
        let mut named: Vec<Vec<u32>> = parts
            .into_iter()
            .filter(|part| !part.is_empty() && part.as_slice() != [u32::from('.')])
            .collect();
        if unc {
            let mut out = vec![sep, sep];
            for (index, part) in named.into_iter().enumerate() {
                if index > 0 {
                    out.push(sep);
                }
                out.extend(part);
            }
            return out;
        }
        if named.is_empty() {
            return vec![u32::from('.')];
        }
        let mut out = Vec::new();
        let rooted = !named.is_empty()
            && named[0].len() == 2
            && named[0][1] == u32::from(':')
            && points.get(2).is_some_and(|p| is_sep(*p));
        let root_only = rooted && named.len() == 1;
        for (index, part) in named.drain(..).enumerate() {
            if index > 0 {
                out.push(sep);
            }
            out.extend(part);
            if index == 0 && root_only {
                out.push(sep);
            }
        }
        if out.last() == Some(&sep) && !rooted {
            out.pop();
        }
        out
    } else {
        let sep = u32::from('/');
        let double = points.len() >= 2
            && points[0] == sep
            && points[1] == sep
            && points.get(2) != Some(&sep);
        let absolute = points.first() == Some(&sep);
        let parts: Vec<Vec<u32>> = split_parts(points)
            .into_iter()
            .filter(|part| !part.is_empty() && part.as_slice() != [u32::from('.')])
            .collect();
        let mut out = Vec::new();
        if double {
            out.extend([sep, sep]);
        } else if absolute {
            out.push(sep);
        }
        for (index, part) in parts.into_iter().enumerate() {
            if index > 0 {
                out.push(sep);
            }
            out.extend(part);
        }
        if out.is_empty() {
            return vec![u32::from('.')];
        }
        out
    }
}

fn pure_parts(points: &[u32]) -> Vec<Vec<u32>> {
    split_parts(points)
        .into_iter()
        .filter(|part| !part.is_empty() && part.as_slice() != [u32::from('.')])
        .collect()
}

fn seen_key(points: &[u32]) -> Vec<u32> {
    if cfg!(windows) {
        points_text(points)
            .replace('/', "\\")
            .to_lowercase()
            .chars()
            .map(|c| c as u32)
            .collect()
    } else {
        points.to_vec()
    }
}

fn rows_from_json(value: &Json) -> Result<Vec<Row>, String> {
    let Json::List(items) = value else {
        return Err("Empty transaction".to_string());
    };
    require(!items.is_empty(), "Empty transaction")?;
    let mut seen: HashSet<Vec<u32>> = HashSet::new();
    let mut rows = Vec::new();
    for item in items {
        let Json::List(triple) = item else {
            return Err("Malformed transaction member".to_string());
        };
        require(triple.len() == 3, "Malformed transaction member")?;
        let (Some(name_json), Some(before_json), Some(after_json)) =
            (triple.first(), triple.get(1), triple.get(2))
        else {
            return Err("Malformed transaction member".to_string());
        };
        let Json::Text(name) = name_json else {
            return Err("Malformed member name".to_string());
        };
        require(!name.contains(&0), "Malformed member name")?;
        let key = seen_key(name);
        require(
            pure_is_absolute(name)
                && pure_normalized(name) == *name
                && !pure_parts(name)
                    .iter()
                    .any(|part| part.as_slice() == [u32::from('.'), u32::from('.')])
                && !seen.contains(&key),
            "Duplicate or ambiguous member",
        )?;
        seen.insert(key);
        let convert = |part: &Json| -> Result<Option<String>, String> {
            match part {
                Json::Null => Ok(None),
                Json::Text(points) => {
                    let text = points_to_string(points)?;
                    checked_str(&text)?;
                    Ok(Some(text))
                }
                _ => Err("Expected exact backup text or absence".to_string()),
            }
        };
        let before = convert(before_json)?;
        let after = convert(after_json)?;
        require(before != after, "Empty change in transaction")?;
        rows.push(Row {
            name: name.clone(),
            before,
            after,
        });
    }
    Ok(rows)
}

fn check_rows(rows: &[Row]) -> Result<(), String> {
    require(!rows.is_empty(), "Empty transaction")?;
    let mut seen: HashSet<Vec<u32>> = HashSet::new();
    for row in rows {
        require(!row.name.contains(&0), "Malformed member name")?;
        let key = seen_key(&row.name);
        require(
            pure_is_absolute(&row.name)
                && pure_normalized(&row.name) == row.name
                && !pure_parts(&row.name)
                    .iter()
                    .any(|part| part.as_slice() == [u32::from('.'), u32::from('.')])
                && !seen.contains(&key),
            "Duplicate or ambiguous member",
        )?;
        seen.insert(key);
        for text in [&row.before, &row.after].into_iter().flatten() {
            checked_str(text)?;
        }
        require(row.before != row.after, "Empty change in transaction")?;
    }
    Ok(())
}

fn decode_record(payload: &[u8]) -> Result<(String, Vec<Row>), String> {
    decode_record_mode(payload, false)
}

fn decode_replay_record(payload: &[u8]) -> Result<(String, Vec<Row>), String> {
    decode_record_mode(payload, true)
}

fn decode_record_mode(payload: &[u8], replay: bool) -> Result<(String, Vec<Row>), String> {
    let text = checked_text(payload)?;
    let parser = JsonParser {
        chars: text.chars().collect(),
    };
    let value = parser.parse()?;
    let Json::List(items) = &value else {
        return Err("Unknown history format".to_string());
    };
    require(items.len() == 3, "Unknown history format")?;
    let version_ok =
        matches!(items.first(), Some(Json::Text(points)) if *points == str_points(RULE_VERSION));
    let verb = match items.get(1) {
        Some(Json::Text(points)) => points_to_string(points).unwrap_or_default(),
        _ => String::new(),
    };
    let known = RULE_VERBS.contains(&verb.as_str()) || (replay && verb == RULE_MIRROR);
    require(version_ok && known, "Unknown history format")?;
    let Some(rows_json) = items.get(2) else {
        return Err("Unknown history format".to_string());
    };
    Ok((verb, rows_from_json(rows_json)?))
}

fn record_payload(command: &str, rows: &[Row]) -> Result<Vec<u8>, String> {
    let mut out: Vec<u32> = Vec::new();
    out.push(u32::from('['));
    json_escape(&str_points(RULE_VERSION), &mut out);
    out.push(u32::from(','));
    json_escape(&str_points(command), &mut out);
    out.push(u32::from(','));
    out.push(u32::from('['));
    for (index, row) in rows.iter().enumerate() {
        if index > 0 {
            out.push(u32::from(','));
        }
        out.push(u32::from('['));
        json_escape(&row.name, &mut out);
        out.push(u32::from(','));
        match &row.before {
            None => out.extend(str_points("null")),
            Some(text) => json_escape(&str_points(text), &mut out),
        }
        out.push(u32::from(','));
        match &row.after {
            None => out.extend(str_points("null")),
            Some(text) => json_escape(&str_points(text), &mut out),
        }
        out.push(u32::from(']'));
    }
    out.push(u32::from(']'));
    out.push(u32::from(']'));
    out.push(u32::from('\n'));
    let text = points_to_string(&out)?;
    Ok(text.into_bytes())
}

fn inverse_rows(rows: &[Row]) -> Vec<Row> {
    rows.iter()
        .map(|row| Row {
            name: row.name.clone(),
            before: row.after.clone(),
            after: row.before.clone(),
        })
        .collect()
}

fn install_check(
    before: Option<&str>,
    after: Option<&str>,
    prior: Option<&str>,
) -> Result<(), String> {
    let Some(after) = after else {
        return Err("Only undo can remove a profile".to_string());
    };
    let (header, _, suffix, eol) = rule_authorized(before.unwrap_or(""), prior)?;
    let (_, slots, _, _) = rule_split(after)?;
    require(
        rule_join(&header, &slots, &suffix, &eol)? == after,
        "Unmanaged bytes changed",
    )
}

fn rule_direct(path: &Path) -> Result<(), String> {
    require(
        path.is_absolute() && !has_parent_component(path),
        "Use an absolute profile destination",
    )?;
    require(
        py_path_eq(&py_resolve(path), path),
        format!("Profile destination changed at {}", path_text(path)),
    )?;
    let mut parts = vec![path.to_path_buf()];
    let mut cursor = path.to_path_buf();
    while let Some(parent) = cursor.parent().map(Path::to_path_buf) {
        if parent == cursor {
            break;
        }
        parts.push(parent.clone());
        cursor = parent;
    }
    for part in parts {
        match std::fs::symlink_metadata(&part) {
            Ok(meta) => require(
                !is_link_meta(&meta),
                format!("Expected a direct location at {}", path_text(&part)),
            )?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(io_string(error)),
        }
    }
    Ok(())
}

fn private_windows(path: &Path, directory: bool, _meta: &std::fs::Metadata) -> Result<(), String> {
    #[cfg(windows)]
    {
        if directory {
            aac_files::windows_acl::admit_private_directory_path(path).map_err(|_| {
                format!(
                    "History must be private to its owner at {}",
                    path_text(path)
                )
            })
        } else {
            let policy = aac_files::read::ReadPolicy::capped(u64::MAX)
                .mode(aac_files::read::Mode::OwnerOnly);
            match aac_files::read::open(path, &policy) {
                Ok(_) => Ok(()),
                Err(_) => Err(format!(
                    "History must be private to its owner at {}",
                    path_text(path)
                )),
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (path, directory, _meta);
        Ok(())
    }
}

fn rule_private(path: &Path, directory: bool) -> Result<Pin, String> {
    let meta = std::fs::symlink_metadata(path).map_err(io_string)?;
    let unverified = format!("Unverified history item at {}", path_text(path));
    let expected = if directory {
        meta.is_dir()
    } else {
        meta.is_file()
    };
    require(expected && !is_link_meta(&meta), unverified.clone())?;
    let pin = meta_pin(path, &meta)?;
    require(pin.1 != 0 && (directory || pin.2 == 1), unverified)?;
    if cfg!(windows) {
        private_windows(path, directory, &meta)?;
    } else {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            require(
                meta.uid() == aac_files::path::uid() && meta.mode() & 0o077 == 0,
                format!(
                    "History must be private to its owner at {}",
                    path_text(path)
                ),
            )?;
        }
    }
    Ok(pin)
}

fn private_id(path: &Path) -> Result<(u64, u64), String> {
    let pin = rule_private(path, true)?;
    Ok((pin.0, pin.1))
}

fn sync_folder(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        let file = std::fs::File::open(path).map_err(io_string)?;
        file.sync_all().map_err(io_string)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

fn profile_state(path: &Path) -> Result<Option<Pin>, String> {
    rule_direct(path)?;
    let Some(meta) = lstat(path)? else {
        return Ok(None);
    };
    require(
        meta.is_file() && !is_link_meta(&meta),
        format!("Use a regular profile at {}", path_text(path)),
    )?;
    let pin = meta_pin(path, &meta)?;
    require(
        pin.1 != 0 && pin.2 >= 1,
        format!("Use a regular profile at {}", path_text(path)),
    )?;
    Ok(Some(pin))
}

fn opened_key(file: &std::fs::File) -> Result<(u64, u64, u32), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = file.metadata().map_err(io_string)?;
        Ok((
            meta.dev(),
            meta.ino(),
            u32::try_from(meta.nlink()).unwrap_or(u32::MAX),
        ))
    }
    #[cfg(windows)]
    {
        let (volume, index, links) = aac_files::opened_identity(file).map_err(io_string)?;
        Ok((volume, index, pin_links(links)?))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = file;
        Ok((0, 0, 1))
    }
}

fn bound(path: &Path, file: &std::fs::File, expected: Pin) -> Result<(), String> {
    let current = profile_state(path)?;
    let (opened_volume, opened_index, opened_links) = opened_key(file)?;
    let ok = current.is_some_and(|pin| {
        pin == expected && pin.0 == opened_volume && pin.1 == opened_index && pin.2 == opened_links
    });
    require(ok, format!("Opened file differs at {}", path_text(path)))
}

fn snapshot(path: &Path) -> Result<(Option<Pin>, Option<Vec<u8>>), String> {
    let Some(pin) = profile_state(path)? else {
        return Ok((None, None));
    };
    let mut file = std::fs::File::open(path).map_err(io_string)?;
    bound(path, &file, pin)?;
    let mut data = Vec::new();
    file.read_to_end(&mut data).map_err(io_string)?;
    bound(path, &file, pin)?;
    Ok((Some(pin), Some(data)))
}

fn make_directory(path: &Path) -> Result<(u64, u64), String> {
    make_directory_mode(path, 0o700)?;
    sync_folder(path.parent().unwrap_or(path))?;
    private_id(path)
}

fn make_directory_mode(path: &Path, mode: u32) -> Result<(), String> {
    #[cfg(unix)]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(not(unix))]
    let builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(mode);
    }
    #[cfg(not(unix))]
    let _ = mode;
    builder.create(path).map_err(io_string)
}

fn make_parents(path: &Path, leaf_mode: u32) -> Result<(), String> {
    let mut missing = Vec::new();
    let mut cursor = path.to_path_buf();
    while !lexists(&cursor) {
        missing.push(cursor.clone());
        let Some(parent) = cursor.parent().map(Path::to_path_buf) else {
            break;
        };
        if parent == cursor {
            break;
        }
        cursor = parent;
    }
    let last = missing.len().saturating_sub(1);
    for (index, dir) in missing.iter().rev().enumerate() {
        let mode = if index == last { leaf_mode } else { 0o777 };
        match make_directory_mode(dir, mode) {
            Ok(()) => {}
            Err(error) => {
                if lexists(dir) {
                    continue;
                }
                return Err(error);
            }
        }
    }
    Ok(())
}

fn private_read(path: &Path) -> Result<Vec<u8>, String> {
    rule_direct(path)?;
    let meta = rule_private(path, false)?;
    let (pin, data) = snapshot(path)?;
    require(
        pin == Some(meta) && rule_private(path, false)? == meta,
        "History changed while reading",
    )?;
    data.ok_or_else(|| "History changed while reading".to_string())
}

fn private_write(path: &Path, data: &[u8]) -> Result<(), String> {
    rule_direct(path)?;
    let parent = path.parent().unwrap_or(path);
    rule_private(parent, true)?;
    #[cfg(windows)]
    let (mut file, created_pin) = {
        let created = aac_files::windows_acl::create_owner_only(path).map_err(io_string)?;
        let state = std::fs::symlink_metadata(path).map_err(io_string)?;
        let created_pin = pin_opened(&created, &state)?;
        drop(created);
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .map_err(io_string)?;
        (file, created_pin)
    };
    #[cfg(not(windows))]
    let mut file = {
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path).map_err(io_string)?
    };
    let meta = {
        #[cfg(windows)]
        {
            let state = std::fs::symlink_metadata(path).map_err(io_string)?;
            let pin = pin_opened(&file, &state)?;
            require(
                pin == created_pin,
                format!("Opened file differs at {}", path_text(path)),
            )?;
            pin
        }
        #[cfg(not(windows))]
        {
            rule_private(path, false)?
        }
    };
    let written = (|| -> Result<(), String> {
        bound(path, &file, meta)?;
        file.write_all(data).map_err(io_string)?;
        file.flush().map_err(io_string)?;
        file.sync_all().map_err(io_string)?;
        bound(path, &file, meta)
    })();
    drop(file);
    written?;
    sync_folder(parent)?;
    require(private_read(path)? == data, "Incomplete history copy")
}

fn random_token() -> Result<Vec<u8>, String> {
    let nonce = aac_files::profile_writes::random_hex(32).map_err(io_string)?;
    Ok(format!("rule-guard-v1 {nonce}\n").into_bytes())
}

fn valid_writer_token(value: &[u8]) -> bool {
    value.len() == 79
        && value.starts_with(b"rule-guard-v1 ")
        && value.ends_with(b"\n")
        && value[14..78]
            .iter()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

#[cfg(unix)]
fn prove_process_lock(path: &Path) -> Result<(), String> {
    let competing = aac_files::open_no_follow_read_write(path, false).map_err(io_string)?;
    match aac_files::FileLease::try_hold(competing) {
        Ok(_) => Err("Process lock cannot be confirmed on this volume".to_string()),
        Err((_, error))
            if matches!(
                error.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::PermissionDenied
            ) =>
        {
            Ok(())
        }
        Err((_, error)) => Err(io_string(error)),
    }
}

struct OwnerClaim {
    pin: Pin,
    token: Vec<u8>,
    #[cfg(unix)]
    file: std::fs::File,
    #[cfg(unix)]
    _lease: aac_files::FileLease,
    #[cfg(windows)]
    lease: Option<aac_files::windows_acl::DirectoryClaim>,
}

impl OwnerClaim {
    #[cfg(unix)]
    fn acquire(directory: &Path, new: bool, token: Vec<u8>) -> Result<Self, String> {
        let marker = directory.join(RULE_WRITER);
        if !new {
            rule_private(&marker, false)?;
        }
        let file = aac_files::open_no_follow_read_write(&marker, new).map_err(io_string)?;
        let mut validation = file.try_clone().map_err(io_string)?;
        let pin = rule_private(&marker, false)?;
        bound(&marker, &file, pin)?;
        let lease = aac_files::FileLease::try_hold(file).map_err(|(_, error)| io_string(error))?;
        prove_process_lock(&marker)?;
        if new {
            bound(&marker, &validation, pin)?;
            validation.write_all(&token).map_err(io_string)?;
            validation.flush().map_err(io_string)?;
            validation.sync_all().map_err(io_string)?;
            bound(&marker, &validation, pin)?;
            sync_folder(directory)?;
        }
        let token = if new { token } else { private_read(&marker)? };
        require(valid_writer_token(&token), "Unknown interrupted writer")?;
        let owner = Self {
            pin,
            token,
            file: validation,
            _lease: lease,
        };
        owner.validate(directory)?;
        Ok(owner)
    }

    #[cfg(windows)]
    fn acquire(directory: &Path, new: bool, token: Vec<u8>) -> Result<Self, String> {
        let marker = directory.join(RULE_WRITER);
        if !new {
            rule_private(&marker, false)?;
        }
        let lease =
            aac_files::windows_acl::DirectoryClaim::acquire(directory).map_err(io_string)?;
        rule_private(directory, true)?;
        lease.check(directory).map_err(io_string)?;
        if new {
            private_write(&marker, &token)?;
        }
        let pin = rule_private(&marker, false)?;
        let token = if new { token } else { private_read(&marker)? };
        require(valid_writer_token(&token), "Unknown interrupted writer")?;
        let owner = Self {
            pin,
            token,
            lease: Some(lease),
        };
        owner.validate(directory)?;
        Ok(owner)
    }

    #[cfg(windows)]
    fn release_lease(&mut self) {
        self.lease = None;
    }

    fn validate(&self, folder: &Path) -> Result<(), String> {
        let path = folder.join(RULE_WRITER);
        #[cfg(unix)]
        bound(&path, &self.file, self.pin)?;
        #[cfg(windows)]
        {
            rule_private(folder, true)?;
            if let Some(lease) = &self.lease {
                lease.check(folder).map_err(io_string)?;
            }
        }
        require(
            rule_private(&path, false)? == self.pin && private_read(&path)? == self.token,
            "The writer marker changed",
        )
    }

    #[cfg(windows)]
    fn rename_directory(&self, source: &Path, destination: &Path) -> Result<(), String> {
        let lease = self
            .lease
            .as_ref()
            .ok_or_else(|| "The writer directory claim is closed".to_string())?;
        lease.rename(source, destination).map_err(io_string)
    }
}

struct WriterGuard {
    root: PathBuf,
    lock: PathBuf,
    stage: PathBuf,
    root_id: (u64, u64),
    directory_id: (u64, u64),
    owner: OwnerClaim,
    retired: bool,
}

impl WriterGuard {
    fn claim(root: &Path) -> Result<Self, String> {
        rule_direct(root)?;
        let root_id = private_id(root)?;
        let nonce = aac_files::profile_writes::random_hex(24).map_err(io_string)?;
        let stage = root.with_file_name(format!(".agent-rules-slot-{nonce}"));
        let directory_id = make_directory(&stage)?;
        let token = random_token()?;
        let owner = match OwnerClaim::acquire(&stage, true, token) {
            Ok(owner) => owner,
            Err(error) => {
                let _ = discard_empty_stage(root, root_id, &stage, directory_id);
                return Err(error);
            }
        };
        let lock = root.join(RULE_LOCK);
        let guard = Self {
            root: root.to_path_buf(),
            lock,
            stage,
            root_id,
            directory_id,
            owner,
            retired: false,
        };
        if let Err(error) = guard.move_directory(&guard.stage.clone(), &guard.lock.clone(), true) {
            #[cfg(windows)]
            let mut guard = guard;
            #[cfg(windows)]
            guard.owner.release_lease();
            let cleanup = guard.discard_owned_stage();
            return Err(cleanup.err().unwrap_or(error));
        }
        guard.held()?;
        Ok(guard)
    }

    fn verify_location(&self, directory: &Path) -> Result<(), String> {
        rule_direct(directory)?;
        require(
            private_id(&self.root)? == self.root_id && private_id(directory)? == self.directory_id,
            "The writer directory moved",
        )
    }

    fn inspect(&self, directory: &Path) -> Result<(), String> {
        self.verify_location(directory)?;
        self.owner.validate(directory)
    }

    fn held(&self) -> Result<(), String> {
        self.inspect(&self.lock)
    }

    fn marker_only(&self, directory: &Path) -> Result<(), String> {
        let names = member_names(directory)?;
        require(
            names.len() == 1 && names.iter().any(|name| name == RULE_WRITER),
            "Inspect interrupted staging before another write",
        )
    }

    fn move_directory(
        &self,
        source: &Path,
        destination: &Path,
        marker_only: bool,
    ) -> Result<(), String> {
        self.inspect(source)?;
        if marker_only {
            self.marker_only(source)?;
        }
        #[cfg(unix)]
        aac_files::rename_no_replace(source, destination).map_err(io_string)?;
        #[cfg(windows)]
        self.owner.rename_directory(source, destination)?;
        #[cfg(not(any(unix, windows)))]
        return Err("Exclusive publication is not verified on this platform".to_string());
        sync_folder(destination.parent().unwrap_or(destination))?;
        sync_folder(source.parent().unwrap_or(source))?;
        self.inspect(destination)
    }

    fn discard_owned_stage(&self) -> Result<(), String> {
        self.verify_location(&self.stage)?;
        let marker = self.stage.join(RULE_WRITER);
        let names = member_names(&self.stage)?;
        require(
            names.len() == 1 && names.iter().any(|name| name == RULE_WRITER),
            "Unexpected staging contents",
        )?;
        require(
            private_read(&marker)? == self.owner.token,
            "Unexpected staging contents",
        )?;
        self.owner.validate(&self.stage)?;
        std::fs::remove_file(&marker).map_err(io_string)?;
        std::fs::remove_dir(&self.stage).map_err(io_string)?;
        sync_folder(self.stage.parent().unwrap_or(&self.stage))
    }

    fn retire(&mut self) -> Result<(), String> {
        if self.retired {
            return Ok(());
        }
        self.move_directory(&self.lock.clone(), &self.stage.clone(), true)?;
        #[cfg(windows)]
        self.owner.release_lease();
        self.discard_owned_stage()?;
        self.retired = true;
        Ok(())
    }
}

impl Drop for WriterGuard {
    fn drop(&mut self) {
        if self.retired {
            return;
        }
        if self
            .move_directory(&self.lock.clone(), &self.stage.clone(), true)
            .is_ok()
        {
            #[cfg(windows)]
            self.owner.release_lease();
            let _ = self.discard_owned_stage();
        }
    }
}

fn discard_empty_stage(
    root: &Path,
    root_id: (u64, u64),
    stage: &Path,
    directory_id: (u64, u64),
) -> Result<(), String> {
    rule_direct(stage)?;
    require(
        private_id(root)? == root_id && private_id(stage)? == directory_id,
        "The writer directory moved",
    )?;
    require(
        member_names(stage)?.is_empty(),
        "Unexpected staging contents",
    )?;
    std::fs::remove_dir(stage).map_err(io_string)?;
    sync_folder(stage.parent().unwrap_or(stage))
}

struct History {
    home: PathBuf,
    root: PathBuf,
    head: u64,
    installed: HashMap<Vec<u32>, Option<String>>,
    active: Vec<(String, Vec<Row>)>,
    pins: Vec<(String, String)>,
    pending: Option<(PathBuf, Vec<u8>, Vec<Row>)>,
}

type Held<'a> = &'a dyn Fn() -> Result<(), String>;

impl History {
    fn load(home: &Path, held: Option<Held<'_>>, pending: bool) -> Result<History, String> {
        let home_resolved = py_resolve(home);
        let mut history = History {
            home: home_resolved.clone(),
            root: home_resolved.join(RULE_HISTORY),
            head: 0,
            installed: HashMap::new(),
            active: Vec::new(),
            pins: Vec::new(),
            pending: None,
        };
        rule_direct(&history.root)?;
        let Some(root_meta) = lstat(&history.root)? else {
            require(held.is_none(), "Missing history")?;
            return Ok(history);
        };
        let _ = root_meta;
        let identity = private_id(&history.root)?;
        let mut children = read_sorted(&history.root)?;
        let lock = history.root.join(RULE_LOCK);
        if let Some(held) = held {
            held()?;
            children.retain(|child| !py_path_eq(child, &lock));
        } else {
            require(
                !children.iter().any(|child| py_path_eq(child, &lock)),
                "Another profile writer holds the lock",
            )?;
        }
        let total = children.len();
        for (position, child) in children.iter().enumerate() {
            history.head += 1;
            let expected = format!("{:020}", history.head);
            require(
                child
                    .file_name()
                    .is_some_and(|name| name == expected.as_str()),
                "Rules history busy, interrupted or out of sequence",
            )?;
            rule_private(child, true)?;
            let members = member_names(child)?;
            require(
                members.iter().any(|name| name == RULE_BACKUP),
                "Missing backup. Check agent-rules recover",
            )?;
            let payload = private_read(&child.join(RULE_BACKUP))?;
            let (command, rows) = decode_replay_record(&payload)?;
            let only_backup = members.len() == 1;
            if only_backup && pending && position + 1 == total {
                if command == RULE_MIRROR {
                    history.check_mirror(&rows)?;
                } else {
                    match command.as_str() {
                        "undo" => require(
                            history
                                .active
                                .last()
                                .is_some_and(|(_, last)| rows == inverse_rows(last)),
                            "Unexpected pending undo",
                        )?,
                        "install" => {
                            for row in &rows {
                                let prior = history
                                    .installed
                                    .get(&seen_key(&row.name))
                                    .cloned()
                                    .flatten();
                                install_check(
                                    row.before.as_deref(),
                                    row.after.as_deref(),
                                    prior.as_deref(),
                                )?;
                            }
                        }
                        _ => {
                            for row in &rows {
                                let valid = match (&row.before, &row.after) {
                                    (Some(before), Some(after)) => {
                                        rule_split(before).is_ok_and(|split| split.1.is_empty())
                                            && rule_split(after)
                                                .is_ok_and(|split| !split.1.is_empty())
                                    }
                                    _ => false,
                                };
                                if !valid {
                                    match (&row.before, &row.after) {
                                        (Some(before), Some(after)) => {
                                            require(
                                                rule_split(before)?.1.is_empty()
                                                    && !rule_split(after)?.1.is_empty(),
                                                "Invalid pending adoption",
                                            )?;
                                        }
                                        _ => {
                                            return Err("Invalid pending adoption".to_string());
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                history.pending = Some((child.clone(), payload, rows));
                continue;
            }
            let signs: Vec<String> = members
                .iter()
                .filter(|name| name.as_str() != RULE_BACKUP)
                .cloned()
                .collect();
            require(
                signs.len() == 1
                    && matches!(
                        signs.first().map(String::as_str),
                        Some("done" | "cancelled")
                    ),
                "Incomplete history. Check agent-rules recover",
            )?;
            let status = signs.first().cloned().unwrap_or_default();
            require(
                private_read(&child.join(&status))? == payload,
                "History receipts disagree",
            )?;
            let digest = aac_core::sha256_hex(&payload);
            history.pins.push((digest.clone(), status.clone()));
            if status == RULE_CANCELLED {
                if command == RULE_MIRROR {
                    history.check_mirror(&rows)?;
                }
                continue;
            }
            if command == "undo" {
                require(
                    history
                        .active
                        .last()
                        .is_some_and(|(_, last)| inverse_rows(last) == rows),
                    "Undo history mismatch",
                )?;
                history.active.pop();
            } else {
                if command == RULE_MIRROR {
                    history.check_mirror(&rows)?;
                } else {
                    for row in &rows {
                        require(row.after.is_some(), "Only undo may remove a profile")?;
                        if command == "install" {
                            let prior = history
                                .installed
                                .get(&seen_key(&row.name))
                                .cloned()
                                .flatten();
                            install_check(
                                row.before.as_deref(),
                                row.after.as_deref(),
                                prior.as_deref(),
                            )?;
                        } else {
                            let valid = match (&row.before, &row.after) {
                                (Some(before), Some(after)) => {
                                    rule_split(before)?.1.is_empty()
                                        && !rule_split(after)?.1.is_empty()
                                }
                                _ => false,
                            };
                            require(valid, "Malformed adoption record")?;
                        }
                    }
                }
                history.active.push((digest, rows.clone()));
            }
            for row in &rows {
                history
                    .installed
                    .insert(seen_key(&row.name), row.after.clone());
            }
        }
        require(private_id(&history.root)? == identity, "History root moved")?;
        if let Some(held) = held {
            held()?;
        }
        Ok(history)
    }

    fn check_mirror(&self, rows: &[Row]) -> Result<(), String> {
        let source = self.home.join(".claude-t3").join("CLAUDE.md");
        let target = self.home.join(".codex-t3").join("AGENTS.override.md");
        let Some(text) = self.prior(&source) else {
            return Err("The T3 source must have a prior approved T3 section".to_string());
        };
        let (_, slots, _, _) = rule_split(&text)?;
        require(
            slot_get(&slots, "t3-rules").is_some(),
            "The T3 source must have a prior approved T3 section",
        )?;
        require(
            self.prior(&target).is_none(),
            "Restore the previously recorded mirror",
        )?;
        let expected = Row {
            name: path_points(&target),
            before: None,
            after: Some(text),
        };
        require(
            rows.len() == 1 && rows.first() == Some(&expected),
            "Only the absent Codex mirror may receive the full approved T3 source",
        )
    }

    fn prior(&self, path: &Path) -> Option<String> {
        self.installed
            .get(&seen_key(&path_points(path)))
            .cloned()
            .flatten()
    }

    fn check(&self, held: Held<'_>, pending: bool) -> Result<(), String> {
        let reread = History::load(&self.home, Some(held), pending)?;
        let pending_eq = match (&self.pending, &reread.pending) {
            (None, None) => true,
            (Some((first, first_bytes, first_rows)), Some((second, second_bytes, second_rows))) => {
                py_path_eq(first, second)
                    && first_bytes == second_bytes
                    && first_rows == second_rows
            }
            _ => false,
        };
        require(
            self.pins == reread.pins && pending_eq,
            "History changed since preflight",
        )
    }

    fn with_lock<T>(&self, body: impl FnOnce(Held<'_>) -> Result<T, String>) -> Result<T, String> {
        rule_direct(&self.root)?;
        let created = match make_directory(&self.root) {
            Ok(_) => true,
            Err(error) => {
                if lexists(&self.root) {
                    private_id(&self.root)?;
                    false
                } else {
                    return Err(error);
                }
            }
        };
        let mut guard = match WriterGuard::claim(&self.root) {
            Ok(guard) => guard,
            Err(error) => {
                if created {
                    let _ = std::fs::remove_dir(&self.root);
                }
                return Err(error);
            }
        };
        let result = {
            let held = || guard.held();
            self.check(&held, self.pending.is_some())
                .and_then(|_| body(&held))
        };
        let finish = guard.retire();
        match (result, finish) {
            (Ok(value), Ok(())) => Ok(value),
            (_, Err(error)) => Err(error),
            (Err(error), Ok(())) => Err(error),
        }
    }
}

fn read_sorted(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = std::fs::read_dir(dir).map_err(io_string)?;
    let mut paths = Vec::new();
    for entry in entries {
        paths.push(entry.map_err(io_string)?.path());
    }
    paths.sort_by_key(|path| path_text(path));
    Ok(paths)
}

fn member_names(dir: &Path) -> Result<Vec<String>, String> {
    let entries = std::fs::read_dir(dir).map_err(io_string)?;
    let mut names = Vec::new();
    for entry in entries {
        names.push(
            entry
                .map_err(io_string)?
                .file_name()
                .to_string_lossy()
                .to_string(),
        );
    }
    Ok(names)
}

fn access_writable(meta: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if aac_files::path::uid() == 0 {
            return true;
        }
        let mode = meta.mode();
        if meta.uid() == aac_files::path::uid() {
            mode & 0o200 != 0
        } else if mode & 0o020 != 0 {
            true
        } else {
            mode & 0o002 != 0
        }
    }
    #[cfg(not(unix))]
    {
        meta.is_dir() || !meta.permissions().readonly()
    }
}

type ClassifySingle = (
    Vec<PathBuf>,
    Option<Pin>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
);

type WroteEntry = (Vec<PathBuf>, Option<Pin>, Option<Vec<u8>>);

#[derive(Clone, Debug, PartialEq)]
struct Group {
    paths: Vec<PathBuf>,
    pin: Option<Pin>,
    data: Option<Vec<u8>>,
    before: Option<Vec<u8>>,
    after: Option<Vec<u8>>,
}

fn text_bytes(value: &Option<String>) -> Option<Vec<u8>> {
    value.as_ref().map(|text| text.as_bytes().to_vec())
}

fn classify(rows: &[Row], recovering: bool) -> Result<Vec<Group>, String> {
    check_rows(rows)?;
    let mut buckets: Vec<Group> = Vec::new();
    let mut singles: Vec<ClassifySingle> = Vec::new();
    for row in rows {
        let path = points_to_path(&row.name)?;
        let (pin, data) = snapshot(&path)?;
        let before = text_bytes(&row.before);
        let after = text_bytes(&row.after);
        let allowed = data == before || (recovering && data == after);
        require(allowed, format!("Edits pending at {}", path_text(&path)))?;
        if pin.is_none() {
            let mut parent = path.parent().map(Path::to_path_buf).unwrap_or_default();
            while !parent.exists() {
                let Some(next) = parent.parent().map(Path::to_path_buf) else {
                    break;
                };
                if next == parent {
                    break;
                }
                parent = next;
            }
            let writable = std::fs::metadata(&parent)
                .is_ok_and(|meta| meta.is_dir() && access_writable(&meta));
            require(writable, format!("Cannot create {}", path_text(&path)))?;
        } else {
            let writable = pin.is_some_and(|pin| pin.3 & 0o222 != 0)
                && std::fs::symlink_metadata(&path).is_ok_and(|meta| access_writable(&meta));
            require(
                writable,
                format!("Profile is not writable at {}", path_text(&path)),
            )?;
        }
        singles.push((vec![path], pin, data, before, after));
    }
    for (paths, pin, data, before, after) in singles {
        let position = pin.and_then(|pin| {
            buckets.iter().position(|group: &Group| {
                group
                    .pin
                    .is_some_and(|known| known.0 == pin.0 && known.1 == pin.1)
            })
        });
        match position {
            Some(at) => {
                if let Some(group) = buckets.get_mut(at) {
                    group.paths.extend(paths);
                    let same = group.pin == pin
                        && group.data == data
                        && group.before == before
                        && group.after == after;
                    if !same {
                        return Err(format!(
                            "Inconsistent alias state at {}",
                            path_text(
                                group
                                    .paths
                                    .first()
                                    .map(PathBuf::as_path)
                                    .unwrap_or(Path::new(""))
                            )
                        ));
                    }
                }
            }
            None => buckets.push(Group {
                paths,
                pin,
                data,
                before,
                after,
            }),
        }
    }
    for group in &buckets {
        let first = group.paths.first().cloned().unwrap_or_default();
        let accounted = match group.pin {
            None => group.paths.len() == 1,
            Some(pin) => usize::try_from(pin.2).unwrap_or(0) == group.paths.len(),
        };
        require(
            accounted,
            format!("Unaccounted profile links at {}", path_text(&first)),
        )?;
        require(
            (group.after.is_some() && group.before.is_some()) || group.paths.len() == 1,
            format!(
                "Cannot recreate hard links by writing at {}",
                path_text(&first)
            ),
        )?;
    }
    let _ = &mut buckets;
    Ok(buckets)
}

fn recheck(paths: &[PathBuf], pin: Option<Pin>, data: &Option<Vec<u8>>) -> Result<(), String> {
    for path in paths {
        require(
            snapshot(path)? == (pin, data.clone()),
            format!("Profile changed at {}", path_text(path)),
        )?;
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    static WRITE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static FAIL_WRITE_ON: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn write_once(
    paths: &[PathBuf],
    pin: Option<Pin>,
    data: &Option<Vec<u8>>,
    goal: &Option<Vec<u8>>,
) -> Result<Option<Pin>, String> {
    #[cfg(test)]
    {
        let calls = WRITE_CALLS.with(|cell| {
            cell.set(cell.get() + 1);
            cell.get()
        });
        if FAIL_WRITE_ON.with(|cell| cell.get()) == calls && calls != 0 {
            return Err("injected second write failure (os error 5)".to_string());
        }
    }
    let Some(path) = paths.first() else {
        return Err("Empty transaction".to_string());
    };
    recheck(paths, pin, data)?;
    if data == goal {
        return Ok(pin);
    }
    let Some(goal_bytes) = goal else {
        require(
            pin.is_some_and(|pin| pin.2 == 1),
            format!("Cannot remove linked destination at {}", path_text(path)),
        )?;
        std::fs::remove_file(path).map_err(io_string)?;
        sync_folder(path.parent().unwrap_or(path))?;
        recheck(paths, None, &None)?;
        return Ok(None);
    };
    let mut file = if pin.is_none() {
        if let Some(parent) = path.parent() {
            make_parents(parent, 0o700)?;
        }
        rule_direct(path)?;
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path).map_err(io_string)?
    } else {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .map_err(io_string)?
    };
    let live = match pin {
        Some(pin) => pin,
        None => {
            profile_state(path)?.ok_or_else(|| format!("Profile changed at {}", path_text(path)))?
        }
    };
    let outcome = (|| -> Result<(), String> {
        bound(path, &file, live)?;
        let mut current = Vec::new();
        file.read_to_end(&mut current).map_err(io_string)?;
        require(
            usize::try_from(live.2).unwrap_or(0) == paths.len()
                && current == data.clone().unwrap_or_default(),
            format!("Profile changed at {}", path_text(path)),
        )?;
        bound(path, &file, live)?;
        file.seek(SeekFrom::Start(0)).map_err(io_string)?;
        file.write_all(goal_bytes).map_err(io_string)?;
        file.set_len(u64::try_from(goal_bytes.len()).unwrap_or(0))
            .map_err(io_string)?;
        file.flush().map_err(io_string)?;
        file.sync_all().map_err(io_string)?;
        bound(path, &file, live)
    })();
    drop(file);
    outcome?;
    if pin.is_none() {
        sync_folder(path.parent().unwrap_or(path))?;
    }
    recheck(paths, Some(live), goal)?;
    Ok(Some(live))
}

#[cfg(test)]
fn interruption_checkpoint(name: &str) {
    if std::env::var("AAC_AR46_INTERRUPT_AT").is_ok_and(|wanted| wanted == name) {
        std::process::exit(74);
    }
}

#[cfg(not(test))]
fn interruption_checkpoint(_: &str) {}

fn begin_record(
    root: &Path,
    child: &Path,
    payload: &[u8],
    held: Held<'_>,
) -> Result<(u64, u64), String> {
    let lock = root.join(RULE_LOCK);
    let staging = lock.join("start");
    interruption_checkpoint("acquired");
    held()?;
    let identity = make_directory(&staging)?;
    interruption_checkpoint("start");
    private_write(&staging.join(RULE_BACKUP), payload)?;
    interruption_checkpoint("staged");
    held()?;
    require(
        private_id(&staging)? == identity
            && private_read(&staging.join(RULE_BACKUP))? == payload
            && !lexists(child),
        "The pending backup changed",
    )?;
    interruption_checkpoint("backup-publication");
    aac_files::rename_no_replace(&staging, child).map_err(io_string)?;
    sync_folder(root)?;
    sync_folder(&lock)?;
    held()?;
    require(
        private_id(child)? == identity && private_read(&child.join(RULE_BACKUP))? == payload,
        "The pending receipt moved",
    )?;
    interruption_checkpoint("ready");
    Ok(identity)
}

fn deposit(
    root: &Path,
    directory: &Path,
    name: &str,
    payload: &[u8],
    held: Held<'_>,
) -> Result<(), String> {
    held()?;
    let temporary = root.join(RULE_LOCK).join(name);
    let target = directory.join(name);
    require(
        !lexists(&target),
        format!("Receipt already exists at {}", path_text(&target)),
    )?;
    rule_private(directory, true)?;
    private_write(&temporary, payload)?;
    interruption_checkpoint(name);
    let temporary_pin = rule_private(&temporary, false)?;
    held()?;
    require(!lexists(&target), "Receipt appeared during transaction")?;
    aac_files::rename_no_replace(&temporary, &target).map_err(io_string)?;
    sync_folder(directory)?;
    sync_folder(&root.join(RULE_LOCK))?;
    held()?;
    let final_pin = rule_private(&target, false)?;
    let copied = private_read(&target)?;
    require(
        final_pin == temporary_pin && copied == payload,
        "Incomplete receipt",
    )?;
    if name == RULE_DONE {
        interruption_checkpoint("published");
    } else if name == RULE_CANCELLED {
        interruption_checkpoint("cancel-final");
    }
    Ok(())
}

fn restore(groups: &[Group], held: Held<'_>) -> Result<(), String> {
    for group in groups.iter().rev() {
        held()?;
        write_once(&group.paths, group.pin, &group.data, &group.before)?;
    }
    for group in groups {
        let Some(first) = group.paths.first() else {
            continue;
        };
        let (live, data) = snapshot(first)?;
        require(
            data == group.before,
            format!("Incomplete rollback at {}", path_text(first)),
        )?;
        recheck(&group.paths, live, &group.before)?;
    }
    Ok(())
}

fn in_history(name: &[u32], root: &Path) -> Result<bool, String> {
    let path = points_to_path(name)?;
    let root_points = path_points(root);
    let parts = pure_parts(&seen_key(&path_points(&path)));
    let root_parts = pure_parts(&seen_key(&root_points));
    let _ = root_parts;
    Ok(path.starts_with(root) && {
        let _ = parts;
        true
    })
}

fn apply(
    history: &History,
    command: &str,
    rows: &[Row],
    validate: &dyn Fn() -> Result<(), String>,
) -> Result<Option<String>, String> {
    require(
        history.pending.is_none(),
        "An unfinished transaction needs recovery first",
    )?;
    if rows.is_empty() {
        validate()?;
        return Ok(None);
    }
    let payload = record_payload(command, rows)?;
    decode_record(&payload)?;
    if command == "undo" {
        require(
            history
                .active
                .last()
                .is_some_and(|(_, last)| inverse_rows(last) == rows),
            "Wrong transaction to undo",
        )?;
    } else {
        for row in rows {
            let path = points_to_path(&row.name)?;
            require(row.after.is_some(), "Missing output file")?;
            if command == "adopt" {
                let valid = match (&row.before, &row.after) {
                    (Some(before), Some(after)) => {
                        rule_split(before)?.1.is_empty() && !rule_split(after)?.1.is_empty()
                    }
                    _ => false,
                };
                require(valid, "Invalid adoption")?;
                let previous = history.prior(&path);
                let clear = match &previous {
                    None => true,
                    Some(text) => rule_split(text)?.1.is_empty(),
                };
                require(clear, "Managed profile already recorded")?;
            } else {
                let prior = history.prior(&path);
                install_check(
                    row.before.as_deref(),
                    row.after.as_deref(),
                    prior.as_deref(),
                )?;
            }
        }
    }
    for row in rows {
        require(
            !in_history(&row.name, &history.root)?,
            "The history cannot be a target",
        )?;
    }
    validate()?;
    let groups = classify(rows, false)?;
    history.with_lock(|held| -> Result<(), String> {
        validate()?;
        require(
            groups == classify(rows, false)?,
            "Files changed since preflight",
        )?;
        let child = history.root.join(format!("{:020}", history.head + 1));
        let identifier = begin_record(&history.root, &child, &payload, held)?;
        let current = || -> Result<(), String> {
            held()?;
            require(
                private_id(&child)? == identifier
                    && private_read(&child.join(RULE_BACKUP))? == payload,
                "Transaction backup changed",
            )
        };
        (|| -> Result<(), String> {
            current()?;
            validate()?;
            require(
                groups == classify(rows, false)?,
                "Files changed before first write",
            )?;
            let mut wrote: Vec<WroteEntry> = Vec::new();
            let mut attempted_rows: Vec<Row> = Vec::new();
            let mut write_result: Result<(), String> = Ok(());
            for (write_index, group) in groups.iter().enumerate() {
                let step = (|| -> Result<(), String> {
                    current()?;
                    recheck(&group.paths, group.pin, &group.data)?;
                    for row in rows {
                        let row_path = points_to_path(&row.name)?;
                        if group.paths.iter().any(|path| py_path_eq(path, &row_path)) {
                            attempted_rows.push(row.clone());
                        }
                    }
                    let live = write_once(&group.paths, group.pin, &group.data, &group.after)?;
                    wrote.push((group.paths.clone(), live, group.after.clone()));
                    interruption_checkpoint(&format!("wrote{}", write_index + 1));
                    Ok(())
                })();
                if let Err(error) = step {
                    write_result = Err(error);
                    break;
                }
            }
            if write_result.is_ok() {
                write_result = (|| -> Result<(), String> {
                    current()?;
                    for (paths, live, after) in &wrote {
                        recheck(paths, *live, after)?;
                    }
                    deposit(&history.root, &child, RULE_DONE, &payload, held)?;
                    current()
                })();
            }
            match write_result {
                Ok(()) => Ok(()),
                Err(cause) => {
                    let recovery = (|| -> Result<(), String> {
                        current()?;
                        if lexists(&child.join(RULE_DONE)) {
                            return Err("The commit marker needs verification".to_string());
                        }
                        let latest = if attempted_rows.is_empty() {
                            Vec::new()
                        } else {
                            classify(&attempted_rows, true)?
                        };
                        for group in &latest {
                            let prior = groups.iter().find(|known| {
                                known.paths.len() == group.paths.len()
                                    && known
                                        .paths
                                        .iter()
                                        .zip(group.paths.iter())
                                        .all(|(first, second)| py_path_eq(first, second))
                            });
                            let ok = prior.is_some_and(|prior| {
                                group.pin.is_none() || prior.pin.is_none() || prior.pin == group.pin
                            });
                            require(ok, "Alias set changed during apply")?;
                        }
                        restore(&latest, &current)?;
                        deposit(&history.root, &child, RULE_CANCELLED, &payload, held)?;
                        current()
                    })();
                    match recovery {
                        Ok(()) => Err(format!(
                            "No changes retained. Rolled back profile writes. {cause}"
                        )),
                        Err(other) => Err(format!(
                            "Check agent-rules recover before another write. {other}"
                        )),
                    }
                }
            }
        })()
    })?;
    Ok(Some(aac_core::sha256_hex(&payload)))
}

fn link_walk_below(path: &Path, root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut current = path.to_path_buf();
    loop {
        if py_path_eq(&current, root) {
            break;
        }
        out.push(current.clone());
        let Some(parent) = current.parent().map(Path::to_path_buf) else {
            break;
        };
        if parent == current || py_path_eq(&parent, root) {
            break;
        }
        current = parent;
    }
    out
}

fn has_linked_ancestor(path: &Path, root: &Path) -> bool {
    let parent = path.parent().map(Path::to_path_buf).unwrap_or_default();
    link_walk_below(&parent, root)
        .iter()
        .any(|current| is_link_path(current))
}

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    listed: PathBuf,
    kind: String,
    linked: bool,
    found: bool,
    dest: PathBuf,
    group: usize,
}

#[derive(Clone, Debug, PartialEq)]
struct Target {
    found: bool,
    names: Vec<PathBuf>,
    direct_names: Vec<PathBuf>,
    meta: Option<Pin>,
    data: Option<Vec<u8>>,
    old: Option<String>,
    status: String,
    note: String,
    error: Option<String>,
    body: Option<String>,
    new: Option<String>,
}

impl Target {
    fn keep_out(&mut self, reason: String) {
        self.status = if self.found { "skip" } else { "error" }.to_string();
        self.error = Some(reason);
    }
}

#[derive(Clone, Debug, PartialEq)]
struct ReportRow {
    skip: Option<(PathBuf, String)>,
    entry: Option<Entry>,
}

#[derive(Clone, Debug, PartialEq)]
struct Plan {
    enrolled: Option<Pin>,
    report: Vec<ReportRow>,
    groups: Vec<Target>,
    fingerprint: Fingerprint,
}

#[derive(Clone, Debug, PartialEq)]
struct Fingerprint {
    enrolled: Option<Pin>,
    report: Vec<(String, String, String)>,
    groups: Vec<GroupPrint>,
}

#[derive(Clone, Debug, PartialEq)]
struct GroupPrint {
    names: Vec<String>,
    meta: Option<Pin>,
    data: Option<Vec<u8>>,
    status: String,
    note: String,
    error: Option<String>,
    body: Option<String>,
    members: Vec<(String, bool, String)>,
}

const SKIP_GEMINI: &str = ".gemini/GEMINI.md";
const SKIP_ANTIGRAVITY: &str = ".gemini/config/GEMINI.md";

#[derive(Clone, Debug)]
struct RuleFileGuard {
    home: PathBuf,
    skipped: Vec<PathBuf>,
}

fn skip_refuse(source: &Path, problem: impl std::fmt::Display) -> String {
    format!(
        "{} can't be used, so nothing that depends on it was changed: {}",
        path_text(source),
        problem
    )
}

fn config_home_from(home: &Path, get: impl Fn(&str) -> Option<std::ffi::OsString>) -> PathBuf {
    let nonempty = |key: &str| get(key).filter(|value| !value.is_empty());
    if let Some(value) = nonempty("T3SP_CONFIG_HOME") {
        return PathBuf::from(value);
    }
    let base = if cfg!(windows) {
        nonempty("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData/Roaming"))
    } else {
        nonempty("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
    };
    base.join("t3-superpowers")
}

fn config_home_for(home: &Path) -> PathBuf {
    config_home_from(home, |key| std::env::var_os(key))
}

fn skip_leads_nowhere(path: &Path) -> bool {
    lexists(path) && !path.exists()
}

fn skip_value_type(value: &Value) -> &'static str {
    match value {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(number) if number.is_i64() || number.is_u64() => "int",
        Value::Number(_) => "float",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

fn skip_value_repr(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

fn skip_read_settings(path: &Path) -> Result<serde_json::Map<String, Value>, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let mut current = Some(path);
            while let Some(candidate) = current {
                if skip_leads_nowhere(candidate) {
                    return Err(skip_refuse(
                        path,
                        format!(
                            "{} is a link to something that isn't there",
                            path_text(candidate)
                        ),
                    ));
                }
                current = candidate.parent().filter(|parent| *parent != candidate);
            }
            return Ok(serde_json::Map::new());
        }
        Err(error) => return Err(skip_refuse(path, error)),
    };
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    let text = std::str::from_utf8(bytes).map_err(|error| skip_refuse(path, error))?;
    let value: Value = serde_json::from_str(text).map_err(|error| skip_refuse(path, error))?;
    match value {
        Value::Object(map) => Ok(map),
        other => Err(skip_refuse(
            path,
            format!("it holds no settings, only {}", skip_value_type(&other)),
        )),
    }
}

#[cfg(unix)]
const SKIP_USER_SEPARATORS: [char; 1] = ['/'];
#[cfg(windows)]
const SKIP_USER_SEPARATORS: [char; 2] = ['/', '\\'];

#[cfg_attr(not(windows), allow(unused_variables))]
fn skip_expand_home(
    name: &str,
    home: &Path,
    get: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<PathBuf, String> {
    let Some(rest) = name.strip_prefix('~') else {
        return Ok(PathBuf::from(name));
    };
    let end = rest.find(SKIP_USER_SEPARATORS).unwrap_or(rest.len());
    let after = rest[end..].trim_start_matches(['/', '\\']);
    if end == 0 {
        if after.is_empty() {
            return Ok(home.to_path_buf());
        }
        return Ok(home.join(after));
    }
    #[cfg(unix)]
    let user = &rest[..end];
    #[cfg(unix)]
    let user_home = aac_files::install_gate::home_in_passwd(Some(user))
        .ok_or("Could not determine home directory.".to_string())?;
    #[cfg(windows)]
    let user_home =
        skip_windows_home(name, get).ok_or("Could not determine home directory.".to_string())?;
    if after.is_empty() {
        return Ok(user_home);
    }
    Ok(user_home.join(after))
}

#[cfg(any(windows, test))]
const SKIP_WINDOWS_SEPARATORS: [char; 2] = ['/', '\\'];

#[cfg(any(windows, test))]
fn skip_windows_home(
    name: &str,
    get: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    let rest = name.strip_prefix('~')?;
    let end = rest.find(SKIP_WINDOWS_SEPARATORS).unwrap_or(rest.len());
    let target = &rest[..end];
    let user_home = match get("USERPROFILE") {
        Some(value) => PathBuf::from(value),
        None => {
            let path = get("HOMEPATH")?;
            let drive = get("HOMEDRIVE").unwrap_or_default();
            PathBuf::from(drive).join(path)
        }
    };
    let current = get("USERNAME").map(|value| value.to_string_lossy().to_string());
    if current.as_deref() == Some(target) {
        return Some(user_home);
    }
    let last = user_home
        .file_name()
        .map(|value| value.to_string_lossy().to_string());
    if last != current {
        return None;
    }
    let parent = user_home.parent().unwrap_or_else(|| Path::new(""));
    Some(parent.join(target))
}

fn skip_windows_absolute(name: &str) -> bool {
    let mut characters = name.chars();
    let first = characters.next();
    let second = characters.next();
    let third = characters.next();
    let separator = |character: Option<char>| matches!(character, Some('\\') | Some('/'));
    if separator(first) && separator(second) {
        return true;
    }
    !separator(first) && second == Some(':') && separator(third)
}

fn skip_is_whole_path(name: &str) -> bool {
    !name.contains('\0')
        && (name.starts_with('~') || name.starts_with('/') || skip_windows_absolute(name))
}

fn skip_skipped_files(
    source: &Path,
    settings: &serde_json::Map<String, Value>,
    home: &Path,
    get: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<Vec<PathBuf>, String> {
    let names = match settings.get("skip_files") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(names)) => names,
        Some(_) => return Err(skip_refuse(source, "skip_files is not a list")),
    };
    let mut places = Vec::new();
    for name in names {
        let Value::String(name) = name else {
            return Err(skip_refuse(
                source,
                format!(
                    "skip_files names {}, which is neither a full path nor starts with ~/",
                    skip_value_repr(name)
                ),
            ));
        };
        if !skip_is_whole_path(name) {
            return Err(skip_refuse(
                source,
                format!(
                    "skip_files names {:?}, which is neither a full path nor starts with ~/",
                    name
                ),
            ));
        }
        let path = skip_expand_home(name, home, &get).map_err(|error| {
            skip_refuse(source, format!("skip_files names {:?}: {}", name, error))
        })?;
        if path.is_dir() {
            return Err(skip_refuse(
                source,
                format!(
                    "skip_files names {:?}, which is a folder; name the files in it",
                    name
                ),
            ));
        }
        places.push(path);
    }
    Ok(places)
}

fn skip_named_mail_folder(
    config_home: &Path,
    settings: &serde_json::Map<String, Value>,
) -> Result<Option<PathBuf>, String> {
    let machine_file = config_home.join("machine.json");
    match settings.get("mail") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) if !text.is_empty() => Ok(Some(PathBuf::from(text))),
        Some(other) => Err(skip_refuse(
            &machine_file,
            format!("it names {} as the mail folder", skip_value_repr(other)),
        )),
    }
}

fn skip_on_disk(path: &Path) -> (PathBuf, Vec<std::ffi::OsString>) {
    let mut there = py_resolve(path);
    let mut missing = Vec::new();
    while !there.exists() && there != there.parent().unwrap_or(there.as_path()) {
        if let Some(name) = there.file_name() {
            missing.insert(0, name.to_os_string());
        }
        let Some(parent) = there.parent() else {
            break;
        };
        there = parent.to_path_buf();
    }
    (there, missing)
}

fn skip_name_on_disk(path: &Path) -> (PathBuf, Vec<std::ffi::OsString>) {
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let (folder, mut missing) = skip_on_disk(parent);
    missing.push(
        path.file_name()
            .map(std::ffi::OsStr::to_os_string)
            .unwrap_or_default(),
    );
    (folder, missing)
}

fn skip_same_file(first: &Path, second: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::metadata(first), std::fs::metadata(second)) {
            (Ok(first_meta), Ok(second_meta)) => {
                first_meta.dev() == second_meta.dev() && first_meta.ino() == second_meta.ino()
            }
            _ => false,
        }
    }
    #[cfg(windows)]
    {
        let first_path = py_resolve(first);
        let second_path = py_resolve(second);
        let Ok(first_meta) = std::fs::metadata(&first_path) else {
            return false;
        };
        let Ok(second_meta) = std::fs::metadata(&second_path) else {
            return false;
        };
        let Ok(first_file) = aac_files::open_no_follow(&first_path, first_meta.is_dir()) else {
            return false;
        };
        let Ok(second_file) = aac_files::open_no_follow(&second_path, second_meta.is_dir()) else {
            return false;
        };
        match (
            aac_files::opened_identity(&first_file),
            aac_files::opened_identity(&second_file),
        ) {
            (Ok((first_volume, first_index, _)), Ok((second_volume, second_index, _))) => {
                first_volume == second_volume && first_index == second_index
            }
            _ => false,
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        match (std::fs::canonicalize(first), std::fs::canonicalize(second)) {
            (Ok(first_path), Ok(second_path)) => py_path_eq(&first_path, &second_path),
            _ => false,
        }
    }
}

fn skip_swapcase(text: &str) -> String {
    let mut out = String::new();
    for character in text.chars() {
        if character.is_uppercase() {
            out.extend(character.to_lowercase());
        } else if character.is_lowercase() {
            out.extend(character.to_uppercase());
        } else {
            out.push(character);
        }
    }
    out
}

fn skip_ignores_case(folder: &Path) -> bool {
    for candidate in folder.ancestors() {
        let Some(name) = candidate.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let swapped = skip_swapcase(name);
        if swapped == name {
            continue;
        }
        let other = candidate.with_file_name(swapped);
        if other.exists() && skip_same_file(candidate, &other) {
            return true;
        }
    }
    false
}

fn skip_names_equal(
    first: &[std::ffi::OsString],
    second: &[std::ffi::OsString],
    fold: bool,
) -> bool {
    if first.len() != second.len() {
        return false;
    }
    if !fold {
        return first == second;
    }
    first.iter().zip(second).all(|(one, other)| {
        one.to_string_lossy().to_lowercase() == other.to_string_lossy().to_lowercase()
    })
}

fn skip_same_place(
    first: &(PathBuf, Vec<std::ffi::OsString>),
    second: &(PathBuf, Vec<std::ffi::OsString>),
) -> bool {
    if !first.0.exists() || !second.0.exists() {
        return py_path_eq(&first.0, &second.0) && skip_names_equal(&first.1, &second.1, false);
    }
    if !skip_same_file(&first.0, &second.0) {
        return false;
    }
    skip_names_equal(&first.1, &second.1, false)
        || (skip_ignores_case(&first.0) && skip_names_equal(&first.1, &second.1, true))
}

fn skip_same_file_name(path: &Path, other: &Path) -> bool {
    let same_name = match (path.file_name(), other.file_name()) {
        (Some(one), Some(other)) => {
            one.to_string_lossy().to_lowercase() == other.to_string_lossy().to_lowercase()
        }
        _ => false,
    };
    same_name && skip_same_place(&skip_name_on_disk(path), &skip_name_on_disk(other))
}

fn skip_is_own_file(home: &Path, relative: &str) -> bool {
    let path = home.join(relative);
    let without_links = py_resolve(home).join(relative);
    path.is_file()
        && py_resolve(&path) == without_links
        && aac_files::link_count(&path).is_some_and(|links| links < 2)
}

impl RuleFileGuard {
    fn may_write(&self, path: &Path) -> bool {
        if self
            .skipped
            .iter()
            .any(|skip| skip_same_place(&skip_on_disk(path), &skip_on_disk(skip)))
        {
            return false;
        }
        let antigravity = self.home.join(SKIP_ANTIGRAVITY);
        if !skip_same_file_name(path, &antigravity) {
            return true;
        }
        skip_same_file_name(path, &self.home.join(SKIP_GEMINI))
            || skip_is_own_file(&self.home, SKIP_ANTIGRAVITY)
    }
}

fn rule_file_guard_for(
    home: &Path,
    config_home: &Path,
    mail_folders: &[PathBuf],
) -> Result<RuleFileGuard, String> {
    rule_file_guard_with(home, config_home, mail_folders, |key| std::env::var_os(key))
}

fn rule_file_guard_with(
    home: &Path,
    config_home: &Path,
    mail_folders: &[PathBuf],
    get: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<RuleFileGuard, String> {
    let machine_file = config_home.join("machine.json");
    let settings = skip_read_settings(&machine_file)?;
    let named = skip_named_mail_folder(config_home, &settings)?;
    let mut skipped = skip_skipped_files(&machine_file, &settings, home, &get)?;
    let mut folders = Vec::new();
    if let Some(folder) = named {
        folders.push(folder);
    }
    folders.extend(mail_folders.iter().cloned());
    for folder in folders {
        if !folder.is_dir() {
            return Err(skip_refuse(
                &folder,
                format!(
                    "the mail folder can't be reached, and its settings.json may name files that must stay as they are; if it is gone for good, take \"mail\" out of {}",
                    path_text(&machine_file)
                ),
            ));
        }
        let settings_file = folder.join("settings.json");
        let settings = skip_read_settings(&settings_file)?;
        skipped.extend(skip_skipped_files(&settings_file, &settings, home, &get)?);
    }
    Ok(RuleFileGuard {
        home: home.to_path_buf(),
        skipped,
    })
}

fn rule_file_guard(home: &Path, mail_folders: &[PathBuf]) -> Result<RuleFileGuard, String> {
    let config_home = config_home_for(home);
    rule_file_guard_for(home, &config_home, mail_folders)
}

fn mail_folders_for(explicit: Option<&Path>) -> Vec<PathBuf> {
    let beside_usage = snapshot_folder(explicit)
        .map(|folder| py_resolve(&folder))
        .and_then(|resolved| resolved.parent().map(|parent| parent.join("Inbox")));
    let beside_program = std::env::current_exe()
        .ok()
        .map(|exe| py_resolve(&exe))
        .and_then(|resolved| {
            resolved
                .parent()
                .and_then(Path::parent)
                .map(|folder| folder.join("Inbox"))
        });
    let mut folders: Vec<PathBuf> = Vec::new();
    for inbox in [beside_usage, beside_program].into_iter().flatten() {
        if inbox.is_dir() && !folders.contains(&inbox) {
            folders.push(inbox);
        }
    }
    folders
}

const RULE_DEAD_LINK: &str = "(a link that leads nowhere)";

type RuleTarget = (String, PathBuf, String, &'static str);
type RuleTrouble = (PathBuf, String);

const RULE_KIND_CLAUDE: &str = "claude";
const RULE_KIND_OTHER: &str = "other";

const RULE_PLACES: [(&str, &str, &str); 23] = [
    (".claude/CLAUDE.md", RULE_KIND_CLAUDE, "create"),
    (".codex/AGENTS.md", RULE_KIND_OTHER, "create"),
    (".omp/agent/AGENTS.md", RULE_KIND_OTHER, "create"),
    (".gemini/GEMINI.md", RULE_KIND_OTHER, "create"),
    (".claude-t3/CLAUDE.md", RULE_KIND_CLAUDE, "create"),
    (".codex-t3/AGENTS.override.md", RULE_KIND_OTHER, "named"),
    (".codex/AGENTS.override.md", RULE_KIND_OTHER, "there"),
    (".gemini/config/GEMINI.md", RULE_KIND_OTHER, "there"),
    (".claude-t3*/CLAUDE.md", RULE_KIND_CLAUDE, "there"),
    (".claude-t3*/*/CLAUDE.md", RULE_KIND_CLAUDE, "there"),
    (".claude-t3*/*/*/CLAUDE.md", RULE_KIND_CLAUDE, "there"),
    (".codex-t3*/AGENTS.override.md", RULE_KIND_OTHER, "there"),
    (".codex-t3*/*/AGENTS.override.md", RULE_KIND_OTHER, "there"),
    (
        ".codex-t3*/*/*/AGENTS.override.md",
        RULE_KIND_OTHER,
        "there",
    ),
    (".codex-t3*/AGENTS.md", RULE_KIND_OTHER, "there"),
    (".codex-t3*/*/AGENTS.md", RULE_KIND_OTHER, "there"),
    (".codex-t3*/*/*/AGENTS.md", RULE_KIND_OTHER, "there"),
    (".gemini-t3*/GEMINI.md", RULE_KIND_OTHER, "there"),
    (".gemini-t3*/*/GEMINI.md", RULE_KIND_OTHER, "there"),
    (".gemini-t3*/*/*/GEMINI.md", RULE_KIND_OTHER, "there"),
    (
        ".t3/userdata/providers/antigravity/*/config/GEMINI.md",
        RULE_KIND_OTHER,
        "there",
    ),
    (
        ".t3/userdata/providers/antigravity/*/config/.gemini/GEMINI.md",
        RULE_KIND_OTHER,
        "there",
    ),
    (
        ".t3/userdata/providers/antigravity/*/config/.gemini/config/GEMINI.md",
        RULE_KIND_OTHER,
        "there",
    ),
];

fn place_name_matches(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        Some((head, tail)) => {
            name.starts_with(head)
                && (head.len()..=name.len())
                    .any(|at| name.is_char_boundary(at) && place_name_matches(tail, &name[at..]))
        }
        None => pattern == name,
    }
}

fn add_trouble(troubles: &mut Vec<RuleTrouble>, path: &Path, extra: String) {
    if !troubles.iter().any(|(held, _)| held == path) {
        troubles.push((path.to_path_buf(), extra));
    }
}

fn rule_place_kind(
    path: &Path,
    last: bool,
    troubles: &mut Vec<RuleTrouble>,
) -> Option<std::fs::FileType> {
    use std::io::ErrorKind::{NotADirectory, NotFound, PermissionDenied};
    let error = match std::fs::metadata(path) {
        Ok(meta) => return Some(meta.file_type()),
        Err(error) => error,
    };
    let link = is_link_path(path);
    let gone = matches!(error.kind(), NotFound | NotADirectory);
    if error.kind() == PermissionDenied || !(link || gone) {
        let unread = if link { Some(path) } else { path.parent() };
        add_trouble(
            troubles,
            unread.unwrap_or(path),
            format!("(cannot be read: {})", io_string(error)),
        );
    } else if link && (last || !gone) {
        add_trouble(troubles, path, RULE_DEAD_LINK.to_string());
    }
    None
}

fn rule_places_under(
    folder: &Path,
    place: &str,
    found: &mut Vec<PathBuf>,
    troubles: &mut Vec<RuleTrouble>,
) {
    let (head, tail) = place.split_once('/').unwrap_or((place, ""));
    let paths = if head.contains('*') {
        match read_sorted(folder) {
            Ok(children) => children
                .into_iter()
                .filter(|child| {
                    child
                        .file_name()
                        .is_some_and(|name| place_name_matches(head, &name.to_string_lossy()))
                })
                .collect(),
            Err(error) => {
                add_trouble(troubles, folder, format!("(cannot be read: {error})"));
                return;
            }
        }
    } else {
        vec![folder.join(head)]
    };
    for path in paths {
        let Some(kind) = rule_place_kind(&path, tail.is_empty(), troubles) else {
            continue;
        };
        if !tail.is_empty() && kind.is_dir() {
            rule_places_under(&path, tail, found, troubles);
        } else if tail.is_empty() && kind.is_file() {
            found.push(path);
        }
    }
}

fn rules_targets(home: &Path) -> (Vec<RuleTarget>, Vec<RuleTrouble>) {
    let mut targets: Vec<RuleTarget> = Vec::new();
    let mut troubles: Vec<RuleTrouble> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (place, kind, how) in RULE_PLACES {
        let mut paths = Vec::new();
        if how == "there" {
            rule_places_under(home, place, &mut paths, &mut troubles);
        } else {
            paths.push(
                place
                    .split('/')
                    .fold(home.to_path_buf(), |path, part| path.join(part)),
            );
        }
        for path in paths {
            let text = path_text(&path);
            if seen.contains(&text) {
                continue;
            }
            seen.push(text);
            let root = path
                .strip_prefix(home)
                .ok()
                .and_then(|rest| {
                    rest.components()
                        .next()
                        .map(|part| part.as_os_str().to_string_lossy().to_string())
                })
                .unwrap_or_default();
            targets.push((root, path, kind.to_string(), how));
        }
    }
    (targets, troubles)
}

fn enrollment(home: &Path) -> Result<Option<Pin>, String> {
    let path = home.join(".agent-guides/receipt.json");
    match std::fs::symlink_metadata(&path) {
        Ok(meta) => Ok(Some(meta_pin(&path, &meta)?)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_string(error)),
    }
}

fn route_status(text: &str, enrolled: bool) -> Result<Option<(String, String)>, String> {
    if let Some(route) = rule_route(text)? {
        if route.contains("Puppet Master") {
            return Ok(Some(("routed".to_string(), format!(" ({route})"))));
        }
        return Ok(Some(("managed".to_string(), String::new())));
    }
    if enrolled {
        let (_, slots, suffix, _) = rule_split(text)?;
        if slot_get(&slots, SLOT).is_none() && !reserved_search(&suffix, false) {
            return Ok(Some(("routed".to_string(), ROUTED_NOTE.to_string())));
        }
    }
    Ok(None)
}

fn sort_paths_str(paths: &mut Vec<PathBuf>) {
    paths.sort_by_key(|path| path_text(path));
    paths.dedup_by(|first, second| path_text(first) == path_text(second));
}

fn install_phase(
    home: &Path,
    explicit: Option<&Path>,
    guard: &RuleFileGuard,
) -> Result<Plan, String> {
    let enrolled = enrollment(home)?;
    let mut report: Vec<ReportRow> = Vec::new();
    let mut entries: Vec<Entry> = Vec::new();
    let mut report_entries: Vec<Option<usize>> = Vec::new();
    let (targets, troubles) = rules_targets(home);
    for (folder, extra) in troubles {
        report.push(ReportRow {
            skip: Some((folder, extra)),
            entry: None,
        });
        report_entries.push(None);
    }
    for (root, path, kind, how) in targets {
        if !home.join(&root).is_dir() {
            report.push(ReportRow {
                skip: Some((path, format!("(no {root} here)"))),
                entry: None,
            });
            report_entries.push(None);
            continue;
        }
        if !guard.may_write(&path) {
            report.push(ReportRow {
                skip: Some((path, "(listed in skip_files)".to_string())),
                entry: None,
            });
            report_entries.push(None);
            continue;
        }
        if how != "create" && !path.is_file() {
            continue;
        }
        let linked = is_link_path(&path) || has_linked_ancestor(&path, home);
        report_entries.push(Some(entries.len()));
        report.push(ReportRow {
            skip: None,
            entry: None,
        });
        entries.push(Entry {
            dest: py_resolve(&path),
            listed: path,
            kind,
            linked,
            found: how == "there",
            group: usize::MAX,
        });
    }
    let mut groups: Vec<Target> = Vec::new();
    let mut group_members: Vec<Vec<usize>> = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let position = groups.iter().position(|group| {
            group
                .names
                .first()
                .is_some_and(|name| py_path_eq(name, &entry.dest))
        });
        match position {
            Some(at) => {
                if let Some(members) = group_members.get_mut(at) {
                    members.push(index);
                }
            }
            None => {
                groups.push(Target {
                    found: false,
                    names: vec![entry.dest.clone()],
                    direct_names: Vec::new(),
                    meta: None,
                    data: None,
                    old: None,
                    status: String::new(),
                    note: String::new(),
                    error: None,
                    body: None,
                    new: None,
                });
                group_members.push(vec![index]);
            }
        }
    }
    for (group, target) in groups.iter_mut().enumerate() {
        let _ = group;
        if let Some(dest) = target.names.first().cloned() {
            match snapshot(&dest) {
                Ok((pin, data)) => {
                    target.meta = pin;
                    target.data = data;
                }
                Err(error) => target.error = Some(error),
            }
        }
    }
    let mut merged: Vec<Target> = Vec::new();
    let mut merged_members: Vec<Vec<usize>> = Vec::new();
    let mut by_inode: HashMap<(u64, u64), usize> = HashMap::new();
    for (target, members) in groups.into_iter().zip(group_members) {
        let key = target.meta.map(|pin| (pin.0, pin.1));
        match key.and_then(|key| by_inode.get(&key).copied()) {
            Some(at) => {
                if let (Some(keep), Some(keep_members)) =
                    (merged.get_mut(at), merged_members.get_mut(at))
                {
                    keep.names.extend(target.names);
                    keep_members.extend(members);
                    if keep.error.is_none() && target.error.is_some() {
                        keep.error = target.error;
                    }
                }
            }
            None => {
                if let Some(key) = key {
                    by_inode.insert(key, merged.len());
                }
                merged.push(target);
                merged_members.push(members);
            }
        }
    }
    let groups = &mut merged;
    for (index, target) in groups.iter_mut().enumerate() {
        sort_paths_str(&mut target.names);
        let members = merged_members.get(index).cloned().unwrap_or_default();
        let mut direct_names: Vec<PathBuf> = members
            .iter()
            .filter_map(|member| entries.get(*member))
            .filter(|entry| !entry.linked)
            .map(|entry| entry.dest.clone())
            .collect();
        sort_paths_str(&mut direct_names);
        target.direct_names = direct_names;
        target.found = members
            .iter()
            .filter_map(|member| entries.get(*member))
            .all(|entry| entry.found);
        for member in &members {
            if let Some(entry) = entries.get_mut(*member) {
                entry.group = index;
            }
        }
        if let Some(error) = target.error.take() {
            target.keep_out(error);
            continue;
        }
        if target.direct_names.is_empty() {
            let listed = members
                .first()
                .and_then(|member| entries.get(*member))
                .map(|entry| entry.listed.clone())
                .unwrap_or_default();
            target.keep_out(format!(
                "{} is a link; edit by hand or paste `aac-usage rules`",
                path_text(&listed)
            ));
            continue;
        }
        match target.data.as_deref().map(checked_text).transpose() {
            Ok(text) => target.old = text,
            Err(error) => {
                target.keep_out(error);
                continue;
            }
        }
        let outcome = (|| -> Result<(), String> {
            let mut bodies: Vec<String> = Vec::new();
            for member in &members {
                if let Some(entry) = entries.get(*member)
                    && !entry.linked
                {
                    let body = text(explicit);
                    if !bodies.contains(&body) {
                        bodies.push(body);
                    }
                }
            }
            let first_name = target
                .names
                .first()
                .map(|name| path_text(name))
                .unwrap_or_default();
            require(
                bodies.len() == 1,
                format!("Account history disagrees at {first_name}"),
            )?;
            target.body = bodies.into_iter().next();
            let Some(text_value) = target.old.clone() else {
                if enrolled.is_some() {
                    target.status = "routed".to_string();
                    target.note = ROUTED_NOTE.to_string();
                } else {
                    target.status = "direct".to_string();
                }
                return Ok(());
            };
            if let Some((status, note)) = route_status(&text_value, enrolled.is_some())? {
                target.status = status;
                target.note = note;
            } else {
                target.status = "direct".to_string();
            }
            Ok(())
        })();
        if let Err(error) = outcome {
            target.status = "error".to_string();
            target.error = Some(error);
        }
    }
    for (row, entry_index) in report.iter_mut().zip(report_entries.iter()) {
        if let Some(index) = entry_index {
            row.entry = entries.get(*index).cloned();
        }
    }
    let fingerprint = Fingerprint {
        enrolled,
        report: report
            .iter()
            .map(|row| match (&row.skip, &row.entry) {
                (Some((path, extra)), _) => ("skip".to_string(), path_text(path), extra.clone()),
                (None, Some(entry)) => (
                    "target".to_string(),
                    path_text(&entry.listed),
                    String::new(),
                ),
                _ => (String::new(), String::new(), String::new()),
            })
            .collect(),
        groups: merged
            .iter()
            .enumerate()
            .map(|(index, target)| GroupPrint {
                names: target.names.iter().map(|name| path_text(name)).collect(),
                meta: target.meta,
                data: target.data.clone(),
                status: target.status.clone(),
                note: target.note.clone(),
                error: target.error.clone(),
                body: target.body.clone(),
                members: merged_members
                    .get(index)
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|member| entries.get(*member))
                    .map(|entry| {
                        (
                            path_text(&entry.listed),
                            entry.linked,
                            path_text(&entry.dest),
                        )
                    })
                    .collect(),
            })
            .collect(),
    };
    Ok(Plan {
        enrolled,
        report,
        groups: merged,
        fingerprint,
    })
}

fn need_to_be_writable(rows: &[Row]) -> Result<(), String> {
    decode_record(&record_payload("install", rows)?)?;
    for group in classify(rows, false)? {
        if let (Some(_), Some(path)) = (group.pin, group.paths.first()) {
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(path)
                .map_err(|_| format!("Profile is not writable at {}", path_text(path)))?;
        }
    }
    Ok(())
}

fn install_rows(plan: &mut Plan, history: &History) -> Vec<Row> {
    let mut rows = Vec::new();
    for target in plan.groups.iter_mut() {
        if target.status != "direct" {
            continue;
        }
        let first_name = target
            .names
            .first()
            .map(|name| path_text(name))
            .unwrap_or_default();
        if target
            .meta
            .is_some_and(|pin| usize::try_from(pin.2).unwrap_or(0) != target.direct_names.len())
        {
            target.keep_out(format!(
                "{first_name} has an unaccounted hard link; edit by hand or paste `aac-usage rules`"
            ));
            continue;
        }
        let outcome = (|| -> Result<(), String> {
            let body = target.body.clone().unwrap_or_default();
            let old = target.old.clone();
            let mut outputs: Vec<String> = Vec::new();
            for name in &target.direct_names {
                let prior = history.prior(name);
                let out = rule_edit(
                    old.as_deref().unwrap_or(""),
                    &[(SLOT.to_string(), Some(body.clone()))],
                    prior.as_deref(),
                )?;
                if !outputs.contains(&out) {
                    outputs.push(out);
                }
            }
            require(
                outputs.len() == 1,
                format!("Account history disagrees at {first_name}"),
            )?;
            target.new = outputs.into_iter().next();
            Ok(())
        })();
        if let Err(error) = outcome {
            target.status = "error".to_string();
            target.error = Some(error);
            continue;
        }
        if target.new.as_deref() == Some(target.old.as_deref().unwrap_or("")) {
            continue;
        }
        let own: Vec<Row> = target
            .direct_names
            .iter()
            .map(|name| Row {
                name: path_points(name),
                before: target.old.clone(),
                after: target.new.clone(),
            })
            .collect();
        match need_to_be_writable(&own) {
            Ok(()) => rows.extend(own),
            Err(error) => target.keep_out(error),
        }
    }
    rows
}

fn print_install(plan: &Plan, applied: bool, blocked_note: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut seen_direct: HashSet<usize> = HashSet::new();
    for row in &plan.report {
        if let Some((path, extra)) = &row.skip {
            lines.push(format!("{:<9} {} {}", "skip", path_text(path), extra));
            continue;
        }
        let Some(entry) = &row.entry else { continue };
        let Some(group) = plan.groups.get(entry.group) else {
            continue;
        };
        match group.status.as_str() {
            "managed" | "routed" => {
                lines.push(format!(
                    "{:<9} {}{}",
                    group.status,
                    path_text(&entry.listed),
                    group.note
                ));
            }
            "skip" | "error" => {
                lines.push(format!(
                    "{:<9} {} ({})",
                    group.status,
                    path_text(&entry.listed),
                    group.error.clone().unwrap_or_default()
                ));
            }
            _ => {
                let primary = !entry.linked && !seen_direct.contains(&entry.group);
                if primary {
                    seen_direct.insert(entry.group);
                }
                if !primary {
                    lines.push(format!("{:<9} {}", "linked", path_text(&entry.listed)));
                } else if group
                    .new
                    .as_ref()
                    .is_some_and(|new| new == group.old.as_deref().unwrap_or(""))
                {
                    lines.push(format!("{:<9} {}", "unchanged", path_text(&entry.listed)));
                } else if applied {
                    lines.push(format!("{:<9} {}", "updated", path_text(&entry.listed)));
                } else {
                    lines.push(format!(
                        "error     {} ({blocked_note})",
                        path_text(&entry.listed)
                    ));
                }
            }
        }
    }
    lines
}

fn install_with_guard(
    home: &Path,
    explicit: Option<&Path>,
    guard: &RuleFileGuard,
) -> (String, bool) {
    let mut failed = false;
    let mut digest: Option<String> = None;
    let mut applied = false;
    let mut blocked_note = "not written".to_string();
    let mut plan = match install_phase(home, explicit, guard) {
        Ok(plan) => plan,
        Err(error) => {
            return (
                format!("error     {} ({error})\n{CURSOR_LINE}\n", path_text(home)),
                true,
            );
        }
    };
    let mut history: Option<History> = None;
    let mut rows: Vec<Row> = Vec::new();
    let first_error = plan
        .groups
        .iter()
        .find(|group| group.status == "error")
        .and_then(|group| group.names.first().cloned());
    if let Some(first) = first_error {
        failed = true;
        blocked_note = format!("not written: preflight failed at {}", path_text(&first));
    } else {
        let staged = (|| -> Result<(History, Vec<Row>), String> {
            let loaded = History::load(home, None, false)?;
            let staged_rows = install_rows(&mut plan, &loaded);
            if let Some(first) = plan
                .groups
                .iter()
                .find(|group| group.status == "error")
                .and_then(|group| group.names.first().cloned())
            {
                return Err(format!(
                    "not written: preflight failed at {}",
                    path_text(&first)
                ));
            }
            Ok((loaded, staged_rows))
        })();
        match staged {
            Ok((loaded, staged_rows)) => {
                history = Some(loaded);
                rows = staged_rows;
            }
            Err(error) => {
                failed = true;
                blocked_note = error;
            }
        }
    }
    if !failed && let Some(loaded) = &history {
        let fingerprint = plan.fingerprint.clone();
        let home_owned = home.to_path_buf();
        let explicit_owned = explicit.map(Path::to_path_buf);
        let validate = move || -> Result<(), String> {
            require(
                install_phase(&home_owned, explicit_owned.as_deref(), guard)?.fingerprint
                    == fingerprint,
                "Targets, guides or notes changed since preflight",
            )
        };
        match apply(loaded, "install", &rows, &validate) {
            Ok(receipt) => {
                digest = receipt;
                applied = true;
            }
            Err(error) => {
                failed = true;
                blocked_note = error;
            }
        }
    }
    let mut out = String::new();
    for line in print_install(&plan, applied, &blocked_note) {
        out.push_str(&line);
        out.push('\n');
    }
    if let Some(digest) = digest {
        out.push_str(&format!("Receipt {digest}\n"));
    }
    out.push_str(CURSOR_LINE);
    out.push('\n');
    (out, failed)
}

fn home_from_env() -> Option<PathBuf> {
    home_from(|key| std::env::var_os(key))
}

#[cfg(windows)]
fn home_from(get: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    if let Some(profile) = get("USERPROFILE").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(profile));
    }
    let drive = get("HOMEDRIVE")?;
    let path = get("HOMEPATH")?;
    let mut joined = drive;
    joined.push(&path);
    Some(PathBuf::from(joined))
}

#[cfg(unix)]
fn home_from(get: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    match get("HOME") {
        Some(home) if home.is_empty() => Some(PathBuf::from("/")),
        Some(home) => Some(PathBuf::from(home)),
        None => aac_files::install_gate::home_in_passwd(None),
    }
}

#[cfg(test)]
pub(super) fn install_at(home: &Path, explicit: Option<&Path>) -> (String, bool) {
    let folders = mail_folders_for(explicit);
    match rule_file_guard(home, &folders) {
        Ok(guard) => install_with_guard(home, explicit, &guard),
        Err(error) => (format!("{error}\n"), true),
    }
}

pub(super) fn install(explicit: Option<&Path>) -> Result<(String, bool), String> {
    let home = home_from_env().ok_or("aac-usage: home unavailable")?;
    let resolved = py_resolve(&home);
    if !resolved.is_dir() {
        return Err(format!(
            "aac-usage: the home folder is not there: {}",
            path_text(&resolved)
        ));
    }
    let folders = mail_folders_for(explicit);
    let guard = rule_file_guard(&resolved, &folders)?;
    Ok(install_with_guard(&resolved, explicit, &guard))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_at(home: &Path) -> (String, bool) {
        install_at(&py_resolve(home), None)
    }

    fn temp_home() -> PathBuf {
        let root = tempfile::tempdir()
            .expect("valid offline rules fixture")
            .keep();
        py_resolve(&root)
    }

    fn put(home: &Path, rel: &str, data: &[u8]) -> PathBuf {
        let path = home.join(rel);
        std::fs::create_dir_all(path.parent().expect("parent"))
            .expect("valid offline rules fixture");
        std::fs::write(&path, data).expect("valid offline rules fixture");
        path
    }

    fn tree(home: &Path) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        let mut stack = vec![home.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let mut entries = std::fs::read_dir(&dir)
                .expect("valid offline rules fixture")
                .map(|entry| entry.expect("valid offline rules fixture").path())
                .collect::<Vec<_>>();
            entries.sort();
            for path in entries {
                let rel = path
                    .strip_prefix(home)
                    .expect("below home")
                    .to_string_lossy()
                    .to_string();
                if path.is_dir() && !is_link_path(&path) {
                    out.push((rel, Vec::new()));
                    stack.push(path);
                } else {
                    let data = if is_link_path(&path) {
                        format!(
                            "link:{}",
                            path_text(&std::fs::read_link(&path).unwrap_or_default())
                        )
                        .into_bytes()
                    } else {
                        std::fs::read(&path).unwrap_or_default()
                    };
                    out.push((rel, data));
                }
            }
        }
        out.sort();
        out
    }

    fn legacy() -> Vec<u8> {
        format!("{BEGIN}\nOld body\n{END}\n").into_bytes()
    }

    #[test]
    fn layout_constants_match_the_pinned_layout() {
        let raw = include_bytes!("../../tests/fixtures/layout.json");
        assert_eq!(
            aac_core::sha256_hex(raw),
            "db791d4ac0a0c3dba6aad99dc09a39896294c7d846eb658d8103a80951fa5d9e"
        );
        let spec: Value = serde_json::from_slice(raw).expect("pinned layout parses");
        assert_eq!(spec["key"], RULE_VERSION);
        assert_eq!(spec["opening"], RULE_OPENING);
        assert_eq!(spec["closing"], RULE_CLOSING);
        assert_eq!(spec["history"], RULE_HISTORY);
        assert_eq!(spec["backup"], RULE_BACKUP);
        assert_eq!(spec["done"], RULE_DONE);
        assert_eq!(spec["cancelled"], RULE_CANCELLED);
        assert_eq!(spec["lock"], RULE_LOCK);
        assert_eq!(spec["sequence"], format!("{:020}", 1));
        assert_eq!(spec["verbs"][0], RULE_VERBS[0]);
        assert_eq!(spec["verbs"][1], RULE_VERBS[1]);
        assert_eq!(spec["verbs"][2], RULE_VERBS[2]);
        let starts = spec["starts"].as_object().expect("starts object");
        assert_eq!(starts.len(), RULE_STARTS.len());
        for ((name, start), (pinned_name, pinned)) in RULE_STARTS.iter().zip(starts.iter()) {
            assert_eq!(*name, pinned_name.as_str());
            assert_eq!(Some(*start), pinned.as_str());
        }
    }

    #[test]
    fn placement_vectors_match_the_pinned_cases() {
        let raw = include_bytes!("../../tests/fixtures/layout-cases.json");
        assert_eq!(
            aac_core::sha256_hex(raw),
            "7f9c88a2937ea44ed54aee8cbb149694c5d757c504d853e04e5fc2c6c237eb35"
        );
        let cases: Value = serde_json::from_slice(raw).expect("pinned cases parse");
        let cases = cases.as_array().expect("cases array");
        assert_eq!(cases.len(), 280);
        let mut succeeded = 0usize;
        for case in cases {
            let name = case["name"].as_str().expect("case name").to_string();
            let body = case["body"].as_str().map(str::to_string);
            let existing = case["existing"].as_str().unwrap_or("");
            let recorded = case["recorded"].as_str();
            let expected = case["expected"].as_str();
            let actual = rule_edit(existing, &[(name, body.clone())], recorded).ok();
            assert_eq!(
                actual.as_deref(),
                expected,
                "case {}",
                case["case"].as_str().unwrap_or("?")
            );
            if let Some(actual) = actual {
                succeeded += 1;
                let again = rule_edit(
                    &actual,
                    &[(
                        case["name"].as_str().expect("case name").to_string(),
                        body.clone(),
                    )],
                    Some(actual.as_str()),
                )
                .expect("idempotent re-edit");
                assert_eq!(again, actual, "case {}", case["case"]);
            }
        }
        assert_eq!(succeeded, 236);
    }

    #[test]
    #[ignore = "needs the generated pool, which is not in the repository: set AAC_LAYOUT_POOL to a pool of 5000 or more cases on the computer that holds it (docs/release-process.md)"]
    fn placement_pool_matches_the_pinned_cases() {
        let path = std::env::var("AAC_LAYOUT_POOL")
            .expect("set AAC_LAYOUT_POOL to the pool file, or run the suite without --ignored");
        let raw = std::fs::read(&path).expect("pool file readable");
        let cases: Value = serde_json::from_slice(&raw).expect("pool parses");
        let cases = cases.as_array().expect("pool array");
        assert!(cases.len() >= 5000, "pool holds {} cases", cases.len());
        let mut succeeded = 0usize;
        for (index, case) in cases.iter().enumerate() {
            let edits = case["edits"]
                .as_array()
                .expect("edits array")
                .iter()
                .map(|edit| {
                    let pair = edit.as_array().expect("edit pair");
                    (
                        pair[0].as_str().expect("edit name").to_string(),
                        pair[1].as_str().map(str::to_string),
                    )
                })
                .collect::<Vec<_>>();
            let actual = rule_edit(
                case["existing"].as_str().unwrap_or(""),
                &edits,
                case["recorded"].as_str(),
            )
            .ok();
            if actual.is_some() {
                succeeded += 1;
            }
            assert_eq!(
                actual.as_deref(),
                case["expected"].as_str(),
                "pool case {index}"
            );
        }
        assert!(succeeded > 0);
    }

    #[test]
    fn utf8_errors_match_cpython_wording() {
        let cases: [(&[u8], &str); 6] = [
            (
                b"\x80\x81\n",
                "'utf-8' codec can't decode byte 0x80 in position 0: invalid start byte",
            ),
            (
                b"\xc2A",
                "'utf-8' codec can't decode byte 0xc2 in position 0: invalid continuation byte",
            ),
            (
                b"\xe0\xa0",
                "'utf-8' codec can't decode bytes in position 0-1: unexpected end of data",
            ),
            (
                b"\xed\xa0\x80",
                "'utf-8' codec can't decode byte 0xed in position 0: invalid continuation byte",
            ),
            (
                b"a\xc3",
                "'utf-8' codec can't decode byte 0xc3 in position 1: unexpected end of data",
            ),
            (
                b"\xe1\x80A",
                "'utf-8' codec can't decode bytes in position 0-1: invalid continuation byte",
            ),
        ];
        for (raw, want) in cases {
            assert_eq!(checked_text(raw).expect_err("invalid utf8"), want);
        }
        assert_eq!(
            checked_text(b"a\x00b").expect_err("nul"),
            "Expected a UTF-8 rules file without NUL"
        );
    }

    #[test]
    fn fresh_install_writes_section_journal_then_unchanged() {
        let home = temp_home();
        let claude = put(&home, ".claude/CLAUDE.md", b"# Mine\n- keep\n");
        std::fs::create_dir_all(home.join(".codex")).expect("fixture");
        let (out, failed) = run_at(&home);
        assert!(!failed, "{out}");
        assert!(out.contains("updated"), "{out}");
        assert!(out.contains("skip"), "{out}");
        assert!(out.contains("Receipt "), "{out}");
        let text = std::fs::read_to_string(&claude).expect("fixture");
        assert!(
            text.starts_with(&format!("{RULE_OPENING}\n{BEGIN}\n")),
            "{text}"
        );
        assert!(text.ends_with("# Mine\n- keep\n"), "{text}");
        let codex = home.join(".codex/AGENTS.md");
        assert!(
            std::fs::read_to_string(&codex)
                .expect("fixture")
                .starts_with(RULE_OPENING)
        );
        let txn = home.join(RULE_HISTORY).join(format!("{:020}", 1));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(home.join(RULE_HISTORY))
                    .expect("fixture")
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
            assert_eq!(
                std::fs::metadata(&txn)
                    .expect("fixture")
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
            assert_eq!(
                std::fs::metadata(txn.join("backup.json"))
                    .expect("fixture")
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        assert_eq!(
            std::fs::read(txn.join("done")).expect("fixture"),
            std::fs::read(txn.join("backup.json")).expect("fixture")
        );
        let before = tree(&home);
        let (out, failed) = run_at(&home);
        assert!(!failed, "{out}");
        assert!(out.contains("unchanged"), "{out}");
        assert!(!out.contains("Receipt "), "{out}");
        assert_eq!(tree(&home), before);
        let mut edited = std::fs::read(&claude).expect("fixture");
        edited.extend_from_slice(b"- later note\n");
        std::fs::write(&claude, edited).expect("fixture");
        let (out, failed) = run_at(&home);
        assert!(!failed, "{out}");
        assert!(out.contains("unchanged"), "{out}");
        assert!(
            std::fs::read_to_string(&claude)
                .expect("fixture")
                .ends_with("- later note\n")
        );
    }

    #[test]
    fn managed_starter_creates_nothing() {
        let home = temp_home();
        put(
            &home,
            ".claude/CLAUDE.md",
            b"<!-- agent-core: v1 -->\nCore\n<!-- agent-core: v1 end -->\n",
        );
        let (out, failed) = run_at(&home);
        assert!(!failed, "{out}");
        assert!(out.contains("managed"), "{out}");
        assert!(!home.join(RULE_HISTORY).exists());
    }

    #[test]
    fn legacy_pair_refuses_and_blocks_earlier_target() {
        let home = temp_home();
        let claude = put(&home, ".claude/CLAUDE.md", b"# Mine\n");
        let mut codex = b"# Theirs\n".to_vec();
        codex.extend(legacy());
        put(&home, ".codex/AGENTS.md", &codex);
        let before = tree(&home);
        let (out, failed) = run_at(&home);
        assert!(failed, "{out}");
        assert!(out.contains("agent-rules adopt"), "{out}");
        assert!(out.contains("not written: preflight failed at"), "{out}");
        assert_eq!(std::fs::read(&claude).expect("fixture"), b"# Mine\n");
        assert_eq!(tree(&home), before);
        assert!(!home.join(RULE_HISTORY).exists());
    }

    #[test]
    fn unowned_section_and_edited_slot_refuse() {
        let home = temp_home();
        let claude = put(&home, ".claude/CLAUDE.md", b"# Mine\n");
        let (out, failed) = run_at(&home);
        assert!(!failed, "{out}");
        let sectioned = std::fs::read(&claude).expect("fixture");
        let other = temp_home();
        put(&other, ".claude/CLAUDE.md", &sectioned);
        let (out, failed) = run_at(&other);
        assert!(failed, "{out}");
        assert!(out.contains("agent-rules"), "{out}");
        assert!(!other.join(RULE_HISTORY).exists());
        let edited = String::from_utf8(sectioned).expect("fixture").replacen(
            "AI account usage",
            "Edited usage",
            1,
        );
        std::fs::write(&claude, edited).expect("fixture");
        let (out, failed) = run_at(&home);
        assert!(failed, "{out}");
    }

    #[test]
    fn bad_files_refuse_without_writes() {
        let mut yaml_marker = b"---\n".to_vec();
        yaml_marker.extend(legacy());
        yaml_marker.extend_from_slice(b"...\n");
        let cases: Vec<Vec<u8>> = vec![
            b"---\nname: x\n".to_vec(),
            b"\x80\x81\n".to_vec(),
            b"a\x00b\n".to_vec(),
            yaml_marker,
        ];
        for data in cases {
            let home = temp_home();
            let path = put(&home, ".claude/CLAUDE.md", &data);
            let (out, failed) = run_at(&home);
            assert!(failed, "{out}");
            assert_eq!(std::fs::read(&path).expect("fixture"), data);
            assert!(!home.join(RULE_HISTORY).exists());
        }
    }

    #[test]
    fn guides_route_and_broken_starters_refuse() {
        let home = temp_home();
        put(
            &home,
            ".codex/AGENTS.md",
            b"<!-- pm-instructions: v2 start -->\nProject\n<!-- pm-instructions: v2 end -->\n",
        );
        let (out, failed) = run_at(&home);
        assert!(!failed, "{out}");
        assert!(out.contains("routed"), "{out}");
        assert!(!home.join(RULE_HISTORY).exists());
        put(
            &home,
            ".codex/AGENTS.md",
            b"<!-- agent-core: v1 -->\nCore\n",
        );
        let (out, failed) = run_at(&home);
        assert!(failed, "{out}");
    }

    #[test]
    fn migrated_home_routes_and_legacy_still_refuses() {
        let home = temp_home();
        let plain = put(&home, ".claude/CLAUDE.md", b"# Mine\n");
        std::fs::create_dir_all(home.join(".codex")).expect("fixture");
        put(&home, ".agent-guides/receipt.json", b"{}\n");
        let (out, failed) = run_at(&home);
        assert!(!failed, "{out}");
        assert!(out.contains("routed"), "{out}");
        assert_eq!(std::fs::read(&plain).expect("fixture"), b"# Mine\n");
        assert!(!home.join(".codex/AGENTS.md").exists());
        assert!(!home.join(RULE_HISTORY).exists());
        #[cfg(unix)]
        {
            std::fs::remove_file(home.join(".agent-guides/receipt.json")).expect("fixture");
            std::os::unix::fs::symlink(
                home.join("missing"),
                home.join(".agent-guides/receipt.json"),
            )
            .expect("fixture");
            let (out, failed) = run_at(&home);
            assert!(!failed, "{out}");
            assert!(out.contains("routed"), "{out}");
            assert!(!home.join(".codex/AGENTS.md").exists());
        }
        let other = temp_home();
        let mut legacy_home = b"# Mine\n".to_vec();
        legacy_home.extend(legacy());
        put(&other, ".claude/CLAUDE.md", &legacy_home);
        put(&other, ".agent-guides/receipt.json", b"{}\n");
        let (out, failed) = run_at(&other);
        assert!(failed, "{out}");
    }

    fn receipt_fixture(home: &Path) -> (PathBuf, PathBuf) {
        let root = home.join(RULE_HISTORY);
        let lock = root.join(RULE_LOCK);
        make_directory(&root).expect("fixture");
        make_directory(&lock).expect("fixture");
        (root, lock)
    }

    #[test]
    fn backup_directory_identity_rechecks_refuse_swaps_without_losing_contents() {
        let payload = b"[\"agent-sections-v1\",\"install\",[]]\n";
        for point in ["before-publication", "after-publication"] {
            let home = temp_home();
            let (root, lock) = receipt_fixture(&home);
            let child = root.join(format!("{:020}", 1));
            let staging = lock.join("start");
            let aside = lock.join("start-aside");
            let child_aside = root.join("child-aside");
            let calls = std::cell::Cell::new(0usize);
            let held = || -> Result<(), String> {
                let count = calls.get() + 1;
                calls.set(count);
                if point == "before-publication" && count == 2 {
                    std::fs::rename(&staging, &aside).map_err(io_string)?;
                    make_directory(&staging)?;
                }
                if point == "after-publication" && count == 3 {
                    std::fs::rename(&child, &child_aside).map_err(io_string)?;
                    make_directory(&child)?;
                }
                Ok(())
            };
            let result = begin_record(&root, &child, payload, &held);
            assert!(result.is_err(), "{point}");
            if point == "before-publication" {
                assert!(!child.exists());
                assert_eq!(
                    std::fs::read(aside.join(RULE_BACKUP)).expect("preserved backup"),
                    payload
                );
                assert!(member_names(&staging).expect("fixture").is_empty());
            } else {
                assert_eq!(
                    std::fs::read(child_aside.join(RULE_BACKUP)).expect("preserved backup"),
                    payload
                );
                assert!(member_names(&child).expect("fixture").is_empty());
            }
        }
    }

    #[test]
    fn status_receipt_identity_recheck_refuses_swap_without_losing_contents() {
        let payload = b"[\"agent-sections-v1\",\"install\",[]]\n";
        let home = temp_home();
        let (root, lock) = receipt_fixture(&home);
        let child = root.join(format!("{:020}", 1));
        make_directory(&child).expect("fixture");
        private_write(&child.join(RULE_BACKUP), payload).expect("fixture");
        let temporary = lock.join(RULE_DONE);
        let aside = lock.join("done-aside");
        let calls = std::cell::Cell::new(0usize);
        let held = || -> Result<(), String> {
            let count = calls.get() + 1;
            calls.set(count);
            if count == 2 {
                std::fs::rename(&temporary, &aside).map_err(io_string)?;
                private_write(&temporary, b"swapped receipt\n")?;
            }
            Ok(())
        };
        let result = deposit(&root, &child, RULE_DONE, payload, &held);
        assert!(result.is_err());
        assert_eq!(std::fs::read(&aside).expect("preserved receipt"), payload);
        assert_eq!(
            std::fs::read(child.join(RULE_DONE)).expect("swapped receipt"),
            b"swapped receipt\n"
        );
        assert_eq!(
            std::fs::read(child.join(RULE_BACKUP)).expect("intact backup"),
            payload
        );
    }

    #[test]
    fn checked_no_replace_preserves_identity_existing_targets_and_special_names() {
        let home = temp_home();
        let source = home.join("source spaced β");
        let moved = home.join("moved spaced β");
        let occupied = home.join("occupied spaced β");
        make_directory(&source).expect("fixture");
        make_directory(&occupied).expect("fixture");
        private_write(&source.join(RULE_BACKUP), b"payload\n").expect("fixture");
        let before = private_id(&source).expect("fixture");
        assert!(aac_files::rename_no_replace(&source, &occupied).is_err());
        assert_eq!(private_id(&source).expect("fixture"), before);
        assert!(member_names(&occupied).expect("fixture").is_empty());
        aac_files::rename_no_replace(&source, &moved).expect("publication");
        assert_eq!(private_id(&moved).expect("fixture"), before);
        assert!(!source.exists());
        assert_eq!(
            std::fs::read(moved.join(RULE_BACKUP)).expect("fixture"),
            b"payload\n"
        );

        let private = home.join("private receipts β");
        make_directory(&private).expect("fixture");
        let receipt = private.join("receipt spaced β");
        let receipt_moved = private.join("receipt moved β");
        let receipt_occupied = private.join("receipt occupied β");
        private_write(&receipt, b"receipt\n").expect("fixture");
        private_write(&receipt_occupied, b"occupied\n").expect("fixture");
        let file_before = rule_private(&receipt, false).expect("fixture");
        assert!(aac_files::rename_no_replace(&receipt, &receipt_occupied).is_err());
        assert_eq!(rule_private(&receipt, false).expect("fixture"), file_before);
        assert_eq!(
            std::fs::read(&receipt_occupied).expect("fixture"),
            b"occupied\n"
        );
        aac_files::rename_no_replace(&receipt, &receipt_moved).expect("receipt publication");
        assert_eq!(
            rule_private(&receipt_moved, false).expect("fixture"),
            file_before
        );
        assert_eq!(
            std::fs::read(&receipt_moved).expect("fixture"),
            b"receipt\n"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_direct_contention_interruption_intact_receipt_and_cleanup() {
        let home = temp_home().join("windows spaced β home");
        std::fs::create_dir_all(&home).expect("fixture");
        let root = home.join(RULE_HISTORY);
        make_directory(&root).expect("fixture");
        let guard = WriterGuard::claim(&root).expect("first owner");
        assert!(WriterGuard::claim(&root).is_err());
        guard.held().expect("owner valid");
        drop(guard);
        assert!(!root.join(RULE_LOCK).exists());

        let receipt_dir = root.join(format!("{:020}", 1));
        make_directory(&receipt_dir).expect("fixture");
        private_write(&receipt_dir.join(RULE_BACKUP), b"earlier payload\n").expect("fixture");
        private_write(&receipt_dir.join(RULE_DONE), b"earlier payload\n").expect("fixture");
        let lock = root.join(RULE_LOCK);
        make_directory(&lock).expect("fixture");
        private_write(&lock.join(RULE_WRITER), &random_token().expect("fixture")).expect("fixture");
        let staged = lock.join("start");
        make_directory(&staged).expect("fixture");
        private_write(&staged.join(RULE_BACKUP), b"interrupted payload\n").expect("fixture");
        let before = tree(&home);
        assert!(WriterGuard::claim(&root).is_err());
        assert_eq!(tree(&home), before);
        assert_eq!(
            std::fs::read(receipt_dir.join(RULE_BACKUP)).expect("fixture"),
            b"earlier payload\n"
        );
        assert_eq!(
            std::fs::read(receipt_dir.join(RULE_DONE)).expect("fixture"),
            b"earlier payload\n"
        );
        assert_eq!(
            std::fs::read(staged.join(RULE_BACKUP)).expect("fixture"),
            b"interrupted payload\n"
        );
    }

    #[cfg(windows)]
    fn windows_pin(path: &Path) -> Pin {
        let meta = std::fs::symlink_metadata(path).expect("valid offline rules fixture");
        meta_pin(path, &meta).expect("windows identity")
    }

    #[cfg(windows)]
    #[test]
    fn windows_directory_pin_is_nonzero() {
        let home = temp_home();
        let directory = home.join("real-directory");
        std::fs::create_dir(&directory).expect("valid offline rules fixture");
        let pin = windows_pin(&directory);
        assert_ne!(pin.0, 0);
        assert_ne!(pin.1, 0);
        assert_ne!(pin.2, 0);
    }

    #[cfg(windows)]
    #[test]
    fn windows_single_link_files_have_distinct_identities() {
        let home = temp_home();
        let first = put(&home, "first.md", b"first\n");
        let second = put(&home, "second.md", b"second\n");
        let first_pin = windows_pin(&first);
        let second_pin = windows_pin(&second);
        assert_ne!((first_pin.0, first_pin.1), (second_pin.0, second_pin.1));
        assert_eq!(first_pin.2, 1);
        assert_eq!(second_pin.2, 1);
    }

    #[cfg(windows)]
    #[test]
    fn windows_hardlinked_names_share_identity_and_links() {
        let home = temp_home();
        let first = put(&home, "first.md", b"same\n");
        let second = home.join("second.md");
        std::fs::hard_link(&first, &second).expect("valid offline rules fixture");
        let first_pin = windows_pin(&first);
        let second_pin = windows_pin(&second);
        assert_eq!((first_pin.0, first_pin.1), (second_pin.0, second_pin.1));
        assert_eq!(first_pin.2, 2);
        assert_eq!(second_pin.2, 2);
    }

    #[cfg(windows)]
    #[test]
    fn windows_missing_identity_refuses() {
        let home = temp_home();
        let missing = home.join("missing.md");
        assert!(aac_files::open_no_follow(&missing, false).is_err());
        assert!(rule_private(&missing, false).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn windows_replacement_fails_bound() {
        let home = temp_home();
        let path = put(&home, "profile.toml", b"before\n");
        let original = windows_pin(&path);
        let file = std::fs::File::open(&path).expect("valid offline rules fixture");
        let moved = home.join("moved.toml");
        std::fs::rename(&path, &moved).expect("valid offline rules fixture");
        std::fs::write(&path, b"replacement\n").expect("valid offline rules fixture");
        assert!(bound(&path, &file, original).is_err());
        let current = profile_state(&path)
            .expect("replacement identity")
            .expect("replacement exists");
        assert!(bound(&path, &file, current).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_alias_is_linked_and_foreign_link_refuses_all() {
        let home = temp_home();
        let claude = put(&home, ".claude/CLAUDE.md", b"# Mine\n");
        std::fs::create_dir_all(home.join(".codex")).expect("fixture");
        std::os::unix::fs::symlink(&claude, home.join(".codex/AGENTS.md")).expect("fixture");
        let (out, failed) = run_at(&home);
        assert!(!failed, "{out}");
        assert!(out.contains("linked"), "{out}");
        assert!(home.join(".codex/AGENTS.md").is_symlink());
        assert!(
            std::fs::read_to_string(&claude)
                .expect("fixture")
                .starts_with(RULE_OPENING)
        );
        let payload = std::fs::read(
            home.join(RULE_HISTORY)
                .join(format!("{:020}", 1))
                .join("backup.json"),
        )
        .expect("fixture");
        let (_, rows) = decode_record(&payload).expect("journal decodes");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, path_points(&claude));
        let other = temp_home();
        let outside = put(&other, "outside.md", b"# Outside\n");
        std::fs::create_dir_all(other.join(".claude")).expect("fixture");
        std::os::unix::fs::symlink(&outside, other.join(".claude/CLAUDE.md")).expect("fixture");
        let good = put(&other, ".codex/AGENTS.md", b"# Good\n");
        let (out, failed) = run_at(&other);
        assert!(failed, "{out}");
        assert_eq!(std::fs::read(&outside).expect("fixture"), b"# Outside\n");
        assert_eq!(std::fs::read(&good).expect("fixture"), b"# Good\n");
        assert!(!other.join(RULE_HISTORY).exists());
    }

    #[test]
    fn hardlink_aliases_once_each_and_unaccounted_refuses() {
        let home = temp_home();
        let claude = put(&home, ".claude/CLAUDE.md", b"# Mine\n");
        let codex = home.join(".codex/AGENTS.md");
        std::fs::create_dir_all(codex.parent().expect("parent")).expect("fixture");
        std::fs::hard_link(&claude, &codex).expect("fixture");
        let (out, failed) = run_at(&home);
        assert!(!failed, "{out}");
        assert!(out.contains("linked"), "{out}");
        let payload = std::fs::read(
            home.join(RULE_HISTORY)
                .join(format!("{:020}", 1))
                .join("backup.json"),
        )
        .expect("fixture");
        let (_, rows) = decode_record(&payload).expect("journal decodes");
        assert_eq!(rows.len(), 2);
        let extra = home.join("extra.md");
        std::fs::hard_link(&claude, &extra).expect("fixture");
        let mut edited = std::fs::read(&claude).expect("fixture");
        edited.extend_from_slice(b"- note\n");
        std::fs::write(&claude, edited).expect("fixture");
        let (out, failed) = run_at(&home);
        assert!(failed, "{out}");
        assert!(out.contains("unaccounted hard link"), "{out}");
    }

    #[test]
    fn codex_t3_absent_never_created_but_present_updated_and_per_account() {
        let home = temp_home();
        std::fs::create_dir_all(home.join(".codex-t3")).expect("fixture");
        put(&home, ".claude/CLAUDE.md", b"# Mine\n");
        let account = put(&home, ".claude-t3/first/CLAUDE.md", b"# Account\n");
        let (out, failed) = run_at(&home);
        assert!(!failed, "{out}");
        assert!(!home.join(".codex-t3/AGENTS.override.md").exists());
        assert!(
            std::fs::read_to_string(&account)
                .expect("fixture")
                .starts_with(RULE_OPENING)
        );
        let present = put(&home, ".codex-t3/AGENTS.override.md", b"# Override\n");
        let (out, failed) = run_at(&home);
        assert!(!failed, "{out}");
        assert!(
            std::fs::read_to_string(&present)
                .expect("fixture")
                .starts_with(RULE_OPENING)
        );
    }

    #[cfg(unix)]
    const PYTHON_HOLDER: &str = r#"
import sys
import time
from pathlib import Path
home = Path(sys.argv[1]).resolve()
ready = Path(sys.argv[2])
release = Path(sys.argv[3])
writer = Path(sys.argv[4])
namespace = {"__file__": str(writer), "__name__": "aac_usage_holder", "__doc__": ""}
exec(compile(writer.read_bytes(), str(writer), "exec"), namespace)
history = namespace["RuleHistory"](home)
with history.lock() as held:
    held()
    ready.write_text("ready\n")
    deadline = time.monotonic() + 30
    while not release.exists() and time.monotonic() < deadline:
        time.sleep(0.02)
print("released")
"#;

    #[cfg(unix)]
    const PYTHON_PROBE: &str = r#"
import errno
import fcntl
import os
import re
import sys
from pathlib import Path
home = Path(sys.argv[1]).resolve()
marker = home / ".agent-rules-history-v1" / "writing" / "writer-v1"
raw = marker.read_bytes() if marker.exists() else b""
print("valid" if re.fullmatch(rb"rule-guard-v1 [a-f0-9]{64}\n", raw) else "invalid")
try:
    fd = os.open(marker, os.O_RDWR | os.O_NOFOLLOW)
except OSError:
    print("open-error")
    raise SystemExit(2)
try:
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError as error:
        print("busy" if error.errno in (errno.EAGAIN, errno.EWOULDBLOCK, errno.EACCES) else "error")
    else:
        print("free")
finally:
    os.close(fd)
"#;

    #[cfg(unix)]
    fn python_writer() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/agent-usage/aac-usage")
            .canonicalize()
            .expect("python rules writer fixture")
    }

    #[cfg(unix)]
    fn timed_python() -> std::process::Command {
        if cfg!(target_os = "macos") {
            std::process::Command::new("python3")
        } else {
            let mut command = std::process::Command::new("timeout");
            command.arg("10").arg("python3");
            command
        }
    }

    #[cfg(unix)]
    fn python_install(home: &Path) -> std::process::Output {
        timed_python()
            .arg("-IB")
            .arg(python_writer())
            .arg("install-rules")
            .env("HOME", home)
            .env("USERPROFILE", home)
            .output()
            .expect("python writer process completes")
    }

    #[cfg(unix)]
    fn python_probe(home: &Path) -> std::process::Output {
        timed_python()
            .arg("-IB")
            .arg("-c")
            .arg(PYTHON_PROBE)
            .arg(home)
            .output()
            .expect("python lock probe completes")
    }

    #[cfg(unix)]
    fn spawn_python_holder(home: &Path, control: &Path) -> std::process::Child {
        std::process::Command::new("python3")
            .arg("-IB")
            .arg("-c")
            .arg(PYTHON_HOLDER)
            .arg(home)
            .arg(control.join("ready"))
            .arg(control.join("release"))
            .arg(python_writer())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("python lock holder starts")
    }

    #[cfg(unix)]
    fn wait_for_path(path: &Path, message: &str) {
        let started = std::time::Instant::now();
        while !path.exists() {
            assert!(
                started.elapsed() < std::time::Duration::from_secs(10),
                "{message}"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[cfg(unix)]
    fn finish_child(child: &mut std::process::Child, message: &str) -> std::process::ExitStatus {
        let started = std::time::Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return status,
                Ok(None) => {}
                Err(error) => panic!("{message}: {error}"),
            }
            if started.elapsed() >= std::time::Duration::from_secs(10) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{message}");
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[cfg(unix)]
    struct ReleaseSender(std::sync::mpsc::Sender<()>);

    #[cfg(unix)]
    impl Drop for ReleaseSender {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }

    #[cfg(unix)]
    struct ReleaseFile(PathBuf);

    #[cfg(unix)]
    impl Drop for ReleaseFile {
        fn drop(&mut self) {
            let _ = std::fs::write(&self.0, b"release\n");
        }
    }

    #[cfg(unix)]
    fn stage_entries(home: &Path) -> Vec<String> {
        let mut out = Vec::new();
        for entry in std::fs::read_dir(home)
            .expect("valid offline rules fixture")
            .flatten()
        {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with(".agent-rules-slot-") {
                out.push(name);
            }
        }
        out
    }

    #[cfg(unix)]
    fn output_text(output: &std::process::Output) -> String {
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    }

    #[cfg(unix)]
    #[test]
    fn native_writer_claim_excludes_python_and_releases_cleanly() {
        let home = temp_home();
        let claude = put(&home, ".claude/CLAUDE.md", b"# Mine\n");
        let history = History::load(&home, None, false).expect("empty history");
        let (ready_send, ready) = std::sync::mpsc::channel();
        let (release_send, release) = std::sync::mpsc::channel();
        let (done_send, done) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let result = history.with_lock(|held| {
                held()?;
                ready_send
                    .send(())
                    .map_err(|_| "native holder readiness failed".to_string())?;
                release
                    .recv()
                    .map_err(|_| "native holder release failed".to_string())?;
                held()
            });
            done_send.send(result).expect("native holder result sends");
        });
        ready
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("native holder became ready");
        let release_once = ReleaseSender(release_send);
        let active = tree(&home);
        let refusal = python_install(&home);
        let probe = python_probe(&home);
        let after_refusal = tree(&home);
        drop(release_once);
        let result = done
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("native holder finished");
        worker.join().expect("native holder joined");
        assert!(result.is_ok(), "native holder result: {result:?}");
        assert_eq!(active, after_refusal);
        assert!(!refusal.status.success(), "{}", output_text(&refusal));
        let probe_text = output_text(&probe);
        assert!(probe_text.contains("valid"), "{probe_text}");
        assert!(probe_text.contains("busy"), "{probe_text}");
        assert_eq!(std::fs::read(&claude).expect("fixture"), b"# Mine\n");
        assert!(stage_entries(&home).is_empty());
        assert!(!home.join(RULE_HISTORY).join(RULE_LOCK).exists());
        let installed = python_install(&home);
        assert!(installed.status.success(), "{}", output_text(&installed));
        assert!(
            std::fs::read_to_string(&claude)
                .expect("fixture")
                .starts_with(RULE_OPENING)
        );
    }

    #[cfg(unix)]
    #[test]
    fn python_writer_claim_excludes_native_and_releases_cleanly() {
        let home = temp_home();
        let claude = put(&home, ".claude/CLAUDE.md", b"# Mine\n");
        let control = tempfile::tempdir().expect("control fixture");
        let mut child = spawn_python_holder(&home, control.path());
        let release_once = ReleaseFile(control.path().join("release"));
        wait_for_path(&control.path().join("ready"), "python holder became ready");
        let active = tree(&home);
        let (native_out, native_failed) = run_at(&home);
        let direct_claim = WriterGuard::claim(&home.join(RULE_HISTORY));
        let probe = python_probe(&home);
        let after_refusal = tree(&home);
        drop(release_once);
        let status = finish_child(&mut child, "python holder finished");
        assert!(status.success());
        assert!(native_failed, "{native_out}");
        assert!(direct_claim.is_err());
        assert_eq!(active, after_refusal);
        let probe_text = output_text(&probe);
        assert!(probe_text.contains("valid"), "{probe_text}");
        assert!(probe_text.contains("busy"), "{probe_text}");
        assert_eq!(std::fs::read(&claude).expect("fixture"), b"# Mine\n");
        assert!(!home.join(RULE_HISTORY).join(RULE_LOCK).exists());
        let (out, failed) = run_at(&home);
        assert!(!failed, "{out}");
        assert!(
            std::fs::read_to_string(&claude)
                .expect("fixture")
                .starts_with(RULE_OPENING)
        );
    }

    #[cfg(unix)]
    #[test]
    fn native_interrupted_owner_fixture() {
        let Some(home) = std::env::var_os("AAC_AR46_HOLDER_HOME").map(PathBuf::from) else {
            return;
        };
        let Some(ready) = std::env::var_os("AAC_AR46_HOLDER_READY").map(PathBuf::from) else {
            return;
        };
        let history = History::load(&home, None, false).expect("empty history");
        let result: Result<(), String> = history.with_lock(move |held| {
            held()?;
            std::fs::write(&ready, b"ready\n").map_err(io_string)?;
            loop {
                std::thread::sleep(std::time::Duration::from_secs(3600));
            }
        });
        result.expect("native interrupted holder fixture");
    }

    #[cfg(unix)]
    fn spawn_native_holder(home: &Path, control: &Path) -> std::process::Child {
        let current = std::env::current_exe().expect("current test binary");
        std::process::Command::new(current)
            .arg("--exact")
            .arg("reader::rules::tests::native_interrupted_owner_fixture")
            .env("AAC_AR46_HOLDER_HOME", home)
            .env("AAC_AR46_HOLDER_READY", control.join("ready"))
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("native lock holder starts")
    }

    #[cfg(unix)]
    fn interrupted_lock_proof(home: &Path) {
        let probe = python_probe(home);
        let before = tree(home);
        let (native_out, native_failed) = run_at(home);
        let python_refusal = python_install(home);
        let after = tree(home);
        assert!(native_failed, "{native_out}");
        assert!(
            !python_refusal.status.success(),
            "{}",
            output_text(&python_refusal)
        );
        assert_eq!(before, after);
        let probe_text = output_text(&probe);
        assert!(probe_text.contains("valid"), "{probe_text}");
        assert!(probe_text.contains("free"), "{probe_text}");
        let entries = member_names(&home.join(RULE_HISTORY).join(RULE_LOCK)).expect("lock entries");
        assert_eq!(entries, vec![RULE_WRITER.to_string()]);
        assert!(stage_entries(home).is_empty());
    }

    #[cfg(unix)]
    const PYTHON_GUARD_ACTION: &str = r#"
import json
import sys
from pathlib import Path
home = Path(sys.argv[1]).resolve()
writer = Path(sys.argv[2])
action = sys.argv[3]
namespace = {"__file__": str(writer), "__name__": "aac_usage_guard_action", "__doc__": ""}
exec(compile(writer.read_bytes(), str(writer), "exec"), namespace)
try:
    pending = None
    pin = None
    if action == "inspect":
        pin, pending = namespace["rule_interruption"](home)
    elif action == "archive":
        pin, pending = namespace["rule_interruption"](home, sys.argv[4])
    elif action == "recover":
        history = namespace["RuleHistory"](home, pending=True)
        namespace["rule_recover"](history, sys.argv[4], lambda: None)
    elif action == "undo":
        history = namespace["RuleHistory"](home)
        rows = history.undo_rows(sys.argv[4])
        namespace["rule_apply"](history, "undo", rows, lambda: None)
    else:
        raise ValueError("unknown guard action")
    print(json.dumps({"ok": True, "pin": pin, "pending": pending}))
except BaseException as error:
    print(json.dumps({"ok": False, "error": type(error).__name__ + ": " + str(error)}))
    raise SystemExit(1)
"#;

    #[cfg(unix)]
    fn python_guard_action(home: &Path, action: &str, digest: Option<&str>) -> (Value, String) {
        let mut command = timed_python();
        command
            .arg("-IB")
            .arg("-c")
            .arg(PYTHON_GUARD_ACTION)
            .arg(home)
            .arg(python_writer())
            .arg(action);
        if let Some(digest) = digest {
            command.arg(digest);
        }
        let output = command.output().expect("python guard action completes");
        let text = output_text(&output);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let line = stdout.lines().last().unwrap_or_default();
        let value = serde_json::from_str(line)
            .unwrap_or_else(|_| panic!("python guard action json: {text}"));
        (value, text)
    }

    #[cfg(unix)]
    fn spawn_interrupted_apply(home: &Path, stage: &str, mode: &str) -> std::process::Child {
        let current = std::env::current_exe().expect("current test binary");
        std::process::Command::new(current)
            .arg("--exact")
            .arg("reader::rules::tests::native_interrupted_apply_fixture")
            .env("AAC_AR46_APPLY_HOME", home)
            .env("AAC_AR46_APPLY_MODE", mode)
            .env("AAC_AR46_INTERRUPT_AT", stage)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("interrupted apply fixture starts")
    }

    #[cfg(unix)]
    #[test]
    fn native_interrupted_apply_fixture() {
        let Some(home) = std::env::var_os("AAC_AR46_APPLY_HOME").map(PathBuf::from) else {
            return;
        };
        let Some(mode) = std::env::var("AAC_AR46_APPLY_MODE").ok() else {
            return;
        };
        let stage = std::env::var("AAC_AR46_INTERRUPT_AT").unwrap_or_default();
        if stage == "cancelled" || stage == "cancel-final" {
            WRITE_CALLS.with(|cell| cell.set(0));
            FAIL_WRITE_ON.with(|cell| cell.set(2));
        }
        if mode == "undo" {
            let history = History::load(&home, None, false).expect("fixture history");
            let (_, rows) = history.active.last().expect("fixture active transaction");
            let undo = inverse_rows(rows);
            let _ = apply(&history, "undo", &undo, &|| Ok(()));
        } else {
            let _ = run_at(&home);
        }
    }

    #[cfg(unix)]
    fn transaction_dirs(home: &Path) -> Vec<PathBuf> {
        let root = home.join(RULE_HISTORY);
        let mut out = Vec::new();
        if let Ok(entries) = std::fs::read_dir(root) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.chars().all(|ch| ch.is_ascii_digit()) {
                    out.push(entry.path());
                }
            }
        }
        out.sort();
        out
    }

    #[cfg(unix)]
    fn guard_error(home: &Path, action: &str, digest: Option<&str>) -> String {
        let (value, text) = python_guard_action(home, action, digest);
        assert_eq!(value["ok"], Value::Bool(false), "{text}");
        value["error"].as_str().expect("guard error").to_string()
    }

    #[cfg(unix)]
    fn guard_ok(home: &Path, action: &str, digest: Option<&str>) -> Value {
        let (value, text) = python_guard_action(home, action, digest);
        assert_eq!(value["ok"], Value::Bool(true), "{text}");
        value
    }

    #[cfg(unix)]
    fn install_fixture(home: &Path) -> (PathBuf, PathBuf, Vec<u8>, Vec<u8>) {
        let claude = put(home, ".claude/CLAUDE.md", b"# Mine\n");
        let codex = put(home, ".codex/AGENTS.md", b"# Theirs\n");
        (claude, codex, b"# Mine\n".to_vec(), b"# Theirs\n".to_vec())
    }

    #[cfg(unix)]
    fn assert_lock_shape(home: &Path, stage: &str, transaction: &Path) {
        let lock = home.join(RULE_HISTORY).join(RULE_LOCK);
        assert!(lock.is_dir(), "{stage}");
        assert!(lock.join(RULE_WRITER).is_file(), "{stage}");
        let staged = lock.join("start");
        match stage {
            "acquired" | "published" | "cancel-final" => {
                assert!(!staged.exists(), "{stage}");
            }
            "start" => {
                assert!(staged.is_dir(), "{stage}");
                assert!(
                    member_names(&staged).expect("fixture").is_empty(),
                    "{stage}"
                );
            }
            "staged" | "backup-publication" => {
                assert!(staged.join(RULE_BACKUP).is_file(), "{stage}");
            }
            "done" | "cancelled" => {
                assert!(lock.join(stage).is_file(), "{stage}");
            }
            _ => {}
        }
        if matches!(stage, "ready" | "wrote1" | "wrote2" | "done" | "cancelled") {
            assert!(transaction.join(RULE_BACKUP).is_file(), "{stage}");
            assert!(!transaction.join(RULE_DONE).exists(), "{stage}");
            assert!(!transaction.join(RULE_CANCELLED).exists(), "{stage}");
        }
        if stage == "published" {
            assert!(transaction.join(RULE_DONE).is_file(), "{stage}");
        }
        if stage == "cancel-final" {
            assert!(transaction.join(RULE_CANCELLED).is_file(), "{stage}");
        }
    }

    #[cfg(unix)]
    fn interrupted_install_proof(stage: &str) {
        let home = temp_home();
        let (claude, codex, claude_before, codex_before) = install_fixture(&home);
        let mut child = spawn_interrupted_apply(&home, stage, "install");
        let status = finish_child(&mut child, "interrupted install stopped");
        assert_eq!(status.code(), Some(74), "{stage}");
        let transactions = transaction_dirs(&home);
        let transaction = transactions
            .last()
            .cloned()
            .unwrap_or_else(|| home.join("missing"));
        assert_lock_shape(&home, stage, &transaction);
        let crashed = tree(&home);
        let (native_out, native_failed) = run_at(&home);
        let python_refusal = python_install(&home);
        assert!(native_failed, "{stage}: {native_out}");
        assert!(
            !python_refusal.status.success(),
            "{stage}: {}",
            output_text(&python_refusal)
        );
        assert_eq!(tree(&home), crashed, "{stage}");
        let inspected = guard_ok(&home, "inspect", None);
        let pin = inspected["pin"]
            .as_str()
            .expect("interruption pin")
            .to_string();
        assert_eq!(pin.len(), 64, "{stage}");
        let has_pending = matches!(stage, "ready" | "wrote1" | "wrote2" | "done" | "cancelled");
        assert_eq!(
            inspected["pending"].is_string(),
            has_pending,
            "{stage}: {inspected}"
        );
        let wrong = "0".repeat(64);
        let error = guard_error(&home, "archive", Some(&wrong));
        assert!(
            error.contains("Verify the current interruption"),
            "{stage}: {error}"
        );
        assert_eq!(tree(&home), crashed, "{stage}");
        let archived = guard_ok(&home, "archive", Some(&pin));
        assert_eq!(archived["pin"].as_str(), Some(pin.as_str()), "{stage}");
        assert!(!home.join(RULE_HISTORY).join(RULE_LOCK).exists(), "{stage}");
        let archive = home.join(".agent-rules-interruptions-v1").join(&pin);
        assert!(archive.join(RULE_WRITER).is_file(), "{stage}");
        if has_pending {
            let receipt = inspected["pending"]
                .as_str()
                .expect("pending receipt")
                .to_string();
            let error = guard_error(&home, "recover", Some(&wrong));
            assert!(
                error.contains("Confirm the exact pending transaction"),
                "{stage}: {error}"
            );
            guard_ok(&home, "recover", Some(&receipt));
            assert!(transaction.join(RULE_CANCELLED).is_file(), "{stage}");
            assert!(!transaction.join(RULE_DONE).exists(), "{stage}");
            assert_eq!(
                std::fs::read(&claude).expect("fixture"),
                claude_before,
                "{stage}"
            );
            assert_eq!(
                std::fs::read(&codex).expect("fixture"),
                codex_before,
                "{stage}"
            );
        } else if stage == "published" {
            let payload = std::fs::read(transaction.join(RULE_BACKUP)).expect("fixture");
            let receipt = aac_core::sha256_hex(&payload);
            guard_ok(&home, "undo", Some(&receipt));
            assert_eq!(
                std::fs::read(&claude).expect("fixture"),
                claude_before,
                "{stage}"
            );
            assert_eq!(
                std::fs::read(&codex).expect("fixture"),
                codex_before,
                "{stage}"
            );
        } else if stage == "cancel-final" {
            assert_eq!(
                std::fs::read(&claude).expect("fixture"),
                claude_before,
                "{stage}"
            );
            assert_eq!(
                std::fs::read(&codex).expect("fixture"),
                codex_before,
                "{stage}"
            );
        } else {
            assert!(
                !transaction.exists() || transaction.join(RULE_BACKUP).exists(),
                "{stage}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn interrupted_install_states_interoperate_with_python() {
        for stage in [
            "acquired",
            "start",
            "staged",
            "backup-publication",
            "ready",
            "wrote1",
            "wrote2",
            "done",
            "published",
            "cancelled",
            "cancel-final",
        ] {
            interrupted_install_proof(stage);
        }
    }

    #[cfg(unix)]
    #[test]
    fn interrupted_undo_states_interoperate_with_python() {
        for stage in ["ready", "wrote1", "done", "published"] {
            let home = temp_home();
            let (claude, codex, claude_before, codex_before) = install_fixture(&home);
            let (out, failed) = run_at(&home);
            assert!(!failed, "{stage}: {out}");
            let claude_installed = std::fs::read(&claude).expect("fixture");
            let codex_installed = std::fs::read(&codex).expect("fixture");
            let mut child = spawn_interrupted_apply(&home, stage, "undo");
            let status = finish_child(&mut child, "interrupted undo stopped");
            assert_eq!(status.code(), Some(74), "{stage}");
            let transaction = transaction_dirs(&home)
                .last()
                .cloned()
                .expect("undo transaction");
            assert_lock_shape(&home, stage, &transaction);
            let crashed = tree(&home);
            let (native_out, native_failed) = run_at(&home);
            assert!(native_failed, "{stage}: {native_out}");
            assert_eq!(tree(&home), crashed, "{stage}");
            let inspected = guard_ok(&home, "inspect", None);
            let pin = inspected["pin"]
                .as_str()
                .expect("interruption pin")
                .to_string();
            let has_pending = stage != "published";
            assert_eq!(
                inspected["pending"].is_string(),
                has_pending,
                "{stage}: {inspected}"
            );
            guard_ok(&home, "archive", Some(&pin));
            if has_pending {
                let receipt = inspected["pending"]
                    .as_str()
                    .expect("pending receipt")
                    .to_string();
                guard_ok(&home, "recover", Some(&receipt));
                assert_eq!(
                    std::fs::read(&claude).expect("fixture"),
                    claude_installed,
                    "{stage}"
                );
                assert_eq!(
                    std::fs::read(&codex).expect("fixture"),
                    codex_installed,
                    "{stage}"
                );
            } else {
                assert_eq!(
                    std::fs::read(&claude).expect("fixture"),
                    claude_before,
                    "{stage}"
                );
                assert_eq!(
                    std::fs::read(&codex).expect("fixture"),
                    codex_before,
                    "{stage}"
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn unknown_interrupted_contents_stay_preserved_and_blocked() {
        let home = temp_home();
        install_fixture(&home);
        let mut child = spawn_interrupted_apply(&home, "staged", "install");
        let status = finish_child(&mut child, "interrupted fixture stopped");
        assert_eq!(status.code(), Some(74));
        let foreign = home
            .join(RULE_HISTORY)
            .join(RULE_LOCK)
            .join("start")
            .join("foreign");
        std::fs::write(&foreign, b"preserve\n").expect("fixture");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&foreign, std::fs::Permissions::from_mode(0o600))
                .expect("fixture");
        }
        let crashed = tree(&home);
        let error = guard_error(&home, "inspect", None);
        assert!(error.contains("Inconsistent staged backup"), "{error}");
        let (native_out, native_failed) = run_at(&home);
        let python_refusal = python_install(&home);
        assert!(native_failed, "{native_out}");
        assert!(
            !python_refusal.status.success(),
            "{}",
            output_text(&python_refusal)
        );
        assert_eq!(tree(&home), crashed);
        assert_eq!(std::fs::read(&foreign).expect("fixture"), b"preserve\n");
    }

    #[cfg(unix)]
    #[test]
    fn interrupted_python_owner_releases_claim_without_takeover() {
        let home = temp_home();
        put(&home, ".claude/CLAUDE.md", b"# Mine\n");
        let control = tempfile::tempdir().expect("control fixture");
        let mut child = spawn_python_holder(&home, control.path());
        wait_for_path(&control.path().join("ready"), "python holder became ready");
        child.kill().expect("python holder interrupted");
        finish_child(&mut child, "python holder stopped");
        interrupted_lock_proof(&home);
    }

    #[cfg(unix)]
    #[test]
    fn interrupted_native_owner_releases_claim_without_takeover() {
        let home = temp_home();
        put(&home, ".claude/CLAUDE.md", b"# Mine\n");
        let control = tempfile::tempdir().expect("control fixture");
        let mut child = spawn_native_holder(&home, control.path());
        wait_for_path(&control.path().join("ready"), "native holder became ready");
        child.kill().expect("native holder interrupted");
        finish_child(&mut child, "native holder stopped");
        interrupted_lock_proof(&home);
    }

    #[cfg(unix)]
    #[test]
    fn moving_writer_directory_breaks_owner_validation_without_cleanup() {
        let home = temp_home();
        let claude = put(&home, ".claude/CLAUDE.md", b"# Mine\n");
        let history = History::load(&home, None, false).expect("empty history");
        let (ready_send, ready) = std::sync::mpsc::channel();
        let (release_send, release) = std::sync::mpsc::channel();
        let (done_send, done) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let result: Result<(), String> = history.with_lock(|held| {
                held()?;
                ready_send
                    .send(())
                    .map_err(|_| "moved-lock holder readiness failed".to_string())?;
                release
                    .recv()
                    .map_err(|_| "moved-lock holder release failed".to_string())?;
                held()
            });
            done_send.send(result).expect("moved-lock result sends");
        });
        ready
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("moved-lock holder became ready");
        let release_once = ReleaseSender(release_send);
        std::fs::rename(
            home.join(RULE_HISTORY).join(RULE_LOCK),
            home.join(RULE_HISTORY).join("moved-writing"),
        )
        .expect("fixture");
        drop(release_once);
        let result = done
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("moved-lock holder finished");
        worker.join().expect("moved-lock holder joined");
        assert!(result.is_err(), "moved writer unexpectedly remained valid");
        assert_eq!(std::fs::read(&claude).expect("fixture"), b"# Mine\n");
        let moved_marker = std::fs::read(
            home.join(RULE_HISTORY)
                .join("moved-writing")
                .join(RULE_WRITER),
        )
        .expect("fixture");
        assert!(valid_writer_token(&moved_marker));
        assert!(!home.join(RULE_HISTORY).join(RULE_LOCK).exists());
        assert!(stage_entries(&home).is_empty());
    }

    #[cfg(unix)]
    fn private_lock_fixture(home: &Path, marker: Option<&[u8]>, open_permissions: bool) {
        let root = home.join(RULE_HISTORY);
        let lock = root.join(RULE_LOCK);
        std::fs::create_dir_all(&lock).expect("fixture");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700))
                .expect("fixture");
            std::fs::set_permissions(
                &lock,
                std::fs::Permissions::from_mode(if open_permissions { 0o777 } else { 0o700 }),
            )
            .expect("fixture");
        }
        if let Some(bytes) = marker {
            let path = lock.join(RULE_WRITER);
            std::fs::write(&path, bytes).expect("fixture");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(
                    &path,
                    std::fs::Permissions::from_mode(if open_permissions { 0o666 } else { 0o600 }),
                )
                .expect("fixture");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn abandoned_tokenless_unknown_moved_and_differently_owned_locks_refuse() {
        let valid = format!("rule-guard-v1 {}\n", "a".repeat(64)).into_bytes();
        for shape in ["tokenless", "unknown", "stale", "differently-owned"] {
            let home = temp_home();
            put(&home, ".claude/CLAUDE.md", b"# Mine\n");
            match shape {
                "tokenless" => private_lock_fixture(&home, None, false),
                "unknown" => private_lock_fixture(&home, Some(b"unknown\n"), false),
                "stale" => private_lock_fixture(&home, Some(&valid), false),
                _ => private_lock_fixture(&home, Some(&valid), true),
            }
            let before = tree(&home);
            let (out, failed) = run_at(&home);
            let guard = WriterGuard::claim(&home.join(RULE_HISTORY));
            assert!(failed, "{shape}: {out}");
            assert!(guard.is_err(), "{shape}");
            assert_eq!(tree(&home), before, "{shape}");
            assert!(stage_entries(&home).is_empty(), "{shape}");
        }
        let home = temp_home();
        put(&home, ".claude/CLAUDE.md", b"# Mine\n");
        private_lock_fixture(&home, Some(&valid), false);
        std::fs::rename(
            home.join(RULE_HISTORY).join(RULE_LOCK),
            home.join(RULE_HISTORY).join("moved-writing"),
        )
        .expect("fixture");
        let target = home.join(".claude/CLAUDE.md");
        let target_before = std::fs::read(&target).expect("fixture");
        let (out, failed) = run_at(&home);
        assert!(failed, "{out}");
        assert_eq!(std::fs::read(&target).expect("fixture"), target_before);
        assert_eq!(
            std::fs::read(
                home.join(RULE_HISTORY)
                    .join("moved-writing")
                    .join(RULE_WRITER)
            )
            .expect("fixture"),
            valid
        );
        assert_eq!(
            member_names(&home.join(RULE_HISTORY)).expect("fixture"),
            vec!["moved-writing".to_string()]
        );
        assert!(stage_entries(&home).is_empty());
    }

    #[test]
    fn busy_lock_and_bad_history_refuse() {
        let home = temp_home();
        put(&home, ".claude/CLAUDE.md", b"# Mine\n");
        let lock = home.join(RULE_HISTORY).join(RULE_LOCK);
        std::fs::create_dir_all(&lock).expect("fixture");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                home.join(RULE_HISTORY),
                std::fs::Permissions::from_mode(0o700),
            )
            .expect("fixture");
            std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o700))
                .expect("fixture");
        }
        let (out, failed) = run_at(&home);
        assert!(failed, "{out}");
        assert!(lock.is_dir());
        let home = temp_home();
        put(&home, ".claude/CLAUDE.md", b"# Mine\n");
        let (out, failed) = run_at(&home);
        assert!(!failed, "{out}");
        let txn = home.join(RULE_HISTORY).join(format!("{:020}", 1));
        std::fs::rename(&txn, home.join(RULE_HISTORY).join(format!("{:020}", 2))).expect("fixture");
        let (out, failed) = run_at(&home);
        assert!(failed, "{out}");
        std::fs::rename(home.join(RULE_HISTORY).join(format!("{:020}", 2)), &txn).expect("fixture");
        std::fs::write(txn.join("done"), b"tampered\n").expect("fixture");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(txn.join("done"), std::fs::Permissions::from_mode(0o600))
                .expect("fixture");
        }
        let (out, failed) = run_at(&home);
        assert!(failed, "{out}");
        std::fs::create_dir(home.join(RULE_HISTORY).join("junk")).expect("fixture");
        let (out, failed) = run_at(&home);
        assert!(failed, "{out}");
    }

    #[test]
    fn second_write_failure_rolls_back() {
        let home = temp_home();
        let claude = put(&home, ".claude/CLAUDE.md", b"# Mine\n");
        let codex = put(&home, ".codex/AGENTS.md", b"# Theirs\n");
        WRITE_CALLS.with(|cell| cell.set(0));
        FAIL_WRITE_ON.with(|cell| cell.set(2));
        let (out, failed) = run_at(&home);
        FAIL_WRITE_ON.with(|cell| cell.set(0));
        assert!(failed, "{out}");
        assert_eq!(std::fs::read(&claude).expect("fixture"), b"# Mine\n");
        assert_eq!(std::fs::read(&codex).expect("fixture"), b"# Theirs\n");
        let txn = home.join(RULE_HISTORY).join(format!("{:020}", 1));
        assert_eq!(
            std::fs::read(txn.join("cancelled")).expect("fixture"),
            std::fs::read(txn.join("backup.json")).expect("fixture")
        );
        assert!(!txn.join("done").exists());
        let (out, failed) = run_at(&home);
        assert!(!failed, "{out}");
        assert!(
            home.join(RULE_HISTORY)
                .join(format!("{:020}", 2))
                .join("done")
                .exists()
        );
    }

    #[cfg(unix)]
    #[test]
    fn personal_suffix_exception_from_adopted_history() {
        let home = temp_home();
        let claude = put(&home, ".claude/CLAUDE.md", b"placeholder\n");
        let example = format!("{BEGIN}\nExample body\n{END}\n");
        let before = format!("note\n{example}");
        let seed = rule_edit("", &[(SLOT.to_string(), Some("Seed\n".to_string()))], None)
            .expect("seed edit");
        let after = format!("{seed}{before}");
        std::fs::write(&claude, before.as_bytes()).expect("fixture");
        let history = History::load(&home, None, false).expect("empty history");
        let rows = vec![Row {
            name: path_points(&claude),
            before: Some(before.clone()),
            after: Some(after),
        }];
        apply(&history, "adopt", &rows, &|| Ok(())).expect("adopt applies");
        let (out, failed) = run_at(&home);
        assert!(!failed, "{out}");
        assert!(out.contains("updated"), "{out}");
        assert!(
            std::fs::read_to_string(&claude)
                .expect("fixture")
                .ends_with(&before)
        );
        let mut edited = std::fs::read(&claude).expect("fixture");
        edited.extend_from_slice(b"edited note\n");
        std::fs::write(&claude, edited).expect("fixture");
        let (out, failed) = run_at(&home);
        assert!(failed, "{out}");
    }

    #[cfg(unix)]
    #[test]
    fn linked_home_layouts_install_under_resolved_root() {
        let base = temp_home();
        let real = base.join("real");
        std::fs::create_dir_all(real.join(".claude")).expect("fixture");
        std::fs::write(real.join(".claude/CLAUDE.md"), b"# Mine\n").expect("fixture");
        let link = base.join("link");
        std::os::unix::fs::symlink(&real, &link).expect("fixture");
        let (out, failed) = run_at(&link);
        assert!(!failed, "{out}");
        assert!(
            std::fs::read_to_string(real.join(".claude/CLAUDE.md"))
                .expect("fixture")
                .starts_with(RULE_OPENING)
        );
        assert!(out.contains(&path_text(&real)), "{out}");
        let outer = base.join("outer");
        std::fs::create_dir_all(outer.join("inner/.codex")).expect("fixture");
        std::fs::write(outer.join("inner/.codex/AGENTS.md"), b"# Theirs\n").expect("fixture");
        let mid = base.join("mid");
        std::os::unix::fs::symlink(&outer, &mid).expect("fixture");
        let (out, failed) = run_at(&mid.join("inner"));
        assert!(!failed, "{out}");
        let top = base.join("top");
        std::os::unix::fs::symlink(&mid, &top).expect("fixture");
        let (out, failed) = run_at(&top.join("inner"));
        assert!(!failed, "{out}");
        assert!(out.contains("unchanged"), "{out}");
    }

    const MIRROR_MASTER: &str = ".claude-t3/CLAUDE.md";
    const MIRROR_COPY: &str = ".codex-t3/AGENTS.override.md";
    const MIRROR_GUEST: &str = ".claude-t3/first/CLAUDE.md";
    const MIRROR_OTHER: &str = ".claude/CLAUDE.md";

    #[derive(Clone)]
    struct MirrorRowSpec {
        path: String,
        before: Option<String>,
        after: Option<String>,
    }

    #[derive(Clone)]
    struct MirrorEvent {
        status: String,
        verb: String,
        rows: Vec<MirrorRowSpec>,
    }

    struct MirrorCase {
        name: String,
        events: Vec<MirrorEvent>,
        accept: bool,
        active: Option<usize>,
        absent: Option<bool>,
        pending: bool,
    }

    #[derive(Debug, PartialEq)]
    struct MirrorObservation {
        active: usize,
        absent: bool,
        pending: bool,
    }

    fn mirror_row(path: &str, before: Option<String>, after: Option<String>) -> MirrorRowSpec {
        MirrorRowSpec {
            path: path.to_string(),
            before,
            after,
        }
    }

    fn mirror_step(verb: &str, rows: Vec<MirrorRowSpec>, status: &str) -> MirrorEvent {
        MirrorEvent {
            status: status.to_string(),
            verb: verb.to_string(),
            rows,
        }
    }

    fn mirror_done(verb: &str, rows: Vec<MirrorRowSpec>) -> MirrorEvent {
        mirror_step(verb, rows, "done")
    }

    fn mirror_case(
        name: String,
        events: Vec<MirrorEvent>,
        accept: bool,
        active: Option<usize>,
        absent: Option<bool>,
        pending: bool,
    ) -> MirrorCase {
        MirrorCase {
            name,
            events,
            accept,
            active,
            absent,
            pending,
        }
    }

    fn mirror_accept(
        name: String,
        events: Vec<MirrorEvent>,
        active: usize,
        absent: bool,
        pending: bool,
    ) -> MirrorCase {
        mirror_case(name, events, true, Some(active), Some(absent), pending)
    }

    fn mirror_refusal(name: String, events: Vec<MirrorEvent>) -> MirrorCase {
        mirror_case(name, events, false, None, None, false)
    }

    fn mirror_slot(kind: &str, body: &str, eol: &str) -> String {
        format!(
            "{}{eol}{body}{eol}<!-- {kind}: end -->{eol}",
            rule_start(kind).expect("mirror slot kind")
        )
    }

    fn mirror_cases() -> Vec<MirrorCase> {
        let mut cases = Vec::new();
        for (label, head, eol, notes) in [
            ("plain", "", "\n", ""),
            (
                "crlf",
                "\u{feff}--- \r\nkey: β\r\n...\t\r\n",
                "\r\n",
                "  Notes  \n🍀\r\n",
            ),
            ("cr", "\u{feff}", "\r", "Line 1\rLine 2\r"),
            ("mixed", "---\nkey: Δ\n---\n", "\n", "尾 \t\r\n\r"),
        ] {
            let block = |kind: &str, body: &str| mirror_slot(kind, body, eol);
            let section = |body: &str| {
                format!("{head}{RULE_OPENING}{eol}{body}{RULE_CLOSING}{eol}{eol}{notes}")
            };
            let one = block("t3-rules", "First");
            let two = block("t3-rules", "Second");
            let peer = block("agent-rules", "Peer");
            let old = section(&format!("{one}{peer}"));
            let now = section(&format!("{two}{peer}"));
            let bare = format!("{head}{one}{peer}{notes}");
            let adopt = mirror_done(
                "adopt",
                vec![mirror_row(
                    MIRROR_MASTER,
                    Some(bare.clone()),
                    Some(old.clone()),
                )],
            );
            let update = mirror_done(
                "install",
                vec![mirror_row(
                    MIRROR_MASTER,
                    Some(old.clone()),
                    Some(now.clone()),
                )],
            );
            let init = mirror_done(
                RULE_MIRROR,
                vec![mirror_row(MIRROR_COPY, None, Some(old.clone()))],
            );
            let fresh = mirror_done(
                RULE_MIRROR,
                vec![mirror_row(MIRROR_COPY, None, Some(now.clone()))],
            );
            let inverse = mirror_done(
                "undo",
                vec![mirror_row(MIRROR_COPY, Some(old.clone()), None)],
            );
            let skip = mirror_step(RULE_MIRROR, init.rows.clone(), "cancelled");
            let pending = mirror_step(RULE_MIRROR, init.rows.clone(), "pending");
            let pair = mirror_done(
                "adopt",
                vec![
                    mirror_row(MIRROR_MASTER, Some(bare.clone()), Some(old.clone())),
                    mirror_row(MIRROR_GUEST, Some(bare.clone()), Some(old.clone())),
                ],
            );
            let uninstall = mirror_done(
                "undo",
                vec![mirror_row(
                    MIRROR_MASTER,
                    Some(old.clone()),
                    Some(bare.clone()),
                )],
            );
            let master_update_undo = mirror_done(
                "undo",
                vec![mirror_row(
                    MIRROR_MASTER,
                    Some(now.clone()),
                    Some(old.clone()),
                )],
            );
            let mirror_update = mirror_done(
                "install",
                vec![mirror_row(
                    MIRROR_COPY,
                    Some(old.clone()),
                    Some(now.clone()),
                )],
            );
            let cancelled_undo = mirror_step("undo", inverse.rows.clone(), "cancelled");
            let pending_undo = mirror_step("undo", inverse.rows.clone(), "pending");
            let positive: Vec<(&str, Vec<MirrorEvent>, usize, bool, bool)> = vec![
                (
                    "initialize",
                    vec![adopt.clone(), init.clone()],
                    2,
                    false,
                    false,
                ),
                (
                    "two_direct_sources",
                    vec![pair.clone(), init.clone()],
                    2,
                    false,
                    false,
                ),
                (
                    "undo",
                    vec![adopt.clone(), init.clone(), inverse.clone()],
                    1,
                    true,
                    false,
                ),
                (
                    "retry_after_undo",
                    vec![
                        adopt.clone(),
                        init.clone(),
                        inverse.clone(),
                        update.clone(),
                        fresh.clone(),
                    ],
                    3,
                    false,
                    false,
                ),
                (
                    "cancelled",
                    vec![adopt.clone(), skip.clone()],
                    1,
                    true,
                    false,
                ),
                (
                    "cancelled_then_written",
                    vec![adopt.clone(), skip.clone(), init.clone()],
                    2,
                    false,
                    false,
                ),
                (
                    "pending",
                    vec![adopt.clone(), pending.clone()],
                    1,
                    true,
                    true,
                ),
                (
                    "updated_before",
                    vec![adopt.clone(), update.clone(), fresh.clone()],
                    3,
                    false,
                    false,
                ),
                (
                    "updated_after",
                    vec![adopt.clone(), init.clone(), update.clone()],
                    3,
                    false,
                    false,
                ),
                (
                    "independent_newer_undo",
                    vec![
                        adopt.clone(),
                        init.clone(),
                        update.clone(),
                        master_update_undo.clone(),
                    ],
                    2,
                    false,
                    false,
                ),
                (
                    "fully_reverted",
                    vec![
                        adopt.clone(),
                        init.clone(),
                        inverse.clone(),
                        uninstall.clone(),
                    ],
                    0,
                    true,
                    false,
                ),
                (
                    "cancelled_undo",
                    vec![adopt.clone(), init.clone(), cancelled_undo.clone()],
                    2,
                    false,
                    false,
                ),
                (
                    "pending_undo",
                    vec![adopt.clone(), init.clone(), pending_undo.clone()],
                    2,
                    false,
                    true,
                ),
                (
                    "undo_then_recreate",
                    vec![adopt.clone(), init.clone(), inverse.clone(), init.clone()],
                    2,
                    false,
                    false,
                ),
                (
                    "mirror_independently_updated",
                    vec![adopt.clone(), init.clone(), mirror_update.clone()],
                    3,
                    false,
                    false,
                ),
            ];
            for (name, events, active, absent, open_tail) in positive {
                cases.push(mirror_accept(
                    format!("{label}/{name}"),
                    events,
                    active,
                    absent,
                    open_tail,
                ));
            }
            let wrong_source = mirror_done(
                "adopt",
                vec![mirror_row(
                    MIRROR_GUEST,
                    Some(bare.clone()),
                    Some(old.clone()),
                )],
            );
            let peer_only_before = format!("{head}{peer}{notes}");
            let peer_only = section(&peer);
            let wrong_slot_adopt = mirror_done(
                "adopt",
                vec![mirror_row(
                    MIRROR_MASTER,
                    Some(peer_only_before),
                    Some(peer_only.clone()),
                )],
            );
            let wrong_slot_init = mirror_done(
                RULE_MIRROR,
                vec![mirror_row(MIRROR_COPY, None, Some(peer_only.clone()))],
            );
            let negative: Vec<(&str, Vec<MirrorEvent>)> = vec![
                ("no_source", vec![init.clone()]),
                (
                    "cancelled_source",
                    vec![
                        mirror_step("adopt", adopt.rows.clone(), "cancelled"),
                        init.clone(),
                    ],
                ),
                (
                    "source_reverted",
                    vec![adopt.clone(), uninstall.clone(), init.clone()],
                ),
                (
                    "resume_skips_existing",
                    vec![adopt.clone(), init.clone(), pending.clone()],
                ),
                (
                    "undo_of_other_verb",
                    vec![adopt.clone(), mirror_done("undo", init.rows.clone())],
                ),
                (
                    "second_pending",
                    vec![adopt.clone(), pending.clone(), pending.clone()],
                ),
                (
                    "pending_then_done",
                    vec![adopt.clone(), pending.clone(), init.clone()],
                ),
                (
                    "pending_mirror_undo_with_other_text",
                    vec![
                        adopt.clone(),
                        init.clone(),
                        mirror_step(
                            "undo",
                            vec![mirror_row(MIRROR_COPY, Some(now.clone()), None)],
                            "pending",
                        ),
                    ],
                ),
                (
                    "undo_then_replay_stale",
                    vec![
                        adopt.clone(),
                        init.clone(),
                        inverse.clone(),
                        update.clone(),
                        init.clone(),
                    ],
                ),
                (
                    "stale_value",
                    vec![adopt.clone(), update.clone(), init.clone()],
                ),
                (
                    "already_exists",
                    vec![adopt.clone(), init.clone(), init.clone()],
                ),
                ("wrong_source", vec![wrong_source, init.clone()]),
                ("wrong_source_slot", vec![wrong_slot_adopt, wrong_slot_init]),
                (
                    "early_undo",
                    vec![adopt.clone(), init.clone(), update.clone(), inverse.clone()],
                ),
                (
                    "bad_inverse",
                    vec![
                        adopt.clone(),
                        init.clone(),
                        mirror_done(
                            "undo",
                            vec![mirror_row(MIRROR_COPY, Some(now.clone()), None)],
                        ),
                    ],
                ),
                (
                    "cancel_then_undo",
                    vec![adopt.clone(), skip.clone(), inverse.clone()],
                ),
                (
                    "unknown_verb",
                    vec![
                        adopt.clone(),
                        mirror_step(&format!("{RULE_MIRROR}-2"), init.rows.clone(), "done"),
                    ],
                ),
                (
                    "unowned_copy",
                    vec![
                        adopt.clone(),
                        mirror_done(
                            "adopt",
                            vec![mirror_row(
                                MIRROR_COPY,
                                Some(format!("{head}{two}{peer}{notes}")),
                                Some(now.clone()),
                            )],
                        ),
                        init.clone(),
                    ],
                ),
            ];
            for (name, events) in negative {
                cases.push(mirror_refusal(format!("{label}/{name}"), events));
            }
            let changed_header = if head.is_empty() {
                format!("\u{feff}{old}")
            } else {
                old.chars().skip(1).collect::<String>()
            };
            for status in ["done", "pending", "cancelled"] {
                let variants: Vec<(&str, Vec<MirrorRowSpec>)> = vec![
                    (
                        "other",
                        vec![mirror_row(MIRROR_OTHER, None, Some(old.clone()))],
                    ),
                    (
                        "alias",
                        vec![mirror_row(
                            ".codex-t3/first/AGENTS.override.md",
                            None,
                            Some(old.clone()),
                        )],
                    ),
                    (
                        "wrong_case",
                        vec![mirror_row(
                            ".codex-t3/agents.override.md",
                            None,
                            Some(old.clone()),
                        )],
                    ),
                    (
                        "traversal",
                        vec![mirror_row(
                            ".codex-t3/temp/../AGENTS.override.md",
                            None,
                            Some(old.clone()),
                        )],
                    ),
                    (
                        "empty_before",
                        vec![mirror_row(
                            MIRROR_COPY,
                            Some(String::new()),
                            Some(old.clone()),
                        )],
                    ),
                    (
                        "existing_before",
                        vec![mirror_row(
                            MIRROR_COPY,
                            Some(now.clone()),
                            Some(old.clone()),
                        )],
                    ),
                    (
                        "changed_note",
                        vec![mirror_row(MIRROR_COPY, None, Some(format!("{old} ")))],
                    ),
                    (
                        "changed_peer",
                        vec![mirror_row(
                            MIRROR_COPY,
                            None,
                            Some(section(&format!(
                                "{one}{}",
                                mirror_slot("agent-rules", "New", eol)
                            ))),
                        )],
                    ),
                    (
                        "changed_body",
                        vec![mirror_row(MIRROR_COPY, None, Some(now.clone()))],
                    ),
                    (
                        "changed_header",
                        vec![mirror_row(MIRROR_COPY, None, Some(changed_header.clone()))],
                    ),
                    (
                        "missing_peer",
                        vec![mirror_row(MIRROR_COPY, None, Some(section(&one)))],
                    ),
                    (
                        "second_row",
                        vec![
                            mirror_row(MIRROR_COPY, None, Some(old.clone())),
                            mirror_row(MIRROR_OTHER, None, Some(old.clone())),
                        ],
                    ),
                    (
                        "duplicate",
                        vec![
                            mirror_row(MIRROR_COPY, None, Some(old.clone())),
                            mirror_row(MIRROR_COPY, None, Some(old.clone())),
                        ],
                    ),
                ];
                for (name, rows) in variants {
                    cases.push(mirror_refusal(
                        format!("{label}/{status}/{name}"),
                        vec![adopt.clone(), mirror_step(RULE_MIRROR, rows, status)],
                    ));
                }
            }
        }
        cases
    }

    fn mirror_cases_json(cases: &[MirrorCase]) -> String {
        let cases_json = cases
            .iter()
            .map(|case| {
                let events = case
                    .events
                    .iter()
                    .map(|event| {
                        let rows = event
                            .rows
                            .iter()
                            .map(|row| {
                                serde_json::json!([
                                    row.path.as_str(),
                                    row.before.clone(),
                                    row.after.clone()
                                ])
                            })
                            .collect::<Vec<_>>();
                        serde_json::json!([event.status.as_str(), event.verb.as_str(), rows])
                    })
                    .collect::<Vec<_>>();
                serde_json::json!({
                    "events": events,
                    "expected": {
                        "absent": case.absent,
                        "accept": case.accept,
                        "active": case.active,
                        "pending": case.pending,
                    },
                    "name": case.name.as_str(),
                })
            })
            .collect::<Vec<_>>();
        serde_json::to_string(&serde_json::Value::Array(cases_json)).expect("mirror case json")
    }

    fn mirror_literal_path(home: &Path, rel: &str) -> PathBuf {
        let mut out = home.to_path_buf();
        for part in rel.split('/') {
            out.push(part);
        }
        out
    }

    fn mirror_directory(path: &Path) {
        std::fs::create_dir(path).expect("mirror fixture directory");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
                .expect("mirror fixture directory privacy");
        }
    }

    fn mirror_write(path: &Path, payload: &[u8]) {
        #[cfg(windows)]
        {
            let mut file = aac_files::windows_acl::create_owner_only(path)
                .expect("mirror fixture private file");
            file.write_all(payload).expect("mirror fixture write");
        }
        #[cfg(not(windows))]
        {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(path).expect("mirror fixture private file");
            file.write_all(payload).expect("mirror fixture write");
        }
    }

    fn mirror_payload(home: &Path, event: &MirrorEvent) -> Vec<u8> {
        let rows = event
            .rows
            .iter()
            .map(|row| {
                let path = mirror_literal_path(home, &row.path);
                let name = points_to_string(&path_points(&path)).expect("mirror fixture path");
                serde_json::json!([name, row.before.clone(), row.after.clone()])
            })
            .collect::<Vec<_>>();
        serde_json::to_string(&serde_json::json!([
            RULE_VERSION,
            event.verb.as_str(),
            rows
        ]))
        .expect("mirror fixture payload")
        .into_bytes()
    }

    fn mirror_populate(home: &Path, events: &[MirrorEvent]) {
        let root = home.join(RULE_HISTORY);
        mirror_directory(&root);
        for (index, event) in events.iter().enumerate() {
            let child = root.join(format!("{:020}", index + 1));
            mirror_directory(&child);
            let payload = mirror_payload(home, event);
            mirror_write(&child.join(RULE_BACKUP), &payload);
            if event.status != "pending" {
                mirror_write(&child.join(&event.status), &payload);
            }
        }
    }

    fn mirror_signature(home: &Path) -> Vec<(String, String, u32, Vec<u8>)> {
        let mut out = Vec::new();
        let mut stack = vec![home.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let mut entries = std::fs::read_dir(&dir)
                .expect("mirror fixture listing")
                .map(|entry| entry.expect("mirror fixture entry").path())
                .collect::<Vec<_>>();
            entries.sort();
            for path in entries {
                let meta = std::fs::symlink_metadata(&path).expect("mirror fixture metadata");
                #[cfg(unix)]
                let mode = {
                    use std::os::unix::fs::PermissionsExt;
                    meta.permissions().mode()
                };
                #[cfg(not(unix))]
                let mode = 0u32;
                let rel = path
                    .strip_prefix(home)
                    .expect("mirror fixture below home")
                    .to_string_lossy()
                    .to_string();
                if meta.is_dir() && !meta.file_type().is_symlink() {
                    out.push((rel, "dir".to_string(), mode, Vec::new()));
                    stack.push(path);
                } else {
                    out.push((
                        rel,
                        "file".to_string(),
                        mode,
                        std::fs::read(&path).expect("mirror fixture read"),
                    ));
                }
            }
        }
        out.sort();
        out
    }

    fn inspect_mirror(home: &Path, pending: bool) -> Result<MirrorObservation, String> {
        let before = mirror_signature(home);
        let result = History::load(home, None, pending);
        let after = mirror_signature(home);
        assert_eq!(before, after, "mirror inspection changed the history");
        result.map(|history| {
            let copy = mirror_literal_path(home, MIRROR_COPY);
            MirrorObservation {
                active: history.active.len(),
                absent: history.prior(&copy).is_none(),
                pending: history.pending.is_some(),
            }
        })
    }

    fn observe_named_mirror_case(
        cases: &[MirrorCase],
        name: &str,
        pending: bool,
    ) -> Result<MirrorObservation, String> {
        let case = cases
            .iter()
            .find(|case| case.name == name)
            .expect("named mirror case");
        let temp = tempfile::tempdir().expect("mirror temporary home");
        let home = py_resolve(temp.path());
        mirror_populate(&home, &case.events);
        inspect_mirror(&home, pending)
    }

    #[test]
    fn mirror_histories_match_reference_counts() {
        let cases = mirror_cases();
        assert_eq!(cases.len(), 288);
        assert_eq!(
            aac_core::sha256_hex(mirror_cases_json(&cases).as_bytes()),
            "f5c35ff4628fef8eb95e3348632ad4e7472d17692821ec07efe7ce5cd7cf6a92"
        );
        assert_eq!(
            cases
                .iter()
                .map(|case| case.name.as_str())
                .collect::<std::collections::HashSet<_>>()
                .len(),
            cases.len()
        );
        let mut pending_accepts = 0usize;
        let mut pending_rejections = 0usize;
        let mut ordinary_accepts = 0usize;
        let mut ordinary_rejections = 0usize;
        for case in &cases {
            let temp = tempfile::tempdir().expect("mirror temporary home");
            let home = py_resolve(temp.path());
            mirror_populate(&home, &case.events);
            let pending_result = inspect_mirror(&home, true);
            if case.accept {
                let observed = pending_result.unwrap_or_else(|error| {
                    panic!("pending-aware case {} refused: {error}", case.name)
                });
                assert_eq!(
                    observed,
                    MirrorObservation {
                        active: case.active.expect("accepted active count"),
                        absent: case.absent.expect("accepted absence"),
                        pending: case.pending,
                    },
                    "pending-aware case {}",
                    case.name,
                );
                pending_accepts += 1;
            } else {
                assert!(
                    pending_result.is_err(),
                    "pending-aware adverse case {} accepted",
                    case.name,
                );
                pending_rejections += 1;
            }
            let ordinary_result = inspect_mirror(&home, false);
            if case.accept && !case.pending {
                let observed = ordinary_result
                    .unwrap_or_else(|error| panic!("ordinary case {} refused: {error}", case.name));
                assert_eq!(
                    observed,
                    MirrorObservation {
                        active: case.active.expect("accepted active count"),
                        absent: case.absent.expect("accepted absence"),
                        pending: false,
                    },
                    "ordinary case {}",
                    case.name,
                );
                ordinary_accepts += 1;
            } else {
                assert!(
                    ordinary_result.is_err(),
                    "ordinary adverse or incomplete case {} accepted",
                    case.name,
                );
                ordinary_rejections += 1;
            }
        }
        assert_eq!(
            (
                pending_accepts,
                pending_rejections,
                ordinary_accepts,
                ordinary_rejections
            ),
            (60, 228, 52, 236)
        );
    }

    #[test]
    fn mirror_cancelled_incomplete_pending_and_lifo_controls() {
        let cases = mirror_cases();
        for (name, active, absent, pending) in [
            ("plain/cancelled", 1usize, true, false),
            ("plain/cancelled_then_written", 2, false, false),
            ("plain/pending", 1, true, true),
            ("plain/pending_undo", 2, false, true),
            ("plain/undo", 1, true, false),
            ("plain/undo_then_recreate", 2, false, false),
        ] {
            assert_eq!(
                observe_named_mirror_case(&cases, name, true).expect("valid mirror control"),
                MirrorObservation {
                    active,
                    absent,
                    pending,
                },
                "{name}",
            );
        }
        for name in [
            "plain/early_undo",
            "plain/resume_skips_existing",
            "plain/cancelled/existing_before",
            "plain/pending/existing_before",
        ] {
            assert!(
                observe_named_mirror_case(&cases, name, true).is_err(),
                "{name}",
            );
        }
    }

    #[test]
    fn mirror_record_decodes_only_during_replay_and_never_applies() {
        let temp = tempfile::tempdir().expect("mirror temporary home");
        let home = py_resolve(temp.path());
        let target = mirror_literal_path(&home, MIRROR_COPY);
        let rows = vec![Row {
            name: path_points(&target),
            before: None,
            after: Some("mirror\n".to_string()),
        }];
        assert!(!RULE_VERBS.contains(&RULE_MIRROR));
        let payload = record_payload(RULE_MIRROR, &rows).expect("mirror payload encodes");
        assert!(decode_record(&payload).is_err());
        let (verb, replayed) = decode_replay_record(&payload).expect("mirror replay decodes");
        assert_eq!(verb, RULE_MIRROR);
        assert_eq!(replayed, rows);
        let history = History::load(&home, None, false).expect("empty history");
        let outcome = apply(&history, RULE_MIRROR, &rows, &|| Ok(()));
        assert!(
            outcome
                .as_ref()
                .is_err_and(|error| error.contains("Unknown history format")),
            "{outcome:?}",
        );
        assert!(!target.exists());
    }

    fn skip_subst(value: &Value, home: &Path, mail: &Path) -> Value {
        match value {
            Value::String(text) => Value::String(
                text.replace("{home}", &path_text(home))
                    .replace("{mail}", &path_text(mail)),
            ),
            Value::Array(items) => Value::Array(
                items
                    .iter()
                    .map(|item| skip_subst(item, home, mail))
                    .collect(),
            ),
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(key, item)| (key.clone(), skip_subst(item, home, mail)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    fn skip_write(path: &Path, data: &[u8]) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("skip fixture parent");
        }
        std::fs::write(path, data).expect("skip fixture write");
    }

    fn skip_link(target: &Path, link: &Path, directory: bool) {
        if let Some(parent) = link.parent() {
            std::fs::create_dir_all(parent).expect("skip fixture link parent");
        }
        #[cfg(unix)]
        {
            let _ = directory;
            std::os::unix::fs::symlink(target, link).expect("skip fixture symlink");
        }
        #[cfg(windows)]
        {
            if directory {
                std::os::windows::fs::symlink_dir(target, link).expect("skip fixture symlink dir");
            } else {
                std::os::windows::fs::symlink_file(target, link)
                    .expect("skip fixture symlink file");
            }
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (target, directory);
        }
    }

    #[test]
    fn skip_config_home_follows_environment() {
        let home = Path::new("/home/example");
        let named = |key: &str| match key {
            "T3SP_CONFIG_HOME" => Some(std::ffi::OsString::from("/named/config")),
            "XDG_CONFIG_HOME" => Some(std::ffi::OsString::from("/xdg")),
            "APPDATA" => Some(std::ffi::OsString::from("/appdata")),
            _ => None,
        };
        assert_eq!(
            config_home_from(home, named),
            PathBuf::from("/named/config")
        );
        let system = |key: &str| match key {
            "XDG_CONFIG_HOME" => Some(std::ffi::OsString::from("/xdg")),
            "APPDATA" => Some(std::ffi::OsString::from("/appdata")),
            _ => None,
        };
        let expected = if cfg!(windows) {
            PathBuf::from("/appdata/t3-superpowers")
        } else {
            PathBuf::from("/xdg/t3-superpowers")
        };
        assert_eq!(config_home_from(home, system), expected);
        let empty = |_key: &str| None::<std::ffi::OsString>;
        let fallback = if cfg!(windows) {
            home.join("AppData/Roaming/t3-superpowers")
        } else {
            home.join(".config/t3-superpowers")
        };
        assert_eq!(config_home_from(home, empty), fallback);
    }

    fn skip_environment<'a>(
        pairs: &'a [(&str, &str)],
    ) -> impl Fn(&str) -> Option<std::ffi::OsString> + 'a {
        move |key| {
            pairs
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| std::ffi::OsString::from(*value))
        }
    }

    fn table_environment(home: &Path) -> impl Fn(&str) -> Option<std::ffi::OsString> + '_ {
        move |key| match key {
            "USERNAME" => Some(std::ffi::OsString::from("table-user")),
            "USERPROFILE" => Some(home.as_os_str().to_os_string()),
            _ => None,
        }
    }

    #[test]
    fn skip_windows_home_answers_as_ntpath_expanduser_does() {
        let profiles = Path::new("profiles");
        let home = profiles.join("lexx");
        let home_text = path_text(&home);
        let own_pairs = [("USERNAME", "lexx"), ("USERPROFILE", home_text.as_str())];
        let own = skip_environment(&own_pairs);
        assert_eq!(
            skip_windows_home("~lexx/CLAUDE.md", &own),
            Some(home.clone())
        );
        assert_eq!(
            skip_windows_home("~lexxm/CLAUDE.md", &own),
            Some(profiles.join("lexxm"))
        );
        assert_eq!(
            skip_windows_home("~lexxm", &own),
            Some(profiles.join("lexxm"))
        );
        let other_pairs = [("USERNAME", "runner"), ("USERPROFILE", home_text.as_str())];
        let other = skip_environment(&other_pairs);
        assert_eq!(skip_windows_home("~lexxm/CLAUDE.md", &other), None);
        assert_eq!(
            skip_windows_home("~runner/CLAUDE.md", &other),
            Some(home.clone())
        );
        let home_path_pairs = [
            ("USERNAME", "lexx"),
            ("HOMEDRIVE", ""),
            ("HOMEPATH", home_text.as_str()),
        ];
        let by_home_path = skip_environment(&home_path_pairs);
        assert_eq!(
            skip_windows_home("~lexx/CLAUDE.md", &by_home_path),
            Some(home.clone())
        );
        assert_eq!(
            skip_windows_home("~lexxm/CLAUDE.md", &by_home_path),
            Some(profiles.join("lexxm"))
        );
        let nothing_pairs = [("USERNAME", "lexx")];
        let nothing = skip_environment(&nothing_pairs);
        assert_eq!(skip_windows_home("~lexx/CLAUDE.md", &nothing), None);
    }

    #[test]
    fn skip_whole_path_takes_a_drive_character_before_the_colon() {
        assert!(skip_is_whole_path("1:\\x"));
        assert!(skip_is_whole_path("C:/x"));
        assert!(skip_is_whole_path("é:\\x"));
        assert!(skip_is_whole_path("\\\\server"));
        assert!(skip_is_whole_path("~/x"));
        assert!(!skip_is_whole_path("\\:\\x"));
        assert!(!skip_is_whole_path("\\x"));
        assert!(!skip_is_whole_path("C:x"));
        assert!(!skip_is_whole_path(".claude/CLAUDE.md"));
    }

    #[test]
    fn place_name_matches_takes_a_star_as_the_rest() {
        assert!(place_name_matches(".claude-t3*", ".claude-t3"));
        assert!(place_name_matches(".claude-t3*", ".claude-t3-second"));
        assert!(!place_name_matches(".claude-t3*", ".codex-t3"));
        assert!(!place_name_matches(".claude-t3", ".claude-t3-second"));
        assert!(place_name_matches("*", "anything"));
        assert!(place_name_matches(".gemini-t3", ".gemini-t3"));
    }

    #[test]
    fn rule_places_match_the_kit_fixture() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/agent-usage/rule-places.json");
        let raw = std::fs::read(&path).expect("rule places fixture readable");
        assert_eq!(
            aac_core::sha256_hex(&raw),
            "d397cf42ca1a9aa65eb2fb9b641069c0c256690b7c0305afce9735676ed29183"
        );
        let spec: Value = serde_json::from_slice(&raw).expect("rule places parse");
        assert_eq!(
            spec["from_sha256"],
            "513402ab3c8f147a0fdcc72c3ad71d46440731d598be302787fc4a2dc16803d8"
        );
        let temp = tempfile::tempdir().expect("rule places home");
        let home = py_resolve(temp.path());
        for key in ["places", "not_places"] {
            for rel in spec[key].as_array().expect("rule places list") {
                let rel = rel.as_str().expect("rule place text");
                let file = home.join(rel);
                std::fs::create_dir_all(file.parent().expect("place parent"))
                    .expect("rule place folder");
                std::fs::write(&file, b"# Mine\n").expect("rule place file");
            }
        }
        let mut found: Vec<String> = rules_targets(&home)
            .0
            .into_iter()
            .map(|(_, path, _, _)| {
                path.strip_prefix(&home)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        found.sort();
        let mut wanted: Vec<String> = spec["places"]
            .as_array()
            .expect("rule places")
            .iter()
            .map(|rel| rel.as_str().expect("rule place").to_string())
            .collect();
        wanted.sort();
        assert_eq!(found, wanted);
    }

    #[test]
    fn skip_list_cases_match_shared_table() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripts/agent-usage/skip-list-cases.json");
        let raw = std::fs::read(&path).expect("skip list cases readable");
        assert_eq!(
            aac_core::sha256_hex(&raw),
            "bb9ca449e45c8d65f5c526a169ea0caec5e37a20b7ccae5ac1dc0215b4bdbdce"
        );
        let cases: Vec<Value> = serde_json::from_slice(&raw).expect("skip list cases parse");
        for case in cases {
            let name = case["case"].as_str().expect("skip case name");
            let temp = tempfile::tempdir().expect("skip case temporary home");
            let root = py_resolve(temp.path());
            skip_write(&root.join("CaseProbe"), b"x");
            let kind = if root.join("caseprobe").exists() {
                "ignores case"
            } else {
                "tells case apart"
            };
            if let Some(disk) = case.get("disk").and_then(Value::as_str)
                && disk != kind
            {
                continue;
            }
            let home = root.join("home");
            let mail = root.join("mail");
            std::fs::create_dir_all(home.join("notes")).expect("skip notes");
            std::fs::create_dir_all(home.join(".omp/agent")).expect("skip omp");
            std::fs::create_dir_all(&mail).expect("skip mail");
            skip_write(&home.join(".claude/CLAUDE.md"), b"own\n");
            skip_write(&home.join(".gemini/GEMINI.md"), b"own\n");
            if let Some(steps) = case.get("make").and_then(Value::as_array) {
                for step in steps {
                    let items: Vec<&str> = step
                        .as_array()
                        .expect("skip make list")
                        .iter()
                        .map(|item| item.as_str().expect("skip make text"))
                        .collect();
                    match items[0] {
                        "link" => skip_link(&home.join(items[2]), &home.join(items[1]), false),
                        "remove" => std::fs::remove_file(home.join(items[1])).expect("skip remove"),
                        "linked folder" => {
                            skip_link(&home.join(items[2]), &home.join(items[1]), true)
                        }
                        "second name" => {
                            let link = home.join(items[1]);
                            if let Some(parent) = link.parent() {
                                std::fs::create_dir_all(parent).expect("skip second parent");
                            }
                            std::fs::hard_link(home.join(items[2]), link).expect("skip hard link");
                        }
                        other => panic!("unknown skip make step {other}"),
                    }
                }
            }
            let settings_in = case.get("settings_in").and_then(Value::as_str);
            let (config, dead_config) = match settings_in {
                None => (root.join("config"), false),
                Some("the folder the system names") => {
                    let config = if cfg!(windows) {
                        root.join("appdata/t3-superpowers")
                    } else {
                        root.join("xdg/t3-superpowers")
                    };
                    (config, false)
                }
                Some("the home folder") => {
                    let config = if cfg!(windows) {
                        home.join("AppData/Roaming/t3-superpowers")
                    } else {
                        home.join(".config/t3-superpowers")
                    };
                    (config, false)
                }
                Some("a linked folder") => {
                    let target = root.join("config-real");
                    std::fs::create_dir_all(&target).expect("skip config target");
                    let link = root.join("config-link");
                    skip_link(&target, &link, true);
                    (link, false)
                }
                Some("a dead link") => {
                    let link = root.join("config-dead");
                    skip_link(&root.join("missing"), &link, true);
                    (link, true)
                }
                other => panic!("unknown settings_in {other:?}"),
            };
            if !dead_config {
                std::fs::create_dir_all(&config).expect("skip config");
                let machine = config.join("machine.json");
                if let Some(value) = case.get("machine") {
                    let value = skip_subst(value, &home, &mail);
                    skip_write(
                        &machine,
                        serde_json::to_string(&value)
                            .expect("skip machine json")
                            .as_bytes(),
                    );
                } else if let Some(text) = case.get("machine_text").and_then(Value::as_str) {
                    let text = text
                        .replace("{home}", &path_text(&home))
                        .replace("{mail}", &path_text(&mail));
                    skip_write(&machine, text.as_bytes());
                } else if let Some(kind) = case.get("machine_is").and_then(Value::as_str) {
                    match kind {
                        "a folder" => std::fs::create_dir_all(&machine).expect("skip folder"),
                        "a dead link" => skip_link(&root.join("missing"), &machine, false),
                        other => panic!("unknown machine_is {other}"),
                    }
                }
            }
            let mail_settings = mail.join("settings.json");
            if let Some(value) = case.get("mail_settings") {
                let value = skip_subst(value, &home, &mail);
                skip_write(
                    &mail_settings,
                    serde_json::to_string(&value)
                        .expect("skip mail json")
                        .as_bytes(),
                );
            } else if let Some(text) = case.get("mail_settings_text").and_then(Value::as_str) {
                let text = text
                    .replace("{home}", &path_text(&home))
                    .replace("{mail}", &path_text(&mail));
                skip_write(&mail_settings, text.as_bytes());
            }
            let writers: Vec<PathBuf> = case
                .get("writer_names")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|item| {
                    let text = item.as_str().expect("skip writer name");
                    PathBuf::from(
                        text.replace("{home}", &path_text(&home))
                            .replace("{mail}", &path_text(&mail)),
                    )
                })
                .collect();
            let outcome = rule_file_guard_with(&home, &config, &writers, table_environment(&home));
            if let Some(refused) = case.get("refused_naming").and_then(Value::as_str) {
                let error = outcome.expect_err(name);
                let wanted = refused
                    .replace("{home}", &path_text(&home))
                    .replace("{mail}", &path_text(&mail));
                assert!(error.contains(&wanted), "{name}: {error}");
                assert!(
                    !home.join(".omp/agent/AGENTS.md").exists(),
                    "{name}: refused run created a file"
                );
                continue;
            }
            let guard = outcome.unwrap_or_else(|error| panic!("{name}: {error}"));
            let written: Vec<&str> = case["written"]
                .as_array()
                .expect("skip written list")
                .iter()
                .map(|item| item.as_str().expect("skip written text"))
                .collect();
            let left: Vec<&str> = case["left_alone"]
                .as_array()
                .expect("skip left list")
                .iter()
                .map(|item| item.as_str().expect("skip left text"))
                .collect();
            for rel in [
                ".claude/CLAUDE.md",
                ".gemini/GEMINI.md",
                ".omp/agent/AGENTS.md",
            ] {
                let allowed = guard.may_write(&home.join(rel));
                let should_write = written.contains(&rel);
                assert_eq!(allowed, should_write, "{name}: {rel}");
                if !should_write {
                    assert!(left.contains(&rel), "{name}: {rel} not in left_alone");
                }
            }
        }
    }

    #[test]
    fn skipped_files_are_reported_and_untouched() {
        let temp = tempfile::tempdir().expect("skip writer temporary home");
        let root = py_resolve(temp.path());
        let home = root.join("home");
        let claude = home.join(".claude").join("CLAUDE.md");
        let gemini = home.join(".gemini/GEMINI.md");
        skip_write(&claude, b"# Mine\n");
        skip_write(&gemini, b"# Mine\n");
        let config = root.join("config");
        std::fs::create_dir_all(&config).expect("skip writer config");
        let machine = serde_json::json!({"skip_files": [path_text(&claude)]});
        skip_write(
            &config.join("machine.json"),
            serde_json::to_string(&machine)
                .expect("skip machine json")
                .as_bytes(),
        );
        let guard = rule_file_guard_for(&home, &config, &[]).expect("skip writer guard");
        let (out, failed) = install_with_guard(&home, None, &guard);
        assert!(!failed, "{out}");
        assert!(
            out.contains(&format!(
                "skip      {} (listed in skip_files)",
                path_text(&claude)
            )),
            "{out}"
        );
        assert_eq!(std::fs::read(&claude).expect("claude"), b"# Mine\n");
        assert!(
            String::from_utf8_lossy(&std::fs::read(&gemini).expect("gemini"))
                .starts_with(RULE_OPENING)
        );
    }

    #[test]
    fn rules_text_fills_its_placeholders_once() {
        let root = tempfile::tempdir().expect("valid offline rules fixture");
        let folder = root.path().join("__LOCATIONS__");
        std::fs::create_dir_all(&folder).expect("valid offline rules fixture");
        std::fs::write(
            folder.join("locations.json"),
            "{\"locations\":[{\"where\":\"vm\",\"path\":\"__COMMAND__\"}]}",
        )
        .expect("valid offline rules fixture");
        let text = text_with(Some(&folder), true);
        let command = run_cmd(Some(&folder));
        assert!(text.contains(&command), "{text}");
        assert!(text.contains("`__COMMAND__` on vm"), "{text}");
        assert!(command.contains("__LOCATIONS__/aac-usage"), "{command}");
    }

    #[cfg(unix)]
    #[test]
    fn home_answers_what_path_home_answers() {
        assert_eq!(
            home_from(|key| (key == "HOME").then(|| std::ffi::OsString::from(""))),
            Some(PathBuf::from("/"))
        );
        assert_eq!(
            home_from(|key| (key == "HOME").then(|| std::ffi::OsString::from("/tmp/mine"))),
            Some(PathBuf::from("/tmp/mine"))
        );
        let output = std::process::Command::new("python3")
            .arg("-c")
            .arg("import pathlib; print(pathlib.Path.home())")
            .env_remove("HOME")
            .output()
            .expect("python3 runs");
        assert!(output.status.success(), "{}", output.status);
        let shown = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let answered = home_from(|_| None).map(|home| home.display().to_string());
        assert_eq!(answered, Some(shown));
    }

    #[test]
    fn crlf_and_cr_sections_keep_their_ending() {
        let first = rule_edit(
            "Before\r\nNote\r\n",
            &[(SLOT.to_string(), Some("body\n".to_string()))],
            None,
        )
        .expect("crlf edit");
        assert!(first.starts_with(&format!("{RULE_OPENING}\r\n{BEGIN}\r\nbody\r\n{END}\r\n")));
        assert!(first.ends_with("Before\r\nNote\r\n"));
        let again = rule_edit(
            &first,
            &[(SLOT.to_string(), Some("next\rline".to_string()))],
            Some(first.as_str()),
        )
        .expect("crlf update");
        assert!(again.contains("next\r\nline\r\n"));
        assert!(!again.contains("\n\n"));
        let cr = rule_edit(
            "Before\rNote\r",
            &[(SLOT.to_string(), Some("body".to_string()))],
            None,
        )
        .expect("cr edit");
        assert!(cr.starts_with(&format!(
            "{RULE_OPENING}\r{BEGIN}\rbody\r{END}\r{RULE_CLOSING}\r\r"
        )));
    }
}
