import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync } from 'node:fs';
import { gunzipSync } from 'node:zlib';
import * as THREE from 'three';
import { nativeLayouts } from '../../scripts/hologram/metal/fields.mjs';
import { assets } from '../../ios-app/Renderer/assets.js';
import { createFeed } from '../../ios-app/Renderer/feed.mjs';
import { scenePacket } from '../../ios-app/Renderer/packet.js';
import { metalWorld } from '../../ios-app/Renderer/world.js';
import { pickHistory } from '../../ios-app/Renderer/picking.js';
import { mirrorCamera } from '../hologram/worlds/mirror.js';
import { createWorld } from '../hologram/stage.js';
import { defaults } from '../hologram/projection.js';
import { exhibit } from './browser/optics/samples.js';

const archive = new URL('../../ios-app/Renderer/Landscapes.gz', import.meta.url);
const { layouts } = JSON.parse(gunzipSync(readFileSync(archive)));
const source = 'export default ' + nativeLayouts(layouts);
const { default: packed } = await import('data:text/javascript;base64,' + Buffer.from(source).toString('base64'));

function makeTestCamera(x = 0, y = 40, z = 120) {
  const cam = new THREE.PerspectiveCamera(50, 0.75, 1, 1000);
  cam.position.set(x, y, z);
  cam.lookAt(0, 0, 0);
  cam.updateMatrixWorld(true);
  cam.updateProjectionMatrix();
  return cam;
}

function makePass(camera, y = 0, width = 320, height = 240, arc = undefined) {
  return { camera, width, height, y, widthMm: 60, heightMm: 45, halfWidthMm: 30, nearMm: 10, farMm: 1000, frameDepth: 0, rim: new THREE.Vector4(), arc };
}

function makeBasicScene() {
  const scene = new THREE.Scene();
  const geo = new THREE.BoxGeometry(10, 10, 10);
  const map = new THREE.DataTexture(new Uint8Array(16), 2, 2);
  map.needsUpdate = true;
  const mat = new THREE.MeshBasicMaterial({ map, color: new THREE.Color(0.25, 0.5, 0.75), opacity: 0.8, transparent: true, depthWrite: false });
  const mesh = new THREE.Mesh(geo, mat);
  mesh.name = 'TestBox';
  mesh.position.set(3, 4, 5);
  mesh.updateMatrixWorld(true);
  scene.add(mesh);
  return { scene, geo, mat, map, mesh };
}

function readStableAndUniforms(stableBlob, frameBlob) {
  const sv = new DataView(stableBlob.buffer, stableBlob.byteOffset, stableBlob.byteLength);
  const slotCount = sv.getUint32(28, true);
  const payloadWords = sv.getUint32(32, true);
  const fv = new DataView(frameBlob.buffer, frameBlob.byteOffset, frameBlob.byteLength);
  const flags = fv.getUint32(8, true);
  const passCount = fv.getUint32(12, true);
  const nodeCount = fv.getUint32(16, true);
  const viewBase = (flags & 1) ? 128 : 64;
  const visBase = viewBase + passCount * 328;
  const uniformOff = ((visBase + Math.ceil(nodeCount / 32) * 4) + 7) & ~7;
  const payloadU32 = new Uint32Array(frameBlob.buffer, frameBlob.byteOffset + uniformOff + 8, payloadWords);
  const payloadF32 = new Float32Array(frameBlob.buffer, frameBlob.byteOffset + uniformOff + 8, payloadWords);
  return { slotCount, payloadWords, payloadU32, payloadF32 };
}

function kernelWorld(t, kind) {
  const step = globalThis.__aacKernelStep;
  const direct = globalThis.__aacDirectOutput;
  const reset = globalThis.__aacKernelReset;
  let generation = 0;
  globalThis.__aacDirectOutput = true;
  globalThis.__aacKernelReset = () => {};
  globalThis.__aacKernelStep = (stable, frame, bytes, out) => {
    assert.equal(out, null);
    return ++generation;
  };
  t.after(() => {
    globalThis.__aacKernelStep = step;
    globalThis.__aacDirectOutput = direct;
    globalThis.__aacKernelReset = reset;
  });
  const chart = exhibit(kind);
  const native = metalWorld(packed, (text, width, height) =>
    new THREE.Mesh(new THREE.PlaneGeometry(width, height), new THREE.MeshBasicMaterial({ transparent: true, depthWrite: false })), () => {});
  t.after(() => native.dispose());
  native.set(chart, chart.items[0].id, 'cinematic', true, 'entry');
  return { native, asked: () => generation };
}

test('Direct frames drop contact shading when leaving the folded view and when the setting is off', t => {
  const { native, asked } = kernelWorld(t, 'heat');
  const seat = { x: 0, y: 247, z: 182 };
  const size = { width: 626, height: 890, bufferWidth: 1878, bufferHeight: 2670, outputWidth: 1878, outputHeight: 2670, top: 54, bottom: 816 };
  function draw(mode, contactShading, quality, contact) {
    const config = { ...defaults, mode, seat, angle: 126, auto: true, tabletop: true, contactShading };
    const next = asked() + 1;
    const packet = native.frame({ size, config, eye: seat, progress: 1, effects: true, time: 9, delta: 16, control: { angle: 0 }, quality });
    assert.equal(packet.__aacDirectPacket, next);
    assert.equal(packet.contact, contact, mode+' contact after frame '+next);
  }
  draw('flat', false, .6, undefined);
  draw('duo', true, 1, 3);
  draw('flat', false, .6, undefined);
  draw('duo', true, .6, 1);
  draw('duo', false, .6, undefined);
  draw('duo', true, 1, 3);
});

const devices = {
  Duo: {
    config: { ...defaults, mode: 'duo', auto: true, tabletop: true, widthMm: 110.93, heightMm: 157.72, angle: 125, bendRadius: 3.1 * 360 / (55 * Math.PI), reference: 'margin' },
    seat: { x: 0, y: 260, z: 350 },
    size: { width: 626, height: 890, bufferWidth: 1878, bufferHeight: 2670, outputWidth: 1878, outputHeight: 2670, top: 54, bottom: 816 },
  },
  Mac: {
    config: { ...defaults, mode: 'flat', window: true, auto: true, tabletop: true, gentle: true, widthMm: 290.53, heightMm: 188.84, eyeX: 0, eyeY: 0, eyeZ: 550, headShare: .7, reference: 'margin' },
    seat: { x: 0, y: 0, z: 550 },
    size: { width: 960, height: 624, bufferWidth: 2880, bufferHeight: 1872, outputWidth: 2880, outputHeight: 1872, top: 21, bottom: 624 },
  },
};

for (const kind of ['skyline', 'beams', 'heat', 'ring', 'deck', 'columns', 'stack', 'ribbon']) for (const [device, { config, seat, size }] of Object.entries(devices)) {
  test(`The app hands every frame of ${kind} to the native kernel on the ${device}`, t => {
    const { native, asked } = kernelWorld(t, kind);
    for (const inspect of [false, true]) for (let clock = 40; clock < 100; clock += 7.3) for (const lean of [0, 40]) {
      const next = asked() + 1;
      const packet = native.frame({ size, config: { ...config, seat }, eye: { ...seat, x: lean }, progress: 1, effects: true, time: clock, delta: 16, control: { angle: 0, inspect }, quality: 1 });
      assert.equal(packet.__aacDirectPacket, next, `${kind} falls back to the script path on the ${device} at ${clock.toFixed(1)} s, ${inspect ? 'close' : 'wide'}`);
    }
  });
}

test('packet.js skips eager fallback buffers in direct mode and flushes deferred begin on fallback', () => {
  const { scene } = makeBasicScene();
  const cam = makeTestCamera();
  const size = { width: 320, height: 240, bufferWidth: 320, bufferHeight: 240, outputWidth: 320, outputHeight: 240, top: 0, bottom: 240 };
  const pass = makePass(cam, 0, 320, 240);

  const prevStep = globalThis.__aacKernelStep;
  const prevDirect = globalThis.__aacDirectOutput;
  const prevReset = globalThis.__aacKernelReset;
  const OrigUint32 = globalThis.Uint32Array;
  let bigAllocs = 0;
  let stepCalls = 0;
  let stepResult = 7;

  globalThis.Uint32Array = new Proxy(OrigUint32, {
    construct(target, args, newTarget) {
      if (typeof args[0] === 'number' && args[0] >= 65536) bigAllocs++;
      return Reflect.construct(target, args, newTarget);
    },
  });

  try {
    globalThis.__aacDirectOutput = true;
    globalThis.__aacKernelReset = () => {};
    globalThis.__aacKernelStep = (_stable, _frame, _bytes, out) => {
      stepCalls++;
      if (out === null) return stepResult;
      if (out.length === 65536) return -3;
      out[0] = 1;
      out[1] = 4;
      return 4;
    };

    const pkt = scenePacket(packed, () => new THREE.Object3D(), () => {});
    pkt.size(size, 0, 0);
    pkt.begin(size, [pass]);
    pkt.draw(scene, pass);
    pkt.present();
    const directRes = pkt.result(false);
    assert.equal(pkt.lastPath, 'cpp-direct');
    assert.equal(directRes.__aacDirectPacket, 7);
    assert.equal(stepCalls, 1);
    assert.equal(bigAllocs, 0);

    globalThis.__aacDirectOutput = false;
    pkt.begin(size, [pass]);
    pkt.draw(scene, pass);
    pkt.present();
    const bufRes = pkt.result(false);
    assert.equal(pkt.lastPath, 'cpp');
    assert.equal(bufRes.length, 4);
    assert.equal(bigAllocs, 2);

    globalThis.__aacDirectOutput = true;
    stepResult = 0;
    pkt.begin(size, [pass]);
    pkt.draw(scene, pass);
    pkt.present();
    const fallbackWords = new Uint32Array(pkt.result(true));
    assert.equal(pkt.lastPath, 'js');
    assert.equal(fallbackWords[0], 1);
    assert.equal(fallbackWords[2], 1);
    pkt.dispose();

    globalThis.__aacKernelStep = undefined;
    const pureJs = scenePacket(packed, () => new THREE.Object3D(), () => {});
    pureJs.size(size, 0, 0);
    pureJs.begin(size, [pass]);
    pureJs.draw(scene, pass);
    pureJs.present();
    const jsWords = new Uint32Array(pureJs.result(true));
    assert.deepEqual(fallbackWords, jsWords);
    pureJs.dispose();
  } finally {
    globalThis.Uint32Array = OrigUint32;
    globalThis.__aacKernelStep = prevStep;
    globalThis.__aacDirectOutput = prevDirect;
    globalThis.__aacKernelReset = prevReset;
  }
});

test('feed.mjs cold uniform watching preserves -0 vs +0 bits, unwraps repeated same-value writes, and stays safe across multi-feed', () => {
  const { scene, mat } = makeBasicScene();
  mat.opacity = 0;
  const cam = makeTestCamera();
  const size = { width: 320, height: 240, bufferWidth: 320, bufferHeight: 240 };
  const pass = makePass(cam, 0, 320, 240);
  const storage1 = assets(packed, () => {});
  const feed1 = createFeed({ layouts: packed, storage: storage1, scene });

  storage1.next();
  const f0 = feed1.frame({ size, passes: [pass], changing: false, reduceStorm: false });
  const stable0 = f0.stable;
  assert.ok(stable0);
  const r0 = readStableAndUniforms(stable0, f0.frame);
  assert.equal(r0.payloadU32[0], 0x00000000);
  assert.equal(typeof Object.getOwnPropertyDescriptor(mat, 'opacity').set, 'function');

  mat.opacity = -0;
  storage1.next();
  const f1 = feed1.frame({ size, passes: [pass], changing: false, reduceStorm: false });
  const r1 = readStableAndUniforms(stable0, f1.frame);
  assert.equal(r1.payloadU32[0], 0x80000000);
  assert.equal(Object.getOwnPropertyDescriptor(mat, 'opacity').set, undefined);

  const colorObj = mat.color;
  assert.equal(typeof Object.getOwnPropertyDescriptor(colorObj, 'r').set, 'function');
  colorObj.r = colorObj.r;
  colorObj.r = colorObj.r;
  colorObj.r = colorObj.r;
  storage1.next();
  const f2 = feed1.frame({ size, passes: [pass], changing: false, reduceStorm: false });
  assert.equal(Object.getOwnPropertyDescriptor(colorObj, 'r').set, undefined);
  const r2 = readStableAndUniforms(stable0, f2.frame);
  assert.equal(Math.fround(r2.payloadF32[1]), Math.fround(0.25));

  feed1.dispose();
  storage1.dispose();

  const s2 = makeBasicScene();
  const stA = assets(packed, () => {});
  const stB = assets(packed, () => {});
  const fA = createFeed({ layouts: packed, storage: stA, scene: s2.scene });
  const fB = createFeed({ layouts: packed, storage: stB, scene: s2.scene });
  stA.next();
  const stableA = fA.frame({ size, passes: [pass], changing: false, reduceStorm: false }).stable;
  stB.next();
  const stableB = fB.frame({ size, passes: [pass], changing: false, reduceStorm: false }).stable;
  assert.ok(stableA && stableB);

  s2.mat.opacity = 0.25;
  stA.next();
  const a1 = fA.frame({ size, passes: [pass], changing: false, reduceStorm: false });
  stB.next();
  const b1 = fB.frame({ size, passes: [pass], changing: false, reduceStorm: false });
  assert.equal(readStableAndUniforms(stableA, a1.frame).payloadF32[0], Math.fround(0.25));
  assert.equal(readStableAndUniforms(stableB, b1.frame).payloadF32[0], Math.fround(0.25));
  assert.equal(typeof Object.getOwnPropertyDescriptor(s2.mat, 'opacity').set, 'function');

  fA.dispose();
  fB.dispose();
  stA.dispose();
  stB.dispose();
});

test('feed.mjs slow path tracks drawRange replacement and material.visible changes', () => {
  const { scene, geo, mat } = makeBasicScene();
  const cam = makeTestCamera();
  const size = { width: 320, height: 240, bufferWidth: 320, bufferHeight: 240 };
  const pass = makePass(cam, 0, 320, 240);
  const storage = assets(packed, () => {});
  const feed = createFeed({ layouts: packed, storage, scene });

  storage.next();
  feed.frame({ size, passes: [pass], changing: false, reduceStorm: false });

  geo.drawRange = { start: 3, count: 6 };
  storage.next();
  const fSlow = feed.frame({ size, passes: [pass], changing: false, reduceStorm: false });
  assert.ok(fSlow.stats.patches >= 1);

  geo.drawRange.start = 6;
  geo.drawRange.count = 12;
  storage.next();
  const fFast = feed.frame({ size, passes: [pass], changing: false, reduceStorm: false });
  assert.ok(fFast.stats.patches >= 1);

  mat.visible = false;
  storage.next();
  const fHide = feed.frame({ size, passes: [pass], changing: false, reduceStorm: false });
  assert.ok(fHide.stats.patches >= 1);

  feed.dispose();
  storage.dispose();
});

test('feed.mjs fastMirror matches mirrorCamera bit-for-bit across 32 poses including overhead and perspective fallback', () => {
  const { scene } = makeBasicScene();
  const cam = makeTestCamera();
  const size = { width: 320, height: 240, bufferWidth: 320, bufferHeight: 240 };
  const pass = makePass(cam, 0, 320, 240);
  const storage = assets(packed, () => {});
  const feed = createFeed({ layouts: packed, storage, scene });
  const refMirror = mirrorCamera();
  const refPlanar = new THREE.Texture();
  refPlanar.isRenderTargetTexture = true;

  let seed = 0x13579bdf;
  const rnd = () => {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    return seed / 0x100000000;
  };

  for (let i = 0; i < 32; i++) {
    const rootA = new THREE.Group();
    const rootB = new THREE.Group();
    if (i === 0) {
      rootA.position.set(0, 10, 0);
      rootA.scale.set(1, 1, 1);
      rootA.updateMatrixWorld(true);
    } else if (i === 31) {
      rootA.matrixWorld.set(1, 0, 0, 2, 0, 1, 0, 3, 0, 0, 1, 4, 0, 0, 0.01, 1);
    } else {
      rootA.position.set((rnd() - 0.5) * 40, (rnd() - 0.5) * 20, (rnd() - 0.5) * 40);
      rootA.rotation.set(rnd() * 3, rnd() * 3, rnd() * 3);
      rootA.scale.set(0.5 + rnd() * 2, 0.5 + rnd() * 2, 0.5 + rnd() * 2);
      rootA.updateMatrixWorld(true);
    }
    rootB.matrixWorld.copy(rootA.matrixWorld);

    const viewer = i === 0
      ? new THREE.Vector3(0, 12, 0)
      : new THREE.Vector3((rnd() - 0.5) * 200, 30 + rnd() * 200, (rnd() - 0.5) * 200);

    const rigA = { root: rootA, mirror: { planar: { value: null }, projector: { value: new THREE.Matrix4() } } };
    const rigB = { root: rootB, mirror: { planar: { value: null }, projector: { value: new THREE.Matrix4() } } };

    const refCam = refMirror(rigB, viewer, refPlanar);
    storage.next();
    const out = feed.frame({ size, passes: [pass], reflect: { rig: rigA, viewer, quality: 0.6 }, changing: false, reduceStorm: false });

    const passOff = 64;
    const gotProj = new Float64Array(out.frame.buffer, out.frame.byteOffset + passOff, 16);
    const gotView = new Float64Array(out.frame.buffer, out.frame.byteOffset + passOff + 128, 16);

    assert.deepEqual(Array.from(gotProj), Array.from(refCam.projectionMatrix.elements), 'proj pose ' + i);
    assert.deepEqual(Array.from(gotView), Array.from(refCam.matrixWorldInverse.elements), 'view pose ' + i);
    assert.deepEqual(Array.from(rigA.mirror.projector.value.elements), Array.from(rigB.mirror.projector.value.elements), 'projector pose ' + i);
  }

  feed.dispose();
  storage.dispose();
});

test('feed.mjs computeFastSphere matches baseline InstancedMesh sphere bit-for-bit across 100 randomized cases', () => {
  const size = { width: 626, height: 890, bufferWidth: 626, bufferHeight: 890, outputWidth: 626, outputHeight: 890, top: 80, bottom: 745 };
  const makeLabel = (_t, w, h) => {
    const map = new THREE.DataTexture(new Uint8Array(64), 4, 4);
    map.needsUpdate = true;
    return new THREE.Mesh(new THREE.PlaneGeometry(w, h), new THREE.MeshBasicMaterial({ map, transparent: true, depthWrite: false }));
  };
  let heatScene = null;
  const pkt = scenePacket(packed, makeLabel, () => {});
  const origPair = pkt.pair;
  pkt.pair = (s, a, b) => { heatScene = s; return origPair(s, a, b); };
  const stage = createWorld(pkt);
  pkt.size(size, 0, 0);
  stage.resize();
  const chart = exhibit('heat');
  stage.set(chart, chart.items[0].id, 'cinematic', true, 'refresh');
  const seat = { x: 15.64, y: 247.1, z: 180.62 };
  const angle = 126.02;
  const duoConfig = { ...defaults, mode: 'duo', auto: true, tabletop: false, angle, bendRadius: 3.1 * 360 / (Math.PI * (180 - angle)), seat };
  stage.frame(duoConfig, seat, 1, 1.0, true, 16, { angle: 0, inspect: false, spread: 0 });
  pkt.result(stage.changing);

  let dayClock = null;
  heatScene.traverse(n => { if (n.isInstancedMesh && !dayClock) dayClock = n; });
  assert.ok(dayClock);

  const cam = makeTestCamera();
  const pass = makePass(cam, 0, 320, 240);
  const storage = assets(packed, () => {});
  const feed = createFeed({ layouts: packed, storage, scene: heatScene });
  const refMesh = new THREE.InstancedMesh(dayClock.geometry, dayClock.material, dayClock.instanceMatrix.count);

  let seed = 0x2468ace1;
  const rnd = () => {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    return seed / 0x100000000;
  };
  const m = new THREE.Matrix4();
  const pos = new THREE.Vector3();
  const quat = new THREE.Quaternion();
  const euler = new THREE.Euler();
  const scl = new THREE.Vector3();
  const maxInst = Math.min(40, dayClock.instanceMatrix.count);

  for (let c = 0; c < 100; c++) {
    const count = 1 + Math.floor(rnd() * maxInst);
    dayClock.count = count;
    refMesh.count = count;
    for (let i = 0; i < count; i++) {
      pos.set((rnd() - 0.5) * 50, (rnd() - 0.5) * 50, (rnd() - 0.5) * 50);
      euler.set(rnd() * 6, rnd() * 6, rnd() * 6);
      quat.setFromEuler(euler);
      const sx = (rnd() < 0.2 ? -1 : 1) * (0.1 + rnd() * (i === 0 ? 15 : 3));
      const sy = 0.1 + rnd() * (i === 0 ? 15 : 3);
      const sz = 0.1 + rnd() * (i === 0 ? 15 : 3);
      scl.set(sx, sy, sz);
      m.compose(pos, quat, scl);
      dayClock.setMatrixAt(i, m);
      refMesh.setMatrixAt(i, m);
    }
    dayClock.instanceMatrix.needsUpdate = true;
    dayClock.boundingSphere = null;
    refMesh.boundingSphere = null;

    storage.next();
    feed.frame({ size, passes: [pass], changing: false, reduceStorm: false });

    const refSphere = new THREE.Sphere();
    const gbs = dayClock.geometry.boundingSphere;
    const gc = gbs.center, gr = gbs.radius, arr = dayClock.instanceMatrix.array;
    let bx = 0, by = 0, bz = 0, br = -1;
    for (let i = 0; i < count; i++) {
      const o = i * 16;
      const m0 = arr[o], m1 = arr[o + 1], m2 = arr[o + 2], m3 = arr[o + 3];
      const m4 = arr[o + 4], m5 = arr[o + 5], m6 = arr[o + 6], m7 = arr[o + 7];
      const m8 = arr[o + 8], m9 = arr[o + 9], m10 = arr[o + 10], m11 = arr[o + 11];
      const w = 1 / (m3 * gc.x + m7 * gc.y + m11 * gc.z + arr[o + 15]);
      const sx = (m0 * gc.x + m4 * gc.y + m8 * gc.z + arr[o + 12]) * w;
      const sy = (m1 * gc.x + m5 * gc.y + m9 * gc.z + arr[o + 13]) * w;
      const sz = (m2 * gc.x + m6 * gc.y + m10 * gc.z + arr[o + 14]) * w;
      const s0 = m0 * m0 + m1 * m1 + m2 * m2;
      const s1 = m4 * m4 + m5 * m5 + m6 * m6;
      const s2 = m8 * m8 + m9 * m9 + m10 * m10;
      const sr = gr * Math.sqrt(s0 >= s1 ? (s0 >= s2 ? s0 : s2) : (s1 >= s2 ? s1 : s2));
      if (sr < 0) continue;
      if (br < 0) { bx = sx; by = sy; bz = sz; br = sr; continue; }
      if (bx === sx && by === sy && bz === sz) { if (sr > br) br = sr; continue; }
      const dx = sx - bx, dy = sy - by, dz = sz - bz;
      const dLen = Math.sqrt(dx * dx + dy * dy + dz * dz) || 1;
      const k = sr / dLen;
      const vx = dx * k, vy = dy * k, vz = dz * k;
      let px = sx + vx - bx, py = sy + vy - by, pz = sz + vz - bz;
      let lsq = px * px + py * py + pz * pz;
      if (lsq > br * br) {
        const len = Math.sqrt(lsq), delta = (len - br) * 0.5, sc = delta / len;
        bx += px * sc; by += py * sc; bz += pz * sc; br += delta;
      }
      px = sx - vx - bx; py = sy - vy - by; pz = sz - vz - bz;
      lsq = px * px + py * py + pz * pz;
      if (lsq > br * br) {
        const len = Math.sqrt(lsq), delta = (len - br) * 0.5, sc = delta / len;
        bx += px * sc; by += py * sc; bz += pz * sc; br += delta;
      }
    }
    refSphere.center.set(bx, by, bz);
    refSphere.radius = br;
    assert.ok(dayClock.boundingSphere);
    assert.equal(dayClock.boundingSphere.center.x, refSphere.center.x, 'cx case ' + c);
    assert.equal(dayClock.boundingSphere.center.y, refSphere.center.y, 'cy case ' + c);
    assert.equal(dayClock.boundingSphere.center.z, refSphere.center.z, 'cz case ' + c);
    assert.equal(dayClock.boundingSphere.radius, refSphere.radius, 'r case ' + c);
  }

  feed.dispose();
  storage.dispose();
  stage.dispose();
});

test('picking.js preserves exact Group transforms, expanded visibility gating, pin isolation, pickInputs, and null-model fast path', () => {
  const root = new THREE.Group();
  const nonGeoGroup = new THREE.Group();
  nonGeoGroup.position.set(1, 2, 3);
  nonGeoGroup.layers.set(3);
  const instGeo = new THREE.BoxGeometry(2, 2, 2);
  const instMat = new THREE.MeshBasicMaterial();
  const inst = new THREE.InstancedMesh(instGeo, instMat, 4);
  inst.userData = { readingId: 'r1', opacity: 0.9, cells: ['a', 'b', 'c', 'd'] };
  const customInput = {
    a: 1, b: 2,
    toArray(dst = [], off = 0) { dst[off] = this.a; dst[off + 1] = this.b; return dst; },
    fromArray(src, off = 0) { this.a = src[off]; this.b = src[off + 1]; return this; },
  };
  const v2 = new THREE.Vector2(1, 2);
  const v3 = new THREE.Vector3(3, 4, 5);
  const v4 = new THREE.Vector4(6, 7, 8, 9);
  const sc = { value: 11 };
  nonGeoGroup.pickInputs = [sc, v2, v3, v4, customInput];
  nonGeoGroup.add(inst);
  root.add(nonGeoGroup);

  const expanded = new THREE.Group();
  expanded.visible = false;
  const expInst = new THREE.InstancedMesh(instGeo, instMat, 2);
  expanded.add(expInst);

  const targets = new Set([root, expanded]);
  const model = { root, expanded, targets };
  const cam = makeTestCamera();
  const arc = new Float32Array([1, 2, 3, 4, 5, 6, 7, 8]);
  const pass = makePass(cam, 10, 320, 240, arc);
  pass.frameDepth = 1;
  pass.rim.set(0.1, 0.2, 0.3, 0.4);

  const hist = pickHistory();
  const mat4 = new THREE.Matrix4();

  for (let i = 1; i <= 20; i++) {
    nonGeoGroup.position.set(i * 10, 0, 0);
    nonGeoGroup.layers.mask = i;
    sc.value = i;
    v2.set(i, i + 1);
    v3.set(i, i + 1, i + 2);
    v4.set(i, i + 1, i + 2, i + 3);
    customInput.a = i;
    customInput.b = i * 2;
    inst.userData.opacity = i / 20;
    mat4.makeTranslation(i, 0, 0);
    inst.setMatrixAt(0, mat4);
    inst.instanceMatrix.needsUpdate = true;
    expanded.visible = (i % 2) === 0;
    if (expanded.visible) {
      mat4.makeTranslation(0, i, 0);
      expInst.setMatrixAt(0, mat4);
      expInst.instanceMatrix.needsUpdate = true;
    }
    root.updateMatrixWorld(true);
    expanded.updateMatrixWorld(true);
    hist.remember(i, model, [pass], []);
    if (i === 2) hist.pin(2);
  }

  const pinnedRes = hist.point((_x, _y, frame) => {
    const out = {
      gx: nonGeoGroup.matrixWorld.elements[12],
      mask: nonGeoGroup.layers.mask,
      instX: inst.instanceMatrix.array[12],
      expVis: expanded.visible,
      expY: expInst.instanceMatrix.array[13],
      sc: sc.value,
      v2x: v2.x,
      v3z: v3.z,
      v4w: v4.w,
      ca: customInput.a,
      cb: customInput.b,
      op: inst.userData.opacity,
      arc0: frame.passes[0].arc[0],
      rimW: frame.passes[0].rim.w,
    };
    return out;
  }, 0, 0, 2);

  assert.equal(pinnedRes.gx, 20);
  assert.equal(pinnedRes.mask, 2);
  assert.equal(pinnedRes.instX, 2);
  assert.equal(pinnedRes.expVis, true);
  assert.equal(pinnedRes.expY, 2);
  assert.equal(pinnedRes.sc, 2);
  assert.equal(pinnedRes.v2x, 2);
  assert.equal(pinnedRes.v3z, 4);
  assert.equal(pinnedRes.v4w, 5);
  assert.equal(pinnedRes.ca, 2);
  assert.equal(pinnedRes.cb, 4);
  assert.equal(pinnedRes.op, 0.1);
  assert.equal(pinnedRes.arc0, 1);
  assert.equal(pinnedRes.rimW, 0.4);

  assert.equal(nonGeoGroup.matrixWorld.elements[12], 200);
  assert.equal(nonGeoGroup.layers.mask, 20);
  assert.equal(inst.instanceMatrix.array[12], 20);
  assert.equal(customInput.a, 20);

  hist.remember(21, null, [pass], []);
  assert.equal(hist.point(() => 'unexpected', 0, 0, 21), null);
  hist.pin(0);
  hist.reset();
  assert.equal(hist.point(() => 'unexpected', 0, 0, 2), null);
  instGeo.dispose();
  instMat.dispose();
});
