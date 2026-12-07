//! Exercise staged Codex removal under the activation lease.

use aac_files::profile_writes::CodexLease;
#[cfg(unix)]
use aac_files::profile_writes::LegacyLease;
use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;

fn temp_root() -> std::io::Result<(tempfile::TempDir, PathBuf)> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    Ok((dir, root))
}
#[cfg(unix)]
use std::os::unix::fs::symlink;

#[cfg(unix)]
#[test]
fn preserves_only_the_staged_profile_under_its_activation_lease() -> std::io::Result<()> {
    let (_dir, root) = temp_root()?;
    let home = root.join("codex");
    let marker = home.join(".ccs-activation.lock");
    fs::create_dir_all(&marker)?;
    let instances = root.join("codex-instances");
    let staged = "profile.deleting.123.test";
    let preserved = "profile.preserved.123.test";
    let source = instances.join(staged);
    let backup = instances.join(preserved);
    fs::create_dir_all(source.join("nested"))?;
    fs::write(source.join("nested/config.txt"), "fixture configuration")?;
    symlink("../not-in-profile", source.join("external-link"))?;
    let lease = LegacyLease::verify(&marker, fs::File::open(&marker)?)?;

    assert!(
        lease
            .codex_preserve(&root, &home, staged, "another.preserved.123.test")
            .is_err()
    );
    lease.codex_preserve(&root, &home, staged, preserved)?;
    assert_eq!(
        fs::read_to_string(backup.join("nested/config.txt"))?,
        "fixture configuration"
    );
    assert_eq!(
        fs::read_link(backup.join("external-link"))?,
        instances.join("not-in-profile")
    );
    assert!(
        lease
            .codex_preserve(&root, &home, staged, preserved)
            .is_err()
    );
    assert!(lease.codex_discard(&root, &home, "profile").is_err());
    lease.codex_discard(&root, &home, staged)?;
    assert!(!source.exists());
    assert!(backup.is_dir());
    Ok(())
}

fn native_profile_names() -> (OsString, OsString, OsString) {
    #[cfg(target_vendor = "apple")]
    {
        (
            OsString::from("note-\u{8336}.txt"),
            OsString::from("nested-\u{56fd}"),
            OsString::from("child-\u{661f}.bin"),
        )
    }
    #[cfg(all(unix, not(target_vendor = "apple")))]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        (
            OsStr::from_bytes(b"note-\xff.txt").to_os_string(),
            OsStr::from_bytes(b"nested-\xfe").to_os_string(),
            OsStr::from_bytes(b"child-\x80.bin").to_os_string(),
        )
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        (
            OsString::from_wide(&[
                u16::from(b'n'),
                u16::from(b'o'),
                u16::from(b't'),
                u16::from(b'e'),
                u16::from(b'-'),
                0xD800,
                u16::from(b'.'),
                u16::from(b't'),
                u16::from(b'x'),
                u16::from(b't'),
            ]),
            OsString::from_wide(&[
                u16::from(b'n'),
                u16::from(b'e'),
                u16::from(b's'),
                u16::from(b't'),
                u16::from(b'e'),
                u16::from(b'd'),
                u16::from(b'-'),
                0xDC00,
            ]),
            OsString::from_wide(&[
                u16::from(b'c'),
                u16::from(b'h'),
                u16::from(b'i'),
                u16::from(b'l'),
                u16::from(b'd'),
                u16::from(b'-'),
                0xD800,
                u16::from(b'.'),
                u16::from(b'b'),
                u16::from(b'i'),
                u16::from(b'n'),
            ]),
        )
    }
}

#[test]
fn preserves_native_profile_entries_under_codex_lease() -> std::io::Result<()> {
    let (_dir, root) = temp_root()?;
    let home = root.join("codex");
    let instances = root.join("codex-instances");
    let staged = "profile.deleting.456.native";
    let preserved = "profile.preserved.456.native";
    let source = instances.join(staged);
    let backup = instances.join(preserved);
    let (top_file, nested_dir, nested_file) = native_profile_names();
    #[cfg(not(target_vendor = "apple"))]
    {
        assert!(top_file.to_str().is_none());
        assert!(nested_dir.to_str().is_none());
        assert!(nested_file.to_str().is_none());
    }

    fs::create_dir_all(source.join(&nested_dir))?;
    fs::write(source.join(&top_file), b"top-native-bytes")?;
    fs::write(
        source.join(&nested_dir).join(&nested_file),
        b"nested-native-bytes",
    )?;

    let lease = CodexLease::activation(&home)?;
    lease
        .writer()
        .codex_preserve(&root, &home, staged, preserved)?;

    assert_eq!(fs::read(backup.join(&top_file))?, b"top-native-bytes");
    assert_eq!(
        fs::read(backup.join(&nested_dir).join(&nested_file))?,
        b"nested-native-bytes"
    );

    #[cfg(windows)]
    {
        use aac_files::read::{Ancestors, Mode, Read, ReadPolicy, read};
        let policy = ReadPolicy::capped(1024)
            .mode(Mode::OwnerOnly)
            .ancestors(Ancestors::NoLinkBelow(&root));
        assert!(matches!(
            read(&backup.join(&top_file), &policy),
            Read::Bytes(ref bytes, _) if bytes == b"top-native-bytes"
        ));
        assert!(matches!(
            read(&backup.join(&nested_dir).join(&nested_file), &policy),
            Read::Bytes(ref bytes, _) if bytes == b"nested-native-bytes"
        ));
    }

    lease.writer().codex_discard(&root, &home, staged)?;
    assert!(!source.exists());
    assert!(backup.is_dir());
    Ok(())
}
