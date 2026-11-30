# AI Account Center Packaging and Automation

The supported build packages this repository's own source. It does not install
or publish the original upstream CCS npm package or image. The product keeps
repository history and [CHANGELOG.md](../CHANGELOG.md), but the original
development/stable npm, Docker promotion, Cloudflare and notification workflows
are retired.

## Local outputs

- `bun run build:all` builds the locked Leptos 0.9 WASM dashboard (`ui:build`) and the
  server side of `dist/`: the native dashboard binary, the usage scan, the agent and the
  Cursor account helper, then records the build lineage. It does **not** compile the two
  native addons. `build:server` calls `scripts/build-native.js --copy-only` and
  `scripts/build-status-native.js --copy-only`, which copy this platform's module out of
  `crates/aac-store/prebuilt/` and `crates/aac-status/prebuilt/` when it is already there
  and otherwise print that the dashboard runs without stored history (or without Status
  readers) and return without one. `bun run build:all` still exits zero in that case.
- Release packages do not carry the Store and Status addons: the native dashboard links the
  Store and Status code directly, and staging leaves any addon binaries and receipts out.
  `bun run store:build` and `bun run status:build` remain optional producers of local
  addon artifacts for the legacy scripts that still load them. For a package, run
  `bun run build:all`, stage into a new directory with
  `cargo run --locked -p aac-xtask -- release stage <stage>`, then pack from that
  directory with `npm pack --ignore-scripts`. Plain staging checks the native build commit
  and writes the platform's `bin` targets; it does not require the agents. Before packing a
  release, run `cargo run --locked -p aac-xtask -- release stage --verify-release-artifacts <stage>`:
  it refuses a package that lacks any pinned agent or scanner (`Installed package is missing
  trusted agent pins`). The release kit runs the full `release rebuild`, which includes it.
- [dev-install.sh](../scripts/dev-install.sh) builds and validates this checkout,
  creates a local package tarball and installs it on explicit invocation. It
  keeps the tarball for local reinstall/rollback.
- [Docker](../docker/README.md) builds the local dashboard-only image.
- [Mac packaging workflow](../.github/workflows/bar-release.yml) runs manually
  against the repository's current default branch and uploads a source-built
  app artifact. It does not write a GitHub release. The lane is restricted to
  the default branch; use the local Mac build if that branch does not yet contain
  the reviewed product source.

## Validation and publication boundary

[CI](../.github/workflows/ci.yml) and
[Push CI](../.github/workflows/push-ci.yml) validate current product source and
pinned Leptos inputs. Trusted-PR checks and read-only token restrictions remain;
build/unit jobs use GitHub-hosted Ubuntu runners. Linux runs source/unit checks,
while dashboard browser verification is scoped to Mac and Windows.
Cache inputs are root `bun.lock` and `web-dashboard/Cargo.lock`.

There is no active semantic-release or npm publication lane, and the retired
upstream development publication lane has no script entry. Publishing packages,
registry images or external releases requires separate
review/authorization and an actual product target.

## Migration and recovery

Keep existing private `~/.ccs/` state and session aliases. Record the prior local
package/image/app and private configuration backup before changing deployment.
Use the preserved artifact/state for rollback; do not rewrite history or delete
volumes to reverse a program upgrade. Native installers retain their platform
migration safeguards.

Original authored tags, changelog entries and upstream credits remain historical
records. Do not reassign them to the renamed product or restore their old publish
targets as current tooling.

## Remote Update apps rollout

The Rust cut release gate checks each registered Mac and Windows host that
participates in Update apps. For a host with a completed rollout, verify the
staged agent against `config/agent-artifacts.json`. Record the artifact's version
and SHA-256, the matching active catalog entry, and the supervised install
evidence for that host. Verify that the installed agent answers the Update apps
admission handshake.

For each host whose rollout is incomplete, require an actionable setup or
upgrade row and zero installer requests. The Linux gate exercises a missing Mac
pin and an older pinned Windows agent through the real transport client.

```sh
bun test tests/unit/scripts/build-agent.test.ts
cargo test --locked -j2 -p aac-http --test app_updates fixture_transport_and_service_api
```

Keep the admission guard in place for every installer request.

## Dashboard rollback

Stop the dashboard and wait for its process to exit, then install the previous package
tarball and start it against the same CCS home. Disable automatic restart of the outgoing
service during the handoff. A graceful stop drains requests and flushes the final session
state before releasing its claim. Start the restored service only after the stop completes,
then verify `/api/health` and dashboard sign-in.

That install is an intentional rollback, and it needs the override: the running dashboard
keeps its own commit in `~/.ccs/deployed-build.json`
(`crates/aac-files/src/deployed_build.rs`), and `postinstall` refuses a package whose
recorded lineage does not contain that commit (the `running_problem` rule in
`crates/aac-xtask/src/lineage.rs` and `scripts/deploy-lineage.js`). An older tarball never
contains it, so a plain install fails and npm keeps the current installation. Set
`AAC_ALLOW_DEPLOY_REGRESSION=1` for that one install; the refusal message names the same
switch, and [CONTRIBUTING.md](../CONTRIBUTING.md#deployment-lineage) documents it for an
intentional rollback or an emergency. Cross-version rollback to a TypeScript server is no
longer possible: that server was deleted on 2026-11-27.
