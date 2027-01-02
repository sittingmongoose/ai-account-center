# AI Account Center Packaging and Automation

The supported build packages this repository's own source. It does not install
or publish the original upstream CCS npm package or image. The product keeps
repository history and [CHANGELOG.md](../CHANGELOG.md), but the original
development/stable npm, Docker promotion, Cloudflare and notification workflows
are retired.

## Local outputs

- `bun run build:all` builds the locked Leptos 0.9 WASM dashboard (`ui:build`) and the
  server side of `dist/`: the native dashboard binary, the usage scan, the agent and the
  Cursor account helper, then records the build lineage. The dashboard binary links the
  Store and Status readers, so the build stages no separate addon for them.
- Release packages carry no Store or Status addon: the native dashboard links both crates
  directly, and staging leaves any stray addon binaries out. For a package, run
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
  against the repository's current default branch on a GitHub-hosted macOS
  image (`macos-latest`) and uploads a source-built app artifact. It does not
  write a GitHub release. This repository has no self-hosted runner, so no lane
  may name one. A hosted image is clean on every run and ships several Xcodes,
  so the job selects the newest installed Xcode 26 or later (the package builds
  against macOS 26) and stops with a named error on an older image. The package
  is ad-hoc signed: the lane reads no repository secret and holds no Apple
  credential. A Developer ID and notarized launch would add these encrypted
  secrets, read only by that job, never committed or echoed:
  `CCS_BAR_SIGN_IDENTITY`, the signing certificate and its password
  (`MACOS_CERTIFICATE_P12`, `MACOS_CERTIFICATE_PASSWORD`), and one notarization
  credential set (`APPLE_ID`, `APPLE_TEAM_ID`, `APPLE_APP_PASSWORD`, or
  `AC_KEY_ID`, `AC_ISSUER_ID`, `AC_KEY_P8`). The lane is restricted to
  the default branch; use the local Mac build if that branch does not yet contain
  the reviewed product source.

## Validation and publication boundary

[Push CI](../.github/workflows/push-ci.yml) validates current product source and
pinned Leptos inputs on every push to `main`, on trusted pull requests and on
demand through `workflow_dispatch` for any branch. GitHub mails the account that
started a run when it ends red, so experiments go through
[scripts/github/gh-test](../scripts/github/gh-test): its run is green whenever the
experiment was carried out, and the outcome is in the `RESULT` lines it prints and
in its exit code (0 passed, 1 failed, 2 not carried out). Before a head is checked
for landing, `scripts/github/gh-test fu-<name> --push-ci --logs <folder>` rehearses
every Push CI job except the gate on that exact head, and every job must be
`PASSED`. The rehearsal writes no status and does not replace the check.
One question is asked once per release rather
than with every push: whether a test goes red in the next 45 days, so that a
date cannot stop a release by surprise. [Clock ahead](../.github/workflows/clock-ahead.yml)
builds the dashboard, then asks the four halves of the suite beside each other,
one computer each: `scripts/github/clock-ahead` runs the Rust programs and the
page tests twice, once with the clock as it is and once 45 days ahead, and names
only the tests that are red ahead and green today. The workspace suite is the
longest, so two computers ask its two parts beside each other (`--worker 1/2`
and `--worker 2/2`). It answers as data in `clock-ahead-<half>.json` (kept as an
artifact) and never as a red run, so a date that would stop a release is known
before the release, not by it; its last job says the names that go red ahead, or
`0 named`, how many tests could not be asked and how many were asked. It is
started by hand only, so no push and no rehearsal pays a minute for it, and the
release asks it through `scripts/github/gh-test fu-<name> --clock-ahead --logs
<folder>`, which runs the same four halves on any branch (a hand-started
workflow can be dispatched only once its file is on `main`). To check a branch before
landing, push it as `ci/<name>`: the [CI request workflow](../.github/workflows/ci-request.yml)
runs on `ci/**` pushes and dispatches Push CI and docs parity on that same ref
with the workflow token, so the pre-land checks are triggered by the bot rather
than by a personal token. The request job needs Actions write access to dispatch
those two workflows. GitHub never counts a check from a `workflow_dispatch` run
toward required checks
([troubleshooting required status checks](https://docs.github.com/en/pull-requests/how-tos/merge-and-close-pull-requests/troubleshooting-required-status-checks)),
so each dispatched gate posts a commit status on the commit it checked:
`Land gate: Push CI` from the last step of the CI Gate job, which runs no
repository code, and `Land gate: docs parity` from a separate publisher job that
runs only after the docs parity job succeeds and never checks out or runs the
candidate. Only those two jobs may write commit statuses, and only on
`workflow_dispatch`; every other job, including the docs parity job that builds
the candidate, keeps read-only access. Main requires both statuses, set by the GitHub Actions app, on the exact
commit being landed; a status posted with a personal token does not count. The
lander requires both dispatched runs (Push CI and docs parity, event
`workflow_dispatch`) to succeed on that exact SHA, matched by workflow, event and
head SHA, never by branch or by the request run's success, and both statuses to be
`success` on that SHA, and then fast-forwards main to exactly that commit. If the candidate changes, check the new head the same
way. For an unchanged SHA, re-check by pushing it to a fresh `ci/<name>` ref; a
same-ref push of the same SHA is a no-op and starts no new runs. Use at most 2
fresh `ci/` refs per SHA; after that the lander mails tools-lead and stops. If
either dispatched run is missing on the land SHA 10 minutes after the push, push
the same SHA to a fresh `ci/<name>` ref (within that bound). A `ci/` branch must
never back an open PR, because a PR sync starts runs under the pushing account.
A re-check is never `gh run rerun`, because a rerun makes the person rerunning the
triggering actor. Keep the ref until both dispatched runs finish, and delete a
`ci/` branch only after both runs finish.
Trusted-PR checks and read-only token restrictions remain;
build/unit jobs use GitHub-hosted Ubuntu runners, the Windows jobs use
`windows-latest`, the sign-in tests also run on `macos-latest`, and the Mac packaging lane uses a GitHub-hosted macOS image;
no workflow needs a self-hosted machine.
The Mac sign-in job runs before `main` only: in the rehearsal and in the dispatched
Push CI, whose CI Gate writes no status unless that job succeeded. It is skipped on
the push to `main` and on pull requests, so a shortage of GitHub's Macs cannot turn
`main` red. If the dispatched run finds no Mac, push the same SHA to a fresh
`ci/<name>` ref (within the bound above).
A commit reaches `main` only with both land gate statuses, so the push to `main` does
not check it a second time. The first job of Push CI and of docs parity, `landed`,
reads the statuses of the pushed commit. When the newest `Land gate: Push CI` and
`Land gate: docs parity` were both set to `success` by GitHub Actions, the other jobs
are skipped, except that one computer for each library cache looks whether the cache is
there and compiles and saves it only when it is missing. In every other case (a mark is missing, failed or set by someone else,
GitHub does not answer, or the run is not a push to `main`) every job runs in full and
CI Gate accepts no skipped job.
The Rust workspace tests, the Windows server and Store tests and the dashboard tests run in parts
side by side (`aac-xtask test-part 1/2` as cargo's runner, `ui-validate --part 1/2`). A
test's part follows from its name alone, so the parts together are always the whole.
Documentation examples cannot be listed that way, so they run whole, in jobs that have no parts.
Every job is meant to end within 30 minutes on a slow runner.
Linux runs source/unit checks,
while dashboard browser verification is scoped to Mac and Windows.
Cache inputs are root `bun.lock`, the `Cargo.lock` and `Cargo.toml` files a job builds from (those of
every crate too) and the pinned toolchain. The Rust caches hold only the compiled libraries, never our own crates, and only `main` saves them.

There is no active semantic-release or npm publication lane, and the retired
upstream development publication lane has no script entry. Publishing packages,
registry images or external releases requires separate
review/authorization and an actual product target.

One test cannot run on a hosted runner, because its input is not in the
repository: the pinned case pool for the rules section's placement, which lives
only on the computer that generated it. Run it there, with `AAC_LAYOUT_POOL`
naming the pool file, before a release:

```sh
cargo test --locked -p aac-snapshot --lib placement_pool_matches_the_pinned_cases -- --ignored
```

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
cargo test --locked -p aac-xtask --test build_parity
cargo test --locked -j2 -p aac-http --test it app_updates::fixture_transport_and_service_api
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
`crates/aac-files/src/install_gate.rs`, which `ai-account-center --postinstall` runs). An older tarball never
contains it, so a plain install fails and npm keeps the current installation. Set
`AAC_ALLOW_DEPLOY_REGRESSION=1` for that one install; the refusal message names the same
switch, and [CONTRIBUTING.md](../CONTRIBUTING.md#deployment-lineage) documents it for an
intentional rollback or an emergency. Cross-version rollback to a TypeScript server is no
longer possible: that server was deleted on 2026-11-27.
