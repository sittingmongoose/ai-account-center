import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';

const page = readFileSync(new URL('../leptos/index.html', import.meta.url), 'utf8');
const defined = (name) => {
  const begin = page.indexOf(`const ${name} = async `);
  const end = page.indexOf('\n      };', begin) + '\n      };'.length;
  assert.ok(begin > 0 && end > begin, `index.html defines ${name}`);
  return page.slice(begin, end);
};
const source = defined('sceneFile') + defined('recoverRuntime');

const ORIGIN = 'http://127.0.0.1:4000';
const LEGACY_GLUE = 'export default async function init() {}\nexport function hostLabelsJson() { return "[]"; }\n';
const SELF_CONTAINED_GLUE = LEGACY_GLUE + 'export function aacNoPageModules() { const ret = wasm.aacNoPageModules(); return ret !== 0; }\n';

const response = (body, type = 'text/javascript') => ({
  ok: true,
  headers: { get: (name) => (name.toLowerCase() === 'content-type' ? type : null) },
  text: async () => body,
  arrayBuffer: async () => new TextEncoder().encode(body).buffer,
});

function generation(id, { glue = LEGACY_GLUE, modules = [], hologram = [], stamp = '', recordings } = {}) {
  const pkg = `/pkg/${id}`;
  const files = new Map([
    [`${pkg}/aac_web_bg.wasm`, response(id, 'application/wasm')],
    [`${pkg}/aac_web.js`, response(glue)],
    ['/app/index.html', response(`${hologram.length ? 'aacLoadHologram' : ''}${hologram.length > 2 ? ' aacLoadLandscapes' : ''}${JSON.stringify(hologram)}${recordings ? `<meta name="aac-landscape-recordings" content='${JSON.stringify(recordings)}' />` : ''}<link rel="stylesheet" href="/app/app.css?v=${id}"><script src="${pkg}/aac_web.js"${stamp && ` data-aac-page="${stamp}"`}>`, 'text/html')],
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

async function recover(generations, { stored = new Map(), server = async () => ({ ok: false }) } = {}) {
  const started = [];
  let installed = null, load = null;
  const preload = { href: '/pkg/ffffffffffff/aac_web.js', dataset: { aacPage: 'eeeeeeeeeeee' } };
  const recordings = { content: '["/pkg/dddddddddddd/touch.mp3"]' };
  const elements = { 'link[rel="modulepreload"]': preload, 'meta[name="aac-landscape-recordings"]': recordings };
  const caches = {
    keys: async () => generations.map((g) => `aac-shell-${g.id}`),
    open: async (name) => generations.find((g) => `aac-shell-${g.id}` === name),
    match: async (address) => stored.get(new URL(address).pathname),
  };
  const cachedModules = (cache) => {
    const prepare = async (address) => {
      const response = await cache.match(ORIGIN + address);
      if (!response?.ok) throw new Error('A retained dependency is missing: ' + address);
      return response.text();
    };
    const load = async (address) => ({
      source: await prepare(address), default: async ({ module_or_path }) => { started.push(module_or_path); },
    });
    load.prepare = prepare;
    return load;
  };
  const make = new Function(
    'window', 'caches', 'location', 'WebAssembly', 'cachedModules', 'retainedStyle', 'installControllers',
    'startPage', 'history', 'document', 'settle', 'console', 'fetch',
    `let glue = null;\n${source}\nreturn recoverRuntime;`,
  );
  const recoverRuntime = make(
    { caches }, caches, { origin: ORIGIN, search: '', hash: '' },
    { compile: async (bytes) => 'wasm:' + new TextDecoder().decode(bytes) },
    cachedModules, async () => {}, async (modules, retained) => { load = modules; installed = [...(retained ?? [])].sort(); },
    'analytics', { state: null, replaceState() {} }, { querySelector: (selector) => elements[selector] ?? null, getElementById: () => null },
    { resolve() {} }, { warn() {} }, (address) => server(new URL(address).pathname),
  );
  const ok = await recoverRuntime();
  return { ok, started, installed, load, names: { href: preload.href, page: preload.dataset.aacPage, recordings: JSON.parse(recordings.content) } };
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

const sceneNames = ['hologram', 'detector', 'landscapes', 'scenery', 'acoustics'];
const code = (name) => `export const scene = '${name}';`;
const hologram = sceneNames.map((name) => `/pkg/${createHash('sha256').update(code(name)).digest('hex').slice(0, 12)}/${name}.mjs`);

test('a saved app starts without its scene files and opens each from an intact copy: the saved one, else the one of the server', async () => {
  const saved = generation('cccccccccccc', { glue: SELF_CONTAINED_GLUE, hologram });
  const [controller, detector, landscapes, scenery, acoustics] = hologram;
  const asked = [];
  const result = await recover([saved], {
    stored: new Map([
      [controller, new Response('an older copy')], [landscapes, new Response(code('landscapes'))], [scenery, new Response('damaged')],
    ]),
    server: async (path) => {
      asked.push(path);
      if (path === scenery) throw new TypeError('offline');
      const name = { [controller]: 'hologram', [detector]: 'detector' }[path];
      return name ? new Response(code(name)) : new Response('Not found', { status: 404 });
    },
  });
  assert.deepEqual(result.started, ['wasm:cccccccccccc']);
  assert.deepEqual(result.installed, [...hologram].sort());
  assert.deepEqual(asked, [], 'a start needs no scene file');
  assert.equal((await result.load(controller)).source, code('hologram'));
  assert.equal((await result.load(detector)).source, code('detector'));
  assert.equal((await result.load(landscapes)).source, code('landscapes'));
  await assert.rejects(result.load(scenery), /A retained dependency is missing/);
  await assert.rejects(result.load(acoustics), /A retained dependency is missing/);
  assert.deepEqual(asked, hologram.filter((path) => path !== landscapes), 'an intact saved file needs no server');
});

test("another release's file under a scene address never runs, whether or not the right one is saved", async () => {
  const [controller, detector] = hologram;
  const result = await recover([generation('cccccccccccc', { glue: SELF_CONTAINED_GLUE, hologram })], {
    stored: new Map([[controller, new Response(code('hologram'))]]),
    server: async () => new Response("export const scene = 'of another release';"),
  });
  assert.equal((await result.load(controller)).source, code('hologram'));
  await assert.rejects(result.load(detector), /A retained dependency is missing/);
});

test('the page takes the names of the release it recovers: its runtime, its identity and its recordings', async () => {
  const recordings = ['/pkg/0a0a0a0a0a0a/touch.mp3'];
  const own = await recover([generation('cccccccccccc', { glue: SELF_CONTAINED_GLUE, hologram, stamp: 'abcabcabcabc', recordings })]);
  assert.deepEqual(own.names, { href: '/pkg/cccccccccccc/aac_web.js', page: 'abcabcabcabc', recordings });
  const older = await recover([generation('cccccccccccc', { glue: SELF_CONTAINED_GLUE })]);
  assert.deepEqual(older.names, { href: '/pkg/cccccccccccc/aac_web.js', page: '', recordings: [] }, 'a release from before the names');
  const none = await recover([generation('aaaaaaaaaaaa')]);
  assert.deepEqual(none.names, { href: '/pkg/ffffffffffff/aac_web.js', page: 'eeeeeeeeeeee', recordings: ['/pkg/dddddddddddd/touch.mp3'] });
});

test('a saved page that does not name each of its scene modules once is passed over', async () => {
  const saved = { glue: SELF_CONTAINED_GLUE };
  for (const [label, names] of [
    ['one is missing', hologram.slice(0, 4)],
    ['one stands twice, another nowhere', [...hologram.slice(0, 4), '/pkg/0b0b0b0b0b0b/hologram.mjs']],
    ['one too many', [...hologram, '/pkg/0b0b0b0b0b0b/hologram.mjs']],
  ]) {
    const partial = generation('aaaaaaaaaaaa', { ...saved, hologram: names });
    const result = await recover([partial, generation('bbbbbbbbbbbb', { ...saved, hologram })]);
    assert.deepEqual(result.started, ['wasm:bbbbbbbbbbbb'], label);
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
