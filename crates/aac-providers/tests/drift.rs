//! Drift tests for the shared tables (DESIGN-M3-COMPLETE 2.4): the generated constants equal the
//! JSON, workspace crates hold no provider or tool list literals, and each Rust hand list outside
//! the workspace (Leptos, native aac-store and aac-usage) equals its projection of the table.
//! A one-sided edit of either side fails here.
use aac_providers::*;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    path::{Component, Path, PathBuf},
};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn json(text: &str) -> Value {
    serde_json::from_str(text).expect("table JSON")
}

fn source(relative: &str) -> String {
    fs::read_to_string(root().join(relative)).unwrap_or_else(|e| panic!("{relative}: {e}"))
}

/// The string literals between `start` (which must occur once) and the next `end`.
fn literals(text: &str, start: &str, end: &str, at: &str) -> Vec<String> {
    assert_eq!(
        text.matches(start).count(),
        1,
        "{at}: anchor {start:?} must occur once"
    );
    let from = text.find(start).expect("anchor") + start.len();
    let body = &text[from..from + text[from..].find(end).expect("end")];
    body.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

/// [`literals`] of the first `start` after `anchor` (which must occur once).
fn literals_after(text: &str, anchor: &str, start: &str, end: &str, at: &str) -> Vec<String> {
    assert_eq!(
        text.matches(anchor).count(),
        1,
        "{at}: anchor {anchor:?} must occur once"
    );
    let rest = &text[text.find(anchor).expect("anchor")..];
    let from = rest.find(start).expect("start");
    let rest = &rest[from..];
    literals(
        &rest[..rest.find(end).expect("end") + end.len()],
        start,
        end,
        at,
    )
}

fn ids<'a>(rows: impl Iterator<Item = &'a Provider>) -> Vec<String> {
    rows.map(|p| p.id.as_str().to_owned()).collect()
}

#[test]
fn generated_provider_rows_equal_the_json() {
    if SYNTHETIC {
        return;
    }
    let table = json(PROVIDERS_JSON);
    let rows = table["providers"].as_object().expect("providers");
    assert_eq!(rows.len(), PROVIDERS.len());
    for ((id, row), p) in rows.iter().zip(PROVIDERS.iter()) {
        assert_eq!(p.id.as_str(), id);
        assert_eq!(p.label, row["label"]);
        assert_eq!(p.long_label, row["longLabel"]);
        assert_eq!(p.dashboard, row["dashboard"]);
        assert_eq!(p.card, row["card"]);
        assert_eq!(p.key_store, row["keyStore"]);
        assert_eq!(p.quota, row["quota"]);
        match &p.analytics {
            None => assert!(row["analytics"].is_null(), "{id}"),
            Some(a) => {
                assert_eq!(
                    a.order,
                    row["analytics"]["order"].as_u64().expect("order") as u32
                );
                assert_eq!(a.label, row["analytics"]["label"]);
                assert_eq!(a.short_windows, row["analytics"]["shortWindows"], "{id}");
            }
        }
        match &p.page {
            None => assert!(row["page"].is_null(), "{id}"),
            Some(page) => {
                assert_eq!(page.sign_in, row["page"]["signIn"]);
                assert_eq!(page.multi, row["page"]["multi"]);
            }
        }
        assert_eq!(p.failover.label, row["failover"]["label"]);
        let kinds: Vec<&str> = row["failover"]["kinds"]
            .as_array()
            .expect("kinds")
            .iter()
            .map(|k| k.as_str().expect("kind"))
            .collect();
        assert_eq!(p.failover.kinds, kinds.as_slice());
    }
    let retry = &table["planRetryAfter"];
    assert_eq!(PLAN_RETRY_AFTER.floor_s, retry["floorS"]);
    assert_eq!(PLAN_RETRY_AFTER.ceiling_s, retry["ceilingS"]);
    assert_eq!(PLAN_RETRY_AFTER.default_s, retry["defaultS"]);
}

#[test]
fn generated_antigravity_columns_equal_the_json() {
    if SYNTHETIC {
        return;
    }
    let table = json(ANTIGRAVITY_JSON);
    let columns = table["columns"].as_array().expect("columns");
    assert_eq!(columns.len(), ANTIGRAVITY_LABELS.len());
    assert_eq!(columns.len(), ANTIGRAVITY_SHORTS.len());
    let mut third_party = Vec::new();
    let mut weekly_only = Vec::new();
    for (row, ((key, label), (short_key, short))) in columns
        .iter()
        .zip(ANTIGRAVITY_LABELS.iter().zip(ANTIGRAVITY_SHORTS.iter()))
    {
        assert_eq!(*key, row["key"]);
        assert_eq!(*label, row["label"]);
        assert_eq!(*short_key, row["key"]);
        assert_eq!(*short, row["short"]);
        let service = if key.starts_with("cli-") {
            "cli"
        } else {
            "app"
        };
        assert_eq!(service, row["service"]);
        if row["thirdParty"].as_bool().expect("thirdParty") {
            third_party.push(*key);
        }
        if row["weeklyOnly"].as_bool().expect("weeklyOnly") {
            weekly_only.push(*key);
        }
    }
    assert_eq!(ANTIGRAVITY_THIRD_PARTY.to_vec(), third_party);
    assert_eq!(ANTIGRAVITY_WEEKLY_ONLY.to_vec(), weekly_only);
}

#[test]
fn generated_tool_and_host_rows_equal_the_json() {
    if SYNTHETIC {
        return;
    }
    let tools = json(TOOLS_JSON);
    let analytics = tools["analyticsTools"].as_object().expect("analyticsTools");
    assert_eq!(analytics.len(), ANALYTICS_TOOLS.len());
    for ((id, row), tool) in analytics.iter().zip(ANALYTICS_TOOLS.iter()) {
        assert_eq!(tool.id, id);
        assert_eq!(tool.label, row["label"]);
        assert_eq!(tool.experiment, row["experiment"]);
        assert_eq!(tool.extra_roots, row["extraRoots"]);
    }
    for (key, rows) in [
        ("scannerOnlyKinds", &SCANNER_ONLY_KINDS[..]),
        ("usageLogTools", &USAGE_LOG_TOOLS[..]),
    ] {
        let table = tools[key].as_object().expect(key);
        assert_eq!(table.len(), rows.len(), "{key}");
        for ((id, row), tool) in table.iter().zip(rows) {
            assert_eq!(
                (tool.id, tool.label),
                (id.as_str(), row["label"].as_str().expect("label"))
            );
        }
    }
    let mapping = tools["usageLogFieldMapping"].as_object().expect("mapping");
    let generated: Vec<(&str, bool)> = USAGE_LOG_FIELD_MAPPING
        .iter()
        .map(|k| (k.name, k.required))
        .collect();
    let expected: Vec<(&str, bool)> = mapping
        .iter()
        .map(|(k, v)| (k.as_str(), v["required"].as_bool().expect("required")))
        .collect();
    assert_eq!(generated, expected);
    let hosts = json(HOSTS_JSON);
    assert_eq!(
        LEGACY_STORAGE_HOSTS.to_vec(),
        hosts["legacyStorageHosts"]
            .as_array()
            .expect("hosts")
            .iter()
            .map(|h| h.as_str().expect("host"))
            .collect::<Vec<_>>()
    );
}

#[test]
fn legacy_storage_hosts_are_computers() {
    let computers = json(&source("web-dashboard/public/computers.json"));
    for host in LEGACY_STORAGE_HOSTS {
        assert!(
            computers.get(host).is_some(),
            "{host} is not in computers.json"
        );
    }
}

/// Words a list literal of providers or tools would hold. Two-element dispatch arrays (the
/// failover core pair) are reader code, not a copy of the table, so the bar is three.
fn table_words() -> Vec<&'static str> {
    let mut words: Vec<&str> = PROVIDERS.iter().map(|p| p.id.as_str()).collect();
    words.extend(scanner_kinds());
    words.extend(USAGE_LOG_TOOLS.iter().map(|t| t.id));
    words.sort_unstable();
    words.dedup();
    words
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read_dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// Every `[...]` array literal and `matches!(...)` pattern in `text` that names three or more
/// table words.
fn list_literals(text: &str, words: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    for (i, b) in bytes.iter().enumerate() {
        if *b == b'['
            && let Some(len) = text[i..].find(']')
        {
            spans.push(&text[i..i + len]);
        }
    }
    let mut rest = text;
    while let Some(at) = rest.find("matches!(") {
        let tail = &rest[at..];
        let end = tail.find(')').unwrap_or(tail.len());
        spans.push(&tail[..end]);
        rest = &tail[end..];
    }
    for span in spans {
        let named: Vec<&str> = span
            .split('"')
            .skip(1)
            .step_by(2)
            .filter(|s| words.contains(s))
            .collect();
        if named.len() >= 3 {
            found.push(named.join(","));
        }
    }
    found
}

/// Whether a `cfg(...)` predicate requires `test` (e.g. `test`, `all(test, unix)`,
/// `all(unix, test)`), excluding `not(test)` and `any(test, ...)` which can compile in production.
fn is_test_only_cfg(predicate: &str) -> bool {
    let trimmed = predicate.trim();
    if trimmed == "test" {
        return true;
    }
    let Some(inner) = trimmed
        .strip_prefix("all")
        .map(str::trim_start)
        .and_then(|s| s.strip_prefix('('))
        .and_then(|s| s.strip_suffix(')'))
    else {
        return false;
    };
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut start = 0usize;
    for (i, ch) in inner.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                if is_test_only_cfg(&inner[start..i]) {
                    return true;
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    is_test_only_cfg(&inner[start..])
}

/// Whether a full `#[...]` or `#![...]` attribute is a test-only `cfg(...)`.
fn cfg_attr_is_test_only(attr: &str) -> bool {
    let inner = attr
        .strip_prefix("#![")
        .or_else(|| attr.strip_prefix("#["))
        .and_then(|s| s.strip_suffix(']'))
        .map(str::trim);
    let Some(inner) = inner else {
        return false;
    };
    let Some(predicate) = inner
        .strip_prefix("cfg")
        .map(str::trim_start)
        .and_then(|s| s.strip_prefix('('))
        .and_then(|s| s.strip_suffix(')'))
    else {
        return false;
    };
    is_test_only_cfg(predicate)
}

/// Parse a `#[path = "..."]` attribute, returning the string literal value.
fn parse_path_attr(attr: &str) -> Option<String> {
    let inner = attr.strip_prefix("#[")?.strip_suffix(']')?.trim();
    let rest = inner.strip_prefix("path")?.trim_start();
    let rest = rest.strip_prefix('=')?.trim();
    let quoted = rest.strip_prefix('"')?.strip_suffix('"')?;
    if quoted.contains('"') || quoted.contains('\\') {
        return None;
    }
    Some(quoted.to_owned())
}

/// Index just past a nested Rust block comment (`/* ... */`) starting at `at`.
fn block_comment_end(text: &str, at: usize) -> usize {
    let bytes = text.as_bytes();
    let mut i = at;
    let mut nested = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            nested += 1;
            i += 2;
        } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
            nested -= 1;
            i += 2;
            if nested == 0 {
                return i;
            }
        } else {
            i += 1;
        }
    }
    bytes.len()
}

/// Whether `text` begins with a file-level `#![cfg(test)]` (or `#![cfg(all(..., test, ...))]`)
/// inner attribute (after optional leading whitespace, comments, and other inner attributes).
fn has_inner_cfg_test(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) == Some(&b'/') && bytes.get(i + 1) == Some(&b'/') {
            i = text[i..].find('\n').map_or(bytes.len(), |end| i + end + 1);
            continue;
        }
        if bytes.get(i) == Some(&b'/') && bytes.get(i + 1) == Some(&b'*') {
            i = block_comment_end(text, i);
            continue;
        }
        if text[i..].starts_with("#![") {
            let Some(len) = attribute_end(&text[i..]) else {
                break;
            };
            if cfg_attr_is_test_only(&text[i..i + len]) {
                return true;
            }
            i += len;
            continue;
        }
        break;
    }
    false
}

/// `text` without its `#[cfg(test)]` / `#[cfg(all(..., test, ...))]` items (or empty if the whole
/// file starts with `#![cfg(test)]`). A test fixture may name table words: the guard holds
/// production code to the tables, and a fixture that spells a provider out is data, not a copy of
/// a table a consumer reads. Comments and string literals are never mistaken for `#[cfg(test)]`.
fn production_source(text: &str) -> String {
    if has_inner_cfg_test(text) {
        return String::new();
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            let end = text[i..].find('\n').map_or(bytes.len(), |n| i + n + 1);
            out.push_str(&text[i..end]);
            i = end;
            continue;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let end = block_comment_end(text, i);
            out.push_str(&text[i..end]);
            i = end;
            continue;
        }
        if bytes[i] == b'"' {
            let end = string_end(text, i);
            out.push_str(&text[i..end]);
            i = end;
            continue;
        }
        if bytes[i] == b'\'' {
            let end = char_or_lifetime_end(text, i);
            out.push_str(&text[i..end]);
            i = end;
            continue;
        }
        if (bytes[i] == b'r' || bytes[i] == b'b')
            && let Some(end) = raw_string_end(text, i)
        {
            out.push_str(&text[i..end]);
            i = end;
            continue;
        }
        if bytes[i] == b'#'
            && bytes.get(i + 1) == Some(&b'[')
            && let Some(len) = attribute_end(&text[i..])
        {
            if cfg_attr_is_test_only(&text[i..i + len]) {
                // The attribute decorates one item: a `mod`/`fn`/`impl` block, or a field, a
                // struct-literal field or a statement, which ends at `,`, `;` or the enclosing `}`.
                // Skip only that item; the production code after it is still scanned.
                let after_attr = &text[i + len..];
                let item = skip_decorations(after_attr);
                let item_offset = text.len() - item.len();
                match item_end(item) {
                    Some((open, true)) => match block_end(item, open) {
                        Some(end) => {
                            i = item_offset + end;
                            continue;
                        }
                        None => break,
                    },
                    Some((end, false)) => {
                        i = item_offset + end + 1;
                        continue;
                    }
                    None => break,
                }
            }
            out.push_str(&text[i..i + len]);
            i += len;
            continue;
        }
        let ch = text[i..].chars().next().expect("valid utf-8");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// `text` after its leading whitespace, comments and `#[...]` attributes: the item a
/// `#[cfg(test)]` decorates.
fn skip_decorations(mut text: &str) -> &str {
    loop {
        let rest = text.trim_start();
        if rest.starts_with("#[") {
            match attribute_end(rest) {
                Some(end) => text = &rest[end..],
                None => return rest,
            }
        } else if rest.starts_with("//") {
            text = rest.find('\n').map_or("", |end| &rest[end..]);
        } else if rest.starts_with("/*") {
            text = &rest[block_comment_end(rest, 0)..];
        } else {
            return rest;
        }
    }
}

/// The index just past the `]` that closes the `#[` or `#![` at the start of `attribute`.
fn attribute_end(attribute: &str) -> Option<usize> {
    let bytes = attribute.as_bytes();
    let mut depth = 0usize;
    let mut i = if attribute.starts_with("#![") { 3 } else { 2 };
    while i < bytes.len() {
        match bytes[i] {
            b'[' => {
                depth += 1;
                i += 1;
            }
            b']' => {
                if depth == 0 {
                    return Some(i + 1);
                }
                depth -= 1;
                i += 1;
            }
            b'"' => i = string_end(attribute, i),
            b'\'' => i = char_or_lifetime_end(attribute, i),
            b'r' | b'b' => i = raw_string_end(attribute, i).unwrap_or(i + 1),
            _ => i += 1,
        }
    }
    None
}

/// Where the item that starts at `text` ends: `(index, true)` for its own `{` block, or
/// `(index, false)` for the first `,`, `;` or `}` outside parentheses and brackets (a field, a
/// struct-literal field or a statement). Signature commas (`fn f(a, b)`) do not end an item.
fn item_end(text: &str) -> Option<(usize, bool)> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'(' | b'[' => {
                depth += 1;
                i += 1;
            }
            b')' | b']' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b'{' if depth == 0 => return Some((i, true)),
            b',' | b';' | b'}' if depth == 0 => return Some((i, false)),
            b'"' => i = string_end(text, i),
            b'\'' => i = char_or_lifetime_end(text, i),
            b'r' | b'b' => i = raw_string_end(text, i).unwrap_or(i + 1),
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                i = text[i..].find('\n').map_or(bytes.len(), |end| i + end);
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i = text[i + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |end| i + 2 + end + 2);
            }
            _ => i += 1,
        }
    }
    None
}

/// The index just past the `}` that closes the `{` at `open`, skipping strings and comments.
fn block_end(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut i = open;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth -= 1;
                i += 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                i = text[i..].find('\n').map_or(bytes.len(), |end| i + end);
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let mut nested = 0usize;
                while i < bytes.len() {
                    if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                        nested += 1;
                        i += 2;
                    } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                        nested -= 1;
                        i += 2;
                        if nested == 0 {
                            break;
                        }
                    } else {
                        i += 1;
                    }
                }
            }
            b'"' => i = string_end(text, i),
            b'\'' => i = char_or_lifetime_end(text, i),
            b'r' | b'b' => i = raw_string_end(text, i).unwrap_or(i + 1),
            _ => i += 1,
        }
    }
    None
}

/// The index just past the string literal that opens at `at`.
fn string_end(text: &str, at: usize) -> usize {
    let bytes = text.as_bytes();
    let mut i = at + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

/// The index just past a raw string (`r".."`, `r#".."#`, `br#".."#`) at `at`, when one starts
/// there; `None` for any other `r` or `b`.
fn raw_string_end(text: &str, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if at > 0 && (bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_') {
        return None;
    }
    let mut i = at;
    if bytes[i] == b'b' {
        i += 1;
    }
    if bytes.get(i) != Some(&b'r') {
        return None;
    }
    i += 1;
    let mut hashes = 0;
    while bytes.get(i) == Some(&b'#') {
        hashes += 1;
        i += 1;
    }
    if bytes.get(i) != Some(&b'"') {
        return None;
    }
    i += 1;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            let mut closing = 0;
            while bytes.get(i + 1 + closing) == Some(&b'#') {
                closing += 1;
            }
            if closing == hashes {
                return Some(i + 1 + closing);
            }
        }
        i += 1;
    }
    Some(bytes.len())
}

/// The index just past a char literal at `at`; a lifetime (`'a`) skips nothing.
fn char_or_lifetime_end(text: &str, at: usize) -> usize {
    let bytes = text.as_bytes();
    if bytes.get(at + 1) == Some(&b'\\') {
        let mut i = (at + 3).min(bytes.len());
        while i < bytes.len() && bytes[i] != b'\'' {
            i += 1;
        }
        return (i + 1).min(bytes.len());
    }
    if let Some(ch) = text[at + 1..].chars().next()
        && bytes.get(at + 1 + ch.len_utf8()) == Some(&b'\'')
    {
        return at + 2 + ch.len_utf8();
    }
    at + 1
}

/// Normalize a relative path inside a crate's `src/` directory without touching the filesystem.
fn clean_rel(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(part) => out.push(part),
            _ => {}
        }
    }
    out
}

/// Whether `rel` (relative to `src/`) is a crate root or `mod.rs`, where child modules resolve as
/// siblings in the same directory rather than inside a `<stem>/` subdirectory.
fn is_root_like_module(rel: &Path) -> bool {
    let name = rel.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if matches!(name, "lib.rs" | "main.rs" | "mod.rs") {
        return true;
    }
    // `src/bin/<name>.rs` binary roots resolve submodules in `src/bin/`.
    rel.parent() == Some(Path::new("bin"))
}

struct InlineModScope {
    dir: PathBuf,
    is_test: bool,
    brace_depth: usize,
}

/// Resolve every out-of-line `mod <name>;` declaration in `rel` (with optional `#[path = "..."]`
/// and `#[cfg(test)]` / `#[cfg(all(..., test, ...))]`), returning `(resolved_rel, is_test_only)`.
fn extract_mod_decls(
    rel: &Path,
    text: &str,
    known_files: &BTreeSet<PathBuf>,
) -> Vec<(PathBuf, bool)> {
    let bytes = text.as_bytes();
    let parent_dir = rel.parent().unwrap_or_else(|| Path::new(""));
    let default_subdir = if is_root_like_module(rel) {
        parent_dir.to_path_buf()
    } else {
        parent_dir.join(rel.file_stem().unwrap_or_default())
    };

    let mut decls = Vec::new();
    let mut scopes: Vec<InlineModScope> = Vec::new();
    let mut brace_depth = 0usize;
    let mut pending_test = false;
    let mut pending_path: Option<String> = None;
    let mut i = 0usize;

    let skip_ws_comments = |mut pos: usize| -> usize {
        while pos < bytes.len() {
            if bytes[pos].is_ascii_whitespace() {
                pos += 1;
            } else if bytes[pos] == b'/' && bytes.get(pos + 1) == Some(&b'/') {
                pos = text[pos..].find('\n').map_or(bytes.len(), |n| pos + n + 1);
            } else if bytes[pos] == b'/' && bytes.get(pos + 1) == Some(&b'*') {
                pos = block_comment_end(text, pos);
            } else {
                break;
            }
        }
        pos
    };

    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i = text[i..].find('\n').map_or(bytes.len(), |n| i + n + 1);
            continue;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i = block_comment_end(text, i);
            continue;
        }
        if bytes[i] == b'"' {
            i = string_end(text, i);
            pending_test = false;
            pending_path = None;
            continue;
        }
        if bytes[i] == b'\'' {
            i = char_or_lifetime_end(text, i);
            continue;
        }
        if (bytes[i] == b'r' || bytes[i] == b'b')
            && let Some(end) = raw_string_end(text, i)
        {
            i = end;
            pending_test = false;
            pending_path = None;
            continue;
        }
        if bytes[i] == b'#'
            && (bytes.get(i + 1) == Some(&b'[')
                || (bytes.get(i + 1) == Some(&b'!') && bytes.get(i + 2) == Some(&b'[')))
            && let Some(len) = attribute_end(&text[i..])
        {
            let attr = &text[i..i + len];
            if attr.starts_with("#[") {
                if cfg_attr_is_test_only(attr) {
                    pending_test = true;
                }
                if let Some(p) = parse_path_attr(attr) {
                    pending_path = Some(p);
                }
            }
            i += len;
            continue;
        }
        if bytes[i] == b'{' {
            brace_depth += 1;
            pending_test = false;
            pending_path = None;
            i += 1;
            continue;
        }
        if bytes[i] == b'}' {
            brace_depth = brace_depth.saturating_sub(1);
            while scopes
                .last()
                .is_some_and(|scope| brace_depth <= scope.brace_depth)
            {
                scopes.pop();
            }
            pending_test = false;
            pending_path = None;
            i += 1;
            continue;
        }
        if bytes[i] == b';' {
            pending_test = false;
            pending_path = None;
            i += 1;
            continue;
        }
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &text[start..i];
            if word == "pub" {
                // Skip optional visibility scope `pub(...)` without clearing attributes on `mod`.
                let next = skip_ws_comments(i);
                if bytes.get(next) == Some(&b'(') {
                    let mut pdepth = 0usize;
                    let mut p = next;
                    while p < bytes.len() {
                        match bytes[p] {
                            b'(' => pdepth += 1,
                            b')' => {
                                pdepth = pdepth.saturating_sub(1);
                                if pdepth == 0 {
                                    p += 1;
                                    break;
                                }
                            }
                            _ => {}
                        }
                        p += 1;
                    }
                    i = p;
                }
                continue;
            }
            if word == "mod" && !(start >= 2 && &bytes[start - 2..start] == b"r#") {
                let name_start = skip_ws_comments(i);
                let mut name_end = name_start;
                while name_end < bytes.len()
                    && (bytes[name_end].is_ascii_alphanumeric() || bytes[name_end] == b'_')
                {
                    name_end += 1;
                }
                if name_end > name_start {
                    let mod_name = &text[name_start..name_end];
                    let after_name = skip_ws_comments(name_end);
                    let inherited_test = scopes.iter().any(|s| s.is_test);
                    let is_test = inherited_test || pending_test;
                    let explicit_path = pending_path.take();
                    pending_test = false;

                    let current_base = || -> PathBuf {
                        if scopes.is_empty() {
                            default_subdir.clone()
                        } else {
                            let mut base = default_subdir.clone();
                            for scope in &scopes {
                                base.push(&scope.dir);
                            }
                            base
                        }
                    };

                    if bytes.get(after_name) == Some(&b';') {
                        let resolved = if let Some(explicit) = explicit_path {
                            let base = if scopes.is_empty() {
                                parent_dir.to_path_buf()
                            } else {
                                current_base()
                            };
                            clean_rel(&base.join(explicit))
                        } else {
                            let base = current_base();
                            let direct = clean_rel(&base.join(format!("{mod_name}.rs")));
                            let nested = clean_rel(&base.join(mod_name).join("mod.rs"));
                            if known_files.contains(&direct) {
                                direct
                            } else {
                                nested
                            }
                        };
                        decls.push((resolved, is_test));
                        i = after_name + 1;
                        continue;
                    }
                    if bytes.get(after_name) == Some(&b'{') {
                        let dir = explicit_path
                            .map(PathBuf::from)
                            .unwrap_or_else(|| PathBuf::from(mod_name));
                        scopes.push(InlineModScope {
                            dir,
                            is_test,
                            brace_depth,
                        });
                        brace_depth += 1;
                        i = after_name + 1;
                        continue;
                    }
                }
            }
            pending_test = false;
            pending_path = None;
            continue;
        }
        i += 1;
    }
    decls
}

/// Files under one crate's `src/` that exist only under `#[cfg(test)]` (or `#[cfg(all(..., test, ...))]`)
/// or `#![cfg(test)]` or `*_tests.rs`, and are NOT also declared from any non-test production root.
fn test_only_files(sources: &BTreeMap<PathBuf, String>) -> BTreeSet<PathBuf> {
    let known: BTreeSet<PathBuf> = sources.keys().cloned().collect();
    let mut intrinsic_test = BTreeSet::new();
    let mut edges: BTreeMap<PathBuf, Vec<(PathBuf, bool)>> = BTreeMap::new();

    for (rel, text) in sources {
        let is_suffix_test = rel
            .file_name()
            .is_some_and(|name| name.to_string_lossy().ends_with("_tests.rs"));
        if is_suffix_test || has_inner_cfg_test(text) {
            intrinsic_test.insert(rel.clone());
        }
        edges.insert(rel.clone(), extract_mod_decls(rel, text, &known));
    }

    // BFS from all production crate entry points (`lib.rs`, `main.rs`, `bin/*.rs`, `bin/*/main.rs`)
    // following only non-test edges.
    let mut production_reachable = BTreeSet::new();
    let mut queue = VecDeque::new();
    for rel in &known {
        let is_entry = rel == Path::new("lib.rs")
            || rel == Path::new("main.rs")
            || rel.parent() == Some(Path::new("bin"))
            || (rel.file_name() == Some(std::ffi::OsStr::new("main.rs"))
                && rel.parent().and_then(Path::parent) == Some(Path::new("bin")));
        if is_entry && !intrinsic_test.contains(rel) && production_reachable.insert(rel.clone()) {
            queue.push_back(rel.clone());
        }
    }
    while let Some(file) = queue.pop_front() {
        if let Some(list) = edges.get(&file) {
            for (target, is_test) in list {
                if !*is_test
                    && known.contains(target)
                    && !intrinsic_test.contains(target)
                    && production_reachable.insert(target.clone())
                {
                    queue.push_back(target.clone());
                }
            }
        }
    }

    // Collect every file declared under a test-only `mod`, plus anything transitively declared by
    // a test-only file. Files also reached from a production root are never exempt.
    let mut test_only = intrinsic_test;
    let mut test_queue: VecDeque<PathBuf> = test_only.iter().cloned().collect();
    for list in edges.values() {
        for (target, is_test) in list {
            if *is_test
                && known.contains(target)
                && !production_reachable.contains(target)
                && test_only.insert(target.clone())
            {
                test_queue.push_back(target.clone());
            }
        }
    }
    while let Some(file) = test_queue.pop_front() {
        if let Some(list) = edges.get(&file) {
            for (target, _) in list {
                if known.contains(target)
                    && !production_reachable.contains(target)
                    && test_only.insert(target.clone())
                {
                    test_queue.push_back(target.clone());
                }
            }
        }
    }

    test_only
}

/// Scan one crate's `src/` file map, skipping test-only module files and `#[cfg(test)]` items.
fn scan_crate_sources(
    crate_label: &str,
    sources: &BTreeMap<PathBuf, String>,
    words: &[&str],
) -> Vec<String> {
    let skip = test_only_files(sources);
    let mut offenders = Vec::new();
    for (rel, raw) in sources {
        if skip.contains(rel) {
            continue;
        }
        let text = production_source(raw);
        for list in list_literals(&text, words) {
            offenders.push(format!("{crate_label}/{}: {list}", rel.display()));
        }
    }
    offenders
}

#[test]
fn workspace_crates_hold_no_table_list_literals() {
    let words = table_words();
    // Status has its own corpus comparisons. Provider tables are defined in aac-providers.
    const CHECKED_NOT_SCANNED: [&str; 2] = ["aac-providers", "aac-status"];
    // Store's account provider order is checked against the registry in provider_table.rs.
    // Admit one copy of each existing Store list until its legacy aliases can be derived.
    let mut store_lists = BTreeSet::from([
        "collect.rs: antigravity,claude,codex,qwen",
        "run_identity.rs: muse,muse,zai,zai,qwen",
        "secret.rs: codex,claude,antigravity,muse,cursor,kimi-code,qwen,zai,opencode-go,mistral",
    ]);
    let mut scanned_files = 0usize;
    let mut offenders = Vec::new();
    for entry in fs::read_dir(root().join("crates")).expect("crates") {
        let path = entry.expect("crate").path();
        if path
            .file_name()
            .is_some_and(|n| !CHECKED_NOT_SCANNED.iter().any(|skip| n == *skip))
            && path.join("src").is_dir()
        {
            let src_dir = path.join("src");
            let mut files = Vec::new();
            rust_files(&src_dir, &mut files);
            scanned_files += files.len();
            let mut sources = BTreeMap::new();
            for file in files {
                let rel = file.strip_prefix(&src_dir).expect("relative").to_path_buf();
                sources.insert(rel, fs::read_to_string(&file).expect("source"));
            }
            let label = src_dir.display().to_string();
            let found = scan_crate_sources(&label, &sources, &words);
            if path.ends_with("aac-store") {
                let prefix = format!("{label}/");
                offenders.extend(found.into_iter().filter(|offender| {
                    !offender
                        .strip_prefix(&prefix)
                        .is_some_and(|list| store_lists.remove(list))
                }));
            } else {
                offenders.extend(found);
            }
        }
    }
    assert!(scanned_files > 20, "found {scanned_files} files");
    assert!(
        offenders.is_empty(),
        "derive these from aac-providers instead:\n{}",
        offenders.join("\n")
    );
}

/// The guard's own scope: a test fixture may spell a provider list out, production code may not
/// (and nothing else is exempt).
#[test]
fn the_scan_skips_test_fixtures_and_still_catches_production_literals() {
    let words = table_words();
    let fixture = "#[cfg(test)]\nmod tests {\n    // \"claude\", \"codex\", \"cursor\"\n    const P: [&str; 3] = [\"claude\", \"codex\", \"cursor\"];\n}\n";
    assert!(list_literals(&production_source(fixture), &words).is_empty());
    let production = "const P: [&str; 3] = [\"claude\", \"codex\", \"cursor\"];\n";
    assert_eq!(
        list_literals(&production_source(production), &words).len(),
        1
    );
    let after = format!("{fixture}const P: [&str; 3] = [\"claude\", \"codex\", \"cursor\"];\n");
    assert_eq!(list_literals(&production_source(&after), &words).len(), 1);
    // Fixtures carry braces in strings, raw strings and chars; the skip must survive them.
    let tricky = "#[cfg(test)]\nmod tests {\n    fn f() { let s = \"}{ \\\" } {\"; let r = r#\"{ \"#; let c = '{'; }\n}\nconst P: [&str; 3] = [\"claude\", \"codex\", \"cursor\"];\n";
    assert_eq!(list_literals(&production_source(tricky), &words).len(), 1);
    // A test-only struct field ends at its comma: the production block after it is still held
    // to the tables (`aac-agent/src/apps/mod.rs` has such a field before `impl Host`).
    let field = "struct Host {\n    root: PathBuf,\n    #[cfg(test)]\n    system_root: Option<PathBuf>,\n}\n\nimpl Host {\n    const P: [&str; 3] = [\"claude\", \"codex\", \"cursor\"];\n}\n";
    assert_eq!(list_literals(&production_source(field), &words).len(), 1);
    // A decorated field with an attribute of its own is still only the field.
    let annotated = "struct Host {\n    #[cfg(test)]\n    #[allow(dead_code)]\n    test_only: bool,\n}\nconst P: [&str; 3] = [\"claude\", \"codex\", \"cursor\"];\n";
    assert_eq!(
        list_literals(&production_source(annotated), &words).len(),
        1
    );
}

#[test]
fn the_scan_skips_cfg_all_test_and_inner_cfg_test_without_exempting_production() {
    let words = table_words();
    let cfg_all = "#[cfg(all(test, target_os = \"linux\"))]\nmod linux_tests {\n    const P: [&str; 3] = [\"claude\", \"codex\", \"cursor\"];\n}\n#[cfg(all(unix, test))]\nmod unix_tests {\n    const Q: [&str; 3] = [\"kimi-code\", \"zai\", \"opencode-go\"];\n}\n";
    assert!(list_literals(&production_source(cfg_all), &words).is_empty());

    let inner_cfg = "// file comment\n#![cfg(test)]\nconst P: [&str; 3] = [\"claude\", \"codex\", \"cursor\"];\n";
    assert!(list_literals(&production_source(inner_cfg), &words).is_empty());

    // `cfg(not(test))` and `cfg(any(test, ...))` compile in production and stay guarded.
    let cfg_not = "#[cfg(not(test))]\nconst P: [&str; 3] = [\"claude\", \"codex\", \"cursor\"];\n";
    assert_eq!(list_literals(&production_source(cfg_not), &words).len(), 1);
    let cfg_any = "#[cfg(any(test, feature = \"extra\"))]\nconst P: [&str; 3] = [\"claude\", \"codex\", \"cursor\"];\n";
    assert_eq!(list_literals(&production_source(cfg_any), &words).len(), 1);

    // A comment mentioning `#[cfg(test)]` must not eat the production code after it.
    let commented = "// note about #[cfg(test)] items\nconst P: [&str; 3] = [\"claude\", \"codex\", \"cursor\"];\n";
    assert_eq!(
        list_literals(&production_source(commented), &words).len(),
        1
    );
}

#[test]
fn the_scan_skips_out_of_line_cfg_test_modules_and_still_catches_production_files() {
    let words = table_words();
    let literal = "fn fixture() { let _ = vec![\"claude\", \"codex\", \"cursor\"]; }\n";
    let mut sources = BTreeMap::new();
    sources.insert(
        PathBuf::from("lib.rs"),
        concat!(
            "mod prod;\n",
            "mod dual;\n",
            "#[cfg(test)]\nmod direct_test_mod;\n",
            "#[cfg(all(unix, test))]\nmod all_test_mod;\n",
            "#[cfg(test)]\n#[path = \"custom_oracle.rs\"]\nmod oracle;\n",
            "#[cfg(test)]\nmod nested_root;\n",
            "#[cfg(test)]\n#[path = \"dual.rs\"]\nmod dual_test_alias;\n",
        )
        .to_owned(),
    );
    sources.insert(
        PathBuf::from("prod.rs"),
        "#[cfg(test)]\n#[path = \"prod_oracle.rs\"]\nmod oracle;\n".to_owned(),
    );
    sources.insert(PathBuf::from("direct_test_mod.rs"), literal.to_owned());
    sources.insert(PathBuf::from("all_test_mod.rs"), literal.to_owned());
    sources.insert(PathBuf::from("custom_oracle.rs"), literal.to_owned());
    sources.insert(PathBuf::from("prod_oracle.rs"), literal.to_owned());
    sources.insert(
        PathBuf::from("nested_root/mod.rs"),
        "mod child_helper;\n".to_owned(),
    );
    sources.insert(
        PathBuf::from("nested_root/child_helper.rs"),
        literal.to_owned(),
    );
    sources.insert(PathBuf::from("dual.rs"), literal.to_owned());
    sources.insert(PathBuf::from("orphan.rs"), literal.to_owned());

    let offenders = scan_crate_sources("fixture", &sources, &words);
    assert_eq!(
        offenders,
        vec![
            "fixture/dual.rs: claude,codex,cursor".to_owned(),
            "fixture/orphan.rs: claude,codex,cursor".to_owned(),
        ]
    );
}

#[test]
fn the_scan_finds_a_copied_list() {
    let words = table_words();
    let copy = r#"const P: &[&str] = &["claude", "codex", "cursor"]; fn f(p: &str) -> bool { matches!(p, "kimi-code" | "zai" | "opencode-go") }"#;
    assert_eq!(list_literals(copy, &words).len(), 2);
    assert!(list_literals(r#"["codex", "claude"].contains(&p)"#, &words).is_empty());
}

#[test]
fn leptos_hand_lists_equal_the_table() {
    if SYNTHETIC {
        return;
    }
    let dashboard = ids(dashboard_providers());
    let charts = source("web-dashboard/leptos/src/ui/charts.rs");
    let hue = literals(
        &charts,
        "pub fn provider_hue(provider: &str) -> String {",
        "=>",
        "charts.rs",
    );
    assert_eq!(hue, dashboard, "charts.rs provider_hue");
    let icons = source("web-dashboard/leptos/src/ui/icons.rs");
    let known = literals(&icons, "let known = matches!(", ");", "icons.rs");
    assert_eq!(known, dashboard, "icons.rs ProviderMark");
}

#[test]
fn native_hand_lists_equal_the_table() {
    if SYNTHETIC {
        return;
    }
    let secret = source("crates/aac-store/src/secret.rs");
    let mut account = literals(
        &secret,
        "pub const ACCOUNT_PROVIDERS: [&str; ",
        "];",
        "secret.rs",
    );
    let mut dashboard = ids(dashboard_providers());
    account.sort();
    dashboard.sort();
    assert_eq!(
        account, dashboard,
        "aac-store ACCOUNT_PROVIDERS (any order)"
    );
    let protocol = source("native/aac-usage/src/protocol.rs");
    let kinds = literals(&protocol, "pub const KINDS: [&str; ", "];", "protocol.rs");
    assert_eq!(
        kinds,
        scanner_kinds().collect::<Vec<_>>(),
        "aac-usage KINDS"
    );
    let extra = literals_after(
        &protocol,
        "for (kind, paths) in &extra_roots {",
        "let ok = [",
        "]",
        "protocol.rs",
    );
    let expected: Vec<&str> = ANALYTICS_TOOLS
        .iter()
        .filter(|t| t.extra_roots)
        .map(|t| t.id)
        .collect();
    assert_eq!(extra, expected, "aac-usage extraRoots kinds");
}

#[test]
fn synthetic_rows_join_the_end_of_each_table() {
    let last = PROVIDERS.last().expect("rows");
    assert_eq!(last.id.as_str() == "zz-synthetic", SYNTHETIC);
    assert_eq!(provider("zz-synthetic").is_some(), SYNTHETIC);
    assert_eq!(is_dashboard_provider("zz-synthetic"), SYNTHETIC);
    assert_eq!(
        card_providers().any(|p| p.id.as_str() == "zz-synthetic"),
        SYNTHETIC
    );
    assert_eq!(scanner_kinds().any(|k| k == "zz-tool"), SYNTHETIC);
    assert_eq!(is_usage_log_tool("zz-log"), SYNTHETIC);
}
