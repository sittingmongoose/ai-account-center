// The boot order is the one invariant the page -> wasm seam rests on
// (readonly/PORT-SEAM-DESIGN.md §1.1, §5.1): installControllers() evaluates page modules *before* init() binds the
// instance, and the seam object must exist before any of them evaluates. This reads the entry page; it needs no
// browser, no wasm and no build.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const page = readFileSync(new URL('../leptos/index.html', import.meta.url), 'utf8');
/** The offset of `needle`, failing by name when the page no longer carries it. */
function at(needle, from = 0) {
  const index = page.indexOf(needle, from);
  assert.notEqual(index, -1, `index.html no longer carries ${JSON.stringify(needle)}`);
  return index;
}
const seam = at('globalThis.aacWasm = Object.freeze(');
const fresh = at('const [module, glueModule] = await Promise.all([');
const freshInstall = at('await installControllers();', fresh);
const freshInit = at('await init({ module_or_path: module });', freshInstall);
const recovered = at('const runtime = await modules(pkg + ');
const recoveredInstall = at('await installControllers(modules);', recovered);
const recoveredInit = at('await init({ module_or_path: module });', recoveredInstall);

test('the seam is published before the controllers that read it', () => {
  assert.ok(seam < freshInstall, 'globalThis.aacWasm must exist before installControllers() runs');
  assert.ok(seam < recoveredInstall, 'the recovered path installs controllers through the same seam');
});

test('the seam publishes the glue namespace, not the compiled wasm module', () => {
  // The kit caught this once: `module` is the WebAssembly.Module from Promise.all, and publishing it left the
  // seam with an object that has no exports at all.
  assert.ok(fresh > 0);
  assert.ok(at('glue = glueModule;', fresh) > fresh, 'the seam must publish the imported namespace');
  assert.ok(!page.includes('glue = module;'), '`module` is the compiled wasm, not the glue namespace');
});

test('the fresh path installs the controllers before it starts the runtime', () => {
  // Swapping these two is the failure with the worst symptom: a blank dashboard whose dash.failed() ran.
  assert.ok(freshInstall < freshInit, 'installControllers() must run before init()');
});

test('the recovered path installs the controllers before it starts that runtime', () => {
  assert.ok(recoveredInstall < recoveredInit, 'the recovered runtime starts after its controllers');
});

test('ready resolves inside both init() calls and rejects only when the page cannot start', () => {
  for (const [label, resolved] of [
    ['fresh', at('settle.resolve(globalThis.aacWasm);', freshInit)],
    ['recovered', at('settle.resolve(globalThis.aacWasm);', recoveredInit)],
  ]) {
    assert.ok(resolved > 0, `${label}: ready resolves after init()`);
  }
  const rejected = at('settle.reject(error);');
  assert.ok(rejected > freshInit, 'the seam rejects in the catch that replaces the page');
  assert.ok(
    page.indexOf('recoverRuntime().catch', rejected) < rejected,
    'a recovered runtime resolves the seam instead of rejecting it'
  );
});

test('no top-level await of ready: the two awaited modules would deadlock', () => {
  for (const file of ['frame-session.mjs', 'reset-live.mjs', 'frame-dashboard.mjs', 'frame-analytics.mjs']) {
    const source = readFileSync(new URL(`../public/${file}`, import.meta.url), 'utf8');
    for (const bad of ['await globalThis.aacWasm.ready', 'await aacWasm.ready']) {
      assert.ok(!source.includes(bad), `${file} must not await the seam at module body (${bad})`);
    }
  }
});
