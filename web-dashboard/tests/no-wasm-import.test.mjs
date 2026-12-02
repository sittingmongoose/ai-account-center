// Rule A1 of the page -> wasm seam (readonly/PORT-SEAM-DESIGN.md §3.1, §5.2): a page module may capture
// globalThis.aacWasm while its body evaluates, but it must never read a table there, because installControllers()
// evaluates those bodies before init() binds the instance. This imports every packaged page module with no seam at
// all, which is the strictest version of the rule: a table read at module body fails here, naming the file.
import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const dir = new URL('../public/', import.meta.url);
// No wasm, no seam: what a module body sees before index.html publishes anything.
delete globalThis.aacWasm;

const modules = readdirSync(dir)
  .filter((file) => file.endsWith('.mjs'))
  .sort();

test('every page module loads with no wasm seam published', async () => {
  // The floor catches an empty or missing public dir; after the dead data modules and
  // transport.mjs retired, the remaining packaged page modules are the Analytics frame,
  // the time/account readers and the computer table: four.
  assert.ok(modules.length >= 4, `expected the packaged page modules, found ${modules.length}`);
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
  // The rule is only worth a test if the test can see a violation: the same loop over a module that reads the seam
  // at body must fail, and the message must name it.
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
