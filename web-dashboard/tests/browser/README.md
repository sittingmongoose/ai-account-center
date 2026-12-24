# AAC dashboard browser checks

These are browser checks for the web dashboard (the Leptos app frame, compiled to WebAssembly), run with browser-check (`browser-check guide`, or `Agent-Guides/browser-check.md` on the Cursor share).

```sh
browser-check run web-dashboard/tests/browser/checks                  # the whole kit (the shipped native launcher)
browser-check run web-dashboard/tests/browser/checks --grep smoke
browser-check run web-dashboard/tests/browser/checks --set home=/tmp/fixture-home   # a prepared CCS_HOME (copied)
browser-check run web-dashboard/tests/browser/upgrade                 # service-worker upgrade against native aac-http (below)
```

`untilInPage` in `until-in-page.mjs` waits for an asynchronous condition; `t.until` takes any promise as met.

**Upgrade kit** (`upgrade/`): runs against the native Rust dashboard server (`dist/native/ai-account-center` and
`dist/native/aac-http`, serving the built Leptos UI from `dist/ui` via Rust `StaticUi`) on an isolated temporary
`CCS_HOME` with real loopback test login (never real account data), with service workers allowed. `native-server.mjs`
(Node standard library only) sits on one origin so a browser keeps one service-worker scope and session cookie while
switching between an older build and the newer build (`dist/ui`), replaying the frozen previous release's worker and
cached classic page (`upgrade/fixtures/previous`, never edited), delaying classic routes, failing one asset path,
serving one hologram file as missing, silent or cut short, or slowing the line. It reports what it delivered.

- `reload.check.mjs`: installs an older built Leptos app (a derived copy of `dist/ui` with flipped runtime and shell
  build ids served by `aac-http --public`), lets the app register `/sw.js`, switches the server to the newer `dist/ui`
  served by `ai-account-center`, and verifies that "New version · Reload" and automatic resume each hand over once to
  the waiting worker with no stale shell (online and offline), no reload loop, and session preserved, while a build
  whose worker cannot install is never offered.
- `upgrade.check.mjs`: covers a slow first launch from a cached classic start page (moves itself to `/app/<tab>` via
  `/bridge.js`), updating from the previous worker, closing the last client, an offline launch of the new copy, and a
  failed download leaving the installed copy in charge.
- `consistent.check.mjs`: opt-in cross-version regressions taking retained, genuine packaged UIs served unmodified by
  `aac-http --public` (their wasm SHA-256 is verified against their manifest):
  `browser-check run web-dashboard/tests/browser/upgrade --set previousUi=/path/to/c281-ui --set fix1Ui=/path/to/fix1-ui`,
  including the way back: with `fix1Ui` set to the `dist/ui` of the release that would return, the newer app with a
  saved scene hands over to it once, on Reload and by itself, and only that release's copy remains,
  beside the saved scene when that release keeps one.
- `hologram.check.mjs`: a visitor who never opens the hologram downloads none of it, an opened one plays offline and
  updates fetch only its changed files, neither a faulty hologram file nor a full storage holds up an update, and a
  return to an open scene waits with the update until it is closed.
- `start-again.check.mjs`: when the page's program does not arrive, the notice itself offers Reload and, inside the
  iPhone app, the way to the address screen; Reload has the worker save a damaged copy anew, also beside a second tab,
  and keeps it while the server is out of reach or a network's sign-in page answers in its place. With
  `--set fix1Ui=/path/to/earlier-ui` its last two checks leave the damaged or lost copy of that release.
- The live release pages as the normal older version: pass `--set liveUi=<packaged live dist/ui>@<release commit>`
  (the unmodified `dist/ui` download of the release running now, and its commit; `--set liveCommit=<commit>` is also
  accepted; the commit and every file `ui-build-manifest.json` lists must match it). The harness prints the
  release commit it accepted and serves those real pages and their own service worker as the installed app, then
  switches to this checkout's `dist/ui` (or `--set uiDir=<candidate dist/ui>`): same-shell candidates verify the live
  pages run unchanged and launch offline; wasm changes verify the notice, one hand-over, only the new cache and
  offline launches; shell-only changes verify the update found and installed, the candidate cache and next launch,
  only the new cache left, and offline launches on the candidate's own pages. Without `liveUi` the summary reports
  the live-release test as not run. This mode needs no `previousUi`/`fix1Ui` historical fixtures.
- `captions.check.mjs`: synthetic Analytics KPI caption bounds at 382, 390 and 466 CSS pixels, including the Duo rail.

## What a run does

- **Build needed.** The kit runs the shipped native launcher in `dist/native`. Run `bun run build` on a Rust build host (Nas1 or the 1070ti; Rust never builds on the VM), or copy a built `dist/` from one. That includes the native reader modules: without `dist/native/aac-status.<platform>-<arch>.node` (`bun run status:build`) the dashboard refuses every Status card, and without `dist/native/aac-store.<platform>-<arch>.node` (`bun run store:build`) it cannot read answer history; the kit warns when either is missing.
- **Compressed twins (kit-dist-stale-compressed).** `bun run build` precompresses the larger `dist/ui` files into byte-identical `.br`/`.gz` twins recorded in `ui-build-manifest.json`; the native server serves a twin only after verifying its size and SHA-256 and falls back to the original otherwise, so it never serves a stale twin. Editing a file under `dist/ui` by hand still needs a rebuild: the twin is generated state, not the source. After editing `dist/ui`, run `bun run build` on the build host again — or delete the stale `.br`/`.gz` twins — before the kit run, or the check sees the old bytes.
- **Isolated home.** The server starts with `CCS_HOME` and every home-like variable pointing at a temporary folder: `HOME`, `USERPROFILE`, `APPDATA`, `LOCALAPPDATA`, the XDG folders, `CODEX_HOME` and `CLAUDE_CONFIG_DIR`. Some collectors read the real home, so with only `CCS_HOME` set, real account emails and usage appear. Never point `home=` at a real home.
- **The builder's socket.** The kit's fixture builder runs its own `aac-http` on a Unix socket under a private temporary folder. When that address would pass 100 bytes (the default macOS `/var/folders` temp folder does), the folder is made under `/tmp` instead, so a Mac run needs no short `TMPDIR`.
- **Real sign-in.** `t.app.signIn()` goes through the real loopback setup (`POST /api/auth/setup`), or logs in once setup has happened. It runs as a `fetch` inside the page, so the session cookie lands in that page's jar.
- **Pages.** `t.app.open({ page })` opens `/app/<page>?e2e` and waits for the frame (or, with `signIn: false`, the sign-in page). With `?e2e` the controllers keep their last views and toasts on `window` (`__aacLastAccounts`, `__aacLastAnalytics`, `__aacToasts`) and controls carry `data-probe` names; checks judge the DOM, so `t.audit` checks every control itself.

## Checks

| Check | What it asserts |
|---|---|
| `checks/smoke.check.mjs` | Signed out (the sign-in form), desktop at 1920, the widths where overflow bugs showed up (1360, 1430, 1600, 2200) and a 390 px phone: Home, Analytics and Accounts audited, no sideways scroll. |
| `checks/accounts-clicks.check.mjs` | Every account row's click (Details) and the provider header switches keep the page on screen at ten widths and on a phone. |
| `checks/claude-signins.check.mjs` | Claude sign-in renewal: the notice once, the header and rows, and Details from the Accounts rows. |
| `checks/frame.check.mjs` | The frame's tabs, address and Back, the Duo rail and band, the new-build notice, `/` serving the frame and every classic address landing on its tab, and the offline start. |
| `checks/page-load.check.mjs` | No tab loads or waits on the retired Slint dashboard; `load timing:` records each tab's cold and warm load. |
| `checks/phone-poses.check.mjs` | The production phone pass's misses at the real poses (iPhone portrait 402x812 and landscape 874x402, Duo open upright 669x869 and open landscape 951x669, the folded rails): Scoreboard model headings above their own efforts two across, a known pair side by side (M3); the wide By model and effort table fitting its card, and scrolling with its Model and effort column held, no word split (M4); an open Status thread sheet reaching the bottom with no fixed ancestor clipping it or the rail (M5); empty meter cells reading "Not reported" after a good read and "Unavailable" after a failed one, and an Antigravity plan without quota showing four blank cells with no meter and no sentence; the rail's one-line freshness, live and with the unavailable lead, down to an 812x375 iPhone rail. `--set homeDetails=1` adds an Accounts card tap opening Details from the server's own accounts. |
| `checks/refresh-button.check.mjs` | The header's Refresh on desktop (mouse) and phone (touch): `.pressed` from the pointer's down to its up; while its refresh runs the icon turns, aria-busy, "Refreshing", one read for two presses; it stops when Status' read or the dashboard controller's answers (at least ~600 ms); reduced motion pulses; light and dark crops. |

The other files cover Home, Accounts & Settings, Analytics, Status, the Scoreboard, sign-in, overlays, reset claims and the pages together; each says what it asserts at its top.

`checks/reset-claims.check.mjs` asserts an exact age by the fixture's own timestamp: it freezes the page's clock once the page is open and expects the served words for that stamp (`2h 29m ago`; served Details always print the minutes), so the stamp may predate the check by a whole kit run.

**Loading and live updates.** `checks/splash.check.mjs` samples every frame from the navigation's start: signed in,
the sign-in form never appears before the app (desktop, and a phone in standalone display mode); signed out, the
splash hands over to the form once; Status, Analytics and the Scoreboard show their own splash on a first load
(`--set shots=1` adds the splash screenshots). `checks/live-updates.check.mjs` leaves Home (300 s, `idleSeconds=`),
Status and Analytics open while their numbers change and counts navigations, re-mounts, meters swept back to zero,
blank frames and scroll or focus resets; its `film` test is the one to record (`--grep film --record <abs.mp4>`).

**Browser memory (opt-in).** `checks/browser-memory.check.mjs` records each tab's JS heap, wasm memory, DOM nodes and Chrome renderer/GPU PSS, plus the idle Home tab after sitting open; run with `--grep 'browser memory'` (`--set idleSeconds=`, `--set out=<file>`; `--set limitMB=<n>` fails when the idle renderer PSS exceeds n MB).

**Status on the real pins (opt-in).** `checks/status-real-pins.check.mjs` writes every pinned thread's roster row and sheet, plus the page's words, to `real-pins-<format>.json` in the run folder. Two builds can then be compared line by line, for example the tree in `--set repo=<other tree>` against this one:

```sh
browser-check run web-dashboard/tests/browser/checks --grep 'status real pins' \
  --set realPins=1 --set reports=<copy of the reports share> --set registry=<copy of the pm-mail registry> [--set shoot=<title>]
```

- **The reports.** `reports=` and `registry=` are copied into the run's temporary home, because the server writes reader receipts beside the reports. Pass a copy, never the share itself.
- **The pins.** `realPins=1` reads this machine's T3 pins read-only (`AAC_T3_STATE_DB`). It links the real `~/.ssh` into the temporary home, so ssh's `Include ~/...` lines resolve for the other machines' pins. Teardown unlinks it before removing the home.
- **Private output guard.** Real-pins captures contain full thread/sheet text and optional screenshots and must stay outside any Git checkout, repository artifacts, and CI uploads. Both `browser-check.config.mjs` setup and `status-real-pins.check.mjs` refuse a `--out` directory that resolves inside a Git checkout (including worktrees and symlinks).
- **Nothing else is real.** HOME and every other home-like variable stay temporary, the doorbell is off, and nothing is answered.

`checks/status-page.check.mjs` and `checks/scoreboard-page.check.mjs` cover the Status and Scoreboard pages: deck flows, the layout in each format (with `?safe=t,r,b,l` giving the measured Duo insets), the `?embed=1` page drawing no chrome, and honest words when `spendByStream` or `byModel` are missing.

The `frames/` kit shoots whole-page images for review with
`browser-check run web-dashboard/tests/browser/frames --set out=<folder>`.
It needs a built `web-dashboard/leptos/pkg` and a prebuilt `aac-xtask` executable.
See the [Leptos build notes](../../leptos/NOTES.md#status-and-scoreboard-redesign-2026-11-09)
for the default executable path and the `AAC_XTASK_BINARY` override.

Frames that aren't listed are saved as snaps for `browser-check diff <base run> <candidate run>`.

`frames/duo-poll.check.mjs` covers ordinary ten-second status polls while a pin sheet is being read or another
overlay is above it. It requires stable sheet/media DOM, retained internal scroll and focus, newest-overlay
paint/Tab/Escape ownership, and safe removal of a lower pin. A changed task note, deliverable description and
media caption must update in place while disclosure state, media playback position and focused controls survive.
The media fixture uses the development server's HTTP Range support and waits for a completed seek before
polling. It uses only synthetic status responses and media.
`frames/duo-fixes.check.mjs` also swaps left/right and top/bottom insets after the final settle pass, with unchanged
viewport and combined probe dimensions. For those edge regressions, add `--set rawProbe=1` to exercise the
computed-padding seam. Each edge must update safe properties and content clearance without a viewport event.

**Home built by Rust.** The cut launcher serves Home natively, and the fixture servers answer the served view by
default. `RUST_SERVICE_BINARY` names the `aac-http` binary the kit's own Rust service runs (else
`dist/native/aac-http`, else `--set rustBinary=<path>`); a run without one refuses at setup, and `--set rustHome=0`
leaves `GET /api/views/home` to the server under test. An answer with no view shows the preparing state, and one that
names a reason shows the server's line. The page keeps the reading of the last answer and draws it at every draw with
the server's own builder (`aac_views::home::kept`), so ages and passed resets go on while no answer comes. The service gets the stubbed answers through
the front door's native path — one `/internal/home-inputs` request carries the three Home answers and the page's
context, and the service answers from those captured generations; the composed Claude profiles become the
manifest it reads. `t.app.rustHome()` counts what it built and refused for the check that reads it, and the run folder's
`rust-home.json` counts the whole run (the last refusal's `x-aac-decline` word included). A check that stubs Home's answers for
its own purposes builds the served view with `t.app.homeView({ dashboard, profiles, antigravity, contextHeader,
platform })` and answers `GET /api/views/home` with it; the inventory envelope it passes must be the shape the
composer proves (`{ schemaVersion: 1, hostId, profiles }`), and Home's refresh reads only that route.
`checks/home-server-view.check.mjs` covers the offer, the real front door, fixture Home on desktop and phone,
a Home kept over a passed reset, a removed account and an awaited answer, and recovery from a server refusal. `checks/claude-signins.check.mjs` checks a 202 Open through completion and
the resulting progress in served Details.
The home stub lets a request go when its page or context closes mid-read: a fetch or fulfill on the closed target is
caught, nothing is built for it and no rejection reaches the run. `checks/home-server-view.check.mjs` parks a read,
closes the context and checks that the next page is still served. A check makes its own HTTP reads inside the page: a
Node `fetch` in a test leaves keep-alive timers that write the test's `tests.jsonl` record as failed. The device fixture proxy takes `AAC_FIXTURE_RUST_HOME=<aac-http>` and
serves `/__d7/home-spec`, which runs the committed Home cases with the device's format probe.

`--set rustHomeFed=1` is a deprecated alias (the switch is on by default). Use `--set cut=1` for the native shipping
launcher and the default Home fixtures.

**Native Home Details.** Run `browser-check run web-dashboard/tests/browser/checks --grep 'real account Details' --set homeDetails=1`.
The kit seeds an unavailable Cursor account in its isolated home and opens Details through the public Rust route.

**Analytics served by Rust.** The page reads `POST /api/views/analytics` with a JSON body; the kit's Rust
service answers that route for made-up data through its private fixture read, `t.app.rustAnalytics(payload, context, scene)`
(the same process that serves Home; `t.app.rustAnalyticsStats()` counts it). `scene` says whether the request asked for
the scenes' numbers (`analyticsSceneAsked(headers)`). Without the binary those checks cannot compose a view; the page falls back to the server's own
(empty) answer.
The large-account check forwards the request to the real public Rust route with a header limit matching the observed public failure.

**Native Status and Scoreboard.** Run `browser-check run web-dashboard/tests/browser/checks --grep status --set rustOwned=1`
and then the same command with `--grep scoreboard`. The kit starts `dist/native/ai-account-center` with a temporary
reports share. The end-to-end checks use the public Rust routes, verify the view headers, and
exercise card media, answers, and the Scoreboard's run ingest.

## Recording, machines and parallel runs

- **Parallel runs:** each gets its own browser, temporary home and reserved port. Use a worktree per candidate or `--set repo=<tree>`: rebuilding `dist/` during a run breaks that run. `--set port=N` fixes the port, so don't use it in parallel.
- **Recording:** `--record` works only with `--grep desktop`, because `signed out` and `phone` use `t.newContext` and `widths` uses `t.viewport`. It fails on the Mac, where tab capture stops pixel checks.
- **Other machines:** `--host` doesn't work, because the server listens on 127.0.0.1 and setup is loopback-only. Run from a checkout on that machine instead.
- **Other settings:** `--set repo=<tree>` tests another tree, `keep=1` keeps the temporary home, `serverTimeout=<ms>` extends the 240 s start limit.
- **Motion:** the page turns motion off in HeadlessChrome. For `t.moving`, open with `{ query: 'motion' }`.
- **`browser-check diff`:** freeze the clock and override `matchMedia` so `(hover: hover)` is true: headless answers false, and CDP emulation ignores it. Capture the base twice; a whole-frame 1 px shift in both is scroll noise.

## Writing checks for a change

```js
export default async function (t) {
	await t.app.stub('/api/accounts/dashboard', fixture);   // synthetic data, shaped like src/web-server/services/*-types.ts
	await t.app.open({ page: 'analytics' });
	await t.page.waitForSelector('.ax-page .kpi');
	await t.crop('quota-head', '.ax-page .quota-head', 'quota header title at 1360 px: not cut off');
	await t.audit('analytics 1360');                            // covered controls, overflow, clipped text, console
}
```

- **Helpers:**
  - `t.app.open({ page, signIn, query })` opens `/app/<page>?e2e` (and `query`), signed in unless `signIn: false`.
  - `t.app.signIn()`
  - `t.app.stub(path, json)`
  - `t.app.noResets()` answers every account's reset inventory as `unavailable`, so Details on synthetic accounts reads no 503 where the server has no native reset backend (the VM). Not for checks about resets.
- **Selectors:** controls carry `data-probe` names (`[data-probe="show:claude"]`); each tab is a `.route`, and the one on screen is `.route:not([hidden])`.
- **Synthetic data only:** made-up names and emails, never real account data.
- **DPR:** judge HiDPI on a real device; Playwright's DPR emulation is not the same as a phone's screen.

`frames/duo-fixes.check.mjs` reproduces delayed Duo insets and scrolled pin sheets with the synthetic fixture server
(`browser-check run web-dashboard/tests/browser/frames --grep 'duo regression'`). `?safe=t,r,b,l` initializes the
same padding probe that reads `env()` on devices; only with that override the probe is marked `data-safe-probe`.
Changing its inline padding after load simulates delayed insets without a resize. It affects display only.
The startup/lifecycle checks suppress only that probe's observer to exercise the 1.5-second settle fallback.
`--grep 'duo interactions'` checks Escape, focus return, scrim tap, fling and fresh sheet state on reopen.

`frames/duo-focus.check.mjs` (`--grep duo-focus`) checks actual keyboard navigation in the body overlay, including
native video playback, seek and mute in both directions through Chromium's accessibility tree. Complete forward
and reverse tours must visit the same stops in opposite order, including every native media button/slider, summary,
editing hosts, positive tabindex ordering and multi-control same-origin/opaque iframe content. Separate iframe
boundary tests reset the frame's remembered focus to its first control, then require reverse entry at its last control.
`--set packaged=1` runs the same cases against this checkout's fingerprinted `dist/ui` runtime. The `keyboard-controls.mp4`
fixture copies the synthetic option-b video stream and adds silent AAC audio so the mute control is enabled:

```sh
ffmpeg -i option-b.mp4 -f lavfi -i anullsrc=r=44100:cl=stereo -map 0:v:0 -map 1:a:0 -c:v copy -c:a aac -shortest -movflags +faststart keyboard-controls.mp4
```

`frames/standalone.check.mjs` (`--grep 'standalone status'`) verifies static `black-translucent` metadata,
actual GPU background pixels behind white system glyphs (minimum 7:1), dark-band labels (4.5:1), and safe
spacing in light/dark themes on measured Duo and iPhone 17 Pro poses. It includes first-paint/offline pages,
startup failure, open sheets and the embedded-page opt-out. The development server's `/__fixture/*` routes
serve the real source documents over HTTP; routing HTML through DevTools changes its private-network
security context and prevents its styles/fonts loading. These routes exist only in the fixture server.

Chromium uses the kit's `safe=` override; it cannot verify iOS Home Screen installation geometry. The device
pass must remove the old AAC Home Screen icon and add the new served build again: the status-bar setting can
be captured when the icon is added. Reloading the old icon is insufficient. Confirm the band is physically
beside the clock/signal symbols, and record the viewport/insets rather than assuming the meta was honored.

`frames/duo-reorder.check.mjs` (`--grep duo-reorder`) exercises ordinary timestamp-driven deliverable
sorting with a focused playing video: sibling reorder, up/down/first/last and a matched metadata control.
While a deliverable row owns focus, the list defers its sorted order so the keyed renderer cannot move the
focused subtree; data and text stay live. The latest order applies when focus leaves the deliverable list,
including opening a viewer, and a fresh sheet starts in the latest order. It requires the same keyed
row/player/control, no focused-subtree move, retained playback/focus and working Enter. Removal variants
choose the next row’s same action (previous for the last row), a replaced action restores its row key/control
role, and covered-sheet updates must preserve top-viewer focus, including return after its trigger was removed.

`frames/duo-intent.check.mjs` (`--grep duo-intent`) guards deliberate focus abandonment. Real reading-text
and sheet-background clicks, explicit blur, Tab-away, delayed fetches and abandoned reorders must not re-arm
an action. A focused reorder still recovers. Fixture-only one-shot DOM insertion interception injects consumed
pointer/key/focus events after capture during a real focused-media removal, verifying cancellation even when a child
stops bubbling. These timing injections are isolated to the fixture page; no product test hook is exposed.

`frames/duo-native-poll.check.mjs` (`--grep duo-native-poll`) selects native Mute with trusted Tab, records its
actual AX backend node, and compares it after a metadata control and a timestamp poll. Space must keep
toggling mute while paused. It also observes that no focused row is removed/reinserted, checks live captions,
Open-action deferral over repeated polls, latest order after blur/reopen, native-focused row removal recovery,
and a neighbouring removal plus new row in one poll without moving the surviving native focus scope.

`frames/duo-lists.check.mjs` (`--grep duo-lists`) covers the shared `ui/focus_order.rs` policy across nested
media, display limits, older versions, task rows, stages and task groups; the existing native/reorder suites
cover deliverables. It ports the two-media Sol witness with real HTTP polls, native Mute AX identity and
Space behavior. Leaving inner media for the deliverable's Open action must release only the inner order;
leaving deliverables for Close releases the outer order. Captions and row data update while ordering holds.
Task/stage rows have no intrinsic Tab stops: those two cases explicitly add fixture-only tabindex to test
focus/identity without adding product controls. The task-group case uses its actual Fewer button. All
collection roots bind the id returned by the same `hold_order` helper; keys remain separate from live data.

`frames/duo-portals.check.mjs` (`--grep duo-portals`) covers live folded/unfolded popover placement,
reactive modal policy, delayed inset-only changes, browser Back/Forward and keyboard route departure,
and overlay-local exact-token hover/touch tips. It also exercises pose and route lifetimes for pins,
viewers, Details, activation dialogs and Scoreboard model sheets. Routes keep their page state while
open body portals retire on departure; Forward cannot resurrect a retired opening. The fixture server
serves the same committed computers.json as the product, without a reviewer-only routing wrapper.

`frames/duo-polish.check.mjs` (`--grep 'duo polish'`) covers owner report 2. In the landscape rail (folded and open,
with the strip on either side, light and dark), a one-pixel column inside the rail and the rail's edge line are each
one colour from the top edge to the bottom edge. Under an open sheet's scrim they may shade but must not step.
White status glyphs keep 7:1 on the rail's top. Open upright (band), every text line in the band clears the 55 pt
rounded top corners by 12 pt on every page, including an owner-length Status summary. A one-line summary keeps
the band at 82 pt, and the account menu and toasts start below a taller band.
An open scene hides the clock in the iPhone app, so no safe edge covers the round upper corners there. In every folded
and open position the scene's buttons, sheets and card stay 8 pt inside Apple's own outline of the glass (half of each
corner as two cubic curves, in points, mirrored along its diagonal), and Exit and Settings keep the usual margin of at
most 11 pt.

`frames/iphone-app.check.mjs` (`--grep 'iPhone app'`) opens every page as the iPhone app does, with its message
handler and `navigator.standalone` false. In each folded and open Duo position every bar and button must sit exactly
where the installed web app has it, below the clock. The account menu and the sign-in page post one address message
to the app, and a browser shows neither entry.

`frames/duo-portals.check.mjs` also has the max round 6 cases:
- A switch approval made busy with the real `activation-confirmation.mjs` controller, then Back, then the request
  failing: no modal returns over Home. The busy update keeps the same dialog element and focus.
- A nonmodal Provider with page focus (reached by trusted Tab, or focused directly) moves the focus into the sheet
  when a fold makes it modal. Enter can't open Custom range behind it, and unfolding doesn't strand focus.
- An open exact-token explanation follows a live model update.

The fixture server answers `/` with the start page, which the frame warms 4 s after it starts.

### Native fixture generators

`aac-xtask fixture status <reports-dir> --no-video` and
`aac-xtask fixture scoreboard <reports-dir>` generate the same synthetic documents as
the existing scripts. Status accepts `--ccs-dir`, `--with-kinds`, `--with-problems`,
`--no-video`, and `--no-quota`. `--now <Unix milliseconds>` fixes the clock;
`--json` returns the same metadata as the old module exports. Existing report trees
are refused. Signing keys and answer history stay inside the explicitly supplied
fixture store. Video is optional and needs ffmpeg.

`native-fixtures.mjs` exports `writeStatusFixture` and `writeScoreboardFixture` with
the existing module option shapes. Set `AAC_XTASK` to a built executable (otherwise
it uses `target/debug/aac-xtask`). The adapter starts no build and clears inherited
store settings, so module callers only write answers when they pass `ccsDir`.
The current kit still imports the old scripts until the coordinated caller cutover.
