//! Stdio entry point for the host agent; stdout is protocol data only.

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::{
    io::{self, Read, Write},
    pin::Pin,
    task::{Context, Poll, ready},
};
use tokio::{
    io::{AsyncRead, BufReader, ReadBuf},
    sync::mpsc,
};

fn main() {
    aac_agent::allocator::tune_mimalloc();
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let code = if args.len() == 1 && args[0] == "--version" {
        match serde_json::to_vec(&aac_agent::handshake()) {
            Ok(mut bytes) => {
                bytes.push(b'\n');
                let mut output = io::stdout().lock();
                if output.write_all(&bytes).is_ok() && output.flush().is_ok() {
                    0
                } else {
                    1
                }
            }
            Err(_) => 1,
        }
    } else if args.len() == 1 && args[0] == "--claude-reset" {
        block_on(aac_agent::claude_reset_stdio())
    } else if args.len() == 2 && args[0] == "--claude-reset-gui" {
        block_on(aac_agent::claude_reset_gui(std::path::Path::new(&args[1])))
    } else if args.len() == 1 && args[0] == "--codex-reset" {
        aac_agent::codex_reset_stdio()
    } else if args.first().is_some_and(|arg| arg == "--console-probe") {
        aac_agent::console_probe(&args[1..])
    } else if let Some(code) = args
        .first()
        .and_then(|flag| aac_agent::app_update_subcommand(flag, &args[1..]))
    {
        code
    } else if let Some(code) = args
        .first()
        .and_then(|flag| aac_agent::logins_subcommand(flag, &args[1..]))
    {
        code
    } else if args.len() == 1 && args[0] == "--app-update-task" {
        block_on(aac_agent::app_update_task())
    } else if args.first().is_some_and(|arg| arg == "--terminal-child") {
        aac_agent::terminal_child(&args[1..])
    } else if args.is_empty() {
        block_on(async {
            aac_agent::run(
                BufReader::new(InputOffTheRuntime::start(io::stdin())),
                tokio::io::stdout(),
            )
            .await
            .unwrap_or(1)
        })
    } else {
        2
    };
    std::process::exit(code);
}

const SHUTDOWN_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

fn block_on(future: impl std::future::Future<Output = i32>) -> i32 {
    match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(8)
        .enable_all()
        .build()
    {
        Ok(runtime) => {
            let code = runtime.block_on(future);
            aac_agent::agy_usage::stop_live_runs();
            runtime.shutdown_timeout(SHUTDOWN_WAIT);
            code
        }
        Err(_) => 1,
    }
}

struct InputOffTheRuntime {
    chunks: mpsc::Receiver<io::Result<Vec<u8>>>,
    chunk: Vec<u8>,
    taken: usize,
}

impl InputOffTheRuntime {
    fn start(mut source: impl Read + Send + 'static) -> Self {
        let (sender, chunks) = mpsc::channel(1);
        std::thread::spawn(move || {
            let mut buffer = [0; 8192];
            loop {
                let chunk = match source.read(&mut buffer) {
                    Ok(0) => return,
                    Ok(count) => Ok(buffer[..count].to_vec()),
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => Err(error),
                };
                let failed = chunk.is_err();
                if sender.blocking_send(chunk).is_err() || failed {
                    return;
                }
            }
        });
        Self {
            chunks,
            chunk: Vec::new(),
            taken: 0,
        }
    }
}

impl AsyncRead for InputOffTheRuntime {
    fn poll_read(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let input = self.get_mut();
        if input.taken == input.chunk.len() {
            match ready!(input.chunks.poll_recv(context)) {
                None => return Poll::Ready(Ok(())),
                Some(Err(error)) => return Poll::Ready(Err(error)),
                Some(Ok(chunk)) => {
                    input.chunk = chunk;
                    input.taken = 0;
                }
            }
        }
        let rest = &input.chunk[input.taken..];
        let count = rest.len().min(buffer.remaining());
        buffer.put_slice(&rest[..count]);
        input.taken += count;
        Poll::Ready(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    #[tokio::test]
    async fn input_arrives_whole_and_in_order_through_a_small_reader() -> io::Result<()> {
        let sent: Vec<u8> = (0..20_000u32).map(|n| (n % 251) as u8).collect();
        let mut input = InputOffTheRuntime::start(io::Cursor::new(sent.clone()));
        let mut received = Vec::new();
        let mut piece = [0; 7];
        loop {
            let count = input.read(&mut piece).await?;
            if count == 0 {
                break;
            }
            received.extend_from_slice(&piece[..count]);
        }
        assert_eq!(received, sent);
        assert_eq!(input.read(&mut piece).await?, 0, "the end stays the end");
        Ok(())
    }

    #[tokio::test]
    async fn a_failed_read_reaches_the_reader_as_its_own_error() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
        }
        let mut input = InputOffTheRuntime::start(Broken);
        let failure = input.read(&mut [0; 4]).await.expect_err("a broken source");
        assert_eq!(failure.kind(), io::ErrorKind::BrokenPipe);
    }
}
