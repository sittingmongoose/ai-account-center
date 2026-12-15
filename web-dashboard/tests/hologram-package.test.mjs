import assert from 'node:assert/strict';
import { resolveObjectURL } from 'node:buffer';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { reels } from '../hologram/recordings.js';
import { packed } from './sound-recordings.mjs';

const ui = new URL('../../dist/ui/', import.meta.url);
const html = readFileSync(new URL('app/index.html', ui), 'utf8');
const assets = [...html.matchAll(/'(\/pkg\/[a-f0-9]{12}\/(?:hologram|detector|landscapes|scenery|acoustics)\.mjs)'/g)].map(match => match[1]);

test('the offline shell, player and manifest reference the same seventeen complete recordings', () => {
  const manifest = JSON.parse(readFileSync(new URL('ui-build-manifest.json', ui), 'utf8'));
  assert.equal(html.match(/\/pkg\/[^/]+\//)?.[0], `/pkg/${manifest.buildId}/`, 'Older tabs use the first package ID');
  const files = manifest.files.filter(({path}) => path.endsWith('.mp3'));
  const index = [...html.matchAll(/<meta name="aac-landscape-recordings" content='([^']+)'/g)];
  assert.equal(index.length, 1);
  const player = readFileSync(new URL(assets.find(name => name.endsWith('/acoustics.mjs')).slice(1), ui), 'utf8');
  const tracks = [...Object.values(reels.music), ...Object.values(reels.ambience), reels.sounds];
  const expected = tracks.map(track => track.url).sort();
  assert.equal(new Set(expected).size, 17);
  assert.deepEqual(JSON.parse(index[0][1]).sort(), expected);
  assert.deepEqual(files.map(({path}) => '/' + path).sort(), expected);
  assert.deepEqual([...new Set(player.match(/\/pkg\/[a-f0-9]{12}\/[a-z-]+\.mp3/g))].sort(), expected);
  for (const track of tracks) {
    const file = files.find(({path}) => '/' + path === track.url);
    const data = readFileSync(new URL(file.path, ui));
    assert.equal(file.bytes, track.bytes);
    assert.equal(createHash('sha256').update(data).digest('hex'), file.sha256);
    assert.ok(data.equals(packed(track)), track.url);
  }
});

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

test('a repaired controller and scenery registry reopen on the same page after concurrent entry fails', async t => {
  const origin = 'https://dashboard.invalid';
  const start = html.indexOf('const installControllers =');
  const source = html.slice(start, html.indexOf('const retainedStyle =', start));
  const before = Object.getOwnPropertyDescriptor(globalThis, 'window');
  const requests = [];
  const imports = [];
  const path = assets.find(name => name.endsWith('/scenery.mjs'));
  const importBlob = async url => {
    imports.push(url);
    const bytes = await resolveObjectURL(url).arrayBuffer();
    return import('data:text/javascript;base64,' + Buffer.from(bytes).toString('base64'));
  };
  const window = globalThis.window = {};
  t.after(() => {
    if (before) Object.defineProperty(globalThis, 'window', before);
    else delete globalThis.window;
    for (const url of imports) URL.revokeObjectURL(url);
  });
  const { installControllers, cachedModules } = new Function('window', 'location', 'importBlob',
    source.replace('import(blob)', 'importBlob(blob)') + 'return { installControllers, cachedModules };')(
    window, { origin, search: '' }, importBlob);
  const viewer = assets.find(name => name.endsWith('/hologram.mjs'));
  let broken = viewer;
  const load = cachedModules({
    async match(url) {
      const key = new URL(url).pathname;
      requests.push(key);
      if (key === broken) return new Response(key === viewer ? 'export function prepare(){}' : 'export const artwork = {};');
      return new Response(readFileSync(new URL(key.slice(1), ui)));
    },
  });
  const controller = await load.prepare(viewer);
  await installControllers(load, new Set(assets));
  const open = () => window.aacLoadHologram();
  await Promise.all([assert.rejects(open, /Incomplete hologram controller/),
    assert.rejects(open, /Incomplete hologram controller/)]);
  assert.equal(resolveObjectURL(controller), undefined);
  assert.deepEqual(requests, [viewer]);
  broken = path;
  const failed = await load.prepare(path);
  await Promise.all([assert.rejects(open, /Incomplete landscape artwork/),
    assert.rejects(open, /Incomplete landscape artwork/)]);
  assert.equal(resolveObjectURL(failed), undefined);
  const healthy = await load.prepare(viewer);
  assert.notEqual(healthy, controller);
  broken = false;
  const recovered = await open();
  assert.equal(typeof recovered.open, 'function');
  assert.equal(await open(), recovered);
  assert.notEqual(await load.prepare(path), failed);
  assert.equal(await load.prepare(viewer), healthy);
  assert.equal(requests.filter(name => name === path).length, 2);
  assert.equal(requests.length, 6);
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
  const {bindScenery} = await load('landscapes');
  const construct = bindScenery(art);
  assert.equal(typeof construct,'function');
  for (const key of ['redTail','raptorShadow','flock','mountainRescue','spottedRay','volcanicRelief','autumn','heroRippleCalls',
    'tower','tower.vertex','tower.fragment','hour','hour.vertex','hour.fragment','barn','farmhouse','tractor','rainforest','alps.planting','alps.forest','alps.spruce','arch','rim','foothills','cascades','understory','station','elevator','station.westHall','station.headhouse','station.fittings','blocks.plan','blocks.hotelSign','interiors','finishes','promenade','merchantQuarter',
    'waterfront.channel','waterfront.channelMotion','waterfront.channelFinish','waterfront.cityFragment','waterfront.gardens','waterfront.terraces','hotel.marina','hotel.marinaVertex',
    'alps.tramway','alps.pinSummit','alps.summits','alps.valleyFinish','alps.snowRoof','alps.sunriseDirection','fish.populateSchools','fish.swim','cutters','tideClock','crown','elevator.signRack','elevator.postPicking','elevator.vertexShader','elevator.fragmentShader','fountain','night.borough','night.cityFaces','night.cityStride','night.cityBlock','night.drawCity','night.nameplate','night.skylineSigns','night.stormSky','neighborhood','evening','breakersSky',
    'alps.ridgeRise','alps.ice','alps.grain','lagoon','lagoon.surface','lagoon.shallows',
    'coast','coast.seaDistance','coast.ocean','coast.backwash','coast.beacon','coast.headland','surf','surf.wave','surf.sheet','surf.mist','surf.drop',
    'seawall.stoneFragment','seawall.surfVertex','seawall.sprayFragment','reef.cliff','reef.surge','reef.canopy']) {
    const [name,part] = key.split('.');
    const damaged = {...art.artwork};
    if (part) damaged[name] = {...damaged[name], [part]:undefined};
    else delete damaged[name];
    assert.throws(()=>bindScenery({...art,artwork:damaged}),/Incomplete landscape artwork/,key);
    assert.equal(bindScenery(art),construct);
  }
  for (const roof of [undefined, NaN, '6', 1]) {
    const blocks = {...art.artwork.blocks, finish:{...art.artwork.blocks.finish, roof}};
    assert.throws(()=>bindScenery({...art,artwork:{...art.artwork,blocks}}),/Incomplete landscape artwork/);
  }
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
