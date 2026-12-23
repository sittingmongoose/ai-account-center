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
    use std::{collections::BTreeSet, error::Error, fs, path::Path};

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

    #[test]
    fn test_files_are_declared_where_cargo_discovers_them() -> Result<(), Box<dyn Error>> {
        let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
        let it = tests.join("it");
        let declared: BTreeSet<String> = fs::read_to_string(it.join("main.rs"))?
            .lines()
            .filter_map(|line| {
                line.trim()
                    .strip_prefix("mod ")?
                    .strip_suffix(';')
                    .map(str::to_owned)
            })
            .collect();
        let mut modules = rust_files(&it)?;
        modules.remove("main");
        let undeclared: Vec<&String> = modules.difference(&declared).collect();
        assert!(
            undeclared.is_empty(),
            "tests/it files without a mod line in tests/it/main.rs: {undeclared:?}"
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
