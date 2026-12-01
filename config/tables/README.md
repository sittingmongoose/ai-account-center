# config/tables — the canonical tables and their carried copies

One table per list, per language. Rust generates typed constants from these files
(`crates/aac-providers/build.rs`, checked by `crates/aac-providers/tests/drift.rs`);
the page JS, the Python helpers and the native bars still carry hand literals, pinned by
`tests/spec/tables.test.ts` against its projection of the table, so a one-sided edit of
either side fails.

| Table | Owns |
| --- | --- |
| `providers.json` | Provider ids, labels, dashboard/card/key-store/quota flags, Analytics order and whose windows name themselves (`shortWindows`), page registry rows, failover kinds, plan Retry-After policy |
| `tools.json` | Analytics tools, scanner-only kinds, usage-log tools and field mapping |
| `hosts.json` | The frozen legacy storage allowlist |
| `antigravity-columns.json` | Antigravity pool keys, services, full and short labels, plan-reason subsets (`thirdParty`, `weeklyOnly`) |

## Carried lists: owner and retirement criterion

A carried list is a hand literal kept because its runtime cannot read these
files (the browser page, the native bars) or because its module has not been
migrated yet. Each is pinned by `tests/spec/tables.test.ts` (and the bars' own
check programs); the pin is the drift alarm until the retirement criterion is
met. Words and their order belong to the table, never to the copy.

| Carried list | Owner | Retirement criterion |
| --- | --- | --- |
| `antigravity-data.mjs` `ANTIGRAVITY_LABELS` and plan-reason subsets | Dashboard page (Antigravity view) | The page build (`scripts/build-ui.js`) emits a table module the page imports; the literals are then generated, not carried |
| Home and Details providers and captions in `aac-views`, Accounts providers in the page crate, and `time-format.mjs` zone constants | Dashboard page (view model) | Same page-build emission; the zone constants stay pinned against `crates/aac-http/src/zone_facts.rs` while both engines exist |
| `TrayModel.swift` `antigravityKeys`, `antigravityLabel` | Mac bar | The bar package script generates Swift from the table; until then `CCSBarCheck` and the drift test pin the CLI subset |
| `MainWindow.xaml.cs` `AntigravityKeys` | Windows bar | The bar build generates C# from the table; until then `Checks.cs` and the drift test pin the CLI subset |
| Page provider lists (the Rust accounts controller/view in `leptos/src/accounts/`) | Dashboard runtime | Same page-build emission as the view model (the Rust lists are pinned by `tests/spec/tables.test.ts`) |

The Analytics page's provider, tool and source lists are **not** carried: the served view
(`crates/aac-views/src/analytics_usage.rs`) derives them from `aac-providers`
(`analytics_provider_table()`, `activity_tools()`, `analytics.shortWindows`), and
`crates/aac-providers/tests/drift.rs` fails a workspace crate that spells three or more of
those words in a list of its own.

## Zone facts

`time-format.mjs` `homeZoneFacts` is the JS producer (the page's own `Intl`; the
server checks every Home word against it). `crates/aac-http/src/zone_facts.rs`
is the Rust producer for the native routes (chrono-tz IANA rules). The former
TS server copy (`src/web-server/views/home-zone.ts`) is deleted; its only
consumer (`tests/spec/bridge-measure.mjs`) reads the page producer. The window
constants (`HOME_ZONE_DAYS`, `ZONE_DAY`, `ZONE_STEP`) are pinned equal across
the two producers by the drift test; behavior parity is the Home spec corpus
(`crates/aac-views/tests/home_spec.rs`, `web-dashboard/tests/home-view-spec.test.mjs`).
Analytics reuses the same producer over a wider window (`analyticsZoneFacts`,
`ANALYTICS_ZONE_DAYS`: ten years back, so its calendar can reach the oldest stored day); the
composer declines (`analytics_view_unavailable`) rather than write a day word outside the offsets
it was proven against.

## Reset predicate

`crates/aac-views/src/js.rs` `reading_predates_reset` is the one implementation
(variants in `crates/aac-snapshot/src/projection.rs`), pinned by the Home spec corpus
(`crates/aac-views/tests/home_spec.rs`).
