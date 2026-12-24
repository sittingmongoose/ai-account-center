#![doc = "The aac-http integration test suite."]

mod account_reads;
mod app_updates;
mod boot_files;
mod config_settings_routes;
mod contract_edge_and_hub;
mod dashboard_log;
mod g4_parity;
mod install_gate;
mod kimi_history;
mod lifecycle;
mod lifecycle_queue;
mod native_collection;
mod native_public_collection;
mod one_hop_compression_304;
mod profile_reads;
mod public_auth_endpoints;
mod read_numbers;
mod reset_http_invariants;
mod socket;
#[cfg(unix)]
#[path = "../support/socket_write.rs"]
mod socket_write;
mod status_produce_bytes;
mod store_host;
#[cfg(unix)]
#[path = "../support/private_root.rs"]
mod support;
mod usage_cli;

#[cfg(test)]
mod tree_layout {
    use std::{
        collections::BTreeSet,
        error::Error,
        fs,
        path::{Path, PathBuf},
    };

    const OWN_PROGRAMS: [&str; 3] = ["allocator", "private_root_mode", "scoreboard_memory"];

    fn rust_files(folder: &Path) -> Result<BTreeSet<String>, Box<dyn Error>> {
        let mut names = BTreeSet::new();
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            if !path.is_file() || path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
                continue;
            }
            names.insert(
                path.file_stem()
                    .and_then(|stem| stem.to_str())
                    .ok_or("test file name is not UTF-8")?
                    .to_owned(),
            );
        }
        Ok(names)
    }

    fn nested_rust_files(
        folder: &Path,
        root: &Path,
        out: &mut BTreeSet<PathBuf>,
    ) -> Result<(), Box<dyn Error>> {
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            if path.is_dir() {
                nested_rust_files(&path, root, out)?;
            } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
                out.insert(path.strip_prefix(root)?.to_path_buf());
            }
        }
        Ok(())
    }

    fn dep_tokens(text: &str) -> Vec<String> {
        let mut tokens = Vec::new();
        let mut current = String::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\\' => match chars.peek().copied() {
                    Some('\r') => {
                        chars.next();
                        if chars.peek() == Some(&'\n') {
                            chars.next();
                        }
                    }
                    Some('\n') => {
                        chars.next();
                    }
                    Some(next @ (' ' | '\t' | '\\' | '#' | ':')) => {
                        chars.next();
                        current.push(next);
                    }
                    Some(_) => current.push('\\'),
                    None => current.push('\\'),
                },
                c if c.is_whitespace() => {
                    if !current.is_empty() {
                        tokens.push(std::mem::take(&mut current));
                    }
                }
                _ => current.push(c),
            }
        }
        if !current.is_empty() {
            tokens.push(current);
        }
        tokens
    }

    fn compiled_sources() -> Result<BTreeSet<PathBuf>, Box<dyn Error>> {
        let exe = std::env::current_exe()?;
        let stem = exe
            .file_stem()
            .ok_or("test binary has no file stem")?
            .to_string_lossy()
            .into_owned();
        let parent = exe.parent().ok_or("test binary has no folder")?;
        let dep = [
            parent.join(format!("{stem}.d")),
            parent.join(format!(
                "{}.d",
                exe.file_name()
                    .ok_or("test binary has no name")?
                    .to_string_lossy()
            )),
        ]
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| format!("no dep-info beside {}", exe.display()))?;
        let text = fs::read_to_string(&dep)?;
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let workspace = manifest.join("../..");
        let mut sources = BTreeSet::new();
        for (index, token) in dep_tokens(&text).into_iter().enumerate() {
            if index == 0 && token.ends_with(':') {
                continue;
            }
            let path = PathBuf::from(&token);
            let candidates = if path.is_absolute() {
                vec![path]
            } else {
                vec![manifest.join(&path), workspace.join(&path)]
            };
            for candidate in candidates {
                if candidate.exists() {
                    if let Ok(canonical) = candidate.canonicalize() {
                        sources.insert(canonical);
                    }
                    break;
                }
            }
        }
        Ok(sources)
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Tok {
        Punct(char),
        Ident(String),
        Str(String),
    }

    fn raw_string_start(chars: &[char], index: usize) -> Option<(usize, usize)> {
        let mut at = index;
        if chars.get(at) == Some(&'b') {
            at += 1;
        }
        if chars.get(at) != Some(&'r') {
            return None;
        }
        at += 1;
        let mut hashes = 0;
        while chars.get(at) == Some(&'#') {
            hashes += 1;
            at += 1;
        }
        (chars.get(at) == Some(&'"')).then_some((at + 1, hashes))
    }

    fn char_literal_end(chars: &[char], index: usize) -> Option<usize> {
        let next = *chars.get(index + 1)?;
        if next == '\\' {
            let mut at = index + 2;
            if chars.get(at) == Some(&'\'') {
                at += 1;
            }
            while at < chars.len() && at <= index + 16 {
                if chars[at] == '\'' {
                    return Some(at + 1);
                }
                at += 1;
            }
            None
        } else if chars.get(index + 2) == Some(&'\'') {
            Some(index + 3)
        } else {
            None
        }
    }

    fn lex(source: &str) -> Vec<Tok> {
        let chars: Vec<char> = source.chars().collect();
        let mut out = Vec::new();
        let mut at = 0;
        while at < chars.len() {
            let c = chars[at];
            if c.is_whitespace() {
                at += 1;
            } else if c == '/' && chars.get(at + 1) == Some(&'/') {
                at += 2;
                while at < chars.len() && chars[at] != '\n' {
                    at += 1;
                }
            } else if c == '/' && chars.get(at + 1) == Some(&'*') {
                at += 2;
                let mut depth = 1;
                while at < chars.len() && depth > 0 {
                    if chars[at] == '/' && chars.get(at + 1) == Some(&'*') {
                        depth += 1;
                        at += 2;
                    } else if chars[at] == '*' && chars.get(at + 1) == Some(&'/') {
                        depth -= 1;
                        at += 2;
                    } else {
                        at += 1;
                    }
                }
            } else if let Some((start, hashes)) = raw_string_start(&chars, at) {
                at = start;
                let mut text = String::new();
                while at < chars.len() {
                    if chars[at] == '"'
                        && chars
                            .get(at + 1..at + 1 + hashes)
                            .is_some_and(|rest| rest.iter().all(|c| *c == '#'))
                    {
                        at += 1 + hashes;
                        break;
                    }
                    text.push(chars[at]);
                    at += 1;
                }
                out.push(Tok::Str(text));
            } else if c == '"' {
                let mut text = String::new();
                at += 1;
                while at < chars.len() {
                    let ch = chars[at];
                    if ch == '\\' && at + 1 < chars.len() {
                        text.push(chars[at + 1]);
                        at += 2;
                    } else if ch == '"' {
                        at += 1;
                        break;
                    } else {
                        text.push(ch);
                        at += 1;
                    }
                }
                out.push(Tok::Str(text));
            } else if c == '\'' {
                if let Some(end) = char_literal_end(&chars, at) {
                    at = end;
                } else {
                    at += 1;
                }
            } else if c.is_ascii_alphanumeric() || c == '_' {
                let start = at;
                while at < chars.len() && (chars[at].is_ascii_alphanumeric() || chars[at] == '_') {
                    at += 1;
                }
                out.push(Tok::Ident(chars[start..at].iter().collect()));
            } else {
                out.push(Tok::Punct(c));
                at += 1;
            }
        }
        out
    }

    struct Decl {
        name: String,
        attrs: Vec<Vec<Tok>>,
    }

    fn declarations(tokens: &[Tok]) -> Vec<Decl> {
        let mut decls = Vec::new();
        let mut attrs: Vec<Vec<Tok>> = Vec::new();
        let mut at = 0;
        while at < tokens.len() {
            if matches!(tokens[at], Tok::Punct('#'))
                && matches!(tokens.get(at + 1), Some(Tok::Punct('[')))
            {
                let mut depth = 1;
                let mut index = at + 2;
                let mut inner = Vec::new();
                while index < tokens.len() {
                    match &tokens[index] {
                        Tok::Punct('[') => {
                            depth += 1;
                            inner.push(tokens[index].clone());
                            index += 1;
                        }
                        Tok::Punct(']') => {
                            depth -= 1;
                            index += 1;
                            if depth == 0 {
                                break;
                            }
                            inner.push(tokens[index - 1].clone());
                        }
                        token => {
                            inner.push(token.clone());
                            index += 1;
                        }
                    }
                }
                attrs.push(inner);
                at = index;
                continue;
            }
            if matches!(&tokens[at], Tok::Ident(id) if id == "pub") {
                at += 1;
                if matches!(tokens.get(at), Some(Tok::Punct('('))) {
                    let mut depth = 0;
                    while at < tokens.len() {
                        match tokens[at] {
                            Tok::Punct('(') => depth += 1,
                            Tok::Punct(')') => {
                                depth -= 1;
                                if depth == 0 {
                                    at += 1;
                                    break;
                                }
                            }
                            _ => {}
                        }
                        at += 1;
                    }
                }
                continue;
            }
            if matches!(&tokens[at], Tok::Ident(id) if id == "unsafe") {
                at += 1;
                continue;
            }
            if matches!(&tokens[at], Tok::Ident(id) if id == "mod")
                && let Some(Tok::Ident(name)) = tokens.get(at + 1)
                && matches!(tokens.get(at + 2), Some(Tok::Punct(';')))
            {
                decls.push(Decl {
                    name: name.clone(),
                    attrs: std::mem::take(&mut attrs),
                });
                at += 3;
                continue;
            }
            attrs.clear();
            at += 1;
        }
        decls
    }

    #[derive(Clone, Debug)]
    enum CfgExpr {
        Atom(String, Option<String>),
        Not(Box<CfgExpr>),
        Any(Vec<CfgExpr>),
        All(Vec<CfgExpr>),
    }

    fn cfg_attr(attr: &[Tok]) -> Option<CfgExpr> {
        if !matches!(attr.first(), Some(Tok::Ident(id)) if id == "cfg") {
            return None;
        }
        if !matches!(attr.get(1), Some(Tok::Punct('('))) {
            return None;
        }
        let mut at = 2;
        parse_cfg(attr, &mut at)
    }

    fn parse_cfg(tokens: &[Tok], at: &mut usize) -> Option<CfgExpr> {
        let Tok::Ident(name) = tokens.get(*at)?.clone() else {
            return None;
        };
        *at += 1;
        if matches!(tokens.get(*at), Some(Tok::Punct('('))) {
            *at += 1;
            let mut items = Vec::new();
            while *at < tokens.len() && !matches!(tokens[*at], Tok::Punct(')')) {
                if matches!(tokens[*at], Tok::Punct(',')) {
                    *at += 1;
                    continue;
                }
                items.push(parse_cfg(tokens, at)?);
                if matches!(tokens.get(*at), Some(Tok::Punct(','))) {
                    *at += 1;
                }
            }
            if !matches!(tokens.get(*at), Some(Tok::Punct(')'))) {
                return None;
            }
            *at += 1;
            return Some(match name.as_str() {
                "not" if items.len() == 1 => CfgExpr::Not(Box::new(items.into_iter().next()?)),
                "any" => CfgExpr::Any(items),
                "all" => CfgExpr::All(items),
                _ => return None,
            });
        }
        if matches!(tokens.get(*at), Some(Tok::Punct('='))) {
            *at += 1;
            let Tok::Str(value) = tokens.get(*at)?.clone() else {
                return None;
            };
            *at += 1;
            return Some(CfgExpr::Atom(name, Some(value)));
        }
        Some(CfgExpr::Atom(name, None))
    }

    fn path_attr(attrs: &[Vec<Tok>]) -> Option<String> {
        for attr in attrs {
            if matches!(attr.first(), Some(Tok::Ident(id)) if id == "path")
                && matches!(attr.get(1), Some(Tok::Punct('=')))
                && let Some(Tok::Str(value)) = attr.get(2)
            {
                return Some(value.clone());
            }
        }
        None
    }

    fn cfg_gate(attrs: &[Vec<Tok>]) -> CfgExpr {
        CfgExpr::All(attrs.iter().filter_map(|attr| cfg_attr(attr)).collect())
    }

    #[derive(Clone, Copy)]
    struct Poss {
        can_true: bool,
        can_false: bool,
    }

    impl Poss {
        fn exact(value: bool) -> Self {
            Self {
                can_true: value,
                can_false: !value,
            }
        }
    }

    #[derive(Clone, Copy)]
    struct Target {
        windows: bool,
        unix: bool,
        macos: bool,
        linux: bool,
        os: &'static str,
        family: &'static str,
        current: bool,
    }

    fn current_target() -> Target {
        Target {
            windows: cfg!(windows),
            unix: cfg!(unix),
            macos: cfg!(target_os = "macos"),
            linux: cfg!(target_os = "linux"),
            os: if cfg!(target_os = "windows") {
                "windows"
            } else if cfg!(target_os = "macos") {
                "macos"
            } else if cfg!(target_os = "linux") {
                "linux"
            } else {
                ""
            },
            family: if cfg!(windows) {
                "windows"
            } else if cfg!(unix) {
                "unix"
            } else {
                ""
            },
            current: true,
        }
    }

    fn eval_cfg(expr: &CfgExpr, target: &Target, world: &World) -> Poss {
        match expr {
            CfgExpr::Atom(name, value) => match (name.as_str(), value.as_deref()) {
                ("windows", None) => Poss::exact(target.windows),
                ("unix", None) => Poss::exact(target.unix),
                ("macos", None) => Poss::exact(target.macos),
                ("linux", None) => Poss::exact(target.linux),
                ("test", None) => Poss::exact(cfg!(test)),
                ("debug_assertions", None) if target.current => Poss::exact(cfg!(debug_assertions)),
                ("target_os", Some(os)) => Poss::exact(target.os == os),
                ("target_family", Some(family)) => Poss::exact(target.family == family),
                ("target_arch", Some(arch)) if target.current => {
                    Poss::exact(std::env::consts::ARCH == arch)
                }
                ("feature", Some(feature)) => {
                    if world.features.contains(feature) {
                        Poss {
                            can_true: true,
                            can_false: true,
                        }
                    } else {
                        Poss::exact(false)
                    }
                }
                _ => Poss {
                    can_true: true,
                    can_false: true,
                },
            },
            CfgExpr::Not(inner) => {
                let inner = eval_cfg(inner, target, world);
                Poss {
                    can_true: inner.can_false,
                    can_false: inner.can_true,
                }
            }
            CfgExpr::Any(items) => {
                let mut can_true = false;
                let mut can_false = true;
                for item in items {
                    let poss = eval_cfg(item, target, world);
                    can_true |= poss.can_true;
                    can_false &= poss.can_false;
                }
                Poss {
                    can_true,
                    can_false,
                }
            }
            CfgExpr::All(items) => {
                let mut can_true = true;
                let mut can_false = false;
                for item in items {
                    let poss = eval_cfg(item, target, world);
                    can_true &= poss.can_true;
                    can_false |= poss.can_false;
                }
                Poss {
                    can_true,
                    can_false,
                }
            }
        }
    }

    struct World {
        systems: Vec<&'static str>,
        features: BTreeSet<String>,
    }

    impl World {
        fn discovered() -> Result<Self, Box<dyn Error>> {
            Ok(Self {
                systems: workflow_systems()?,
                features: manifest_features()?,
            })
        }
    }

    fn system_of_runner(runner: &str) -> Option<&'static str> {
        let (system, label) = runner.split_once('-')?;
        let image =
            label == "latest" || (!label.is_empty() && label.bytes().all(|b| b.is_ascii_digit()));
        if !image {
            return None;
        }
        match system {
            "ubuntu" => Some("linux"),
            "windows" => Some("windows"),
            "macos" => Some("macos"),
            _ => None,
        }
    }

    fn systems_in(
        name: &str,
        workflow: &str,
        systems: &mut BTreeSet<&'static str>,
    ) -> Result<(), String> {
        for line in workflow.lines() {
            let line = line.trim();
            if let Some(runner) = line.strip_prefix("runs-on:") {
                let runner = runner.trim();
                match system_of_runner(runner) {
                    Some(system) => {
                        systems.insert(system);
                    }
                    None if runner.contains("${{") => {}
                    None => {
                        return Err(format!(
                            "{name} runs on {runner}, which this test does not know how to judge"
                        ));
                    }
                }
            }
            for word in line.split(|c: char| !c.is_ascii_alphanumeric() && c != '-') {
                if let Some(system) = system_of_runner(word) {
                    systems.insert(system);
                }
            }
        }
        Ok(())
    }

    fn workflow_systems() -> Result<Vec<&'static str>, Box<dyn Error>> {
        let workflows = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows");
        let mut systems = BTreeSet::new();
        for entry in fs::read_dir(&workflows)? {
            let path = entry?.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("yml") {
                continue;
            }
            systems_in(
                &path.display().to_string(),
                &fs::read_to_string(&path)?,
                &mut systems,
            )?;
        }
        if systems.is_empty() {
            return Err(
                "no workflow in .github/workflows says which computers run these tests".into(),
            );
        }
        Ok(systems.into_iter().collect())
    }

    fn manifest_features() -> Result<BTreeSet<String>, Box<dyn Error>> {
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let parsed: toml::Value = toml::from_str(&fs::read_to_string(&manifest)?)?;
        let mut features = BTreeSet::new();
        if let Some(toml::Value::Table(table)) = parsed.get("features") {
            features.extend(table.keys().cloned());
        }
        Ok(features)
    }

    fn target_of_system(system: &'static str, current: Target) -> Target {
        Target {
            windows: system == "windows",
            unix: system != "windows",
            macos: system == "macos",
            linux: system == "linux",
            os: system,
            family: if system == "windows" {
                "windows"
            } else {
                "unix"
            },
            current: current.os == system,
        }
    }

    fn possible_targets(world: &World) -> Vec<Target> {
        let current = current_target();
        let mut targets: Vec<Target> = world
            .systems
            .iter()
            .map(|system| target_of_system(system, current))
            .collect();
        if !targets.iter().any(|target| target.current) {
            targets.push(current);
        }
        targets
    }

    fn module_candidates(file: &Path, name: &str, path: Option<String>, it: &Path) -> Vec<PathBuf> {
        let parent = file.parent().unwrap_or(it);
        if let Some(path) = path {
            return vec![parent.join(path)];
        }
        let directory = match file.file_name().and_then(|name| name.to_str()) {
            Some("main.rs" | "mod.rs") => parent.to_path_buf(),
            _ => file.with_extension(""),
        };
        vec![
            directory.join(format!("{name}.rs")),
            directory.join(name).join("mod.rs"),
        ]
    }

    fn check_layout(
        tests: &Path,
        it: &Path,
        compiled: &BTreeSet<PathBuf>,
        world: &World,
    ) -> Result<(), String> {
        let it_root = it
            .canonicalize()
            .map_err(|error| format!("tests/it unreadable: {error}"))?;
        let main = it.join("main.rs");
        let mut visited = BTreeSet::new();
        let mut allowed_excluded: BTreeSet<PathBuf> = BTreeSet::new();
        let mut queue = vec![(main, false)];
        while let Some((file, parent_excluded)) = queue.pop() {
            let canonical = file
                .canonicalize()
                .map_err(|error| format!("{} unreadable: {error}", file.display()))?;
            if !visited.insert(canonical) {
                continue;
            }
            let source = fs::read_to_string(&file)
                .map_err(|error| format!("{} unreadable: {error}", file.display()))?;
            for decl in declarations(&lex(&source)) {
                let Some(candidate) =
                    module_candidates(&file, &decl.name, path_attr(&decl.attrs), &it_root)
                        .into_iter()
                        .find(|candidate| candidate.is_file())
                else {
                    continue;
                };
                let candidate_canonical = candidate
                    .canonicalize()
                    .map_err(|error| format!("{} unreadable: {error}", candidate.display()))?;
                if !candidate_canonical.starts_with(&it_root) {
                    continue;
                }
                let is_compiled = compiled.contains(&candidate_canonical);
                if !is_compiled {
                    if !parent_excluded {
                        let gate = cfg_gate(&decl.attrs);
                        let current = eval_cfg(&gate, &current_target(), world);
                        let definitely_true = current.can_true && !current.can_false;
                        let satisfiable = possible_targets(world)
                            .iter()
                            .any(|target| eval_cfg(&gate, target, world).can_true);
                        if definitely_true || !satisfiable {
                            continue;
                        }
                    }
                    allowed_excluded.insert(candidate_canonical);
                }
                queue.push((candidate, parent_excluded || !is_compiled));
            }
        }
        let mut on_disk = BTreeSet::new();
        nested_rust_files(it, it, &mut on_disk)
            .map_err(|error| format!("tests/it unreadable: {error}"))?;
        let mut uncompiled = Vec::new();
        for rel in &on_disk {
            let file = it.join(rel);
            let canonical = file
                .canonicalize()
                .map_err(|error| format!("{} unreadable: {error}", file.display()))?;
            if !compiled.contains(&canonical) && !allowed_excluded.contains(&canonical) {
                uncompiled.push(rel.display().to_string());
            }
        }
        if !uncompiled.is_empty() {
            return Err(format!(
                "tests/it files not compiled into the test binary (no active mod line): {uncompiled:?}"
            ));
        }
        let mut main_folders = BTreeSet::new();
        for entry in fs::read_dir(tests).map_err(|error| format!("tests unreadable: {error}"))? {
            let path = entry
                .map_err(|error| format!("tests unreadable: {error}"))?
                .path();
            if path.is_dir() && path.join("main.rs").is_file() {
                main_folders.insert(
                    path.file_name()
                        .ok_or("test folder name is not UTF-8")?
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
        let expected_folders: BTreeSet<String> = ["it".to_owned()].into_iter().collect();
        if main_folders != expected_folders {
            return Err(format!(
                "tests/*/main.rs must be exactly tests/it/main.rs; found {main_folders:?}"
            ));
        }
        Ok(())
    }

    fn write_fixture(
        base: &Path,
        main: &str,
        files: &[&str],
        compiled: &[&str],
    ) -> Result<BTreeSet<PathBuf>, Box<dyn Error>> {
        let tests = base.join("tests");
        let it = tests.join("it");
        fs::create_dir_all(&it)?;
        fs::write(it.join("main.rs"), main)?;
        for file in files {
            let path = it.join(file);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(path, "fn fixture() {}\n")?;
        }
        let mut sources = BTreeSet::new();
        for file in compiled {
            sources.insert(it.join(file).canonicalize()?);
        }
        Ok(sources)
    }

    #[test]
    fn test_files_are_declared_where_cargo_discovers_them() -> Result<(), Box<dyn Error>> {
        let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
        let it = tests.join("it");
        let compiled = compiled_sources()?;
        check_layout(&tests, &it, &compiled, &World::discovered()?)?;
        let own = rust_files(&tests)?;
        let declared_own: BTreeSet<String> =
            OWN_PROGRAMS.iter().map(|name| (*name).to_owned()).collect();
        assert_eq!(
            own, declared_own,
            "tests/*.rs must be exactly the declared whole-process test programs {OWN_PROGRAMS:?}; found {own:?}"
        );
        Ok(())
    }

    #[test]
    fn cfg_gated_modules_are_accepted_and_uncompiled_files_still_fail() -> Result<(), Box<dyn Error>>
    {
        let false_gate = if cfg!(windows) { "unix" } else { "windows" };
        let true_gate = if cfg!(windows) { "windows" } else { "unix" };
        let world = World {
            systems: vec!["linux", "macos", "windows"],
            features: ["probe".to_owned()].into_iter().collect(),
        };
        let base = tempfile::tempdir()?;
        let base = base.path().canonicalize()?;
        let tests = base.join("tests");
        let it = tests.join("it");
        let main = format!(
            "mod active;\n#[cfg({false_gate})]\nmod gated;\n#[cfg(feature = \"probe\")]\nmod featured;\n"
        );
        let compiled = write_fixture(
            &base,
            &main,
            &["active.rs", "gated.rs", "featured.rs"],
            &["main.rs", "active.rs"],
        )?;
        check_layout(&tests, &it, &compiled, &world)?;

        let base = tempfile::tempdir()?;
        let base = base.path().canonicalize()?;
        let tests = base.join("tests");
        let it = tests.join("it");
        let main = "#[cfg(any())]\nmod active;\n";
        let compiled = write_fixture(&base, main, &["active.rs"], &["main.rs"])?;
        assert!(check_layout(&tests, &it, &compiled, &world).is_err());

        let base = tempfile::tempdir()?;
        let base = base.path().canonicalize()?;
        let tests = base.join("tests");
        let it = tests.join("it");
        let main = "/* mod active; */\n";
        let compiled = write_fixture(&base, main, &["active.rs"], &["main.rs"])?;
        assert!(check_layout(&tests, &it, &compiled, &world).is_err());

        let base = tempfile::tempdir()?;
        let base = base.path().canonicalize()?;
        let tests = base.join("tests");
        let it = tests.join("it");
        let main = "mod active;\n";
        let compiled = write_fixture(
            &base,
            main,
            &["active.rs", "deeper/probe.rs"],
            &["main.rs", "active.rs"],
        )?;
        assert!(check_layout(&tests, &it, &compiled, &world).is_err());

        let base = tempfile::tempdir()?;
        let base = base.path().canonicalize()?;
        let tests = base.join("tests");
        let it = tests.join("it");
        let main = "mod active;\n";
        let compiled = write_fixture(&base, main, &["active.rs"], &["main.rs", "active.rs"])?;
        fs::create_dir_all(tests.join("extra"))?;
        fs::write(tests.join("extra/main.rs"), "fn main() {}\n")?;
        assert!(check_layout(&tests, &it, &compiled, &world).is_err());

        let base = tempfile::tempdir()?;
        let base = base.path().canonicalize()?;
        let tests = base.join("tests");
        let it = tests.join("it");
        let main = format!("#[cfg({true_gate})]\nmod active;\n");
        let compiled = write_fixture(&base, &main, &["active.rs"], &["main.rs"])?;
        assert!(check_layout(&tests, &it, &compiled, &world).is_err());
        Ok(())
    }

    #[test]
    fn gates_that_no_build_of_ours_can_open_are_refused() -> Result<(), Box<dyn Error>> {
        let world = World {
            systems: vec!["linux", "macos", "windows"],
            features: ["probe".to_owned()].into_iter().collect(),
        };
        for gate in [
            "not(test)",
            "target_os = \"freebsd\"",
            "feature = \"never\"",
        ] {
            let base = tempfile::tempdir()?;
            let base = base.path().canonicalize()?;
            let tests = base.join("tests");
            let it = tests.join("it");
            let main = format!("#[cfg({gate})]\nmod active;\n");
            let compiled = write_fixture(&base, &main, &["active.rs"], &["main.rs"])?;
            assert!(
                check_layout(&tests, &it, &compiled, &world).is_err(),
                "#[cfg({gate})] mod active; hid a module no build of ours can run"
            );
        }
        Ok(())
    }

    #[test]
    fn only_a_runner_label_names_the_computers_that_build_this_tree() -> Result<(), Box<dyn Error>>
    {
        let mut systems = BTreeSet::new();
        systems_in(
            "fixture.yml",
            "jobs:\n  bar:\n    steps:\n      - run: cat macos-bar/VERSION\n      - working-directory: macos-bar\n",
            &mut systems,
        )?;
        assert!(
            systems.is_empty(),
            "a folder called macos-bar proves no Mac build: {systems:?}"
        );

        let mut systems = BTreeSet::new();
        systems_in(
            "fixture.yml",
            "jobs:\n  bar:\n    runs-on: macos-latest\n",
            &mut systems,
        )?;
        assert_eq!(systems.iter().copied().collect::<Vec<_>>(), ["macos"]);

        let mut systems = BTreeSet::new();
        systems_in(
            "fixture.yml",
            "jobs:\n  bar:\n    strategy:\n      matrix:\n        os: [ubuntu-latest, windows-latest]\n",
            &mut systems,
        )?;
        assert_eq!(
            systems.iter().copied().collect::<Vec<_>>(),
            ["linux", "windows"]
        );

        let mut numbered = BTreeSet::new();
        systems_in(
            "fixture.yml",
            "jobs:\n  bar:\n    runs-on: macos-14\n",
            &mut numbered,
        )?;
        assert_eq!(numbered.iter().copied().collect::<Vec<_>>(), ["macos"]);
        assert!(
            systems_in(
                "fixture.yml",
                "jobs:\n  bar:\n    runs-on: solaris-latest\n",
                &mut BTreeSet::new()
            )
            .is_err(),
            "a computer this test does not know is refused"
        );
        Ok(())
    }
}
