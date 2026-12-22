import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { contactPairs, worldLookup } from '../hologram/optics.js';
import { createProjection, defaults, modelSetback, setbackScale } from '../hologram/projection.js';
import { depthBudget, openingCheck, openingDepth, trackingDepth } from '../hologram/worlds/scenic-depth.js';
import { baseLanding, glassLanding, standingRelief } from '../hologram/subject.js';
import { farWall, recess } from '../hologram/recess.js';
import { skyPlane } from '../hologram/worlds/firmament.js';
import { lightScene } from '../hologram/studio.js';
import { paneContact, paneShadow, panePlane } from '../hologram/pane-shadows.js';
import { paneCasts, paneReceivers, paneShadowKey, paneShadowWords } from '../../ios-app/Renderer/pane-casts.js';
import { mirrorCamera } from '../hologram/worlds/mirror.js';
import { SIZES } from '../../ios-app/Renderer/feed.mjs';
import { scenePacket } from '../../ios-app/Renderer/packet.js';
import { metalWorld } from '../../ios-app/Renderer/world.js';
import { programFor, writesDepth } from '../../ios-app/Renderer/programs.js';
import { gunzipSync } from 'node:zlib';
import { readFileSync } from 'node:fs';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';

const radians = degrees => degrees * Math.PI / 180;
const wallNormal = opening => new THREE.Vector3(0, Math.sin(radians(opening - 90)), Math.cos(radians(opening - 90)));
const size = { width: 626, height: 890, bufferWidth: 1878, bufferHeight: 2670, top: 104, bottom: 748 };

test('contact shading keeps today\'s cliff unless the scaled rule is asked for', () => {
  for (const quality of [1, .95, .88]) {
    assert.equal(contactPairs(quality), 3);
    assert.equal(contactPairs(quality, true), 3);
  }
  for (const quality of [.87, .72, .6, .3]) assert.equal(contactPairs(quality), 0);
  assert.equal(contactPairs(.72, true), 2);
  assert.equal(contactPairs(.6, true), 1);
  assert.equal(contactPairs(.1, true), 1);
  let previous = 0;
  for (let quality = .05; quality <= 1; quality += .01) {
    const pairs = contactPairs(quality, true);
    assert.ok(pairs >= previous && pairs >= 1 && pairs <= 3, `pairs ${pairs} at ${quality}`);
    previous = pairs;
  }
});

test('the glass passes through the middle of the model box only when midGlass is set on the Duo', () => {
  assert.equal(modelSetback({ ...defaults, mode: 'duo', angle: 132 }), 0);
  assert.equal(modelSetback({ ...defaults, mode: 'flat', angle: 132, midGlass: true }), 0);
  for (const opening of [92, 105, 132.3, 150]) {
    const back = modelSetback({ ...defaults, mode: 'duo', angle: opening, midGlass: true });
    const middle = new THREE.Vector3(0, 21, 26 - back);
    assert.ok(Math.abs(middle.dot(wallNormal(opening))) < 1e-9, `box middle off the wall pane at ${opening}`);
  }
  assert.equal(modelSetback({ ...defaults, mode: 'duo', angle: 170, midGlass: true }),
    modelSetback({ ...defaults, mode: 'duo', angle: 150, midGlass: true }));
});

test('midGlass moves the overview world back onto the wall pane and leaves today\'s placement unset', t => {
  const opening = 132.3, seat = { x: 0, y: 400, z: 450 };
  const placed = {};
  for (const midGlass of [false, true]) {
    const fold = foldedWorld(t, exhibit('skyline'), 0, 'cinematic', midGlass ? { midGlass } : {});
    fold.frame(seat, 0, opening);
    const world = fold.scene.children.find(child => child.isGroup && child.children.some(node => node.children.length));
    placed[midGlass] = world.position.z / world.scale.x;
    const middle = world.localToWorld(new THREE.Vector3(0, 21, 26));
    if (midGlass) assert.ok(Math.abs(middle.dot(wallNormal(opening))) < 1e-6 * world.scale.x, 'box middle on the wall pane');
    else assert.ok(middle.dot(wallNormal(opening)) > 0, 'today the box middle stands in front of the wall pane');
  }
  const back = modelSetback({ ...defaults, mode: 'duo', angle: opening, midGlass: true });
  assert.ok(Math.abs(placed[true] + back) < 1e-9, `placed ${placed[true]} vs setback ${back}`);
  assert.ok(placed[false] > placed[true], `today ${placed[false]} stands in front of ${placed[true]}`);
});

function topEdgeHeights(fold, skip = () => false) {
  const [wall] = fold.passes();
  const limit = wall.farMm - fold.size.top / fold.size.height * wall.heightMm;
  const heights = [], names = [];
  let skipped = 0;
  const point = new THREE.Vector3(), full = new THREE.Matrix4(), instance = new THREE.Matrix4();
  const shown = node => { for (let n = node; n; n = n.parent) if (!n.visible) return false; return true; };
  fold.scene.updateMatrixWorld(true);
  fold.scene.traverse(node => {
    const position = node.geometry?.attributes?.position;
    if (!node.isMesh || !position || !node.layers.isEnabled(0) || !shown(node)) return;
    if (skip(node)) { skipped++; return; }
    for (let c = 0; c < (node.isInstancedMesh ? node.count : 1); c++) {
      full.copy(node.matrixWorld);
      if (node.isInstancedMesh) full.multiply(instance.fromArray(node.instanceMatrix.array, c * 16));
      for (let i = 0; i < position.count; i++) {
        point.fromBufferAttribute(position, i).applyMatrix4(full).project(wall.camera);
        heights.push(point.y >= -1 && point.z < 1 ? wall.nearMm + (point.y + 1) / 2 * (wall.farMm - wall.nearMm) - limit : -Infinity);
        names.push(node.name);
      }
    }
  });
  return { heights, names, skipped };
}

test('midGlass, alone and with the deep space or its preview, keeps whatever today keeps below the wall pane top edge inside it, in every world', t => {
  const opening = 132.3, seat = { x: 0, y: 400, z: 450 };
  const poses = [['skyline', 0], ['columns', 0], ['ribbon', 0], ['ring', 0], ['deck', 0], ['stack', 0], ['beams', 0], ['heat', 0], ['heat', -26]];
  const climbs = [];
  for (const [kind, turn] of poses) {
    const room = node => node.name === 'Deep space';
    const [today, midGlass, ...deep] = [{}, { midGlass: true }, { midGlass: true, deepSpace: true }, { midGlass: true, deepSpacePreview: true }].map(extra => {
      const fold = foldedWorld(t, exhibit(kind), kind === 'heat' ? 144 : 0, 'cinematic', extra);
      fold.frame(seat, turn, opening);
      return topEdgeHeights(fold, room);
    });
    assert.equal(midGlass.heights.length, today.heights.length, kind + ' vertex count');
    assert.deepEqual([midGlass.skipped, ...deep.map(d => d.skipped)], [0, 1, 1], `${kind}: the deep space is drawn only with deepSpace or its preview`);
    for (const room of deep) assert.deepEqual([room.heights, room.names], [midGlass.heights, midGlass.names], `${kind}: the deep space moves nothing of the world, so P1 with it stays inside`);
    const worst = new Map();
    let inside = 0;
    today.heights.forEach((height, i) => {
      if (height > 0) return;
      inside++;
      if (midGlass.heights[i] > Math.max(1e-6, worst.get(midGlass.names[i]) ?? 0)) worst.set(midGlass.names[i], midGlass.heights[i]);
    });
    assert.ok(inside > 1000, `${kind}: only ${inside} vertices below the top edge today`);
    for (const [name, climb] of [...worst].sort((a, b) => b[1] - a[1])) climbs.push(`${kind} turned ${turn}: ${name} climbs ${climb.toFixed(2)} mm`);
  }
  assert.deepEqual(climbs, [], 'past the wall pane top edge with midGlass');
});

test('the setback scale rule leaves every scale untouched without an extra setback and only shrinks with one', () => {
  const config = { ...defaults, mode: 'duo', auto: true, tabletop: true, midGlass: true, angle: 132.3, bendRadius: 7.45, seat: { x: 0, y: 400, z: 450 } };
  for (const scale of [.3, .7072, .9642, 1, 1.36]) {
    assert.equal(setbackScale(config, size, scale, 0), scale);
    assert.equal(setbackScale({ ...config, midGlass: false }, size, scale, 0), scale);
    let previous = scale;
    for (const setback of [1, 10, 32.1, 45.1]) {
      const shrunk = setbackScale(config, size, scale, setback);
      assert.ok(shrunk > 0 && shrunk < previous, `${scale} at ${setback}: ${shrunk}`);
      previous = shrunk;
    }
  }
  assert.equal(setbackScale({ ...config, seat: { x: 0, y: 20, z: 450 } }, size, .9, 45.1), .9);
});

test('the deep space depth is the smaller of the tracking bound and the pane height', () => {
  const share = trackingDepth.glassSlipMm / trackingDepth.errorMm;
  assert.ok(Math.abs(depthBudget(602, 79) - 602 * share / (1 - share)) < 1e-9);
  assert.equal(depthBudget(602, 40), 40);
  assert.equal(depthBudget(0, 79), 0);
  assert.equal(depthBudget(-5, 79), 0);
  assert.ok(depthBudget(900, 200) > depthBudget(450, 200));
});

test('the preview depth makes a far wall show a tenth more of itself on a 15 cm lean-in, up to two screen heights', () => {
  const { leanMm, opening, screens } = openingCheck;
  assert.deepEqual([leanMm, opening, screens], [150, .1, 2]);
  const shows = (distance, depth) => (distance - leanMm + depth) / (distance - leanMm) * distance / (distance + depth);
  for (const distance of [300, 450, 602.04, 900, 1400]) {
    const depth = openingDepth(distance, 1e5);
    assert.ok(depth > 0 && Math.abs(shows(distance, depth) - (1 + opening)) < 1e-9, `${distance}: ${depth} shows ${shows(distance, depth)}`);
    assert.ok(shows(distance, depth * .99) < 1 + opening && shows(distance, depth * 1.01) > 1 + opening, `${distance}: not the least depth`);
  }
  assert.ok(Math.abs(openingDepth(602.04, 157.72) - 259.7) < .1, `${openingDepth(602.04, 157.72)}`);
  assert.equal(openingDepth(1200, 157.72), screens * 157.72);
  assert.equal(openingDepth(1650, 157.72), screens * 157.72, 'no depth opens a tenth from this far, so the deepest allowed');
  assert.ok(openingDepth(150.01, 1e5) < .01, 'a lean that reaches the glass needs almost no depth');
  assert.equal(openingDepth(150, 1e5), 0);
  assert.equal(openingDepth(-5, 1e5), 0);
  let previous = 0;
  for (let distance = 100; distance < 2000; distance += 3) {
    const depth = openingDepth(distance, 157.72);
    assert.ok(depth >= previous && depth <= screens * 157.72, `${distance}: ${depth} after ${previous}`);
    previous = depth;
  }
});

function foldedPasses(opening, seat) {
  const projection = createProjection();
  const halfAngle = (180 - opening) * Math.PI / 360;
  const config = { ...defaults, mode: 'duo', auto: true, angle: opening, seat, bendRadius: 3.1 / halfAngle };
  return { config, passes: projection.update({ ...size, config, eye: seat }) };
}

test('the deep space is a box from the wall pane edges straight back along the wall normal to the depth rule or the preview depth, and exists only when asked for', () => {
  const opening = 132.3, seat = { x: 0, y: 400, z: 450 };
  const { config, passes } = foldedPasses(opening, seat);
  assert.equal(passes.length, 2);
  const [wall] = passes;
  const normal = wallNormal(opening);
  const tilt = radians(opening - 90);
  const distance = seat.y * Math.sin(tilt) + seat.z * Math.cos(tilt);
  const budget = depthBudget(distance, wall.farMm - wall.nearMm), preview = openingDepth(distance, wall.heightMm);
  assert.ok(budget > 50 && budget < 60 && preview > 250 && preview < 270, `budget ${budget}, preview ${preview}`);
  const room = recess();
  const scene = new THREE.Scene();
  room.update(scene, passes, config);
  assert.equal(room.mesh.visible, false);
  assert.equal(room.mesh.parent, null);
  assert.equal(farWall(config, passes), null);
  for (const [keys, expected] of [[{ deepSpace: true }, budget], [{ deepSpacePreview: true }, preview], [{ deepSpace: true, deepSpacePreview: true }, preview], [{ deepSpace: true }, budget]]) {
    const name = Object.keys(keys).join('+');
    room.update(scene, passes, { ...config, ...keys, mode: 'flat' });
    assert.equal(room.mesh.visible, false, name);
    assert.equal(farWall({ ...config, ...keys, mode: 'flat' }, passes), null, name);
    room.update(scene, passes.slice(0, 1), { ...config, ...keys });
    assert.equal(room.mesh.visible, false, name);
    assert.equal(farWall({ ...config, ...keys }, passes.slice(0, 1)), null, name);
    room.update(scene, passes, config);
    assert.equal(room.mesh.visible, false, name);
    room.update(scene, passes, { ...config, ...keys });
    assert.equal(room.mesh.visible, true, name);
    assert.equal(room.mesh.parent, scene, name);
    assert.equal(farWall({ ...config, ...keys }, passes), expected, name);
    const position = room.mesh.geometry.attributes.position;
    const points = Array.from({ length: position.count }, (_, i) => new THREE.Vector3().fromBufferAttribute(position, i));
    const depths = points.map(p => -p.dot(normal));
    const float = 1e-4;
    assert.ok(Math.abs(Math.max(...depths) - expected) < float, `${name}: depth ${Math.max(...depths)} vs ${expected}`);
    assert.ok(Math.min(...depths) > -float, `${name}: nothing of the room stands in front of the wall pane`);
    const up = new THREE.Vector3(0, Math.cos(tilt), -Math.sin(tilt));
    const mouth = [[-1, wall.nearMm], [1, wall.nearMm], [1, wall.farMm], [-1, wall.farMm]]
      .map(([side, along]) => new THREE.Vector3(side * wall.halfWidthMm, 0, 0).addScaledVector(up, along));
    for (const corner of mouth) {
      assert.ok(points.some(p => p.distanceTo(corner) < float), `${name}: the mouth reaches the pane corner ${corner.toArray()}`);
      assert.ok(points.some(p => p.distanceTo(corner.clone().addScaledVector(normal, -expected)) < float), `${name}: a far wall corner straight behind ${corner.toArray()}`);
    }
    assert.ok(points.every(p => Math.abs(p.x) <= wall.halfWidthMm + float), `${name}: no wider than the pane`);
    for (let face = 0; face < 4; face++) {
      const quad = points.slice(4 * face, 4 * face + 4);
      const front = quad.filter(p => Math.abs(p.dot(normal)) < float);
      assert.equal(front.length, 2, `${name}: wall ${face} starts at the wall pane`);
      for (const p of quad.filter(q => !front.includes(q))) {
        assert.ok(front.some(m => m.clone().addScaledVector(normal, -expected).distanceTo(p) < float), `${name}: wall ${face} runs straight back along the wall normal`);
      }
    }
    assert.ok(depths.slice(16).every(d => Math.abs(d - expected) < float), `${name}: far wall at its depth`);
    assert.equal(room.mesh.material.uniforms.reach.value, expected, name);
  }
  room.dispose();
  assert.equal(room.mesh.parent, null);
});

test('from the seat and on a 15 cm lean-in the far wall of the deep space and of its preview is in view and shrinks against the window as a rigid wall', () => {
  const opening = 132.3, seat = { x: 0, y: 400, z: 450 };
  const { config, passes } = foldedPasses(opening, seat);
  const normal = wallNormal(opening);
  const lean = new THREE.Vector3(seat.x, seat.y, seat.z).addScaledVector(normal, -150);
  const distance = new THREE.Vector3(seat.x, seat.y, seat.z).dot(normal), near = distance - 150;
  for (const [keys, lowest] of [[{ deepSpace: true }, .7], [{ deepSpacePreview: true }, .35]]) {
    const name = Object.keys(keys).join('+');
    const room = recess();
    room.update(new THREE.Scene(), passes, { ...config, ...keys });
    const depth = farWall({ ...config, ...keys }, passes);
    const position = room.mesh.geometry.attributes.position;
    const far = [16, 17, 18, 19].map(i => new THREE.Vector3().fromBufferAttribute(position, i));
    const seen = eye => {
      const [wall] = createProjection().update({ ...size, config, eye });
      const ndc = far.map(p => p.clone().project(wall.camera));
      const [x0, x1] = [Math.min(...ndc.map(v => v.x)), Math.max(...ndc.map(v => v.x))];
      const [y0, y1] = [Math.min(...ndc.map(v => v.y)), Math.max(...ndc.map(v => v.y))];
      const inside = Math.max(0, Math.min(1, x1) - Math.max(-1, x0)) * Math.max(0, Math.min(1, y1) - Math.max(-1, y0));
      return { shown: inside / ((x1 - x0) * (y1 - y0)), pane: inside / 4, width: x1 - x0 };
    };
    const [rest, leaning] = [seen(seat), seen(lean)];
    assert.ok(rest.shown > .9 && leaning.shown > .9, `${name}: far wall in view ${rest.shown} at rest, ${leaning.shown} leaning in`);
    assert.ok(rest.pane > lowest && leaning.pane > lowest - .1, `${name}: far wall fills ${rest.pane} of the pane at rest, ${leaning.pane} leaning in`);
    const rigid = near / (near + depth) * (distance + depth) / distance;
    assert.ok(Math.abs(leaning.width / rest.width - rigid) < 1e-3, `${name}: far wall against the window ${leaning.width / rest.width} vs ${rigid}`);
    room.dispose();
  }
});

test('the deep space is an open lattice that darkens and lights what lies behind it and hides nothing', () => {
  const { config, passes } = foldedPasses(132.3, { x: 0, y: 400, z: 450 });
  const room = recess();
  room.update(new THREE.Scene(), passes, { ...config, deepSpace: true });
  const { material } = room.mesh;
  assert.equal(material.transparent, true);
  assert.equal(material.depthWrite, false, 'the lattice never hides the world behind it');
  assert.equal(material.blending, THREE.NormalBlending, 'not only added light, so it shows on bright skies');
  assert.equal(material.premultipliedAlpha, true);
  assert.ok(room.mesh.renderOrder < 0, 'before every other transparent surface');
  room.dispose();
});

test('with the deep space or its preview on, a sky plane inside the room moves back onto its far wall and every other sky keeps its depth', () => {
  const opening = 132.3, seat = { x: 0, y: 400, z: 450 };
  const { config, passes } = foldedPasses(opening, seat);
  const tilt = radians(opening - 90);
  const eye = passes[0].camera.position;
  const reach = eye.y * Math.sin(tilt) + eye.z * Math.cos(tilt);
  const placed = (keys, depth) => {
    const plane = skyPlane();
    plane.place({ config: { ...config, ...keys }, passes }, depth);
    return plane.uniforms.skyAxis.value;
  };
  const canyon = () => 32;
  for (const [keys, low, high] of [[{ deepSpace: true }, 40, 70], [{ deepSpacePreview: true }, 250, 270], [{ deepSpace: true, deepSpacePreview: true }, 250, 270]]) {
    const name = Object.keys(keys).join('+');
    const room = farWall({ ...config, ...keys }, passes);
    assert.ok(room > low && room < high, `${name}: far wall ${room}`);
    for (const depth of [21, 32, 34, room - 1e-3, room, room + 1e-3, 150, 400, canyon]) {
      const today = typeof depth === 'function' ? depth() : depth;
      const off = placed({}, depth), on = placed(keys, depth);
      const span = Math.max(1, reach + today), deep = Math.max(1, reach + Math.max(today, room));
      assert.deepEqual(off.toArray(), [Math.sin(tilt) / span, Math.cos(tilt) / span], `unset ${today}`);
      assert.deepEqual(on.toArray(), [Math.sin(tilt) / deep, Math.cos(tilt) / deep], `${name} ${today}`);
    }
    assert.equal(placed(keys, 0).length(), 0, `${name}: an infinitely far sky stays infinitely far`);
    const flat = skyPlane();
    flat.place({ config: { ...config, ...keys, mode: 'flat' }, passes }, 34);
    assert.equal(flat.uniforms.skyAxis.value.length(), 0, name);
  }
  assert.equal(placed({}, 0).length(), 0);
});

function landed(thickness, opening = 132.3) {
  const eye = new THREE.Vector3(0, 400, 450);
  const point = new THREE.Vector3(0, 30, 40);
  const half = new THREE.Vector3(10, thickness / 2, 10);
  const corners = [];
  for (let bit = 0; bit < 8; bit++) corners.push(new THREE.Vector3(
    point.x + (bit & 1 ? half.x : -half.x), point.y + (bit & 2 ? half.y : -half.y), point.z + (bit & 4 ? half.z : -half.z)));
  const shift = baseLanding(point, corners, eye, opening, new THREE.Vector3());
  const glass = glassLanding(point, eye, opening, new THREE.Vector3(), new THREE.Vector3());
  const normal = new THREE.Vector3();
  glassLanding(point, eye, opening, new THREE.Vector3(), normal);
  const heights = corners.map(c => c.clone().add(shift).dot(normal));
  const today = corners.map(c => c.clone().add(glass).dot(normal));
  const ray = point.clone().add(shift).sub(point.clone().add(glass));
  const sight = eye.clone().sub(point.clone().add(glass));
  return { front: Math.max(...heights), back: Math.min(...heights), todayBack: Math.min(...today),
    along: ray.clone().cross(sight).length() / sight.length(), normal };
}

test('the close-up base sits at the glass with the front 12 to 25 mm out along the line of sight', () => {
  const inRange = landed(18);
  assert.ok(Math.abs(inRange.todayBack + 9) < 1e-9, `today the base sits half the depth behind the glass: ${inRange.todayBack}`);
  assert.ok(Math.abs(inRange.back) < 1e-9, `base at the glass: ${inRange.back}`);
  assert.ok(Math.abs(inRange.front - 18) < 1e-9);
  const deep = landed(40);
  assert.ok(Math.abs(deep.front - standingRelief.most) < 1e-9, `front ${deep.front}`);
  assert.ok(Math.abs(deep.back - (standingRelief.most - 40)) < 1e-9);
  const thin = landed(6);
  assert.ok(Math.abs(thin.front - standingRelief.least) < 1e-9, `front ${thin.front}`);
  for (const case_ of [inRange, deep, thin]) assert.ok(case_.along < 1e-6, 'moves only along the line of sight');
});

test('pane shadows aim the existing key light so it can reach both panes, and return it when off', () => {
  const scene = new THREE.Scene();
  const renderer = { extensions: { has: () => false } };
  const lights = {};
  assert.equal(lightScene(scene, renderer, lights), null);
  const key = lights.key;
  const rest = key.position.clone();
  const travel = () => key.target.position.clone().sub(key.position).normalize();
  const floor = new THREE.Vector3(0, 1, 0);
  assert.ok(travel().dot(wallNormal(132.3)) > 0, 'today the key light shines from behind the wall pane');
  assert.equal(lights.aim(false), false);
  assert.equal(lights.aim(true), true);
  assert.equal(lights.aim(true), false);
  for (const opening of [100, 132.3, 150]) assert.ok(travel().dot(wallNormal(opening)) < -.5, `faces the wall at ${opening}`);
  assert.ok(travel().dot(floor) < -.5, 'faces the floor');
  assert.ok(Math.abs(key.position.distanceTo(key.target.position) - paneShadow.reach) < 1e-9);
  assert.equal(lights.aim(false), true);
  assert.ok(key.position.equals(rest));
  const plain = new THREE.Scene();
  lightScene(plain, renderer);
  const plainKey = plain.children.find(child => child.isDirectionalLight && child.castShadow);
  assert.ok(plainKey.position.equals(rest));
});

test('each pane shadow lands on the plane of its own pane, also when a close-up inclines the panes', () => {
  const near = (a, b) => a.distanceTo(b) < 1e-6;
  const plane = new THREE.Vector4();
  const normal = camera => { panePlane(camera, plane); assert.equal(plane.w, 0); return new THREE.Vector3(plane.x, plane.y, plane.z); };
  for (const opening of [100, 132.3, 150]) {
    const { passes: [upper, lower] } = foldedPasses(opening, { x: 0, y: 400, z: 450 });
    assert.ok(near(normal(upper.camera), wallNormal(opening)), `wall at ${opening}`);
    assert.ok(near(normal(lower.camera), new THREE.Vector3(0, 1, 0)), `floor at ${opening}`);
    const incline = .4;
    for (const { camera } of [upper, lower]) {
      camera.rotation.x += incline;
      camera.updateMatrixWorld();
    }
    const floor = normal(lower.camera);
    assert.ok(near(floor, new THREE.Vector3(0, Math.cos(incline), Math.sin(incline))), `inclined floor at ${opening}`);
    assert.ok(floor.angleTo(new THREE.Vector3(0, 1, 0)) > .39, 'a fixed world floor would miss the inclined pane');
    assert.ok(near(normal(upper.camera), wallNormal(opening).applyAxisAngle(new THREE.Vector3(1, 0, 0), incline)));
  }
});

function castScene() {
  const scene = new THREE.Scene();
  const holder = new THREE.Group();
  const shape = new THREE.BoxGeometry(4, 4, 4);
  const surface = side => new THREE.ShaderMaterial({ side });
  const solid = new THREE.Mesh(shape, surface(THREE.FrontSide));
  solid.castShadow = true;
  solid.position.set(3, 9, 12);
  const sheet = new THREE.Mesh(new THREE.PlaneGeometry(5, 5), surface(THREE.DoubleSide));
  sheet.userData.paneCaster = true;
  const crowd = new THREE.InstancedMesh(shape, surface(THREE.FrontSide), 6);
  crowd.castShadow = true;
  crowd.count = 4;
  const glow = new THREE.Mesh(new THREE.BoxGeometry(2, 2, 2), new THREE.ShaderMaterial({ transparent: true }));
  const floorOnly = new THREE.Mesh(new THREE.BoxGeometry(3, 3, 3), surface(THREE.FrontSide));
  floorOnly.castShadow = true;
  floorOnly.layers.set(1);
  holder.add(solid, sheet, crowd);
  scene.add(holder, glow, floorOnly);
  scene.updateMatrixWorld(true);
  return { scene, holder, solid, sheet, crowd, glow, floorOnly };
}

const graph = scene => {
  const nodes = [];
  scene.traverse(node => nodes.push(node.uuid));
  return nodes.join();
};

test('native pane shadows leave the scene untouched unless paneShadows is on for both Duo panes', () => {
  const { scene } = castScene();
  const before = graph(scene);
  const casts = paneCasts();
  const { config: duo, passes } = foldedPasses(132.3, { x: 0, y: 400, z: 450 });
  const rows = size.bufferHeight;
  assert.equal(casts.update(scene, passes, duo, rows), false);
  assert.equal(casts.update(scene, passes, { ...duo, mode: 'flat', paneShadows: true }, rows), false);
  assert.equal(casts.update(scene, passes.slice(0, 1), { ...duo, paneShadows: true }, rows), false);
  assert.equal(graph(scene), before);
  assert.equal(casts.receivers, null);
  assert.equal(casts.update(scene, passes, { ...duo, paneShadows: true }, rows), true);
  assert.notEqual(graph(scene), before);
  assert.equal(casts.receivers.length, 2 * paneShadowWords);
  assert.equal(casts.update(scene, passes, duo, rows), false);
  assert.equal(graph(scene), before);
  assert.equal(casts.receivers, null);
  casts.dispose();
});

test('native pane shadows copy every shadow caster the web shadow map would draw, once, into the key light pass only', () => {
  const { scene, holder, solid, sheet, crowd, glow, floorOnly } = castScene();
  const back = new THREE.Mesh(new THREE.BoxGeometry(2, 2, 2), new THREE.ShaderMaterial({ side: THREE.BackSide }));
  back.castShadow = true;
  const chosen = new THREE.Mesh(new THREE.BoxGeometry(2, 2, 2), new THREE.ShaderMaterial({ side: THREE.FrontSide }));
  chosen.material.shadowSide = THREE.DoubleSide;
  chosen.castShadow = true;
  holder.add(back, chosen);
  scene.updateMatrixWorld(true);
  const casts = paneCasts();
  const { config: duo, passes } = foldedPasses(132.3, { x: 0, y: 400, z: 450 });
  const config = { ...duo, paneShadows: true };
  casts.update(scene, passes, config, size.bufferHeight);
  assert.equal(casts.group.parent, scene);
  assert.equal(casts.group.children.length, 5);
  const shapes = casts.group.children.map(cast => cast.geometry);
  assert.ok(!shapes.includes(glow.geometry), 'a transparent glow casts nothing');
  assert.ok(!shapes.includes(floorOnly.geometry), 'a caster outside the shadow camera layer casts nothing');
  const find = mesh => casts.group.children.find(cast => cast.geometry === mesh.geometry && !!cast.isInstancedMesh === !!mesh.isInstancedMesh);
  const [forSolid, forSheet, forCrowd, forBack, forChosen] = [solid, sheet, crowd, back, chosen].map(find);
  assert.ok(forSolid && forSheet && forCrowd && forBack && forChosen);
  assert.ok(forSolid.matrixWorld.equals(solid.matrixWorld));
  assert.equal(forSolid.material.side, THREE.BackSide, 'three draws the back faces of a front-sided caster into its shadow map');
  assert.equal(forSheet.material.side, THREE.DoubleSide);
  assert.equal(forBack.material.side, THREE.FrontSide);
  assert.equal(forChosen.material.side, THREE.DoubleSide, 'a caster\'s own shadowSide wins, as in three');
  assert.equal(forCrowd.instanceMatrix, crowd.instanceMatrix);
  assert.equal(forCrowd.count, 4);
  const lightOnly = 1 << paneShadow.layer;
  assert.equal(casts.camera.layers.mask, lightOnly);
  for (const cast of casts.group.children) {
    assert.ok(!cast.material.transparent && cast.material.depthWrite && cast.material.depthTest, 'an opaque depth writer');
    assert.equal(cast.layers.mask, lightOnly, 'drawn by the key light camera only');
    for (const { camera } of passes) assert.equal(camera.layers.mask & lightOnly, 0, 'never by a pane camera');
  }
  const rig = { root: new THREE.Object3D(), mirror: { planar: {}, projector: { value: new THREE.Matrix4() } } };
  assert.equal(mirrorCamera()(rig, new THREE.Vector3(0, 40, 90), new THREE.Texture()).layers.mask & lightOnly, 0, 'never by the reflection camera');
  crowd.count = 6;
  solid.position.x = -7;
  holder.visible = false;
  scene.updateMatrixWorld(true);
  casts.update(scene, passes, config, size.bufferHeight);
  assert.equal(forCrowd.count, 6);
  assert.ok(forSolid.matrixWorld.equals(solid.matrixWorld));
  assert.ok(!forSolid.visible && !forSheet.visible && !forCrowd.visible);
  holder.visible = true;
  holder.remove(sheet);
  casts.update(scene, passes, config, size.bufferHeight);
  assert.equal(casts.group.children.length, 4);
  assert.ok(!casts.group.children.includes(forSheet));
  assert.ok(forSolid.visible);
  casts.dispose();
  assert.equal(casts.group.parent, null);
});

test('the native light camera is the web key light shadow camera aimed for pane shadows', () => {
  const scene = new THREE.Scene();
  const lights = {};
  lightScene(scene, { extensions: { has: () => false } }, lights);
  lights.aim(true);
  lights.key.target.updateMatrixWorld();
  lights.key.shadow.updateMatrices(lights.key);
  const native = paneShadowKey();
  assert.ok(native.shadow.matrix.equals(lights.key.shadow.matrix));
  assert.ok(native.shadow.camera.projectionMatrix.equals(lights.key.shadow.camera.projectionMatrix));
  assert.deepEqual([native.shadow.bias, native.shadow.normalBias, native.shadow.mapSize.x, native.shadow.mapSize.y],
    [lights.key.shadow.bias, lights.key.shadow.normalBias, lights.key.shadow.mapSize.x, lights.key.shadow.mapSize.y]);
});

test('native pane shadow receivers put every surface at its own web shadow coordinate and the glass point at the web glass point', () => {
  const shadow = paneShadowKey().shadow;
  const contact = paneContact(shadow);
  const span = shadow.camera.far - shadow.camera.near;
  let seed = 7;
  const next = () => (seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648;
  const plane = new THREE.Vector4(), normal = new THREE.Vector3(), lookup = new THREE.Matrix4(), matrix = new THREE.Matrix4();
  let surfaces = 0, behind = 0, worstXY = 0, worstZ = 0;
  const compare = (web, lit) => {
    worstXY = Math.max(worstXY, Math.abs(web.x / web.w - lit.x / lit.w), Math.abs(1 - web.y / web.w - lit.y / lit.w));
    worstZ = Math.max(worstZ, Math.abs(web.z / web.w - lit.z / lit.w));
  };
  for (const opening of [100, 132.3, 150]) {
    const { passes } = foldedPasses(opening, { x: 0, y: 400, z: 450 });
    const out = new Float32Array(2 * paneShadowWords);
    passes.forEach((pass, pane) => paneReceivers(out, pane * paneShadowWords, pass, size.bufferHeight, shadow));
    const eye = new THREE.Vector3().setFromMatrixPosition(passes[0].camera.matrixWorld);
    passes.forEach((pass, pane) => {
      worldLookup(lookup, pass, size.bufferHeight);
      panePlane(pass.camera, plane);
      normal.set(plane.x, plane.y, plane.z);
      matrix.fromArray(out, pane * paneShadowWords);
      const words = Array.from(out.subarray(pane * paneShadowWords + 16, (pane + 1) * paneShadowWords));
      const [glassFall, planeDepth, strength, bias, hold, fall, sharp, soft] = words;
      assert.deepEqual(words, [contact.glass, planeDepth, paneShadow.strength, shadow.bias, contact.hold, contact.fall, contact.sharp, contact.soft].map(Math.fround));
      assert.ok(Math.abs(glassFall * span - paneShadow.band) < 1e-4 && Math.abs(hold * span - paneShadow.hold) < 1e-4 && Math.abs(fall * span - paneShadow.fall) < 1e-3);
      assert.ok(Math.abs(sharp * shadow.mapSize.x - paneShadow.edge) < 1e-4 && soft > sharp && glassFall < fall && hold <= glassFall);
      const top = size.bufferHeight - pass.y - pass.height;
      for (let i = 0; i < 3000; i++) {
        const px = next() * pass.width, py = top + next() * pass.height, d = i % 9 === 0 ? 1 - 1e-7 : next() ** .04;
        const h = new THREE.Vector4(px / pass.width, 1 - py / size.bufferHeight, d, 1).applyMatrix4(lookup);
        const surface = new THREE.Vector3(h.x, h.y, h.z).divideScalar(h.w);
        const web = new THREE.Vector4().copy(surface.clone().addScaledVector(normal, shadow.normalBias)).setW(1).applyMatrix4(shadow.matrix);
        if (Math.abs(web.x / web.w - .5) < .5 && Math.abs(web.y / web.w - .5) < .5 && web.z / web.w < 1) {
          compare(web, new THREE.Vector4(px, py, d, 1).applyMatrix4(matrix));
          surfaces++;
        }
        if (normal.dot(surface) + plane.w >= 0) continue;
        assert.ok(d > planeDepth, 'a surface behind the glass lies deeper than the glass');
        const ray = surface.clone().sub(eye);
        const glass = eye.clone().sub(ray.multiplyScalar((normal.dot(eye) + plane.w) / normal.dot(ray)));
        compare(new THREE.Vector4().copy(glass.addScaledVector(normal, shadow.normalBias)).setW(1).applyMatrix4(shadow.matrix),
          new THREE.Vector4(px, py, planeDepth, 1).applyMatrix4(matrix));
        behind++;
      }
    });
  }
  assert.ok(surfaces > 1000 && behind > 1000, `surfaces ${surfaces}, behind the glass ${behind}`);
  assert.ok(worstXY < 2e-4, `shadow map position within a fifth of a texel (${worstXY})`);
  assert.ok(worstZ < 4e-5, `shadow depth within a quarter of the bias (${worstZ})`);
});

test('a pane shadow receiver keeps its shadow map position while the head moves; only a point on the glass does so through the glass candidate', () => {
  const shadow = paneShadowKey().shadow;
  const lookup = new THREE.Matrix4(), matrix = new THREE.Matrix4(), plane = new THREE.Vector4(), normal = new THREE.Vector3();
  const opening = 132.3, home = { x: 0, y: 400, z: 450 };
  const { passes: [, floor] } = foldedPasses(opening, home);
  worldLookup(lookup, floor, size.bufferHeight);
  panePlane(floor.camera, plane);
  normal.set(plane.x, plane.y, plane.z);
  const top = size.bufferHeight - floor.y - floor.height;
  const at = (d) => {
    const h = new THREE.Vector4(.5, 1 - (top + floor.height * .5) / size.bufferHeight, d, 1).applyMatrix4(lookup);
    return new THREE.Vector3(h.x, h.y, h.z).divideScalar(h.w);
  };
  const reach = (wanted) => {
    let low = 0, high = 1 - 1e-6;
    for (let i = 0; i < 80; i++) {
      const mid = (low + high) / 2;
      if (normal.dot(at(mid)) + plane.w > wanted) low = mid; else high = mid;
    }
    return at((low + high) / 2);
  };
  const deep = reach(-25), onGlass = reach(0);
  assert.ok(Math.abs(normal.dot(deep) + plane.w + 25) < 1e-3 && Math.abs(normal.dot(onGlass) + plane.w) < 1e-3);
  const travel = point => {
    const seen = [];
    for (const x of [-60, -20, 0, 35, 70]) {
      const { passes: [, pass] } = foldedPasses(opening, { ...home, x });
      const out = new Float32Array(paneShadowWords);
      paneReceivers(out, 0, pass, size.bufferHeight, shadow);
      matrix.fromArray(out);
      const ndc = point.clone().project(pass.camera);
      const passTop = size.bufferHeight - pass.y - pass.height;
      const px = (ndc.x * .5 + .5) * pass.width, py = passTop + (1 - ndc.y) * pass.height / 2, d = ndc.z * .5 + .5;
      const surface = new THREE.Vector4(px, py, d, 1).applyMatrix4(matrix);
      const glass = new THREE.Vector4(px, py, out[17], 1).applyMatrix4(matrix);
      seen.push([surface.x / surface.w, surface.y / surface.w, glass.x / glass.w, glass.y / glass.w]);
    }
    const spread = k => Math.max(...seen.map(s => Math.hypot(s[k] - seen[0][k], s[k + 1] - seen[0][k + 1])));
    return { surface: spread(0) * shadow.mapSize.x, glass: spread(2) * shadow.mapSize.x };
  };
  const behind = travel(deep), resting = travel(onGlass);
  assert.ok(behind.surface < .1, `a receiver 25 units behind the glass stays within a tenth of a texel (${behind.surface})`);
  assert.ok(behind.glass > 10, `its glass point slides ${behind.glass} texels, so the glass candidate takes only casters within the band`);
  assert.ok(resting.surface < .1 && resting.glass < .1, `a receiver on the glass stays put either way (${resting.surface}, ${resting.glass})`);
});

function packetPasses(data, resources, layouts, shadowKey) {
  const found = [];
  let start = data[3] & 2 ? 20 : 4;
  for (let i = 0; i < data[0]; i++) {
    const pass = { kind: data[start], width: data[start + 1], height: data[start + 2], draws: [] };
    const draws = data[start + 4];
    const next = data[start + 7];
    start += 24;
    for (let j = 0; j < draws; j++) {
      const desc = resources.get(data[start]);
      pass.draws.push(desc.style.key === shadowKey ? 'shadow' : desc.style.blend === 'opaque' ? 'opaque' : 'caption');
      start = ((start + 6 + desc.slots.length + 3) & ~3) + (layouts[desc.style.key].bytes >> 2);
    }
    start = next;
    found.push(pass);
  }
  return found;
}

function shadowBoxes(t) {
  const lib = JSON.parse(gunzipSync(readFileSync(new URL('../../ios-app/Renderer/Landscapes.gz', import.meta.url))));
  const caption = () => new THREE.MeshBasicMaterial({ map: new THREE.DataTexture(new Uint8Array([255, 255, 255, 255]), 1, 1), transparent: true, depthWrite: false });
  const box = new THREE.BoxGeometry(10, 10, 10);
  const fold = foldedWorld(t, exhibit('skyline'));
  fold.frame({ x: 0, y: 400, z: 450 }, 0, 132.3);
  let surface = null;
  fold.scene.traverse(node => {
    const layout = !surface && node.isMesh && !node.isInstancedMesh && lib.layouts[programFor(node).key];
    if (layout?.readableDepth && writesDepth(node.material) && !node.material.transparent
      && layout.attributes.every(({ name, size }) => box.getAttribute(name)?.itemSize === size)) surface = node.material;
  });
  assert.ok(surface, 'the world has an opaque depth-writing surface whose program a box can carry');
  const scene = new THREE.Scene();
  const casters = [[0, 14, 24], [12, 9, 30]].map(position => {
    const caster = new THREE.Mesh(box, surface);
    caster.castShadow = true;
    caster.position.set(...position);
    return caster;
  });
  const label = new THREE.Mesh(new THREE.PlaneGeometry(30, 10), caption());
  label.position.set(0, 26, 34);
  scene.add(...casters, label);
  scene.updateMatrixWorld(true);
  const packetView = (resources, jx = 0, jy = 0) => {
    const view = scenePacket(lib.layouts, (text, w, h) => new THREE.Mesh(new THREE.PlaneGeometry(w, h), caption()),
      (kind, id, text, bytes) => { if (!kind) resources.delete(id); else resources.set(id, kind === 1 ? bytes : JSON.parse(text)); });
    view.size({ ...size, outputWidth: 1878, outputHeight: 2670 }, jx, jy);
    return view;
  };
  return { lib, scene, casters, packetView };
}

function passWords(data) {
  const found = [];
  let start = data[3] & 2 ? 20 : 4;
  for (let i = 0; i < data[0]; i++) { found.push(Array.from(data.subarray(start, data[start + 7]))); start = data[start + 7]; }
  return found;
}

function shadowFrame(view, casts, scene, passes, config, on) {
  view.begin(size, passes);
  if (casts.update(scene, passes, { ...config, paneShadows: on }, size.bufferHeight)) view.light(scene, casts.camera, casts.size);
  view.pair(scene, passes[0], passes[1]);
  view.present();
  return view.result(false);
}

test('native pane shadows draw each caster once into a key light pass ahead of both panes, and nothing into the panes', t => {
  const { lib, scene, casters, packetView } = shadowBoxes(t);
  const { config, passes } = foldedPasses(132.3, { x: 0, y: 400, z: 450 });
  const shadowKey = programFor(paneCasts().proxy(casters[0])).key;
  const run = (on, jx = 0, jy = 0) => {
    const casts = paneCasts();
    const resources = new Map();
    const view = packetView(resources, jx, jy);
    const data = shadowFrame(view, casts, scene, passes, config, on);
    const found = packetPasses(data, resources, lib.layouts, shadowKey);
    const words = passWords(data);
    const receivers = casts.receivers && Array.from(casts.receivers);
    view.dispose();
    casts.dispose();
    return { found, words, receivers };
  };
  const shown = run(true);
  const hidden = run(false);
  assert.deepEqual(shown.found.map(({ kind, width, height }) => [kind, width, height]),
    [[2, 1024, 1024], [0, passes[0].width, passes[0].height], [0, passes[1].width, passes[1].height]]);
  assert.deepEqual(shown.found[0].draws, ['shadow', 'shadow'], 'each caster drawn once, by the key light');
  assert.deepEqual(shown.found.slice(1), hidden.found, 'the panes draw exactly what they draw with shadows off');
  assert.ok(hidden.found.every(pass => pass.kind === 0 && pass.draws.includes('opaque') && pass.draws.at(-1) === 'caption'));
  assert.ok(shown.receivers.length === 2 * paneShadowWords && shown.receivers.every(Number.isFinite));
  assert.equal(hidden.receivers, null);
  const jittered = run(true, .3, -.2);
  assert.deepEqual(jittered.words[0], shown.words[0], 'the key light pass is never jittered');
  assert.notDeepEqual(jittered.words[1], shown.words[1], 'the panes are');
});

test('the kernel feed carries the key light pass first and its JS fallback keeps that order', t => {
  const blobs = [];
  const saved = globalThis.__aacKernelStep;
  globalThis.__aacKernelStep = (stable, frame, bytes) => { blobs.push(new Uint32Array(frame.buffer.slice(frame.byteOffset, frame.byteOffset + bytes))); return -1; };
  t.after(() => { if (saved === undefined) delete globalThis.__aacKernelStep; else globalThis.__aacKernelStep = saved; });
  const { scene, casters, packetView } = shadowBoxes(t);
  const { config, passes } = foldedPasses(132.3, { x: 0, y: 400, z: 450 });
  const run = on => {
    blobs.length = 0;
    const casts = paneCasts();
    const view = packetView(new Map());
    const kinds = passWords(shadowFrame(view, casts, scene, passes, config, on)).map(words => words[0]);
    const result = { path: view.lastPath, blobs: blobs.slice(), kinds };
    view.dispose();
    casts.dispose();
    return result;
  };
  const shown = run(true);
  const hidden = run(false);
  assert.equal(shown.path, 'js');
  assert.equal(shown.blobs.length, 1, 'the kernel was offered the frame');
  const blob = shown.blobs[0];
  assert.equal(blob[3], 3, 'three passes reach the kernel');
  const viewBase = blob[2] & 1 ? 128 : 64;
  assert.deepEqual([0, 1, 2].map(i => blob[(viewBase + i * SIZES.pass) / 4 + 76]), [2, 0, 0]);
  assert.deepEqual([0, 1, 2].map(i => blob[(viewBase + i * SIZES.pass) / 4 + 80]), [1 << paneShadow.layer, passes[0].camera.layers.mask, passes[1].camera.layers.mask]);
  assert.equal(blob[5], hidden.blobs[0][5] + casters.length, 'every caster copy reaches the kernel as a drawn record');
  assert.deepEqual(shown.kinds, [2, 0, 0], 'the fallback packet keeps the key light pass first');
  assert.deepEqual(hidden.kinds, [0, 0]);
});

test('the native world leads its packet with the key light pass and hands the receivers over only while paneShadows is on, on every packet path, within the pass count the Metal encoder admits', t => {
  const lib = JSON.parse(gunzipSync(readFileSync(new URL('../../ios-app/Renderer/Landscapes.gz', import.meta.url))));
  const saved = { step: globalThis.__aacKernelStep, direct: globalThis.__aacDirectOutput };
  t.after(() => {
    if (saved.step === undefined) delete globalThis.__aacKernelStep; else globalThis.__aacKernelStep = saved.step;
    if (saved.direct === undefined) delete globalThis.__aacDirectOutput; else globalThis.__aacDirectOutput = saved.direct;
  });
  const seat = { x: 0, y: 400, z: 450 };
  const config = { ...defaults, mode: 'duo', auto: true, tabletop: true, gentle: true, angle: 132.3, seat,
    bendRadius: 3.1 / ((180 - 132.3) * Math.PI / 360) };
  const kinds = packet => {
    if (!ArrayBuffer.isView(packet)) return null;
    const found = [];
    let start = packet[3] & 2 ? 20 : 4;
    for (let i = 0; i < packet[0]; i++) { found.push(packet[start]); start = packet[start + 7]; }
    return found;
  };
  const world = path => {
    delete globalThis.__aacKernelStep;
    delete globalThis.__aacDirectOutput;
    if (path !== 'js') {
      globalThis.__aacKernelStep = () => path === 'direct' ? 1 : -1;
      globalThis.__aacDirectOutput = path === 'direct';
    }
    const chart = exhibit('skyline');
    const { size: bounds } = foldedWorld(t, chart);
    const native = metalWorld(lib.layouts, (text, w, h) => new THREE.Mesh(new THREE.PlaneGeometry(w, h),
      new THREE.MeshBasicMaterial({ transparent: true, depthWrite: false })), () => {});
    t.after(() => native.dispose());
    native.set(chart, chart.items[0].id, 'cinematic', true, 'entry');
    const surface = { ...size, outputWidth: 1878, outputHeight: 2670, ...bounds };
    return on => {
      const packet = native.frame({ config: { ...config, paneShadows: on }, size: surface, eye: seat, time: 11.9,
        progress: 1, effects: true, delta: 16, control: { angle: 0 } });
      return { kinds: kinds(packet), receivers: packet.paneShadow && Array.from(packet.paneShadow) };
    };
  };
  const plain = world('js');
  const off = plain(false);
  assert.ok(!off.kinds.includes(2));
  assert.equal(off.receivers, undefined);
  const on = plain(true);
  assert.deepEqual(on.kinds, [2, ...off.kinds]);
  assert.ok(on.receivers.length === 2 * paneShadowWords && on.receivers.every(Number.isFinite));
  for (const copy of ['ios-app', 'PhoneKit']) {
    const encoder = readFileSync(new URL(`../../${copy}/AAC/Metal/LandscapeEncoder.swift`, import.meta.url), 'utf8');
    const bounds = [...encoder.matchAll(/\(1\.\.\.(\d+)\)\.contains\(body\[0\]\)/g)].map(match => Number(match[1]));
    assert.equal(bounds.length, 1, `${copy}: one pass-count guard in the encoder`);
    assert.ok(on.kinds.length <= bounds[0], `${copy}: the encoder admits ${bounds[0]} passes but the world builds ${on.kinds.length}`);
  }
  assert.deepEqual(plain(false), off);
  const fallback = world('fallback');
  assert.deepEqual(fallback(false), off);
  assert.deepEqual(fallback(true), on, 'the kernel wrapper falls back with the key light pass ahead of the mirror and both panes');
  assert.deepEqual(fallback(false), off);
  const direct = world('direct');
  assert.equal(direct(false).receivers, undefined);
  assert.deepEqual(direct(true).receivers, on.receivers);
  assert.equal(direct(false).receivers, undefined, 'the reused direct carrier drops the receivers once shadows are off');
});
