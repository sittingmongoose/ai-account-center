use crate::feed::{Feeds, Generation, HOME_ANTIGRAVITY, HOME_DASHBOARD, HOME_OPENS, Prepared};
use crate::home_producer::Captured;
use aac_api::home::HomeContext;
use aac_views::decline::Decline;
use aac_views::home::fed;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

pub(crate) const FEED_HEADER: &str = "x-aac-feed";
pub(crate) const CONTEXT_HEADER: &str = "x-aac-home-context";
pub(crate) const ANSWER_HEADER: &str = "x-aac-home-answer";
pub(crate) const STAGE_HEADER: &str = "x-aac-home-stage";
pub(crate) const NOW_HEADER: &str = "x-aac-now";
pub(crate) const UPDATED_HEADER: &str = "x-aac-updated-at";
pub(crate) const DETAILS_ID_HEADER: &str = "x-aac-details-id";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Feed {
    platform: String,
    secure: bool,
    now: i64,
    updated_at: String,
    dashboard: String,
    opens: String,
    antigravity: String,
}

pub(crate) fn uri_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub(crate) fn context(text: &str, platform: &str) -> Result<HomeContext, Decline> {
    let json = uri_decode(text).ok_or(Decline::Shape)?;
    let ctx: HomeContext = serde_json::from_str(&json).map_err(|_| Decline::Shape)?;
    if ctx.platform == platform {
        Ok(ctx)
    } else {
        Err(Decline::Shape)
    }
}

struct Profiles {
    manifest: Option<Vec<u8>>,
    opens: [u8; 32],
    profiles: Arc<Value>,
    text: Arc<Vec<u8>>,
    digest: [u8; 32],
}

static PROFILES: Mutex<Option<Profiles>> = Mutex::new(None);

struct Rows {
    profiles: Arc<Value>,
    text: Arc<Vec<u8>>,
    digest: [u8; 32],
}

fn profiles(
    manifest: Option<Vec<u8>>,
    opens: &Generation,
    held: &fed::Opens,
) -> Result<Rows, Decline> {
    if let Ok(kept) = PROFILES.lock()
        && let Some(kept) = kept.as_ref()
        && kept.opens == opens.digest
        && kept.manifest == manifest
    {
        return Ok(Rows {
            profiles: kept.profiles.clone(),
            text: kept.text.clone(),
            digest: kept.digest,
        });
    }
    let composed =
        crate::profile_reads::compose_manifest(manifest.as_deref()).ok_or(Decline::Unsupported)?;
    let rows = Arc::new(fed::profiles_with_opens(&composed, held)?);
    let text = Arc::new(aac_views::js_json::write(&rows));
    let mut hash = Sha256::new();
    match &manifest {
        Some(bytes) => {
            hash.update(b"manifest");
            hash.update(bytes);
        }
        None => hash.update(b"absent"),
    }
    let digest: [u8; 32] = hash.finalize().into();
    if let Ok(mut kept) = PROFILES.lock() {
        *kept = Some(Profiles {
            manifest,
            opens: opens.digest,
            profiles: rows.clone(),
            text: text.clone(),
            digest,
        });
    }
    Ok(Rows {
        profiles: rows,
        text,
        digest,
    })
}

pub(crate) struct Answer {
    pub(crate) bytes: Vec<u8>,
    pub(crate) etag: String,
}

pub(crate) fn answer(
    feeds: &Feeds,
    root: &Path,
    feed: &str,
    page: Option<&str>,
    details: Option<&str>,
) -> Result<Answer, Decline> {
    let header: Feed = crate::json_object::from_slice(
        feed.as_bytes(),
        &[
            "platform",
            "secure",
            "now",
            "updatedAt",
            "dashboard",
            "opens",
            "antigravity",
        ],
    )
    .map_err(|_| Decline::Shape)?;
    if header.platform != "mac" && header.platform != "windows" {
        return Err(Decline::Shape);
    }
    let source = format!(
        "{HOME_DASHBOARD}{}-{}",
        header.platform,
        u8::from(header.secure)
    );
    let captured = Captured {
        dashboard: feeds.current(&source, &header.dashboard)?,
        dashboard_view: feeds.dashboard(&source, &header.dashboard)?,
        opens: feeds.current(HOME_OPENS, &header.opens)?,
        antigravity: feeds.current(HOME_ANTIGRAVITY, &header.antigravity)?,
    };
    answer_captured(
        root,
        &captured,
        &header.platform,
        header.now,
        &header.updated_at,
        page,
        details,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn answer_captured(
    root: &Path,
    captured: &Captured,
    platform: &str,
    now: i64,
    updated_at: &str,
    page: Option<&str>,
    details: Option<&str>,
) -> Result<Answer, Decline> {
    if platform != "mac" && platform != "windows" {
        return Err(Decline::Shape);
    }
    let (Prepared::Opens(opens), Prepared::Antigravity(antigravity)) =
        (&captured.opens.prepared, &captured.antigravity.prepared)
    else {
        return Err(Decline::Internal);
    };
    let opens = opens.as_ref().map_err(|d| *d)?;
    let antigravity = antigravity.as_ref().map_err(|d| *d)?;
    let context = page.map(|text| context(text, platform)).transpose()?;
    let manifest = crate::profile_reads::desktop_manifest(root).ok_or(Decline::Unsupported)?;
    let rows = profiles(manifest, &captured.opens, opens)?;
    let manifest_digest = rows.digest;
    let request = fed::Request {
        dashboard: &captured.dashboard_view,
        antigravity,
        profiles: &rows.profiles,
        profiles_text: &rows.text,
        context: context.as_ref(),
        now,
        updated_at,
    };
    let bytes = match details {
        Some(id) => {
            serde_json::to_vec(&fed::details(request, id)?).map_err(|_| Decline::Internal)?
        }
        None => fed::respond(request)?,
    };
    let mut hash = Sha256::new();
    for part in [
        concat!("home@3\0", env!("AAC_BUILD_COMMIT"), "\0").as_bytes(),
        &captured.dashboard.digest,
        &captured.opens.digest,
        &captured.antigravity.digest,
        &manifest_digest,
        b"\0",
        page.unwrap_or("-").as_bytes(),
        b"\0",
        details.unwrap_or("-").as_bytes(),
        b"\0",
        bytes.as_slice(),
    ] {
        hash.update(part);
    }
    let digest: [u8; 32] = hash.finalize().into();
    let etag = format!("W/\"{}\"", crate::view_reply::hex_digest(&digest));
    Ok(Answer { bytes, etag })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::home_producer::{HomeProducer, Inputs};
    use std::collections::HashSet;
    use std::sync::{Arc, Barrier};
    use std::thread;
    use std::time::Duration;

    fn build_inputs(account: &str, opens: Value) -> Inputs {
        Inputs {
            platform: "mac".into(),
            secure: false,
            dashboard: serde_json::json!({
                "schemaVersion": 1,
                "updatedAt": "2026-11-14T12:00:00.000Z",
                "accounts": [{"id": account, "windows": []}],
            }),
            opens,
            antigravity: serde_json::json!({"schemaVersion": 1, "hostId": "ubuntu", "profiles": []}),
        }
    }

    #[test]
    fn concurrent_home_builds_answer_from_their_captured_generations() {
        for count in [2, 10] {
            let root = tempfile::tempdir().expect("root");
            let feeds = Feeds::new();
            let producer = Arc::new(HomeProducer::default());
            let gate = Arc::new(Barrier::new(count + 1));
            let (ready_tx, ready_rx) = std::sync::mpsc::channel();
            let (result_tx, result_rx) = std::sync::mpsc::channel();
            let handles: Vec<_> = (0..count)
                .map(|index| {
                    let feeds = feeds.clone();
                    let producer = Arc::clone(&producer);
                    let gate = Arc::clone(&gate);
                    let root = root.path().to_path_buf();
                    let ready_tx = ready_tx.clone();
                    let result_tx = result_tx.clone();
                    thread::spawn(move || {
                        let inputs = build_inputs(&format!("acct-{index}"), serde_json::json!([]));
                        let captured = producer.capture(&feeds, &inputs)?;
                        ready_tx.send(index).expect("ready");
                        gate.wait();
                        let answer = answer_captured(
                            &root,
                            &captured,
                            "mac",
                            1_794_650_400_000,
                            "2026-11-14T12:00:00.000Z",
                            None,
                            None,
                        )?;
                        result_tx.send((index, answer)).expect("answer");
                        Ok::<_, Decline>(())
                    })
                })
                .collect();
            for _ in 0..count {
                ready_rx
                    .recv_timeout(Duration::from_secs(5))
                    .expect("capture finished");
            }
            producer
                .capture(&feeds, &build_inputs("newer", serde_json::json!([])))
                .expect("newer generation");
            gate.wait();
            for handle in handles {
                handle.join().expect("thread").expect("build");
            }
            let mut accounts = HashSet::new();
            for _ in 0..count {
                let (index, answer) = result_rx
                    .recv_timeout(Duration::from_secs(5))
                    .expect("answer returned");
                let value: Value = serde_json::from_slice(&answer.bytes).expect("JSON");
                assert_eq!(
                    value["dashboard"]["accounts"][0]["id"],
                    serde_json::json!(format!("acct-{index}"))
                );
                accounts.insert(index);
            }
            assert_eq!(accounts.len(), count);
        }
    }

    #[test]
    fn home_answers_refuse_damaged_feed_wrong_platform_and_bad_manifest() {
        let root = tempfile::tempdir().expect("root");
        let feeds = Feeds::new();
        let producer = HomeProducer::default();
        let good = build_inputs("acct-good", serde_json::json!([]));
        let captured = producer.capture(&feeds, &good).expect("captured");
        let now = 1_794_650_400_000;
        let updated = "2026-11-14T12:00:00.000Z";
        let wrong = Inputs {
            platform: "linux".into(),
            ..good.clone()
        };
        assert_eq!(producer.capture(&feeds, &wrong).err(), Some(Decline::Shape));
        assert_eq!(
            answer_captured(root.path(), &captured, "linux", now, updated, None, None).err(),
            Some(Decline::Shape)
        );
        let damaged = producer
            .capture(
                &feeds,
                &Inputs {
                    opens: serde_json::json!({"not": "an array"}),
                    ..good
                },
            )
            .expect("stored damaged feed");
        assert_eq!(
            answer_captured(root.path(), &damaged, "mac", now, updated, None, None).err(),
            Some(Decline::Shape)
        );
        let bad_manifest = tempfile::tempdir().expect("bad root");
        std::fs::write(
            bad_manifest.path().join("claude-desktop-profiles.json"),
            b"not json",
        )
        .expect("manifest");
        assert_eq!(
            answer_captured(
                bad_manifest.path(),
                &captured,
                "mac",
                now,
                updated,
                None,
                None
            )
            .err(),
            Some(Decline::Unsupported)
        );
    }

    #[test]
    fn the_context_is_what_encode_uri_component_wrote() {
        let text = "%7B%22a%22%3A%22Jan%205%E2%80%AF12%3A07%20AM%20%C3%A9%22%7D";
        assert_eq!(
            uri_decode(text).as_deref(),
            Some("{\"a\":\"Jan 5\u{202f}12:07 AM é\"}")
        );
        for bad in ["%", "%4", "%zz", "%C3"] {
            assert_eq!(uri_decode(bad), None, "{bad}");
        }
    }
}
