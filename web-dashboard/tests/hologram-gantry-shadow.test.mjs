import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { harbor } from '../hologram/worlds/harbor.js';
import { breakwater } from '../hologram/worlds/breakwater.js';
import { metalwork } from '../hologram/worlds/cargo.js';
import { sunlight } from '../hologram/worlds/port-light.js';
import { hoists } from '../hologram/worlds/hoist-clock.js';
import { scenerySource } from '../hologram/worlds/scenery.js';
import { bakeScenery } from '../../scripts/hologram/metal/scenery.mjs';
import { shaderPair } from '../../scripts/hologram/metal/shaders-glsl.mjs';
import { installScenery } from '../../ios-app/Renderer/scenery.js';
import { programFor } from '../../ios-app/Renderer/programs.js';

const [, castX, castZ] = sunlight.match(/shadowDirection = vec2\(([\d.]+),([\d.]+)\)/).map(Number);
const [, texels, half, size] = sunlight.match(/site\*(\d+)\.\+(\d+)\.5\)\/(\d+)\./).map(Number);
const castLength = Math.hypot(castX, castZ);
const axisX = castX / castLength, axisZ = castZ / castLength;
const crossX = -castZ / castLength, crossZ = castX / castLength;

function buildHarbor(t, rowCount = 9) {
  const root = new THREE.Group();
  const ticks = [], views = [], reveals = [], cleanup = [];
  const phase = { time: { value: 0 }, enabled: true };
  const items = Array.from({ length: rowCount }, (_, i) => ({
    label: 'Model ' + i, text: '$' + (10 + i * 10), id: 'id' + i, value: 10 + i * 10, state: 'measured',
  }));
  const kit = {
    root, phase, style: 'cinematic', selected: items[0].id, exhibit: { items, max: 100 },
    color: () => '#45b7ac',
    pick() {},
    label: (text, w, h) => {
      const sign = new THREE.Mesh(new THREE.PlaneGeometry(w, h));
      sign.name = text;
      return sign;
    },
    textures: { acquire: () => null },
    tick: fn => ticks.push(fn),
    prepareView: fn => views.push(fn),
    release: fn => cleanup.push(fn),
    animate: fn => reveals.push(fn),
  };
  harbor(kit);
  function frame({ seconds = 6.7, reveal = 1, folded = false, tabletop = folded, closeup = 0, eye = new THREE.Vector3(0, 126, 89), rootYaw = 0, rootScale = 1 } = {}) {
    root.rotation.y = rootYaw;
    root.scale.setScalar(rootScale);
    phase.time.value = seconds;
    phase.folded = folded;
    phase.config = { tabletop };
    phase.closeup = closeup;
    reveals.forEach(fn => fn(reveal));
    ticks.forEach(fn => fn(seconds));
    root.updateMatrixWorld(true);
    views.forEach(fn => fn(eye));
    root.updateMatrixWorld(true);
  }
  t.after(() => {
    cleanup.forEach(fn => fn());
    root.traverse(node => {
      node.geometry?.dispose();
      node.material?.dispose();
    });
  });
  const cranes = root.children.filter(node => node.name === 'Lattice crane');
  const terminal = root.getObjectByName('Pasir Panjang terminal');
  const sea = root.getObjectByName('Singapore Strait');
  return { root, cranes, terminal, sea, frame, uniforms: terminal.material.uniforms };
}

function buildTerminal(t) {
  const root = new THREE.Group();
  const ticks = [], views = [], reveals = [], cleanup = [];
  const phase = { time: { value: 0 } };
  const kit = {
    root, phase, style: 'cinematic', exhibit: { items: Array(9) },
    textures: { acquire: () => null },
    tick: fn => ticks.push(fn),
    prepareView: fn => views.push(fn),
    release: fn => cleanup.push(fn),
    animate: fn => reveals.push(fn),
  };
  const batch = metalwork(kit);
  breakwater(kit, batch, 4.75);
  function frame({ seconds = 6.7, reveal = 1, folded = false, tabletop = folded, closeup = 0, eye = new THREE.Vector3(0, 126, 89) } = {}) {
    phase.time.value = seconds;
    phase.folded = folded;
    phase.config = { tabletop };
    phase.closeup = closeup;
    reveals.forEach(fn => fn(reveal));
    ticks.forEach(fn => fn(seconds));
    root.updateMatrixWorld(true);
    views.forEach(fn => fn(eye));
    root.updateMatrixWorld(true);
  }
  t.after(() => {
    cleanup.forEach(fn => fn());
    root.traverse(node => {
      node.geometry?.dispose();
      node.material?.dispose();
    });
  });
  const cranes = root.children.filter(node => node.name === 'Lattice crane');
  const terminal = root.getObjectByName('Pasir Panjang terminal');
  const sea = root.getObjectByName('Singapore Strait');
  return { batch, cranes, terminal, sea, frame, uniforms: terminal.material.uniforms };
}

function smoothstep(a, b, x) {
  const t = Math.max(0, Math.min(1, (x - a) / (b - a)));
  return t * t * (3 - 2 * t);
}

function sampleYard2D(uniforms, sx, sz) {
  const data = uniforms.yard.value.image.data;
  const fx = sx * texels + half, fy = sz * texels + half;
  const x0 = Math.max(0, Math.min(size - 1, Math.floor(fx)));
  const y0 = Math.max(0, Math.min(size - 1, Math.floor(fy)));
  const x1 = Math.max(0, Math.min(size - 1, x0 + 1));
  const y1 = Math.max(0, Math.min(size - 1, y0 + 1));
  const tx = Math.max(0, Math.min(1, fx - Math.floor(fx)));
  const ty = Math.max(0, Math.min(1, fy - Math.floor(fy)));
  const a = (data[y0 * size + x0] * (1 - tx) + data[y0 * size + x1] * tx) * (1 - ty)
    + (data[y1 * size + x0] * (1 - tx) + data[y1 * size + x1] * tx) * ty;
  return (a / 255) * (1 - smoothstep(59, 64, Math.max(Math.abs(sx), Math.abs(sz))));
}

function sampleCrane3D(uniforms, sx, sz) {
  const tex = uniforms.cranes?.value;
  if (!tex) return 0;
  const { data, width: W, height: H, depth: D } = tex.image;
  const w = sx * axisX + sz * axisZ, q = sx * crossX + sz * crossZ;
  let occ = 0;
  for (let i = 0; i < 2; i++) {
    const rect = uniforms.craneRect.value[i];
    const map = uniforms.craneMap.value[i];
    const lift = uniforms.craneStretch.value[i];
    const lx = w - lift.x * map.w - rect.x;
    const ly = q - rect.y;
    if (lx > 0 && ly > 0 && lx < rect.z && ly < rect.w) {
      const fx = lx * map.x * W;
      const fy = (ly * map.y + map.z) * H - .5;
      const fz = lift.y * D - .5;
      const x0 = Math.max(0, Math.min(W - 1, Math.floor(fx)));
      const y0 = Math.max(0, Math.min(H - 1, Math.floor(fy)));
      const z0 = Math.max(0, Math.min(D - 1, Math.floor(fz)));
      const x1 = Math.max(0, Math.min(W - 1, x0 + 1));
      const y1 = Math.max(0, Math.min(H - 1, y0 + 1));
      const z1 = Math.max(0, Math.min(D - 1, z0 + 1));
      const tx = Math.max(0, Math.min(1, fx - Math.floor(fx)));
      const ty = Math.max(0, Math.min(1, fy - Math.floor(fy)));
      const tz = Math.max(0, Math.min(1, fz - Math.floor(fz)));
      const at = (x, y, z) => data[(z * H + y) * W + x] / 255;
      const c00 = at(x0, y0, z0) * (1 - tx) + at(x1, y0, z0) * tx;
      const c10 = at(x0, y1, z0) * (1 - tx) + at(x1, y1, z0) * tx;
      const c01 = at(x0, y0, z1) * (1 - tx) + at(x1, y0, z1) * tx;
      const c11 = at(x0, y1, z1) * (1 - tx) + at(x1, y1, z1) * tx;
      const val = (c00 * (1 - ty) + c10 * ty) * (1 - tz) + (c01 * (1 - ty) + c11 * ty) * tz;
      if (val > occ) occ = val;
    }
  }
  return occ;
}

function terminalSite(uniforms, px, pz) {
  const sb = uniforms.setback.value;
  const sy = pz + sb.y;
  const sx = sy > -27 ? px - Math.sign(px) * sb.x : px;
  return [sx, sy];
}

function receiverAsphaltShadow(uniforms, px, pz) {
  const [sx, sy] = terminalSite(uniforms, px, pz);
  const yard = sampleYard2D(uniforms, sx, sy);
  const crane = uniforms.cranes?.value ? sampleCrane3D(uniforms, px, pz + uniforms.setback.value.y) : 0;
  return Math.max(yard, crane);
}

function receiverWaterShadow(uniforms, px, pz) {
  const [sx, sy] = terminalSite(uniforms, px, pz);
  const wall = Math.max(Math.max(Math.abs(sx) - 94, Math.max(-60 - sy, sy - 65)), Math.min(37.3 - Math.abs(sx), sy + 27));
  let shade = 0;
  if (wall < 16) {
    shade = sampleYard2D(uniforms, sx - castX * .56, sy - castZ * .56) * (1 - smoothstep(13, 16, wall));
  }
  if (uniforms.cranes?.value) {
    shade = Math.max(shade, sampleCrane3D(uniforms, px - castX * .56, pz + uniforms.setback.value.y - castZ * .56));
  }
  return shade;
}

function craneBoxes(cranes, useLiveYaw = false) {
  const out = [];
  const m = new THREE.Matrix4(), inv = new THREE.Matrix4(), p = new THREE.Vector3();
  for (const [slot, crane] of cranes.entries()) {
    const yaw = useLiveYaw ? crane.rotation.y : hoists[slot].rest;
    const pose = new THREE.Matrix4().compose(
      crane.position.clone(),
      new THREE.Quaternion().setFromAxisAngle(new THREE.Vector3(0, 1, 0), yaw),
      new THREE.Vector3(1, crane.scale.y, 1));
    const lattice = crane.instanceMatrix.updateRanges[0].start / 16;
    for (let k = 0; k < lattice; k++) {
      m.fromArray(crane.instanceMatrix.array, k * 16).premultiply(pose);
      if (m.elements[13] < .62) continue;
      inv.copy(m).invert();
      let x0 = Infinity, x1 = -Infinity, z0 = Infinity, z1 = -Infinity;
      for (let i = 0; i < 8; i++) {
        p.set((i & 1) - .5, ((i >> 1) & 1) - .5, (i >> 2) - .5).applyMatrix4(m);
        const rx = p.x + castX * p.y, rz = p.z + castZ * p.y;
        const ax = p.x + castX * (p.y - .56), az = p.z + castZ * (p.y - .56);
        x0 = Math.min(x0, rx, ax); x1 = Math.max(x1, rx, ax);
        z0 = Math.min(z0, rz, az); z1 = Math.max(z1, rz, az);
      }
      const dims = [
        Math.hypot(m.elements[0], m.elements[1], m.elements[2]),
        Math.hypot(m.elements[4], m.elements[5], m.elements[6]),
        Math.hypot(m.elements[8], m.elements[9], m.elements[10]),
      ];
      out.push({ inv: inv.clone(), x0, x1, z0, z1, minDim: Math.min(...dims) });
    }
  }
  return out;
}

const rayOrigin = new THREE.Vector3();
function rayHitsCrane(boxes, px, py, pz, minDim = 0) {
  for (let i = 0; i < boxes.length; i++) {
    const b = boxes[i];
    if (b.minDim < minDim || px < b.x0 || px > b.x1 || pz < b.z0 || pz > b.z1) continue;
    rayOrigin.set(px, py, pz).applyMatrix4(b.inv);
    const e = b.inv.elements;
    const dx = e[0] * (-castX) + e[4] + e[8] * (-castZ);
    const dy = e[1] * (-castX) + e[5] + e[9] * (-castZ);
    const dz = e[2] * (-castX) + e[6] + e[10] * (-castZ);
    let t0 = -1e9, t1 = 1e9, ok = true;
    for (const [o, d] of [[rayOrigin.x, dx], [rayOrigin.y, dy], [rayOrigin.z, dz]]) {
      if (Math.abs(d) < 1e-12) {
        if (Math.abs(o) > .5) { ok = false; break; }
      } else {
        let a = (-.5 - o) / d, c = (.5 - o) / d;
        if (a > c) { const tmp = a; a = c; c = tmp; }
        if (a > t0) t0 = a;
        if (c < t1) t1 = c;
      }
    }
    if (ok && t0 <= t1 && t1 >= 0) return true;
  }
  return false;
}

function measureCraneOnReceivers(uniforms, cranes, useLiveYaw = false) {
  const boxes = craneBoxes(cranes, useLiveYaw);
  const sb = uniforms.setback.value;
  let gt = 0, hit = 0, fp = 0, missing = 0;
  let worstMissDist = 0, worstStructDist = 0;
  const regions = [[-31, 0, -35 - sb.y, -9 - sb.y], [18, 48 + sb.x, -34 - sb.y, -13 - sb.y]];
  const step = .25;
  for (const [x0, x1, z0, z1] of regions) {
    const nx = Math.round((x1 - x0) / step) + 1;
    const nz = Math.round((z1 - z0) / step) + 1;
    const gtGrid = new Uint8Array(nx * nz);
    const structGrid = new Uint8Array(nx * nz);
    const predGrid = new Uint8Array(nx * nz);
    for (let iz = 0; iz < nz; iz++) {
      const pz = z0 + iz * step;
      const sy = pz + sb.y;
      for (let ix = 0; ix < nx; ix++) {
        const px = x0 + ix * step;
        const onAsphalt = sy <= -27 || Math.abs(px) >= 37.3 + sb.x;
        const py = onAsphalt ? .56 : 0;
        const g = rayHitsCrane(boxes, px, py, pz, 0) ? 1 : 0;
        const gs = g && rayHitsCrane(boxes, px, py, pz, .12) ? 1 : 0;
        const val = uniforms.cranes?.value
          ? sampleCrane3D(uniforms, px - (onAsphalt ? 0 : castX * .56), pz + sb.y - (onAsphalt ? 0 : castZ * .56))
          : (onAsphalt ? receiverAsphaltShadow(uniforms, px, pz) : receiverWaterShadow(uniforms, px, pz));
        const p = val >= .5 ? 1 : 0;
        gtGrid[iz * nx + ix] = g;
        structGrid[iz * nx + ix] = gs;
        predGrid[iz * nx + ix] = p;
        if (g) {
          gt++;
          if (p) hit++;
          else missing++;
        } else if (p && uniforms.cranes?.value) fp++;
      }
    }
    for (let iz = 0; iz < nz; iz++) for (let ix = 0; ix < nx; ix++) {
      const idx = iz * nx + ix;
      if (!gtGrid[idx] || predGrid[idx]) continue;
      let best = Infinity;
      for (let r = 1; r <= 40 && best === Infinity; r++) {
        for (let dz = -r; dz <= r; dz++) for (let dx = -r; dx <= r; dx++) {
          if (Math.max(Math.abs(dx), Math.abs(dz)) !== r) continue;
          const xx = ix + dx, zz = iz + dz;
          if (xx >= 0 && xx < nx && zz >= 0 && zz < nz && predGrid[zz * nx + xx]) {
            best = Math.min(best, Math.hypot(dx, dz) * step);
          }
        }
      }
      if (best > worstMissDist) worstMissDist = best;
      if (structGrid[idx] && best > worstStructDist) worstStructDist = best;
    }
  }
  return { gt, hit, missing, fp, iou: hit / Math.max(1, gt + fp), worstMissDist, worstStructDist };
}

function footContact(uniforms, cranes) {
  const sb = uniforms.setback.value;
  const out = [];
  for (const [slot, crane] of cranes.entries()) {
    const c = Math.cos(hoists[slot].rest), s = Math.sin(hoists[slot].rest);
    for (const foot of [-1, 1]) for (const side of [-1, 1]) {
      const lx = foot * 3.31, lz = side * 1.96;
      const px = crane.position.x + lx * c + lz * s + castX * .35;
      const pz = crane.position.z - lx * s + lz * c + castZ * .35;
      out.push(receiverAsphaltShadow(uniforms, px, pz));
    }
  }
  return out;
}

const stages = [
  ...[0, .12, .17, .25, .34, .42, .51, .68, 1].map(reveal => ({ folded: true, tabletop: true, reveal })),
  ...[.2, .4, .6, .8, 1, .5, 0].map(closeup => ({ folded: true, tabletop: true, closeup })),
  { folded: true, tabletop: false, reveal: 1 },
  { folded: false, tabletop: false, reveal: 1 },
  { folded: false, tabletop: false, reveal: 1, eye: new THREE.Vector3(120, 43, -85) },
];

test('Crane shadows follow continuous stretch on asphalt and water with zero per-frame uploads and exact contact', t => {
  const { cranes, uniforms, frame } = buildTerminal(t);
  const yardVersion = uniforms.yard.value.version;
  const craneVersion = uniforms.cranes?.value?.version;
  const scales = new Set();
  for (const step of stages) {
    for (const seconds of [6.7, 11.3]) {
      frame({ ...step, seconds });
      const scale = cranes[0].scale.y;
      scales.add(scale);
      assert.ok(cranes.every(c => c.scale.y === scale));
      assert.equal(uniforms.yard.value.version, yardVersion, 'yard map never re-uploads');
      assert.equal(uniforms.cranes?.value?.version, craneVersion, 'crane volume never re-uploads');
      const m = measureCraneOnReceivers(uniforms, cranes, false);
      const label = JSON.stringify({ ...step, seconds, scale, m });
      assert.ok(m.iou >= .92, 'receiver IoU ' + label);
      assert.ok(m.worstMissDist <= .85, 'receiver gap ' + label);
      assert.ok(m.worstStructDist <= .51, 'structural receiver gap ' + label);
      const mYaw = measureCraneOnReceivers(uniforms, cranes, true);
      assert.ok(mYaw.iou >= .91, 'live-yaw receiver IoU ' + JSON.stringify(mYaw));
      const feet = footContact(uniforms, cranes);
      assert.ok(feet.every(v => v >= .95), 'foot contact ' + feet.join());
    }
  }
  assert.ok(uniforms.cranes?.value?.isData3DTexture, 'separate 3D crane shadow volume required');
  assert.equal(uniforms.cranes.value.format, THREE.RedFormat);
  assert.ok(Math.max(...scales) > 1.2399 && scales.size >= 8);
});

test('Water and east pier crane shadows keep continuity across setback.x and past wall=16 at full stretch', t => {
  const { cranes, uniforms, frame } = buildTerminal(t);
  frame({ folded: true, tabletop: true, reveal: 1, closeup: 0 });
  const boxes = craneBoxes(cranes, false);
  const sb = uniforms.setback.value;
  let farWaterHits = 0, farWaterShaded = 0;
  for (let pz = -13 - sb.y; pz <= -9 - sb.y; pz += .25) {
    for (let px = -12; px <= 0; px += .25) {
      if (!rayHitsCrane(boxes, px, 0, pz, .12)) continue;
      const wall = Math.min(37.3 - Math.abs(px), pz + sb.y + 27);
      if (wall > 15.8) {
        farWaterHits++;
        if (receiverWaterShadow(uniforms, px, pz) >= .35) farWaterShaded++;
      }
    }
  }
  assert.ok(farWaterHits >= 10, 'stretched boom reaches past wall=16');
  assert.equal(farWaterShaded, farWaterHits, 'stretched boom tip on water is not clipped by wall<16');

  frame({ folded: true, tabletop: true, reveal: 1, closeup: .5 });
  assert.ok(uniforms.setback.value.x >= 3.9, 'closeup shifts side quays');
  const closeupMeasure = measureCraneOnReceivers(uniforms, cranes, false);
  assert.ok(closeupMeasure.iou >= .92 && closeupMeasure.worstMissDist <= .85 && closeupMeasure.worstStructDist <= .51, JSON.stringify(closeupMeasure));
});

test('Different row counts, root yaws, scales and views keep accurate receiver shadows and standing parity', t => {
  for (const rowCount of [1, 3, 9]) {
    const { cranes, uniforms, frame } = buildHarbor(t, rowCount);
    for (const [folded, reveal, closeup, rootYaw, rootScale, eye] of [
      [true, 1, 0, Math.PI * .7, .61, new THREE.Vector3(-70, 314, 223)],
      [true, .42, .25, -1.2, 1.65, new THREE.Vector3(90, 260, 350)],
      [false, 1, 0, 0, 1, new THREE.Vector3(0, 126, 89)],
    ]) {
      frame({ folded, tabletop: folded, reveal, closeup, rootYaw, rootScale, eye });
      const m = measureCraneOnReceivers(uniforms, cranes, false);
      assert.ok(m.iou >= .92 && m.worstMissDist <= .85 && m.worstStructDist <= .51, JSON.stringify({ rowCount, folded, reveal, closeup, rootYaw, rootScale, m }));
      if (!folded) {
        assert.equal(uniforms.craneStretch.value[0].x, 0);
        assert.equal(uniforms.craneStretch.value[1].x, 0);
      }
    }
  }
});

test('Scenery separates static yard from cranes, replays both maps identically and keeps Metal shader contracts', t => {
  t.after(() => scenerySource(undefined));
  const { directory, bytes } = bakeScenery(() => {
    const h = buildTerminal(t);
    for (const step of stages) h.frame(step);
    buildTerminal(t).frame();
  });
  assert.equal(directory['port/shadow'].size, size * size);
  assert.ok(directory['port/shadow/cranes'].size > 10000);
  const live = buildTerminal(t);
  live.frame({ folded: true, tabletop: true, reveal: .51 });
  const liveYard = live.uniforms.yard.value.image.data.slice();
  const liveCranes = live.uniforms.cranes.value.image.data.slice();
  const liveRect = live.uniforms.craneRect.value.map(v => v.toArray());
  const liveMap = live.uniforms.craneMap.value.map(v => v.toArray());
  const liveStretch = live.uniforms.craneStretch.value.map(v => v.toArray());

  installScenery(directory, (start, length) => new Uint8Array(bytes.subarray(start, start + length)));
  const replay = buildTerminal(t);
  replay.frame({ folded: true, tabletop: true, reveal: .51 });
  assert.equal(Buffer.compare(replay.uniforms.yard.value.image.data, liveYard), 0, 'replayed yard pixels match live');
  assert.equal(Buffer.compare(replay.uniforms.cranes.value.image.data, liveCranes), 0, 'replayed crane volume matches live');
  assert.deepEqual(replay.uniforms.craneRect.value.map(v => v.toArray()), liveRect);
  assert.deepEqual(replay.uniforms.craneMap.value.map(v => v.toArray()), liveMap);
  assert.deepEqual(replay.uniforms.craneStretch.value.map(v => v.toArray()), liveStretch);

  const cranesEntry = directory['port/shadow/cranes'];
  bytes.fill(17, cranesEntry.start, cranesEntry.start + cranesEntry.size);
  installScenery(directory, (start, length) => new Uint8Array(bytes.subarray(start, start + length)));
  const injected = buildTerminal(t);
  injected.frame({ folded: true, tabletop: true, reveal: 1 });
  assert.ok(injected.uniforms.cranes.value.image.data.every(v => v === 17));
  assert.ok(!injected.uniforms.yard.value.image.data.includes(17));
  scenerySource(undefined);

  const record = () => bakeScenery(() => buildTerminal(t).frame());
  const asset = ({ directory: d, bytes: b }, key) => b.subarray(d[key].start, d[key].start + d[key].size);
  const usual = record();
  const rests = hoists.map(h => h.rest);
  try {
    hoists.forEach(h => { h.rest += .9; });
    const turned = record();
    assert.equal(Buffer.compare(asset(turned, 'port/shadow'), asset(usual, 'port/shadow')), 0, 'static yard shadow excludes cranes');
    assert.notEqual(Buffer.compare(asset(turned, 'port/shadow/cranes'), asset(usual, 'port/shadow/cranes')), 0, 'crane volume reflects crane yaw');
    const turnedView = buildTerminal(t);
    turnedView.frame({ folded: true, tabletop: true, reveal: 1 });
    const mTurned = measureCraneOnReceivers(turnedView.uniforms, turnedView.cranes, false);
    assert.ok(mTurned.iou >= .92 && mTurned.worstMissDist <= .85 && mTurned.worstStructDist <= .51, 'turned yaw ' + JSON.stringify(mTurned));
  } finally {
    hoists.forEach((h, i) => { h.rest = rests[i]; });
  }

  const check = buildTerminal(t);
  assert.equal(check.terminal.material.uniforms.yard, check.sea.material.uniforms.yard);
  assert.equal(check.terminal.material.uniforms.cranes, check.sea.material.uniforms.cranes);
  assert.equal(check.terminal.material.uniforms.craneStretch, check.sea.material.uniforms.craneStretch);
  assert.match(sunlight, /vec2\(w-lift\.x\*map\.w-rect\.x,q-rect\.y\)/);
  assert.match(check.terminal.material.fragmentShader, /shade = 1\.-\.86\*max\(yardShade\(site\),craneShade\(vec2\(p\.x,p\.z\+setback\.y\)\)\);/);
  assert.match(check.sea.material.fragmentShader, /if\(wall<16\.\)\s*\{[\s\S]*?yardShade\(footprint\)\*\(1\.-smoothstep\(13\.,16\.,wall\)\);\s*\}\s*castShadow = max\(castShadow,craneShade\(p\+vec2\(0\.,setback\.y\)\+\.24\*slope-shadowDirection\*\.56\)\);/);
  for (const mesh of [check.terminal, check.sea]) {
    const { frag } = shaderPair(programFor(mesh));
    assert.match(frag, /layout\(set=1,binding=\d+\) uniform sampler3D cranes;/);
    assert.match(frag, /textureLod\(cranes,/);
  }
});
