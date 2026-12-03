//! Private Unix service and the explicitly enabled public TCP front door.

#[global_allocator]
static GLOBAL: aac_http::allocator::Selected = aac_http::allocator::SELECTED;

#[cfg(unix)]
mod provider_write;
#[cfg(unix)]
mod registered_write;

fn main() {
    aac_http::allocator::tune();
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--build-commit")) {
        println!("{}", env!("AAC_BUILD_COMMIT"));
        return;
    }
    #[cfg(unix)]
    match std::env::args_os()
        .nth(1)
        .as_deref()
        .and_then(std::ffi::OsStr::to_str)
    {
        Some("--file-lease") => std::process::exit(file_lease()),
        Some("--sweep-orphan-keys") => std::process::exit(registered_write::sweep_orphan_keys()),
        Some("--registered-write") => std::process::exit(registered_write::commit()),
        Some("--provider-write") => std::process::exit(provider_write::commit()),
        Some("--signin-callback") => std::process::exit(aac_http::signin_callbacks::run()),
        Some("--codex-registry-edit") => {
            std::process::exit(aac_http::signin_callbacks::registry_edit())
        }
        Some("--codex-staging") => std::process::exit(provider_write::staging(false)),
        Some("--antigravity-maintenance") => {
            std::process::exit(provider_write::antigravity_maintenance())
        }
        Some("--antigravity-staging") => std::process::exit(provider_write::staging(true)),
        Some("--claude-workflow") => std::process::exit(provider_workflow(false)),
        Some("--key-workflow") => std::process::exit(provider_workflow(true)),
        Some("--additional-recheck") => std::process::exit(run_lifecycle_pipe(
            aac_http::lifecycle_recheck::compatibility_pipe(),
        )),
        Some("--antigravity-renew-login") => std::process::exit(run_lifecycle_pipe(
            aac_http::antigravity_renewal::compatibility_pipe(),
        )),
        Some("--lifecycle-maintenance") => std::process::exit(lifecycle_maintenance()),
        Some("--lifecycle-queue") => std::process::exit(lifecycle_queue()),
        Some("--lifecycle-plan") => std::process::exit(aac_http::lifecycle_policy::run()),
        _ => {}
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(24)
        .thread_keep_alive(std::time::Duration::from_secs(10))
        .enable_all()
        .build();
    let Ok(runtime) = runtime else {
        eprintln!("aac-http: runtime failed");
        std::process::exit(1);
    };
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--public")) {
        let _ = tracing_subscriber::fmt()
            .json()
            .with_writer(std::io::stderr)
            .try_init();
        if let Err(error) = runtime.block_on(aac_http::public_auth::run_public()) {
            eprintln!("aac-http: {error}");
            std::process::exit(1);
        }
        std::process::exit(0);
    }
    #[cfg(unix)]
    runtime.block_on(run());
    #[cfg(not(unix))]
    {
        eprintln!("aac-http: Unix sockets required for the private service");
        std::process::exit(1);
    }
}

#[cfg(unix)]
fn provider_workflow(key: bool) -> i32 {
    let Some(mode) = std::env::args().nth(2) else {
        return 74;
    };
    if key {
        run_lifecycle_pipe(aac_http::key_lifecycle::compatibility_pipe(&mode))
    } else {
        run_lifecycle_pipe(aac_http::claude_lifecycle::compatibility_pipe(&mode))
    }
}

#[cfg(unix)]
fn run_lifecycle_pipe(pipe: impl std::future::Future<Output = std::io::Result<()>>) -> i32 {
    let runtime = tokio::runtime::Builder::new_current_thread().build();
    let result = runtime.and_then(|runtime| runtime.block_on(pipe));
    if result.is_ok() { 0 } else { 74 }
}

#[cfg(unix)]
fn lifecycle_maintenance() -> i32 {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build();
    let result = runtime.and_then(|runtime| {
        runtime.block_on(aac_http::lifecycle_maintenance::compatibility_pipe())
    });
    if result.is_ok() { 0 } else { 74 }
}

#[cfg(unix)]
fn lifecycle_queue() -> i32 {
    use std::{fs::File, os::fd::AsFd, path::Path};
    let mut args = std::env::args_os().skip(2);
    let (Some(root), Some(scope), None) = (args.next(), args.next(), args.next()) else {
        return 74;
    };
    let Some(scope) = scope.to_str() else {
        return 74;
    };
    let Ok(fd) = std::io::stdin().as_fd().try_clone_to_owned() else {
        return 74;
    };
    match aac_files::lifecycle_queue::lock_inherited(Path::new(&root), scope, &File::from(fd)) {
        Ok(()) => 0,
        Err(_) => 74,
    }
}

#[cfg(unix)]
fn file_lease() -> i32 {
    use std::fs::{File, TryLockError};
    use std::os::fd::AsFd;
    let Ok(fd) = std::io::stdin().as_fd().try_clone_to_owned() else {
        return 74;
    };
    let file = File::from(fd);
    if !file
        .metadata()
        .is_ok_and(|metadata| metadata.is_file() || metadata.is_dir())
    {
        return 74;
    }
    match file.try_lock() {
        Ok(()) => 0,
        Err(TryLockError::WouldBlock) => 73,
        Err(TryLockError::Error(_)) => 74,
    }
}

#[cfg(unix)]
async fn run() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
    let mut input = BufReader::new(tokio::io::stdin()).take(8193);
    let mut line = String::new();
    let boot = match tokio::time::timeout(
        std::time::Duration::from_secs(5),
        input.read_line(&mut line),
    )
    .await
    {
        Ok(Ok(0)) => Err("empty boot line".to_owned()),
        Ok(Ok(n)) if n > 8192 => Err("boot line exceeds 8192 bytes".to_owned()),
        Ok(Ok(_)) => aac_http::Boot::parse_line(line.as_bytes()),
        Ok(Err(error)) => Err(format!("failed reading boot line ({:?})", error.kind())),
        Err(_) => Err("timed out reading boot line".to_owned()),
    };
    let boot = match boot {
        Ok(boot) => boot,
        Err(reason) => {
            eprintln!("aac-http: invalid boot input: {reason}");
            std::process::exit(1);
        }
    };
    line.clear();
    aac_log::install(
        std::sync::Arc::new(aac_log::Log::new(boot.ccs_dir.clone())),
        "rust-service",
    );
    let shutdown = async move {
        let mut byte = [0u8; 1];
        let signal = async {
            if let Ok(mut signal) =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            {
                signal.recv().await;
            }
        };
        tokio::select! { _ = input.read(&mut byte) => {}, _ = signal => {}, _ = tokio::signal::ctrl_c() => {} }
    };
    let native =
        std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--native-collection"));
    let result = if native {
        aac_http::serve_with_native_account_usage(
            boot,
            shutdown,
            Default::default(),
            Default::default(),
        )
        .await
    } else if std::env::var("AAC_RUST_NATIVE_APP_UPDATES").as_deref() == Ok("1") {
        aac_http::serve_composed(boot, shutdown).await
    } else {
        aac_http::serve(boot, shutdown).await
    };
    if let Err(error) = result {
        eprintln!("aac-http: private service failed: {error}");
        std::process::exit(1);
    }
    std::process::exit(0);
}
