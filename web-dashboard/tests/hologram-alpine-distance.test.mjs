import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { flightPeriod } from '../hologram/worlds/rescue-clock.js';

const { Vector3, Vector4, Matrix4 } = THREE;
const seat = new Vector3(.279, 226.632, 144.13);
const opened = 124.8481;

function alps(t) {
  const world = foldedWorld(t, exhibit('ribbon'), 0, 'cinematic', { gentle: true });
  world.size.top = 64;
  world.size.bottom = 810;
  world.stage.resize();
  const up = new Vector3(), normal = new Vector3();
  function pose(opening = opened, turn = 0, clock = 7.61) {
    world.frame(seat, turn, opening, 0, seat, clock);
    const tilt = (opening - 90) * Math.PI / 180;
    up.set(0, Math.cos(tilt), -Math.sin(tilt));
    normal.set(0, Math.sin(tilt), Math.cos(tilt));
    return view;
  }
  const view = { ...world, field: world.scene.getObjectByName('Snowfields'), up, normal, pose };
  return pose();
}

function ground(field, i) {
  const { position, layerData } = field.geometry.attributes;
  return new Vector4(position.getX(i), position.getY(i) + layerData.getX(i) * field.material.uniforms.buildup.value, position.getZ(i), 1);
}

function place(field, q, bare = false) {
  const u = field.material.uniforms;
  if (!u.scenicLift) return new Vector3().copy(q.clone().applyMatrix4(field.matrixWorld));
  const site = q.clone().applyMatrix4(u.valleyFrame.value);
  if (!bare) site.addScaledVector(u.scenicLift.value, Math.max(0, site.dot(u.scenicPlane.value)));
  site.applyMatrix4(u.valleyRoot.value);
  return new Vector3(site.x, site.y, site.z).divideScalar(site.w);
}

const shown = (field, i, bare = false) => place(field, ground(field, i), bare);

function reach(field, i) {
  const u = field.material.uniforms;
  return u.scenicPlane ? ground(field, i).applyMatrix4(u.valleyFrame.value).dot(u.scenicPlane.value) : -Infinity;
}

function watch(position, read) {
  const { itemSize } = position;
  position.array = new Proxy(position.array, {
    get(array, key) {
      if (typeof key === 'string' && Number(key) % itemSize === 0) read();
      return Reflect.get(array, key);
    },
  });
}

const onGlass = (eye, p, normal) => p.clone().sub(eye).multiplyScalar(-eye.dot(normal) / p.clone().sub(eye).dot(normal)).add(eye);
const median = v => Float64Array.from(v).sort()[v.length >> 1];

function strip(world) {
  const { field, up, normal } = world;
  const rows = [];
  const count = field.geometry.attributes.position.count;
  for (let i = 0; i < count; i++) {
    const bare = shown(field, i, true), p = shown(field, i);
    if (-bare.dot(normal) <= 0) continue;
    const g = onGlass(seat, bare, normal), height = g.dot(up);
    if (Math.abs(g.x) < 36 && height > 41 && height < 60) rows.push({ i, bare, p, g });
  }
  return rows;
}

function travel(rows, normal, step) {
  const a = seat.clone().addScaledVector(step, -8), b = seat.clone().addScaledVector(step, 8);
  return median(rows.map(({ p }) => onGlass(a, p, normal).distanceTo(onGlass(b, p, normal))));
}

test('Distant Alpine snowfields stay anchored on the seated sightline and move under 1.2 mm across a 16 mm lean', t => {
  const world = alps(t);
  const rows = strip(world);
  assert.ok(rows.length > 400, 'strip features ' + rows.length);
  const sideways = travel(rows, world.normal, new Vector3(1, 0, 0));
  assert.ok(sideways <= 1.2, 'distant strip median travel ' + sideways.toFixed(4) + ' mm');
  assert.ok(travel(rows, world.normal, new Vector3(0, 0, 1)) < 1.2);
  for (const { p, g } of rows) {
    assert.ok(onGlass(seat, p, world.normal).distanceTo(g) < 1e-6);
    assert.ok(-p.dot(world.normal) > 0);
  }
});

test('Only valley ground beyond the stage reach is drawn toward the seat, along straight lines and never through the glass', t => {
  const world = alps(t);
  for (const opening of [100, opened, 150]) for (const turn of [0, 28, -28, 90, 180]) {
    const { field, normal } = world.pose(opening, turn);
    const count = field.geometry.attributes.position.count;
    const { scenicLift } = field.material.uniforms;
    assert.ok(scenicLift.value.w > 0);
    for (let i = 0; i < count; i++) {
      const bare = shown(field, i, true), p = shown(field, i);
      if (reach(field, i) <= 0) assert.ok(p.distanceTo(bare) < 1e-9);
      if (-bare.dot(normal) > 0) assert.ok(-p.dot(normal) > 0, opening + '/' + turn + ' vertex ' + i);
    }
    const index = field.geometry.index.array;
    for (let k = 0; k < index.length; k += 3 * 97) {
      const [i, j] = [index[k], index[k + 1]];
      if (reach(field, i) <= 0 || reach(field, j) <= 0) continue;
      const m = place(field, ground(field, i).add(ground(field, j)).multiplyScalar(.5));
      const a = shown(field, i), b = shown(field, j), line = b.clone().sub(a);
      const along = m.clone().sub(a).dot(line) / line.lengthSq();
      assert.ok(along > 0 && along < 1 && m.distanceTo(a.addScaledVector(line, along)) < 1e-6);
    }
  }
});

test('Everything standing on the valley and the whole rescue flight stay on the unchanged side at every yaw and opening', t => {
  const toRoot = new Matrix4(), q = new Vector4();
  function clear(world, top, label) {
    const { scenicPlane, valleyRoot } = world.field.material.uniforms;
    top.traverse(node => {
      const position = node.geometry?.attributes?.position;
      if (!position || node.material === world.field.material || node.isInstancedMesh) return;
      toRoot.copy(valleyRoot.value).invert().multiply(node.matrixWorld);
      for (let i = 0; i < position.count; i++) {
        q.set(position.getX(i), position.getY(i), position.getZ(i), 1).applyMatrix4(toRoot);
        assert.ok(q.dot(scenicPlane.value) <= 1e-9, node.name + ' at ' + label + ' crosses by ' + q.dot(scenicPlane.value).toFixed(3));
      }
    });
  }
  const world = alps(t);
  for (const opening of [100, opened, 150]) for (const turn of [0, 28, -28, 90, 180]) {
    clear(world.pose(opening, turn), world.scene, opening + '/' + turn);
    for (let clock = 0; clock < flightPeriod; clock += flightPeriod / 7) {
      clear(world.pose(opening, turn, clock), world.scene.getObjectByName('Air rescue'), opening + '/' + turn + '/' + clock.toFixed(1));
    }
  }
});

test('Flat glass leaves the valley exactly where it was modelled', t => {
  const world = alps(t).pose(180);
  const { field } = world;
  assert.equal(field.material.uniforms.scenicLift.value.w, 0);
  const count = field.geometry.attributes.position.count;
  for (let i = 0; i < count; i += 13) assert.ok(shown(field, i).distanceTo(shown(field, i, true)) < 1e-9);
  const site = new Matrix4().multiplyMatrices(field.material.uniforms.valleyRoot.value, field.material.uniforms.valleyFrame.value);
  assert.ok(site.elements.every((v, k) => Math.abs(v - field.matrixWorld.elements[k]) < 1e-9));
});

test('Turning the Alpine valley reuses stationary supports and refits changed positions', t => {
  const world = alps(t);
  const eye = new Vector3(0, 400, 450);
  const positions = new Set();
  world.scene.traverse(node => {
    const p = node.geometry?.attributes?.position;
    if (node !== world.field && p && p.count > 10000) positions.add(p);
  });
  let reads = 0, size = 0;
  for (const p of positions) {
    size += p.count;
    watch(p, () => reads++);
  }
  assert.ok(size > 50000);
  const plane = world.field.material.uniforms.scenicPlane.value;
  const pose = turn => {
    world.frame(eye, turn, 133.05, 0, eye, 3);
    return plane.toArray();
  };
  const before = pose(0);
  reads = 0;
  const turns = [1, 7, 14, 28, 29, 0, -15, -32, -45, 85, 147, 180, 270];
  for (const turn of turns) pose(turn);
  assert.ok(reads < size * turns.length / 4, 'vertex reads ' + reads + ' across ' + size * turns.length + ' stationary positions');
  assert.deepEqual(pose(0), before);
  const support = [...positions].sort((a, b) => b.count - a.count)[0];
  const z = support.getZ(support.count - 1);
  const move = value => {
    support.setZ(support.count - 1, value);
    support.needsUpdate = true;
    return pose(0)[3];
  };
  assert.ok(Math.min(move(-1000), move(1000)) < before[3] - 10);
  move(z);
  assert.deepEqual(pose(0), before);
});

test('A changed support is read once per vertex and turns read supports without attribute getters', t => {
  const world = alps(t);
  const eye = new Vector3(0, 400, 450);
  const supports = [];
  world.scene.traverse(node => {
    const p = node.geometry?.attributes?.position;
    if (node !== world.field && p && p.count > 10000) supports.push(p);
  });
  const reads = new Map(supports.map(p => [p, 0]));
  let getters = 0;
  for (const p of supports) {
    watch(p, () => reads.set(p, reads.get(p) + 1));
    for (const name of ['getX', 'getY', 'getZ']) {
      const read = p[name];
      p[name] = function(i) {
        getters++;
        return read.call(this, i);
      };
    }
  }
  const plane = world.field.material.uniforms.scenicPlane.value;
  const pose = turn => {
    world.frame(eye, turn, 133.05, 0, eye, 3);
    return plane.toArray();
  };
  const turns = [1, 7, 14, 28, 29, 0, -15, -32, -45, 85, 147, 180, 270];
  const first = turns.map(pose);
  assert.equal(getters, 0);
  const support = supports.sort((a, b) => b.count - a.count)[0];
  const z = support.array[3 * support.count - 1];
  for (const value of [-1000, z]) {
    reads.set(support, 0);
    support.array[3 * support.count - 1] = value;
    support.needsUpdate = true;
    pose(0);
    assert.equal(reads.get(support), support.count);
  }
  assert.deepEqual(pose(0), first[5]);
  assert.deepEqual(turns.map(pose), first);
  assert.equal(getters, 0);
});

test('Normalized, half-float and interleaved supports reach exactly as far as their values stored plainly', t => {
  const world = alps(t);
  const root = world.field.parent.parent;
  const eye = new Vector3(0, 400, 450);
  const plane = world.field.material.uniforms.scenicPlane.value;
  const turns = [0, 28, -45, 147];
  const planes = () => turns.map(turn => {
    world.frame(eye, turn, 133.05, 0, eye, 3);
    return plane.toArray();
  });
  const reachWith = attribute => {
    const mesh = new THREE.Mesh(new THREE.BufferGeometry().setAttribute('position', attribute));
    mesh.userData.light = true;
    mesh.scale.setScalar(900);
    root.add(mesh);
    const result = planes();
    root.remove(mesh);
    return result;
  };
  const plain = attribute => new THREE.BufferAttribute(Float64Array.from({ length: 3 * attribute.count },
    (_, k) => [attribute.getX, attribute.getY, attribute.getZ][k % 3].call(attribute, Math.floor(k / 3))), 3);
  const values = [0, .2, -.9, .5, -.3, .97, -.6, .8, .1, .25, .95, -.4, .7, -.05, .33];
  const without = planes();
  for (const attribute of [
    new THREE.Int16BufferAttribute(values.map(v => Math.round(v * 32767)), 3, true),
    new THREE.Float16BufferAttribute(values.map(v => THREE.DataUtils.toHalfFloat(v)), 3),
    new THREE.InterleavedBufferAttribute(new THREE.InterleavedBuffer(new Float32Array(values.flatMap((v, k) => k % 3 === 2 ? [v, 7] : [v])), 4), 3, 0),
  ]) {
    const stored = reachWith(plain(attribute));
    assert.notDeepEqual(stored, without);
    assert.deepEqual(reachWith(attribute), stored);
  }
});

test('Supports changed through needsUpdate reach their new values in every storage', t => {
  const world = alps(t);
  const root = world.field.parent.parent;
  const eye = new Vector3(0, 400, 450);
  const plane = world.field.material.uniforms.scenicPlane.value;
  const pose = turn => {
    world.frame(eye, turn, 133.05, 0, eye, 3);
    return plane.toArray();
  };
  const run = (attribute, scale, change) => {
    const mesh = new THREE.Mesh(new THREE.BufferGeometry().setAttribute('position', attribute));
    mesh.userData.light = true;
    mesh.scale.setScalar(scale);
    root.add(mesh);
    const before = pose(0);
    change?.();
    const after = [0, 1, 0].map(pose);
    root.remove(mesh);
    return [before, ...after];
  };
  const plain = attribute => new THREE.BufferAttribute(Float64Array.from({ length: 3 * attribute.count },
    (_, k) => [attribute.getX, attribute.getY, attribute.getZ][k % 3].call(attribute, Math.floor(k / 3))), 3);
  for (const [attribute, scale, z] of [
    [new THREE.InterleavedBufferAttribute(new THREE.InterleavedBuffer(new Float32Array([0, 0, 100, 9, 0, 0, -100, 9]), 4), 3, 0), 1, -2000],
    [new THREE.Float32BufferAttribute([0, 0, 100, 0, 0, -100], 3), 1, -2000],
    [new THREE.Int16BufferAttribute([0, 0, 1638, 0, 0, -1638], 3, true), 2000, -1],
    [new THREE.Float16BufferAttribute([0, 0, 100, 0, 0, -100].map(v => THREE.DataUtils.toHalfFloat(v)), 3), 1, -2000],
  ]) {
    const original = run(plain(attribute), scale);
    const changed = run(attribute, scale, () => {
      attribute.setZ(1, z);
      attribute.needsUpdate = true;
    });
    const expected = run(plain(attribute), scale);
    assert.notDeepEqual(expected[1], original[0]);
    assert.deepEqual(changed, [original[0], ...expected.slice(1)]);
  }
});
