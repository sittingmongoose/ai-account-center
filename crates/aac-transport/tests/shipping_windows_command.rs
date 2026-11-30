//! The Windows launcher's final command line, measured through the encoding production uses.
//!
//! REVIEW-r10 finding 1: the draft put the whole swap script in one `-EncodedCommand`, which the
//! Windows branch of the SSH command factory encodes a second time, giving 36,002 characters for
//! prepare and 35,990 for commit against the Windows OpenSSH shell's 8,191-character limit and the
//! 32,767-character process limit. This test measures what ssh now hands the remote shell, for
//! every mode including the stdio agent run, and pins the swap script to a file.

#![allow(clippy::unwrap_used)]

use aac_config::OperatingSystem;
use aac_transport::{shipping_argv, shipping_script, shipping_swap_script, windows_remote_command};
use std::ffi::OsString;

/// The 64 lowercase hex a pinned agent is addressed by.
const PIN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
/// What the host's `prepare` replies with: the swap script beside the agent.
const SWAP: &str = "C:/Users/agent/AppData/Local/ai-account-center/bin/aac-agent-swap.ps1";

fn argv(mode: &str) -> Vec<OsString> {
    shipping_argv(OperatingSystem::Windows, PIN, mode, Some(SWAP)).unwrap()
}

fn command(mode: &str) -> String {
    windows_remote_command(&argv(mode)).unwrap()
}

#[test]
fn every_windows_mode_fits_the_remote_shells_command_line() {
    let mut measured = Vec::new();
    for mode in ["prepare", "probe", "commit", "run"] {
        let command = command(mode);
        let length = command.chars().count();
        println!("{mode}: {length} characters");
        assert!(
            length < 8191,
            "{mode} is {length} characters, over the Windows OpenSSH shell's 8,191 limit"
        );
        assert!(
            length < 4096,
            "{mode} is {length} characters: half of the shell limit is the budget this launcher keeps"
        );
        assert!(
            length < 32767,
            "{mode} is {length} characters, over CreateProcessW's 32,767 limit"
        );
        measured.push(length);
    }
    assert!(
        measured.iter().all(|length| *length > 0),
        "every mode was measured"
    );
}

#[test]
fn the_swap_never_travels_on_the_command_line() {
    let swap = shipping_swap_script(PIN);
    println!("swap script: {} characters", swap.chars().count());
    // The whole point of the split: the swap is bigger than the shell's limit, so it cannot be
    // in any of these commands.
    assert!(
        swap.chars().count() > 4096,
        "the swap script is small enough to be sent inline; the split is no longer needed"
    );
    for mode in ["prepare", "probe", "commit", "run"] {
        // The command is the argv's text, once the transport has encoded it; the argv is where a
        // swap line would have to appear.
        let argv = argv(mode);
        let sent = argv
            .iter()
            .map(|part| part.to_str().unwrap())
            .collect::<Vec<_>>()
            .join(" ");
        // The swap body's own vocabulary: none of it may be in a launcher. (The paths and the
        // directory the launcher and the swap both name are shared on purpose.)
        for marker in [
            "KeepLive",
            "KeepName",
            "Recover",
            "aac-agent-recover-",
            "Kept",
        ] {
            assert!(!sent.contains(marker), "{mode} carries the swap's {marker}");
        }
        // A launcher may define the one small digest read it needs; a swap body has several.
        assert!(
            sent.matches("function ").count() <= 1,
            "{mode} carries a script body instead of a short launcher"
        );
        assert!(
            sent.len() < 4096,
            "{mode} sends {} characters of text",
            sent.len()
        );
    }
}

#[test]
fn commit_runs_the_prepared_script_by_path() {
    let argv = argv("commit");
    let argv: Vec<&str> = argv.iter().map(|s| s.to_str().unwrap()).collect();
    assert_eq!(
        argv,
        vec![
            "powershell.exe",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            SWAP,
            "-Mode",
            "commit",
            "-Hash",
            PIN,
        ]
    );
    // The swap script's own text is what `prepare` writes from stdin; the commit command is only
    // the path to it and its pin.
    let sent = command("commit");
    assert!(
        sent.chars().count() < 1024,
        "commit is {} characters",
        sent.chars().count()
    );
}

#[test]
fn probe_and_run_travel_as_one_command_argument() {
    for mode in ["probe", "run"] {
        let argv = argv(mode);
        let flags: Vec<&str> = argv
            .iter()
            .filter_map(|s| s.to_str())
            .filter(|s| s.starts_with('-'))
            .collect();
        assert_eq!(
            flags,
            vec!["-NoProfile", "-NonInteractive", "-Command"],
            "{mode} is sent as one -Command argument"
        );
        assert_eq!(argv.len(), 5, "{mode} adds nothing to the command line");
        let text = argv[4].to_str().unwrap();
        assert!(
            text.starts_with("# The dashboard's agent swap, Windows:"),
            "{mode} carries the launcher text"
        );
        assert!(
            text.contains(&format!("$mode='{mode}'")),
            "{mode} names its own stage"
        );
        assert!(
            !text.contains('\u{2018}') && !text.contains('\u{2019}'),
            "{mode} must not carry a smart quote"
        );
        // The swap script's stages are not in the launcher.
        assert!(!text.contains("KeepLive") && !text.contains("Recover"));
    }
}

#[test]
fn the_launcher_carries_no_double_quote() {
    // Windows PowerShell 5.1 quotes a native command's arguments with double quotes and does not
    // escape the ones inside them, so a launcher sent as one -Command argument must contain none.
    // (The swap text is a file and may; the dry run sends this exact shape to real PowerShell.)
    for mode in ["prepare", "probe", "run"] {
        let argv = argv(mode);
        let text = argv[4].to_str().unwrap();
        assert!(
            !text.contains('"'),
            "{mode} carries a double quote, which -Command cannot pass through 5.1 intact"
        );
    }
}

#[test]
fn commit_refuses_to_run_before_the_host_named_its_script() {
    let refused = shipping_argv(OperatingSystem::Windows, PIN, "commit", None);
    assert!(
        refused.is_err(),
        "commit without a prepared script path must not build a command"
    );
}

#[test]
fn posix_keeps_one_text_for_every_mode() {
    for mode in ["prepare", "probe", "commit", "run"] {
        let argv = shipping_argv(OperatingSystem::Linux, PIN, mode, None).unwrap();
        let argv: Vec<&str> = argv.iter().map(|s| s.to_str().unwrap()).collect();
        assert_eq!(argv[0], "sh");
        assert_eq!(argv[1], "-c");
        assert_eq!(argv[2], shipping_script(OperatingSystem::Linux, PIN, mode));
        assert!(argv[2].contains(&format!("mode='{mode}'")));
    }
}
