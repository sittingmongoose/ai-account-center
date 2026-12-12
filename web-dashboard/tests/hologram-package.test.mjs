import assert from 'node:assert/strict';
import { resolveObjectURL } from 'node:buffer';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const ui = new URL('../../dist/ui/', import.meta.url);
const html = readFileSync(new URL('app/index.html', ui), 'utf8');
const assets = [...html.matchAll(/'(\/pkg\/[a-f0-9]{12}\/(?:hologram|detector|landscapes|scenery|acoustics)\.mjs)'/g)].map(match => match[1]);

test('all five hologram modules become standalone scripts in a retained copy', async () => {
  assert.equal(assets.length, 5);
  const renderer = assets.find(path => path.endsWith('/hologram.mjs'));
  assert.ok(renderer);
  assert.equal(typeof (await import(new URL(renderer.slice(1), ui))).open, 'function');
  assert.equal(globalThis._tfengine, undefined);
  const origin = 'https://dashboard.invalid';
  const source = html.slice(html.indexOf('const cachedModules ='), html.indexOf('const retainedStyle ='));
  const cachedModules = new Function('location', source + 'return cachedModules;')({ origin });
  for (const path of assets) {
    const bytes = readFileSync(new URL(path.slice(1), ui));
    const load = cachedModules({
      async match(url) {
        assert.equal(url, origin + path);
        return new Response(bytes);
      },
    });
    const url = await load.prepare(path);
    try {
      const saved = resolveObjectURL(url);
      assert.equal(saved.type, new Blob([''], { type: 'text/javascript' }).type);
      assert.ok(Buffer.from(await saved.arrayBuffer()).equals(bytes));
      assert.ok(!/\bWebAssembly\b|\.wasm\b/.test(await saved.text()), path);
    } finally {
      URL.revokeObjectURL(url);
    }
  }
});

test('a repaired retained module gets a new import URL without evicting a healthy copy', async t => {
  const origin = 'https://dashboard.invalid';
  const source = html.slice(html.indexOf('const cachedModules ='), html.indexOf('const retainedStyle ='));
  const path = assets.find(name => name.endsWith('/acoustics.mjs'));
  const controller = assets.find(name => name.endsWith('/hologram.mjs'));
  const imports = [];
  const requests = [];
  let damaged = true;
  const importBlob = async promise => {
    const url = await promise;
    imports.push(url);
    const bytes = await resolveObjectURL(url).arrayBuffer();
    return import('data:text/javascript;base64,' + Buffer.from(bytes).toString('base64'));
  };
  const cachedModules = new Function('location', 'importBlob',
    source.replace('import(', 'importBlob(') + 'return cachedModules;')({ origin }, importBlob);
  const load = cachedModules({
    async match(url) {
      requests.push(url);
      if (url === origin + path && damaged) return new Response('throw new Error("incomplete sound renderer");');
      return new Response(readFileSync(new URL(new URL(url).pathname.slice(1), ui)));
    },
  });
  t.after(() => imports.forEach(url => URL.revokeObjectURL(url)));
  const saved = await load.prepare(controller);
  t.after(() => URL.revokeObjectURL(saved));
  await assert.rejects(load(path), /incomplete sound renderer/);
  damaged = false;
  const repaired = await load(path + '?retry=2');
  assert.equal(typeof repaired.soundscape, 'function');
  assert.equal(resolveObjectURL(imports[0]), undefined);
  assert.notEqual(imports[0], imports[1]);
  assert.equal(await load.prepare(path), imports[1]);
  assert.equal(await load.prepare(controller), saved);
  assert.deepEqual(requests, [origin + controller, origin + path, origin + path]);
});

test('the production controller never imports WebGL or its artwork for a native Metal session', async t => {
  const before = Object.getOwnPropertyDescriptors(globalThis);
  const calls = [];
  const load = name => {
    const path = assets.find(value => value.endsWith('/' + name + '.mjs'));
    assert.ok(path,name);
    calls.push(name);
    return import(new URL(path.slice(1) + '?native-start',ui));
  };
  t.after(()=>{
    for(const name of ['window','webkit']) {
      if (before[name]) Object.defineProperty(globalThis,name,before[name]);
      else delete globalThis[name];
    }
  });
  globalThis.window = {aacNativeHinge:{metal:1}};
  globalThis.webkit = {messageHandlers:{aacHologram:{}}};
  const viewer = await load('hologram');
  assert.equal(typeof viewer.prepare,'function');
  const prepare = () => viewer.prepare(()=>load('acoustics'),()=>load('landscapes'),()=>load('scenery'));
  await prepare();
  assert.equal(window.__THREE__, undefined);
  assert.deepEqual(calls,['hologram','acoustics']);
  calls.length=0;
  globalThis.webkit = undefined;
  await prepare();
  assert.deepEqual(calls,['acoustics','landscapes','scenery']);
  assert.ok(window.__THREE__);
  const art = await load('scenery');
  for (const name of ['beacon','tug','chalet','fastback']) {
    const model = readFileSync(new URL('../hologram/worlds/sculptures/'+name+'.js',import.meta.url),'utf8');
    assert.ok(art.artwork[name].length > 10000 && model.includes(art.artwork[name]));
  }
  for (const name of ['metropolitan','northsea','supercell','caustic','polar','sandstone-relief','grain','basalt']) {
    const image = readFileSync(new URL('../hologram/worlds/maps/'+name+'.webp',import.meta.url));
    assert.ok(art.aacWorldMap(name)==='data:image/webp;base64,'+image.toString('base64'));
  }
  assert.equal(globalThis._tfengine,undefined);
});

test('the packaged detector registers WebGL and serves only local model bytes', async t => {
  const path = assets.find(name => name.endsWith('/detector.mjs'));
  assert.ok(path);
  for (const [name, value] of Object.entries({
    process: undefined,
    localStorage: undefined,
    window: globalThis,
    document: { createElement: () => ({ getContext: () => null }) },
  })) {
    const original = Object.getOwnPropertyDescriptor(globalThis, name);
    Object.defineProperty(globalThis, name, { configurable: true, value });
    t.after(() => {
      if (original) Object.defineProperty(globalThis, name, original);
      else delete globalThis[name];
    });
  }
  const detector = await import(new URL(path.slice(1), ui));
  assert.equal(typeof detector.createDetector, 'function');
  assert.equal(typeof globalThis._tfengine.findBackendFactory('webgl'), 'function');
  assert.throws(() => detector.aacHologramModel('external'));
  for (const name of ['detector', 'landmarks']) {
    const dir = new URL('../hologram/models/' + name + '/', import.meta.url);
    const expected = JSON.parse(readFileSync(new URL('model.json', dir)));
    const url = detector.aacHologramModel(name);
    assert.equal(detector.aacHologramModel(name), url);
    t.after(() => URL.revokeObjectURL(url));
    const model = JSON.parse(await resolveObjectURL(url).text());
    for (const [i, group] of model.weightsManifest.entries()) {
      for (const [j, shard] of group.paths.entries()) {
        t.after(() => URL.revokeObjectURL(shard));
        const original = expected.weightsManifest[i].paths[j];
        const actual = Buffer.from(await resolveObjectURL(shard).arrayBuffer());
        assert.ok(actual.equals(readFileSync(new URL(original, dir))));
        group.paths[j] = original;
      }
    }
    assert.deepEqual(model, expected);
  }
});
