# AI Account Center Maintainer Documentation

These guides describe the Rust dashboard, its native owners, native bars
and local source packaging in this continuing CCS fork. Current product source is
[sittingmongoose/ai-account-center](https://github.com/sittingmongoose/ai-account-center).
The original [CCS project](https://github.com/kaitranntt/ccs), authorship,
[MIT license](../LICENSE) and changelog remain historical attribution.

Source, tests and actual build/package inputs define implemented behavior.
Do not restore retired features to satisfy outdated prose.

| Need | Guide |
| --- | --- |
| Everything a user can see and do, remote access, update and rollback | [User guide](user-guide.md) |
| Source ownership and current inputs | [Codebase summary](codebase-summary.md) |
| Engineering and validation | [Code standards](code-standards.md) |
| Designing a game for the folded display, calibration and experiments | [Duo scene design notes](duo-scene-design.md) |
| Data/credential boundaries | [System architecture](system-architecture/index.md) |
| Exact-grant reset backend, confirmation and audit | [Reset claims](reset-claims.md) |
| Existing provider collectors | [Provider flows](system-architecture/provider-flows.md) |
| Codex saved logins and renewal | [Codex account contract](codex-auth.md); [activation (retired)](activate-in-place.md) |
| An agent setting AAC up for someone, start to finish | [Agent setup guide](agent-setup.md) |
| Quota bars in T3 Code (read-only CLIProxyAPI-compatible hub) | [T3 usage hub](t3-usage-hub.md) |
| Account usage, pace and history for any agent (shared folder) | [Agent usage snapshot](agent-usage-snapshot.md) |
| Claude Code sign-ins renewed before they end, on every computer | [Agent usage snapshot](agent-usage-snapshot.md) |
| Product scope | [Product overview](project-overview-pdr.md) |
| Current work | [Project direction](project-roadmap.md) |
| Local packaging and retained automation | [Release process](release-process.md) |
| Dashboard runtime, routing and offline checks (migration record) | [Rust service](rust-service.md) |
| Config root shapes (the retired TS loader and the Rust loader) | [Config migration](config-migration.md) |
| Structured diagnostics | [Logging contract](logging-contract.md) |
| History database (usage readings built; later phases designed) | [Store](store.md) |
| Source-tree measurements | Hardening method |
| Leptos UI and licensing | [Dashboard guide](../web-dashboard/README.md) |
| Native clients | [Mac](../macos-bar/README.md), [Windows](../windows-bar/README.md) |
| Container deployment | [Docker guide](../docker/README.md) |

The primary command is `ai-account-center dashboard`; `ccs config` remains a
compatibility alias. Private `~/.ccs/` data and session/profile aliases remain
unchanged. Retired runtime/proxy/tooling guides are available in Git history;
upstream docs are not the current product's deployment instructions.

Verify documentation with `cargo run --locked -p aac-xtask -- check quickstart` and
`cargo run --locked -p aac-xtask -- check docs`. Keep relative source links current.
Generated hardening reports must be regenerated from the current source using
their owning script; old validation totals are not proof of the current build.

Approval-token implementation choice for new guarded actions: [approval tokens](approval-tokens.md).
Analytics vocabulary and storage compatibility: [Analytics tools](analytics-tools.md).
