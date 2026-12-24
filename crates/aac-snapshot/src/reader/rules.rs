use super::*;
const BEGIN: &str = "<!-- aac-usage rules: start (managed by `aac-usage install-rules`; edits inside are overwritten) -->";
const END: &str = "<!-- aac-usage rules: end -->";
pub(super) fn text(folder: Option<&Path>) -> String {
    text_with(folder, false)
}

pub(super) fn printed(folder: Option<&Path>) -> String {
    text_with(folder, true)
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

const CURLY_APOSTROPHES: [char; 4] = ['\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'];

fn ends_a_single_quoted_literal(c: char) -> bool {
    c == '\'' || CURLY_APOSTROPHES.contains(&c)
}

fn powershell_quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if ends_a_single_quoted_literal(c) {
            out.push(c);
            out.push(c);
        } else {
            out.push(c);
        }
    }
    out
}

fn text_with(folder: Option<&Path>, mapped: bool) -> String {
    let command = folder.map(|p| {
        let path = p.join(if cfg!(windows) {
            "aac-usage.cmd"
        } else {
            "aac-usage"
        });
        let text = path.display().to_string();
        if cfg!(windows) {
            format!("& '{}'", powershell_quote(&text))
        } else {
            format!("'{}'", text.replace('\'', "'\\''"))
        }
    });
    let cmd = match command {
        Some(command) => inline_code(&command),
        None => format!(
            "{} (<folder> is the shared folder the dashboard writes to)",
            inline_code("aac-usage")
        ),
    };
    let entries = folder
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
    include_str!("rules.txt")
        .replace("__COMMAND__", &cmd)
        .replace(
            "__LOCATIONS__",
            &if places.is_empty() {
                String::new()
            } else {
                format!(" ({})", places.join(", "))
            },
        )
}
fn is_link_path(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => meta.file_type().is_symlink() || is_reparse_point(&meta),
        Err(_) => false,
    }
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
fn link_walk(path: &Path, root: Option<&Path>) -> Vec<PathBuf> {
    let mut parts = Vec::new();
    let mut current = path.to_path_buf();
    loop {
        if root.is_some_and(|r| current == r) {
            break;
        }
        parts.push(current.clone());
        let Some(parent) = current.parent().map(|p| p.to_path_buf()) else {
            break;
        };
        if root.is_some_and(|r| parent == r) {
            break;
        }
        current = parent;
    }
    parts
}
fn check_link_path(path: &Path, root: Option<&Path>) -> Result<(), String> {
    for current in link_walk(path, root) {
        if is_link_path(&current) {
            return Err(format!(
                "{} is a link; edit by hand or paste `aac-usage rules`",
                path.display()
            ));
        }
    }
    Ok(())
}
fn has_linked_ancestor(path: &Path, root: Option<&Path>) -> bool {
    let parent = path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    link_walk(&parent, root)
        .iter()
        .any(|current| is_link_path(current))
}
#[cfg(windows)]
fn same_resolved_file(first: &Path, second: &Path) -> bool {
    let Ok(first_canon) = std::fs::canonicalize(first) else {
        return false;
    };
    let Ok(second_canon) = std::fs::canonicalize(second) else {
        return false;
    };
    if first_canon == second_canon {
        return true;
    }
    aac_files::hard_link_identity(&first_canon).is_some()
        && aac_files::hard_link_identity(&first_canon)
            == aac_files::hard_link_identity(&second_canon)
}
#[cfg(unix)]
fn same_resolved_file(first: &Path, second: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let identity = |path: &Path| {
        let meta = std::fs::metadata(path).ok()?;
        meta.is_file().then(|| (meta.dev(), meta.ino()))
    };
    identity(first).is_some_and(|first| identity(second) == Some(first))
}
fn read_through(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}
fn pre_status(
    path: &Path,
    root: Option<&Path>,
    targets: Option<&[PathBuf]>,
    accounted: &std::collections::HashMap<(u64, u64), u32>,
) -> Option<(&'static str, String)> {
    if !is_link_path(path) && !has_linked_ancestor(path, root) {
        return None;
    }
    if !path.is_file() {
        return None;
    }
    let old = read_through(path)?;
    if old.contains("<!-- agent-core:") {
        return Some(("managed", old));
    }
    let targets = targets?;
    for other in targets {
        if is_link_path(other) || has_linked_ancestor(other, root) {
            continue;
        }
        if same_resolved_file(path, other) && check_write(other, accounted, root).is_ok() {
            return Some(("linked", old));
        }
    }
    None
}
fn file_identity(path: &Path) -> Option<(u64, u64)> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some((meta.dev(), meta.ino()))
    }
    #[cfg(windows)]
    {
        aac_files::hard_link_identity(path)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = meta;
        None
    }
}
fn link_count(path: &Path) -> Option<u32> {
    aac_files::link_count(path)
}
fn accounted_groups(
    paths: &[PathBuf],
    root: Option<&Path>,
) -> std::collections::HashMap<(u64, u64), u32> {
    let mut groups = std::collections::HashMap::new();
    for candidate in paths {
        if check_link_path(candidate, root).is_err() {
            continue;
        }
        if let Some(identity) = file_identity(candidate) {
            *groups.entry(identity).or_insert(0) += 1;
        }
    }
    groups
}
fn check_write(
    path: &Path,
    accounted: &std::collections::HashMap<(u64, u64), u32>,
    root: Option<&Path>,
) -> Result<(), String> {
    check_link_path(path, root)?;
    let Some(identity) = file_identity(path) else {
        return Ok(());
    };
    let allowed = accounted.get(&identity).copied().unwrap_or(1);
    if link_count(path).is_some_and(|count| count > allowed) {
        return Err(format!(
            "{} has an unaccounted hard link; edit by hand or paste `aac-usage rules`",
            path.display()
        ));
    }
    Ok(())
}
fn install_block_accounted(
    path: &Path,
    text: &str,
    accounted: &std::collections::HashMap<(u64, u64), u32>,
    root: Option<&Path>,
    targets: Option<&[PathBuf]>,
) -> Result<&'static str, String> {
    use std::io::Write;
    if let Some((status, _)) = pre_status(path, root, targets, accounted) {
        return Ok(status);
    }
    check_write(path, accounted, root)?;
    let old = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.to_string()),
    };
    if old.contains("<!-- agent-core:") {
        return Ok("managed");
    }
    let eol = if old.contains("\r\n") { "\r\n" } else { "\n" };
    let block = format!("{BEGIN}\n{}{END}\n", text.replace("\r\n", "\n")).replace('\n', eol);
    let new = if let Some(start) = old.find(BEGIN) {
        let rest = &old[start + BEGIN.len()..];
        let Some(end_offset) = rest.find(END) else {
            return Err("an aac-usage rules block has no end marker; fix it by hand".into());
        };
        let end_at = start + BEGIN.len() + end_offset + END.len();
        let mut suffix_at = end_at;
        if old[suffix_at..].starts_with("\r\n") {
            suffix_at += 2;
        } else if old[suffix_at..].starts_with(['\r', '\n']) {
            suffix_at += 1;
        }
        format!("{}{block}{}", &old[..start], &old[suffix_at..])
    } else if !old.is_empty() && !old.ends_with(['\n', '\r']) {
        format!("{old}{eol}{block}")
    } else {
        format!("{old}{block}")
    };
    if old == new {
        return Ok("unchanged");
    }
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    f.write_all(new.as_bytes()).map_err(|e| e.to_string())?;
    Ok("updated")
}
/// Replace the managed aac-usage block in place, keeping every other byte.
///
/// Refuses linked paths and unaccounted hard links. When `root` is given it
/// bounds the parent walk: the target and folders below `root` are checked,
/// `root` itself and above are not. Callers that already resolved which
/// targets share a file pass that set through `install_block_accounted`
/// (used by `install()`); this entry point treats every hard-linked file
/// as unaccounted.
pub fn install_block(path: &Path, text: &str, root: Option<&Path>) -> Result<&'static str, String> {
    install_block_accounted(path, text, &std::collections::HashMap::new(), root, None)
}
#[cfg(test)]
pub(super) fn install_block_with_accounted(
    path: &Path,
    text: &str,
    accounted: &std::collections::HashMap<(u64, u64), u32>,
) -> Result<&'static str, String> {
    install_block_accounted(
        path,
        text,
        accounted,
        Some(path.parent().unwrap_or(path)),
        None,
    )
}
#[cfg(all(test, unix))]
pub(super) fn install_block_with_targets_for_test(
    path: &Path,
    text: &str,
    root: &Path,
    targets: &[PathBuf],
) -> Result<&'static str, String> {
    let accounted = accounted_groups(targets, Some(root));
    install_block_accounted(path, text, &accounted, Some(root), Some(targets))
}
#[cfg(test)]
pub(super) fn accounted_for_test(
    paths: &[PathBuf],
    root: &Path,
) -> std::collections::HashMap<(u64, u64), u32> {
    accounted_groups(paths, Some(root))
}
pub(super) fn install(folder: Option<&Path>) -> Result<String, String> {
    use std::fmt::Write;
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .ok_or("aac-usage: home unavailable")?;
    let mut targets = vec![
        (".claude", "CLAUDE.md", true),
        (".codex", "AGENTS.md", true),
        (".omp", "agent/AGENTS.md", true),
        (".gemini", "GEMINI.md", true),
        (".claude-t3", "CLAUDE.md", true),
        (".codex-t3", "AGENTS.override.md", false),
    ]
    .into_iter()
    .map(|(root, name, create)| (root, home.join(root).join(name), create))
    .collect::<Vec<_>>();
    for (base, name) in [
        (".claude-t3", "CLAUDE.md"),
        (".codex-t3", "AGENTS.override.md"),
    ] {
        if let Ok(entries) = std::fs::read_dir(home.join(base)) {
            let mut children = entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_dir() && p.join(name).is_file())
                .collect::<Vec<_>>();
            children.sort();
            targets.extend(children.into_iter().map(|p| (base, p.join(name), false)));
        }
    }
    let mut actionable: Vec<(String, PathBuf)> = Vec::new();
    let mut out = String::new();
    let mut pending: Vec<String> = Vec::new();
    for (root, path, create) in targets {
        if !home.join(root).is_dir() {
            pending.push(format!("skip      {} (no {root} here)", path.display()));
            continue;
        }
        if !create && !path.is_file() {
            continue;
        }
        actionable.push((root.to_string(), path));
    }
    let target_paths = actionable
        .iter()
        .map(|(_, p)| p.clone())
        .collect::<Vec<_>>();
    let accounted = accounted_groups(&target_paths, Some(&home));
    for line in &pending {
        out.push_str(line);
        out.push('\n');
    }
    for (_root, path) in actionable {
        match install_block_accounted(
            &path,
            &text(folder),
            &accounted,
            Some(&home),
            Some(&target_paths),
        ) {
            Ok(status) => {
                let _ = writeln!(out, "{status:9} {}", path.display());
            }
            Err(e) => {
                let _ = writeln!(out, "error     {} ({e})", path.display());
            }
        }
    }
    out.push_str("Cursor keeps user rules in its settings: paste `aac-usage rules` into Settings > Rules > User Rules.\n");
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn managed_rules_keep_crlf_and_existing_hardlinks() {
        let root = tempfile::tempdir()
            .expect("valid offline reader fixture")
            .keep();
        let path = root.join("rules.md");
        let alias = root.join("alias.md");
        std::fs::write(&path, "Before\r\n").expect("valid offline reader fixture");
        std::fs::hard_link(&path, &alias).expect("valid offline reader fixture");
        let accounted = accounted_for_test(&[path.clone(), alias.clone()], &root);
        assert_eq!(
            install_block_with_accounted(&path, "new\n", &accounted)
                .expect("valid offline reader fixture"),
            "updated"
        );
        let first = std::fs::read(&alias).expect("valid offline reader fixture");
        assert_eq!(
            std::fs::read(&path).expect("valid offline reader fixture"),
            first
        );
        assert!(first.windows(2).any(|w| w == b"\r\n"));
        assert_eq!(
            install_block_with_accounted(&path, "new\n", &accounted)
                .expect("valid offline reader fixture"),
            "unchanged"
        );
        std::fs::write(&path, format!("Before\n{BEGIN}\nbroken\n"))
            .expect("valid offline reader fixture");
        assert!(install_block_with_accounted(&path, "new\n", &accounted).is_err());
    }
    #[test]
    fn exact_block_replace_keeps_every_other_byte() {
        let root = tempfile::tempdir()
            .expect("valid offline reader fixture")
            .keep();
        let path = root.join("exact.md");
        let initial = format!("Before  \n{BEGIN}\nold\n{END}\nSuffix  \n\nAfter\n");
        std::fs::write(&path, &initial).expect("valid offline reader fixture");
        assert_eq!(
            install_block(&path, "new\n", Some(root.as_path()))
                .expect("valid offline reader fixture"),
            "updated"
        );
        assert_eq!(
            std::fs::read_to_string(&path).expect("valid offline reader fixture"),
            format!("Before  \n{BEGIN}\nnew\n{END}\nSuffix  \n\nAfter\n")
        );
        let crlf = root.join("crlf.md");
        let crlf_initial = format!("Before\r\n{BEGIN}\r\nold\r\n{END}\r\nSuffix\r\n");
        std::fs::write(&crlf, &crlf_initial).expect("valid offline reader fixture");
        assert_eq!(
            install_block(&crlf, "new\n", Some(root.as_path()))
                .expect("valid offline reader fixture"),
            "updated"
        );
        assert_eq!(
            std::fs::read(&crlf).expect("valid offline reader fixture"),
            format!("Before\r\n{BEGIN}\r\nnew\r\n{END}\r\nSuffix\r\n").into_bytes()
        );
        let append = root.join("append.md");
        std::fs::write(&append, "Before without newline").expect("valid offline reader fixture");
        assert_eq!(
            install_block(&append, "new\n", Some(root.as_path()))
                .expect("valid offline reader fixture"),
            "updated"
        );
        assert_eq!(
            std::fs::read_to_string(&append).expect("valid offline reader fixture"),
            format!("Before without newline\n{BEGIN}\nnew\n{END}\n")
        );
        let hard = root.join("append-hard-break.md");
        std::fs::write(&hard, "Before  ").expect("valid offline reader fixture");
        assert_eq!(
            install_block(&hard, "new\n", Some(root.as_path()))
                .expect("valid offline reader fixture"),
            "updated"
        );
        assert_eq!(
            std::fs::read_to_string(&hard).expect("valid offline reader fixture"),
            format!("Before  \n{BEGIN}\nnew\n{END}\n")
        );
    }
    #[cfg(unix)]
    #[test]
    fn symlink_to_install_target_is_linked_and_core_through_link_is_managed() {
        let root = tempfile::tempdir()
            .expect("valid offline reader fixture")
            .keep();
        let home = root.join("home");
        let dest = home.join(".claude-t3/CLAUDE.md");
        std::fs::create_dir_all(dest.parent().expect("parent"))
            .expect("valid offline reader fixture");
        std::fs::write(&dest, "Before\n").expect("valid offline reader fixture");
        let link = home.join(".claude-t3/a/CLAUDE.md");
        std::fs::create_dir_all(link.parent().expect("parent"))
            .expect("valid offline reader fixture");
        std::os::unix::fs::symlink("../CLAUDE.md", &link).expect("valid offline reader fixture");
        assert_eq!(
            install_block_with_targets_for_test(
                &link,
                "new\n",
                &home,
                &[dest.clone(), link.clone()]
            )
            .expect("valid offline reader fixture"),
            "linked"
        );
        assert_eq!(
            std::fs::read(&dest).expect("valid offline reader fixture"),
            b"Before\n"
        );
        std::fs::write(&dest, "<!-- agent-core: x\n").expect("valid offline reader fixture");
        assert_eq!(
            install_block_with_targets_for_test(
                &link,
                "new\n",
                &home,
                &[dest.clone(), link.clone()]
            )
            .expect("valid offline reader fixture"),
            "managed"
        );
        assert_eq!(
            std::fs::read(&dest).expect("valid offline reader fixture"),
            b"<!-- agent-core: x\n"
        );
    }
    #[cfg(unix)]
    #[test]
    fn home_under_a_symlink_still_updates() {
        let root = tempfile::tempdir()
            .expect("valid offline reader fixture")
            .keep();
        let real_home = root.join("real-home");
        std::fs::create_dir_all(&real_home).expect("valid offline reader fixture");
        let link_home = root.join("link-home");
        std::os::unix::fs::symlink(&real_home, &link_home).expect("valid offline reader fixture");
        let path = link_home.join(".claude/CLAUDE.md");
        assert_eq!(
            install_block(&path, "new\n", Some(&link_home)).expect("valid offline reader fixture"),
            "updated"
        );
        assert_eq!(
            std::fs::read_to_string(real_home.join(".claude/CLAUDE.md").as_path())
                .expect("valid offline reader fixture"),
            format!("{BEGIN}\nnew\n{END}\n")
        );
    }
    #[test]
    fn unaccounted_hard_link_is_refused_before_any_write() {
        let root = tempfile::tempdir()
            .expect("valid offline reader fixture")
            .keep();
        let path = root.join("rules.md");
        let alias = root.join("alias.md");
        std::fs::write(&path, "Before\n").expect("valid offline reader fixture");
        std::fs::hard_link(&path, &alias).expect("valid offline reader fixture");
        let error = install_block(&path, "new\n", Some(root.as_path()))
            .expect_err("unaccounted alias refused");
        assert!(error.contains("unaccounted hard link"), "{error}");
        assert!(error.contains("edit by hand"), "{error}");
        assert_eq!(
            std::fs::read(&path).expect("valid offline reader fixture"),
            b"Before\n"
        );
        assert_eq!(
            std::fs::read(&alias).expect("valid offline reader fixture"),
            b"Before\n"
        );
    }
    #[cfg(unix)]
    #[test]
    fn symlink_target_is_refused_before_any_write() {
        let root = tempfile::tempdir()
            .expect("valid offline reader fixture")
            .keep();
        let victim = root.join("victim.md");
        std::fs::write(&victim, "Victim\n").expect("valid offline reader fixture");
        let link = root.join("link.md");
        std::os::unix::fs::symlink(&victim, &link).expect("valid offline reader fixture");
        let error =
            install_block(&link, "new\n", Some(root.as_path())).expect_err("symlink refused");
        assert!(error.contains("is a link"), "{error}");
        assert!(error.contains("edit by hand"), "{error}");
        assert_eq!(
            std::fs::read(&victim).expect("valid offline reader fixture"),
            b"Victim\n"
        );
        let real_dir = root.join("real");
        std::fs::create_dir(&real_dir).expect("valid offline reader fixture");
        let link_dir = root.join("linkdir");
        std::os::unix::fs::symlink(&real_dir, &link_dir).expect("valid offline reader fixture");
        let nested = link_dir.join("CLAUDE.md");
        let error = install_block(&nested, "new\n", Some(root.as_path()))
            .expect_err("parent symlink refused");
        assert!(error.contains("is a link"), "{error}");
        assert!(!real_dir.join("CLAUDE.md").exists());
    }
    #[cfg(windows)]
    #[test]
    fn junction_target_is_refused_before_any_write() {
        let root = tempfile::tempdir()
            .expect("valid offline reader fixture")
            .keep();
        let victim_dir = root.join("victim-dir");
        std::fs::create_dir(&victim_dir).expect("valid offline reader fixture");
        let victim = victim_dir.join("CLAUDE.md");
        std::fs::write(&victim, "Victim\n").expect("valid offline reader fixture");
        let link_dir = root.join("linkdir");
        let status = std::process::Command::new("cmd")
            .args([
                "/c",
                "mklink",
                "/J",
                link_dir.to_str().expect("path"),
                victim_dir.to_str().expect("path"),
            ])
            .status()
            .expect("mklink runs");
        assert!(status.success());
        let nested = link_dir.join("CLAUDE.md");
        let error =
            install_block(&nested, "new\n", Some(root.as_path())).expect_err("junction refused");
        assert!(error.contains("is a link"), "{error}");
        assert!(error.contains("edit by hand"), "{error}");
        assert_eq!(
            std::fs::read(&victim).expect("valid offline reader fixture"),
            b"Victim\n"
        );
    }
    #[test]
    fn agent_core_files_are_left_alone_and_behavior_without_the_marker_is_unchanged() {
        let root = tempfile::tempdir()
            .expect("valid offline reader fixture")
            .keep();
        let with_old_block = root.join("with-block.md");
        let with_old_block_content = format!(
            "Before\r\n{BEGIN}\r\nold\r\n{END}\r\n<!-- agent-core: 2026-12-12.1 end -->\r\n"
        );
        std::fs::write(&with_old_block, &with_old_block_content)
            .expect("valid offline reader fixture");
        assert_eq!(
            install_block(&with_old_block, "new\n", Some(root.as_path()))
                .expect("valid offline reader fixture"),
            "managed"
        );
        assert_eq!(
            std::fs::read(&with_old_block).expect("valid offline reader fixture"),
            with_old_block_content.as_bytes()
        );
        let without_block = root.join("without-block.md");
        let without_block_content = "Before\n<!-- agent-core: 2026-12-12.1 end -->\n";
        std::fs::write(&without_block, without_block_content)
            .expect("valid offline reader fixture");
        assert_eq!(
            install_block(&without_block, "new\n", Some(root.as_path()))
                .expect("valid offline reader fixture"),
            "managed"
        );
        assert_eq!(
            std::fs::read(&without_block).expect("valid offline reader fixture"),
            without_block_content.as_bytes()
        );
        let path = root.join("fresh.md");
        assert_eq!(
            install_block(&path, "new\n", Some(root.as_path()))
                .expect("valid offline reader fixture"),
            "updated"
        );
        assert_eq!(
            std::fs::read_to_string(&path).expect("valid offline reader fixture"),
            format!("{BEGIN}\nnew\n{END}\n")
        );
        assert_eq!(
            install_block(&path, "new\n", Some(root.as_path()))
                .expect("valid offline reader fixture"),
            "unchanged"
        );
        assert_eq!(
            install_block(&path, "changed\n", Some(root.as_path()))
                .expect("valid offline reader fixture"),
            "updated"
        );
        assert_eq!(
            std::fs::read_to_string(&path).expect("valid offline reader fixture"),
            format!("{BEGIN}\nchanged\n{END}\n")
        );
        std::fs::write(&path, format!("Before\n{BEGIN}\nbroken\n"))
            .expect("valid offline reader fixture");
        assert!(install_block(&path, "new\n", Some(root.as_path())).is_err());
        assert_eq!(
            std::fs::read_to_string(&path).expect("valid offline reader fixture"),
            format!("Before\n{BEGIN}\nbroken\n")
        );
    }
}
