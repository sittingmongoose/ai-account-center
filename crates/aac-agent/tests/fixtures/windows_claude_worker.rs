// A scratch-only Windows helper used as the PowerShell program in the cancellation test.
use std::{
    env, fs, io,
    path::PathBuf,
    process::{self, Command, ExitCode},
    thread,
    time::{Duration, Instant},
};

fn main() -> io::Result<ExitCode> {
    let root = PathBuf::from(env::var_os("AAC_CLAUDE_WORKER_FIXTURE").expect("fixture root"));
    if let Some(parent) = env::args().nth(1).filter(|arg| arg != "-NoProfile") {
        let ready = root.join("starting");
        fs::write(&ready, format!("{parent}\n{}", process::id()))?;
        fs::rename(ready, root.join("ready"))?;
        let until = Instant::now() + Duration::from_secs(15);
        while !root.join("release").exists() {
            if Instant::now() >= until {
                return Ok(ExitCode::FAILURE);
            }
            thread::sleep(Duration::from_millis(10));
        }
        return Ok(ExitCode::SUCCESS);
    }

    let script = io::read_to_string(io::stdin())?;
    assert!(
        script.contains("Done @{ signedIn"),
        "expected the session script"
    );
    let status = Command::new(env::current_exe()?)
        .arg(process::id().to_string())
        .status()?;
    if status.success() {
        println!(r#"{{"signedIn":false}}"#);
        Ok(ExitCode::SUCCESS)
    } else {
        Ok(ExitCode::FAILURE)
    }
}
