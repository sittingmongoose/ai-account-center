use std::{
    io::{self, Write},
    os::{fd::AsFd, unix::net::UnixStream},
    path::Path,
    process::ChildStdin,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixStream as AsyncUnixStream, unix::pipe::Sender},
    runtime::{Builder, Runtime},
    time::timeout_at,
};

pub struct Startup {
    deadline: Instant,
    runtime: Runtime,
}

impl Startup {
    pub fn new() -> io::Result<Self> {
        let deadline = Instant::now() + Duration::from_secs(60);
        let runtime = Builder::new_current_thread().enable_all().build()?;
        Ok(Self { deadline, runtime })
    }

    pub fn expired(&self) -> bool {
        Instant::now() >= self.deadline
    }

    pub fn pause(&self, interval: Duration) {
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        std::thread::sleep(interval.min(remaining));
    }

    fn before_deadline<T>(&self, operation: impl Future<Output = io::Result<T>>) -> io::Result<T> {
        let timed_out = || io::Error::from(io::ErrorKind::TimedOut);
        if self.expired() {
            return Err(timed_out());
        }
        let result = self.runtime.block_on(async {
            timeout_at(self.deadline.into(), operation)
                .await
                .map_err(|_| timed_out())?
        });
        if self.expired() {
            return Err(timed_out());
        }
        result
    }

    pub fn write_boot(&self, stdin: &ChildStdin, boot: &serde_json::Value) -> io::Result<()> {
        let line = format!("{boot}\n");
        self.before_deadline(async {
            let mut pipe = Sender::from_owned_fd(stdin.as_fd().try_clone_to_owned()?)?;
            pipe.write_all(line.as_bytes()).await
        })
    }

    pub fn exchange(&self, socket: &Path, request: &[u8]) -> io::Result<String> {
        self.before_deadline(async {
            let mut stream = AsyncUnixStream::connect(socket).await?;
            check_write(stream.write(request).await?, request.len())?;
            let mut raw = String::new();
            stream.read_to_string(&mut raw).await?;
            Ok(raw)
        })
    }
}

pub fn write_once(stream: &mut UnixStream, bytes: &[u8]) -> io::Result<()> {
    check_write(stream.write(bytes)?, bytes.len())
}

fn check_write(written: usize, expected: usize) -> io::Result<()> {
    if written == expected {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::WriteZero,
        "short unix socket request write",
    ))
}
