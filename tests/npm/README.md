# AI Account Center package tests

The `npm` directory contains package lifecycle, CLI, and metadata tests. They
run with Bun against local source and synthetic private state; running these
suites does not install a package or contact a provider.

## Running

Run from the repository root:

```bash
bun run test:npm
bun test ./tests/npm/cli.test.js
bun test ./tests/npm/postinstall.test.js
```

The [package script](../../package.json) invokes `bun test tests/npm/`. The
[slow bucket](../../crates/aac-xtask/src/test_run.rs) (`aac-xtask test slow`) also includes this directory.
Build artifacts must already be available for the full package suite: the CLI
fixture suite runs the native commands in `dist/native`. `bun run test` builds first,
then runs the root buckets.

## Suites

| File | Current coverage |
| --- | --- |
| [cli.test.js](./cli.test.js) | Nine CLI cases: help, version, dashboard/config aliases, config-directory selection, invalid paths, and retired-command/bin migration behavior |
| [postinstall.test.js](./postinstall.test.js) | Direct execution of local install/uninstall lifecycle scripts, private-directory creation, idempotence, and preservation of existing files and permissions |

## The nine CLI cases

| Case | Assertion |
| --- | --- |
| Root help | Empty invocation and help aliases show AI Account Center's retained commands; `NO_COLOR=1` produces help without ANSI escapes. |
| Version | Version aliases read the current package version and report the selected account configuration path. |
| Dashboard help | `dashboard`, compatible `config`, and their help forms return usage without starting the server. |
| Config-directory selection | A valid `--config-dir` takes precedence in reported configuration paths. |
| Invalid directory | A missing global config directory fails before command execution. |
| Retired commands | Old profile, provider, Docker, API, install/uninstall, and doctor invocations fail with product migration guidance. |
| Retired Codex shell commands | `codex-auth use` and `switch` emit no shell exports; both it and `activate` are retired with a pointer to the dashboard. |
| Five retired launcher bins | `ccsx`, `ccs-codex`, `ccsd`, `ccs-droid`, and `ccsxp` run native migration guidance and write no shell output. |
| Retired self-update | Old self-update forms return migration guidance without invoking package installation; installed-application updates remain a separate product control. |

Every CLI case checks that four synthetic files retain their exact bytes:
`.ccs/config.yaml` with dashboard authentication settings,
`.ccs/codex-profiles.yaml`, `.ccs/profiles.json`, and `.codex/auth.json`.
Build the native entries in `dist/native` before running the suite. Windows
package staging adds `.exe` to each packaged target. The entry points share
the [native CLI parser](../../crates/aac-http/src/cli.rs).

## Lifecycle preservation

The lifecycle suite calls [postinstall.js](../../scripts/postinstall.js) and
[postuninstall.js](../../scripts/postuninstall.js) directly with a temporary
`CCS_HOME`. A fresh install creates only an empty private `.ccs` directory
(mode `0700` on Unix). An explicit `CCS_DIR` selects its own directory.

Repeated install and uninstall calls preserve existing configuration, saved
account files, Claude settings, old hooks, completion files, and migration
markers byte for byte, including their file modes. A file or dangling symlink at
the account-directory path fails without replacement or repair. Uninstall alone
creates or removes no user storage. These checks protect existing state during
migration; they do not install profiles or authorize accounts.

## Isolation and security

Keep these tests offline and use only synthetic data. Isolate `CCS_HOME` and
`CODEX_HOME`, clear or explicitly set inherited `CCS_DIR`, and restore temporary
state after each case. Never read or mutate a real account directory, Claude or
Codex login, SSH key, or desktop credential store.

[Bun's preload](../../bunfig.toml) uses the
[shared isolation helper](../shared/fixtures/test-environment.js). See the
[main test guide](../README.md), storage path resolver,
dashboard authentication tests, and
[security reporting guide](../../SECURITY.md).
