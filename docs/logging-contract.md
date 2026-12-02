# AI Account Center Logging Contract

AI Account Center retains the CCS structured log schema as a machine-readable JSONL channel for backend and
runtime events. They are separate from terminal UX output and must never be
used as a substitute for user-facing recovery messages.

The canonical schema is `crates/aac-log/src/lib.rs` (`Log::entry` writes exactly the field order
below). Defaults come from the `logging` block of `config.yaml` through `LogConfig::from_yaml`.

## Entry Schema

| Field | Type | Required | Contract |
| --- | --- | --- | --- |
| `id` | `string` | yes | Unique entry id. |
| `timestamp` | `string` | yes | ISO 8601 emission time. |
| `level` | `error`, `warn`, `info`, or `debug` | yes | Severity. |
| `source` | `string` | yes | Stable module-scoped producer id. |
| `event` | `string` | yes | Stable machine-readable event name. |
| `message` | `string` | yes | Short human-readable summary. |
| `processId` | `number` | yes | Emitting process id. |
| `runId` | `string` | yes | Stable for the current process. |
| `context` | object | no | Event fields after configured redaction. |
| `requestId` | `string` | no | Cross-stage correlation id. |
| `stage` | `string` | no | Canonical lifecycle stage (`Extra.stage`). |
| `latencyMs` | `number` | no | Elapsed milliseconds, normally at completion. |
| `error` | object | no | Structured error metadata (`Extra.error`). |

Additive optional fields preserve compatibility with older readers. Consumers
must not assume every event has a stage, request id, latency, or structured
error.

## Lifecycle Stages

Stages ride on `Extra.stage` in `Log::write` (`crates/aac-log/src/lib.rs`).

| Stage | Meaning |
| --- | --- |
| `intake` | Request or command entered a CCS boundary. |
| `route` | Profile, provider, target, or destination resolution. |
| `auth` | Authentication or authorization work. |
| `dispatch` | Outbound request or child launch prepared. |
| `upstream` | Provider request or child operation in flight. |
| `transform` | Request or response translation. |
| `respond` | Result dispatched to the caller. |
| `cleanup` | Failure, abort, or teardown path. |

Stages can be skipped or repeated. For events that do not carry a lifecycle stage,
call `Log::write` with `Extra::default()` or emit `tracing::error!`, `tracing::warn!`,
`tracing::info!`, or `tracing::debug!` events through the subscriber installed by
`aac_log::install` (`crates/aac-log/src/subscriber.rs`; `TRACE` events are not written).
High-volume details belong at `debug`.

Example:

```rust
let mut context = Map::new();
context.insert("statusCode".into(), json!(200));
log.entry(
    &config,
    "http",
    Level::Info,
    "request.completed",
    "Request completed",
    &context,
    &Extra {
        stage: Some("respond".into()),
        latency_ms: Some(42.0),
        ..Extra::default()
    },
);
```

Set those optional parts on `Extra` (`crates/aac-log/src/lib.rs`).

## Request Correlation

Request correlation uses the `requestId` field on the entry (`Extra.request_id` in
`crates/aac-log/src/lib.rs`). For each non-asset public HTTP request,
`crates/aac-http/src/public_auth/request_log.rs` mints a fresh UUID v4 via
`aac_log::request_id()`, attaches it to request extensions (`RequestId`), returns it in
the `x-ccs-request-id` response header, forwards it on internal composed hops
(`crates/aac-http/src/public_auth/compose.rs`), and records it on `request.completed`
(and `web.request.failed` when a request fails). Requests under `/api/logs` are skipped
by `request.completed` logging.

The id does not cross child processes or worker threads automatically, and must never
be treated as authentication or authorization material.

There is no global ordering guarantee across concurrent async work or processes.
Use `timestamp`, stage, event, and process/run identifiers together when
reconstructing a request.

*History (retired 2026-11-27):* environment-variable inheritance through `CCS_REQUEST_ID`
and incoming-header validation against `REQUEST_ID_PATTERN` belonged to the deleted
TypeScript server (`b30b40a19`).

## Redaction and Data Minimization

`crates/aac-log/src/redact.rs`
is the implementation source of truth. With the default `logging.redact: true`,
the logger:

- replaces values under known credential-bearing keys;
- masks common authorization schemes and credential token shapes in strings;
- redacts sensitive CLI flag values, including inline assignments;
- limits string length (2,000 UTF-16 code units) and nested object depth (5);
- sanitizes structured `Extra.error` values (`redact_value`) and scrubs logged request
  URLs (`scrub_logged_url`, collapsing reset-claims paths and masking `aacd_`/`aacu_`
  tokens, including percent-encoded forms).

The matcher evolves as credential surfaces change. Link to the implementation
instead of copying its complete key or token-pattern list into other docs.

Redaction is defense in depth, not permission to log sensitive data. Never log:

- tokens, passwords, cookies, OAuth codes, or authorization values;
- raw request or response bodies;
- raw prompts or prompt-bearing CLI arguments;
- personal identifiers when a non-identifying account or profile label works.

When a new secret-bearing field or flag is introduced, update `crates/aac-log/src/redact.rs`
and its test suites in `crates/aac-log/tests/` (`vectors.rs` with
`tests/spec/log-vectors.json`, `storage.rs`, and `subscriber.rs`).

## Error Codes and Process Exit Codes

These are separate contracts:

- **Structured error codes** are **strings**: `Extra.error` (`crates/aac-log/src/lib.rs`)
  may carry a string `code` identifier; domain failures in `crates/aac-core/src/failure.rs`
  use `Failure` with stable snake-case `Cause` strings; HTTP error responses return JSON
  `{error, code}` with stable string codes (`crates/aac-http/src/public_auth/`), and
  request-audit failures write `web.request.failed` with `context.status` and string
  `context.kind` (`crates/aac-http/src/public_auth/request_log.rs`).
- **Process exit codes** are numeric `i32` / `ExitCode` values returned directly by the
  Rust binaries:
  - `ai-account-center` and `ccs` (`crates/aac-http/src/bin/ai-account-center.rs`,
    `crates/aac-http/src/bin/ccs.rs`, `crates/aac-http/src/cli.rs`) return `0` on
    success, help, or version output and `1` on command errors, retired commands, or
    listener startup failure. Subcommands with explicit contracts reserve narrow non-zero
    codes (for example, `dashboard cursor-key` returns `2` for usage or empty-stdin
    errors in `crates/aac-http/src/cli/admin.rs`; `aac-claude-renew` uses `0` for
    ok/off, `1` for failed/check outcomes, `2` for missing or invalid settings, and `3`
    for a busy lock in `crates/aac-claude-renew/src/bin/aac-claude-renew.rs`).
  - `aac-http` (`crates/aac-http/src/main.rs`) returns `0` on clean exit, `1` on
    runtime, boot, or service failure, and `73` (`WouldBlock`) or `74` (other failure)
    for its Unix file-lease and compatibility pipe modes.

Do not put a numeric process exit code in `error.code`, and do not make log consumers
derive process status from that string field.

*History (retired 2026-11-27):* the TypeScript `CCSError` class and centralized exit-code
modules (`src/errors/exit-codes.ts`, `src/errors/error-types.ts`,
`src/errors/error-handler.ts`) were deleted with the TypeScript server (`b30b40a19`).

## Runtime Emission and Configuration

The Rust dashboard (`crates/aac-http/src/public_auth/mod.rs`) and private service
(`crates/aac-http/src/main.rs`) install `aac_log::install` with `source: "rust-service"`
so `tracing` events write JSONL entries under `<ccs>/logs/current.jsonl` (covered by
`crates/aac-http/tests/dashboard_log.rs`). Public HTTP request auditing
(`crates/aac-http/src/public_auth/request_log.rs`) records `request.completed`
(`source: "web-server:http"`) and `web.request.failed` (`source: "web-server"`) on
`tokio::task::spawn_blocking` off the HTTP response critical path.

Pinned host agents, local collectors and SSH commands run through the Rust transport
(`crates/aac-transport/src/process.rs`, `crates/aac-http/src/agent_transport.rs`). Child
environments are cleared and allowlisted, stderr is bounded in memory for classification
only, and command arguments, environments, stdin and stderr are never logged by the
transport. Failed commands remain unavailable; an interrupted command is never
automatically replayed (`Retry::Never` by default in `crates/aac-core/src/failure.rs`).

Account Center logging reads the `logging` section in `<ccs>/config.yaml` (requiring
numeric `version >= 1`, rechecked at most once a second by `mtime`) through
`LogConfig::from_yaml` (`crates/aac-log/src/lib.rs`). Defaults live in
`LogConfig::default()`: `enabled: true`, `level: info`, `rotate_mb: 10`,
`retain_days: 7`, and `redact: true`. Entries append to `<ccs>/logs/current.jsonl`
(0600, folders 0700) under a writer lease (`current.jsonl.writer.lock`,
`aac_files::WriterLease`). Rotations publish plain JSONL under
`logs/archive/ccs-<iso>.jsonl` by size (`rotate_mb`, minimum 1 MiB) or 24-hour age
without compression on the serving thread (legacy `.gz` archives remain valid). Pruning
removes archives past `retain_days` and then removes the oldest files above
`LOG_ARCHIVE_BYTE_CAP` (32 MiB). Historical `cliproxy.logging` fields remain opaque
compatibility data (`RETIRED_SECTIONS` in `crates/aac-config/src/lib.rs`); the current
product does not start CLIProxy.

*History (retired 2026-11-27):* the 60-second `server.event_loop_delay` JavaScript timer
(`src/utils/event-loop-monitor.ts`), in-memory live-buffer config, and rate-limited
shadow-comparison logs (capped at two per route per minute while the Rust service
shadowed the TypeScript server) were removed when the TypeScript server was deleted
(`b30b40a19`).

When adding a logging setting, update `LogConfig` and `LogConfig::from_yaml` in
`crates/aac-log/src/lib.rs`, any affected dashboard surface, and the tests under
`crates/aac-log/tests/`. Do not document a default that is not present in
`LogConfig::default()`.
