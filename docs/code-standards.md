# AI Account Center Code Standards

Enforced source configuration and tests take precedence over prose. Use the
existing [package scripts](../package.json), `cargo fmt` and clippy on the
crates you touch, and the [commitlint](../commitlint.config.cjs) contract.

## Boundaries

Keep the public dashboard and native service owners in Rust, web presentation
in Leptos 0.9 and native bars in Swift/WPF. There is no TypeScript server left to
stay compatible with; the only JavaScript that ships is the browser data layer
under `web-dashboard/public/`. Reuse existing account DTOs, browser helpers and
guard services.
Do not introduce a runtime dispatcher or resurrect React/Vite to solve a view
change. Keep imports within the domain that owns the behavior.

Use narrow types at untrusted API/provider boundaries. Keep unknown values null
or unavailable instead of inventing zeros. Preserve genuine signed balances,
overages, reset times, separate expiration and sample provenance. Analytics
quota snapshots are not additive token totals.

## Private state and mutation

Resolve private paths through `aac_config` and `aac_files::path`.
Test with temporary `CCS_HOME`; preserve `~/.ccs/`, session/profile aliases and
native host identities. Keep tokens, cookies and raw provider payloads out of
logs, fixtures and client models.

Preserve authentication/origin/session checks, removal and reset-claim approvals,
identity-bound caches, private atomic writes, migrations
and rollback. Polling and startup must not launch app updates or mutate accounts.

### No personal details in the repository

The repository is public. Docs, comments, fixtures and examples use neutral
placeholders: profile names such as `work`, `personal`, `alt` or `plum`, hosts
such as `mac-host`, `windows-host` and `ubuntu-host`, emails such as `user@example.com`,
private addresses such as `192.168.10.x`, and `192.0.2.x` for documentation
addresses. Never use a real account, computer, email, home path or home-network
address.

The only Nas1 names that belong in the repository are the product's fixed SSH
alias `nas1-agent` and the label "Nas1" for the second Ubuntu computer; they are
part of the product contract. That computer's real hostname, addresses and paths
outside the usual `$HOME` conventions never appear, and no configurable host or
alias is added for it.

[personal-detail-guard](../crates/aac-xtask/src/guards.rs) enforces this. It
keeps only SHA-256 hashes of the blocked lowercased words and IPv4 /24 prefixes,
hashes every word and address prefix in each tracked text file (binary files and
`node_modules` are skipped) and fails on a match. It runs in the pre-push CI
parity gate and in CI (`bun run check:personal`, about 2 s). To block another
value, add its hash; never write the value itself. Product code that still
depends on a value is listed in the guard's allowlist with an exact count.

## Verification

Run focused offline tests and the relevant package-script or `cargo test` gate. Dashboard changes
need the actual [Leptos build](../crates/aac-xtask/src/ui.rs) and
[UI validation](../crates/aac-xtask/src/ui.rs), including the source fingerprint.
Native/bridge changes use their platform checks. Do not silently substitute
fixtures for live provider evidence.

The release wasm build ends in a multi-GB link, so the builder runs only one
at a time per computer: it locks
`${XDG_CACHE_HOME:-~/.cache}/ai-account-center/ui-build.lock`, waits up to
`AAC_UI_BUILD_LOCK_WAIT_S` seconds (default 600) and then fails with "UI build
lane busy". Unless `CARGO_TARGET_DIR` is set, the wasm link compiles into the
shared `ai-account-center/cargo-target-wasm` folder in that cache, so a fresh
worktree reuses earlier work; the output still lands in the worktree's own
`pkg` and `dist/ui`. That shared wasm cache is the one exception: it is only
incremental objects behind the build lock, and `pkg` and `dist/ui` stay
worktree-local.

Every other Rust build and test uses ONE FRESH target folder PER CHECKOUT
(lows-batch-T1). Never point reviews, lanes or `cargo test` at another
checkout's `CARGO_TARGET_DIR`: a shared target silently reuses the base build
and once gave a reviewer a stale false pass. Use a fresh per-checkout folder
(for example `~/aac-lanes/<lane>-target`) and `CARGO_TARGET_DIR` explicitly.

The [contributor guide](../CONTRIBUTING.md) defines current commands. Document
what changed, why and what was verified. Packaging, provider refresh, remote
writes and publication are distinct actions requiring the appropriate scope.
Keep original authorship, LICENSE/copyright notices and the third-party notices intact.
