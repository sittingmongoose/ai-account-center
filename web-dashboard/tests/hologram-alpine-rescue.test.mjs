import { architecture } from '../hologram/worlds/architecture.js';
import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { defaults } from '../hologram/projection.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { mountainRescue, flightPeriod } from '../hologram/worlds/alpine-air.js';
import { mast, hub, materials } from '../hologram/worlds/alpine-rescue.js';

const seat = new THREE.Vector3(15.64, 247.1, 180.62);
const near = (x, y) => assert.ok(Math.abs(x - y) < 1e-5, x + ' != ' + y);

function mountains(t) {
  const items = Array.from({ length: 48 }, (_, i) => ({
    at: i,
    end: i + 1,
    id: 'h' + i,
    series: 'snow',
    title: 'Alpine ' + i,
    value: i === 13 ? 100 : 10 + ((17 * i) % 70),
    state: 'measured',
  }));
  const world = foldedWorld(t, { id: 'weekly', kind: 'ribbon', items, max: 100, unit: '%' }, 13);
  world.frame(seat, 0, 126.02, 3, seat, 0);
  const plane = world.scene.getObjectByName('Air rescue');
  const ground = world.scene.getObjectByName('Snowfields');
  return { ...world, plane, ground, body: plane.children[0], coat: plane.children[1] };
}

test('The rescue canopy has a clear view of the crew and both swept rotors stay inside the draw bounds', (t) => {
  const { body, coat, scene, plane } = mountains(t);
  assert.equal(plane.children.length, 2);
  assert.ok(body.geometry.index.count / 3 + coat.geometry.index.count / 3 <= 6000);
  const trace = scene.getObjectByName('Summit trace');
  assert.ok(body.material.transparent && body.material.depthWrite && body.renderOrder > trace.renderOrder);
  assert.equal(body.material.blending, THREE.NoBlending);
  assert.ok(coat.material.transparent && !coat.material.depthWrite && coat.renderOrder > body.renderOrder);
  assert.equal(coat.material.blending, THREE.NormalBlending);
  assert.ok(body.material.depthTest && coat.material.depthTest);
  assert.equal(body.material.uniforms.spins, coat.material.uniforms.spins);
  const { position, normal, finish, joint } = body.geometry.attributes;
  const materialsUsed = new Set();
  const vector = new THREE.Vector3(),
    centre = new THREE.Vector3(),
    axis = new THREE.Vector3();
  for (const mesh of [body, coat]) {
    const g = mesh.geometry,
      tri = new THREE.Triangle(),
      idx = g.index.array;
    for (let k = 0; k < idx.length; k += 3) {
      tri.setFromAttributeAndIndices(g.attributes.position, idx[k], idx[k + 1], idx[k + 2]);
      assert.ok(tri.getArea() > 1e-7);
    }
  }
  for (let i = 0; i < position.count; i++) {
    const id = finish.getW(i),
      rotor = joint.getX(i);
    materialsUsed.add(id);
    near(vector.fromBufferAttribute(normal, i).length(), 1);
    vector.fromBufferAttribute(position, i);
    assert.ok(body.geometry.boundingSphere.containsPoint(vector));
    if (id === materials.port) assert.ok(vector.z < 0);
    if (id === materials.starboard) assert.ok(vector.z > 0);
    if (!rotor) continue;
    centre.fromArray(rotor === 1 ? mast : hub);
    axis.set(0, rotor === 1 ? 1 : 0, rotor === 2 ? 1 : 0);
    for (let j = 0; j < 64; j++) {
      vector
        .sub(centre)
        .applyAxisAngle(axis, Math.PI / 32)
        .add(centre);
      assert.ok(body.geometry.boundingSphere.containsPoint(vector));
    }
  }
  for (const id of Object.values(materials)) assert.ok(materialsUsed.has(id));
  const glass = coat.geometry.attributes;
  const layers = new Set(glass.joint.array.filter((_, i) => i % 2 === 0));
  assert.deepEqual(layers, new Set([0, 1, 2]));
  for (let i = 0; i < glass.joint.count && glass.joint.getX(i) === 0; i++) {
    vector.fromBufferAttribute(position, i);
    near(vector.distanceTo(centre.fromBufferAttribute(glass.position, i)), 0);
  }
});
function landscapeEnvelope(scene) {
  const grid = 144,
    cells = grid * grid;
  const roof = new Float32Array(cells),
    names = new Array(cells);
  function put(x0, x1, z0, z1, y, who) {
    for (let z = Math.max(-72, Math.floor(z0)); z <= Math.min(71, Math.floor(z1)); z++)
      for (let x = Math.max(-72, Math.floor(x0)); x <= Math.min(71, Math.floor(x1)); x++) {
        let i = (z + 72) * grid + x + 72;
        if (y > roof[i]) {
          roof[i] = y;
          names[i] = who;
        }
      }
  }
  for (const name of ['Snowfields', 'Spruce grove', 'Glacier lift', 'Chalet', 'Alpine ridge']) {
    let m = scene.getObjectByName(name);
    let { position, flex, layerData } = m.geometry.attributes;
    let ix = m.geometry.index.array;
    let a = new THREE.Vector3();
    for (let k = 0; k < ix.length; k += 3) {
      let minX = 1e5,
        minZ = 1e5,
        maxX = -1e5,
        maxZ = -1e5,
        maxY = 0;
      for (let j = 0; j < 3; j++) {
        let id = ix[k + j];
        a.fromBufferAttribute(position, id);
        if (name === 'Alpine ridge') a.applyMatrix4(m.parent.matrix);
        let r = flex ? 1.32 * Math.abs(flex.getZ(id)) : 0;
        minX = Math.min(minX, a.x - r);
        maxX = Math.max(maxX, a.x + r);
        minZ = Math.min(minZ, a.z - 0.21 * r);
        maxZ = Math.max(maxZ, a.z + 0.21 * r);
        maxY = Math.max(maxY, a.y + Math.max(0, layerData?.getX(id) ?? 0) + (flex?.getY(id) ?? 0) * 0.4);
      }
      put(minX, maxX, minZ, maxZ, maxY, name);
    }
  }
  for (let i = 0; i <= 150; i++) {
    let u = i / 150,
      x = 7.65 - 57 * u,
      z = 30.6 + 17 * u;
    put(x - 2.3, x + 2.3, z - 1.7, z + 1.7, 9.47 + 9.2 * Math.min(1, u / 0.9), 'Lift path');
  }
  return (p) => {
    let i = (Math.floor(p.z) + 72) * grid + Math.floor(p.x) + 72;
    return { gap: p.y - roof[i], obstacle: names[i] };
  };
}
test('The full flight and both rotor sweeps clear the snow, gusting trees, lift and tram at any phase', (t) => {
  const { scene, plane, body, frame } = mountains(t),
    margin = landscapeEnvelope(scene);
  const { position, joint } = body.geometry.attributes;
  const v = new THREE.Vector3();
  let smallest = Infinity;
  const passed = new Set();
  const check = () => {
    v.applyMatrix4(plane.matrix);
    const maxGain = 1.17, shear = .105 * v.y / (1 + .45 * .105);
    const ice = Math.max(
      Math.abs(v.x + shear) - 35.3 * maxGain,
      -16.2 - v.z + .424 * shear,
      v.z - .424 * shear - (22 * maxGain - 15.8),
      v.y - 39.4,
    );
    if (ice < 1) assert.fail('Swept rotor or hull in the full-height ridge at ' + v.toArray());
    const { gap, obstacle } = margin(v);
    if (gap < 1.5) assert.fail(obstacle + ' clearance ' + gap + ' at ' + v.toArray());
    smallest = Math.min(smallest, gap);
    passed.add(obstacle);
  };
  for (let i = 0; i < flightPeriod * 24; i++) {
    frame(seat, 0, 126.02, 3, seat, i / 24);
    for (let j = 0; j < position.count; j++) {
      if (joint.getX(j) > 0) continue;
      v.fromBufferAttribute(position, j);
      check();
    }
    for (let j = 0; j < 48; j++) {
      const a = (Math.PI * j) / 24;
      for (let r = 1; r <= 5.51; r += 0.75) {
        v.set(r * Math.sin(a), 1.45, r * Math.cos(a));
        check();
      }
      v.set(hub[0] + 0.9 * Math.sin(a), hub[1] + 0.9 * Math.cos(a), hub[2]);
      check();
    }
  }
  for (const name of ['Snowfields', 'Spruce grove', 'Lift path', 'Glacier lift']) assert.ok(passed.has(name));
  t.diagnostic('Minimum height over the conservative valley envelope ' + smallest.toFixed(2));
});

test('A bank carries the landing light, sun and swept shadow through the same folded pose', (t) => {
  const { plane, ground, body, frame, scene, display } = mountains(t);
  const { sunAxis, skyAxis, blur, spins } = body.material.uniforms,
    { air, sunrise } = ground.material.uniforms;
  const [hull, nose, mastPose, apron] = air.value;
  assert.equal(scene.getObjectByName('Spindrift').material.uniforms.air, air);
  assert.match(ground.material.fragmentShader, /chopperShade\(p,sun\)/);
  assert.match(ground.material.fragmentShader, /landingLight\(p,normalUp\)/);
  const forward = new THREE.Vector3(),
    up = forward.clone(),
    ray = forward.clone();
  let min = Infinity,
    max = -Infinity,
    bank = 0;
  for (let i = 0; i <= 84; i++) {
    const clock = i / 2;
    frame(seat, 0, 126.02, 3, seat, clock);
    const q = plane.quaternion;
    near(plane.position.distanceTo(hull), 0);
    near(hull.w, plane.scale.x);
    near(plane.scale.x, 1.225);
    near(forward.set(1, 0, 0).applyQuaternion(q).distanceTo(nose), 0);
    near(up.set(0, 1, 0).applyQuaternion(q).distanceTo(mastPose), 0);
    near(nose.w, spins.value.x + 0.45);
    near(mastPose.w, 1);
    near(apron.x, ground.parent.scale.y);
    near(apron.y, ground.parent.position.y);
    min = Math.min(min, hull.y);
    max = Math.max(max, hull.y);
    bank = Math.max(bank, 1 - up.y);
    const s = sunrise.value;
    const sun = ray.set(-0.85, 0.36 + 0.05 * s, 0.33 + 0.06 * s).normalize();
    near(sunAxis.value.clone().applyQuaternion(q).distanceTo(sun), 0);
    near(skyAxis.value.clone().applyQuaternion(q).y, 1);
  }
  assert.ok(bank > 0.025 && min < 14 && max > 32);
  frame(seat, 0, 126.02, 3, seat, 8.25);
  const parked = plane.matrixWorld.clone();
  const centre = plane.getWorldPosition(ray);
  const mid = display(centre);
  const fp = plane.matrix.clone();
  const phase = spins.value.clone();
  const saved = air.value.map((v) => v.toArray());
  for (const step of [-68, 68]) {
    const eye = seat.clone();
    eye.x += step;
    frame(eye, 0, 126.02, 3, seat, 8.25);
    assert.deepEqual(plane.matrixWorld.elements, parked.elements);
    assert.deepEqual(
      air.value.map((v) => v.toArray()),
      saved,
    );
    const projected = display(centre);
    assert.ok(Math.abs(mid[0] - projected[0]) > 0.01);
  }
  frame(seat, 0, 126.02, 3, seat, 8.25 + flightPeriod);
  plane.matrix.elements.forEach((v, i) => near(v, fp.elements[i]));
  near(spins.value.distanceTo(phase), 0);
  frame(seat, 0, 126.02, 3, seat, 0);
  const still = plane.matrix.clone();
  for (const clock of [5, 11, 31, 39, 57]) {
    frame(seat, 0, 126.02, 3, seat, clock, false);
    assert.deepEqual(plane.matrix.elements, still.elements);
    near(blur.value, 0);
    near(spins.value.length(), 0);
    near(mastPose.w, 0);
  }
});
test('Body and shadow enter together and the airframe clears both panes at the low pass', (t) => {
  const u = { clock: { value: 0 }, reveal: { value: 0 }, sunrise: { value: 0 } };
  const { plane, air, tick } = mountainRescue(architecture, { phase: { enabled: true } }, u);
  t.after(() =>
    plane.children.forEach((m) => {
      m.geometry.dispose();
      m.material.dispose();
    }),
  );
  let previous = -1;
  for (let i = 0; i <= 32; i++) {
    u.reveal.value = i / 32;
    tick(7);
    near(plane.scale.x, air.value[0].w);
    assert.equal(plane.visible, i > 0);
    assert.ok(plane.scale.x >= previous);
    previous = plane.scale.x;
  }
  const w = mountains(t),
    point = new THREE.Vector3();
  for (const angle of [108.7, 126.02, 136.78]) {
    for (const time of [0, 5, 8, 11, 13]) {
      w.frame(seat, 0, angle, 6, seat, time);
      for (const { geometry } of w.plane.children) {
        const attr = geometry.attributes.position;
        for (let i = 0; i < attr.count; i += 8) {
          point.fromBufferAttribute(attr, i).applyMatrix4(w.plane.matrixWorld);
          const [x, y] = w.display(point);
          assert.ok(x > 0.12 && x < 0.89 && y > 0.53 && y < 0.84, [angle, time, x, y].join(' '));
        }
      }
    }
  }
});

test('The flat overview keeps the whole 42 second rescue circuit inside one steady frame without shrinking the selected caption', (t) => {
  const { stage, scene, plane, size, display } = mountains(t);
  const label = scene.getObjectByName('Summit enamel').parent;
  const probes = [[3.4, 0, 0], [-8, 1.7, 0], [-1, -1.99, 1], [0, -1.99, -1]];
  for (let i = 0; i < 24; i++) {
    const a = (Math.PI * i) / 12;
    probes.push([5.33 * Math.cos(a), mast[1], 5.33 * Math.sin(a)]);
    probes.push([hub[0] + 0.89 * Math.cos(a), hub[1] + 0.89 * Math.sin(a), hub[2]]);
  }
  const point = new THREE.Vector3();
  for (const [width, height, top, bottom, x, y, z, angle, captionPx] of [
    [626, 890, 104, 748, 0, 260, 350, 0, 26.71],
    [626, 890, 104, 748, -70, 180, 240, 0, 34.36],
    [393, 852, 104, 748, -70, 180, 240, 0, 22.36],
    [393, 852, 83, 705, 0, 480, 280, 180, 13.71],
    [1280, 560, 86, 462, 70, 180, 240, 90, 13.88],
    [790, 581, 110, 464, -70, 420, 240, -45, 10.83],
  ]) {
    Object.assign(size, { width, height, bufferWidth: width * 2, bufferHeight: height * 2, top, bottom });
    stage.resize();
    let anchor;
    const eye = new THREE.Vector3(x, y, z);
    for (let tick = 0; tick < flightPeriod * 4; tick++) {
      stage.frame({ ...defaults, mode:'flat' }, eye, 1, tick / 4, tick > 0, 16, { angle: angle * Math.PI / 180 });
      scene.updateMatrixWorld(true);
      const center = display(point.setFromMatrixPosition(label.matrixWorld));
      if (anchor) {
        near(center[0], anchor[0]);
        near(center[1], anchor[1]);
      } else {
        anchor = center;
        const h = label.geometry.parameters.height;
        const upper = display(point.set(0, h / 2, 0).applyMatrix4(label.matrixWorld));
        const lower = display(point.set(0, -h / 2, 0).applyMatrix4(label.matrixWorld));
        const pixels = (lower[1] - upper[1]) * height;
        assert.ok(pixels >= captionPx && pixels - captionPx < .1, `${width}px at side ${x} has ${pixels}px of text plate`);
      }
      for (const v of probes) {
        const [u, y] = display(point.fromArray(v).applyMatrix4(plane.matrixWorld));
        assert.ok(u * width > 6 && (1 - u) * width > 6 && y * height > top + 6 && y * height < bottom - 6,
          `flight clipped at ${tick / 4}s, ${width}×${height}, turn ${angle} (${u}, ${y})`);
      }
    }
  }
});
