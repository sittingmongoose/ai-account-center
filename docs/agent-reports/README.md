# Agent reports: schemas and examples

JSON Schemas (draft 2020-12) for agent-reports v1: thread,
tasks, card, answer, run, status. `schemas/` holds the six schemas;
`examples/` holds one valid and two invalid examples per kind.

The same six schema files are published on the share at
/mnt/Cursor/agent-reports/v1/schemas/ for writers and readers.

The format is kept in [FORMAT.md](FORMAT.md), including the additive run@1
correction revision and the exact CLI contract for tools-lead. The share copy
is published with the matching reader release.

Timestamps carry `"format": "date-time"` beside their pattern. A 2020-12
validator treats `format` as an annotation, so the pattern stays the hard
check of shape, and AAC (and agent-report, by the same rule) also requires a
real calendar moment: a real month and day with leap years counted, hour
00-23, minute and second 00-59 (no leap second, no 24:00), and an offset
within +-14:00. `2026-02-30T10:00:00Z` is refused, not read as March 2.

Optional Status v2 fields are additive on thread, tasks and status reports:
`title`, `now`, `next`, `stages`, `deliverables` (including versions and media),
`progress`, and `readmeQuestions`. Blockers retain `short`, `since`, `until`
and `card`; task items may carry `note`. The pinned composer retains the new
report data under `updates[].reported` for the forthcoming view; existing
rendered fields continue to use the v1 projection. Card-level media is retained
by the card reader too. This does not scan deliverable files for headings yet.

An unknown task state keeps the board and marks only that task row. A malformed
JSON document still uses the reader's last good copy. Review finding severity
counts may be null (unrated); null must never be displayed as zero. The current
Scoreboard does not draw those severity counts.

The schema files are publication templates. AAC fills machine enums and writer ID
patterns from `web-dashboard/public/computers.json` before publishing them; the
Rust readers enforce that same fixed computer allowlist (`config/tables/hosts.json`).

Run bounds (2026-11-13). A run's `task.id` is an opaque handle of at most 512
characters (T3 delegated-task handles run to about 272), an evidence label is at
most 300, and a run's local id (after `<writer>--`) is at most 128, so the whole
id is at most 194 and fits `review.of`. The reader keeps each exactly as written,
never cut to fit, and `run.json` publishes the same numbers as `maxLength`. A
refused id says which rule it broke: the writer prefix, the length or the grammar.
Card local ids keep their 64-character bound.

Run corrections (2026-11-15): optional `corrects` replaces an earlier same-writer run
in full; `void: { "reason": "..." }` with `corrects` retracts a duplicate. Always use
a new id/file. Correct wrong review targets or hook metadata; void only work that
should not count. Readers resolve complete chains before filters and retarget
reviews. Deploy the correction-aware readers before enabling these CLI writes.
The CLI belongs to tools-lead; this repo publishes its contract, not its code.
