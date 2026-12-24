# AI account usage for agents

The AI Account Center dashboard writes the quota left on every AI account it tracks into this
folder after each refresh (every minute by default). Any agent on any computer that can read the
folder can use it: no key, no network route, nothing to install. AI Account Center keeps every file
here current; edits are overwritten.

Run the portable reader from this folder: `python3 <this folder>/aac-usage` on Linux and macOS,
`<this folder>\aac-usage.cmd` on Windows (Python 3). Computers with the native AI Account Center
CLI on PATH can use `aac-usage-native` (`aac-usage-native.cmd`), which calls
`ai-account-center usage`. `locations.json` lists where each computer finds this
folder, as the dashboard's owner set it, and `aac-usage rules` includes them.

## Files

- `usage.json`: every account and its current reading. `generatedAt` is when the dashboard wrote it;
  past `staleAfterSeconds` the dashboard has stopped updating it.
- `usage.md`: the same reading in plain words.
- `history.json`: the measured readings of every window over the last 7 days (every changed reading
  in the last hour, 5-minute steps to a day, hourly beyond), each point
  `[time, used %, remaining, reset time]`. Never compute a rate across points whose reset times
  differ; the `burn` values in `usage.json` already respect resets.
- `locations.json`: where each group of computers finds this folder (`where`, `path`), from
  `usage-snapshot set <folder> --location "<where>=<path>"`; empty when none were given.
- `aac-usage`, `aac-usage.cmd`: the reader below.
- `computers.json`: the package-owned computer labels, copied from the shared registry.
- `claude-signins.json`, `claude-signins.md`: when each Claude Code sign-in on each computer ends,
  how its automatic renewal went and anything only a person can do (a CAPTCHA), written by the
  server's Rust renewal job after each run. `staleAfterSeconds` old means the job stopped.
- `machines.json`, `machines.md`: CPU busy %, cores, load, free and total memory, the main
  disk and graphics cards on every computer, read about every minute whether or not anyone has the dashboard open.
  Each machine, and each of its CPU, memory and disk readings, has `readAt` and `stale` (read
  more than `staleAfterSeconds` ago); a reading kept from an earlier pass after a failed read
  keeps its own older `readAt`, and the read problem is listed. A stale number is old, not
  current. The disk is the one holding the home folder on Linux and on the dashboard's own
  computer, the data volume on a Mac and the system drive on Windows; no path is published.
  `gpus` lists every NVIDIA graphics card with `name`, `busyPercent`, `memoryFreeBytes`,
  `memoryTotalBytes`, `temperatureC` and its own `readAt` and `stale`; a value the card does not
  report is `null`. An empty list means the computer has no such card, and `gpus: null` means it
  gave no reading, as on a computer without NVIDIA's `nvidia-smi`.

## Which account is which

Each account lists its provider, `label` (its name on the dashboard), `email` (the signed-in
provider account), `profile` (AI Account Center's saved profile name, such as `gmail`), `id` (stable
across snapshots), `host` (the computer the quota reading came from; for Claude it can differ from
`platform`, the computer its desktop app opens on), `plan` and `active` (the account that
provider currently uses there). Match your own login by email; T3 names provider instances after
their account email. Tokens, credentials, file paths and raw provider answers are never written here.

## Readings and pace

`status: "ok"` means the last provider read succeeded and is still within its
refresh interval. Serving that successful sample between scheduled reads does
not make it cached and does not change `sampledAt`. `status: "cached"` means an
earlier verified sample was retained after a failed or skipped read. Its age
always comes from the real sample time, never the feed's `generatedAt`.

Version 1 snapshots may include the optional `cacheReason` on a cached account:
`read_failed`, `rate_limited`, `refresh_pending`, `source_changed`, or
`outcome_unknown`. These are fixed safe codes, never provider response text.
The reader and `usage.md` explain the cause alongside the sample age. Older
snapshots without the field say the previous read outcome was not recorded.
Existing fields and version stay compatible with older agent readers.

When Claude reports rate-limit resets ineligible (`cedar_ember.eligible: false`),
version 1 snapshots may include the optional `resetIneligibleReason` on that
Claude account with an allowlisted word (`surface`, `cli_version`, `config_off`,
`tier`, `seat`, `mobile`, `tenure`, `other_experiment`, or `other`). No resets
are invented, and both `aac-usage` and `usage.md` print why resets were
unavailable.

Version 1 snapshots may include the optional `listUnreadable: true` on an account
when the list that names that provider's accounts could not be read. The account
keeps its own reading time; accounts shown may come from the last list that could
be read, and the provider's accounts may be missing. No message, file path or
file name is published. Both `aac-usage` and `usage.md` print that the account
list could not be read, and older readers ignore the field.


Each window carries the provider's own `usedPercent`/`remainingPercent`, amounts (`used`, `limit`,
`remaining`, `unit`) and `resetAt`. A missing number was not reported, not zero. `resetPassed: true`
means the reset time has passed since the reading; a new reading is pending.

`burn` measures percentage points used per hour since the window last reset: `last5Minutes`,
`last15Minutes`, `lastHour`, `last6Hours`, `last24Hours`. `pace` is the shortest span with enough
readings (two readings at least 2 minutes apart for 5 minutes) and, under an hour, a move of at
least 2 points, so a burst shows within a few minutes while a single rounding step does not (a
short-span rate can be set while `pace` comes from a longer span). `projectedFullAt` is when the
window reaches 100% at that pace and `runsOutBeforeReset` says whether that comes first. A rate
needs real readings in the same reset period; nothing is extrapolated across a reset.

## Reader

```
aac-usage                        every account: identity, each window, reset, pace, run-out
aac-usage --provider codex       codex, claude, antigravity, muse, cursor, kimi, qwen, zai, opencode
aac-usage --account gmail        accounts whose label, email or profile contains the text
aac-usage --json                 usage.json after the same filters
aac-usage history --provider claude --hours 6
aac-usage signins [--account me]  when each Claude Code sign-in ends and how its renewal went
aac-usage machines [--machine mac]  CPU, memory, disk and graphics cards on every computer, read every minute
aac-usage rules | install-rules  the agent rules block, or write it into this computer's rules files (files managed by an agent core are left as they are)
```

Every view starts with a `NEEDS YOU (Claude sign-in): ...` line when the renewal runner is waiting
for a person; pass that on to them. The reader only reads these files. Switching accounts, sign-in and refreshes stay in the AI Account
Center dashboard. On the dashboard computer, `ai-account-center dashboard usage-snapshot status`
shows where it writes.
