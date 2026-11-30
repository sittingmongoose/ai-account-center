# aac-usage (standalone package)

The usage-log scanner: one binary, `aac-usage-scan`, on every computer (DESIGN 11). The root
workspace does **not** own this crate (the repository's `Cargo.toml` excludes it), so
`cargo test -p aac-usage` from the repository root resolves it without its dev-dependencies and
fails with `E0433 cannot find module tempfile` in the test targets - nothing to do with the change
under test (TOOL-ISSUES `tools-native-crate-root`).

Run its checks **inside this folder**, against its own `Cargo.lock` and `rust-toolchain.toml`:

```bash
cd native/aac-usage
cargo fmt -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

The dashboard builds it with `bun run usage-scan:build` (`cargo run -p aac-xtask -- build usage-scan`),
which copies the binary into `native/aac-usage/prebuilt/<target>/`; that path is ignored build output,
like the other native crates' prebuilts.
