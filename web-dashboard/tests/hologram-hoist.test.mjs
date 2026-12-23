import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { breakwater } from '../hologram/worlds/breakwater.js';
import { metalwork } from '../hologram/worlds/cargo.js';
import { harbor } from '../hologram/worlds/harbor.js';
import { sunlight } from '../hologram/worlds/port-light.js';
import { terminal as wholeTerminal } from './fixtures/harbor-terminal.mjs';

function terminal(t) {
  const root = new THREE.Group();
  const ticks = [], views = [], cleanup = [];
  const phase = { time: { value: 0 } };
  const wave = new THREE.Texture();
  const kit = {
    root, phase, style: 'cinematic', exhibit: { items: Array(9) },
    textures: { acquire: name => name === 'northsea' ? wave : null },
    tick: fn => ticks.push(fn), prepareView: fn => views.push(fn), release: fn => cleanup.push(fn),
  };
  const batch = metalwork(kit);
  breakwater(kit, batch, 4.75);
  function frame(seconds, eye = new THREE.Vector3(0, 126, 89)) {
    phase.time.value = seconds;
    ticks.forEach(fn => fn(seconds));
    views.forEach(fn => fn(eye));
    root.updateMatrixWorld(true);
  }
  t.after(() => {
    cleanup.forEach(fn => fn());
    root.traverse(node => {
      node.geometry?.dispose();
      node.material?.dispose();
      node.dispose?.();
    });
    wave.dispose();
  });
  const cranes = root.children.filter(node => node.name === 'Lattice crane');
  return { root, batch, cranes, frame, phase };
}

function loadPose(crane) {
  const matrix = new THREE.Matrix4();
  crane.getMatrixAt(crane.count - 1, matrix);
  const local = new THREE.Vector3().setFromMatrixPosition(matrix);
  const world = local.clone().applyMatrix4(crane.matrixWorld);
  const trolley = new THREE.Matrix4();
  crane.getMatrixAt(crane.instanceMatrix.updateRanges[0].start / 16, trolley);
  return { local, world, reach: trolley.elements[12], drift: local.x - trolley.elements[12] };
}

test('Both hoists run a staged cycle with dwells, raised transit and a parked pose at time zero', t => {
  const { cranes, frame } = terminal(t);
  frame(0);
  for (const crane of cranes) {
    const pose = loadPose(crane);
    assert.ok(Math.min(Math.abs(pose.reach - 4.73), Math.abs(pose.reach - 11.43)) < .35, 'time zero reach ' + pose.reach);
    assert.ok(pose.world.y - .73 < 3.4, 'time zero bottom ' + (pose.world.y - .73));
    assert.ok(Math.abs(pose.drift) < .7, 'time zero drift ' + pose.drift);
  }
  for (const crane of cranes) {
    const samples = [];
    for (let s = 0; s <= 44; s += .2) {
      frame(s);
      samples.push(loadPose(crane));
    }
    const heights = samples.map(p => p.world.y);
    assert.ok(Math.max(...heights) - Math.min(...heights) > 3.4, 'lift range');
    let dwell = 0, run = 0;
    for (let i = 1; i < samples.length; i++) {
      run = Math.abs(samples[i].reach - samples[i - 1].reach) < .004 ? run + .2 : 0;
      dwell = Math.max(dwell, run);
    }
    assert.ok(dwell >= 1.4, 'longest dwell ' + dwell);
    const lowEnds = samples.filter(p => p.reach < 4.9 || p.reach > 11.3).map(p => p.world.y);
    const transit = samples.filter(p => Math.abs(p.reach - 8.08) < .4).map(p => p.world.y);
    assert.ok(Math.max(...transit) > Math.min(...lowEnds) + 2.5, 'transit clearance');
  }
});

test('Load motion is continuous across two full cycles with bounded decaying sway and taut ropes', t => {
  const { cranes, frame } = terminal(t);
  for (const crane of cranes) {
    let previous = null, maxDrift = 0, maxStep = 0, maxDriftStep = 0;
    const trace = [];
    for (let s = 0; s <= 80; s += .05) {
      frame(s);
      const pose = loadPose(crane);
      assert.ok(Number.isFinite(pose.world.x + pose.world.y + pose.world.z + pose.drift));
      if (previous) {
        maxStep = Math.max(maxStep, pose.world.distanceTo(previous.world));
        maxDriftStep = Math.max(maxDriftStep, Math.abs(pose.drift - previous.drift));
      }
      maxDrift = Math.max(maxDrift, Math.abs(pose.drift));
      trace.push({ s, reach: pose.reach, drift: pose.drift });
      previous = pose;
    }
    assert.ok(maxStep < .3, 'largest 50ms step ' + maxStep);
    assert.ok(maxDriftStep < .1, 'largest sway step ' + maxDriftStep);
    let finePrevious = null, fineStep = 0;
    for (let s = 0; s <= 40; s += .01) {
      frame(s);
      const drift = loadPose(crane).drift;
      if (finePrevious !== null) fineStep = Math.max(fineStep, Math.abs(drift - finePrevious));
      finePrevious = drift;
    }
    assert.ok(fineStep < .03, 'largest 10ms sway step ' + fineStep);
    assert.ok(maxDrift > .25 && maxDrift < .85, 'sway range ' + maxDrift);
    let settled = false;
    for (let i = 2; i < trace.length && !settled; i++) {
      const arrived = trace[i].reach < 4.85 && trace[i - 2].reach >= 4.85;
      if (!arrived) continue;
      const near = trace.filter(p => p.s >= trace[i].s && p.s < trace[i].s + 1).map(p => Math.abs(p.drift));
      const later = trace.filter(p => p.s >= trace[i].s + 2.5 && p.s < trace[i].s + 3.5).map(p => Math.abs(p.drift));
      if (near.length && later.length && Math.max(...near) > Math.max(...later) + .04) settled = true;
    }
    assert.ok(settled, 'sway decays after an inward traverse');
  }
});

test('The hanging container clears the portal sill, the ground and the trolley at every phase', t => {
  const { cranes, frame } = terminal(t);
  for (const crane of cranes) {
    for (let s = 0; s <= 44; s += .1) {
      frame(s);
      const pose = loadPose(crane);
      assert.ok(pose.reach >= 4.7 && pose.reach <= 11.46, 'reach ' + pose.reach);
      assert.ok(pose.world.y - .73 > .65, 'ground clearance ' + (pose.world.y - .73) + ' at ' + s);
      assert.ok(pose.local.y + .73 < 9.1, 'trolley clearance at ' + s);
      if (pose.local.x - 1.97 < 3.52) {
        assert.ok(pose.local.y - .73 > 2.45, 'sill clearance ' + (pose.local.y - .73) + ' at ' + s);
      }
    }
  }
});

test('Shadow uniforms track the container in root space and feed both receiving shaders', t => {
  const { root, batch, cranes, frame } = terminal(t);
  const water = root.getObjectByName('Singapore Strait').material;
  const quay = root.getObjectByName('Pasir Panjang terminal').material;
  assert.equal(water.uniforms.hoists.value, batch.hoists);
  assert.equal(quay.uniforms.hoists.value, batch.hoists);
  assert.match(water.fragmentShader, /water\*=\s*hoistShade\(p,0\.\)/);
  assert.match(quay.fragmentShader, /if\(kind==1\.\) shade\*=\s*hoistShade\(p\.xz,p\.y\)/);
  const [, castX, castZ] = sunlight.match(/shadowDirection = vec2\(([\d.]+),([\d.]+)\)/).map(Number);
  const seen = cranes.map(() => new THREE.Vector2());
  let travelled = [0, 0];
  for (const seconds of [0, 3.1, 6.7, 10, 14.4, 21]) {
    frame(seconds);
    frame(seconds, new THREE.Vector3(88, 200, 300));
    for (const [index, crane] of cranes.entries()) {
      const pose = loadPose(crane);
      const local = root.worldToLocal(pose.world.clone());
      const uniform = batch.hoists[index];
      assert.ok(Math.abs(uniform.x - local.x) < 1e-6, 'shadow x at ' + seconds);
      assert.ok(Math.abs(uniform.y - local.z) < 1e-6, 'shadow z at ' + seconds);
      assert.ok(Math.abs(uniform.z - local.y) < 1e-6, 'shadow height at ' + seconds);
      assert.ok(Math.abs(uniform.w - crane.rotation.y) < 1e-9, 'shadow yaw at ' + seconds);
      const foot = new THREE.Vector2(uniform.x + castX * uniform.z, uniform.y + castZ * uniform.z);
      const expected = new THREE.Vector2(local.x + castX * local.y, local.z + castZ * local.y);
      assert.ok(foot.distanceTo(expected) < 1e-6, 'sun footprint packing at ' + seconds);
      assert.ok(foot.distanceTo(new THREE.Vector2(local.x, local.z)) > .5, 'shadow leaves the plumb line at ' + seconds);
      if (seconds > 0) travelled[index] = Math.max(travelled[index], seen[index].distanceTo(new THREE.Vector2(uniform.x, uniform.y)));
      seen[index].set(uniform.x, uniform.y);
    }
  }
  assert.ok(travelled.every(distance => distance > 2), 'shadow travel ' + travelled);
  root.rotation.y = .7;
  root.position.set(40, 12, -80);
  frame(6.7);
  for (const [index, crane] of cranes.entries()) {
    const pose = loadPose(crane);
    const local = root.worldToLocal(pose.world.clone());
    assert.ok(Math.abs(batch.hoists[index].x - local.x) < 1e-5, 'root local x survives root motion');
    assert.ok(Math.abs(batch.hoists[index].y - local.z) < 1e-5, 'root local z survives root motion');
  }
});

test('Dynamic crane instances keep one tail update range and stay inside the build bounds', t => {
  const { cranes, frame } = terminal(t);
  frame(0);
  for (const crane of cranes) {
    const prefix = crane.instanceMatrix.array.slice(0, crane.instanceMatrix.updateRanges[0].start);
    if (!crane.boundingSphere) crane.computeBoundingSphere();
    const sphere = crane.boundingSphere.clone();
    const matrix = new THREE.Matrix4(), point = new THREE.Vector3();
    for (let s = 0; s <= 44; s += .25) {
      frame(s);
      assert.equal(crane.instanceMatrix.updateRanges.length, 1);
      const range = crane.instanceMatrix.updateRanges[0];
      assert.ok(range.start > 0 && range.start + range.count === crane.instanceMatrix.array.length, 'tail range');
      assert.deepEqual(crane.instanceMatrix.array.slice(0, range.start), prefix, 'static lattice changed at ' + s);
      for (let i = range.start / 16; i < crane.count; i++) {
        crane.getMatrixAt(i, matrix);
        for (let k = 0; k < 8; k++) {
          point.set((k & 1) - .5, ((k >> 1) & 1) - .5, ((k >> 2) & 1) - .5).applyMatrix4(matrix);
          assert.ok(sphere.containsPoint(point), 'bounds escape at ' + s + ' instance ' + i);
        }
      }
    }
  }
});

function fullHarbor(t) {
  const root = new THREE.Group();
  const phase = { time: { value: 0 }, enabled: true };
  const items = Array.from({ length: 9 }, (_, i) => ({
    label: 'Model ' + i, text: '$' + (20 + i * 9), id: 'id' + i, value: 20 + i * 9, state: 'measured',
  }));
  const frames = [], views = [], ticks = [], cleanup = [];
  harbor({
    phase, root, style: 'cinematic', selected: items[0].id, exhibit: { items, max: 100 },
    color: () => '#45b7ac',
    pick() {},
    release: fn => cleanup.push(fn),
    tick: fn => ticks.push(fn),
    animate: fn => frames.push(fn),
    prepareView: fn => views.push(fn),
    label(text, w, h) {
      const sign = new THREE.Mesh(new THREE.PlaneGeometry(w, h));
      sign.name = text;
      return sign;
    },
  });
  function frame(seconds, eye = new THREE.Vector3(0, 126, 89)) {
    phase.time.value = seconds;
    ticks.forEach(fn => fn(seconds));
    frames.forEach(fn => fn(1));
    root.updateMatrixWorld(true);
    views.forEach(fn => fn(eye));
    root.updateMatrixWorld(true);
  }
  t.after(() => cleanup.forEach(fn => fn()));
  frame(0);
  return { root, frame };
}

function instanceBoxes(mesh, accept) {
  const unit = new THREE.Box3(new THREE.Vector3(-.5, -.5, -.5), new THREE.Vector3(.5, .5, .5));
  const matrix = new THREE.Matrix4();
  const boxes = [];
  for (let i = 0; i < mesh.count; i++) {
    mesh.getMatrixAt(i, matrix);
    matrix.premultiply(mesh.matrixWorld);
    const box = unit.clone().applyMatrix4(matrix);
    if (accept(box, i)) boxes.push(box);
  }
  return boxes;
}

test('Swept loads never intersect data berths, signs, yard furniture or shuttle envelopes', t => {
  const { root, frame } = fullHarbor(t);
  const cranes = root.children.filter(node => node.name === 'Lattice crane');
  const yard = wholeTerminal(root);
  const section = yard.geometry.attributes.section;
  const corridor = box => box.max.z > -33 && box.min.z < -19 && box.max.x > -25 && box.min.x < 25 && box.max.y > .6;
  const furniture = instanceBoxes(yard, (box, i) => corridor(box) && ![54, 56].includes(section.getX(i)));
  const shuttles = instanceBoxes(yard, (box, i) => [54, 56].includes(section.getX(i)))
    .map(box => box.expandByVector(new THREE.Vector3(9.9, 0, 0)));
  const berths = root.getObjectsByProperty('name', 'Mooring berth')
    .flatMap(mesh => instanceBoxes(mesh, corridor));
  const signs = [];
  root.traverse(node => {
    if (node.isMesh && node.geometry?.type === 'PlaneGeometry' && node.parent?.name?.startsWith('Model')) {
      signs.push(new THREE.Box3().setFromObject(node));
    }
  });
  assert.ok(signs.length >= 18, 'signs found ' + signs.length);
  const unit = new THREE.Box3(new THREE.Vector3(-.5, -.5, -.5), new THREE.Vector3(.5, .5, .5));
  const matrix = new THREE.Matrix4();
  for (let s = 0; s <= 44; s += .2) {
    frame(s);
    for (const crane of cranes) {
      crane.getMatrixAt(crane.count - 1, matrix);
      matrix.premultiply(crane.matrixWorld);
      const load = unit.clone().applyMatrix4(matrix);
      for (const box of [...berths, ...signs, ...furniture]) {
        assert.ok(!load.intersectsBox(box), 'load hit scenery at ' + s);
      }
      for (const box of shuttles) {
        const planOverlap = load.min.x < box.max.x && load.max.x > box.min.x && load.min.z < box.max.z && load.max.z > box.min.z;
        assert.ok(!planOverlap || load.min.y > box.max.y, 'load hit shuttle envelope at ' + s);
      }
    }
  }
});
