//! Wire vocabulary capture and drift check (`check wire-words`).
//!
//! Ports `scripts/foundation/generate-wire-words.mjs`: capture cause/state vocabulary from the
//! native reset route and retained browser-bridge Python ASTs; rows of retired sources are kept
//! from the committed table. `--check` detects source drift without updating the committed table.
use crate::build::{Result, sha};
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::Command,
    sync::LazyLock,
};

const WORDS: &str = "tests/spec/wire-words.json";
const HASHES: &str = "tests/spec/wire-source-hashes.json";
const CAUSES: &str = "tests/spec/wire-causes.json";
const RESET_ROUTE: &str = "crates/aac-http/src/public_auth/reset_routes.rs";

/// One committed wire word, in the table's field order.
#[derive(Serialize)]
struct Row {
    word: String,
    cause: Value,
    sources: Vec<String>,
}

fn wire() -> &'static Regex {
    static WIRE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[a-z][a-z0-9]*(?:[_-][a-z0-9]+)*$").expect("wire word pattern")
    });
    &WIRE
}

fn cause_rules() -> &'static [(Regex, &'static str)] {
    static RULES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
        [
            (r"timeout|timed_out|deadline", "timeout"),
            (r"cancel|abort", "cancelled"),
            (r"permission|access_denied", "permission_denied"),
            (r"rate_limit|cooldown", "rate_limited"),
            (
                r"identity.*mismatch|mismatch.*identity",
                "identity_mismatch",
            ),
            (r"team.*mismatch", "team_mismatch"),
            (
                r"identity.*(?:missing|unavailable|unknown)",
                "identity_unavailable",
            ),
            (r"signin|sign_in|login", "signin_needed"),
            (r"auth|unauthorized", "auth_required"),
            (r"ssh|unreachable|transport|disconnected", "ssh_unreachable"),
            (r"not_installed|not_found|missing|absent", "not_installed"),
            (r"invalid|corrupt|malformed|damaged|parse", "damaged"),
            (r"blocked|policy|disabled|refused|unsupported", "refused"),
            (r"held|paused", "held"),
            (r"busy|locked|in_use", "busy"),
            (r"failed|error|unavailable|unknown", "provider_error"),
        ]
        .iter()
        .map(|(pattern, cause)| (Regex::new(pattern).expect("cause pattern"), *cause))
        .collect()
    });
    &RULES
}

/// The committed overrides win; the pattern chain answers the rest, and feature success,
/// progress and absence states stay `null` rather than becoming fabricated failures.
fn cause(word: &str, overrides: &Value) -> Value {
    if let Some(value) = overrides.get(word) {
        return value.clone();
    }
    for (rule, name) in cause_rules() {
        if rule.is_match(word) {
            return Value::String((*name).to_owned());
        }
    }
    Value::Null
}

/// `en` collation over the wire alphabet ranks `_` before `-`, then digits, then letters.
/// Rust's byte order puts `-` (0x2D) first, so the table uses this order explicitly.
fn rank(c: char) -> u8 {
    match c {
        '_' => 0,
        '-' => 1,
        '0'..='9' => 2 + (c as u8 - b'0'),
        'a'..='z' => 12 + (c as u8 - b'a'),
        _ => u8::MAX,
    }
}

fn collate(a: &str, b: &str) -> std::cmp::Ordering {
    a.chars().map(rank).cmp(b.chars().map(rank))
}

fn add(words: &mut BTreeMap<String, BTreeSet<String>>, word: &str, source: &str) {
    if !wire().is_match(word) {
        return;
    }
    words
        .entry(word.to_owned())
        .or_default()
        .insert(source.to_owned());
}

fn source_path(source: &str) -> &str {
    source.split(':').next().unwrap_or(source)
}

fn collect_python(dir: &Path, out: &mut Vec<String>) -> Result<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    let mut entries = fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.is_dir() {
            if ["__pycache__", "__tests__", "node_modules"].contains(&name.as_str()) {
                continue;
            }
            collect_python(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "py") && !name.starts_with("test") {
            out.push(path.to_string_lossy().to_string());
        }
    }
    Ok(())
}

/// The browser-bridge Python ASTs are read by the Python parser itself; no script remains, so
/// this step runs only if a Python file exists under `scripts/`.
const PYTHON_AST_SCAN: &str = r#"
import ast,json,pathlib,re,sys
root=pathlib.Path(sys.argv[1]); out=[]
context=re.compile(r'(cause|reason|status|state|failure|error.?code|read_failures)',re.I)
def emit(node,path,label):
    for child in ast.walk(node):
        if isinstance(child,ast.Constant) and isinstance(child.value,str): out.append([child.value,path.relative_to(root).as_posix()+':'+label])
for path in sorted((root/'scripts').rglob('*.py')):
    if any(p in ('__pycache__','__tests__','node_modules') for p in path.parts) or path.name.startswith('test'): continue
    tree=ast.parse(path.read_text(encoding='utf-8'),filename=str(path))
    for node in ast.walk(tree):
        if isinstance(node,(ast.Assign,ast.AnnAssign)):
            targets=node.targets if isinstance(node,ast.Assign) else [node.target]
            label=' '.join(ast.unparse(t) for t in targets)
            if context.search(label) and node.value: emit(node.value,path,label)
        elif isinstance(node,ast.Dict):
            for key,value in zip(node.keys,node.values):
                if isinstance(key,ast.Constant) and isinstance(key.value,str) and context.search(key.value): emit(value,path,key.value)
        elif isinstance(node,ast.Compare):
            label=ast.unparse(node.left)
            if context.search(label):
                for value in node.comparators: emit(value,path,label)
        elif isinstance(node,ast.Call):
            label=ast.unparse(node.func)
            if re.search(r'(failure|error)$',label,re.I) and node.args: emit(node.args[0],path,label)
            for keyword in node.keywords:
                if keyword.arg and context.search(keyword.arg): emit(keyword.value,path,keyword.arg)
print(json.dumps(out))
"#;

fn python_words(root: &Path) -> Result<Vec<(String, String)>> {
    let mut files = Vec::new();
    collect_python(&root.join("scripts"), &mut files)?;
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let output = Command::new("python3")
        .args(["-c", PYTHON_AST_SCAN])
        .arg(root)
        .output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

/// Regenerate the wire vocabulary table (or check it with `--check`).
pub fn run(root: &Path, args: &[String]) -> Result<()> {
    let mut words: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    // Rows whose source file no longer exists are carried forward from the committed table as
    // frozen provenance, so regenerating never drops a word a native reader still accepts.
    let committed: Value = serde_json::from_str(&fs::read_to_string(root.join(WORDS))?)?;
    for row in committed.as_array().ok_or("committed wire table")? {
        let word = row["word"].as_str().ok_or("wire word")?;
        for source in row["sources"].as_array().ok_or("wire sources")? {
            let source = source.as_str().ok_or("wire source")?;
            if !root.join(source_path(source)).exists() {
                add(&mut words, word, source);
            }
        }
    }

    // Reset replies now come from the native HTTP route's refusal allowlist.
    let reset_source = fs::read_to_string(root.join(RESET_ROUTE))?;
    let safe = Regex::new(r"const SAFE_REASONS: &\[&str\] = &\[([^\]]+)\];")?;
    let reasons = safe
        .captures(&reset_source)
        .ok_or("Rust reset refusal table is missing")?;
    let reason_word = Regex::new("\"([^\"]+)\"")?;
    for captured in reason_word.captures_iter(&reasons[1]) {
        add(
            &mut words,
            &captured[1],
            &format!("{RESET_ROUTE}:SAFE_REASONS"),
        );
    }
    let inventory = Regex::new("\"(reset-inventory-unavailable)\"")?
        .captures(&reset_source)
        .ok_or("Rust reset inventory refusal is missing")?;
    add(
        &mut words,
        &inventory[1],
        &format!("{RESET_ROUTE}:inventory"),
    );

    for (word, source) in python_words(root)? {
        add(&mut words, &word, &source);
    }

    let overrides: Value = serde_json::from_str(&fs::read_to_string(root.join(CAUSES))?)?;
    let mut rows = words
        .into_iter()
        .map(|(word, sources)| Row {
            cause: cause(&word, &overrides),
            word,
            sources: sources.into_iter().collect(),
        })
        .collect::<Vec<_>>();
    rows.sort_by(|a, b| collate(&a.word, &b.word));

    // The summary counts every provenance source across all rows, exactly as the retired
    // JavaScript command did (`450 wire words from 191 sources`).
    let sources = rows
        .iter()
        .flat_map(|row| row.sources.iter().map(|s| source_path(s)))
        .collect::<BTreeSet<_>>();
    // Only live sources are fingerprinted; retired ones have no file left to drift.
    let mut fingerprints = BTreeMap::new();
    for path in &sources {
        if root.join(path).exists() {
            fingerprints.insert((*path).to_owned(), sha(&fs::read(root.join(path))?));
        }
    }

    let output = format!("{}\n", serde_json::to_string_pretty(&rows)?);
    let fingerprint_output = format!("{}\n", serde_json::to_string_pretty(&fingerprints)?);
    if args.iter().any(|arg| arg == "--check") {
        if fs::read_to_string(root.join(WORDS))? != output {
            return Err("wire vocabulary drift; regenerate and review".into());
        }
        if fs::read_to_string(root.join(HASHES))? != fingerprint_output {
            return Err("wire vocabulary source drift; regenerate and review".into());
        }
    } else {
        fs::write(root.join(WORDS), output)?;
        fs::write(root.join(HASHES), fingerprint_output)?;
    }
    println!("{} wire words from {} sources", rows.len(), sources.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn en_collation_orders_punctuation_digits_letters() {
        let mut words = vec![
            "activation_busy",
            "activation-running",
            "zz",
            "a0",
            "a_",
            "a-",
            "a1",
            "ab",
            "-a",
            "_a",
        ];
        words.sort_by(|a, b| collate(a, b));
        assert_eq!(
            words,
            [
                "_a",
                "-a",
                "a_",
                "a-",
                "a0",
                "a1",
                "ab",
                "activation_busy",
                "activation-running",
                "zz",
            ]
        );
    }

    #[test]
    fn overrides_win_and_missing_causes_stay_null() {
        let overrides = serde_json::json!({"known_word": "held", "ok": null});
        assert_eq!(cause("known_word", &overrides), serde_json::json!("held"));
        assert_eq!(cause("ok", &overrides), Value::Null);
        assert_eq!(
            cause("signin_retry", &overrides),
            serde_json::json!("signin_needed")
        );
        assert_eq!(cause("installed_no_logs", &overrides), Value::Null);
    }
}
