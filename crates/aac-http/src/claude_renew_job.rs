use crate::agent_transport::Agents;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(600);
const FIRST: Duration = Duration::from_secs(120);
const GATE_WAIT: Duration = Duration::from_secs(300);

async fn pause(total: Duration, stop: &AtomicBool) -> bool {
    let mut left = total;
    while !left.is_zero() {
        if stop.load(Ordering::Acquire) {
            return false;
        }
        let step = left.min(Duration::from_secs(5));
        tokio::time::sleep(step).await;
        left -= step;
    }
    !stop.load(Ordering::Acquire)
}

pub(crate) async fn jobs(ccs_dir: PathBuf, stop: Arc<AtomicBool>, agents: Arc<Agents>) {
    if !pause(FIRST, &stop).await {
        return;
    }
    loop {
        if stop.load(Ordering::Acquire) {
            return;
        }
        let deadline = tokio::time::Instant::now() + GATE_WAIT;
        let Ok(_local_work) = agents.local_work_acquire(deadline).await else {
            if !pause(EVERY, &stop).await {
                return;
            }
            continue;
        };
        let dir = ccs_dir.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let publish = aac_renewal::claude::snapshot_directory(&dir);
            aac_claude_renew::service::run(
                &dir,
                publish,
                aac_claude_renew::service::RunOptions {
                    scheduled: true,
                    here: renewal_here(crate::dashboard_host::this_computer()),
                    ..Default::default()
                },
            )
        })
        .await;
        drop(_local_work);
        if !pause(EVERY, &stop).await {
            return;
        }
    }
}

fn renewal_here(here: Option<&str>) -> aac_claude_renew::config::Here {
    here.map_or(aac_claude_renew::config::Here::Elsewhere, |name| {
        aac_claude_renew::config::Here::Computer(name.to_owned())
    })
}

#[cfg(test)]
mod tests {
    use aac_claude_renew::config::Here;

    #[test]
    fn the_renewal_place_follows_the_dashboard_host() {
        assert_eq!(
            super::renewal_here(Some("ubuntu")),
            Here::Computer("ubuntu".into())
        );
        assert_eq!(super::renewal_here(None), Here::Elsewhere);
    }
}
