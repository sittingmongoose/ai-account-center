//! The packaged line-ending check, ported from tests/unit/scripts/check-line-endings.test.ts when
//! its Node duplicate (scripts/check-line-endings.js) was removed.
use std::{fs, path::Path};

fn write(root: &Path, relative: &str, text: impl AsRef<[u8]>) {
    let file = root.join(relative);
    fs::create_dir_all(file.parent().expect("fixture parent")).expect("fixture directory");
    fs::write(file, text).expect("fixture file");
}

#[test]
fn finds_packaged_crlf_bridges_and_leaves_lf_files_and_dependencies_alone() {
    let fixture = tempfile::tempdir().expect("fixture root");
    let root = fixture.path();
    write(
        root,
        "scripts/agent-usage/aac-usage",
        "#!/usr/bin/env python3\r\n",
    );
    write(
        root,
        "scripts/agent-usage/aac-usage.cmd",
        "@python \"%~dp0aac-usage\" %*\r\n",
    );
    write(
        root,
        "scripts/account-usage/native-host/node_modules/dep/index.js",
        "x\r\n",
    );
    write(
        root,
        "scripts/account-usage/extension/popup.mjs",
        "export {};\r\n",
    );
    write(root, "scripts/account-usage/plan_usage.py", "value = 1\n");
    write(
        root,
        "native/aac-usage/aac-usage-scan",
        b"\x7fELF\x02\x01\x01\0arbitrary bytes\r\n",
    );
    assert_eq!(
        aac_xtask::guards::crlf(root).expect("scan"),
        vec![
            "scripts/account-usage/extension/popup.mjs".to_string(),
            "scripts/agent-usage/aac-usage".to_string(),
        ]
    );
}

#[test]
fn this_checkout_has_no_packaged_crlf_files() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert_eq!(
        aac_xtask::guards::crlf(&root).expect("scan"),
        Vec::<String>::new()
    );
}
