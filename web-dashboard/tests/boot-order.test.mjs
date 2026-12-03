import test from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';

const page = readFileSync(new URL('../leptos/index.html', import.meta.url), 'utf8');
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
const recoveredInstall = at('await installControllers(modules, retained);', recovered);
const recoveredInit = at('await init({ module_or_path: module });', recoveredInstall);

test('the seam is published before the controllers that read it', () => {
  assert.ok(seam < freshInstall, 'globalThis.aacWasm must exist before installControllers() runs');
  assert.ok(seam < recoveredInstall, 'the recovered path installs controllers through the same seam');
});

test('the seam publishes the glue namespace, not the compiled wasm module', () => {
  assert.ok(fresh > 0);
  assert.ok(at('glue = glueModule;', fresh) > fresh, 'the seam must publish the imported namespace');
  assert.ok(!page.includes('glue = module;'), '`module` is the compiled wasm, not the glue namespace');
});

test('the fresh path installs the controllers before it starts the runtime', () => {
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

test('this runtime loads no page module: only a saved older runtime gets a loader for its own (J-02a)', () => {
  for (const [name, file] of [['aacLoadAnalytics', 'frame-analytics.mjs'], ['aacLoadTimeFormat', 'time-format.mjs']]) {
    const install = at(`window.${name} = loader('/${file}'`);
    assert.ok(page.lastIndexOf(`if (retained.has('/${file}'))`, install) > install - 80, `${name} is installed only for a retained copy`);
  }
  assert.ok(at('const selfContained = /\\bexport function aacNoPageModules\\(/.test(await js.text());', recovered - 2000) < recoveredInstall, 'only a runtime that says it loads none starts without them');
  for (const file of ['frame-analytics.mjs', 'time-format.mjs', 'auth-view.mjs', 'transport.mjs', 'computers.mjs']) {
    assert.ok(!existsSync(new URL(`../public/${file}`, import.meta.url)), `public/${file} is retired (J-02a)`);
  }
});
