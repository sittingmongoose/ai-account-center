import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const page = readFileSync(new URL('../leptos/index.html', import.meta.url), 'utf8');
const begin = page.indexOf('const recoverRuntime = async () => {');
const end = page.indexOf('\n      };', begin) + '\n      };'.length;
assert.ok(begin > 0 && end > begin, 'index.html defines recoverRuntime');
const source = page.slice(begin, end);

const ORIGIN = 'http://127.0.0.1:4000';
const LEGACY_GLUE = 'export default async function init() {}\nexport function hostLabelsJson() { return "[]"; }\n';
const SELF_CONTAINED_GLUE = LEGACY_GLUE + 'export function aacNoPageModules() { const ret = wasm.aacNoPageModules(); return ret !== 0; }\n';

const response = (body, type = 'text/javascript') => ({
  ok: true,
  headers: { get: (name) => (name.toLowerCase() === 'content-type' ? type : null) },
  text: async () => body,
  arrayBuffer: async () => new TextEncoder().encode(body).buffer,
});

function generation(id, { glue = LEGACY_GLUE, modules = [], hologram = [] } = {}) {
  const pkg = `/pkg/${id}`;
  const files = new Map([
    [`${pkg}/aac_web_bg.wasm`, response(id, 'application/wasm')],
    [`${pkg}/aac_web.js`, response(glue)],
    ['/app/index.html', response(`${hologram.length ? 'aacLoadHologram' : ''}${hologram.length > 2 ? ' aacLoadLandscapes' : ''}${JSON.stringify(hologram)}<link rel="stylesheet" href="/app/app.css?v=${id}"><script src="${pkg}/aac_web.js">`, 'text/html')],
    [`/app/app.css?v=${id}`, response('body{}', 'text/css')],
  ]);
  for (const name of modules) files.set(name, response('export const page = 1;\n'));
  const key = (k) => { const url = new URL(typeof k === 'string' ? k : k.url, ORIGIN); return url.pathname + url.search; };
  return {
    id,
    keys: async () => [...files.keys()].map((path) => ({ url: ORIGIN + path })),
    match: async (k) => files.get(key(k)),
  };
}

async function recover(generations) {
  const started = [];
  let installed = null;
  const caches = {
    keys: async () => generations.map((g) => `aac-shell-${g.id}`),
    open: async (name) => generations.find((g) => `aac-shell-${g.id}` === name),
  };
  const cachedModules = (cache) => {
    const load = async (address) => {
      if (!(await cache.match(address))?.ok) throw new Error('A retained dependency is missing: ' + address);
      return { default: async ({ module_or_path }) => { started.push(module_or_path); } };
    };
    load.prepare = async (address) => {
      if (!(await cache.match(address))?.ok) throw new Error('A retained dependency is missing: ' + address);
      return 'blob:' + address;
    };
    return load;
  };
  const make = new Function(
    'window', 'caches', 'location', 'WebAssembly', 'cachedModules', 'retainedStyle', 'installControllers',
    'startPage', 'history', 'document', 'settle', 'console',
    `let glue = null;\n${source}\nreturn recoverRuntime;`,
  );
  const recoverRuntime = make(
    { caches }, caches, { origin: ORIGIN, search: '', hash: '' },
    { compile: async (bytes) => 'wasm:' + new TextDecoder().decode(bytes) },
    cachedModules, async () => {}, async (_modules, retained) => { installed = [...(retained ?? [])].sort(); },
    'analytics', { state: null, replaceState() {} }, { querySelector: () => null, getElementById: () => null },
    { resolve() {} }, { warn() {} },
  );
  const ok = await recoverRuntime();
  return { ok, started, installed };
}

test('an older runtime missing frame-analytics.mjs is passed over for the next complete generation', async () => {
  const incomplete = generation('aaaaaaaaaaaa', { modules: ['/time-format.mjs'] });
  const complete = generation('bbbbbbbbbbbb', { modules: ['/time-format.mjs', '/frame-analytics.mjs'] });
  const result = await recover([incomplete, complete]);
  assert.equal(result.ok, true);
  assert.deepEqual(result.started, ['wasm:bbbbbbbbbbbb'], 'the complete generation starts, not the first one');
  assert.deepEqual(result.installed, ['/frame-analytics.mjs', '/time-format.mjs'], 'with both of its page modules');
});

test('an older runtime missing time-format.mjs is passed over too', async () => {
  const incomplete = generation('aaaaaaaaaaaa', { modules: ['/frame-analytics.mjs'] });
  const complete = generation('bbbbbbbbbbbb', { modules: ['/time-format.mjs', '/frame-analytics.mjs'] });
  const result = await recover([incomplete, complete]);
  assert.deepEqual(result.started, ['wasm:bbbbbbbbbbbb']);
});

test('no complete older generation: nothing is started', async () => {
  const result = await recover([generation('aaaaaaaaaaaa'), generation('bbbbbbbbbbbb', { modules: ['/time-format.mjs'] })]);
  assert.equal(result.ok, false);
  assert.deepEqual(result.started, []);
});

test('a runtime from J-02a on loads no page module: it starts from a copy that holds none', async () => {
  const selfContained = generation('cccccccccccc', { glue: SELF_CONTAINED_GLUE });
  const result = await recover([selfContained]);
  assert.equal(result.ok, true);
  assert.deepEqual(result.started, ['wasm:cccccccccccc']);
  assert.deepEqual(result.installed, [], 'and gets no page-module loader');
});

test('a runtime from J-02a on ignores page modules its copy still holds', async () => {
  const selfContained = generation('cccccccccccc', { glue: SELF_CONTAINED_GLUE, modules: ['/time-format.mjs', '/frame-analytics.mjs'] });
  const result = await recover([selfContained]);
  assert.deepEqual(result.started, ['wasm:cccccccccccc']);
  assert.deepEqual(result.installed, []);
});

test('a saved hologram uses the modules named by its own page and skips incomplete generations', async () => {
  const hologram = ['/pkg/010101010101/hologram.mjs', '/pkg/020202020202/detector.mjs'];
  const saved = { glue: SELF_CONTAINED_GLUE, hologram };
  const result = await recover([
    generation('aaaaaaaaaaaa', { ...saved, modules: [hologram[0]] }),
    generation('bbbbbbbbbbbb', { ...saved, modules: [hologram[1]] }),
    generation('cccccccccccc', { ...saved, modules: [...hologram, '/pkg/030303030303/detector.mjs'] }),
  ]);
  assert.deepEqual(result.started, ['wasm:cccccccccccc']);
  assert.deepEqual(result.installed, hologram);
});

test('a saved split presentation never mixes an incomplete score or gallery with another shell', async () => {
  const hologram=['hologram','detector','landscapes','scenery','acoustics'].map((name,i)=>'/pkg/'+String(i+1).repeat(12)+'/'+name+'.mjs');
  const saved={glue:SELF_CONTAINED_GLUE,hologram};
  for(const path of hologram) {
    const result=await recover([
      generation('aaaaaaaaaaaa',{...saved,modules:hologram.filter(p=>p!==path)}),
      generation('bbbbbbbbbbbb',{...saved,modules:hologram}),
    ]);
    assert.deepEqual(result.started,['wasm:bbbbbbbbbbbb']);
    assert.deepEqual(result.installed,hologram);
  }
});

test('fresh and saved hologram loaders defer both imports and share the local detector for model requests', async () => {
  const start = page.indexOf('const installControllers =');
  const end = page.indexOf('const cachedModules =', start);
  const fresh = ['/pkg/010101010101/hologram.mjs', '/pkg/020202020202/detector.mjs'];
  const saved = fresh.map(path => path.replaceAll('0', 'f'));
  const loader = page.slice(start, end).replace('{{HOLOGRAM}}', fresh[0]).replace('{{DETECTOR}}', fresh[1]);
  const window = {};
  const install = new Function('window', 'location', loader + 'return installControllers;')(window, { search: '' });
  for (const [paths, retained] of [[fresh, undefined], [saved, new Set(saved)]]) {
    const calls = [];
    await install(async path => {
      calls.push(path);
      return { path, aacHologramModel: name => path + '#' + name };
    }, retained);
    assert.deepEqual(calls, []);
    assert.equal((await window.aacLoadHologram()).path, paths[0]);
    assert.deepEqual(calls, [paths[0]]);
    const detector = window.aacLoadDetector();
    assert.equal(await window.aacHologramModel('landmarks'), paths[1] + '#landmarks');
    assert.equal((await detector).path, paths[1]);
    assert.deepEqual(calls, paths);
  }
  await install(async () => assert.fail('legacy copy requested a module'), new Set());
  assert.equal(window.aacLoadHologram, undefined);
  assert.equal(window.aacLoadDetector, undefined);
  assert.equal(window.aacHologramModel, undefined);
});
