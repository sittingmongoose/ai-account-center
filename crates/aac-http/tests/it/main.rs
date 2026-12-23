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

    #[test]
    fn test_files_are_declared_where_cargo_discovers_them() -> Result<(), Box<dyn Error>> {
        let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
        let it = tests.join("it");
        let compiled = compiled_sources()?;
        let mut on_disk = BTreeSet::new();
        nested_rust_files(&it, &it, &mut on_disk)?;
        let mut uncompiled = Vec::new();
        for rel in &on_disk {
            let file = it.join(rel);
            if !compiled.contains(&file.canonicalize()?) {
                uncompiled.push(rel.display().to_string());
            }
        }
        assert!(
            uncompiled.is_empty(),
            "tests/it files not compiled into the test binary (no active mod line): {uncompiled:?}"
        );
        let mut main_folders = BTreeSet::new();
        for entry in fs::read_dir(&tests)? {
            let path = entry?.path();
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
        assert_eq!(
            main_folders, expected_folders,
            "tests/*/main.rs must be exactly tests/it/main.rs"
        );
        let own = rust_files(&tests)?;
        let declared_own: BTreeSet<String> =
            OWN_PROGRAMS.iter().map(|name| (*name).to_owned()).collect();
        assert_eq!(
            own, declared_own,
            "tests/*.rs must be exactly the declared whole-process test programs {OWN_PROGRAMS:?}; found {own:?}"
        );
        Ok(())
    }
}
