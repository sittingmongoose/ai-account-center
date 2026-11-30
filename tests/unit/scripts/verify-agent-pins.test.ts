import { expect, test } from 'bun:test';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const { checkPins, closurePaths } = require('../../../scripts/verify-agent-pins.js');
const { sourceHash, CRATES, EMBEDDED } = require('../../../scripts/build-agent.js');

const TARGET = 'x86_64-unknown-linux-gnu';
const PINNED_SHA = 'a'.repeat(64);

/** A tree whose agent sources hash to one value, with one pinned prebuilt built from it. */
function pinnedTree() {
  const root = mkdtempSync(join(tmpdir(), 'aac-agent-pins-'));
  const stub = (rel: string, content: string) => {
    mkdirSync(join(root, rel, '..'), { recursive: true });
    writeFileSync(join(root, rel), content);
  };
  for (const rel of ['Cargo.lock', 'rust-toolchain.toml', '.cargo/config.toml']) stub(rel, 'stub\n');
  stub('Cargo.toml', '[workspace]\nmembers = []\n');
  for (const crate of CRATES) {
    stub(`${crate}/Cargo.toml`, `[package]\nname = "${crate.split('/').pop()}"\nversion = "0.1.0"\n`);
    stub(`${crate}/src/lib.rs`, '// fixture\n');
  }
  for (const rel of EMBEDDED) stub(rel, '{}\n');
  stub(
    'config/agent-artifacts.json',
    `${JSON.stringify({
      artifacts: [
        { target: TARGET, version: '0.1.0', sha256: PINNED_SHA, file: `dist/agent/${TARGET}/aac-agent` },
      ],
    })}\n`
  );
  const note = (source: string, sha = PINNED_SHA) => {
    const file = `crates/aac-agent/prebuilt/${TARGET}/aac-agent`;
    stub(file, 'binary\n');
    stub(
      `${file}.json`,
      `${JSON.stringify({ target: TARGET, sha256: sha, size: 7, sourceSha256: source, version: '0.1.0', protocol: 1 })}\n`
    );
  };
  note(sourceHash(root));
  return { root, stub, note };
}

test('a tree whose embedded table changed after the pinned agent was built fails the pin check', () => {
  const tree = pinnedTree();
  try {
    const before = checkPins(tree.root);
    expect(before.ok).toBe(true);
    expect(before.rows.map((row: { state: string }) => row.state)).toEqual(['pinned']);

    // Release 54: computers.json is EMBEDDED, so editing it makes the pinned agent unbuildable here.
    tree.stub('web-dashboard/public/computers.json', '{"computers":[]}\n');
    const after = checkPins(tree.root);
    expect(after.ok).toBe(false);
    expect(after.rows[0].state).toBe('stale');
    expect(after.rows[0].builtFrom).toBe(before.sourceSha256);
    expect(after.sourceSha256).not.toBe(before.sourceSha256);
  } finally {
    rmSync(tree.root, { recursive: true, force: true });
  }
});

test('a pinned target without its prebuilt note is missing, and other bytes than the pin are unpinned', () => {
  const tree = pinnedTree();
  try {
    tree.note(sourceHash(tree.root), 'b'.repeat(64));
    expect(checkPins(tree.root).rows[0].state).toBe('unpinned');

    rmSync(join(tree.root, 'crates/aac-agent/prebuilt', TARGET, 'aac-agent.json'));
    expect(checkPins(tree.root).rows[0].state).toBe('missing');
    expect(checkPins(tree.root).ok).toBe(false);
  } finally {
    rmSync(tree.root, { recursive: true, force: true });
  }
});

test('a catalog that pins no agent cannot pass the pin check', () => {
  const tree = pinnedTree();
  try {
    writeFileSync(join(tree.root, 'config/agent-artifacts.json'), `${JSON.stringify({ artifacts: [] })}\n`);
    expect(checkPins(tree.root)).toMatchObject({ rows: [], ok: false });
  } finally {
    rmSync(tree.root, { recursive: true, force: true });
  }
});

test('the pin check names the whole agent closure, not a crate list', () => {
  const closure = closurePaths();
  for (const crate of CRATES) expect(closure).toContain(`${crate}/src/`);
  for (const rel of EMBEDDED) expect(closure).toContain(rel);
  expect(closure).toContain('web-dashboard/public/computers.json');
});
