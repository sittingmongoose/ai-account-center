use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Child;

pub(crate) const LISTENING: &str = "aac-http public listening on ";

pub(crate) async fn listening(mut child: Child, limit: Duration) -> (Child, String) {
    let stdout = child.stdout.take().expect("the dashboard's stdout");
    let stderr = child.stderr.take().expect("the dashboard's stderr");
    let mut lines = BufReader::new(stdout).lines();
    let mut errors = BufReader::new(stderr);
    let said = tokio::time::timeout(limit, async {
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(address) = line.strip_prefix(LISTENING) {
                return Some(address.trim().to_owned());
            }
        }
        None
    })
    .await;
    let address = match said {
        Ok(Some(address)) => address,
        other => {
            let _ = child.start_kill();
            let mut words = String::new();
            let _ = errors.read_to_string(&mut words).await;
            let why = if matches!(other, Ok(_)) {
                "it stopped before it said it was listening"
            } else {
                "it did not say it was listening within its limit"
            };
            panic!("the dashboard did not start: {why}: {}", words.trim());
        }
    };
    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    tokio::spawn(async move {
        let mut sink = String::new();
        let _ = errors.read_to_string(&mut sink).await;
    });
    (child, address)
}
