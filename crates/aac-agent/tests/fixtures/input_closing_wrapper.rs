use std::{
    env, fs,
    io::{self, BufRead, Write},
    path::PathBuf,
    process::{Command, ExitCode, Stdio},
    thread,
    time::{Duration, Instant},
};

#[cfg(unix)]
fn close_own_input() {
    use std::os::fd::{FromRawFd, OwnedFd};
    drop(unsafe { OwnedFd::from_raw_fd(0) });
}

#[cfg(windows)]
fn close_own_input() {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    drop(unsafe { OwnedHandle::from_raw_handle(io::stdin().as_raw_handle()) });
}

fn main() -> io::Result<ExitCode> {
    let mut arguments = env::args_os().skip(1);
    let agent = arguments.next().expect("agent path");
    let gate = PathBuf::from(arguments.next().expect("gate folder"));
    let mut request = String::new();
    io::stdin().lock().read_line(&mut request)?;
    let mut agent = Command::new(agent).stdin(Stdio::piped()).spawn()?;
    let mut agent_input = agent.stdin.take().expect("agent input");
    agent_input.write_all(request.as_bytes())?;
    let status = agent.wait()?;
    drop(agent_input);
    close_own_input();
    fs::write(gate.join("input-closed"), b"")?;
    let until = Instant::now() + Duration::from_secs(15);
    while !gate.join("release").exists() {
        if Instant::now() >= until {
            return Ok(ExitCode::FAILURE);
        }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(if status.success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
