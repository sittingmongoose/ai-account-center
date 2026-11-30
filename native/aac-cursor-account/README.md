# aac-cursor-account (standalone package)

The Cursor account's usage events through Cursor sign-in or an API key (DESIGN 17); it runs on the
dashboard's computer only. Like `native/aac-usage`, this crate is **not** a root workspace member (the
repository's `Cargo.toml` excludes it), so
`cargo test -p aac-cursor-account` from the repository root resolves it without its
dev-dependencies and fails in the test targets (TOOL-ISSUES `tools-native-crate-root`).

Run its checks **inside this folder**, against its own `Cargo.lock` and `rust-toolchain.toml`:

```bash
cd native/aac-cursor-account
cargo fmt -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

The dashboard builds it with `bun run cursor-account:build` (`cargo run -p aac-xtask -- build
cursor-account`), which copies the binary into `native/aac-cursor-account/prebuilt/<target>/`; that
path is ignored build output.
