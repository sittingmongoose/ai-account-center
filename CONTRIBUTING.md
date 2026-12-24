# Contributing to AI Account Center

Product changes belong in
[sittingmongoose/ai-account-center](https://github.com/sittingmongoose/ai-account-center),
the continuing fork of [CCS](https://github.com/kaitranntt/ccs). Original
authorship, copyright, license and repository history are retained.

## Source setup

Use Node.js 22.13 or newer, including 26 (CI installs 26; Node 22 stays
supported), Bun 1.4.4, Rust 1.99.1 with
`wasm32-unknown-unknown`, and wasm-pack **0.15.1**. Leptos is pinned to
**0.9.0-rc1** in the dashboard crate's manifest and lockfile (`web-dashboard/leptos`).
Install the build tool with `cargo install wasm-pack --version 0.15.1 --locked`.
The dashboard crate's target-specific Cargo configuration keeps SIMD and tail calls off
(WebKit bug 325447 on iOS 27).
The final build preserves internal tail calls and normalizes import/indirect
boundaries for the iOS WebKit pointer-authentication bug;
see [browser requirements](web-dashboard/README.md#build).

The page tests, and with them `bun run ui:validate`, also start `ffmpeg`, `glslangValidator`, `spirv-cross`,
`spirv-opt`, `spirv-dis` and `spirv-val`. On Ubuntu 26.04 install them with
`sudo apt install ffmpeg glslang-tools spirv-cross spirv-tools`; on macOS and Windows the Vulkan SDK contains the
five shader programs. The shader tests' operation limits were measured with glslang 16.2.0 and SPIRV-Tools 2026.1.

```bash
git clone https://github.com/sittingmongoose/ai-account-center.git
cd ai-account-center
bun install --frozen-lockfile
bun run build
dist/native/ai-account-center dashboard
```

The installed command is `ai-account-center dashboard`; `ccs config` remains
compatible. Source builds do not require the upstream npm package.
`scripts/dev-install.sh` packages this checkout and installs its local tarball
into the prefix that already holds `ai-account-center`.

### Deployment lineage

Install only committed builds of `main` that are pushed to `origin/main`.
Order: commit, merge into `main`, push, build, install, restart. Each build
records in `dist/build-info.json` whether `origin/main` contains its commit and
every commit it contains; an installed dashboard records the build it runs in
`~/.ccs/deployed-build.json` and reports that commit. The package `postinstall`
refuses a package that does not record its commit, is not on `origin/main`,
has uncommitted changes, or does not contain the running build, and npm then
keeps the previous installation. `scripts/dev-install.sh` checks the checkout before building.
`AAC_ALLOW_DEPLOY_REGRESSION=1` is only for an intentional rollback or an
emergency. Fixes installed from unmerged branches were otherwise removed by the
next build of `main` (Oct 16 usage deadlines, Oct 18 OpenCode Go access errors,
Oct 20 Muse fallback).

## Source map

| Area | Paths |
| --- | --- |
| CLI, dashboard listener and backend | `crates/` (`aac-http` CLI and listener, native owners) |
| Leptos browser dashboard | `web-dashboard/` (`leptos/` app, `public/` data layer) |
| Native bars | `macos-bar/`, `windows-bar/` |
| Hologram view and its Metal renderer | `web-dashboard/hologram/`, `ios-app/Renderer/`, `ios-app/AAC/Metal/`, `scripts/hologram/` |
| iPhone app and AAC Landscapes for the Mac | `ios-app/`, `macos-landscapes/`, `KitSource/` (landscape demo for test phones) |
| Usage collectors | `crates/aac-agent/`, `crates/aac-providers/`, `crates/aac-files/src/web_session.rs` |
| Explicit app updates | `crates/aac-agent/src/apps/`, `crates/aac-http/src/app_updates/` |
| Source-built container | `docker/Dockerfile`, `docker/compose.yaml` |
| Maintainer guides | [docs/README.md](docs/README.md) |

The root builder produces the dashboard at `dist/ui/`. There is no React/Vite
workspace to install or run. The TypeScript server was deleted on 2026-11-27; every server
piece is Rust. Native clients retain their platform toolchains.

## Preserve account state

Use temporary `CCS_HOME` (or `--config-dir`) fixtures in tests: Rust code resolves the
private directory through `aac_config`'s `private_dir()` (`crates/aac-config/src/lib.rs`),
which reads `--config-dir`, then `CCS_DIR`, then `CCS_HOME`. Do not read or change
a contributor's real private configuration, provider credentials or remote
computer. Keep fixtures sanitized and offline.

The rename preserves `~/.ccs/`, session aliases, profile/provider IDs, environment
settings and native messaging identities. Preserve authentication, origin/session
guards, removal and reset-claim approvals, truthful Analytics, migrations and
rollback.

Retired `ccsx`, `ccs-codex`, `ccsd`, `ccs-droid` and `ccsxp` bins give migration
guidance. Use provider CLIs directly for sessions and AI Account Center for
account management.

## Validation

```bash
bun run test:fast
node --test web-dashboard/tests/*.test.mjs
```

Dashboard changes also need the actual WASM build and its verification:

```bash
bun run build
bun run ui:validate
```

Every Rust build and test uses ONE FRESH target folder PER CHECKOUT
(lows-batch-T1): set `CARGO_TARGET_DIR` to a fresh folder under
`~/aac-lanes/<lane>-target` (or this checkout's own `target/`) and never share
it across worktrees, reviews or lanes — a shared target reuses the base build
and once gave a reviewer a stale false pass. The wasm link's shared cache is
the only exception (see [code standards](docs/code-standards.md)).

The UI gate verifies the Leptos and wasm-bindgen pins, Rust formatting, the
dashboard's node tests, the source and shell fingerprints and the packaged WASM. `build:server` stages the
native binaries into `dist/native/` and records the build lineage; it does
not refresh dashboard assets.

The shipped native binaries build with thin LTO and 16 codegen units, applied
as `CARGO_PROFILE_RELEASE_*` overrides by `crates/aac-xtask/src/build.rs`,
which `build:server` runs. The root `Cargo.toml` keeps its pinned profile:
the agent source fingerprint hashes that file, so a profile edit there breaks
the approved agent pins. `aac-xtask build dashboard` builds the `aac-http`
service and one `ccs` CLI binary; every compatibility name
(`ai-account-center`, the retired bins) is staged from `ccs`, whose
`cli::run` dispatches on `argv[0]`.

For documentation:

```bash
cargo run --locked -p aac-xtask -- check quickstart
cargo run --locked -p aac-xtask -- check docs
```

Native/bridge guides describe their offline checks. Broaden tests when warranted
and state what was verified. Live refresh, app installation, remote writes and
deployment require separate authorization; fixtures do not prove live responses.

## Review and release

Use a focused task branch from `main`, conventional commit
messages and a PR against this fork. Describe behavior, validation and
compatibility effects. Coordinate overlapping files and preserve others' edits.

CI checks the package scripts, the Rust crates and the pinned Leptos inputs. Retired upstream
npm/container/Cloudflare lanes are not AI Account Center publication instructions.
Local packaging is supported; package, release or image publication requires
separate authorization. Do not restore upstream targets or add automation grants.

Report product issues at
[AI Account Center issues](https://github.com/sittingmongoose/ai-account-center/issues).
Keep suspected vulnerabilities and private data out of public issues.

## Attribution

Keep original package author **Tam Nhu Tran (Kai)**, the **CCS Contributors**
copyright and unchanged [MIT license](LICENSE), together with relevant third-party
credits (web-dashboard/public/assets/THIRD-PARTY-NOTICES.txt; Slint's credit is
kept there as history since the Slint UI was retired). Authored historical issue
references retain their original identity; they do not define current commands.
