import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { readFileSync } from 'node:fs';
import { gzipSync } from 'node:zlib';

import { windpump, pumpMotion, pumpSite } from '../hologram/worlds/farm-windpump.js';
import { prairie } from '../hologram/worlds/prairie.js';
import { prairieWind } from '../hologram/worlds/farm-wind.js';
import { tractorPose } from '../hologram/worlds/farm-ground.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';

const AX = pumpSite.x, AZ = pumpSite.z;
const sstep = (x, a, b) => { const u = Math.min(1, Math.max(0, (x - a) / (b - a))); return u * u * (3 - 2 * u); };

function elev(x, z) {
  const d = Math.hypot(x, z);
  const bank = sstep(z, 12, 45) * (1 - sstep(d, 57, 106));
  const rise = 1.86 + 1.32 * Math.sin(0.094 * x + 0.107 * z) + 0.97 * Math.cos(0.144 * z - 0.051 * x);
  return bank * rise + sstep(d, 45, 132) * (5.4 + 3.8 * Math.sin(x * 0.047 + z * 0.024) + 2.13 * Math.cos(0.082 * z - 0.025 * x) + 1.6 * Math.sin(0.13 * x + 0.086 * z));
}
function groundH(x, z) {
  const l = Math.floor(x / 12) * 12, b = Math.floor(z / 12) * 12, u = (x - l) / 12, v = (z - b) / 12;
  const c = elev(l + 12, b), a = elev(l, b + 12);
  return u + v <= 1 ? (1 - u - v) * elev(l, b) + u * c + v * a : (u + v - 1) * elev(l + 12, b + 12) + (1 - v) * c + (1 - u) * a;
}
function windForce(px, pz, time, tilt) {
  const fault = [24 - px, -32 - pz];
  const r = Math.hypot(...fault);
  const inw = [fault[0] / Math.max(0.01, r), fault[1] / Math.max(0.01, r)];
  const wave = 0.466 * r + 3.45 * time;
  const lane = inw[0] * 54 + inw[1] * -37 + 0.061 * r + 0.47 * time;
  const filament = Math.sin(lane + 0.72 * Math.sin(0.37 * lane - 0.26 * time));
  const front = wave + 0.92 * Math.sin(px * 0.153 + pz * 0.094 + 0.87 * time) + 0.35 * filament;
  const crest = 0.5 + 0.5 * Math.sin(front);
  const ripple = Math.sin(2.26 * wave + 0.34 * px - 0.23 * pz);
  const pulse = 0.52 + 0.48 * Math.sin(0.184 * r + 1.293 * time + 0.099 * pz);
  const stream = sstep(filament, -0.61, 0.93);
  const u = time % 14, ga = u - 5.9 + 0.075 * r;
  const sg = (time > 0.0001 ? 1 : 0) * sstep(ga, -0.75, 0.35) * (1 - sstep(ga, 1.9, 4.4)) * (1 - sstep(r, 42, 68));
  const force = Math.min(1.48, 0.11 + (0.58 * crest * crest + 0.22 * stream) * (0.55 + 0.45 * pulse)
    + 0.14 * pulse + 0.051 * ripple + 0.52 * sg * (0.8 + 0.2 * Math.sin(11 * u - 0.35 * r)));
  if (tilt) {
    const turn = .39 + .29 * Math.sin(front - 1.18) + .113 * ripple + .28 * sg;
    tilt.set(inw[0]+turn*inw[1], 0, inw[1]-turn*inw[0]).normalize().multiplyScalar(.045 * force);
  }
  return force;
}

function prairieScene() {
  const root = new THREE.Group();
  const phase = { enabled: true, time: { value: 0 } };
  const animations = [], ticks = [], views = [], targets = new Map(), cleanup = [];
  const items = [0, 25, 100, 105, 160].map((value, i) => ({ id: 'bin-' + i, label: 'Account ' + i, state: 'measured', value }));
  const kit = {
    root, phase, style: 'cinematic', selected: items[0].id, exhibit: { items, max: 160, unit: '%' },
    release: fn => cleanup.push(fn),
    label(text, w, h, options) {
      const mesh = new THREE.Mesh(new THREE.PlaneGeometry(w, h), new THREE.MeshBasicMaterial());
      mesh.userData.text = text;
      mesh.userData.options = options;
      return mesh;
    },
    color: () => '#ffa542',
    pick: (node, item) => targets.set(node, item),
    animate: fn => animations.push(fn), tick: fn => ticks.push(fn), prepareView: fn => views.push(fn),
  };
  prairie(kit);
  const render = (t, time = 0, eye = new THREE.Vector3(0, 70, 190)) => {
    phase.time.value = time;
    for (const fn of animations) fn(t);
    for (const fn of ticks) fn(time);
    for (const fn of views) fn(eye);
    root.updateMatrixWorld(true);
  };
  render(1, 4);
  return { root, phase, render, targets, items, dispose: () => cleanup.forEach(fn => fn()) };
}

function pumpMeshes(root) {
  return [root.getObjectByName('Farm windpump'), root.getObjectByName('Windpump shadow')];
}

test('windpump adds exactly two draws inside the Prairie budget with no texture or cached scenery', t => {
  const { root, targets, dispose } = prairieScene();
  t.after(dispose);
  const [body, shade] = pumpMeshes(root);
  assert.ok(body && shade);
  let triangles = 0, draws = 0, pumpTris = 0;
  const tri = new THREE.Triangle();
  root.traverse(node => {
    if (!node.isMesh) return;
    const g = node.geometry;
    for (const attr of Object.values(g.attributes)) assert.ok(attr.array.every(Number.isFinite));
    const faces = (g.index?.count ?? g.attributes.position.count) / 3 * (g.instanceCount ?? 1);
    triangles += faces;
    draws++;
    if (node === body || node === shade) pumpTris += faces;
  });
  for (const mesh of [body, shade]) {
    assert.equal(mesh.parent, root);
    assert.equal(mesh.userData.light, true);
    assert.equal(mesh.raycast(), undefined);
    assert.deepEqual(Object.keys(mesh.material.uniforms), mesh === body ? ['seconds'] : ['seconds', 'reveal']);
    const { position, index } = mesh.geometry.attributes.position
      ? { position: mesh.geometry.attributes.position, index: mesh.geometry.index } : {};
    for (let i = 0; i < index.count; i += 3) {
      tri.setFromAttributeAndIndices(position, index.getX(i), index.getX(i + 1), index.getX(i + 2));
      assert.ok(tri.getArea() > 0, mesh.name);
    }
  }
  t.diagnostic(draws + ' draws, ' + triangles + ' triangles, pump ' + pumpTris);
  assert.ok(draws < 28 && triangles < 80000);
  assert.ok(pumpTris > 1500 && pumpTris < 4500);
  assert.equal(body.material.uniforms.seconds, shade.material.uniforms.seconds);
  assert.ok(body.material.vertexShader.includes(prairieWind));
  assert.ok(body.material.fragmentShader.includes('17.9') && shade.material.fragmentShader.includes('17.9'));
  const src = readFileSync(new URL('../hologram/worlds/farm-windpump.js', import.meta.url));
  const gz = gzipSync(src).length;
  t.diagnostic('module gzip ' + gz + ' of ' + src.length + ' bytes');
  assert.ok(gz < 8500);
  assert.ok(!src.includes('scenery(') && !src.includes('DataTexture') && !src.includes('/' + '/'));
  for (const bin of targets.keys()) {
    const ray = new THREE.Raycaster(new THREE.Vector3(bin.position.x, 13, 39), new THREE.Vector3(0, 0, -1));
    assert.equal(ray.intersectObject(root)[0].object.parent, bin);
  }
});

test('tower tapers, sails are cupped with scarlet tips and the gearbox is red', t => {
  const { root, dispose } = prairieScene();
  t.after(dispose);
  const [body] = pumpMeshes(root);
  const { position, paint, rig } = body.geometry.attributes;
  const hub = new THREE.Vector3(...pumpSite.hub), axis = new THREE.Vector3(...pumpSite.axis);
  let baseSpan = 0, topSpan = 0, scarletTips = 0, sailFaces = 0, redHead = 0;
  let axialMin = Infinity, axialMax = -Infinity;
  const p = new THREE.Vector3();
  for (let i = 0; i < position.count; i++) {
    p.fromBufferAttribute(position, i);
    const part = rig.getX(i);
    if (part === 4) continue;
    const r = paint.getX(i), g = paint.getY(i), b = paint.getZ(i);
    if (part === 0 && p.y < 0.6) baseSpan = Math.max(baseSpan, Math.abs(p.x - AX), Math.abs(p.z - AZ));
    if (part === 0 && p.y > 10.3 && p.y < 10.8) topSpan = Math.max(topSpan, Math.abs(p.x - AX), Math.abs(p.z - AZ));
    if (part === 1 && Math.abs(r - 0.4) < 0.01 && Math.abs(g - 0.075) < 0.01) redHead++;
    if (part !== 2) continue;
    const rel = p.clone().sub(hub);
    const along = rel.dot(axis);
    const radial = rel.addScaledVector(axis, -along).length();
    const isScarlet = Math.abs(r - 0.54) < 0.01 && Math.abs(g - 0.085) < 0.01;
    const isSail = Math.abs(r - 0.42) < 0.01 && Math.abs(g - 0.46) < 0.01;
    if (isScarlet && radial > 1.7) scarletTips++;
    if ((isSail || isScarlet) && radial > 0.6 && radial < 1.95) {
      sailFaces++;
      axialMin = Math.min(axialMin, along);
      axialMax = Math.max(axialMax, along);
    }
  }
  assert.ok(baseSpan > 1.7 && topSpan < 0.85, baseSpan + '/' + topSpan);
  assert.ok(scarletTips >= 18, String(scarletTips));
  assert.ok(sailFaces > 200 && axialMax - axialMin > 0.18, String(axialMax - axialMin));
  assert.ok(redHead > 50);
});

test('rotor motion is deterministic, weighty, lagged behind the wheat wind and stroboscopically safe', () => {
  assert.deepEqual(pumpMotion(0), { theta: 0, omega: 0, yaw: 0, furl: 0, crank: 0.7, cross: pumpMotion(0).cross, stroke: 0 });
  const sample = pumpMotion(37.85);
  pumpMotion(3);
  pumpMotion(120);
  assert.deepEqual(pumpMotion(37.85), sample);
  let prev = -1, steadyMin = Infinity, peak = 0, crossMin = Infinity, crossMax = -Infinity;
  for (let t = 0; t <= 140; t += 0.05) {
    const m = pumpMotion(t);
    assert.ok(m.theta >= prev, 'theta at ' + t);
    prev = m.theta;
    assert.ok(m.omega >= 0 && m.omega < 3.2, 'omega ' + m.omega);
    assert.ok(Math.abs(m.yaw) < 0.22, 'yaw ' + m.yaw);
    assert.ok(m.furl >= 0 && m.furl <= 0.42 && (m.furl === 0 || m.omega > 2.49));
    if (t >= 12) steadyMin = Math.min(steadyMin, m.omega);
    peak = Math.max(peak, m.omega);
    crossMin = Math.min(crossMin, m.cross);
    crossMax = Math.max(crossMax, m.cross);
  }
  assert.ok(steadyMin > 0.8 && peak > 2.3, steadyMin + '/' + peak);
  assert.ok(peak / 30 < (Math.PI * 2 / 18) / 3, 'sail step per 30 Hz frame');
  assert.ok(pumpMotion(0.5).omega < 0.4 * pumpMotion(12).omega, 'spin-up inertia');
  assert.ok(pumpMotion(4).omega > 1.4 && pumpMotion(4).theta > 3.5);
  assert.ok(crossMax - crossMin > 0.34 && crossMax - crossMin < 0.42, String(crossMax - crossMin));
  assert.ok(Math.abs((pumpMotion(100).crank - 0.7) / pumpMotion(100).theta - 0.375) < 1e-9);
  const times = [], forces = [];
  for (let t = 20; t <= 160; t += 0.1) { times.push(t); forces.push(windForce(AX, AZ, t)); }
  const corr = lag => {
    const a = [], b = [];
    for (let i = 0; i < times.length; i++) {
      const j = Math.round(i - lag / 0.1);
      if (j < 12 || j >= forces.length - 12) continue;
      let s = 0;
      for (let k = j - 12; k <= j + 12; k++) s += forces[k];
      a.push(s / 25);
      b.push(pumpMotion(times[i]).omega);
    }
    const ma = a.reduce((x, y) => x + y) / a.length, mb = b.reduce((x, y) => x + y) / b.length;
    let num = 0, da = 0, db = 0;
    for (let i = 0; i < a.length; i++) { num += (a[i] - ma) * (b[i] - mb); da += (a[i] - ma) ** 2; db += (b[i] - mb) ** 2; }
    return num / Math.sqrt(da * db);
  };
  const lags = [0, 0.5, 1, 1.5, 2];
  const corrs = lags.map(corr);
  const best = Math.max(...corrs);
  assert.ok(best > 0.55, corrs.join('/'));
  assert.ok(best > corrs[0] + 0.15, corrs.join('/'));
  assert.ok(lags[corrs.indexOf(best)] >= 0.5 && lags[corrs.indexOf(best)] <= 2);
});

test('The yawed crank pin drives a fixed-length connecting rod and the shadow rises with the windpump', () => {
  const root = new THREE.Group();
  let rise;
  windpump({root, animate: fn => { rise = fn; }});
  const [body, shade] = pumpMeshes(root);
  const [fx,,fz] = pumpSite.bearing;
  const guide = new THREE.Vector3(fx*.05+fz*.47, 0, fz*.05-fx*.47);
  for(let t=0;t<80;t+=.036) {
    const {crank,yaw,cross} = pumpMotion(t);
    const outward = .05+.19*Math.sin(crank);
    const pin = new THREE.Vector3(fx*outward+.6*fz,pumpSite.crankHeight+.19*Math.cos(crank),fz*outward-.6*fx);
    pin.applyAxisAngle(new THREE.Vector3(0,1,0),yaw);
    guide.y=cross;
    assert.ok(Math.abs(guide.distanceTo(pin)-1.75)<1e-8);
  }
  for (const t of [.1,.275,.35,.7,1,.5,0]) {
    rise(t);
    assert.equal(shade.material.uniforms.reveal.value,body.scale.y);
    assert.equal(body.visible,shade.visible);
    if(t===.275) assert.ok(Math.abs(body.scale.y-.5)<1e-7);
  }
  for(const mesh of [body,shade]){
    const source=mesh.material.vertexShader;
    assert.match(source,/pPin.y - sqrt\(.+ - dot\(radial, radial\)\)/);
    assert.equal(source.match(/pBend\(/g).length,2);
    mesh.geometry.dispose();
    mesh.material.dispose();
  }
  assert.match(shade.material.vertexShader,/p.y \*= reveal;[\s\S]+vec2 g = vec2\(p.x/);
});

test('reduced motion freezes both materials at the rest pose without rebuilding geometry', () => {
  const root = new THREE.Group();
  const phase = { enabled: false };
  const ticks = [];
  windpump({ root, phase, tick: fn => ticks.push(fn), animate: fn => fn(1) });
  const [body, shade] = pumpMeshes(root);
  const positions = body.geometry.attributes.position;
  const version = positions.version;
  const array = positions.array;
  for (const fn of ticks) fn(9);
  assert.equal(body.material.uniforms.seconds.value, 0);
  assert.equal(shade.material.uniforms.seconds.value, 0);
  phase.enabled = true;
  for (const fn of ticks) fn(9);
  assert.equal(body.material.uniforms.seconds.value, 9);
  for (const fn of ticks) fn(41.25);
  assert.equal(positions.array, array);
  assert.equal(positions.version, version);
});


test('pads, pump rod and the cast shadow meet the actual terrain', t => {
  const { root, dispose } = prairieScene();
  t.after(dispose);
  const [body, shade] = pumpMeshes(root);
  const terrain = new THREE.Mesh(root.getObjectByName('Prairie and wagon road').geometry);
  terrain.updateMatrixWorld(true);
  const ray = new THREE.Raycaster();
  const groundAt = (x, z) => {
    ray.set(new THREE.Vector3(x, 30, z), new THREE.Vector3(0, -1, 0));
    const hit = ray.intersectObject(terrain)[0];
    assert.ok(hit, x + '/' + z);
    return hit.point.y;
  };
  const { position, paint, rig } = body.geometry.attributes;
  const p = new THREE.Vector3();
  for (const sx of [-1, 1]) for (const sz of [-1, 1]) {
    const cx = AX + sx * 1.58, cz = AZ + sz * 1.58, gy = groundAt(cx, cz);
    let low = Infinity, high = -Infinity, n = 0;
    for (let i = 0; i < position.count; i++) {
      if (rig.getX(i) !== 0) continue;
      if (Math.abs(paint.getX(i) - 0.36) > 0.01 || Math.abs(paint.getY(i) - 0.34) > 0.01) continue;
      p.fromBufferAttribute(position, i);
      if (Math.hypot(p.x - cx, p.z - cz) > 0.5) continue;
      low = Math.min(low, p.y); high = Math.max(high, p.y); n++;
    }
    assert.ok(n >= 8 && low < gy + 0.02 && high > gy + 0.12, sx + '/' + sz + ' ' + low + '/' + high + '/' + gy);
  }
  let rodBase = Infinity, rodX = 0, rodZ = 0, rodN = 0, barrelTop = -Infinity;
  for (let i = 0; i < position.count; i++) {
    p.fromBufferAttribute(position, i);
    if (rig.getX(i) === 5) { rodBase = Math.min(rodBase, p.y); rodX += p.x; rodZ += p.z; rodN++; }
    if (rig.getX(i) === 0 && Math.abs(paint.getX(i) - 0.4) < 0.01 && p.y < 1.3 && Math.hypot(p.x - AX, p.z - AZ) < 2)
      barrelTop = Math.max(barrelTop, p.y);
  }
  assert.ok(rodN > 20 && rodBase < barrelTop, rodBase + '/' + barrelTop);
  assert.ok(Math.hypot(rodX / rodN - AX, rodZ / rodN - AZ) < 0.8);
  const sp = shade.geometry.attributes.position, sr = shade.geometry.attributes.rig;
  const [castX, castZ] = pumpSite.sunCast;
  let checked = 0, reach = 0;
  const project = q => [q.x + castX * q.y, q.z + castZ * q.y];
  for (let i = 0; i < sp.count; i += 5) {
    p.fromBufferAttribute(sp, i);
    if (sr.getX(i) !== 0) continue;
    const [gx, gz] = project(p);
    assert.ok(Math.abs(groundH(gx, gz) - groundAt(gx, gz)) < 0.02, gx + '/' + gz);
    reach = Math.max(reach, Math.hypot(gx - AX, gz - AZ));
    checked++;
  }
  assert.ok(checked > 20 && reach > 16, String(reach));
  const m = pumpMotion(4);
  const hub = new THREE.Vector3(...pumpSite.hub), axis = new THREE.Vector3(...pumpSite.axis);
  const yawQ = new THREE.Quaternion().setFromAxisAngle(new THREE.Vector3(0, 1, 0), m.yaw);
  let spun = 0;
  for (let i = 0; i < sp.count; i += 3) {
    if (sr.getX(i) !== 2) continue;
    p.fromBufferAttribute(sp, i);
    const q = p.clone().sub(hub).applyAxisAngle(axis, m.theta).add(hub)
      .sub(new THREE.Vector3(AX, 0, AZ)).applyQuaternion(yawQ).add(new THREE.Vector3(AX, 0, AZ));
    const [gx, gz] = project(q);
    assert.ok(Math.abs(groundH(gx, gz) + .074 - groundAt(gx, gz)) < 0.08, gx + '/' + gz);
    spun++;
  }
  assert.ok(spun > 30);
  assert.ok(shade.material.vertexShader.includes('2.02000') && shade.material.vertexShader.includes('1.01000'));
  assert.ok(shade.material.vertexShader.includes('smoothstep(12., 45., z)'));
});

function castShadow(mesh, seconds, rise, terrainHeight) {
  const { theta, yaw, crank, furl, stroke } = pumpMotion(seconds);
  const { position, rig } = mesh.geometry.attributes;
  const index = mesh.geometry.index.array;
  const hub = new THREE.Vector3(...pumpSite.hub), axis = new THREE.Vector3(...pumpSite.axis);
  const base = new THREE.Vector3(AX, 0, AZ), vertical = new THREE.Vector3(0, 1, 0);
  const face = new THREE.Vector3(...pumpSite.bearing), side = new THREE.Vector3(face.z, 0, -face.x);
  const gearbox = base.clone().addScaledVector(vertical, pumpSite.crankHeight).addScaledVector(face, .05).addScaledVector(side, .47);
  const [sx, sz] = pumpSite.sunCast;
  const tilt = new THREE.Vector3();
  windForce(AX, AZ, seconds, tilt);
  const points = [];
  const lift = Number(mesh.material.vertexShader.match(/pGround\(g.x, g.y\) \+ ([.\d]+)/)[1]);
  assert.ok(lift > 0 && lift < .08);
  let high = -Infinity, low = Infinity;
  for (let i = 0; i < position.count; i++) {
    const p = new THREE.Vector3().fromBufferAttribute(position, i);
    const part = rig.getX(i);
    if (part === 2) p.sub(hub).applyAxisAngle(axis, theta).add(hub);
    if (part === 3) p.sub(gearbox).applyAxisAngle(side, crank - .7).add(gearbox);
    if (part === 5) p.y += stroke;
    else if (part) p.sub(base).applyAxisAngle(vertical, yaw + (part === 6 ? furl : 0)).add(base);
    p.addScaledVector(tilt, sstep(p.y, 2, 9) ** 2);
    p.y *= rise;
    if (part === 2) {
      const height = p.y - terrainHeight(p.x, p.z);
      high = Math.max(high, height);
      low = Math.min(low, height);
    }
    p.x += sx * p.y;
    p.z += sz * p.y;
    p.y = groundH(p.x, p.z) + lift;
    points.push(p);
  }
  let min = Infinity;
  const sample = new THREE.Vector3();
  const inspect = () => { min = Math.min(min, sample.y - terrainHeight(sample.x, sample.z)); };
  for (let i = 0; i < index.length; i += 3) {
    sample.copy(points[index[i]]).add(points[index[i+1]]).add(points[index[i+2]]).multiplyScalar(1/3);
    inspect();
    for (let j = 0; j < 3; j++) {
      const a = points[index[i+j]], b = points[index[i+(j+1)%3]];
      for (const key of ['x', 'z', 'sum']) {
        const u = key === 'sum' ? a.x+a.z : a[key], v = key === 'sum' ? b.x+b.z : b[key];
        if (Math.floor(u/12) === Math.floor(v/12)) continue;
        sample.lerpVectors(a, b, (12*Math.ceil(Math.min(u,v)/12)-u)/(v-u));
        inspect();
      }
    }
  }
  return { min, high, low };
}

test('the cast wheel emerges with its sails and its shadow clears the terrain inside each triangle', t => {
  const { root, dispose, render } = prairieScene();
  t.after(dispose);
  const [, shade] = pumpMeshes(root);
  const { position } = root.getObjectByName('Prairie and wagon road').geometry.attributes;
  const heights = new Map();
  for (let i = 0; i < position.count; i++) heights.set(position.getZ(i)*1024 + position.getX(i), position.getY(i));
  const terrainHeight = (x,z) => {
    const a = Math.floor(x/12)*12, b = Math.floor(z/12)*12, u = (x-a)/12, v = (z-b)/12;
    const k = b*1024+a, along = heights.get(k+12), down = heights.get(k+12288);
    return u+v <= 1 ? heights.get(k)*(1-u-v) + along*u + down*v
      : heights.get(k+12300)*(u+v-1) + along*(1-v) + down*(1-u);
  };
  assert.match(shade.material.vertexShader, /vRise = smoothstep\(0\., .34, p.y - pGround\(p.x,p.z\)\)/);
  assert.match(shade.material.fragmentShader, /a\*vRise/);
  for (const time of [0, .3, 4.1, 9.4, 20, 31.65, 62]) {
    for (const progress of [.055, .09, .15, .275, .33, .42, .48, 1]) {
      render(progress, time);
      const { min, high, low } = castShadow(shade, time, shade.material.uniforms.reveal.value, terrainHeight);
      assert.ok(min > 0, time + '/' + progress + ' dips ' + min);
      if (progress === .055) assert.ok(high < 0, 'exposed rotor ' + high);
      if (progress === 1) assert.ok(low > .34);
    }
  }
});

test('footprint and tail sweep clear the roads, tractor and every silo layout', t => {
  const { root, dispose } = prairieScene();
  t.after(dispose);
  const [body] = pumpMeshes(root);
  const { position, rig } = body.geometry.attributes;
  const p = new THREE.Vector3();
  const roadX = z => 24 + 0.38 * z + 4 * Math.sin(0.077 * z);
  const bridleX = z => 17.6 + 6.8 * Math.cos((z - 9) * 0.094) - 0.391 * (z - 8) + 1.14 * Math.sin(0.238 * z);
  const centres = n => Array.from({ length: n }, (_, i) => -3 - (n - 1) * 5.2 + 10.4 * i);
  const cosY = Math.cos(tractorPose.yaw), sinY = Math.sin(tractorPose.yaw);
  let foot = 0;
  for (let i = 0; i < position.count; i++) {
    if (rig.getX(i) === 4) continue;
    p.fromBufferAttribute(position, i);
    if (p.y > 1.2) continue;
    foot++;
    assert.ok(Math.abs(p.x - roadX(p.z)) > 3.4, 'road ' + p.x + '/' + p.z);
    assert.ok(Math.abs(p.x - bridleX(p.z)) > 2.6 || p.z < 7, 'bridle ' + p.x + '/' + p.z);
    const dx = p.x - tractorPose.x, dz = p.z - tractorPose.z;
    const lu = cosY * dx - sinY * dz, lv = sinY * dx + cosY * dz;
    assert.ok(Math.abs(lu - 1) > 3.6 || Math.abs(lv) > 2.2, 'tractor ' + p.x + '/' + p.z);
    for (let n = 1; n <= 5; n++) for (const c of centres(n))
      assert.ok(Math.hypot(p.x - c, p.z + 2) > 4.9, 'silo ' + n + ' ' + p.x + '/' + p.z);
  }
  assert.ok(foot > 300);
  let tail = 0;
  for (const sweep of [-0.65, 0.65]) {
    const c = Math.cos(sweep), s = Math.sin(sweep);
    for (let i = 0; i < position.count; i++) {
      if (rig.getX(i) !== 6) continue;
      p.fromBufferAttribute(position, i);
      const qx = p.x - AX, qz = p.z - AZ;
      const x = AX + c * qx + s * qz, z = AZ - s * qx + c * qz;
      tail++;
      assert.ok(x > -31 && x < 34 && z > -6 && z < 20, 'tail ' + x + '/' + z);
      for (let n = 1; n <= 5; n++) for (const cx of centres(n))
        assert.ok(Math.hypot(x - cx, z + 2) > 4.9, 'tail silo ' + x + '/' + z);
      assert.ok(Math.hypot(x - 25, z + 32) > 25, 'tail funnel');
    }
  }
  assert.ok(tail > 100);
});

test('folded 126.02 degree view keeps the pump raised at the side third without covering readings', t => {
  const items = [43, 78, 56, 91, 22].map((value, i) => ({
    id: 'farm-' + i, label: 'Account ' + i, value, state: 'measured',
  }));
  const { scene, stage, frame, display } = foldedWorld(t, { id: 'quota', kind: 'columns', max: 100, unit: '%', items }, 0);
  const eye = { x: 15, y: 247, z: 182 };
  frame(eye, 0, 126.02, 6, eye);
  const modelRoot = scene.getObjectByName('Galvanized bin').parent.parent;
  const clock = scene.getObjectByName('Farm windpump').material.uniforms.seconds.value;
  const m = pumpMotion(clock);
  const site = pumpSite;
  const hubW = new THREE.Vector3(...site.hub), axisW = new THREE.Vector3(...site.axis);
  const yawPt = (p, a) => {
    const qx = p.x - site.x, qz = p.z - site.z, c = Math.cos(a), s = Math.sin(a);
    return new THREE.Vector3(site.x + c * qx + s * qz, p.y, site.z - s * qx + c * qz);
  };
  const pts = [new THREE.Vector3(site.x, 0, site.z)];
  for (const sx of [-1.58, 1.58]) for (const sz of [-1.58, 1.58]) pts.push(new THREE.Vector3(site.x + sx, 0, site.z + sz));
  const hub = yawPt(hubW, m.yaw);
  pts.push(hub);
  const axisY = axisW.clone().applyAxisAngle(new THREE.Vector3(0, 1, 0), m.yaw);
  const sideY = new THREE.Vector3(axisY.z, 0, -axisY.x).normalize();
  const radial = new THREE.Vector3().crossVectors(axisY,sideY);
  for (let i = 0; i < 16; i++) {
    const a = i * Math.PI / 8;
    pts.push(hub.clone().addScaledVector(sideY, Math.cos(a) * site.wheelRadius).addScaledVector(radial, Math.sin(a) * site.wheelRadius));
  }
  const body = scene.getObjectByName('Farm windpump');
  const pos = body.geometry.attributes.position, rig = body.geometry.attributes.rig;
  for (let i = 0; i < pos.count; i += 5) {
    if (rig.getX(i) === 6) pts.push(yawPt(new THREE.Vector3().fromBufferAttribute(pos, i), m.yaw + m.furl));
    if (rig.getX(i) === 0 && pos.getY(i) > 10.3) pts.push(new THREE.Vector3().fromBufferAttribute(pos, i));
  }
  const pumpBox = new THREE.Box2();
  for (const p of pts) {
    const [u, v] = display(modelRoot.localToWorld(p.clone()));
    pumpBox.expandByPoint(new THREE.Vector2(u, v));
  }
  const signs = scene.getObjectsByProperty('name', 'Enamel nameplate');
  assert.equal(signs.length, 5);
  for (const [index, sign] of signs.entries()) {
    const b = new THREE.Box2();
    const sp = sign.geometry.attributes.position;
    for (let i = 0; i < sp.count; i++) {
      const [u, v] = display(sign.localToWorld(new THREE.Vector3().fromBufferAttribute(sp, i)));
      b.expandByPoint(new THREE.Vector2(u, v));
    }
    assert.ok(!b.intersectsBox(pumpBox), 'sign ' + index);
    assert.equal(stage.point(...display(sign.getWorldPosition(new THREE.Vector3())))?.item, items[index]);
  }
  assert.ok(pumpBox.min.x > 0.25 && pumpBox.max.x < 0.5, JSON.stringify(pumpBox));
  const at = (x, y, z) => display(modelRoot.localToWorld(new THREE.Vector3(x, y, z)));
  const tractorUv = at(28.96, 1.6, 7.27), funnelUv = at(25, 29, -32), footUv = at(25, 2, -32);
  assert.ok(tractorUv[0] > pumpBox.max.x + 0.15, tractorUv + ' vs ' + pumpBox.max.x);
  assert.ok(funnelUv[1] < pumpBox.min.y - 0.1 && footUv[1] < pumpBox.min.y - 0.05);
  const th = (126.02 - 90) * Math.PI / 180;
  const hubScene = modelRoot.localToWorld(hub.clone());
  const baseScene = modelRoot.localToWorld(new THREE.Vector3(site.x, 0, site.z));
  assert.ok(Math.abs(baseScene.y) < 0.5 && baseScene.z > 10 && baseScene.z < 70, baseScene.toArray().join('/'));
  assert.ok(hubScene.y > 6 && hubScene.y < 18, String(hubScene.y));
  assert.ok(hubScene.y * Math.sin(th) + hubScene.z * Math.cos(th) > 8, 'clear of back glass');
  const uvLean = (eyeX, local) => {
    frame({ x: eyeX, y: 247, z: 182 }, 0, 126.02, 6, eye);
    return display(modelRoot.localToWorld(local.clone()));
  };
  const hubLocal = hub.clone(), baseLocal = new THREE.Vector3(site.x, 0, site.z);
  const shift = Math.abs((uvLean(49, hubLocal)[0] - uvLean(-19, hubLocal)[0])
    - (uvLean(49, baseLocal)[0] - uvLean(-19, baseLocal)[0])) * 939;
  t.diagnostic('hub rises ' + hubScene.y.toFixed(1) + ' mm, relative lean shift ' + shift.toFixed(1) + ' px at 939 wide');
  assert.ok(shift > 9, String(shift));
});
