import { expect, test } from 'bun:test';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

// TOOL-ISSUES `tools-native-crate-root`: `cargo test -p aac-usage` from the repository root resolves
// the excluded native crate without its dev-dependencies and fails with eight `E0433 cannot find
// module tempfile` whatever the change is. The rule is "run the checks inside the crate", and it
// holds only while each native crate keeps its own lock file, toolchain and instructions.
const root = join(import.meta.dir, '../../..');
const native = join(root, 'native');
const crates = readdirSync(native, { withFileTypes: true })
  .filter((entry) => entry.isDirectory() && existsSync(join(native, entry.name, 'Cargo.toml')))
  .map((entry) => entry.name);

test('every native crate is a standalone package with its own lock file and toolchain', () => {
  expect(crates.length).toBeGreaterThan(0);
  for (const crate of crates) {
    for (const file of ['Cargo.lock', 'rust-toolchain.toml', 'README.md']) {
      if (!existsSync(join(native, crate, file))) throw new Error(`native/${crate}/${file} is missing`);
    }
  }
});

test('each native crate README carries the commands that work inside it', () => {
  for (const crate of crates) {
    const readme = readFileSync(join(native, crate, 'README.md'), 'utf8');
    for (const command of ['cargo fmt -- --check', 'cargo clippy --locked --all-targets -- -D warnings', 'cargo test --locked']) {
      if (!readme.includes(command)) throw new Error(`native/${crate}/README.md does not name \`${command}\``);
    }
  }
});

test('the root workspace keeps every native crate out, so -p cannot half-resolve one', () => {
  const manifest = readFileSync(join(root, 'Cargo.toml'), 'utf8');
  const excluded = (/exclude = \[([^\]]*)\]/).exec(manifest)?.[1].replace(/\s+/g, '') ?? '';
  const members = (/members = \[([^\]]*)\]/).exec(manifest)?.[1].replace(/\s+/g, '') ?? '';
  for (const crate of crates) {
    expect(excluded).toContain(`native/${crate}`);
    expect(members).not.toContain(`native/${crate}`);
  }
});

test('AGENTS.md tells a reader to run native crate checks in their own folder', () => {
  const agents = readFileSync(join(root, 'AGENTS.md'), 'utf8');
  expect(agents).toContain('native/*` crates are standalone packages');
  expect(agents).toContain('cd native/aac-usage && cargo fmt -- --check');
});
