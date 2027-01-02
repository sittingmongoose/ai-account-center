# Reset inventory and guarded claims

Owner decisions R1–R6 (2026-11-11) govern reset claims. Automatic claims,
switch-triggered claims and provider refresh during tests are outside this feature.
Real spend requires the owner's explicit confirmation in released AAC.

Public inventory names individual opaque `grantKey` targets and reports kind,
refill sentence, remaining count, expiry, sample time/age and a blocked reason.
Exact provider IDs, organization, profile and credential host stay private.
Unknown kinds remain read-only. Qwen has no supported reset operation. Z.ai
claims stay disabled pending the supervised first claim.

All routes are under `/api/accounts/:accountId/reset-claims`, protected by the
existing dashboard API authentication and origin guards. Signed-in phone/web
sessions are allowed. Paired native device tokens cannot prepare or claim.
The current router also requires sign-in for localhost (no anonymous claims).

| Method and suffix | Input | Result |
| --- | --- | --- |
| GET root | none | inventory plus permanent secret-free history |
| POST `/prepare` | `{grantKey}` | 120-second caller/account/grant/state-bound one-shot confirmation |
| POST root | `{grantKey,confirmationToken}` | attempt key, outcome, verification, providerSuccess |
| POST `/check` | `{attemptKey}` | read-only verification; never sends a provider claim |

For the Details UI the inventory also carries `providerWords` (an unmapped kind's own words, sanitised to at most
48 printable characters; absent for every mapped kind) and `pendingAttempt` (the account's unresolved attempt key,
or null, so any signed-in session can Check again after a reload). Inventory also returns an opaque
`canonicalAccountKey`: saved profile aliases for the same provider account and organization share
pending discovery, history and the UI's spend lock. Check again still requires evidence matching
the attempt's original profile, host and source binding to confirm settlement; another alias's
evidence leaves it unconfirmed. Antigravity is the exception: there the account decides, as described below. A confirmed claim or check answers `windows`:
each verified window's id and used percent from the verification read (empty unless confirmed; for Codex, only
the windows whose used percent fell). A confirmed Claude full or Fable reset reports any refill without a comparable
before and after reading in `unobservedWindows`. Prepare also answers `usage`: the id and used percent of each window the
grant targets, from prepare's own fresh read (display only). Every attempt result, including `latestAttempt`,
answers `sentUsage`: the same windows' used percent in the read the claim was reserved on, just before the send.
A Codex result line says it ("When sent: Weekly 52% used, 5-hour 3% used."). A refused prepare
or claim answers 409 `{code, action, reason, sent, evidence}`: `reason` is one of a fixed allowlist of native codes (never an
identity) or null, and `sent` says whether the provider write was reached, in which case the UI blocks another
spend until Check again settles it.

Tokens and target keys are 64 hex characters. Request objects have exact fields;
raw provider grant IDs, host paths, organization IDs and executable names cannot
be provided by the browser. Responses and errors never echo private input.
`claimed` requires a fresh same-identity read with evidence for the exact grant.
A Claude full reset requires the overall weekly reading to fall. Every other
refilled limit with readings on both sides must fall or already be at zero.
A Fable reset requires the overall weekly reading to fall and checks that Fable
usage falls when both Fable readings are available. Fable gives back its share
of overall weekly usage, which can leave a nonzero weekly reading. The two
percentages have separate allowances and do not provide a conversion between them.
Claude session and weekly resets still require their affected readings, with at
least one falling and none increasing.
Codex requires only the exact credit's decrement: OpenAI
chooses which limits a credit refills, so window movement is evidence, not proof.
Only a `redeemed` credit is a decrement. A `redeeming` credit keeps its count but
cannot be used or sent; it confirms a claim only when OpenAI itself answered
`reset` or `alreadyRedeemed` for that attempt. After a lost answer it stays
`claimed-unconfirmed` and pending until a later fresh same-identity read supplies
qualifying proof.

A newer same-key read confirms a Z.ai claim when the chosen pack disappears or becomes unavailable and weekly
usage falls. After a lost answer, a read started at least two minutes after the send can settle the claim as
`not-applied` when the exact pack is still available and the weekly reset time is unchanged.
The confirmation must render prepare's authoritative `account.label`, never a
cached account card label. Provider `reset` without proof is
`claimed-unconfirmed`; `providerSuccess` distinguishes this from a timeout.
Missing spent grants remain unconfirmed rather than inferring a zero count when
no provider success is recorded (`reset.rs:1246-1247`). A Codex credit OpenAI
itself answered `reset` or `alreadyRedeemed` for, gone from a newer same-identity
read, settles as `claimed` (`reset.rs:1241-1248`; commit `f6ac26442`).

### Antigravity

Google's banked resets are read and claimed only through `agy`'s own local server, on the computer that
holds the account's AAC sign-in. AAC never calls Google itself. Only an account signed in through AAC can
use a reset; one that is read through another program's login has no login AAC could claim with.

- **The entry** carries Google's own name, the limits it refills by the names the account's meters use, the
  count and the expiry. When Google says it can't be used, the row says why: usage is still too low, only the
  plan's manager can use it, or Google gives no reason.
- **Reads.** The list is read at most once an hour for the account's card. Opening Details, prepare, claim and
  Check again each read it live, every time from a server started for that one read, because a running
  server repeats its first answer. Opening Details again within 30 seconds uses the read just made; nothing is
  ever decided from it. The card takes over the newest list from these reads.
- **One server at a time.** A read and a claim on one computer wait for each other for up to 8 seconds, then
  answer that another one is running. Nothing is sent in that case.
- **One claim.** The dashboard checks the saved login again just before the send and marks the attempt in
  the ledger; a marked attempt is never sent a second time. The agent then reads the list and sends only
  when the entry still has the confirmed count and expiry and is claimable. The request carries the attempt key
  as its one request id. No answer is ever tried again.
- **A computer that sleeps** between the agent's last look and the send can't send late. The agent notes the wall
  clock when the request arrives and looks again directly before the send. Past the request's own time limit, or
  when the clock went back, it sends nothing.
- **Refusals** by Google or by AAC's own checks spend nothing and close the attempt.
- **Never sent.** An attempt without its mark in the ledger never went out. The next check closes it as `not-sent`,
  whatever the count shows.
- **Whose read counts.** The claim locks the account, so any later read of that same account settles it, also under
  another profile name after the account was removed and signed in again. A read of another account never does.
- **How a claim ends.** Google's answer proves nothing by itself. A new server's read decides, and it counts only
  when it began after the send, by the ledger's own order of reads. Until then the attempt is
  `claimed-unconfirmed`, also after a restart of the dashboard, and blocks every other claim on that account.
  Check again reads once more.

| The exact entry in that read | Google accepted the claim | The answer was lost |
| --- | --- | --- |
| One less | `claimed` | `claimed` |
| Two or more less | `claimed` | From three minutes: `already-used` |
| The same count or more | From three minutes: `claimed`, with the count Google still shows | From three minutes: `not-applied`, with the count Google shows |
| Gone | `claimed` | Two separate reads from three minutes on: `already-used`, or `no-credit` when it was first missed after its expiry |

The three minutes run from the send on the dashboard's clock. When that clock went back since, they run from the
first check after it. `already-used` and `no-credit` carry `answerLost`: this click or someone else used the reset, or
nobody can tell. `stillLeft` is the count Google showed. An unreadable or failed read counts for nothing.

### Lost-answer recovery limits

Check again is read-only at the provider and calls `finish` with `Outcome::Ambiguous`
(`crates/aac-status/src/reset.rs:1083-1092`).

When an ambiguous send has no recorded provider success, a later redeeming read
and then an available read that leave the exact credit count unchanged do not
verify, so `finish` keeps `claimed-unconfirmed` with `pending=true`
(`reset.rs:1001-1008,1249-1256`). While those reads keep lacking qualifying proof they
have **no in-product exit**: there is no automatic release from an available
read, and `finish` has no manual-release outcome for unverified `Ambiguous`
(`reset.rs:1003-1008`). Owner-approved manual review is an escalation, not a
product control. Repeating Check again cannot tell
"OpenAI gave the credit back" from "another client used it"
(`reset.rs:1083-1092,1249-1256`). A later fresh same-identity read that shows the
exact credit redeemed can settle in product
(`crates/aac-status/tests/reset_any_usage.rs:566-573`).

The Details UI keeps two local lifetimes, separate from that durable pending lock.
Each local send stores its own proof deadline in `unanswered`
(`web-dashboard/leptos/src/reset_state.rs:400-408`). Only an `ok` account inventory
read started at or after that deadline clears the local unanswered-send obligation:
`take_at` passes the read start time into `observe` only when `inv.status == "ok"`
(`web-dashboard/leptos/src/resets.rs:1292-1299`, `reset_state.rs:455-456`). An
inventory that reports usage unavailable is still accepted as evidence, but it
does not clear the deadline (`resets.rs:1294-1297`). So after a reload with a
server-pending attempt and an unavailable read, Details keeps the unanswered-send
state (`reset_state.rs:530-550`) rather than showing `STILL_UNCONFIRMED`
(`reset_state.rs:578-580`). `read_after_ms` is a different freshness threshold.
The refusal path sets it for a claim-send refusal or `check-again-required` that
has no matching ordered evidence (`resets.rs:1461-1489`, `reset_state.rs:409-411`);
an admitted `ok` read started at or after it clears it (`reset_state.rs:457-459`).
A browser that kept its HTTP response can receive a pending receipt for an
upstream lost reply; that admitted own receipt acknowledges the local send
(`reset_state.rs:500-506`). Details shows `STILL_UNCONFIRMED`
(`reset_state.rs:150-151,578-580`) when it has current, usable evidence of the
pending attempt and no higher-priority state: unanswered-send empty, no own
action, no source failure, and no `read_after_ms` (`reset_state.rs:528-580`).
The native test `a_lost_answer_then_redeeming_then_available_keeps_the_u1_lock`
asserts `pending` and `check-again-required`
(`crates/aac-status/tests/reset_any_usage.rs:639-700`); it does not exercise the
Details projection.

A fresh same-identity Codex read with the exact credit missing settles as `claimed`
if OpenAI answered `reset` or `alreadyRedeemed` for that attempt, in that call or
earlier (`reset.rs:999-1008,1237-1248`; fixture `crates/aac-status/tests/reset.rs:609-626`).
Commit `f6ac26442` and the source comment at `reset.rs:1241-1245` record a 2026-11-16
live observation: OpenAI answered `reset`, the weekly window refilled, and the
credit vanished. A missing row alone leaves the lock only when no provider success
was recorded (`reset.rs:1246-1247`; fixture `tests/reset.rs:628-641`). The open
question is whether a later provider credit-list read omits the credit after an
unanswered consume (`reset.rs:1083-1092,1237-1248`), not the lost consume response
itself; that still needs an authorized trace. This document does not invent that
shape.

`nothingToReset` trusts the provider's explicit terminal answer (`reset.rs:1402-1426`
maps it to `Outcome::Nothing`); no contradictory-read reconciliation is performed,
and no spend is inferred from a contradictory read (`reset.rs:999-1008,1035-1045`;
fixtures `reset_any_usage.rs:255-282`, `tests/reset.rs:966-978`).

An exact-credit proof shows a spend occurred; it does not identify which client
spent it (the same account may be used elsewhere). The receipt still has
`providerSuccess=false` when the only evidence is the decrement
(`reset_any_usage.rs:329-336`). Do not add an acknowledgement the server cannot
prove.

The reset ledger (`crates/aac-status/src/reset*.rs`) owns policy, normalization,
confirmation consumption, limits, durable account serialization and audit.
The Rust dashboard listener admits browser requests and resolves accounts from
the existing registry and manifest. Public balance rows never establish claim
identity. The listener holds the claims file's writer lease and completes an
admitted claim even if the browser disconnects.

The server leaves time for verification and settlement before it starts a send.
Each source read allows for a queue wait, the ticketed identity capture and the
provider read. The HTTP request settles within the browser's 120-second window.
If it reaches the server deadline after a send, the pending attempt remains
available for Check again.

Claude uses the manifest's existing Windows profile and credentials through the
pinned native agent, locally or over SSH. It verifies the same account and
organization through the OAuth profile read. Its private collector seam keeps
credentials inside that host process and rechecks the exact identity and inventory
binding before POST. Mac Keychain logins use the native GUI bridge and remain
subject to the same identity checks.

Codex uses a short-lived `codex app-server` with `CODEX_HOME` set to the exact
saved registry profile. It verifies the saved login, account/read identity and
rate-limit response accountId. Missing account attribution or per-credit IDs
makes the source unavailable. Only the pinned `codexRateLimits` kind is mapped.
A usable, unexpired Codex credit can be claimed at any usage (owner, 2026-11-13):
its target is every window the provider reports, never a promise that one of them
refills. A window the provider says lasts 300 or 10080 minutes is named
`five_hour` or `seven_day`; any other keeps its position name (`primary`,
`secondary`). A Codex read with no windows blocks the credit as
`refill-windows-unconfirmed`. `nothingToReset` spends nothing and settles at once.
Both private provider readers recheck the saved login after their read finishes
and immediately before accepting its snapshot. A changed or removed login makes
the read unavailable. Its observation time belongs to the identity verification
before the usage RPC, so a slow response cannot acquire a newer observation time.
Each native reader captures the saved login identity/hash outside any transaction,
then allocates its read ticket and binds the identity in one SQLite immediate
transaction that opens only after the capture returns. Ticket order follows commit
order across workers and processes, and the transaction commits before provider
I/O. A capture is refused when the route binding's forward-only revision moved
while it ran and the capture's own login differs from the current binding, so an
older read never replaces a newer binding, even one that returned to the original
login (X -> Y -> X). Codex captures `auth.json` locally. Claude's
credential-host helper captures saved credentials without OAuth, then pins its
separate provider read to that account, organization and hash. A failed capture
allocates no ticket and opens no transaction. The bounded helper never holds the
store's write lock, so a stalled capture delays no unrelated writer. One capture
per route account runs at a time across its step and binding record, under a
per-account kernel lease (an empty `reset-capture-<hash>.lock` beside the claims
file): a concurrent capture for the same account is refused as `already-running`
instead of racing the binding, other accounts proceed in parallel, and the kernel
releases a crashed holder's lease; process exit or unwinding rolls back an open
commit transaction.
The private snapshot carries a capture-version marker, decimal sequence and route
hash; provider-returned metadata cannot override them. A captured canonical
identity change updates the route binding in this same transaction, even before
quotas are available. Recovery then returns the captured
account's pending attempts, tokens and history, including obligations through
sibling aliases; it never falls back to the previous account. The identity epoch
also rejects earlier snapshots after a replacement or an X/Y/X transition. Capture
changes no attempt, token or audit ownership. A failed commit prevents provider I/O.
The router never assigns or replaces tickets.
If a changed account's quota read fails, recovery says "Account changed; usage
unavailable" and returns no grant keys. An unavailable read never refreshes the
UI's quota permission, projects a prior in-place success, or shortens a local
unanswered-send obligation. Same-account unavailable recovery retains its own
history and locks. A later successful read restores ordinary current-result
projection; unavailable reads do not automatically retry the provider.

Inventory accepts only a route-bound ticket newer than that route's last accepted
ticket. Older reads and repeated tickets are rejected before any revision, alias,
target or expiry changes, even when the identity is unchanged. Counter issuance
and acceptance survive restart; wall-clock corrections cannot lower or strand the
route's authority. The old timestamp fence is retired on upgrade. Unticketed or
admission-only old in-flight inventories fail closed, while retained targets and attempts stay
readable. A new ticketed read can verify an attempt from before the upgrade.
Ticket metadata is excluded from the confirmation fingerprint: a new read of
unchanged account/grant state still matches its confirmation. The fingerprint binds
the identity, the exact grant (id, kind, the window keys it refills, count, expiry,
availability), the executor, the saved-source binding and the account label. Live
usage percentages are display-only and excluded, so ordinary use while the dialog
is open never refuses a claim; begin still re-checks the exact grant's availability
and expiry and the identity on its own fresh read.

Verification also orders ticketed before/after reads by sequence. Observation
wall times remain display/freshness data, not an identity or verification-order
fence; the existing fresh-sample policy remains. Token/grant expiry and execution
still use the trusted post-lock clock from the execution transaction.
The consume request always includes the exact `creditId` and `idempotencyKey`;
no default or next-credit substitution exists. Protocol evidence is the local
`t3code-ref` generated V2 schema: ConsumeAccountRateLimitResetCreditParams,
RateLimitResetCredit and GetAccountRateLimitsResponse. No HTTPS consume is used.

Private state is `getCcsDir()/account-usage/reset-claims/claims.sqlite` in an
owner-only directory, using SQLite FULL synchronous transactions. The durable
pending reservation and pre-write audit commit before provider I/O. Account
aliases share one reservation by provider/account/organization. A crash or
ambiguous result keeps that reservation, exact selection and idempotency key;
opening another confirmation cannot spend another grant. Check again is the
supported recovery path, with no automatic write retry. Prepare is limited to
6/minute per provider account, sends to 3/minute and 10/hour; provider cooldowns
and 429 holds persist across restarts. An unresolved attempt intentionally
blocks later claims until a fresh read proves the result.

Audit records are append-only, retained forever, with provider/kind, hashed
grant/caller/idempotency identifiers, outcome and before/after counts/windows.
Never copy the database into share exports: it also holds private snapshots.
The history API returns only secret-free audit fields. There are no raw
provider bodies, credentials, cookies, email addresses or raw grant IDs in it.

Offline coverage includes fake Claude endpoint calls, fake Codex app-server
processes, identity/grant drift, caller/device/origin denial, one-shot expiry,
account alias serialization, durable ambiguous recovery, cooldowns, exact
selection and fresh verification. Tests use temporary homes and synthetic
protocol material; they do not invoke real provider refresh or writes.

The Rust integration suite in `crates/aac-status/tests/reset_service.rs`
runs a complete synthetic claim through both the service and the internal
dispatcher. It also checks that service requests cannot supply the ledger path
and that ticketed reads admit only the expected fields.

## Details UI

`web-dashboard/leptos/src/resets.rs` draws the "Resets and balances" fact group: one table row per grant (State /
Refills / Expires) with Use reset only on rows the server marks claimable, used grants grey at the bottom, unknown
kinds in the provider's words with "AAC doesn't know what this refills yet; it can't be used from here". Opening
the dialog calls only `prepare`; it shows prepare's `account.label`, the grant, what it refills, its expiry and
"You have N; this spends one and can't be undone", and counts down the confirmation (ending 10 s early so the
server's fresh read fits inside its 120 s). For a Codex credit it also says what is used now from prepare's
`usage` ("Weekly 60% used, 5-hour 2% used.") and "OpenAI chooses which limits refill. If nothing refills, nothing
is spent." Only "Use this reset" calls the claim route. The result line belongs to
the newest local account action; unresolved server claims provide status, while settled receipts appear in dated history.
The group reads inventory again; current limits come from source readings. For Z.ai, dashboard-owned keys use
the exact pack inventory. Weekly packs start a new seven-day window and clear five-hour usage. The monthly
limit stays as it is. Five-hour packs are read-only until their provider type is known. Remote and discovered
accounts keep the "Use in Z.ai" link. Qwen says its plan has no resets. Paired native bars never call these routes.

Inventory, pending recovery, prepare, claim and check responses carry `evidence`:
`{canonicalAccountKey, revision, latestAttempt, pendingAttempts}`. Revisions and
attempt orders are decimal strings, preserving integer order in JavaScript. The
private store advances a durable logical clock in the same immediate transaction
as account observations and audit mutations. Each response reads its complete
account snapshot in that transaction. Inventory and pending recovery also include
`bindingRevision`, `history` and `pendingAttempt` from that snapshot; the HTTP
adapter does not combine separate native reads. Replaying a settled receipt keeps
its outcome/windows immutable while returning the account's current evidence.

The Details UI applies the highest revision per canonical account. Lower revisions
can add historical receipts/events but cannot change the pending map or the current
server attempt/result. Each local prepare/confirm action also has an increasing
request identity and the server attempt/result it followed. Every accepted action
answer, including a refusal before reservation, becomes that account's current
line. A higher inventory revision with the same old attempt cannot resurrect the
old success. A newer local action or a genuinely newer server attempt/result
supersedes it; delayed older callbacks cannot replace that result or close the
newer dialog. Older receipts say "Older claim" without presenting old percentages
as current limits. These action answers survive navigation and sibling aliases.
They never acknowledge another send or change the server's attempt/token locks.
A saved profile changing accounts binds the view using its ordered binding revision
and explicitly reports the change. Each account retains its own state and history.

Before transport starts, each local claim creates a separate unanswered-send
obligation. An accepted receipt for that request acknowledges only that obligation.
A lost or malformed answer stays blocked until an accepted inventory/recovery read
starts after the full 120-second send interval. Observing or settling another
attempt cannot shorten that interval. A refusal proving no provider send cancels
only its originating obligation and requires a fresh account snapshot. Responses
without valid ordering metadata cannot enable another claim. Read-only checks do
not acknowledge local sends.

Opening reset details always re-reads inventory. Use reset performs another current
server read before prepare; a cached observation alone cannot open a confirmation.
The private inventory is read even if the public usage reading has no reset rows.
Claude uses the saved Windows OAuth identity and prefers that profile's existing
web session for inventory, verifying its account, email and organization before
reading grants. A web/OAuth account, email or organization mismatch fails closed
as `identity-unconfirmed`: public rows remain list-only, even if OAuth inventory
would work. A missing or unavailable web session can still use the OAuth fallback.
Normal usage collection retains its verified saved-cookie fallback when Desktop
last selected another organization; reset reads and claims fail closed instead.
Cookies and tokens stay on Windows; exact-grant confirmation and the
OAuth claim transport are unchanged. A throttled inventory stays unavailable and
shows a rate-limit explanation, including when no public reset rows are present.
When reset reads fall back to a Windows Claude Code login, an unpinned capture
requires one eligible account and organization for the email. AAC explains
when there is no matching Claude Code login or when several distinct logins
match. A pinned read or claim selects the login matching its target and
verifies the identity with Claude before use.
When Claude answers `cedar_ember.eligible: false`, AAC maps its allowlisted
`ineligible_reason` (`surface`, `cli_version`, `config_off`, `tier`, `seat`,
`mobile`, `tenure`, `other_experiment`, or `other` for anything else) to
`reset-ineligible-*` so Details names why resets are unavailable instead of
collapsing to a bare `stale-inventory`.
Reset verification uses the same normalized usage windows as the dashboard.
The provider's legacy Fable reset bucket is matched only to the exact unscoped
Fable quota. A full or Fable grant can be used when some refill limits are
unavailable. Both need a positive overall weekly reading before Use reset
appears. A weekly grant also needs positive weekly usage. If Claude reports Fable
usage at 0%, there is no Fable usage to reset. AAC checks these conditions again
on the fresh reading immediately before reserving the claim.

A web inventory read still requires an eligible saved OAuth token and a successful
OAuth account/organization check. The private Windows process retains that token;
the read response never contains it. Claiming repeats those checks, verifies the
web session against the same account and organization, and uses the OAuth Bearer
token for the exact selected reset. A cookie-only session cannot enable Use reset.
OAuth usage throttling does not establish whether the separate claim endpoint is
throttled. A claim rejection respects the provider's delay; a lost send response
remains unconfirmed.

Claude's internal `not-sent` outcome is proof that the helper never reached its
provider opener, or that manifest/script setup failed before host dispatch. Native
settlement records that outcome, releases that reservation, and the page says
"AAC did not send this reset." Exceptions after the opener or a lost host response
retain the existing unconfirmed lock. No-send proof cannot erase earlier provider
success for the same attempt or acknowledge another page's unanswered send.

A native refusal includes its current recovery `evidence` when storage can be read;
otherwise it includes null. The same revision rules apply to these snapshots.
Only an explicit `sent: false` acknowledges a no-send refusal. An unreadable or
missing sent field leaves the full unanswered-send obligation open. Unversioned
recovery-required errors additionally require a read started after the error was
received; neither a delayed earlier read nor a check receipt can retire that local
read obligation.

Outstanding prepare confirmations are durable canonical-account obligations too.
Every ordered `evidence` snapshot includes `claimTokens: {untilMs, tokenKeys}`:
`untilMs` is the latest execution-time expiry of an unconsumed token, or null;
`tokenKeys` contains only opaque hashes, never usable confirmation secrets.
Prepare commits this record with the confirmation. Begin consumes it and reserves
the attempt in one transaction; even invalid confirmations are burned durably.
Expiry removes the record and advances the account revision using the server
clock. Upgrade recovers issued tokens from their original immutable targets.

A fresh page, tab or device blocks Use reset while any token remains and says
that a claim from this or another page may still arrive, with its expiry time.
Check again reads server evidence; a client clock alone cannot lift the block.
The originating dialog may consume its own sole token, identified by prepare's
`confirmationKey`. Other outstanding tokens block that dialog as well. The local
unanswered-send interval remains independent: another client's settlement or a
server token expiry cannot acknowledge that local transport prematurely.


Only one unconsumed, unexpired confirmation may be issued per canonical account.
Prepare checks this inside its immediate transaction, including across sibling
aliases and devices, and refuses with `claim-token-outstanding` if one exists.
The originating token may still reach begin. Legacy multiple-token records remain
visible and independently expire or burn; they never authorize another prepare.

Execution samples the trusted server clock **after** acquiring its immediate
transaction, including waits during open/migration and during begin itself.
Pruning, token validation, fingerprint checks, limits and reservation all use that
sample. Pending recovery follows the same clock rule; a queued request timestamp
cannot extend or prematurely expire a token. Direct Store tests retain explicit
injectable clocks; the production ABI always selects the trusted wall clock.

Prepare, begin and settlement notify signed-in dashboard browser sockets through
the existing `/ws` server with a data-free `reset-claims-changed` hint and opaque event id. Paired
devices and anonymous sockets receive none. Pages also publish same-origin hints
through BroadcastChannel and storage events. Server hints are relayed to browser
peers, and event ids suppress duplicate WebSocket/channel/storage deliveries. The reset view invalidates its cache
and blocks both new Use actions and an open confirmation until a read in the
current invalidation generation arrives. A delayed read from an earlier generation
cannot discharge that requirement, even when millisecond timestamps are equal.
Revisions still govern attempt/token/result state, independently of that local
freshness fence and the unanswered-send interval. Reads overtaken by another hint
or newer response are repeated; prepares and provider writes are never retried.
Focus, visible-again, online and socket reconnection also invalidate and re-read.
Socket/listener ownership ends with the signed-in view. Hints authorize nothing;
server exclusion and transaction-time validation protect even a missed hint or
a delayed pre-prepare response on an already-open page.

### Receipt provenance and current limits

Only current source readings supply current limits and percentages. A local claim
answer can say "Reset applied and confirmed", but never treats receipt windows as
current usage. Durable settled receipts loaded by a fresh page, sibling alias,
navigation, hint or recovery do not become current action answers. They remain in
canonical account history with the audit's time. The history summary says "Last
claim at ..." and uses the same recorded timestamp as the dated table; cached
history survives navigation and unavailable quota reads. No server-side refusal
persistence is needed to keep this framing honest.

A local action's server attempt/result frontier is captured once at action start.
Responses can update account recovery evidence under the existing revision rules,
but never assign that evidence back to the action's frontier. An old refusal is
current only while its original frontier still matches. A newer pending or
confirmed attempt takes precedence even if that newer state arrives inside the
old refusal body. Provenance for a completed local claim is its own attempt key;
read-only checks and unrelated receipts cannot manufacture that provenance.
