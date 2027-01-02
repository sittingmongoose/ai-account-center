# AI Account Center System Architecture

```text
Leptos browser app / native Mac or Windows bar
                 |
       authenticated account APIs
                 |
          Rust public listener
                 |
     Rust route and background owners
        /            |             \
 native profiles   observed history  pinned host agents
 saved logins        Analytics      and local collectors
```

The Leptos 0.9 dashboard compiles to WebAssembly. The Rust public service owns
HTTP, authentication, sessions, devices, WebSocket, the usage hub and static
assets. Rust supervises the private collection and Store owners. Remote Codex stop/start is native too (`crates/aac-agent/src/codex_update/`). The native bars
remain Swift/WPF. Use `ai-account-center dashboard` or `ccs config` to start the service.

## Computers

AI Account Center reaches seven computers. Hosts and aliases are fixed in
source; there is no configurable host list.

| Computer | How it is reached | What AI Account Center does there |
| --- | --- | --- |
| Ubuntu | Local; runs the dashboard | Dashboard, account state, saved Codex logins and Antigravity profiles, local collectors and log scans, app updates |
| Mac | Fixed SSH alias | Claude desktop profiles, collectors, Analytics scan, app updates, native bar |
| Windows | Fixed SSH alias | Claude desktop profiles, collectors, Analytics scan, app updates, native tray |
| Nas1 | Fixed SSH alias `nas1-agent` | App updates, Analytics scan, verified usage fallback, explicit static Central Logins delivery |
| Alexis PC | Fixed SSH alias `alexis-windows` | Windows app updates, Status, Analytics scan, verified usage sources, explicit static Central Logins delivery; no owner desktop profile or native-bar management |
| Odroid | Fixed SSH alias `odroid` | App updates, Status, Analytics scan, verified usage sources, explicit static Central Logins delivery; no dashboard or builds |
| 1070ti | Fixed SSH alias `1070ti` | App updates, Status, Analytics scan, verified usage sources, explicit static Central Logins delivery; no dashboard or builds |

Nas1, Odroid and 1070ti are extra Ubuntu computers. Their pinned agents run with
`--platform ubuntu`, and the dashboard files their results under their own
computer. None runs a dashboard (AI Account Center is not installed there, and
rotating sign-ins, Codex or Antigravity profile activation, and Claude desktop
flows exclude them; neither Odroid nor 1070ti builds anything). Explicit Central
Logins delivery targets all seven `usage_hosts()` computers
(`crates/aac-http/src/public_auth/native_owners/login_delivery.rs`,
`crates/aac-http/src/agent_transport.rs`) for static Claude `setup-token` tokens
and provider API keys only. The dashboard computer runs native `aac-agent`
requests over the authenticated transport:

1. The pinned agent's app-update verb for explicit Update apps jobs (modifies
   installed apps only when triggered).
2. The pinned agent's `scan-usage` verb for Analytics (`crates/aac-agent/src/scan.rs`),
   which reads provider logs through `protocol::scan_persistent_bounded_bytes`
   (`native/aac-usage/src/protocol.rs`) and may create or update three scanner-owned
   local artifacts under `<CCS_HOME or ~/.ccs>/`: `analytics-scan-index-v1/`
   (`index.lock` and `index.json`, updated on optional-root directory walks in
   `native/aac-usage/src/scan_index.rs`), `analytics-sealed-folders-v1` (updated when
   folder seals change in `native/aac-usage/src/seal.rs`), and
   `analytics-scan-index-v1-decoded/` (private seekable `.bin` decoded copies of
   partially read compressed Codex archives plus `.skip` markers in
   `native/aac-usage/src/read/decoded.rs`, removed when finished or pruned).
3. The pinned agent's read-only `failover-inventory`, `quota-read` or `signin-expiry`
   verbs for an explicit source or verified fallback (never modify provider files;
   return normalized, nonsecret data).
4. The pinned agent's explicit Central Logins delivery verbs (`login-inventory`,
   `login-put`, `login-remove`, `login-copy`; `crates/aac-agent/src/logins.rs`):
   `login-inventory` creates `<ccs>/login-computer.json` on checked computers
   (`crates/aac-files/src/credential.rs`), `login-put` and `login-remove` write or
   delete static login files under `<ccs>/logins/` (with one-generation backups under
   `<ccs>/logins/previous/`), and `login-copy` returns a requested static secret to
   the dashboard process for delivery to other ticked computers (never returned in
   API replies or logs).
5. The pinned agent's explicit `login-apply`/`login-unapply` verbs (per ticked
   profile or tool; `crates/aac-agent/src/logins.rs`) write or remove a delivered
   Claude setup token as `env.CLAUDE_CODE_OAUTH_TOKEN` in that profile's
   `settings.json` (`crates/aac-files/src/claude_profile_settings.rs`), or a Mistral
   key as `MISTRAL_API_KEY` in `~/.vibe/.env`
   (`crates/aac-files/src/tool_key_file.rs`); locks and backups under
   `<ccs>/logins-settings/` and `<ccs>/logins-tools/`.

No Python or Node helper is installed on these computers. Provider logs and existing
sign-ins remain read-only sources for the read verbs; scheduled `scan-usage` calls
may update the three scanner-owned artifacts above, explicit Central Logins checks
and writes touch `<ccs>/login-computer.json`, `<ccs>/logins/`,
`<ccs>/logins-settings/`, `<ccs>/logins-tools/`, a ticked Claude profile's
`settings.json` and `~/.vibe/.env`, and explicit Update apps jobs modify installed
apps.

A quota reading belongs to a provider account. All providers can recover a
reading from a matching verified identity on another configured computer;
fallback preserves primary source configuration and adds no duplicate row.
Persisted readings retain their original timestamps across dashboard restarts,
and provider rate limits apply across every source for that identity. Unknown
identities cannot be guessed from a peer login. An explicit Nas1 source remains
`platform: "ubuntu"` with `sshHost: "nas1-agent"`; usage-source and registry files
keep their schemas. See [provider usage flows](provider-flows.md).

## API and data ownership

Server middleware owns session/origin/auth
boundaries and the served `dist/ui/` runtime. The frame's controllers
([dashboard](../../web-dashboard/leptos/src/dash/controller.rs), sign-in session and Analytics) make same-origin
requests and route explicit user actions; they do not collect credentials or render a
second UI framework.

Account service
consolidates existing account sources. [Analytics](../../crates/aac-http/src/analytics_route.rs)
owns authentic history and source activity; helper models preserve unknown,
zero, signed balances, overages, units, resets and separate expiration. Quota
snapshots are not additive token totals.

`GET /api/accounts/analytics` takes `range` (`24h`, `7d`, `30d`, `90d`, `month`,
`all`, or `custom` with inclusive local `from`/`to` dates) and an IANA `tz` for
local-day buckets (`crates/aac-http/src/public_auth/analytics_routes.rs`,
`crates/aac-views/src/analytics_owned.rs`). Query admission accepts up to 36,525
inclusive custom days; the composer validates `from`/`to` against the store's
history bound and today when store bounds are present, falling back to a 31-day
retained cap only when store bounds are absent.
The activity projection
adds list-rate cost by token type with a reconciliation flag (none for a model
priced only by the unknown-model fallback), per-day model rows, request counts
(null when a snapshot lacks them), a path-free sample of the sessions active in
range with hashed keys and whole-session totals, and the original CCS anomaly
rules. The provider filter is validated against the server's provider table;
errors carry a stable `code`.

Analytics answer caching lives in `crates/aac-http/src/analytics_saved.rs`: successful `200`
answers whose raw encoded body is at most 16 MiB (`MAX_RAW = 16 MiB`) are
persisted across four fixed slots in the store's `analytics_cache` table
(`answer/analytics/v1/0..3`, zstd-compressed MessagePack) and cached in memory with an
idle trim target of four slots and 8 MiB (`MAX_ENTRIES = 4`, `MAX_BYTES = 8 MiB`; slots
with active callers or in-flight recomposition are never evicted while held, and byte
pressure may keep fewer than four). Cache keys combine the query, account inventory and
disclosure/capture settings, durable store generation, and a 30-second clock bucket.
A fresh cache hit requires both a matching version fingerprint and an age under 30 seconds
(`now >= hit.at && now - hit.at < 30_000`), reusing the encoded bytes directly. When the
version or age advances within the five-minute stale window, the caller triggers a
background recomposition (per-filter singleflight) and receives the previous answer marked
`stale: true` and `refreshing: true` (as do other callers arriving while it runs). An explicit refresh waits for a fresh composition,
and changed account inventory or capture/visibility settings prevent stale reuse. Every
successful `200` payload carries `asOf` (`crates/aac-http/src/analytics_route.rs`; error
responses and conditional `304` replies in `crates/aac-http/src/public_auth/analytics_routes.rs`
do not), and a selection with no usable saved answer waits for its first
composition. (The legacy `account-analytics/analytics-views-v1.json` cache file from the
retired TypeScript server is migrated into the store archive by
`crates/aac-http/src/analytics_writers/migration.rs`.)
The app frame keeps the last
answers in the browser too (cleared at sign-out) and draws them at once on the next
visit under a one-line updating strip ("Updating · data from 2m ago", "Updating · 3 of
11 tools", "Couldn't update · data from 25m ago"; the full sentence is its tip) with
the numbers dimmed until current ones land.

Usage activity covers the tools registered in `config/tables/tools.json`
(`scope: 'multi-host-cli'`): the seven analytics tools (Claude Code, Codex, OMP,
Muse Code, zcode, Antigravity, and Mistral Vibe), the scanner-only kinds (Cursor and
Devin CLI; `native/aac-usage/src/protocol.rs`), and saved Generic JSONL (`jsonl`)
sources read locally by `crates/aac-http/src/analytics_writers.rs`. Calls are grouped
under the dashboard provider that served each call (`toolProviders` in
`config/tables/tools.json`): Claude Code, Codex, Muse Code, Antigravity, Cursor, and
Mistral Vibe (`vibe` -> `mistral`) map to their own provider, OMP and zcode record a
route per call (Qwen, Z.ai, Kimi Code, OpenCode Go, Cursor, Muse Code, Antigravity,
Mistral Vibe, Nexus), and a route no provider claims is `other`. Every model with usage
is published. Ubuntu logs are parsed in bounded worker
scans with per-file checkpoints (each log is read from where the last pass
stopped; a truncated, rotated or rewritten log is read again from its start).
A source whose raw logs are unchanged since its last clean pass reuses its stored
scanner checkpoint in the store's `analytics_cache` table (which also archives the
retired `cache/account-activity-passes-v1/` files) so the scanner (`native/aac-usage/src/collector.rs`)
avoids rereading unchanged raw log records when the saved fingerprint is usable (same
size/mtime/tail and file identity, an established usage clock, any required path
checkpoint present, no unsent requested messages, and not resuming an earlier partial
read); the writer (`crates/aac-http/src/analytics_writers.rs`,
`crates/aac-store/src/collect.rs`) still applies the scan reply and rebuilds worker
cells, session summaries and list-rate pricing from the checkpointed rows
(`worker_for_report` / `cells_from_rows`). Remote computers contribute
per-model, per-hour aggregates, per-session aggregates, and — on live scans (`messages: true`
in `crates/aac-http/src/analytics_writers.rs`, omitted per tool under message-outbox
backpressure in `crates/aac-http/src/analytics_writers/scan_state.rs` or on retry against
older agents) — normalized per-message usage records (`messages[]`: tool kind, file key,
hashed event key, timestamp, hashed session key, model, provider, four token counts, and
cost; `native/aac-usage/src/protocol.rs`, parsed typed in
`crates/aac-http/src/analytics_writers/scan_answer.rs`) through the pinned Rust agent's
`scan-usage` verb over the existing SSH channel. Raw prompts, response text, raw session IDs,
and raw log file paths never leave the host. Nas1, a second Ubuntu computer,
is scanned the same way through its fixed alias without installing the dashboard; as on other
remote computers, the pinned agent runs `protocol::scan_persistent_bounded_bytes`
(`crates/aac-agent/src/scan.rs`), which reads provider logs and may create or update its
three scanner-owned local artifacts under `<CCS_HOME or ~/.ccs>/` (`analytics-scan-index-v1/`
in `scan_index.rs`, `analytics-sealed-folders-v1` in `seal.rs`, and
`analytics-scan-index-v1-decoded/` in `read/decoded.rs`). Each remote computer keeps its
own scan cache. The agent reads the scanner roots defined in `config/tables/tools.json`
(Claude Code, Codex including T3 shadow homes, OMP, Muse Code, zcode, Antigravity,
Mistral Vibe, Cursor, and Devin CLI) under its home folder, plus any extra usage-log
roots saved for that computer (POSIX paths); saved Generic JSONL (`jsonl`) folders are
read locally on the dashboard host by `crates/aac-http/src/analytics_writers.rs` rather
than by the remote scanner.
Beside its hourly rows and per-message usage records, each answer carries per-session
aggregates whose key is a digest derived on the host that read the log — the same key the
server's own readers derive at ingest — so raw session IDs and log file paths stay on the
scanned host and `GET /api/accounts/analytics` returns a path-free session sample. Folder
evidence is separate: `capture_cwd` (`crates/aac-http/src/analytics_route.rs`) defaults to
`true` when `analytics-capture.json` is absent or omits `cwd`, and
`crates/aac-http/src/analytics_writers.rs` forwards that setting in every `scan-usage`
request. With folder capture enabled and folder evidence available, the scanner's wire
`sessions` map transmits `cwd.path` (`~`-prefixed under `$HOME`, or absolute when outside
`$HOME`; `native/aac-usage/src/discover.rs`) alongside its `cwd.key` digest. Independently
of `cwd`, for Cursor T3 threads `collector.note_t3` (`native/aac-usage/src/collector.rs`,
called unconditionally in `native/aac-usage/src/read/cursor.rs`) populates `sessions[*].t3`
(`threadId`, `providerInstanceId`) on the wire (`native/aac-usage/src/protocol.rs`), though
the live writer currently skips `sessions` unparsed
(`crates/aac-http/src/analytics_writers/scan_answer.rs`). Owners can disable working-folder
capture and clear saved remote folders via `PUT /api/accounts/analytics/capture` with
`{"cwd": false}` (`crates/aac-http/src/public_auth/analytics_routes.rs`); that toggle
controls `cwd` only and does not affect `messages[]` or `sessions[*].t3`.
OMP rows use the logged cost when nonzero, else list rates
under the provider that served the call (a logged 0 is "not logged"); logged
and unlogged events never share a compact row. Muse and zcode input exclude
cache reads. A resumed OMP session copied into a second root counts once. A
remote scan that does not answer keeps the last remote aggregates in the
totals. `activity.sources` is built from the source rows the writer or Store holds for
registered tools in `config/tables/tools.json` (`activitySources` and `scannerOnlyKinds`)
across the seven hosts (`crates/aac-http/src/analytics_writers.rs`,
`crates/aac-views/src/analytics_owned.rs`, `crates/aac-views/src/analytics_activity.rs`),
not a guaranteed live measurement for every tool/host pair: Generic JSONL (`jsonl`) rows
appear only when folders are configured (read locally on the dashboard host, while non-local
mappings publish as unreadable from that host), and an unavailable scanner produces
failure-state rows without measuring that computer's logs. Public source states
(`crates/aac-views/src/analytics_activity.rs`, `crates/aac-http/src/analytics_writers.rs`,
`crates/aac-store/src/contract.rs`) are `ok`, `no_usage`, `cached`, `stale`, `scanning`,
`not_installed`, `installed_no_logs`, `no_reader`, `unreadable`, `scan_failed`, and
`unavailable`; presence discovery distinguishes an installed tool with no logs
(`installed_no_logs`) or no reader (`no_reader`, with cause `no_local_usage_records` or
`no_reader_yet`) from `not_installed`. Cursor is actively scanned for local SDK run
stores (`<home>/.cursor/projects/*/sdk-agent-store/*/index.db`,
`native/aac-usage/src/read/cursor.rs`); when the SDK scanner finds no run store
(`collector.run_stores == 0`), presence discovery (`native/aac-usage/src/protocol.rs`,
`native/aac-usage/src/discover.rs`) checks Cursor installation signals and reports
`no_reader` (`no_local_usage_records`) if Cursor is installed and either has a chat
file from the scanned period or could not be listed whole; a whole listing without
such a file is `no_usage`. Antigravity is read by the
same packaged helper on every host, the VM included (reader):
a port of T3 Code's reader over the conversation databases under `~/.gemini`,
`~/.config/antigravity` and T3 Code's Antigravity instance folders, usage
fields only, each record once across databases and copies. A live database
opens `mode=ro` (a WAL reader updates its read marks in the existing `-shm`,
nothing else); a WAL database closed cleanly, with no `-wal` file, opens
immutable, so the read never creates `-wal` or `-shm` files, and a read that a
writer overlapped is dropped and done again on the next scan.

Codex account summaries and
saved-login renewal. Account switching (activation and
auto-switch) was removed on 2026-11-14.
[App updates](../../crates/aac-http/src/app_updates/mod.rs) are allowlisted
jobs triggered explicitly, never from startup or routine polling. One job covers
twelve apps on each of the seven computers above, for 84 result rows. Each
computer updates its own apps while the others run in parallel.

The dashboard response lists every supported provider in `providers[]` (labels,
order, sign-in kind, live availability and capabilities) from one
server table, and marks
each account `hidden` (dashboard) and `trayHidden` (trays) from the
visibility store.
`GET`/`PUT /api/accounts/visibility` read and update that store (a `PUT` names any of
its four lists and leaves the others as they are); a saved change
sends `{"type":"accounts-changed"}` to the signed-in `/ws` clients as a hint to re-read.

The lifecycle routes under
`/api/accounts` add, sign in again, replace keys, remove, re-check, relabel, open
Cursor, list the 30-day trash and restore from it
(`crates/aac-http/src/public_auth/lifecycle.rs`). Lifecycle reads
(`GET /api/accounts/trash`, `GET /api/accounts/signin-command`) require a signed-in
browser session (a device token gets `device_scope`) and query validation
(`GET /api/accounts/trash` rejects query strings with `unexpected_query`). Lifecycle
mutations additionally require the dashboard `Origin`, `application/json`, no query
string, declared content length or transfer encoding, and a bounded body (nonempty
bodies must decode to a JSON object within the route cap, while a zero-length body
decodes as `{}` before route-specific key checks); destructive changes also require
`secure_hop`, and keys and device codes need a secure transport (HTTPS, a trusted local
TLS proxy, a loopback tunnel or, when the owner turns it on, the trusted local network;
`DashboardAccess.secure_transport` in `crates/aac-http/src/public_auth/mod.rs` and
transport rules in `crates/aac-http/src/public_auth/policy.rs`).
With dashboard sign-in off (`dashboard_auth: {enabled: false}`), the reads cut over to
the native owners — Status, the Scoreboard, answers, the store and usage history,
Accounts, Home, the Settings reads and Analytics — answer any peer that can reach the
port, as the public front door's open mode already does. A write keeps the signed-in
session, origin and remote-write rules unchanged: a write from another computer is
refused before dispatch, and a write on this computer to a route that needs a session is
still refused with that route's own word (`auth_required`, or `signin_required` on a Status
tab). The read carried to a private owner names the open-mode read
(`open-read`), never a browser session, so an owner can reconstruct it as anonymous and
refuse a write even if it arrives on the same packet.
Destructive actions take a one-use confirmation token
bound to the session and to the reviewed state. Codex sign-ins run as in-memory
jobs whose state is pushed to `/ws` as
`{"type":"signin-job"}` to browser sessions only (without the code or email for sockets
on a plain transport) and polled. Once the login is being installed, a cancel or the
timeout no longer ends the job at once: the install checks the stop under the
activation lock and the job ends cancelled only if nothing was saved.

Dashboard sign-in (auth routes) keeps
the username and password login for browsers and today's trays, and adds a password
change, a first-run setup (free on loopback, a one-time code printed by the server for
the LAN) and "sign out other browsers" through a session epoch in `~/.ccs/auth/state.json`.
While that file cannot be read — the operating system did not hand it over this time, so a later
read may succeed; a file the account may not read counts as not read, never as damaged — no kept
browser is judged: a request that needs one is refused `503 auth_unavailable`, `/api/auth/check`
answers `signedOutReason: "unchecked"` and the page shows its sign-in form with one line that the
check could not be made, an open socket is kept, sign-out and "sign out other browsers" are refused
with the same 503, and a request ends no record, which is why the same cookie is signed in again
once the file reads. A page load still counts as a use and rewrites the browser's own record. A file that is damaged — it does not parse, is another version, has no
number, is too large, is a link, or has the wrong mode or owner — cannot come back by itself, so it
is repaired at once with a new epoch, and every older record is then of another epoch and ends the
ordinary way: 401 for a request, 4001 for an open page, and a tray that signs in with a password
signs itself in again. The digest in `~/.ccs/auth/credential.json` follows the same rule on its own
rhythm: one read that failed ends nobody, and a damaged digest, or one that names another
credential, signs every kept session out when it is looked at — at start and when the password
changes, not on the next request. A sign-in with the right password settles a digest nobody could
read and writes an epoch nobody could read, at the price of signing the other browsers out, but not
when the `auth` folder itself is open to others or something that is not a file stands in either
place: then the sign-in fails or does not hold, and the folder has to be put right first.
Browser sessions survive a dashboard restart: the
session store keeps them in
`~/.ccs/auth/sessions.json` (0600, keyed by a SHA-256 of the session id, never the id) and ends
each one after its lifetime without use, 7 days by default and set in Settings. At most 500 are
kept, and `Sessions::save` and `Sessions::open` both choose by one order: a record whose
session has ended (its epoch is no longer `auth/state.json`'s, or it is not signed in, or it
cannot be read), then a signed-in record that did not ask to be remembered, then one that did,
then a record whose dashboard socket is open, then the browser signing in; inside a group the
longest unused goes first. `open` is given no open socket and no signer, so a restart keeps
what it finds — unexpired records, at most 500 — and an ended record stays until its place is
needed, and then goes first. A
sign-in or sign-out is on disk before it is answered; one dashboard process writes the file. A password
changed outside the dashboard (via environment variables or direct `config.yaml` edits) while
it was down signs every kept session out at the next start (`~/.ccs/auth/credential.json` holds
a digest of the last known credential; the former `dashboard auth` / `config auth` CLI family
is retired in `crates/aac-http/src/cli.rs` and directs operators to
`Settings -> Sign-in & connection`).
Trays pair once with the password and then use a revocable
device token as
`Authorization: Bearer`; only its SHA-256 is stored, it reaches only the tray routes and an
exact closed allowlist of history store read-only GET routes (`/api/store/status`,
`/api/usage/history`, `/api/usage/at`, and `/api/usage/burn` in
`crates/aac-http/src/public_auth/policy.rs`; other `/api/usage/*` paths and `/api/cost/*` are
rejected; see [the store design](../store.md)), rotates every 30 days
and expires after 90 days unused. Password, setup, pairing and rotation need a secure
transport; `dashboard_tls` in config.yaml (a trusted TLS proxy - local on loopback, or
`lan-https-proxy` with exact private `trusted_proxy_addresses` on another computer, set with
`ai-account-center dashboard proxy` - an in-process HTTPS listener and the public origin) is off
by default. So is `dashboard_network`: with
`trust_local_network: true`, plain HTTP from a peer in `trusted_networks` (by default
10/8, 172.16/12, 192.168/16 and fc00::/7; ranges,
IPv4-mapped addresses normalised) counts as secure when the request carries no proxy
headers. Loopback is never trusted this way (its own rule also checks the Host header),
and public, link-local and CGNAT peers stay refused unless listed. `/api/auth/check` reports the switch and this
connection; `PUT /api/auth/network`
turns it off from any signed-in browser and on only from loopback. Credentials set by environment
variables are read-only. Wrong passwords are limited per address and per server
(limits), keyed independently of the
session id, and a confirmation token offered to one browser or tray is refused for any
other caller.

**First-run setup from this computer is not code-protected.** The printed setup code gates a setup
POST from another computer, and from `127.0.0.1` the page asks for the username and password
without it: any local user who reaches the loopback port before the operator does could claim the
admin session. Set the password from the setup page as the first thing after starting the
dashboard, before the port is exposed, and keep the code file (`~/.ccs/auth/setup-code`, 0600)
private while auth is unconfigured.

**A destructive change needs a hop that is not plain, unless the peer is trusted.** The
destructive routes (delete, purge, reset spend, install, update, and the settings, preferences and
visibility saves) ask one predicate: the hop is secure and not plain, or it is plain and the
request's own peer is in `trusted_networks` with `trust_local_network` on **and is a private LAN
address** (10/8, 172.16/12, 192.168/16, fc00::/7, fe80::/10, and their IPv4-mapped forms). A
public or CGNAT range in that list never counts for a destructive change, however it was
configured: range membership says the operator listed the range, not that the peer is on the
owner's own network. Loopback and TLS always
pass, and so does a signed-in browser on the owner's LAN address (`http://<server IP>:port`). A
plain hop from a peer the trust ranges do not cover is refused: a session minted on a plain
trusted-LAN hop can be replayed from there, and the transport it recorded is `plain`. The session,
Origin, mutation-body, typed-confirmation and approval checks run on every one of these requests,
whatever the hop.

A Claude Open whose profile has a verified [history policy](../claude-history-sync.md)
is tracked as an operation, and the profile list reports its progress as
`openOperation` (counts and fixed sentences only). A request that sends
`Prefer: respond-async` gets 202 at once and polls; any other request waits and
gets the old 200 or refusal. [Operations](../../crates/aac-http/src/claude_open/operations.rs)
live in memory, so a restart never resumes one, and a repeated click joins the
running one. One Open copies for a bounded time (45 s or 50 records), then opens
Claude with `confirmedCount` below `totalCount`; the next Open copies the rest.
Without a policy the Open answers 200 as before.

## Credential and persistence boundaries

Private state remains under `~/.ccs/`, resolved by
`aac_config` and `aac_files::path`. Preserve `CCS_HOME`,
`CCS_DIR`, session aliases, profile/provider IDs and native host identities.
Native account credentials remain separate from displayed DTOs and history.

[Provider collectors](provider-flows.md) operate on their configured existing
hosts/sessions. Identity-bound caches and bounded refresh/backoff retain truthful
unavailable/cached outcomes. Container packaging supplies no host credentials.

## Build and distribution

The [builder](../../crates/aac-xtask/src/ui.rs) fingerprints the Leptos crate's manifest/lock,
Rust sources, styles and fonts and the shared registry, compiles locked WASM and stages directly into `dist/ui/`.
[Validation](../../crates/aac-xtask/src/ui.rs) and
[verification](../../crates/aac-xtask/src/bundle.rs) bind packaged runtime to current
source. Native and bridge source roots have independent offline checks.

The wasm-pack output is staged in `dist/ui/pkg/<buildId>/`, where `buildId` is the
first 12 hex characters of the wasm SHA-256, and the staged frame page (`app/index.html`)
starts the runtime from that folder. Larger wasm and text files also ship as `.br`
and `.gz` copies listed in `ui-build-manifest.json`; folders are 0755 and files
0644. The static server checks those copies
at startup and negotiates them by `Accept-Encoding`, caches `pkg/<buildId>/**` as
immutable and revalidates everything else, and answers every page route (`/app/<tab>`
and the older `/`, `/login`, `/analytics`, `/accounts`, `/accounts/<provider>`, `/status`
and `/scoreboard`) with the frame page, `app/index.html`.
Static precompressed variants do not apply to `/api` (eligible `/api/*` JSON
responses of at least 1,024 bytes are gzip-compressed on demand in
`crates/aac-http/src/compress.rs`), an unmatched `/api` request is a JSON 404, and
the build manifest itself is never served.

[Docker](../../docker/README.md) builds the same source and starts only the
dashboard on port 3000. Retired routing/runtime/tooling workflows are not part of
the current product. Keep the [MIT license](../../LICENSE), upstream credit and the
third-party notices while changing visible branding.
