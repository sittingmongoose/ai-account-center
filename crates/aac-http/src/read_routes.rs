//! Read-route candidates. Inputs come only from guarded TS handlers over the existing source
//! owners. Supported raw inputs compose here; anything else is a named decline (L1), which the
//! bridge logs per route and reason before the TS handler answers. Routing is by the table's
//! handler, then one typed parse of the input (no `Value` probe first).
use crate::table::Handler;
use aac_views::decline::Decline;
use serde::Deserialize;
use serde_json::Value;
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    snapshot: Value,
}

fn snapshot(bytes: &[u8]) -> Result<Snapshot, Decline> {
    crate::json_object::from_slice(bytes, &["snapshot"]).map_err(|_| Decline::Shape)
}

/// `root` is the service's own canonical boot root (never a path from the TS input). Runs on the
/// blocking pool.
pub(crate) fn answer(
    handler: Handler,
    path: &str,
    query: bool,
    root: &Path,
    bytes: &[u8],
    cache: Option<&crate::account_usage::AccountUsageCache>,
) -> Result<Value, Decline> {
    match handler {
        Handler::Home => {
            if query {
                return Err(Decline::Unsupported);
            }
            let envelope = crate::json_object::from_slice(bytes, &["data", "presentation"])
                .map_err(|_| Decline::Shape)?;
            aac_views::home::compose_named(envelope)
        }
        Handler::Accounts => {
            if query {
                return Err(Decline::Unsupported);
            }
            crate::account_reads::answer(path, root, bytes).ok_or(Decline::Unsupported)
        }
        Handler::Profiles => {
            if query {
                return Err(Decline::Unsupported);
            }
            crate::profile_reads::answer(path, root, bytes, cache).ok_or(Decline::Unsupported)
        }
        Handler::Files => {
            if query {
                return Err(Decline::Unsupported);
            }
            crate::read_files::answer(path, &crate::read_files::service_roots(), bytes)
                .ok_or(Decline::Unsupported)
        }
        Handler::Status | Handler::Scoreboard => {
            if let Ok(envelope) = crate::json_object::from_slice(bytes, &["data", "presentation"]) {
                return if handler == Handler::Status {
                    aac_status::read_status::compose(envelope)
                } else {
                    aac_status::read_scoreboard::compose(envelope)
                }
                .ok_or(Decline::Unsupported);
            }
            let input = snapshot(bytes)?;
            if handler == Handler::Status {
                aac_status::http_views::status(&input.snapshot)
            } else {
                aac_status::http_views::scoreboard(&input.snapshot)
            }
            .ok_or(Decline::Unsupported)
        }
        Handler::StoreStatus => aac_store::read_status::from_writer(&snapshot(bytes)?.snapshot)
            .ok_or(Decline::Unsupported),
        _ => Err(Decline::Unsupported),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// A media body whose root does not exist: the file itself is a 404, which is an answer, so the
    /// only thing that can turn this call into a decline is the query.
    const FILES: &str = r#"{"kind":"media","root":"/nonexistent-root","writer":"vm.x","path":"a.png","range":null,"head":false}"#;

    #[test]
    fn a_files_read_refuses_a_query_and_answers_the_body_without_one() {
        let route = "/api/status/files/a.png";
        let refused = answer(
            Handler::Files,
            route,
            true,
            Path::new("/"),
            FILES.as_bytes(),
            None,
        );
        assert!(matches!(refused, Err(Decline::Unsupported)), "{refused:?}");
        let answered = answer(
            Handler::Files,
            route,
            false,
            Path::new("/"),
            FILES.as_bytes(),
            None,
        );
        assert!(
            matches!(&answered, Ok(value) if value["status"] == 404),
            "{answered:?}"
        );
    }
}
