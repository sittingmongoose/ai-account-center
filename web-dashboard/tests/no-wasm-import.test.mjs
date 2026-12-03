import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const dir = new URL('../public/', import.meta.url);
delete globalThis.aacWasm;

const modules = readdirSync(dir)
  .filter((file) => file.endsWith('.mjs'))
  .sort();

test('every page module loads with no wasm seam published', async () => {
  assert.ok(readdirSync(dir).includes('sw.js'), 'the packaged public dir is present');
  for (const file of modules) {
    const url = pathToFileURL(new URL(file, dir).pathname).href;
    try {
      await import(url);
    } catch (error) {
      assert.fail(`${file} does not load without globalThis.aacWasm: ${error.message}`);
    }
  }
});

test('a module body that reads a table is named, not silently accepted', async () => {
  const probeDir = mkdtempSync(path.join(os.tmpdir(), 'aac-seam-probe-'));
  const probe = path.join(probeDir, 'seam-probe.mjs');
  writeFileSync(
    probe,
    "export const labels = globalThis.aacWasm.exports.hostLabels();\n"
  );
  try {
    await assert.rejects(import(pathToFileURL(probe).href), /aacWasm|undefined/);
  } finally {
    rmSync(probeDir, { recursive: true, force: true });
  }
});
