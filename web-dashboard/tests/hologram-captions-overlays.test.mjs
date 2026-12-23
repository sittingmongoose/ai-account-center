import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { beacon } from '../hologram/beacon.js';
import { constellation, constellationFlight } from '../hologram/constellation.js';
import { caption } from '../hologram/inscription.js';
import { createProjection, defaults, fitScale } from '../hologram/projection.js';
import { singleSign } from '../hologram/worlds/lagoon-signs.js';
import { assembly } from '../hologram/stage.js';
import { exhibit } from './browser/optics/samples.js';
import { captionKey, nativeCaption, requestCaptions, stageCaptions } from '../../ios-app/Renderer/labels.js';
import { assets } from '../../ios-app/Renderer/assets.js';

const viewport = { width: 626, height: 890, bufferWidth: 1252, bufferHeight: 1780 };

function makeConstellation(items, selectedIndex = 0, style = 'cinematic', phase = { time: { value: 0 }, enabled: true }) {
  const root = new THREE.Group();
  const update = constellation({
    root, selected: items[selectedIndex].id, exhibit: { kind: 'deck', items }, style, dark: true, phase,
    color: () => '#398aff',
    label(text, width, height, options) {
      const word = new THREE.Mesh(
        new THREE.PlaneGeometry(width, height),
        new THREE.MeshBasicMaterial({ transparent: true, color: options.color }),
      );
      word.userData.text = text;
      return word;
    },
    pick() {},
  });
  return { root, phase, update };
}

function bruteForcePanelScale(root, phase) {
  const frame = phase.config;
  const world = phase.scale.value;
  const tilt = (frame.angle - 90) * Math.PI / 180;
  const c = Math.cos(tilt), s = Math.sin(tilt);
  const b = (frame.stripMm || 0) * .5 + 1;
  const top = Math.max(b + 6, frame.heightMm * frame.hinge - (phase.reservedTop || 0) - 1);
  const half = frame.widthMm * .5 - 1;
  const view = phase.passes[0].camera.position;
  const h = frame.seat?.y ?? frame.eyeY ?? 260, d = frame.seat?.z ?? frame.eyeZ ?? 350;
  const depth = h * s + d * c, normal = view.y * s + view.z * c;
  const x = view.x, v = view.y * c - view.z * s;
  const center = b + (top - b) * .792;
  const n = Math.min(.06 * depth, 23, .12 * normal);
  const k = n / normal, limit = half * .15 * (1 - k);
  const u = THREE.MathUtils.clamp(0, x * k - limit, x * k + limit);
  const y = THREE.MathUtils.clamp(center + (h * c - d * s - center) * n / depth,
    v * k + (center - .08 * (top - b)) * (1 - k), v * k + (center + .05 * (top - b)) * (1 - k));
  let scale = Math.min(1.53, frame.widthMm * .01195, (top - b) / 32);
  const relief = 1 / Math.max(1, Math.hypot(x - u, v - y) / (.41 * (normal - n)));
  const corner = new THREE.Vector3();
  for (const group of root.children) {
    if (!group.visible) continue;
    for (let i = 0; i < 8; i++) {
      corner.set(i & 1 ? 10.52 : -10.52, i & 2 ? 6.3 : -6.3, i & 4 ? 1 : -2.1);
      corner.multiplyScalar(group.scale.x).applyQuaternion(group.quaternion).add(group.position);
      const r = relief * (corner.z - 26) / normal;
      const dx = corner.x - x * r, dy = corner.y - 22 - v * r;
      const right = dx + half * r, left = -dx + half * r, up = dy + top * r, down = -dy - b * r;
      if (right > 0) scale = Math.min(scale, (half * (1 - k) - u + x * k) / right);
      if (left > 0) scale = Math.min(scale, (half * (1 - k) + u - x * k) / left);
      if (up > 0) scale = Math.min(scale, (top * (1 - k) - y + v * k) / up);
      if (down > 0) scale = Math.min(scale, (y - v * k - b * (1 - k)) / down);
    }
  }
  return scale / world;
}

test('crystal plates cull cleanly from the lower Duo pane with exact displaced bounds and per-constellation sharing', () => {
  const items = [
    { id: 'a', label: 'Alpha', text: '$12.00', value: 12 },
    { id: 'b', label: '$24.00', text: '$24.00', value: 24 },
    { id: 'c', label: 'Gamma', text: '$36.00', value: 36 },
  ];
  const seat = { y: 314, z: 223 };
  const config = { ...defaults, mode: 'duo', tabletop: true, angle: 134.06, stripMm: 6, seat };
  const scale = fitScale(config);
  const projection = createProjection();
  const view = new THREE.Vector3(0, 314, 223);
  const passes = projection.update({ ...viewport, config, eye: view });
  const phase = { time: { value: 0 }, enabled: true, folded: true, config, passes, scale: { value: scale }, reservedTop: 92 * config.heightMm / viewport.height };
  const first = makeConstellation(items, 0, 'cinematic', phase);
  const second = makeConstellation(items, 0, 'cinematic', phase);
  const world = new THREE.Group();
  world.scale.setScalar(scale);
  world.add(first.root, second.root);
  const eye = view.clone().divideScalar(scale);
  first.update(1, 0, eye);
  second.update(1, 0, eye);
  world.updateMatrixWorld(true);

  const plates = first.root.children.map(g => g.getObjectByName('Caption') ?? g.getObjectByName('Measurement'));
  assert.equal(plates.length, 3);
  assert.equal(plates[0].geometry, plates[1].geometry);
  assert.notEqual(plates[0].geometry, plates[2].geometry);
  assert.notEqual(plates[0].geometry, second.root.children[0].getObjectByName('Caption').geometry);
  assert.equal(plates[0].geometry.type, 'PlaneGeometry');
  assert.ok(Math.abs(plates[0].geometry.boundingSphere.center.y + plates[0].material.uniforms.textBox.value.z) < 1e-9);
  assert.ok(Math.abs(plates[2].geometry.boundingSphere.center.y + plates[2].material.uniforms.textBox.value.z) < 1e-9);

  const f0 = new THREE.Frustum().setFromProjectionMatrix(new THREE.Matrix4().multiplyMatrices(passes[0].camera.projectionMatrix, passes[0].camera.matrixWorldInverse));
  const f1 = new THREE.Frustum().setFromProjectionMatrix(new THREE.Matrix4().multiplyMatrices(passes[1].camera.projectionMatrix, passes[1].camera.matrixWorldInverse));
  const sphere = new THREE.Sphere();
  const v = new THREE.Vector3();
  let upperDrawn = 0, lowerDrawn = 0;
  for (const plate of plates) {
    assert.equal(plate.frustumCulled, true);
    assert.ok(plate.geometry.boundingSphere);
    sphere.center.copy(plate.geometry.boundingSphere.center).applyMatrix4(plate.matrixWorld);
    sphere.radius = plate.geometry.boundingSphere.radius * plate.matrixWorld.getMaxScaleOnAxis();
    const in0 = f0.intersectsSphere(sphere);
    const in1 = f1.intersectsSphere(sphere);
    if (in0) upperDrawn++;
    if (in1) lowerDrawn++;
    const tb = plate.material.uniforms.textBox.value;
    const pos = plate.geometry.attributes.position;
    for (let i = 0; i < pos.count; i++) {
      const px = pos.getX(i), py = pos.getY(i);
      v.set(px, py - tb.z, -(.009 * px * px + .006 * py * py)).applyMatrix4(plate.matrixWorld);
      if (!in0) assert.equal(f0.containsPoint(v), false);
      if (!in1) assert.equal(f1.containsPoint(v), false);
    }
  }
  assert.equal(upperDrawn, 3);
  assert.equal(lowerDrawn, 0);

  for (const plate of plates) plate.geometry.dispose();
  assert.ok(second.root.children[0].getObjectByName('Caption').geometry.attributes.position.count > 0);
});

test('analytical panel bounds match brute force and held cache invalidates on every in-place mutation', () => {
  const items = Array.from({ length: 6 }, (_, i) => ({
    id: 'r-' + i, label: 'Label ' + i, text: '$' + (i + 1) + '.50', value: i + 1,
  }));
  const seat = { y: 314, z: 223 };
  const config = { ...defaults, mode: 'duo', tabletop: true, angle: 134.06, stripMm: 6, seat };
  const scale = fitScale(config);
  const projection = createProjection();
  const view = new THREE.Vector3(0, 314, 223);
  const passes = projection.update({ ...viewport, config, eye: view });
  const phase = { time: { value: 0 }, enabled: true, folded: true, config, passes, scale: { value: scale }, reservedTop: 92 * config.heightMm / viewport.height };
  const { root, update } = makeConstellation(items, 0, 'mechanical', phase);
  const eye = view.clone().divideScalar(scale);

  for (const [angle, x, y, z] of [
    [90, -140, 200, 260], [111.13, 115, 180, 410], [134.06, 0, 314, 223], [150, -90, 380, 240],
  ]) {
    config.angle = angle;
    view.set(x, y, z);
    phase.passes = projection.update({ ...viewport, config, eye: view });
    eye.copy(view).divideScalar(scale);
    update(1, 0, eye);
    const expected = bruteForcePanelScale(root, phase);
    assert.ok(Math.abs(root.scale.x - expected) < 1e-12, `angle=${angle} x=${x}`);
  }

  config.angle = 134.06;
  view.set(0, 314, 223);
  phase.passes = projection.update({ ...viewport, config, eye: view });
  eye.copy(view).divideScalar(scale);
  update(1, 0.2, eye);
  const snapshot = {
    scaleX: root.scale.x,
    posY: root.position.y,
    posZ: root.position.z,
    rotX: root.rotation.x,
    coreRotY: root.children[0].rotation.y,
    turn: root.children[0].getObjectByName('Laser etch').material.uniforms.turn.value,
    motion: root.children[0].getObjectByName('Laser etch').material.uniforms.motion.value,
  };

  let rootPositionSets = 0;
  const origPosSet = root.position.set.bind(root.position);
  root.position.set = (...args) => { rootPositionSets++; return origPosSet(...args); };
  let quatApplies = 0;
  const origApplyQ = THREE.Vector3.prototype.applyQuaternion;
  THREE.Vector3.prototype.applyQuaternion = function (...args) {
    quatApplies++;
    return origApplyQ.apply(this, args);
  };
  try {
    update(1, 1.4, eye);
    assert.equal(rootPositionSets, 0);
    assert.equal(quatApplies, 0);
    assert.equal(root.children[0].getObjectByName('Laser etch').material.uniforms.turn.value, 1.4);
    assert.equal(root.scale.x, snapshot.scaleX);

    phase.passes[0].camera.position.x = 85;
    update(1, 1.4, eye);
    assert.equal(rootPositionSets, 1);
    assert.equal(quatApplies, 0);
    assert.notEqual(root.children[0].rotation.y, snapshot.coreRotY);
  } finally {
    THREE.Vector3.prototype.applyQuaternion = origApplyQ;
    root.position.set = origPosSet;
  }
  phase.passes[0].camera.position.x = 0;
  update(1, 1.4, eye);
  assert.equal(root.children[0].rotation.y, snapshot.coreRotY);

  config.angle = 115;
  update(1, 1.4, eye);
  assert.notEqual(root.rotation.x, snapshot.rotX);
  config.angle = 134.06;
  update(1, 1.4, eye);
  assert.equal(root.rotation.x, snapshot.rotX);

  config.seat.y = 210;
  update(1, 1.4, eye);
  assert.notEqual(root.position.y, snapshot.posY);
  config.seat.y = 314;
  update(1, 1.4, eye);
  assert.equal(root.position.y, snapshot.posY);

  phase.scale.value = scale * 1.25;
  update(1, 1.4, eye);
  assert.notEqual(root.scale.x, snapshot.scaleX);
  phase.scale.value = scale;
  update(1, 1.4, eye);
  assert.equal(root.scale.x, snapshot.scaleX);

  phase.reservedTop += 25;
  update(1, 1.4, eye);
  assert.notEqual(root.position.y, snapshot.posY);
  phase.reservedTop -= 25;
  update(1, 1.4, eye);
  assert.equal(root.position.y, snapshot.posY);

  phase.enabled = false;
  update(1, 1.4, eye);
  assert.equal(root.children[0].getObjectByName('Laser etch').material.uniforms.motion.value, 0);
  phase.enabled = true;
  update(1, 1.4, eye);
  assert.equal(root.children[0].getObjectByName('Laser etch').material.uniforms.motion.value, 1);

  const core = root.children[0];
  const marks = core.getObjectByName('Laser etch');
  const expectedQuat = new THREE.Quaternion().setFromEuler(new THREE.Euler(-.3 * (core.rotation.x + .4), -.42 * core.rotation.y, 0, 'XYZ'));
  assert.ok(Math.hypot(
    marks.quaternion.x - expectedQuat.x,
    marks.quaternion.y - expectedQuat.y,
    marks.quaternion.z - expectedQuat.z,
    marks.quaternion.w - expectedQuat.w,
  ) < 1e-12);
  assert.equal(marks.geometry.attributes.position.count, 152);
  assert.ok(marks.geometry.boundingSphere && marks.geometry.boundingBox);

  const flight = constellationFlight(root);
  const next = makeConstellation(items, 1, 'cinematic', phase);
  next.update(1, 0, eye, flight, 0.4);
  const midX = next.root.children[0].position.x;
  next.update(1, 0, eye, flight, 1);
  assert.notEqual(next.root.children[0].position.x, midX);
  assert.equal(next.root.children[0].getObjectByName('Laser etch').geometry.attributes.position.count, 120);
});

test('beacon shares geometry, culls from the opposite Duo pane, and skips cursor lookups when idle or fixed', () => {
  const scene = new THREE.Scene();
  const update = beacon(scene);
  assert.equal(scene.children.length, 2);
  const [reticle, impact] = scene.children;
  assert.equal(reticle.geometry, impact.geometry);
  assert.equal(reticle.frustumCulled, true);
  assert.equal(impact.frustumCulled, true);
  assert.ok(reticle.geometry.boundingSphere);
  assert.ok(Math.abs(reticle.geometry.boundingSphere.radius - Math.SQRT1_2) < 1e-12);

  let cursorCalls = 0;
  const config = { ...defaults, mode: 'duo', tabletop: true, angle: 134.06, stripMm: 6 };
  const scale = fitScale(config);
  const proj = createProjection();
  const eye = new THREE.Vector3(0, 314, 223);
  const passes = proj.update({ ...viewport, config, eye });
  const wrapped = {
    cursor(x, y, center) {
      cursorCalls++;
      return proj.cursor(x, y, center);
    },
  };

  update(wrapped, viewport, scale, passes[0].camera.position, {}, 1.0, null, true, 0);
  assert.equal(cursorCalls, 0);
  assert.equal(reticle.visible, false);
  assert.equal(impact.visible, false);

  update(wrapped, viewport, scale, passes[0].camera.position,
    { pointer: { x: 0.5, y: 0.25 }, flash: { x: 0.5, y: 0.25, progress: 0.25, hit: { point: new THREE.Vector3(0, 20, 20) } } },
    1.5, { point: new THREE.Vector3(0, 20, 20) }, true, 0);
  assert.equal(cursorCalls, 0);
  assert.equal(reticle.visible, true);
  assert.equal(impact.visible, true);

  update(wrapped, viewport, scale, passes[0].camera.position,
    { pointer: { x: 0.5, y: 0.25 }, flash: { x: 0.5, y: 0.25, progress: 0.3 } },
    2.0, null, true, 0);
  assert.equal(cursorCalls, 2);
  const f0 = new THREE.Frustum().setFromProjectionMatrix(new THREE.Matrix4().multiplyMatrices(passes[0].camera.projectionMatrix, passes[0].camera.matrixWorldInverse));
  const f1 = new THREE.Frustum().setFromProjectionMatrix(new THREE.Matrix4().multiplyMatrices(passes[1].camera.projectionMatrix, passes[1].camera.matrixWorldInverse));
  const sphere = new THREE.Sphere();
  for (const mesh of [reticle, impact]) {
    assert.equal(mesh.visible, true);
    sphere.center.copy(mesh.geometry.boundingSphere.center).applyMatrix4(mesh.matrixWorld);
    sphere.radius = mesh.geometry.boundingSphere.radius * mesh.matrixWorld.getMaxScaleOnAxis();
    assert.equal(f0.intersectsSphere(sphere), true);
    assert.equal(f1.intersectsSphere(sphere), false);
  }

  update({ cursor: () => null }, viewport, scale, passes[0].camera.position, { pointer: { x: 0.5, y: 0.25 } }, 2.5, null, true, 0);
  assert.equal(reticle.visible, false);
  assert.equal(impact.visible, false);

  update(wrapped, viewport, scale, passes[0].camera.position,
    { pointer: { x: 0.5, y: 0.25 } }, 2.6, { point: new THREE.Vector3(1, 2, 3) }, true, 0);
  assert.equal(reticle.visible, true);
  update(wrapped, viewport, scale, passes[0].camera.position, {}, 2.7, null, true, 0);
  assert.equal(reticle.visible, false);

  reticle.geometry.dispose();
  reticle.material.dispose();
  impact.material.dispose();
});

test('labels preserves color parsing, precomputes plane bounds, retains staged rasters, and handles external keys', t => {
  const names = ['__aacCaption', '__aacWarmCaptions', '__aacPreparedCaption'];
  const saved = Object.fromEntries(names.map(name => [name, globalThis[name]]));
  t.after(() => {
    requestCaptions([]);
    for (const name of names) {
      if (saved[name] === undefined) delete globalThis[name];
      else globalThis[name] = saved[name];
    }
  });

  const kDefault = JSON.parse(captionKey('Single', 8, 2));
  assert.equal(kDefault.color, 0xf0f7ffff);
  assert.equal(kDefault.secondaryColor, 0xf0f7ffff);
  assert.deepEqual(kDefault.lines, ['Single']);

  const kMulti = JSON.parse(captionKey('Line 1\r\nLine 2\rLine 3\nLine 4', 8, 2, {
    color: ' #AbC ', secondary: 'Sub', secondaryColor: 'not-a-color', background: 'transparent',
  }));
  assert.deepEqual(kMulti.lines, ['Line 1', 'Line 2', 'Line 3', 'Line 4']);
  assert.equal(kMulti.color, 0xaabbccff);
  assert.equal(kMulti.secondaryColor, 0xaabbccff);
  assert.equal(kMulti.background, 0);

  const kInvalid = JSON.parse(captionKey('Bad', 8, 2, { color: 'not-a-color', secondaryColor: 'rgba(10, 20, 30, 0.5)', background: 'not-a-color' }));
  assert.equal(kInvalid.color, 0xf0f7ffff);
  assert.equal(kInvalid.secondaryColor, (((10 * 256 + 20) * 256 + 30) * 256) + 128);
  assert.equal(kInvalid.background, 0);

  const fg = [];
  const prepared = new Map();
  let warmed = null;
  globalThis.__aacCaption = key => {
    fg.push(key);
    const { width, height } = JSON.parse(key);
    return new Uint8Array(width * height * 4);
  };
  globalThis.__aacWarmCaptions = json => { warmed = JSON.parse(json); };
  globalThis.__aacPreparedCaption = key => prepared.get(key) ?? null;

  const mesh = nativeCaption('Bounds Check', 7, 3);
  assert.ok(mesh.geometry.boundingBox && mesh.geometry.boundingSphere);
  assert.ok(Math.abs(mesh.geometry.boundingSphere.radius - Math.hypot(3.5, 1.5)) < 1e-12);
  assert.deepEqual(mesh.geometry.boundingBox.min.toArray(), [-3.5, -1.5, 0]);
  assert.deepEqual(mesh.geometry.boundingBox.max.toArray(), [3.5, 1.5, 0]);

  const tag = 'retain-' + Date.now() + '-';
  const keysA = [0, 1].map(i => captionKey(tag + 'A' + i, 8, 2, { color: '#ffffff', fit: true }));
  const keysB = [0, 1].map(i => captionKey(tag + 'B' + i, 8, 2, { color: '#ffffff', fit: true }));
  const rawExternal = JSON.stringify({
    width: 128, height: 64, lines: [tag + 'ext'], color: 0xffffffff, secondaryColor: 0xffffffff,
    size: .71, weight: 580, align: 'center', mono: false, shadow: false, readout: false, fit: false,
  });
  for (const key of [...keysA, ...keysB, rawExternal]) {
    const { width, height } = JSON.parse(key);
    prepared.set(key, new Uint8Array(width * height * 4));
  }

  const uploads = [];
  const storage = assets({}, (kind, id) => { if (kind === 2) uploads.push(id); });
  requestCaptions(new Set([...keysA, rawExternal]));
  assert.equal(warmed.length, 3);
  for (let i = 0; i < 4; i++) {
    storage.next();
    stageCaptions(storage);
    storage.trim();
  }
  assert.equal(uploads.length, 3);

  requestCaptions(keysB);
  assert.deepEqual(warmed, keysB);
  fg.length = 0;
  for (let i = 0; i < 2; i++) nativeCaption(tag + 'A' + i, 8, 2, { color: '#ffffff', fit: true });
  assert.deepEqual(fg, []);

  requestCaptions(keysA);
  assert.deepEqual(warmed, []);
  storage.dispose();
});

test('web inscription precomputes bounds and binary-search truncation matches linear pop with O(log N) measurements', t => {
  const prevDoc = Object.getOwnPropertyDescriptor(globalThis, 'document');
  t.after(() => {
    if (prevDoc) Object.defineProperty(globalThis, 'document', prevDoc);
    else delete globalThis.document;
  });
  let measures = 0;
  let drawn = [];
  Object.defineProperty(globalThis, 'document', {
    configurable: true,
    value: {
      createElement() {
        const ctx = {
          font: '580 100px sans-serif',
          beginPath() {}, roundRect() {}, fill() {}, strokeText() {},
          measureText(str) {
            measures++;
            const px = parseInt(this.font.split(' ')[1], 10);
            return { width: Array.from(str).length * px * .6 };
          },
          fillText(str) { drawn.push(str); },
        };
        return { width: 0, height: 0, getContext: () => ctx };
      },
    },
  });

  const longText = 'X'.repeat(160);
  measures = 0;
  drawn = [];
  const mesh = caption(longText, 4, 2, { color: '#ffffff' });
  assert.ok(mesh.geometry.boundingBox && mesh.geometry.boundingSphere);
  assert.ok(Math.abs(mesh.geometry.boundingSphere.radius - Math.hypot(2, 1)) < 1e-12);
  assert.ok(measures <= 12, 'expected O(log N) measureText calls, got ' + measures);

  const canvas = mesh.material.map.image;
  const ctx = canvas.getContext('2d');
  const fit = canvas.width - 4;
  const letters = Array.from(longText);
  while (letters.length && ctx.measureText(letters.join('') + '…').width > fit) letters.pop();
  assert.equal(drawn[0], letters.join('') + '…');

  drawn = [];
  const emoji = '😀'.repeat(190);
  caption(emoji, 8, 2, { fit: true });
  assert.equal(Array.from(drawn[0]).length, 180);

  drawn = [];
  caption('First\r\nSecond', 8, 2, { secondary: 'Note' });
  assert.deepEqual(drawn, ['First', 'Second', 'Note']);
});

function proportionalInk(t) {
  const previous = Object.getOwnPropertyDescriptor(globalThis, 'document');
  t.after(() => {
    if (previous) Object.defineProperty(globalThis, 'document', previous);
    else delete globalThis.document;
  });
  const advance = ch => /[MW]/u.test(ch) ? .87 : /[.,:·' ]/u.test(ch) ? .28 : /\p{L}/u.test(ch) ? .56 : .62;
  const drawn = [];
  Object.defineProperty(globalThis, 'document', { configurable: true, value: { createElement() {
    const ctx = {
      font: '', shadowBlur: 0, beginPath() {}, roundRect() {}, fill() {}, strokeText() {},
      measureText(text) {
        const px = Number(/ ([\d.]+)px /.exec(this.font)[1]);
        return { width: Array.from(text).reduce((sum, ch) => sum + advance(ch), 0) * px };
      },
      fillText(text, x, y, room) { drawn.push({ text, room, width: this.measureText(text).width, pixels: Number(/ ([\d.]+)px /.exec(this.font)[1]) }); },
    };
    return { width: 0, height: 0, getContext: () => ctx };
  } } });
  return drawn;
}

test('a caption that fits after condensing keeps its last letter at every sign width', t => {
  const drawn = proportionalInk(t);
  let condensed = 0;
  for (const text of ['658M', '$296.35', '97.5%', '26.7M tokens']) {
    for (let width = 4; width <= 24; width += .125) for (const shadow of [false, true]) {
      drawn.length = 0;
      caption(text, 40, 2.78, { size: .85, shadow });
      const natural = drawn[0].width;
      drawn.length = 0;
      caption(text, width, 2.78, { size: .85, shadow });
      const { room } = drawn[0];
      if (natural * .63 > room) continue;
      if (natural > room) condensed++;
      assert.equal(drawn[0].text, text, `${text} on ${width}`);
      assert.ok(drawn[0].width <= room, `${text} on ${width} stays inside`);
    }
  }
  assert.ok(condensed > 60);
  drawn.length = 0;
  caption('Shared workspace account', 6, 2.78, { size: .85 });
  assert.match(drawn[0].text, /^Shared.*…$/u);
  assert.ok(drawn[0].width <= drawn[0].room);
});

test('the ring center keeps number and unit for every amount on both renderers', t => {
  const drawn = proportionalInk(t);
  const native = [];
  for (const text of ['0', '7%', '658M', '675M', '$296.35', '$1,827.02', '316,074,274', '$1,234,567.89 USD',
    '2,508,900,010 tokens', '12.345.678,90 €', '2 508 900 010 jetons', 'Not reported yet', 'Partial · $4,296,350.18']) {
    drawn.length = 0;
    const sign = singleSign({ text });
    caption(...sign);
    assert.equal(drawn[0].text, text);
    assert.ok(drawn[0].width <= drawn[0].room, text);
    native.push(JSON.parse(captionKey(...sign)));
    assert.deepEqual(native.at(-1).lines, [text]);
  }
  assert.ok(native.every(key => key.fit));
});

test('a Skyline sign prints its whole amount or status on both renderers', t => {
  const drawn = proportionalInk(t);
  const native = [];
  for (const text of ['0%', '55%', '104%', 'Unavailable', 'Not on plan', 'Not reported yet', 'Cached 58.25%', 'Partial · $4,296,350.18']) {
    let sign;
    const chart = { kind: 'skyline', id: 'skyline', max: 100, items: [
      { id: 'only', value: 55, state: 'measured', label: 'Reading', text, owner: 'Owner', provider: 'Service', series: 'Weekly' },
    ] };
    const model = assembly(chart, 'only', 'cinematic', true, (word, width, height, options) => {
      if (word === text) sign = [word, width, height, options];
      return new THREE.Mesh(new THREE.PlaneGeometry(width, height), new THREE.MeshBasicMaterial());
    });
    drawn.length = 0;
    caption(...sign);
    assert.equal(drawn[0].text, text);
    assert.ok(drawn[0].width <= drawn[0].room, text);
    native.push(JSON.parse(captionKey(...sign)));
    model.dispose();
  }
  assert.ok(native.every(key => key.fit));
});

test('Skyline signs print every account and window whole, at a readable size, on both renderers', t => {
  const drawn = proportionalInk(t);
  const accounts = [
    ['Claude', 'studio@example.invalid', '5-hour'],
    ['Claude', 'a.very.long.example.name@example.invalid', 'Fable weekly'],
    ['Antigravity', 'login@example.invalid', 'Claude and GPT Models · Weekly'],
    ['Antigravity', 'login@example.invalid', 'Gemini Models · 5-hour'],
    ['Codex', 'someone.shared@example.invalid', 'Weekly'],
    ['Codex', 'someone.shared@mail.example.invalid', 'Weekly'],
    ['Kimi Code', '', 'Weekly'],
    ['Codex', 'a.long.shared.team.name@example.invalid', '5-hour'],
    ['Codex', 'a.long.shared.team.name@mail.example.invalid', '5-hour'],
    ['Claude', 'WWWWMMMMWWWWMMM@example.invalid', '5-hour'],
  ];
  const items = accounts.map(([provider, owner, series], i) => ({
    id: 'r' + i, value: 40, text: '40%', state: 'measured', label: provider + ' · ' + series, provider, owner, series,
  }));
  const shown = [];
  for (const item of items) {
    const signs = [];
    const model = assembly({ kind: 'skyline', id: 'skyline', max: 100, items }, item.id, 'cinematic', true,
      (word, width, height, options) => {
        signs.push([word, width, height, options]);
        return new THREE.Mesh(new THREE.PlaneGeometry(width, height), new THREE.MeshBasicMaterial());
      });
    model.dispose();
    for (const sign of signs) {
      drawn.length = 0;
      const { map } = caption(...sign).material;
      const { lines, fit } = JSON.parse(captionKey(...sign));
      shown.push({ text: sign[0], lines: drawn.map(line => line.text), native: lines, fit,
        inside: drawn.every(line => line.width <= line.room),
        height: Math.min(...drawn.map(line => line.pixels)) * sign[2] / map.image.height });
    }
  }
  const texts = shown.map(sign => sign.lines.join(' · ').replace(' · @', '@'));
  assert.deepEqual(shown.filter(sign => /…/u.test(sign.lines.join() + sign.native.join())), []);
  for (const [provider, owner, series] of accounts) {
    assert.ok(texts.includes(provider + ' · ' + series), provider + ' · ' + series);
    assert.ok(!owner || texts.some(text => text.endsWith(owner.split('@')[0]) || text === owner), owner);
  }
  for (const [, owner] of accounts.filter(([, name]) => /shared/u.test(name))) assert.ok(texts.includes(owner), owner);
  assert.ok(shown.every(sign => sign.fit && sign.inside));
  assert.ok(shown.every(sign => sign.height >= .8), JSON.stringify(shown.filter(sign => sign.height < .8)));
  const short = shown.find(sign => sign.text === 'Claude · 5-hour');
  assert.deepEqual(short.lines, ['Claude · 5-hour']);
  assert.ok(short.height > 1.6);
});

test('crystal plate cull spheres hold every displaced vertex when relief compresses the Duo root', () => {
  const items = [
    { id: 'a', label: 'Alpha', text: '$12.00', value: 12 },
    { id: 'b', label: '$24.00', text: '$24.00', value: 24 },
    { id: 'c', label: 'Gamma', text: '$36.00', value: 36 },
  ];
  const config = { ...defaults, mode: 'duo', tabletop: true, angle: 134.06, stripMm: 6, seat: { y: 314, z: 223 } };
  const projection = createProjection();
  const eye = new THREE.Vector3(0, 314, 223);
  const phase = { time: { value: 0 }, enabled: true, folded: true, config, passes: projection.update({ ...viewport, config, eye }), scale: { value: fitScale(config) }, reservedTop: 92 * config.heightMm / viewport.height };
  const { root, update } = makeConstellation(items, 0, 'cinematic', phase);
  const world = new THREE.Group();
  world.add(root);
  const plates = root.children.map(g => g.getObjectByName('Caption') ?? g.getObjectByName('Measurement'));
  const v = new THREE.Vector3();
  const sphere = new THREE.Sphere();
  function view(widthMm, angle, eyeAt, expansion = 1) {
    config.widthMm = widthMm;
    config.angle = angle;
    eye.set(...eyeAt);
    phase.scale.value = fitScale(config);
    phase.passes = projection.update({ ...viewport, config, eye });
    world.scale.setScalar(phase.scale.value);
    update(expansion, 0, eye.clone().divideScalar(phase.scale.value));
    world.updateMatrixWorld(true);
    const frustums = phase.passes.slice(0, 2).map(pass => new THREE.Frustum().setFromProjectionMatrix(
      new THREE.Matrix4().multiplyMatrices(pass.camera.projectionMatrix, pass.camera.matrixWorldInverse)));
    let beyondColumns = 0;
    const drawn = [0, 0];
    for (const plate of plates.filter((plate, i) => root.children[i].visible)) {
      const source = plate.boundingSphere !== undefined ? plate : plate.geometry;
      sphere.center.copy(source.boundingSphere.center).applyMatrix4(plate.matrixWorld);
      sphere.radius = source.boundingSphere.radius * plate.matrixWorld.getMaxScaleOnAxis();
      const columns = plate.geometry.boundingSphere.radius * plate.matrixWorld.getMaxScaleOnAxis();
      const tb = plate.material.uniforms.textBox.value;
      const pos = plate.geometry.attributes.position;
      for (let i = 0; i < pos.count; i++) {
        const px = pos.getX(i), py = pos.getY(i);
        const far = v.set(px, py - tb.z, -(.009 * px * px + .006 * py * py)).applyMatrix4(plate.matrixWorld).distanceTo(sphere.center);
        assert.ok(far <= sphere.radius, `${far} > ${sphere.radius}`);
        if (far > columns) beyondColumns++;
      }
      for (let p = 0; p < 2; p++) {
        const hit = frustums[p].intersectsSphere(sphere);
        assert.equal(frustums[p].intersectsObject(plate), hit);
        if (hit) drawn[p]++;
      }
    }
    return { beyondColumns, drawn };
  }
  for (let round = 0; round < 2; round++) {
    const compressed = view(145, 110, [300, 500, 100]);
    assert.ok(root.scale.z < root.scale.x);
    assert.ok(compressed.beyondColumns > 0);
    assert.deepEqual(compressed.drawn, [3, 0]);
    const level = view(defaults.widthMm, 134.06, [0, 314, 223]);
    assert.equal(root.scale.z, root.scale.x);
    assert.equal(level.beyondColumns, 0);
    assert.deepEqual(level.drawn, [3, 0]);
    for (const plate of plates) assert.equal(plate.boundingSphere.radius, plate.geometry.boundingSphere.radius);
  }
  view(145, 110, [300, 500, 100]);
  const partial = view(145, 110, [300, 500, 100], .5);
  assert.deepEqual(root.children.map(group => group.visible), [true, false, false]);
  assert.deepEqual(partial.drawn, [1, 0]);
  view(defaults.widthMm, 134.06, [0, 314, 223], .5);
  for (const plate of plates) assert.equal(plate.boundingSphere.radius, plate.geometry.boundingSphere.radius, 'a plate hidden through the level frame kept its stretched reach');
  assert.deepEqual(view(defaults.widthMm, 134.06, [0, 314, 223]).drawn, [3, 0]);
  for (const plate of plates) assert.equal(plate.boundingSphere.radius, plate.geometry.boundingSphere.radius);
});

test('crystal plates leave the shared native caption planes they replace undisposed', t => {
  const original = globalThis.__aacCaption;
  t.after(() => {
    if (original === undefined) delete globalThis.__aacCaption;
    else globalThis.__aacCaption = original;
  });
  globalThis.__aacCaption = key => {
    const { width, height } = JSON.parse(key);
    return new Uint8Array(width * height * 4);
  };
  const items = [
    { id: 'a', label: 'Alpha', text: '$12.00', value: 12 },
    { id: 'b', label: '$24.00', text: '$24.00', value: 24 },
    { id: 'c', label: 'Gamma', text: '$36.00', value: 36 },
  ];
  const planes = new Set();
  let disposed = 0;
  for (let round = 0; round < 2; round++) {
    const root = new THREE.Group();
    constellation({
      root, selected: 'a', exhibit: { kind: 'deck', items }, style: 'cinematic', dark: true,
      phase: { time: { value: 0 }, enabled: true }, color: () => '#398aff',
      label(text, width, height, options) {
        const word = nativeCaption(text, width, height, options);
        if (!planes.has(word.geometry)) word.geometry.addEventListener('dispose', () => disposed++);
        planes.add(word.geometry);
        return word;
      },
      pick() {},
    });
    const plates = root.children.map(g => g.getObjectByName('Caption') ?? g.getObjectByName('Measurement'));
    for (const plate of plates) assert.equal(planes.has(plate.geometry), false);
  }
  assert.ok(planes.size > 0);
  assert.equal(disposed, 0);
  for (const plane of planes) assert.ok(plane.attributes.position.count > 0);
});

test('every sign keeps a cached or partial reading whole with the longest label and amount on both renderers', t => {
  const drawn = proportionalInk(t);
  const model = 'claude-opus-5-6-20261104';
  const account = 'Antigravity · a.very.long.example.name@example.invalid · Claude and GPT Models · Weekly';
  const charts = [
    ['columns', account, '1,210.25%'], ['skyline', account, '1,210.25%'], ['deck', account, '316.4M tokens · $4,296,350.18'],
    ['beams', model, '$4,296,350.18'], ['stack', 'Cache writes', '$12,345.67'], ['ring', model, '316,074,274'],
    ['ribbon', 'DEC 23, 11:45 PM', '316,074,274'], ['heat', 'Hour', '316,074,274'], ['spread', account, '316.4M tokens · $4,296,350.18'],
  ];
  for (const [name, label, text] of charts) for (const [state, word] of [['cached', 'Cached'], ['partial', 'Partial']]) {
    const spread = name === 'spread';
    const chart = exhibit(spread ? 'deck' : name);
    chart.items = chart.items.map(item => ({ ...item, label, text, state, stackTotal: name === 'stack' ? text : undefined }));
    const signs = [];
    const record = (...sign) => {
      signs.push(sign);
      return new THREE.Mesh(new THREE.PlaneGeometry(sign[1], sign[2]), new THREE.MeshBasicMaterial());
    };
    if (spread) constellation({
      root: new THREE.Group(), selected: chart.items[1].id, exhibit: chart, dark: true, label: record,
      phase: { time: { value: 0 }, enabled: true }, color: () => '#398aff', pick() {},
    });
    else assembly(chart, chart.items[1].id, 'cinematic', true, record).dispose();
    const lines = [], native = [];
    for (const sign of signs) {
      drawn.length = 0;
      caption(...sign);
      for (const line of drawn) {
        assert.ok(line.width <= line.room && !line.text.includes('…'), `${name}: ${line.text}`);
        lines.push(line.text);
      }
      const { lines: printed, secondary = '', fit } = JSON.parse(captionKey(...sign));
      assert.ok(fit || !printed.join().includes(word), `${name}: ${printed}`);
      native.push(...printed, secondary);
    }
    for (const [renderer, printed] of [['web', lines], ['native', native]]) {
      for (const part of [word, ...text.split(' ')]) {
        assert.ok(printed.some(line => line.split(/\s+/u).includes(part)), `${name}, ${renderer}: ${part} is broken in ${JSON.stringify(printed.slice(0, 8))}`);
      }
    }
  }
});
