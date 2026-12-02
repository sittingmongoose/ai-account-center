//! Native public entry points.
use std::{
    env,
    net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs},
    path::{Path, PathBuf},
    process::Command,
};

mod admin;
/// Native `ai-account-center antigravity` CLI subcommands.
pub mod antigravity;
mod bar;
mod codex_auth;
mod config_write;
mod native_app_paths;
mod proxy;
mod store;
mod tls;

const ROOT_HELP: &str = include_str!("cli/root-help.txt");
const DASHBOARD_HELP: &str = include_str!("cli/dashboard-help.txt");
const LEGACY_BINS: &[&str] = &["ccs-droid", "ccsd", "ccs-codex", "ccsx", "ccsxp"];

/// Dispatches the product CLI or a compatibility name chosen by argv[0].
pub fn run() -> i32 {
    let mut args = env::args_os();
    let binary = args.next().unwrap_or_default();
    let name = Path::new(&binary)
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if LEGACY_BINS.contains(&name) {
        eprintln!("[X] {name} is a retired upstream CCS launcher.");
        eprintln!("    Use ai-account-center dashboard for accounts and usage.");
        eprintln!(
            "    Saved Codex logins are listed and signed in again in the dashboard's Accounts page."
        );
        eprintln!(
            "    Shell exports, isolated CODEX_HOME launches, Droid routing, and CLIProxy launches are retired."
        );
        return 1;
    }
    let Ok(raw) = args
        .map(|arg| arg.into_string())
        .collect::<Result<Vec<_>, _>>()
    else {
        return failure("Command arguments must be valid Unicode.");
    };
    match dispatch(&raw) {
        Ok(code) => code,
        Err(message) => failure(&message),
    }
}

fn failure(message: &str) -> i32 {
    eprintln!("[X] {message}");
    1
}

fn config_directory(args: &mut Vec<String>) -> Result<Option<PathBuf>, String> {
    let flags = args
        .iter()
        .enumerate()
        .filter(|(_, arg)| *arg == "--config-dir" || arg.starts_with("--config-dir="))
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let index = match flags.as_slice() {
        [] => return Ok(None),
        [index] => *index,
        _ => return Err("--config-dir may be provided only once".into()),
    };
    let (value, count) = if let Some((_, value)) = args[index].split_once('=') {
        (Some(value), 1)
    } else {
        (args.get(index + 1).map(String::as_str), 2)
    };
    let value = value
        .filter(|value| !value.is_empty() && !value.starts_with('-'))
        .ok_or("--config-dir requires a path argument")?;
    let path = PathBuf::from(value);
    match path.metadata() {
        Ok(meta) if meta.is_dir() => (),
        Ok(_) => return Err(format!("Not a directory: {value}")),
        Err(_) => {
            eprintln!("[X] Config directory not found: {value}");
            eprintln!("[i] Create the directory first, then copy your config files into it.");
            return Err(String::new());
        }
    }
    let absolute = std::path::absolute(path).map_err(|error| error.to_string())?;
    args.drain(index..index + count);
    Ok(Some(absolute))
}

fn root(config_dir: Option<PathBuf>) -> Option<PathBuf> {
    config_dir
        .or_else(|| {
            env::var_os("CCS_DIR")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| {
            env::var_os("CCS_HOME")
                .filter(|value| !value.is_empty())
                .or_else(|| env::home_dir().map(PathBuf::into_os_string))
                .map(|home| PathBuf::from(home).join(".ccs"))
        })
}

fn dispatch(raw: &[String]) -> Result<i32, String> {
    if raw.first().is_some_and(|s| s == "--postinstall") {
        return Ok(postinstall());
    }
    if raw.first().is_some_and(|s| s == "usage") {
        let rest = &raw[1..];
        if rest.iter().any(|s| s == "--help" || s == "-h") {
            println!(
                "aac-usage [history|signins|rules|install-rules] [--dir FOLDER] [--provider NAME] [--account TEXT] [--all] [--json]\nhistory: [--hours N] [--window TEXT]"
            );
            return Ok(0);
        }
        let opts = aac_snapshot::reader::Options::parse(rest)?;
        let now = aac_core::UtcMs::now().map_err(|_| "Clock unavailable")?;
        print!(
            "{}",
            aac_snapshot::reader::ascii(&aac_snapshot::reader::run(&opts, now.get() as i64)?)
        );
        return Ok(0);
    }
    let mut args = raw.to_vec();
    let config_dir = match config_directory(&mut args) {
        Err(message) if message.is_empty() => return Ok(1),
        result => result?,
    };
    let Some((command, rest)) = args.split_first() else {
        print!("{ROOT_HELP}");
        return Ok(0);
    };
    match (command.as_str(), rest) {
        ("help" | "--help" | "-h", []) => print!("{ROOT_HELP}"),
        ("help", [topic]) if matches!(topic.as_str(), "dashboard" | "config") => {
            print!("{DASHBOARD_HELP}");
        }
        ("version" | "--version" | "-v", []) => version(root(config_dir))?,
        ("version" | "--version" | "-v", args) => {
            return Err(format!("Unexpected version arguments: {}", args.join(" ")));
        }
        ("dashboard" | "config", args) => {
            let subcommand = args.first().map(String::as_str);
            if subcommand == Some("auth") {
                return Ok(settings_covered("auth"));
            }
            if matches!(
                subcommand,
                Some("usage-hub" | "usage-snapshot" | "cursor-key")
            ) {
                let ccs = root(config_dir).unwrap_or_else(|| PathBuf::from(".ccs"));
                let rest = &args[1..];
                return Ok(match subcommand {
                    Some("usage-hub") => admin::usage_hub(rest, &ccs),
                    Some("usage-snapshot") => admin::usage_snapshot(rest, &ccs),
                    _ => admin::cursor_key_command(rest, &ccs),
                });
            }
            if matches!(subcommand, Some("store" | "proxy")) {
                let ccs = root(config_dir).unwrap_or_else(|| PathBuf::from(".ccs"));
                let rest = &args[1..];
                return Ok(if subcommand == Some("store") {
                    store::run(rest, &ccs)
                } else {
                    proxy::run(rest, &ccs)
                });
            }
            if subcommand == Some("help")
                || args
                    .iter()
                    .any(|arg| matches!(arg.split('=').next(), Some("-h" | "--help")))
            {
                print!("{DASHBOARD_HELP}");
            } else if let Some(name @ ("channels" | "image-analysis" | "thinking")) = subcommand {
                return Ok(retired(&format!("config {name}")));
            } else {
                launch(args, root(config_dir))?;
            }
        }
        ("codex-auth", args) => {
            let ccs = root(config_dir).unwrap_or_else(|| PathBuf::from(".ccs"));
            return Ok(codex_auth::run(args, &ccs));
        }
        ("bar", args) => {
            let ccs = root(config_dir).unwrap_or_else(|| PathBuf::from(".ccs"));
            return Ok(bar::run(args, &bar::production_deps(&ccs)));
        }
        ("antigravity", args) => {
            let ccs = root(config_dir).unwrap_or_else(|| PathBuf::from(".ccs"));
            return Ok(antigravity::run(args, &ccs));
        }
        ("help" | "-h" | "--help", _) => print!("{ROOT_HELP}"),
        (command, _) => return Ok(retired(command)),
    }
    Ok(0)
}

/// The package install gate: npm and bun run it as `postinstall`. Every decision is
/// [`aac_files::install_gate`]; this function only finds the package this binary ships in.
fn postinstall() -> i32 {
    use aac_files::install_gate;
    let suffix = if cfg!(windows) { ".exe" } else { "" };
    let Ok(exe) = env::current_exe() else {
        return failure(
            "AI Account Center storage could not be prepared: the installed command cannot be located.",
        );
    };
    // <package>/dist/native/<command>: `dist/native` and `dist` above the binary.
    let root = exe
        .ancestors()
        .nth(3)
        .filter(|root| root.join("package.json").is_file())
        .map(Path::to_path_buf)
        .or_else(|| env::current_dir().ok());
    let Some(root) = root else {
        return failure(
            "AI Account Center storage could not be prepared: the package root cannot be located.",
        );
    };
    let ccs = match install_gate::ccs_dir_from(|key| env::var(key).ok()) {
        Ok(dir) => dir,
        Err(error) => {
            return failure(&format!(
                "AI Account Center storage could not be prepared: {error}"
            ));
        }
    };
    if !install_gate::source_checkout(&root) {
        let result = install_gate::check(
            &root,
            &ccs,
            env::var(install_gate::OVERRIDE).as_deref() == Ok("1"),
        );
        if let Some(message) = result["message"].as_str() {
            if result["ok"] == true {
                println!("[!] {message}");
            } else {
                eprintln!("[X] {message}");
            }
        }
        if result["ok"] != true {
            return 1;
        }
    }
    match install_gate::installed_dashboard(&root, suffix)
        .and_then(|()| install_gate::initialize(&ccs))
    {
        Ok(()) => {
            println!("[OK] AI Account Center storage is ready.");
            0
        }
        Err(error) => failure(&format!(
            "AI Account Center storage could not be prepared: {error}"
        )),
    }
}

/// CUT1 = A (2026-11-19): these admin families are managed in the dashboard's Settings
/// page; the CLI points there instead of duplicating the writers.
fn settings_covered(family: &str) -> i32 {
    let (section, what) = match family {
        "auth" => ("Sign-in & connection", "dashboard sign-in"),
        "usage-hub" => ("Settings", "the usage hub key"),
        "usage-snapshot" => ("Settings", "the usage snapshot folder"),
        _ => ("Settings", "the Cursor key"),
    };
    eprintln!("[X] \"dashboard {family}\" is managed in the dashboard now ({what}).");
    eprintln!("    Open ai-account-center dashboard, then Settings -> {section}.");
    1
}

fn version(root: Option<PathBuf>) -> Result<(), String> {
    let bin = env::current_exe().map_err(|error| error.to_string())?;
    let root =
        root.ok_or("Set CCS_HOME or CCS_DIR to select an account configuration directory.")?;
    print!("{}", version_text(bin, &root));
    Ok(())
}

fn version_text(bin: PathBuf, root: &Path) -> String {
    let bin = crate::identity::resolve_asset_path(bin);
    format!(
        "AI Account Center v{}\nInstallation: {}\nAccount configuration: {}\nConfig: {}\n\
         License: MIT; derived from CCS by Tam Nhu Tran (Kai).\n\
         Run 'ai-account-center --help' for usage information.\n",
        env!("AAC_VERSION"),
        bin.display(),
        root.display(),
        root.join("config.json").display(),
    )
}

#[cfg(all(test, unix))]
mod tests {
    use super::{DASHBOARD_HELP, ROOT_HELP, version_text};

    /// The docs audit found the root help advertising `codex-auth show` and `codex-auth login`, which
    /// answer a dashboard pointer and exit 1, and `--port` claiming to auto-detect a port it picks
    /// from a fixed list. Both texts are pinned in `tests/spec/contract/m6-edge.json`, so they are
    /// worth a test on their own rather than only a spec run.
    #[test]
    fn the_help_names_only_commands_that_do_something() {
        let words: Vec<&str> = ROOT_HELP
            .lines()
            .filter_map(|line| line.trim().strip_prefix("ai-account-center codex-auth "))
            .filter_map(|rest| rest.split_whitespace().next())
            .collect();
        assert_eq!(words, vec!["import-default"], "{words:?}");
        assert!(DASHBOARD_HELP.contains("3000, then 3001, 3002, 8000, 8080"));
        assert!(!DASHBOARD_HELP.contains("auto-detect"));
    }

    #[test]
    fn version_reports_the_installed_binary_for_a_symlinked_launcher() {
        let dir = tempfile::tempdir().expect("fixture");
        let installed = dir.path().join("installed");
        let launcher = dir.path().join("ai-account-center");
        std::fs::write(&installed, b"fixture binary").expect("installed binary");
        std::os::unix::fs::symlink(&installed, &launcher).expect("launcher symlink");

        let text = version_text(launcher, dir.path());
        let installed = installed.canonicalize().expect("installed path");
        assert_eq!(
            text.lines().nth(1).expect("installation line"),
            format!("Installation: {}", installed.display())
        );
    }
}

fn retired(command: &str) -> i32 {
    if matches!(command, "update" | "--update") {
        eprintln!("[X] Upstream CCS self-update is retired in AI Account Center.");
        eprintln!("    Update AI Account Center from its own release or checkout.");
        eprintln!("    Installed application updates remain available in the dashboard.");
    } else {
        eprintln!("[X] \"{command}\" is an unsupported command or retired upstream CCS workflow.");
        eprintln!(
            "    AI Account Center manages accounts and usage; profile/model CLI launches are retired."
        );
    }
    eprintln!("    Use ai-account-center dashboard, codex-auth, bar, or --help.");
    1
}

struct Listen {
    addresses: Vec<SocketAddr>,
    browser: bool,
}

fn listen(args: &[String]) -> Result<Listen, String> {
    let mut host = "localhost";
    let mut ports = vec![3000, 3001, 3002, 8000, 8080, 0];
    let mut browser = !cfg!(target_os = "linux");
    let mut unexpected_flags = Vec::new();
    let mut unexpected_words = Vec::new();
    let mut iter = args.iter().map(String::as_str).peekable();
    while let Some(arg) = iter.next() {
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(flag, value)| (flag, Some(value)));
        match flag {
            "--port" | "-p" => {
                let value = inline.or_else(|| iter.next_if(|arg| !arg.starts_with('-')));
                let port = value
                    .filter(|value| value.bytes().all(|ch| ch.is_ascii_digit()))
                    .and_then(|value| value.parse::<u16>().ok())
                    .filter(|port| *port > 0)
                    .ok_or("Invalid port number")?;
                ports = vec![port];
            }
            "--host" | "-H" => {
                host = inline
                    .or_else(|| iter.next_if(|arg| !arg.starts_with('-')))
                    .map(str::trim)
                    .filter(|host| !host.is_empty())
                    .ok_or("Invalid host value")?;
            }
            "--no-open" if inline.is_none() => browser = false,
            "--dev" if inline.is_none() => {
                return Err("--dev is retired; use the AI Account Center dashboard.".into());
            }
            _ if arg.starts_with('-') => unexpected_flags.push(arg),
            _ => unexpected_words.push(arg),
        }
    }
    unexpected_flags.extend(unexpected_words);
    if !unexpected_flags.is_empty() {
        return Err(format!(
            "Unexpected arguments: {}",
            unexpected_flags.join(" ")
        ));
    }
    let host = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host);
    let ips = if host.eq_ignore_ascii_case("localhost") || host.eq_ignore_ascii_case("localhost.") {
        vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]
    } else {
        (host, 0)
            .to_socket_addrs()
            .map_err(|error| format!("Invalid dashboard host: {error}"))?
            .map(|address| address.ip())
            .collect()
    };
    let addresses = ports
        .into_iter()
        .flat_map(|port| ips.iter().map(move |ip| SocketAddr::new(*ip, port)))
        .collect();
    Ok(Listen { addresses, browser })
}

fn launch(args: &[String], root: Option<PathBuf>) -> Result<(), String> {
    let Listen { addresses, browser } = listen(args)?;
    let root = root
        .filter(|path| path.is_absolute())
        .ok_or("Rust dashboard mode requires an absolute CCS_DIR, CCS_HOME or --config-dir.")?;
    // Pinned 10s keep-alive: MEM4 M7/M15 showed both longer and shorter regress; the
    // bounded pool (8) caps concurrency and the 10s window is the churn optimum.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(8)
        .thread_keep_alive(std::time::Duration::from_secs(10))
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    println!("AI Account Center\n\n[i] Starting dashboard server...");
    let result = runtime.block_on(crate::public_auth::run_public_at(
        &addresses, root, browser, true,
    ));
    runtime.shutdown_timeout(std::time::Duration::from_secs(1));
    result.map_err(|error| format!("Dashboard could not start: {error}"))
}

pub(crate) fn open_browser(address: SocketAddr) {
    let address = if address.ip().is_unspecified() {
        SocketAddr::new(Ipv4Addr::LOCALHOST.into(), address.port())
    } else {
        address
    };
    let url = format!("http://{address}");
    #[cfg(target_os = "windows")]
    let result = Command::new("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", &url])
        .spawn();
    #[cfg(target_os = "macos")]
    let result = Command::new("open").arg(&url).spawn();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let result = Command::new("xdg-open").arg(&url).spawn();
    if result.is_err() {
        eprintln!("[!] Open {url} in your browser.");
    }
}
