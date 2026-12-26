# Analytics tool and computer vocabulary

`config/tables/tools.json` owns the wire tool names and the experiment-discovery
subset; `crates/aac-providers/build.rs` generates the typed constants and
`crates/aac-providers/tests/drift.rs` fails when a consumer keeps its own list. A
new tool must have a worker payload in `native/aac-usage`: the mapped request union
enforces that at compile time. `jsonl` and `experiment-roots` are explicit collection work, not tools;
retired `droid` is not added to the tool list. Source display ordering and saved
folder formats keep their existing values, including `claude-code` in saved
folder preferences.

Computers remain in `config/tables/hosts.json`.
`DashboardPlatform` aliases its `HelperPlatform`, and `helper_platform(host)`
derives the persisted platform from each computer's OS. Linux hosts retain
`ubuntu`; Mac and Windows retain `mac` and `windows`. No API, DTO or saved-file
value changes. `sourceComputer` resolves the host of existing saved sources.

This is U4 only. Collector/service splitting (U2/U5) and failover restructuring
(U7) are cancelled by the 2026-11-13 decision.

## What discovery does not look at

The scanner reads the computer it runs on, from that computer's own environment:

- **A Windows computer does not read WSL distro homes.** Logs written by tools
  running inside WSL live in the distro's home, which the Windows scan never
  visits. Scan the distro as its own computer, or add its `\\wsl$` path as an
  extra root for that tool.
- **Environment variables are the scan's own.** A tool home set only in an
  interactive shell profile is not found; a non-interactive ssh session or the
  service's environment is what the scanner sees. `XDG_DATA_HOME`,
  `XDG_CONFIG_HOME`, `CODEX_HOME`, `CLAUDE_CONFIG_DIR` and each tool's own
  variable are honored from there.
- **T3's settings are read from `~/.t3/userdata/settings.json` only**, and
  `~/PM-Experiments` is a fixed experiment-folder name.
- **Windows app data is `%APPDATA%` for the tools whose documents live there**
  (Claude, Codex, Cursor, Windsurf). `%LOCALAPPDATA%` is searched beside
  `%APPDATA%` for the data homes that use it: Devin and Muse usage reads, and
  OpenCode and Kiro CLI presence discovery. It is not a generic fallback for
  the Claude, Codex, Cursor or Windsurf application folders.
- **Bounds are disclosed, never silent.** A home with more than 512 children
  is searched to 512 and the cut is reported (`discoveryTruncated`); one scan
  notes at most 20,000 files and a file left by that cap is reported partial,
  never confirmed; a tool accepts at most 16 extra roots and the overflow is
  named. A read cut by the deadline resumes at the last complete line on the
  next scan; a log with a prefix that cannot be skipped in one call is read on
  from where it stopped, however many scans that takes.

Native scanner coverage includes every existing Analytics tool on the dashboard
computer as well as remote computers. Each local collector remains active until
the scanner completes that tool's first read; binary failure or excess roots
returns ownership to the collector. This preserves totals during takeover.

A completed read is distinct from current usage coverage. Activity is dated only
by entries that carry usage: the newest measured event clock across the kind's
files. A log file, SQLite database or Cursor chat store written or touched
without a usage entry, a tool install or update, a login/token rewrite and a T3
provider-thread record are installation or metadata signals, never activity
dates, so they never make a source look stale. A source with no measured usage
reports no activity date honestly (no usage, not stale). Activity more than one
five-minute scan cycle newer than measured data still produces a `stale` source
with both dates when a caller supplies such evidence; the native scanner itself
keeps both clocks at the newest usage event. Activity is not converted into
tokens or cost. Coverage completeness comes from the usage read itself:

- A partial read, unreadable logs or folders, or a bounded Cursor chat listing
  leaves current coverage unverified.
- A usage-shaped OMP record the reader cannot decode (a torn append, a usage
  envelope with unusable numbers) flags that file's print; the measured date
  stands, the source reports unverified coverage, and the flag is carried
  through unchanged rescans and cleared by a verified read. Header-only probes
  and ordinary metadata records stay clean.
- A write-ahead log the SQLite open could not see (`walUnread`) makes every
  reader that emits the flag unverified on that scan, not merely annotated. A
  database whose last print said `walUnread` is read again even when its bytes
  are unchanged, so a log that became readable is counted.
- Antigravity's untimed step falls back to the database's file time for its
  numeric aggregation only. That estimate never enters the measured freshness
  clock; the numbers are counted and the missing event date is disclosed.

Old fingerprints are read once to establish their measured clocks.

Installed agents and the standalone scanner keep a private discovery index in
`CCS_HOME/analytics-scan-index-v1` (default `~/.ccs/analytics-scan-index-v1`).
It saves directory listings and the unfinished optional experiment walk between
pulls, so a bounded walk continues beyond its first page. Changed directories
are listed again; build/dependency trees (`target`, `node_modules`, `.git`) stay
excluded. Log contents and credentials are never stored in this index. Reader
fingerprints still own usage cursors, append checks and replacement detection.
An incomplete optional walk remains disclosed as `optionalSearchLimited`;
known unread roots and permission failures retain their partial states. An
unavailable, busy or corrupt index falls back to discovery without inventing
coverage. The index is capped at 16 MiB; oversized listings remain usable for
the current call but are not saved. Pinned agents must be rebuilt for rollout.

Old log folders are sealed once every log in them is settled. A settled log is
one whose every measured hour is already in the store (`settledBefore`), and a
folder is sealed only when its whole listing was settled logs and nothing else
was in it. The seal records the folder's own stamp (device, inode, modification
time and size) beside its log names in
`CCS_HOME/analytics-sealed-folders-v1` (default
`~/.ccs/analytics-sealed-folders-v1`). The next scan stats that folder instead of
listing it and stat'ing every entry, and touches no file inside it; one
confirmation slot (ten minutes) later it verifies each named log once, so a
log that grew after its hours settled is read exactly as a settled file's own
confirmation reads it. Any change to the folder - a new log, a removal, a
replaced folder - moves the stamp and lists it again, and a seal whose logs are
no longer settled is dropped. The index is capped at 20,000 folders, 120,000
log names and 8 MiB, it is written only when a seal changed, and it stores no
log contents, credentials or reader cursors. Without it (a one-off scan, or an
unavailable cache folder) every folder is listed as before. Pinned agents must
be rebuilt for rollout.

A source's measured numbers can stand while its coverage does not. A
usage-shaped record the reader could not decode is named on the file's
fingerprint (`unreadUsage`): the tokens already measured stay, the source reports
`unknown`, and the page says its tokens are not counted until a later scan reads
it. A number the reader could only date from a file time (Antigravity's untimed
step) stays counted, and only logged event times enter the measured clock; the
source carries `estimatedClock` and the page says those dates are not usage
dates. Both disclosures survive unchanged rescans until a verified read clears
them.

Cursor SDK run stores remain under `.cursor/projects/*/sdk-agent-store/*/index.db`
on all operating systems. Current CLI chat roots include `.cursor/chats`,
`$XDG_CONFIG_HOME/cursor/chats` (default `.config/cursor/chats`) and the native
application-data `cursor/chats` directory. Their blobs/meta schema exposes no
numeric usage columns: discovery reports the files and activity, with their
usage unmeasured. SDK stores retain their measured model and token totals; cost
is absent from the observed SDK usage schema and is not invented.

Desktop app installation is reported separately for Claude desktop, Codex app,
Cursor IDE and Windsurf. Presence does not establish that their logs expose
usage or an account identity. Quota burn, shared tool totals and process/T3
activity cannot prove per-account token attribution.

zcode requests use SQLite `mode=ro`, including committed WAL records, instead of
forcing `immutable=1` and silently reading an older checkpoint. No database or
WAL write queries are issued. SQLite may maintain its shared-memory index, as
in the existing local reader. An explicit immutable scanner request remains
supported and reports its unread WAL; fingerprints distinguish that read from
a later WAL-visible read so unchanged file sizes do not suppress the upgrade.

## Mistral Vibe sessions

Vibe keeps one folder per session under `<vibe home>/logs/session/<bucket>/<id>/`
(`$VIBE_HOME`, else `~/.vibe`; the `unified` bucket is the one Vibe writes today,
and any bucket holding a `journal` folder is read too). The recovery journal's
`core_input` records carry the answered call's usage (`input_tokens`,
`output_tokens`, `cached_input_tokens`, `cache_write_tokens`) beside
`determinism.time_unix_ms`, so each call is counted once, at the instant its
result was fed back. The journal writes the same call again as an `action_result`
(no time) and again in a `projection_delta`; neither is counted. `input_tokens`
includes the cached ones, so a cache read is netted out of the input and counted
as a cache read.

A session's model is its `meta.json` (`config.active_model`, else
`config.model_name`), reported as Vibe writes it (`deepseek-v4-1-flash-1017`,
`mistral-large-4-0`, `zai-glm-5-3`). Rows are reported under `mistral`: a Vibe
session spends Mistral's API, which is also the provider whose models.dev rates
price it, so the cost is the listed rate for the reported model as for every
other tool, and a model with no listed rate is "not logged", never zero. A
session without a readable `meta.json` is left unread rather than attributed to
a guessed model, and a session that switched models mid-way is attributed to the
model its `meta.json` names.

## Devin CLI sessions

Devin keeps its sessions in one SQLite file, `<XDG data home>/devin/cli/sessions.db`
(`$XDG_DATA_HOME`, else `~/.local/share`; on Windows the `devin` folder under the
data homes discovery reads). Each assistant reply in `message_nodes` carries its
usage under `metadata.metrics` (`input_tokens`, `output_tokens`,
`cache_read_tokens`, `cache_creation_tokens`) and its model under
`metadata.generation_model`. A reply written more than once is counted once. A
reply whose input count is missing (JSON null) is not counted as zero: it is an
unreadable record, the source says how many, and its tokens stay out of the
totals.

Devin is an Analytics tool (`analyticsTools` and `activitySources`), so its hours
count in the totals, the model list and the day chart on every computer. Its
rows carry no route and Devin is not a dashboard provider, so `toolProviders`
has no entry for it and the rows are reported under Other, as any usage no
provider claims. Its models (`swe-2-1-max`, `swe-2-1-high`) are the table's
`swe-2-1` row, so their cost is a listed rate: $0.50 per million input, $2.50
output and $0.05 cache read through the end of January 30, 2027 Pacific time,
and $2.00 / $10.00 / $0.20 from January 31, 2027 on. A model with no listed rate
is "not logged", never zero and never a guessed price; totals that include one
say partial.

A price that changed is chosen by the hour, not by the reading. An hour with no
cost the tool logged itself costs the listed rate that held at the hour its
tokens belong to, and a record filed later costs what it would have cost on its
own day. A cost the tool logged stays exactly as logged. So a month that spans a
change is right on both sides of it. A session that ran over a change is counted
the same way, hour by hour: its turns before the change at the old price, its
turns after at the new one. While the session is still in use it keeps its cost,
even when the hours it began with are older than the 31 days the page reads
again. Three models carry a dated price: Gemini 4 Argon from December 1, 2026,
Gemini 3.8 Flash from January 1, 2027, and `swe-2-1` from January 31, 2027. They
read the same way in filing, reimport, backfill and the hours the page prices
itself. A model whose usage met two prices shows the price of its later hour
beside the cost it explains. It names the day the price changed whenever that day
falls between its first and its last hour, it says that other usage of the model
has other prices, it says when part of its usage has no listed price, and it says
whether that part's cost was logged with the usage or is not logged at all.

A dashboard from before Devin was an Analytics tool reads the same store: the
Devin hours stay there and are only left out of its totals again.
