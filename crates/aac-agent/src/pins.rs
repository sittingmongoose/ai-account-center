//! Read-only T3 adapter. The status library remains the sole SQLite reader.
use aac_core::{Cause, Failure, scrub};
use aac_status::pins::{read_remote_rows, resolve_db_path};
use serde_json::Value;

pub(crate) fn run(args: &Value) -> Result<Value, Failure> {
    if args
        .as_object()
        .is_none_or(|m| m.keys().any(|k| k != "dbPath"))
        || args.get("dbPath").is_some_and(|v| !v.is_string())
    {
        return Err(Failure::new(Cause::Refused, "invalid t3-pins arguments"));
    }
    // The remote helper uses USERPROFILE on Windows and HOME on Unix, independent
    // of the dashboard process's optional local AAC_T3_STATE_DB override.
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(std::path::PathBuf::from);
    let path = resolve_db_path(args.get("dbPath").and_then(Value::as_str), None, home)
        .ok_or_else(|| Failure::new(Cause::NotInstalled, "T3 state file is missing"))?;
    let rows = read_remote_rows(&path).map_err(|error| {
        let cause = match error.code {
            "missing" => Cause::NotInstalled,
            "limit" => Cause::OutputTooLarge,
            "shape" => Cause::Damaged,
            _ => Cause::Refused,
        };
        let mut failure = Failure::new(cause, &error.message);
        failure.reason = Some(scrub(error.code));
        failure
    })?;
    // Native status accepts Unicode; return the SQLite rows directly without strangler fallback.
    Ok(Value::Array(rows))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::{Connection, params};
    use serde_json::json;

    const SCHEMA: &str = "CREATE TABLE orchestration_v2_projection_threads (
        thread_id TEXT PRIMARY KEY,
        project_id TEXT NOT NULL,
        title TEXT NOT NULL,
        default_provider TEXT NOT NULL,
        runtime_mode TEXT NOT NULL,
        interaction_mode TEXT NOT NULL,
        active_provider_thread_id TEXT,
        created_at TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        archived_at TEXT,
        deleted_at TEXT,
        payload_json TEXT NOT NULL,
        provider_instance_id TEXT
    )";

    #[test]
    fn unicode_thread_titles_stay_native_without_python_fallback() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("statev2.sqlite");
        let conn = Connection::open(&db).expect("open sqlite");
        conn.execute_batch(SCHEMA).expect("create schema");
        let title = "Fix — José’s 🚀 pin";
        let payload = json!({
            "id": "thread-unicode",
            "title": title,
            "pinnedAt": "2026-11-28T10:00:00Z",
            "createdAt": "2026-11-27T00:00:00Z",
            "pinOrderKey": "a1",
            "lineage": { "parentThreadId": null },
            "branch": "main",
        })
        .to_string();
        conn.execute(
            "INSERT INTO orchestration_v2_projection_threads \
             (thread_id, project_id, title, default_provider, runtime_mode, interaction_mode, \
              created_at, updated_at, archived_at, deleted_at, payload_json) \
             VALUES (?1, 'proj', ?2, 'claude', 'auto', 'default', '2026-11-27T00:00:00Z', \
                     '2026-11-28T10:00:00Z', NULL, NULL, ?3)",
            params!["thread-unicode", title, payload],
        )
        .expect("insert thread");
        drop(conn);

        let result = run(&json!({ "dbPath": db.to_string_lossy() })).expect("pins result");
        assert_ne!(result, json!({ "fallback": "python" }));
        let rows = result.as_array().expect("rows array");
        assert_eq!(rows.len(), 1, "{result}");
        assert_eq!(rows[0]["thread_id"], "thread-unicode");
        assert_eq!(rows[0]["title"], title);
    }

    #[test]
    fn invalid_args_and_damaged_db_return_failures_not_python_fallback() {
        for bad in [
            json!({ "extra": 1 }),
            json!({ "dbPath": 123 }),
            json!("not-an-object"),
        ] {
            let err = run(&bad).expect_err("invalid args must fail");
            assert_eq!(err.cause, Cause::Refused, "{bad}");
        }

        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join("absent.sqlite");
        let err = run(&json!({ "dbPath": missing.to_string_lossy() })).expect_err("missing db");
        assert_eq!(err.cause, Cause::NotInstalled);

        let damaged = dir.path().join("damaged.sqlite");
        std::fs::write(&damaged, b"not a sqlite file").expect("write damaged");
        let err = run(&json!({ "dbPath": damaged.to_string_lossy() })).expect_err("damaged db");
        assert_eq!(err.cause, Cause::Damaged);

        let wrong_shape = dir.path().join("wrong-shape.sqlite");
        let conn = Connection::open(&wrong_shape).expect("open sqlite");
        conn.execute_batch("CREATE TABLE unrelated (id TEXT PRIMARY KEY);")
            .expect("create table");
        drop(conn);
        let err = run(&json!({ "dbPath": wrong_shape.to_string_lossy() })).expect_err("bad shape");
        assert_eq!(err.cause, Cause::Damaged);
    }
}
