# AI Account Center web dashboard (Leptos 0.9)

The production account dashboard is the app frame: a Leptos 0.9 app (client-side rendered, compiled to WebAssembly
from `leptos/`) in the Daylight Atlas design, with Instrument Sans, Martian Mono, Lucide icons, the official provider
marks and the Apex Soft logo. The server answers every page address with it (`/`, `/app/<tab>` and the older
`/analytics`, `/accounts`, `/status`, `/scoreboard` addresses). Sign-in, dashboard reads, timers, Accounts & Settings actions and Claude Open polling run in the Rust page crate.
The dashboard server builds Home and Details, including the selected Claude profile's reported Open progress.
The Analytics controller uses the browser's format and size facts to request its served view.
[README-ARCHITECTURE.md](README-ARCHITECTURE.md) is the map. Until 2026-11-14 a Slint 1.18.1 canvas app drew Home,
Analytics and Accounts; it is retired (the git history holds it).

## Build

Rust **1.99.1** with `wasm32-unknown-unknown`, and wasm-pack **0.15.1** (`leptos/rust-toolchain.toml` pins the
compiler, target and formatter):

```sh
cargo install wasm-pack --version 0.15.1 --locked
bun run ui:build      # cargo run -p aac-xtask -- build ui
```

`leptos` is pinned to **=0.9.0-rc1** and the wasm-bindgen crates to the CLI wasm-pack downloads (0.2.130); the
builder checks both locks and the wasm-pack version before it replaces the packaged UI. The release build uses
`opt-level = "z"`, LTO and one codegen unit. The Rust builder removes the wasm's `name` custom section
(about 90% of a release build) after wasm-bindgen. `leptos/.cargo/config.toml` keeps WebAssembly tail calls and SIMD off
(WebKit bug 325447 crashed iOS 27 on tail calls). The builder stages `public/` into `dist/ui/`, the runtime into
`pkg/<buildId>/` (named after the wasm's hash, cached forever), `app/index.html` (the frame page, naming that
runtime and its stylesheet by content), `app/app.css` and the mono font, stamps the service worker with the shell
build id and the whole app, without the [hologram's files](#hologram-files), that it must download before replacing
an installed copy (`aac-xtask build ui`), writes `.br` and `.gz` copies and records it all in `ui-build-manifest.json`. A machine that sets
`AAC_NO_LOCAL_RUST_BUILD=1` (the shared VM) refuses to build; build on a build host. Use the existing AI Account
Center server and session-cookie authentication. Do not serve the page as file:// or configure a cross-origin API
URL.

The installed worker serves its own cached app version until a complete replacement activates, and keeps that
copy intact during ordinary network reads. The explicit no-store build probe still reads the server. Installation checks that
every entry page is this build's own, by the identity stamped into the page and the worker, and names the precached runtime
and stylesheet; only a complete replacement can activate, on the next launch or when
the person presses "New version · Reload" (the frame asks the waiting worker to take over, then reloads once). A failed
update leaves the old copy usable. When a page cannot start, its notice offers Reload: the worker downloads the whole copy
again and puts it in place only once all of it is right. Until that succeeds nothing saved changes, the server answers
first and every start tries again. The entry page also recovers a retained runtime if a previously installed worker
saved newer HTML before its wasm arrived. Recovery loads that retained generation's controllers, module imports,
stylesheet and font dependencies directly from its cache, so an older runtime receives matching view data. That
runtime's hologram files come from the saved copy, or else from the server, and only if they match their hash.
Supported `/app/<tab>/` bookmarks use their canonical cached address
offline; unknown `/app/*` paths and assets do not get that fallback.

## Data and controls

- GET `/api/accounts/dashboard` supplies consolidated provider accounts.
- Home shows Claude, then Codex and Antigravity (the live login on Ubuntu marked
  Active), then one card per account of the other providers. Meters show
  provider-reported percentages with severity colours (warning from 80%, critical
  from 95%) and reported overage; they never invent token
  denominators or reset times, and a missing reading is drawn as unavailable,
  never as zero. Fable appears only for Claude Max plans, from the
  `seven_day_fable` window ("Not reported yet" when absent). A window whose
  reset time has passed while its reading was sampled before that reset (or at
  an unknown time) hides the old percent and fill and reads "Reset at
  10:15 AM · new reading pending" over a dashed track until a newer reading
  arrives; it never shows 0%.
- Details (a slide-over opened by clicking any account row or card; closed by a
  click anywhere outside it, including header buttons, nested row actions and
  Analytics cards, or Escape; a click on another row swaps it to that account)
  retain every visible quota window, credit balance,
  numeric amount, unlimited/enabled state, reset date and separate expiration
  date. Product display exclusions remove Codex Chat pass, attach Qwen
  subscription expiration to monthly usage, and hide empty Z.ai reset-pack
  summaries.
- Claude launch buttons POST the configured profile ID plus Mac/Windows choice
  with `Prefer: respond-async`. A 200 is a finished Open, as before. A 202
  (a managed history copy) starts read-only polling of
  `GET /api/claude/desktop-profiles` (every 1 s for 120 s, then every 5 s, for
  at most 10 minutes) and the row's line shows "Copying history 3 of 18",
  "Opening on Mac", "Opened on Mac" or the server's fixed sentence; the result
  also appears as a toast. The POST is never sent again by the poller, a second
  click while an Open runs sends nothing, and nothing resumes after a reload or
  a server restart. Details draws the progress served by `GET /api/views/details`.
- AI Account Center does not switch accounts (removed on 2026-11-14). The live
  Codex and Antigravity login on Ubuntu is marked Active.
- Update apps is its own header button. It starts the allowlisted asynchronous
  update job only after the user presses it, shows progress in place ("Updating
  3 of 21" with a spinner, then a check) and the result as a toast; it is never
  run while the dashboard starts. The results are listed under Accounts &
  Settings.
- Usage refreshes at the server-confirmed interval configured in Accounts &
  Settings (30–3600 seconds, initially 60 seconds). Refresh requests fresh usage
  before reloading. Failed refreshes keep the received samples and report the
  failure as a toast; unavailable values are never replaced with zero.
- Analytics is built around Usage, the original CCS analytics page improved: range
  presets (24H, 7D, 30D, Month, All) and a custom range of whole local days, a
  provider picker, five KPI cards, the usage-trends chart (tokens and
  estimated cost on two axes, token types and cache reads toggles, a crosshair
  readout), cost by model with a model popover, the model donut, session stats,
  token breakdown, cache efficiency, a weekday x hour heatmap, daily cost by
  provider, the compact quota history with focus charts and the upcoming resets
  and expiries, all in local time from the version 3 analytics view model.
  Per-type costs use the Rust rate resolver (`crates/aac-views/src/pricing/`)
  and are kept only when they add up to each model's logged estimate; otherwise the split shows token shares and says so. Usage
  from OMP, Muse Code and zcode (Ubuntu, Mac, Windows and Nas1) is grouped under the
  dashboard provider that served it, from the route each log records (Qwen,
  Z.ai, Kimi Code, OpenCode Go, Cursor, Muse Code, Antigravity; a route no
  provider claims is Other); the tools are never providers. The top-right
  picker lists every provider with usage in the range, a "Tokens by provider"
  summary sits under the KPI cards, Cost by model lists every model (sortable
  by cost or tokens), and the donut's "N smaller models" and its not-logged
  models open into their models. "Included usage" in the header lists each
  tool's source state and last scan. Cost with no logged amount and no listed
  rate shows "Not logged", never $0.00, and totals that leave it out say
  "partial"; this holds for every provider, including Claude and Codex. Month,
  All and custom ranges read the covering 24h, 7d or 30d response and are cut in
  the browser; per-model and session data then say which logs they cover.
- Accounts & Settings lists every provider with its accounts: status only for
  an exception, the last sample, how it signs in, and fixed, aligned action
  slots. Claude Open on Mac or Windows, the refresh interval and the appearance
  are live, and so is every sign-in and sign-out control the server
  offers: Add account (Codex device code with the page and code, a Claude
  profile on Mac and Windows, an API key in a masked field that shows only its
  last 4 afterwards), Sign in again, Replace key, Remove with a confirmation
  (Claude into the 30-day trash, with Restore), guided app and browser
  sign-ins with Re-check, and "Show on dashboard" and "Show in tray" saved on
  the server, per provider and per account (each account's two switches are
  independent, so it can be shown in both, on one only, or in neither). What a
  control may do comes from the server (`providers[]` and
  `GET /api/accounts/registry`); "coming" marks only what the server has no
  flow or route for yet. A computer's default Claude profile is never offered
  for removal. The settings column holds the Dashboard sign-in block (password
  change, other browsers, paired trays with Revoke and Sign out all devices,
  the trusted local network with Turn off, Sign out), Update apps results by
  computer, read-only connection facts and About.
- The sign-in page is the login screen: wrong passwords show the tries left, a
  pause shows its countdown from `retryAfterSeconds` or `Retry-After`, a session
  that ran out or was signed out from another browser says so, the network note
  follows the trusted local network (trusted, not on it, or trust off with plain
  guidance), and first-run setup appears only when the server reports setup mode
  (with the setup code when the server asks for one).
- Status and Scoreboard are tabs after Accounts (`/app/status`, `/app/scoreboard`), each reading its own data.
  Contract: [docs/status-tab.md](../docs/status-tab.md).
- Reported usage can exceed 100%. Amounts and percentage labels preserve the
  overage; only visual progress-bar widths are bounded by their tracks.
  Displayed fractions use at most two decimal places; source precision is retained.

## Performance

The frame downloads about 1.5 MB on a cold start (1.3 MB of it the brotli wasm) and draws Home in about half a second on
the kit's test server; the retired Slint app downloaded about 3.9 MB and drew after about 1.5 s (Leptos finish
measurements, `share/ai-account-center/2026-11-14-leptos-finish/`). Each tab reads only its own data, its module loads
on first use, and nothing loops while idle.

## Hologram files

The view's five modules and 17 recordings are no part of the dashboard's installation or its updates. The first
opening downloads the four modules the scenes need, about 5.3 MB. After the first picture, `aacKeepScenes` in
`leptos/index.html` fetches the detector and the recordings one after another, about 27.6 MB. It stops for the
browser's data saver, for a waiting update and at the storage limit.

The service worker checks each file against the hash in its address and keeps it in `aac-shell-scenes`, so the view
also works offline. An answer from the server that does not match its address never reaches the page. A file with an
unchanged address stays there across updates. When a new version takes over, it notes beside the files what each tab
still open on an older version needs and removes the rest; a tab's files go at the first start after it is closed. An
update that lacks room empties this store, and a scene that cannot be stored plays from the server.

## Landscape audio

Landscapes starts muted. The player can enable music, environmental sounds and interactions separately.
Playback opens the audio context on demand and decodes only the enabled channels for the
current scene. The speaker button closes the mixer and restores the previous channel choices on the next tap.

The build uses the checked-in recordings. To change them, run these commands from the project root with
NumPy, SciPy, curl and FFmpeg with libmp3lame available. We verified the render with Python 3.14.4,
NumPy 2.5.5, SciPy 1.18.1 and FFmpeg 8.0.1.

```sh
python3 scripts/hologram/score/render.py --fetch
python3 scripts/hologram/score/render.py --compare
python3 scripts/hologram/recordings.py target/landscape-score/audio
```

The first step checks the pinned samples and field recordings. Omit `--fetch` for an offline run with
those inputs already in `target/landscape-score`. The second renders a fresh copy for comparison.
The last writes the MP3 files and their content addresses and clip boundaries in `hologram/recordings.js`.
Keep them together. [The Duo scene guide](../docs/duo-scene-design.md#score-the-place-and-let-the-player-interrupt)
describes the timing and listening checks.

## Validation

Put `ffmpeg`, `glslangValidator`, `spirv-cross`, `spirv-opt`, `spirv-dis` and `spirv-val` on the test machine's PATH
([how to install them](../CONTRIBUTING.md#source-setup)). The audio tests decode the packaged recordings to check
their timing, channel balance, cue boundaries and loop joins. The shader tests compile the scenes' shaders, validate
them and count their operations.

```sh
node --test web-dashboard/tests/*.test.mjs
bun run ui:validate          # pins, cargo fmt, these tests, and that dist/ui is the build of the current sources
cargo test --locked          # in web-dashboard/leptos, on a build host
```

The Rust tests cover Home's versioned corpus, the Details composer, Accounts & Settings rendering and actions,
Claude Open progress and sign-in. The browser kit exercises the actual Wasm runtime with fixture accounts and
tests the Home and Details routes, sign-in, changes in Accounts & Settings, and update and refresh controls.

Browser checks run with browser-check: see [tests/browser/README.md](tests/browser/README.md).

## Supported sizes and mobile testing

The frame is responsive from a 320 px floor to desktop widths, with its own chrome per format (`leptos/src/ui/device.rs`,
`html[data-chrome]`): the desktop header, the phone's top and tab bars, and on the iPhone Duo the status-strip rail
(folded and open on its side) or the status-band head (open upright). Safe-area insets, the keyboard and orientation
are followed live. The device pass (iPhone 17 Pro, iPhone Duo and Android simulators through Simlock) is
`share/ai-account-center/DEVICE-CHECKLIST.md`; the kit's `?safe=t,r,b,l` gives Chromium the measured Duo insets.

## Dependencies and attribution

The dashboard application source follows the parent CCS project's MIT license. Leptos and wasm-bindgen are used under
their MIT or Apache-2.0 licenses. Instrument Sans and Martian Mono are used under the SIL Open Font License 1.1, the
icons are Lucide (ISC) and the platform glyphs Simple Icons (CC0); see `public/assets/THIRD-PARTY-NOTICES.txt`.
Historical credit: from 2026-10 to 2026-11-14 Home, Analytics and Accounts & Settings were drawn with
[Slint](https://slint.dev) 1.18.1 under its Royalty-free license, which showed the standard AboutSlint widget in
About while Slint shipped.
