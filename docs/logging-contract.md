# AI Account Center Logging Contract

AI Account Center retains the CCS structured log schema as a machine-readable JSONL channel for backend and
runtime events. They are separate from terminal UX output and must never be
used as a substitute for user-facing recovery messages.

The canonical schema is `crates/aac-log/src/lib.rs` (`Log::entry` constructs the entry map in the
exact field order below, and `Log::write` serializes and appends it). Defaults come from the
`logging` block of `config.yaml` through `LogConfig::from_yaml`.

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
| `runId` | `string` | yes | Stable for the emitting `Log` instance (generated in `Log::new`, `crates/aac-log/src/lib.rs`). |
| `context` | object | yes | Event fields after configured redaction (always emitted as an object by `Log::entry`, even when empty; readers treat it conservatively for compatibility). |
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

Example (entry construction; call `log.write(...)` with the same parts minus `&config`
to filter by level and append to `<ccs>/logs/current.jsonl`):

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
the `x-ccs-request-id` response header, forwards it on requests proxied through the
optional non-cut loopback composition backend (`AAC_RUST_COMPOSE_UPSTREAM` in
`crates/aac-http/src/public_auth/compose.rs`; normal native owner dispatch does not use
that backend), and records `request.completed`
(`context.statusCode`, `context.durationMs`, etc.). General HTTP 4xx and 5xx failures
appear on `request.completed` via `context.statusCode`; `web.request.failed` is emitted
only when a reply carries the `RequestFailure` extension (currently only
`RequestFailure("EISDIR")` in `crates/aac-http/src/public_auth/static_ui.rs` when
`app/index.html` resolves to a directory). Requests under `/api/logs` are skipped by
request audit logging.

The id does not cross child processes or worker threads automatically, and must never
be treated as authentication or authorization material.

There is no global ordering guarantee across concurrent async work or processes.
Use `timestamp`, stage, event, and process/run identifiers together when
reconstructing a request.

*History (retired 2026-11-26 in `b30b40a19`):* environment-variable inheritance through `CCS_REQUEST_ID`
and incoming-header validation against `REQUEST_ID_PATTERN` belonged to the deleted
TypeScript server.

## Redaction and Data Minimization

`crates/aac-log/src/redact.rs`
is the implementation source of truth. Redaction behavior is split between what the
`logging.redact` toggle controls and what always runs (`crates/aac-log/src/lib.rs`):

- **Controlled by `logging.redact` (default `true`):** `Log::entry` applies
  `redact_context` to `context`, replacing values under known credential-bearing keys,
  masking authorization schemes, credential token shapes and URL userinfo in strings,
  truncating strings past 2,000 UTF-16 code units, and capping nested object depth at 5.
  When `logging.redact` is `false`, `context` is emitted as supplied.
- **Always applied (independent of `logging.redact`):** `Log::entry` always masks
  credential shapes and URL userinfo in `message` (`mask_secret_tokens`) and sanitizes
  `Extra.error` (`redact_value`); `Log::request_completed` always scrubs `context.path`
  with `scrub_logged_url` (collapsing `/api/accounts/.../reset-claims` paths and masking
  `aacd_`/`aacu_` tokens, including percent-encoded forms).
- **Explicit argv helper (not automatic):** `redact_argv` masks sensitive CLI flag values
  and `--flag=value` assignments only when a caller invokes it explicitly on an argument
  vector (`Log::entry` and `Log::write` never call it; its only current caller is
  `crates/aac-log/tests/vectors.rs`). Do not rely on `logging.redact` to mask arbitrary
  CLI flag values that lack a recognized token shape—omit sensitive arguments from logs.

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
  use `Failure` with stable snake-case `Cause` strings; HTTP routes that use the `error`
  helper (`crates/aac-http/src/public_auth/mod.rs`) return JSON `{error, code}` with
  stable string codes, while routes using the `plain` helper (such as generic 500
  service errors or denied static paths) return `{error}` without a `code` field. General
  HTTP 4xx/5xx failures are recorded on `request.completed` (`context.statusCode`), and
  `web.request.failed` (`context.status`, string `context.kind`) is written only when a
  reply carries `RequestFailure` (currently `EISDIR` in
  `crates/aac-http/src/public_auth/static_ui.rs`).
- **Process exit codes** are numeric `i32` / `ExitCode` values returned directly by the
  Rust binaries:
  - `ai-account-center` and `ccs` (`crates/aac-http/src/bin/ai-account-center.rs`,
    `crates/aac-http/src/bin/ccs.rs`, `crates/aac-http/src/cli.rs`) return `0` on
    success, help, or version output and `1` on command errors, retired commands, or
    listener startup failure. Subcommands with explicit contracts reserve narrow non-zero
    codes (for example, `dashboard cursor-key` returns `2` for usage or empty-stdin
    errors in `crates/aac-http/src/cli/admin.rs`; `aac-claude-renew` uses `0` for
    ok/off, `1` for failed/check outcomes, `2` for usage or missing/invalid settings,
    and `3` for a busy lock in `crates/aac-claude-renew/src/bin/aac-claude-renew.rs`).
  - `aac-http` (`crates/aac-http/src/main.rs`) returns `0` on clean exit and `1` on
    runtime, boot, or service failure. Its private Unix helper modes use mode-specific
    codes: `--file-lease` returns `0` on lock acquisition, `73` on `WouldBlock`, and `74`
    on invalid descriptor or I/O failure; the effect-pipe workflow wrappers
    (`--claude-workflow`, `--key-workflow`, `--additional-recheck`,
    `--antigravity-renew-login`) report the workflow outcome on stdout as `ok`,
    `rejected`, or `failed` (`crates/aac-http/src/lifecycle_effect_pipe.rs`) and exit `0`
    once that final marker is written—even when the workflow itself rejected or failed an
    effect—returning `74` only when an error propagates out of the wrapper (missing or
    invalid workflow mode argument, Tokio runtime build failure, or stdout write/flush
    failure on the final marker); `--lifecycle-maintenance`
    (`crates/aac-http/src/lifecycle_maintenance.rs`) exits `0` when stdin stops or reaches
    EOF and `74` on Tokio runtime build failure or stdin/stdout I/O errors during step
    dispatch; `--lifecycle-queue` locks an inherited stdin descriptor via
    `aac_files::lifecycle_queue::lock_inherited`, returning `0` when the lock is acquired
    and `74` on invalid arguments, non-UTF-8 scope, descriptor clone failure, or lock
    failure; other private helpers define additional status codes in their own modules
    (for example, `--registered-write` returns `74` on input/validation/lease errors, `75`
    on write/removal failure or refused answer append, and `76` on unclear answer append
    in `crates/aac-http/src/registered_write.rs`, while `--provider-write` returns `75` on
    refusal or `78` when live login replacement fails in
    `crates/aac-http/src/provider_write.rs`; see each helper module in
    `crates/aac-http/src/` for its full status contract).

Do not put a numeric process exit code in `error.code`, and do not make log consumers
derive process status from that string field.

*History (retired 2026-11-26 in `b30b40a19`):* the TypeScript `CCSError` class and centralized exit-code
modules (`src/errors/exit-codes.ts`, `src/errors/error-types.ts`,
`src/errors/error-handler.ts`) were deleted with the TypeScript server.

## Runtime Emission and Configuration

The Rust dashboard (`crates/aac-http/src/public_auth/mod.rs`) and private Unix service
(`crates/aac-http/src/main.rs`) install `aac_log::install` with `source: "rust-service"`
so `tracing` events write JSONL entries under `<ccs>/logs/current.jsonl` (covered by
`crates/aac-http/tests/it/dashboard_log.rs`; the first subscriber wins, so standalone
`aac-http --public` keeps the JSON stderr subscriber installed earlier in `main.rs`).
Public HTTP request auditing
(`crates/aac-http/src/public_auth/request_log.rs`) records `request.completed`
(`source: "web-server:http"`, carrying `context.statusCode` for successes and general
4xx/5xx failures) on `tokio::task::spawn_blocking` off the HTTP response critical path,
and writes `web.request.failed` (`source: "web-server"`) only when a reply attaches
`RequestFailure` (currently `EISDIR` on the dashboard frame in `static_ui.rs`).

Pinned host agents, local collectors and SSH commands run through the Rust transport
(`crates/aac-transport/src/process.rs`, `crates/aac-http/src/agent_transport.rs`).
SSH capability probes (`-G -F none -o ...`) and SSH/SCP job launches
(`TransportConfig::Ssh` and `scp`) clear and rebuild their environment through
`ssh_environment` (`PATH`, `HOME`, `USER`, `LOGNAME`, `LANG`, `SSH_AUTH_SOCK`, plus
`SYSTEMROOT`, `USERPROFILE`, `WINDIR`, and `PROGRAMDATA` on Windows, with an optional
`PATH` override from `SshPolicy::path`). By contrast, the one-time Unix startup sweep
that asks foreign SSH control masters to exit (`ask_master_exit`, running
`ssh -S <sock> -O exit` in `crates/aac-transport/src/process.rs`) inherits the parent
process environment (applying only the optional `PATH` override), and local
`TransportConfig::Local` spawns inherit the parent environment with explicit overrides
(`AAC_APP_UPDATE_STATE_DIR`, `AAC_CURSOR_BILLING_ENABLED`, and optional `PATH`). Across
transport calls, stderr is discarded or bounded in memory for classification only, and
command arguments, environments, stdin and stderr are never logged by the transport.
Failed commands remain unavailable; an interrupted command is never automatically
replayed (`Retry::Never` by default in `crates/aac-core/src/failure.rs`).

Account Center logging reads the `logging` section in `<ccs>/config.yaml` (requiring
numeric `version >= 1`, rechecked at most once a second by `mtime`) through
`LogConfig::from_yaml` (`crates/aac-log/src/lib.rs`). Defaults live in
`LogConfig::default()`: `enabled: true`, `level: info`, `rotate_mb: 10`,
`retain_days: 7`, and `redact: true`. Entries append to `<ccs>/logs/current.jsonl`
(created on Unix with mode 0600 inside folders created with mode 0700; existing paths are
not re-moded by `aac-log`) under a writer lease (`current.jsonl.writer.lock`,
`aac_files::WriterLease`). Rotation is checked on append and publishes plain JSONL under
`logs/archive/ccs-<iso>.jsonl` when `current.jsonl` reaches `rotate_mb` (minimum 1 MiB)
or 24 hours have elapsed since its last modification time (`mtime`), without compression
on the serving thread (legacy `.gz` archives remain valid). Pruning removes archives past
`retain_days` and then removes the oldest files above `LOG_ARCHIVE_BYTE_CAP` (32 MiB).
Historical `cliproxy.logging` fields remain opaque compatibility data (`RETIRED_SECTIONS`
in `crates/aac-config/src/lib.rs`); the current product does not start CLIProxy.

*History (retired 2026-11-26 in `b30b40a19`):* the 60-second `server.event_loop_delay` JavaScript timer
(`src/utils/event-loop-monitor.ts`), in-memory live-buffer config, and rate-limited
shadow-comparison logs (capped at two per route per minute while the Rust service
shadowed the TypeScript server) were removed when the TypeScript server was deleted.

When adding a logging setting, update `LogConfig` and `LogConfig::from_yaml` in
`crates/aac-log/src/lib.rs`, any affected dashboard surface, and the tests under
`crates/aac-log/tests/`. Do not document a default that is not present in
`LogConfig::default()`.
