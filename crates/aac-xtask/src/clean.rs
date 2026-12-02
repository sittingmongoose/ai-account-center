//! Build-output cleaning tasks.
use crate::build::Result;
use std::{fs, path::Path};

/// Remove generated native/server output while preserving the separately built UI bundle.
pub fn clean_dist(root: &Path) -> Result<()> {
    let info = root.join("tsconfig.tsbuildinfo");
    if info.exists() {
        fs::remove_file(info)?;
    }
    let dist = root.join("dist");
    if !dist.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(dist)? {
        let entry = entry?;
        if entry.file_name() == "ui" {
            continue;
        }
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            fs::remove_dir_all(path)?;
        } else {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

/// Dispatch cleaning subcommands.
pub fn run(root: &Path, args: &[String]) -> Result<()> {
    match args.first().map(String::as_str) {
        None | Some("dist") => clean_dist(root),
        other => Err(format!("Unknown clean command: {}", other.unwrap_or("dist")).into()),
    }
}

#[cfg(test)]
mod tests {
    use super::clean_dist;
    use std::fs;

    #[test]
    fn preserves_the_ui_bundle_and_removes_other_outputs() {
        let dir = tempfile::tempdir().expect("temp");
        fs::create_dir_all(dir.path().join("dist/ui/app")).expect("ui");
        fs::create_dir_all(dir.path().join("dist/native")).expect("native");
        fs::write(dir.path().join("dist/ui/app/index.html"), "ui").expect("ui file");
        fs::write(dir.path().join("dist/native/ccs"), "bin").expect("native file");
        fs::write(dir.path().join("dist/build-info.json"), "{}").expect("info");
        fs::write(dir.path().join("tsconfig.tsbuildinfo"), "old").expect("tsinfo");
        clean_dist(dir.path()).expect("clean");
        assert_eq!(
            fs::read_to_string(dir.path().join("dist/ui/app/index.html")).expect("ui remains"),
            "ui"
        );
        assert!(!dir.path().join("dist/native").exists());
        assert!(!dir.path().join("dist/build-info.json").exists());
        assert!(!dir.path().join("tsconfig.tsbuildinfo").exists());
    }

    #[test]
    fn a_missing_dist_is_not_an_error() {
        let dir = tempfile::tempdir().expect("temp");
        clean_dist(dir.path()).expect("clean");
    }
}
