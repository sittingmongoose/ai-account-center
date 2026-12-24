# Agent usage snapshot

Coding agents on every computer (in T3 or not) can see how much quota each AI account has left, how
fast it is being used and when it resets. The dashboard writes its own readings into a shared
folder after every refresh; agents read the files. There is no key, no network route and no client
library: any agent that can read the network share can read the snapshot.

The publisher is in `crates/aac-snapshot/`. The reader and folder guide live in
`scripts/agent-usage/`.

## Native offline reader

`aac-snapshot` also provides the native `aac-usage` executable:

```sh
cargo build --locked -p aac-snapshot --bin aac-usage
./target/debug/aac-usage --dir /path/to/snapshot
./target/debug/aac-usage history --dir /path/to/snapshot --provider codex --hours 24
./target/debug/aac-usage signins --dir /path/to/snapshot
```

The reader supports provider aliases, account filters, hidden accounts (`--all`), JSON,
history window filters, `rules`, and `install-rules`. Directory precedence is `--dir`,
`AAC_USAGE_DIR`, then `usage.json` beside the executable. It reads only published files;
it does not refresh providers. Its text and JSON remove burn paces when the reading is
stale or predates a reset that has passed. Rules installation is explicit and preserves
existing line endings and hard links.

The publisher distributes POSIX and Windows launchers that call `ai-account-center usage`.
Each consumer needs the installed native CLI on PATH. The standalone reader binary is also
available for direct use. After updating all consumers, run the published `aac-usage install-rules`
to replace older managed instructions that invoked the reader through Python. The retained
Python reader is an offline test oracle and is no longer published.

## Snapshot configuration

The existing folder is saved in `~/.ccs/agent-usage-snapshot.json` (0600).
The dashboard reads it after each refresh. Saved mount locations appear in
`locations.json` and in the rules block printed by `aac-usage rules`.
Run `ai-account-center dashboard usage-snapshot status` to view the destination.
Use `set <folder> [--location <where>=<path>]` under `dashboard usage-snapshot`
to configure it, and `off` to stop publishing.

## What it writes

After each analytics sample (the dashboard refresh interval, one minute by default), from the
readings that sample just recorded:

- `usage.json`: every account with its identity (`id`, provider, `label`, `email`, AAC `profile`,
  `source`, `host`, `plan`, `active`, `hidden`), status and sample age, and each window's reading
  with its `burn` (percentage points per hour over the last 5 and 15 minutes, 1, 6 and 24 hours,
  the `pace` used for the projection, `projectedFullAt` and `runsOutBeforeReset`; a 7- or 30-day
  span the readings watched with no change adds `last7DaysState`/`last30DaysState: "watched"`, because
  a quiet span is neither a zero nor unknown;
- `usage.md`: the same in plain words;
- `history.json`: the measured readings of every window over the last 7 days;
- `locations.json`: the saved locations, rewritten only when they change.

The server's Rust renewal job writes `claude-signins.json` and `claude-signins.md` into the same
folder after each run. The dashboard reads that file (allowlisted fields only,
`crates/aac-snapshot/src/renewal.rs`) into the dashboard response as `claudeSignIns`, into the
`signIn` rows of `usage.json` and into a `signInRenewal` summary: last run, stale and `needsYou`.
`usage.md` names anything only a person can do at the top of its sign-in section.

Of the three data files `usage.json` is written last, so its `generatedAt` says that sample's
`history.json` and `usage.md` are in place. `locations.json` follows when the locations changed; a
failed write of it never fails the sample and is retried at the next one.
Readers treat a snapshot older than `staleAfterSeconds` (three refreshes, at least 5 minutes) as
stale. On the first write after a dashboard start, the dashboard also copies the packaged reader
and guide into the folder when their bytes differ, so the reader always matches the format, and
the renewal runner into its `claude-signin/` subfolder, from which the installed runner updates
itself.

## Readings, pace and privacy

The snapshot never starts a provider read: it publishes what the dashboard's own refresh read.
Every account and window field is copied from an allowlist (`crates/aac-snapshot/src/projection.rs`): messages,
file paths, raw provider answers, credentials and tokens never reach the folder. A missing
percentage, amount or reset stays missing.

When a provider's account list could not be read, its accounts carry the additive field
`listUnreadable: true` and keep their own reading times. Accounts shown may come from the last
list that could be read, or the provider's accounts may be missing; no list message, location or
file name is published. `aac-usage` and `usage.md` print that the account list could not be read.
Older readers ignore the field.

Pace comes from the quota history (every changed reading of the last hour, 5-minute buckets to a
day, hourly beyond) plus the one-minute readings the dashboard saw in the last hour, kept in
memory, so a burst is measured within a few minutes. A rate needs two real readings of the same
window in the same reset period. A reset-sized fall in use or a moved reset time starts a new
period, even when intervening readings omit the reset time. `pace` is the shortest span with
enough readings.

One write runs at a time. On a hard network mount, if the file server stalls, one write waits and
later samples are skipped; the dashboard itself is never blocked. A failed write is
logged once per folder (`agent_usage_snapshot.write_failed`).

## Telling agents about it

`aac-usage install-rules` writes a short managed block (`<!-- aac-usage rules: start ... -->`) into
every agent rules file on that computer: `~/.claude/CLAUDE.md`, `~/.codex/AGENTS.md`,
`~/.omp/agent/AGENTS.md`, `~/.gemini/GEMINI.md`,
`~/.claude-t3/CLAUDE.md` and the T3 account files that exist (`~/.claude-t3/*/CLAUDE.md`,
`~/.codex-t3/AGENTS.override.md`, `~/.codex-t3/*/AGENTS.override.md`). It rewrites the block in
place, so hard-linked files stay linked. Files containing an agent core (`<!-- agent-core:`)
report `managed` and are left alone; a link to another target in the same run reports `linked`
and is not written through; any other linked path or extra hard link is refused with an error
naming the path. Cursor keeps user rules in its settings:
`aac-usage rules` prints the block to paste there.
