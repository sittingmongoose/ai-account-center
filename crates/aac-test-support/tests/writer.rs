#![cfg(unix)]

use aac_test_support::write_executable;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

#[test]
fn a_written_fixture_is_exact_private_and_runnable_on_return() {
    let root = tempfile::tempdir().expect("fixture root");
    let path = root.path().join("fixture's command");
    let initial = b"#!/bin/sh\nprintf initial\n";
    write_executable(&path, initial, 0o700).expect("fixture");
    assert_eq!(fs::read(&path).expect("script"), initial);
    assert_eq!(
        fs::metadata(&path)
            .expect("script metadata")
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    let next = b"#!/bin/sh\nprintf replacement\n";
    write_executable(&path, next, 0o755).expect("replacement");
    assert_eq!(fs::read(&path).expect("script"), next);
    assert_eq!(
        fs::metadata(&path)
            .expect("script metadata")
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
    let output = Command::new(path)
        .output()
        .expect("immediately runnable fixture");
    assert!(output.status.success());
    assert_eq!(output.stdout, b"replacement");
}

#[cfg(target_os = "linux")]
#[test]
fn the_test_process_never_owns_the_writable_fixture_descriptor() {
    use std::io::Read;

    let root = tempfile::tempdir().expect("fixture root");
    let path = root.path().join("fixture");
    assert!(
        Command::new("mkfifo")
            .arg(&path)
            .status()
            .expect("mkfifo")
            .success()
    );
    let path = path.canonicalize().expect("fixture identity");
    let write_path = path.clone();
    let writer = std::thread::spawn(move || {
        write_executable(write_path, vec![b'x'; 8 * 1024 * 1024], 0o700)
    });
    let mut pending = fs::File::open(&path).expect("fixture reader");
    let mut first = [0];
    pending
        .read_exact(&mut first)
        .expect("fixture write started");
    let held_open_for_write = fs::read_dir("/proc/self/fd")
        .expect("process descriptors")
        .filter_map(Result::ok)
        .filter(|fd| fs::read_link(fd.path()).ok().as_ref() == Some(&path))
        .filter_map(|fd| {
            fs::read_to_string(std::path::Path::new("/proc/self/fdinfo").join(fd.file_name())).ok()
        })
        .filter_map(|info| {
            let flags = info.lines().find_map(|line| line.strip_prefix("flags:"))?;
            u32::from_str_radix(flags.trim(), 8).ok()
        })
        .any(|flags| flags & 0b11 != 0);
    std::io::copy(&mut pending, &mut std::io::sink()).expect("drain fixture");
    writer
        .join()
        .expect("fixture writer thread")
        .expect("fixture writer");
    assert!(
        !held_open_for_write,
        "a concurrent fork could inherit the fixture writer"
    );
}
