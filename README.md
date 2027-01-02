<div align="center">

<img src="web-dashboard/public/icons/aac-192.png" width="88" alt="AI Account Center logo">

# AI Account Center

**One dashboard for every AI coding subscription you pay for.**

See every quota at a glance · claim resets before you hit a limit · let your agents check their own burn rate

<p>
<img alt="Rust backend" src="https://img.shields.io/badge/backend-Rust-000000?logo=rust&logoColor=white">
<img alt="Leptos UI compiled to WebAssembly" src="https://img.shields.io/badge/UI-Leptos%20%E2%86%92%20WebAssembly-2379F4?logo=webassembly&logoColor=white">
<img alt="Installable PWA" src="https://img.shields.io/badge/phone-PWA-5A0FC8?logo=pwa&logoColor=white">
<img alt="Mac menu bar app in SwiftUI" src="https://img.shields.io/badge/Mac-SwiftUI-F05138?logo=swift&logoColor=white">
<img alt="Windows tray app in WPF on .NET 10" src="https://img.shields.io/badge/Windows-WPF%20.NET%2010-512BD4?logo=dotnet&logoColor=white">
<img alt="MIT license" src="https://img.shields.io/badge/license-MIT-22C55E">
</p>

[**Demo**](#-demo) · [**Features**](#-features) · [**Screenshots**](#-screenshots) · [**How it works**](#%EF%B8%8F-how-it-works) · [**Get started**](#-get-started) · [**Docs**](docs/README.md)

</div>

---

## 🎬 Demo

<img src="https://raw.githubusercontent.com/sittingmongoose/ai-account-center/main/assets/screenshots/demo.webp" width="100%" alt="Demo: the Home overview, Analytics, Accounts and Settings, and Update apps">

---

## ✨ Features

| Feature | What you get |
| --- | --- |
| 📊 **Every quota on one screen** | 10 providers, with multiple accounts for supported providers: 5-hour, weekly and monthly limits, credits, packs and resets. |
| 🤖 **Usage your agents can read** | Every minute, usage, burn rate and projected run-out land in a shared folder. Agents check before a long run. |
| ⬆️ **Update every AI app at once** | One button updates Claude Code, Codex, both desktop apps, T3 Code and more, on every computer, in parallel. |
| 📈 **Analytics** | Tokens and API-equivalent cost from the CLI logs on every computer, by provider, model, hour and session. |
| 📱 **Phone app** | The full dashboard as an installable PWA, light or dark. |
| 🏔️ **Hologram view** | Home and Analytics as eight 3D landscapes that follow your head, in the browser and in an iPhone app. |
| 🖥️ **Native trays** | A SwiftUI menu-bar app for the Mac and a WPF tray for Windows, with every reading and Open for Claude profiles. |
| 🔐 **Locked down** | Its own login, revocable per-device keys for the trays, HTTPS-proxy support, secrets kept out of logs. |
| 🧾 **Honest numbers** | A missing reading shows as unavailable, never 0%. Cached readings say so and keep their real time. |

**Providers:** Claude · Codex · Google Antigravity · Cursor · Muse Code · Kimi Code · Qwen Token Plan · Z.ai Coding Plan · OpenCode Go · Mistral Vibe · Nexus (Fireworks)

---

## 📸 Screenshots

> Click any screenshot to open it at full resolution.

<table>
<tr>
<td width="50%" valign="top">
<img src="https://raw.githubusercontent.com/sittingmongoose/ai-account-center/main/assets/screenshots/home-light.png" width="100%" alt="Home dashboard, light theme">
<p><b>🏠 Home</b><br>Every account, every limit. Colors warn as a limit fills; the live login on each computer is marked Active.</p>
</td>
<td width="50%" valign="top">
<img src="https://raw.githubusercontent.com/sittingmongoose/ai-account-center/main/assets/screenshots/home-dark.png" width="100%" alt="Home dashboard, dark theme">
<p><b>🌙 Dark theme</b><br>Light, dark or follow the system, everywhere: web, phone and both trays.</p>
</td>
</tr>
<tr>
<td width="50%" valign="top">
<img src="https://raw.githubusercontent.com/sittingmongoose/ai-account-center/main/assets/screenshots/analytics-overview.png" width="100%" alt="Analytics overview with totals, usage trend and cost by model">
<p><b>📈 Analytics</b><br>Totals, the usage trend and cost by model and token type.</p>
</td>
<td width="50%" valign="top">
<img src="https://raw.githubusercontent.com/sittingmongoose/ai-account-center/main/assets/screenshots/analytics-activity.png" width="100%" alt="Analytics sessions, cache efficiency and weekday by hour heatmap">
<p><b>🕒 Sessions and habits</b><br>Sessions, cache savings and when you actually use the CLIs.</p>
</td>
</tr>
<tr>
<td colspan="2">
<img src="https://raw.githubusercontent.com/sittingmongoose/ai-account-center/main/assets/screenshots/analytics-quota-history.png" width="100%" alt="Quota history for every account and the upcoming resets agenda">
<p><b>📉 Quota history</b><br>Each account's limit over the week, plus every upcoming reset.</p>
</td>
</tr>
<tr>
<td colspan="2">
<img src="https://raw.githubusercontent.com/sittingmongoose/ai-account-center/main/assets/screenshots/accounts.png" width="100%" alt="Accounts and Settings page">
<p><b>⚙️ Accounts & Settings</b><br>Add or remove accounts, choose what shows where, sign-in and device security and update results.</p>
</td>
</tr>
<tr>
<td colspan="2">
<img src="https://raw.githubusercontent.com/sittingmongoose/ai-account-center/main/assets/screenshots/pwa-phones.png" width="100%" alt="The installed phone app: Home, Analytics and dark Home">
<p><b>📱 Phone app (PWA)</b><br>Install it from Safari or Chrome. The same live data, laid out for one hand.</p>
</td>
</tr>
<tr>
<td width="50%" valign="top">
<img src="https://raw.githubusercontent.com/sittingmongoose/ai-account-center/main/assets/screenshots/tray-mac-light.png" width="100%" alt="Mac menu-bar app panel">
<p><b>🍎 Mac menu bar</b> (<a href="https://raw.githubusercontent.com/sittingmongoose/ai-account-center/main/assets/screenshots/tray-mac-dark.png">dark</a>)<br>SwiftUI. Opens from the menu bar or ⌥⌘A.</p>
</td>
<td width="50%" valign="top">
<img src="https://raw.githubusercontent.com/sittingmongoose/ai-account-center/main/assets/screenshots/tray-win-dark.png" width="100%" alt="Windows tray app panel">
<p><b>🪟 Windows tray</b> (<a href="https://raw.githubusercontent.com/sittingmongoose/ai-account-center/main/assets/screenshots/tray-win-light.png">light</a>)<br>WPF on .NET 10. Opens from the tray or Ctrl+Alt+A.</p>
</td>
</tr>
</table>

<sub>How these images were made: [screenshot provenance](assets/screenshots/README.md).</sub>

---

## 🧩 Supported providers

| Provider | What you see | Open the app | How it signs in |
| --- | --- | --- | --- |
| **Claude** | 5-hour, weekly, Fable (Max plans), extra usage | Opens each account's own desktop profile on the Mac or Windows | Desktop profile |
| **Codex** | 5-hour, weekly, credits, banked resets; the live login on Ubuntu | — | Device code |
| **Google Antigravity** | Gemini and Claude/GPT pools, 5-hour and weekly, banked resets; the live login on Ubuntu | — | Supervised CLI login |
| **Cursor** | Included usage, on-demand spend | — | Desktop app session |
| **Muse Code** | 5-hour and weekly | — | Existing `muse login` on the Mac (dashboard device-code sign-in is off by default) |
| **Kimi Code** | 5-hour and weekly | — | API key |
| **Qwen Token Plan** | Monthly credits, packs, plan expiry | — | Console session (browser extension) |
| **Z.ai Coding Plan** | Token windows, monthly requests, reset packs | — | API key |
| **OpenCode Go** | 5-hour, weekly, monthly, wallet per account | — | API key |
| **Mistral Vibe** | Monthly Vibe budget and API spend | — | API key |
| **Nexus (Fireworks)** | 5-hour rolling window and monthly usage | — | API key |

<sub>AI Account Center reads usage; it does not switch accounts. Account switching was removed on 2026-11-14: your agents pick their own accounts by burn rate and availability.</sub>

<sub>Cursor, Muse Code, Kimi Code, Qwen Token Plan, Z.ai and Mistral Vibe hold one account each; Claude, Codex, Antigravity and OpenCode Go take several accounts per provider.</sub>

---

## 🔍 Feature deep dives

### 🔑 Saved logins

- **Every account is read.** Each saved Codex login and Antigravity profile on Ubuntu has its own usage, limits and resets.
- **Logins stay fresh.** Idle saved Codex logins renew themselves about four days before they expire. The login in use is never touched.
- **No switching.** AI Account Center never changes which account a program uses; the live login on each computer is marked Active.

### 🤖 Usage your agents can read

Long agent runs die when an account hits its limit. So the dashboard publishes its readings where every agent can see them.

- **Existing setup:** the dashboard keeps writing to the saved usage snapshot folder after the Rust cut.
- **Every refresh** (one minute by default) it writes `usage.json`, `usage.md` and 7 days of `history.json`.
- **Burn rate** over the last 5 and 15 minutes, 1, 6 and 24 hours, with a projected run-out time.
- **The key flag:** `BEFORE the reset` means the account runs dry at the current pace.
- **Zero setup for agents:** a dependency-free reader, `aac-usage`, ships into the folder. `aac-usage install-rules` adds a short block to Claude, Codex, OMP, Gemini and T3 rules files so agents know to check.
- **Private by design:** fields are copied from an allowlist. Tokens, file paths and raw provider answers never reach the folder.
- **T3 Code bonus:** a built-in usage hub feeds T3 Code's own quota bars ([T3 usage hub](docs/t3-usage-hub.md)).

```text
$ aac-usage --provider claude
Claude
  work  work@example.com  [max, Windows]  current, sampled 2m ago
    Five-hour usage: 68% used (32% left); resets 05:03 UTC (in 2h 38m); pace 22.50%/h over 15 min,
      14.20%/h over 1 h, full in 1h 25m BEFORE the reset
    Weekly usage: 76% used (24% left); resets Oct 20 20:23 UTC (in 4d 17h); pace 2.60%/h over 15 min,
      1.90%/h over 1 h, full in 9h 13m BEFORE the reset
```

Details: [agent usage snapshot](docs/agent-usage-snapshot.md).

### ⬆️ Update every AI app at once

- **One button** in the header starts one job for every computer.
- **12 apps:** Claude Code, Claude Desktop, Codex CLI, Codex Desktop, Grok Build, Mistral Vibe, T3 Code and its ACP adapters, Antigravity CLI, Muse Code, OMP and ZCode.
- **Parallel:** each computer updates its own apps while the others run, with live progress per computer.
- **Safe restarts:** only CLI sessions running in a terminal are stopped and reopened. Background agents are never killed.
- **Nothing automatic:** updates run only when you press the button. Cancel skips whatever hasn't started.
- **Antigravity always updates.** Its managed runtime pauses on a build it has not reviewed yet, and a running Antigravity session is never stopped for one.
- **Says why.** A row that did not update names its cause (sign-in needed, blocked by policy, the wrong copy updated, T3 not ready) with what ran, which copy and the last lines of output, credentials removed.

### 📈 Analytics

- **Reads the logs you already have:** Claude Code, Codex, OMP, Muse, ZCode and Antigravity on every computer.
- **Nothing private leaves a computer:** a pinned, read-only helper sends back hourly totals per model. No session ids or paths.
- **See it:** totals, trends, cost by model and token type, cache efficiency, sessions, a weekday × hour heatmap, daily cost by provider, quota history and upcoming resets.
- **Pick a range:** 24 hours, 7 or 30 days, this month, everything, or custom dates. Always in your time zone.
- **Costs are estimates** at public list rates (what the same tokens would cost on the API), not your subscription bill. A model with no listed rate shows "Not logged", never $0.

### 📱 Phone app (PWA)

- **Responsive** down to small phones; **installable** from Safari (Add to Home Screen) or Chrome (Install app).
- **Remembers you:** sign-ins survive server restarts (7 days by default, adjustable from 1 day to 1 year).
- **Password managers** fill the sign-in form.
- **No stale numbers:** usage is never stored on the phone. Offline, it says so.

### 🖥️ Native trays

- **Mac:** SwiftUI menu-bar app (macOS 26+). The menu bar can show one live reading, used or remaining.
- **Windows:** WPF tray app on .NET 10. Single instance; a second launch opens the running one.
- **Same readings:** every account, every limit, and Open for a Claude profile.
- **Your choice of accounts:** "Show in tray" is separate from "Show on dashboard".
- **Pair once:** the tray trades the dashboard password for its own revocable key, which rotates every 30 days. Changing the password never signs a tray out.

### 🔐 Security

- **Its own login,** separate from every provider login, with rate limits and lockout countdowns.
- **Secure transport for secrets:** keys, codes and passwords travel only over HTTPS, the dashboard computer itself, or a home network you explicitly trust.
- **Remote access:** put it behind your own HTTPS reverse proxy with `ai-account-center dashboard proxy set`. Full setup, including an nginx example, is in the [user guide](docs/user-guide.md#dashboard-sign-in-devices-and-pairing).
- **Sessions you can see:** list and revoke paired trays, sign out other browsers or every device.
- **Safety nets in CI:** a personal-detail guard and credential redaction keep secrets and real identities out of the repo and logs.

### 🧾 Honest numbers

- **Missing ≠ zero.** A reading that didn't arrive is drawn as unavailable.
- **Cached means cached.** A cached reading keeps its real sample time.
- **Resets are honest.** Once a reset time passes, the bar reads "new reading pending" until a fresh one arrives.
- **Failover with proof.** If one computer can't read an account, another computer signed in to the *same verified account* can fill in. Unknown identities are never guessed.

---

## 🏗️ How it works

```mermaid
flowchart LR
  subgraph clients["Clients"]
    web["Browser / phone PWA<br/>Leptos → WebAssembly"]
    mac["Mac menu bar<br/>SwiftUI"]
    win["Windows tray<br/>WPF .NET 10"]
  end
  subgraph server["Dashboard · Rust public listener"]
    api["Authenticated API + WebSocket"]
    usage["Account usage"]
    analytics["Analytics"]
    updates["Update apps"]
    snapshot["Agent usage snapshot"]
  end
  clients --> api
  api --> usage & analytics & updates
  usage -->|"Rust agent, local and over SSH"| providers[("Provider quota<br/>(existing sign-ins)")]
  analytics -->|"read-only Rust agent over SSH"| logs[("CLI logs on<br/>each computer")]
  updates -->|"Rust agent updaters"| apps[("Installed AI apps")]
  usage --> snapshot -->|"usage.json · usage.md · history.json"| folder[("Shared folder")] --> agents["Coding agents"]
```

| Layer | Built with |
| --- | --- |
| Backend | Rust public HTTP and WebSocket listener, native route owners and native Store supervision. |
| Web UI | [Leptos](https://leptos.dev) 0.9 (client-side rendered), compiled from Rust to WebAssembly; installable PWA |
| Mac app | Swift and SwiftUI menu-bar app |
| Windows app | C# and WPF on .NET 10 |
| Collectors and helpers | Rust usage, analytics and update agents over SSH; browser extensions for console sessions |
| Packaging | Bun and npm (local tarball), Docker |

The setup it was built for: a **Linux server** runs the dashboard, and a **Mac** and a **Windows PC** are reached over SSH for Claude desktop profiles, the trays, Analytics and updates. On a single Linux computer you still get the dashboard, Codex and Antigravity usage, local Analytics and every API-key provider. Saved Codex logins and Antigravity profiles need the dashboard on Linux. Deeper reading: [system architecture](docs/system-architecture/index.md).

---

## 🚀 Get started

### What you need

| For | You need |
| --- | --- |
| The dashboard | Node.js 22.13+ or 26 (CI uses 26), [Bun](https://bun.sh/docs/installation) 1.4.4, [Rust](https://rust-lang.org/tools/install/) 1.99.1 with `wasm32-unknown-unknown` and [wasm-pack](https://github.com/wasm-bindgen/wasm-pack#installation) 0.15.1 |
| Usage readings | Your existing provider sign-ins on the computer that owns them, and Python 3 there (`/usr/bin/python3` on Linux and Mac, `python.exe` on Windows) |
| Mac / Windows features | SSH access from the dashboard computer, and Python 3 on the remote computer |
| Saved Codex logins / Antigravity profiles | The dashboard on Linux |
| Mac menu bar | macOS 26+, Xcode 26+ |
| Windows tray | Windows x64, [.NET 10 SDK](https://dotnet.microsoft.com/en-us/download/dotnet/10.0) |
| Browser | Chrome/Edge 112+, Firefox 121+ or Safari/iOS 18.2+, with WebGL2 hardware acceleration |

### 1️⃣ Build

```bash
git clone https://github.com/sittingmongoose/ai-account-center.git
cd ai-account-center
bun install --frozen-lockfile
rustup toolchain install 1.99.1 --profile minimal --target wasm32-unknown-unknown --component rustfmt
cargo install wasm-pack --version 0.15.1 --locked
bun run build:all
```

### 2️⃣ Run

```bash
./scripts/dev-install.sh --npm                 # build, validate and install the `ai-account-center` command
ai-account-center dashboard --host localhost --port 3000 --no-open
```

Open `http://localhost:3000` and use the first-run setup code to set the dashboard username and password.
To run from the checkout, use `bun run dev` (builds first, then starts
`dist/native/ai-account-center dashboard --no-open`).

### 3️⃣ Add accounts

Use **Accounts & Settings → Add account**, or save the Codex login you're already signed in to:

```bash
ai-account-center codex-auth import-default personal
```

### 4️⃣ Install a tray (optional)

```bash
# Mac
cd macos-bar && ./Scripts/package_app.sh && ./Scripts/install_user.sh --launch
```

```powershell
# Windows PowerShell
cd windows-bar; ./scripts/Build.ps1; ./scripts/Install.ps1
```

On first run, give the tray the dashboard address and password once. Guides: [Mac](macos-bar/README.md) · [Windows](windows-bar/README.md).

### 5️⃣ Let your agents see usage (optional)

Setting this up for someone with an agent? Give it [docs/agent-setup.md](docs/agent-setup.md): the whole install, the sign-ins only the person can do, the agents' usage snapshot and T3 Code's usage hub, in order.

For an already configured snapshot folder, install the reader instructions on each agent computer:

```bash
python3 /path/to/shared/folder/aac-usage install-rules   # on each computer your agents use
```

<!-- quickstart-snippet-start -->
## Quick Start (Docker)

From a checkout of [AI Account Center](https://github.com/sittingmongoose/ai-account-center) with a gated Linux release tarball (`sittingmongoose-ai-account-center-8.10.0.tgz`):

```bash
AAC_RELEASE_DIR=/path/to/release/linux AAC_BUILD_COMMIT=<40-hex-release-sha> docker compose -f docker/compose.yaml up -d --build
```

Open `http://localhost:3000`. This packages the gated release tarball (Rust
dashboard, Leptos UI, pinned cross-OS agents, scanners, Cursor readers, and
`dist/build-info.json`) into a minimal Debian runtime with no Node, Bun, or
Python interpreter; it does not download the upstream CCS package or start a
CLIProxy service. `AAC_BUILD_COMMIT` must match the release tarball's
compiled commit and `dist/build-info.json`.
Existing host credentials and usage-collector connections require explicit
configuration; see the Docker deployment guide in this checkout.
<!-- quickstart-snippet-end -->

More: [Docker guide](docker/README.md) · [phone install](docs/user-guide.md#use-it-on-your-phone) · [remote access](docs/user-guide.md#dashboard-sign-in-devices-and-pairing)

---

## ⌨️ Commands

| Command | What it does |
| --- | --- |
| `ai-account-center dashboard` | Run the dashboard (`--host`, `--port`, `--no-open`) |
| `ai-account-center dashboard proxy set --address <ip> --origin <url>` | Trust your HTTPS reverse proxy (`status`, `off`) |
| `ai-account-center dashboard usage-hub` | Manage the T3 hub key |
| `ai-account-center dashboard usage-snapshot` | Manage the shared usage snapshot |
| `ai-account-center dashboard cursor-key` | Manage the Cursor account key |
| `ai-account-center codex-auth import-default <name>` | Save the existing `~/.codex/auth.json` as a named login (`--with-history`, `--force`, `--force-while-running`). Add, sign in again, list and remove are done on the dashboard's Accounts page |
| `ai-account-center antigravity signin <profile>` | Add or re-sign an Antigravity profile on Ubuntu |
| `ai-account-center bar` | Mac: open the paired menu-bar app |

`ai-account-center dashboard --help` has every dashboard option. The older `ccs` command runs the same commands, and **`ccs config` still opens the dashboard**.

Use the dashboard's setup page and Settings for its login. The native commands
above manage usage hub keys, snapshot destinations and Cursor keys.

---

## 📚 Documentation

| Read this | For |
| --- | --- |
| [User guide](docs/user-guide.md) | Every page and control, sign-in flows, phone install, remote access, update and rollback, known limits |
| [Agent setup guide](docs/agent-setup.md) | For an agent installing AAC for someone: build, the human sign-in steps, usage for agents, the T3 Code usage hub |
| [Agent usage snapshot](docs/agent-usage-snapshot.md) | The shared-folder format and reader |
| [Codex saved logins](docs/codex-auth.md) | Saved logins, renewal and removal |
| [System architecture](docs/system-architecture/index.md) | Data, credential and host boundaries |
| [Dashboard (Leptos)](web-dashboard/README.md) | The WebAssembly UI and its licensing |
| [All maintainer docs](docs/README.md) | Everything else |

---

## 🛠️ Development

```bash
bun run validate      # fast tests
bun run test:all      # the full suite
bun run ui:validate   # the compiled Leptos UI matches its sources
```

See [Contributing](CONTRIBUTING.md) and the [test guide](tests/README.md). Never test against your real `~/.ccs/`: point `CCS_HOME` at a temporary folder. Report bugs in [issues](https://github.com/sittingmongoose/ai-account-center/issues); keep tokens, cookies and real account details out of them ([Security](SECURITY.md)).

### How it's built

- **Fast:** forked from CCS on September 30, 2026. Since then: 740+ commits and a net ~288k lines added and ~380k removed against the fork point, turning a CLI router into this product.
- **Polyglot:** ~320k lines of Rust, ~24k of Python, ~16k of Swift and ~13k of C#, plus 426 test files.
- **Agent-built, human-directed:** 529 of those commits are co-authored by AI coding agents (Claude, GPT, Qwen, GLM, Kimi and Muse models) working in parallel. Larger changes get independent reviews from a different model family before they ship.
- **Dogfooded:** the agents that build it run on the accounts it manages, and read their own burn rate from it.

<sub>Counted on October 16, 2026, from the fork point (`f45fa923`, the CCS 8.10.0 release) to commit `7adad8c5`. Line counts are physical lines of tracked files (comments and blank lines included), excluding test files and anything in a `test`, `tests` or `__tests__` folder. Test files are `*.test.*`, `*.spec.*`, `test_*.py` and `*_test.py`.</sub>

---

## 🔄 Coming from CCS?

This is the continuing fork of [CCS](https://github.com/kaitranntt/ccs), now at
[sittingmongoose/ai-account-center](https://github.com/sittingmongoose/ai-account-center).
Your data stays where it is: `~/.ccs/`, `CCS_HOME`, profile and provider IDs, session aliases
and native messaging identities all keep working, and nothing needs renaming. The old
runtime router (`ccsx`, `ccs-codex`, `ccsd`, `ccs-droid`, `ccsxp`) is retired; those commands now
print migration guidance. Unused launcher, hook and shared Claude-config linker code has been removed; existing files stay in place. The trays connect to a dashboard you run separately. Details: [user guide](docs/user-guide.md#existing-ccs-installations).

## 🙏 Attribution and license

The original CCS project was created by **Tam Nhu Tran (Kai)** and the **CCS
Contributors**. Original package author metadata and
`Copyright (c) 2025 CCS Contributors` remain under the unchanged
[MIT license](LICENSE). Upstream source and history remain at
[kaitranntt/ccs](https://github.com/kaitranntt/ccs).

The dashboard's libraries, fonts and icons keep their licences ([dashboard licensing](web-dashboard/README.md#dependencies-and-attribution));
until 2026-11-14 it was drawn with Slint 1.18.1 under its royalty-free license.
Provider artwork keeps its [source and attribution notices](web-dashboard/public/assets/THIRD-PARTY-NOTICES.txt).
Original CCS routing work credited
[claude-code-router](https://github.com/musistudio/claude-code-router), and the
original project used [ClaudeKit](https://claudekit.cc).
[opencode-ccs-sync](https://github.com/JasonLandbridge/opencode-ccs-sync), by
[@JasonLandbridge](https://github.com/JasonLandbridge), serves the original CCS
provider configuration; its credit is kept and does not imply current dashboard integration.
Star history: [original CCS](https://star-history.com/#kaitranntt/ccs&Date).
