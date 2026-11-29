import { expect, test } from 'bun:test';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const { verifyDist, sourceHash, CRATES, EMBEDDED } = require('../../../scripts/build-agent.js');
const catalog = require('../../../config/agent-artifacts.json') as {
  artifacts: { target: string; file: string }[];
};

test('the bundle agent verifier reads the active catalog', () => {
  const dir = mkdtempSync(join(tmpdir(), 'aac-agent-package-'));
  try {
    writeFileSync(join(dir, 'manifest.json'), JSON.stringify({ name: 'aac-agent', targets: {} }));
    expect(verifyDist(dir)).toEqual({
      present: true,
      targets: [],
      missing: catalog.artifacts
        .filter((artifact) => artifact.file.startsWith('dist/agent/'))
        .map((artifact) => artifact.target),
    });
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('changing only the Antigravity column table changes the agent source hash', () => {
  const dir = mkdtempSync(join(tmpdir(), 'aac-agent-fingerprint-'));
  try {
    const stub = (rel: string, content: string) => {
      mkdirSync(join(dir, rel, '..'), { recursive: true });
      writeFileSync(join(dir, rel), content);
    };
    for (const rel of ['Cargo.toml', 'Cargo.lock', 'rust-toolchain.toml', '.cargo/config.toml'])
      stub(rel, 'stub\n');
    for (const crate of CRATES) mkdirSync(join(dir, crate, 'src'), { recursive: true });
    for (const rel of EMBEDDED) stub(rel, 'stub\n');
    const table = 'config/tables/antigravity-columns.json';
    const real = readFileSync(join(__dirname, '../../..', table), 'utf8');
    writeFileSync(join(dir, table), real);
    const before = sourceHash(dir);
    const changed = JSON.parse(real);
    changed.columns[0].label = `${changed.columns[0].label} (probe)`;
    writeFileSync(join(dir, table), JSON.stringify(changed, null, 2));
    expect(sourceHash(dir)).not.toBe(before);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('unrelated Cargo.lock changes do not change the agent source hash, while agent-closure changes do', () => {
  const dir = mkdtempSync(join(tmpdir(), 'aac-agent-lock-scope-'));
  try {
    const stub = (rel: string, content: string) => {
      mkdirSync(join(dir, rel, '..'), { recursive: true });
      writeFileSync(join(dir, rel), content);
    };
    for (const rel of ['Cargo.toml', 'rust-toolchain.toml', '.cargo/config.toml']) stub(rel, 'stub\n');
    for (const crate of CRATES) {
      stub(`${crate}/Cargo.toml`, `[package]\nname = "${crate.split('/').pop()}"\nversion = "0.1.0"\n`);
      stub(`${crate}/src/lib.rs`, '// fixture\n');
    }
    for (const rel of EMBEDDED) stub(rel, 'stub\n');

    const baseLock = [
      'version = 4',
      '',
      '[[package]]',
      'name = "aac-agent"',
      'version = "0.1.0"',
      'dependencies = [',
      ' "aac-config",',
      ' "aac-core",',
      ']',
      '',
      '[[package]]',
      'name = "aac-config"',
      'version = "0.1.0"',
      'dependencies = [',
      ' "dev-only-yaml",',
      ']',
      '',
      '[[package]]',
      'name = "aac-core"',
      'version = "0.1.0"',
      'dependencies = [',
      ' "shared-dep",',
      ']',
      '',
      '[[package]]',
      'name = "aac-http"',
      'version = "0.1.0"',
      'dependencies = [',
      ' "aac-core",',
      ']',
      '',
      '[[package]]',
      'name = "dev-only-yaml"',
      'version = "0.1.0"',
      'source = "registry+https://github.com/rust-lang/crates.io-index"',
      'checksum = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"',
      '',
      '[[package]]',
      'name = "shared-dep"',
      'version = "1.0.0"',
      'source = "registry+https://github.com/rust-lang/crates.io-index"',
      'checksum = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"',
      '',
    ].join('\n');
    stub('Cargo.lock', baseLock);
    const baseline = sourceHash(dir);

    // Unrelated workspace dep (aac-http -> tikv-jemallocator), dev-only workspace dep edit
    // (aac-config -> extra-yaml), and a second version of shared-dep in aac-views that causes
    // Cargo to disambiguate `"shared-dep"` -> `"shared-dep 1.0.0"` in aac-core.
    const unrelatedLock = [
      'version = 4',
      '',
      '[[package]]',
      'name = "aac-agent"',
      'version = "0.1.0"',
      'dependencies = [',
      ' "aac-config",',
      ' "aac-core",',
      ']',
      '',
      '[[package]]',
      'name = "aac-config"',
      'version = "0.1.0"',
      'dependencies = [',
      ' "dev-only-yaml",',
      ' "extra-yaml",',
      ']',
      '',
      '[[package]]',
      'name = "aac-core"',
      'version = "0.1.0"',
      'dependencies = [',
      ' "shared-dep 1.0.0",',
      ']',
      '',
      '[[package]]',
      'name = "aac-http"',
      'version = "0.1.0"',
      'dependencies = [',
      ' "aac-core",',
      ' "tikv-jemallocator",',
      ']',
      '',
      '[[package]]',
      'name = "aac-views"',
      'version = "0.1.0"',
      'dependencies = [',
      ' "shared-dep 0.9.0",',
      ']',
      '',
      '[[package]]',
      'name = "dev-only-yaml"',
      'version = "0.2.0"',
      'source = "registry+https://github.com/rust-lang/crates.io-index"',
      'checksum = "1111111111111111111111111111111111111111111111111111111111111111"',
      '',
      '[[package]]',
      'name = "extra-yaml"',
      'version = "0.1.0"',
      'source = "registry+https://github.com/rust-lang/crates.io-index"',
      'checksum = "2222222222222222222222222222222222222222222222222222222222222222"',
      '',
      '[[package]]',
      'name = "shared-dep"',
      'version = "0.9.0"',
      'source = "registry+https://github.com/rust-lang/crates.io-index"',
      'checksum = "3333333333333333333333333333333333333333333333333333333333333333"',
      '',
      '[[package]]',
      'name = "shared-dep"',
      'version = "1.0.0"',
      'source = "registry+https://github.com/rust-lang/crates.io-index"',
      'checksum = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"',
      '',
      '[[package]]',
      'name = "tikv-jemallocator"',
      'version = "0.6.0"',
      'source = "registry+https://github.com/rust-lang/crates.io-index"',
      'checksum = "4444444444444444444444444444444444444444444444444444444444444444"',
      '',
    ].join('\r\n');
    stub('Cargo.lock', unrelatedLock);
    expect(sourceHash(dir)).toBe(baseline);

    // Changing a transitive dependency inside the agent closure MUST change the hash.
    const agentDepChanged = baseLock.replace(
      'checksum = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"',
      'checksum = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"'
    );
    stub('Cargo.lock', agentDepChanged);
    expect(sourceHash(dir)).not.toBe(baseline);

    // Restoring Cargo.lock restores the exact baseline, and editing an agent-closure source file
    // MUST change the hash.
    stub('Cargo.lock', baseLock);
    expect(sourceHash(dir)).toBe(baseline);
    stub('crates/aac-core/src/lib.rs', '// changed\n');
    expect(sourceHash(dir)).not.toBe(baseline);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
