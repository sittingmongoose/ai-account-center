import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { createWorld } from '../hologram/stage.js';
import { defaults } from '../hologram/projection.js';
import { scenePacket } from '../../ios-app/Renderer/packet.js';
import { programFor } from '../../ios-app/Renderer/programs.js';
import { gunzipSync } from 'node:zlib';
import { readFileSync } from 'node:fs';
import { exhibit } from './browser/optics/samples.js';
import { faces } from '../hologram/worlds/port-light.js';
import { activeSurface, drawnRanges, exposedBackFaces, opaqueDepthSurface } from './geometry/culled-surfaces.mjs';

const lib = JSON.parse(gunzipSync(readFileSync(new URL('../../ios-app/Renderer/Landscapes.gz', import.meta.url))));
const size = { width: 626, height: 890, bufferWidth: 1252, bufferHeight: 1780, outputWidth: 1878, outputHeight: 2670, top: 80, bottom: 745 };

function label(text, w, h) {
  return new THREE.Mesh(
    new THREE.PlaneGeometry(w, h),
    new THREE.MeshBasicMaterial({ map: new THREE.DataTexture(new Uint8Array([255, 255, 255, 255]), 1, 1), transparent: true, depthWrite: false }),
  );
}

function captureWorld(chart, options = {}) {
  let scene = null;
  const passes = [];
  const view = {
    label,
    textures: { acquire: () => new THREE.DataTexture(new Uint8Array(4), 1, 1), dispose() {} },
    init(s) { scene = s; },
    measure() { return size; },
    begin() { passes.length = 0; },
    reflect() {},
    draw(s, pass) { scene = s; passes.push(pass); },
    present() {},
    dispose() {},
  };
  const stage = createWorld(view);
  stage.set(chart, chart.items[0].id, options.finish ?? 'cinematic', true, 'entry');
  stage.resize();
  const seat = { x: 0, y: 246, z: 190 };
  const config = { ...defaults, mode: options.mode ?? 'duo', tabletop: true, angle: 134.06, seat };
  for (let i = 0; i < (options.inspect ? 18 : 2); i++) {
    stage.frame(config, options.eye ?? seat, 1, 12, true, 60, { angle: options.angle ?? 0, inspect: !!options.inspect });
  }
  scene.updateMatrixWorld(true);
  return { stage, scene, passes };
}

function topologyAudit(geometry, indexCount, buildup = 0) {
  const surface = activeSurface(geometry, [{ first: 0, count: indexCount, material: sourceFront }], buildup);
  return { triCount: surface.triangles.length, boundary: surface.boundary, sameDir: surface.sameDir,
    nonManifold: surface.nonManifold, duplicates: surface.duplicates, volume: surface.volume };
}

const sourceFront = new THREE.MeshBasicMaterial();

function unoccludedBackFaces(geometry, matrixWorld, eye, indexCount, buildup = 0) {
  const surface = activeSurface(geometry, [{ first: 0, count: indexCount, material: sourceFront }], buildup);
  if (!geometry.boundingBox) geometry.computeBoundingBox();
  const center = geometry.boundingBox.getCenter(new THREE.Vector3()).applyMatrix4(matrixWorld);
  const camera = new THREE.PerspectiveCamera(175, 1, .001, 10000);
  camera.position.set(eye.x, eye.y, eye.z);
  camera.lookAt(center);
  camera.updateMatrixWorld();
  return exposedBackFaces(surface, matrixWorld, camera, 1);
}

function packetMeshDraws(meshes, camera) {
  const resources = new Map();
  const view = scenePacket(lib.layouts, label, (kind, id, text, bytes) => {
    if (!kind) resources.delete(id);
    else resources.set(id, kind === 1 ? bytes : JSON.parse(text));
  });
  view.size(size, 0, 0);
  const isolated = new THREE.Scene();
  for (const m of meshes) {
    const proxy = m.isInstancedMesh ? new THREE.InstancedMesh(m.geometry, m.material, m.count) : new THREE.Mesh(m.geometry, m.material);
    if (m.isInstancedMesh) {
      proxy.instanceMatrix = m.instanceMatrix;
      proxy.instanceColor = m.instanceColor;
    }
    proxy.name = m.name;
    proxy.matrixAutoUpdate = false;
    proxy.matrixWorld.copy(m.matrixWorld);
    proxy.frustumCulled = false;
    proxy.layers.mask = m.layers.mask;
    isolated.add(proxy);
  }
  view.begin(size, [{ width: size.bufferWidth, height: size.bufferHeight, y: 0, camera }]);
  view.draw(isolated, { width: size.bufferWidth, height: size.bufferHeight, y: 0, camera });
  view.present();
  const data = view.result(false);
  const found = [];
  let start = data[3] & 2 ? 20 : 4;
  for (let i = 0; i < data[0]; i++) {
    const draws = data[start + 4];
    start += 24;
    for (let j = 0; j < draws; j++) {
      const [id, first, count, instances, cull, flipped] = data.subarray(start, start + 6);
      const desc = resources.get(id);
      const layout = lib.layouts[desc.style.key];
      found.push({ key: desc.style.key, cull, flipped, first, count, instances });
      start = ((start + 6 + desc.slots.length + 3) & ~3) + (layout.bytes >> 2);
    }
  }
  view.dispose();
  assert.equal(resources.size, 0);
  return found;
}

test('opaque depth coverage follows the blend operation independently of draw order', () => {
  const material = new THREE.ShaderMaterial({ transparent: true, blending: THREE.NoBlending });
  assert.equal(opaqueDepthSurface(material), true, 'An unblended depth writer was omitted');
  material.blending = THREE.NormalBlending;
  assert.equal(opaqueDepthSurface(material), false);
  material.transparent = false;
  assert.equal(opaqueDepthSurface(material), true);
  material.blending = THREE.AdditiveBlending;
  assert.equal(opaqueDepthSurface(material), false, 'An additive light was counted as opaque');
  material.blending = THREE.NoBlending;
  for (const flag of ['colorWrite', 'depthWrite', 'depthTest']) {
    material[flag] = false;
    assert.equal(opaqueDepthSurface(material), false, flag);
    material[flag] = true;
  }
  material.opacity = .5;
  assert.equal(opaqueDepthSurface(material), false);
});

test('proven closed solids enable FrontSide culling with WebGL and Metal packet parity', t => {
  const dial = captureWorld({ ...exhibit('heat'), heatView: 'dial' });
  t.after(() => dial.stage.dispose());
  const hand = dial.scene.getObjectByName('Hour hand');
  assert.ok(hand);
  assert.equal(hand.material.side, THREE.FrontSide);
  assert.equal(hand.layers.mask, 1);
  assert.ok(hand.matrixWorld.determinant() > 0);
  const handPacket = packetMeshDraws([hand], dial.passes[0].camera);
  assert.equal(handPacket.length, 1);
  assert.equal(handPacket[0].key, programFor(hand).key);
  assert.equal(handPacket[0].cull, 1);
  assert.equal(handPacket[0].flipped, 0);

  const alpine = captureWorld(exhibit('ribbon'));
  t.after(() => alpine.stage.dispose());
  const solids = [];
  for (const name of ['Chalet', 'Chalet terrace']) {
    const mesh = alpine.scene.getObjectByName(name);
    assert.ok(mesh, name);
    solids.push(mesh);
    assert.equal(mesh.material.side, THREE.FrontSide);
    assert.equal(mesh.layers.mask, 1);
    assert.ok(mesh.matrixWorld.determinant() > 0);
    for (const buildup of [0, 0.5, 1]) {
      const full = topologyAudit(mesh.geometry, mesh.geometry.index.count, buildup);
      assert.equal(full.boundary, 0, `${name} full boundary`);
      assert.equal(full.sameDir, 0, `${name} full seam winding`);
      assert.ok(full.volume > 0, `${name} positive signed volume`);
      const farCount = mesh.geometry.userData.farCount ?? mesh.geometry.index.count;
      const far = topologyAudit(mesh.geometry, farCount, buildup);
      assert.equal(far.boundary, 0, `${name} far boundary`);
      assert.equal(far.sameDir, 0, `${name} far seam winding`);
      assert.ok(far.volume > 0, `${name} far positive signed volume`);
    }
  }
  const chaletPacket = packetMeshDraws(solids, alpine.passes[0].camera);
  assert.deepEqual(solids.map(mesh => programFor(mesh).defines), [{ SNOW: 1 }, { SNOW: 1 }]);
  assert.deepEqual(chaletPacket.map(({ key, cull, flipped }) => ({ key, cull, flipped })),
    solids.map(mesh => ({ key: programFor(mesh).key, cull: 1, flipped: 0 })));
});

test('negative transform handedness flips Metal winding flag while keeping FrontSide cull', t => {
  const dial = captureWorld({ ...exhibit('heat'), heatView: 'dial' });
  t.after(() => dial.stage.dispose());
  const hand = dial.scene.getObjectByName('Hour hand');
  hand.scale.x = -1;
  hand.updateMatrixWorld(true);
  assert.ok(hand.matrixWorld.determinant() < 0);
  const draws = packetMeshDraws([hand], dial.passes[0].camera);
  assert.equal(draws.length, 1);
  assert.deepEqual({ cull: draws[0].cull, flipped: draws[0].flipped }, { cull: 1, flipped: 1 });
});

test('isolated winding and aperture faults expose back faces while valid closed neighbor passes', t => {
  const alpine = captureWorld(exhibit('ribbon'));
  t.after(() => alpine.stage.dispose());
  const terrace = alpine.scene.getObjectByName('Chalet terrace');
  const eye = alpine.passes[0].camera.position;

  const valid = unoccludedBackFaces(terrace.geometry, terrace.matrixWorld, eye, terrace.geometry.index.count, 1);
  assert.ok(valid.backCount > 0);
  assert.equal(valid.unoccluded, 0);

  const flippedGeo = terrace.geometry.clone();
  const fIdx = flippedGeo.index.array.slice();
  for (let i = 0; i < fIdx.length; i += 3) {
    const tmp = fIdx[i + 1];
    fIdx[i + 1] = fIdx[i + 2];
    fIdx[i + 2] = tmp;
  }
  flippedGeo.setIndex(new THREE.BufferAttribute(fIdx, 1));
  const flippedAudit = topologyAudit(flippedGeo, fIdx.length, 1);
  assert.ok(flippedAudit.volume < 0);
  const flippedVis = unoccludedBackFaces(flippedGeo, terrace.matrixWorld, eye, fIdx.length, 1);
  assert.ok(flippedVis.unoccluded > 0);
  flippedGeo.dispose();

  const apertureGeo = terrace.geometry.clone();
  const aIdx = apertureGeo.index.array.slice(30);
  apertureGeo.setIndex(new THREE.BufferAttribute(aIdx, 1));
  const apertureAudit = topologyAudit(apertureGeo, aIdx.length, 1);
  assert.ok(apertureAudit.boundary > 0);
  apertureGeo.dispose();
});

test('open, inverted, cutout, front-facing and translucent meshes retain DoubleSide', t => {
  const checks = [
    ['skyline', undefined, ['Grand touring cars', 'Boulevard', 'Distant boulevard', 'Distant traffic']],
    ['deck', undefined, ['Machiya and shoji', 'Five storeys of Yasaka', 'Hillside temple', 'Ribbed silk']],
    ['stack', undefined, ['Sunrise balloon', 'Far balloon', 'Yucca and scree', 'Red-tailed hawk']],
    ['heat', 'dial', ['Weathered headland', 'Basalt seawall', 'Hour vents', 'Reef', 'Sounding rocks', 'Puffin ledges']],
    ['beams', undefined, ['Harbor tug']],
  ];
  for (const [kind, heatView, names] of checks) {
    const chart = heatView ? { ...exhibit(kind), heatView } : exhibit(kind);
    const { stage, scene } = captureWorld(chart);
    t.after(() => stage.dispose());
    for (const name of names) {
      const mesh = scene.getObjectByName(name);
      assert.ok(mesh, `${kind}:${name}`);
      assert.equal(mesh.material.side, THREE.DoubleSide, `${kind}:${name} must remain DoubleSide`);
    }
  }
});

const certifiedSolids = {
  deck: [],
  beams: ['Strait feeder', 'Pasir Panjang terminal', 'Harbor landing', 'Lattice crane', 'Mooring berth'],
  ribbon: ['Chalet', 'Chalet terrace'],
};

function completeDraw(mesh) {
  const { index, attributes: { section, normal } } = mesh.geometry;
  const ranges = drawnRanges(mesh);
  if (ranges.length !== 1 || ranges[0].first !== 0) return false;
  const { count } = ranges[0];
  if (count === index.count) return true;
  if (!mesh.isInstancedMesh || !section?.isInstancedBufferAttribute || !normal || !mesh.count) return false;
  const axes = [[1, 0, 0], [0, 1, 0], [0, 0, 1]];
  for (let i = 0; i < mesh.count; i++) {
    const mode = section.getZ(i);
    if (mode === faces.upright || mode === faces.oblique) continue;
    if (i + 1 < mesh.count && section.getX(i + 1) === -1 - section.getX(i)
        && section.getY(i + 1) === section.getY(i) && section.getZ(i + 1) === mode) {
      i++;
      continue;
    }
    axes.push([0, 0, -1]);
    break;
  }
  return count === axes.length * 6 && axes.every((axis, face) => {
    for (let i = 0; i < 6; i++) {
      const n = index.getX(face * 6 + i);
      if (normal.getX(n) !== axis[0] || normal.getY(n) !== axis[1] || normal.getZ(n) !== axis[2]) return false;
    }
    return true;
  });
}

function solidAudit(mesh) {
  const { geometry, material } = mesh;
  if (!geometry.index || !opaqueDepthSurface(material)) return null;
  const buildup = geometry.attributes.layerData ? 1 : 0;
  const audit = topologyAudit(geometry, geometry.index.count, buildup);
  const edgeClosed = audit.boundary === 0 && audit.sameDir === 0 && audit.volume > 0;
  return { ...audit, buildup, edgeClosed, certified: edgeClosed && audit.duplicates === 0 && completeDraw(mesh) };
}

test('Kyoto, Harbor and Alpine leave no closed opaque solid double-sided', t => {
  for (const kind of ['deck', 'beams', 'ribbon']) {
    const { stage, scene } = captureWorld(exhibit(kind));
    t.after(() => stage.dispose());
    scene.traverse(mesh => {
      if (!mesh.geometry || !mesh.material?.visible || !mesh.name) return;
      const audit = solidAudit(mesh);
      if (!audit?.edgeClosed) return;
      assert.equal(mesh.material.side, THREE.FrontSide, `${kind}:${mesh.name} is a closed outward solid left double-sided`);
    });
  }
});

test('every certified closed solid stays closed, wound outward and hides its back faces', t => {
  for (const [kind, names] of Object.entries(certifiedSolids)) {
    const { stage, scene } = captureWorld(exhibit(kind));
    t.after(() => stage.dispose());
    for (const name of names) {
      const meshes = scene.getObjectsByProperty('name', name);
      assert.ok(meshes.length, `${kind}:${name}`);
      for (const mesh of meshes) {
        assert.equal(mesh.material.side, THREE.FrontSide, `${kind}:${name} lost its cull`);
        const audit = solidAudit(mesh);
        assert.ok(audit, `${kind}:${name} is no longer an opaque depth-writing surface`);
        assert.ok(audit.certified, `${kind}:${name} duplicated a face or lost active triangles`);
        assert.ok(audit.edgeClosed, `${kind}:${name} source opened, flipped its winding or inverted its volume`);
      }
    }
  }
});

test('Kyoto and Alpine open shells stay double-sided because their back faces carry pixels', t => {
  for (const [kind, name] of [['deck', 'Machiya and shoji'], ['deck', 'Festival bridge garden'], ['ribbon', 'Glacier lift']]) {
    const { stage, scene } = captureWorld(exhibit(kind));
    t.after(() => stage.dispose());
    const mesh = scene.getObjectByName(name);
    assert.ok(mesh, name);
    assert.equal(mesh.material.side, THREE.DoubleSide, `${name} must remain DoubleSide`);
    const audit = solidAudit(mesh);
    assert.ok(audit.boundary > 0 || audit.sameDir > 0, `${name} is no longer an open shell`);
    const seen = unoccludedBackFaces(mesh.geometry, mesh.matrixWorld, { x: 0, y: 260, z: 350 }, mesh.geometry.index.count, audit.buildup);
    assert.ok(seen.unoccluded > 0, `${name} no longer shows a back face at the default seat`);
  }
});


test('open shells that a pane or the water mirror looks into draw their inside, and the station glass keeps its single face', t => {
  const shells = {
    skyline: ['Distant neighborhood', 'West Hall platforms', 'Sunburst court'],
    beams: ['Singapore Strait'],
    ring: ['Stratovolcano and lava deltas'],
    deck: ['Braided hemp'],
  };
  for (const [kind, names] of Object.entries(shells)) {
    const { stage, scene, passes } = captureWorld(exhibit(kind));
    t.after(() => stage.dispose());
    const meshes = names.map(name => scene.getObjectByName(name));
    if (kind === 'skyline') {
      const platforms = scene.getObjectByName('West Hall platforms');
      meshes.push(...platforms.parent.children.filter(node => opaqueDepthSurface(node.material)));
      const towers = [];
      platforms.parent.parent.traverse(node => {
        if (node.isMesh && node.material.uniforms?.storey) towers.push(node);
      });
      assert.equal(towers.length, exhibit(kind).items.length);
      meshes.push(...towers);
      const glazing = scene.getObjectByName('West Hall glazing');
      assert.equal(glazing.material.side, THREE.FrontSide);
      assert.equal(glazing.material.transparent, true);
    }
    for (const mesh of meshes) {
      assert.ok(solidAudit(mesh).boundary > 0, `${kind}:${mesh.name} is closed and needs no inside`);
      for (const { camera } of passes) {
        const [packet] = packetMeshDraws([mesh], camera);
        assert.equal(packet.cull, 0, `${kind}:${mesh.name} hides its inside`);
      }
    }
  }
});

test('native packets submit the active native index range and instance count', t => {
  const { stage, scene, passes } = captureWorld(exhibit('ribbon'));
  t.after(() => stage.dispose());
  const terrace = scene.getObjectByName('Chalet terrace');
  const geometry = terrace.geometry.clone();
  const camera = passes[0].camera;
  const mesh = new THREE.Mesh(geometry, terrace.material);
  geometry.setDrawRange(3, 21);
  let [packet] = packetMeshDraws([mesh], camera);
  assert.deepEqual({ first: packet.first, count: packet.count, instances: packet.instances }, { first: 3, count: 21, instances: 1 });
  geometry.setDrawRange(0, terrace.geometry.userData.farCount ?? terrace.geometry.index.count);
  [packet] = packetMeshDraws([mesh], camera);
  assert.equal(packet.count, geometry.drawRange.count);
  geometry.setDrawRange(0, Infinity);
  [packet] = packetMeshDraws([mesh], camera);
  assert.equal(packet.count, geometry.index.count);

  const deck = captureWorld(exhibit('deck'));
  t.after(() => deck.stage.dispose());
  const ropes = deck.scene.getObjectByName('Braided hemp');
  [packet] = packetMeshDraws([ropes], deck.passes[0].camera);
  assert.equal(packet.instances, ropes.count);
  assert.equal(packet.count, ropes.geometry.index.count);
});

test('certification rejects incomplete batches, a clipped shell and a doubled closed shell', t => {
  const { stage, scene } = captureWorld(exhibit('beams'));
  t.after(() => stage.dispose());
  for (const name of ['Lattice crane', 'Strait feeder']) {
    const mesh = scene.getObjectByName(name);
    const geometry = mesh.geometry.clone();
    const copy = mesh.clone();
    copy.geometry = geometry;
    t.after(() => geometry.dispose());
    const count = geometry.drawRange.count;
    assert.ok(solidAudit(copy).certified);
    for (const missing of [3, 6]) {
      geometry.setDrawRange(0, count - missing);
      assert.equal(solidAudit(copy).certified, false);
    }
    geometry.setDrawRange(0, count);
    assert.ok(solidAudit(copy).certified);
    const full = new THREE.Mesh(geometry, mesh.material);
    geometry.setDrawRange(3, geometry.index.count - 3);
    assert.equal(solidAudit(full).certified, false, 'first triangle missing');
    geometry.setDrawRange(0, Infinity);
    assert.ok(solidAudit(full).certified);
    geometry.setIndex([...geometry.index.array, ...geometry.index.array]);
    assert.equal(solidAudit(full).certified, false, 'doubled shell');
  }
});

test('oriented boxes require each submitted face even when the backing box is closed', t => {
  const { stage, scene, passes } = captureWorld(exhibit('beams'));
  t.after(() => stage.dispose());
  const cranes = scene.getObjectsByProperty('name', 'Lattice crane');
  assert.ok(cranes.length > 1);
  const crane = cranes.at(-1);
  const geometry = crane.geometry.clone();
  const mesh = crane.clone();
  mesh.geometry = geometry;
  t.after(() => geometry.dispose());
  const { start, count } = geometry.drawRange;
  const valid = solidAudit(mesh);
  assert.ok(valid.edgeClosed && solidAudit(mesh).certified);
  for (const [first, length] of [[start, count - 6], [start + 6, count], [start, geometry.index.count - 6]]) {
    geometry.setDrawRange(first, length);
    assert.ok(solidAudit(mesh).edgeClosed);
    assert.equal(solidAudit(mesh).certified, false);
    const [packet] = packetMeshDraws([mesh], passes[0].camera);
    assert.deepEqual([packet.first, packet.count, packet.instances], [first, length, mesh.count]);
  }
  geometry.setDrawRange(start, count);
  assert.ok(solidAudit(mesh).certified);
  assert.ok(cranes.every(node => solidAudit(node).certified));
});

test('Kyoto rigging retains the same walls when capped and both panes must submit both ends to close it', t => {
  const { stage, scene, passes } = captureWorld(exhibit('deck'));
  t.after(() => stage.dispose());
  const ropes = scene.getObjectByName('Braided hemp');
  const mesh = ropes.clone();
  mesh.material = ropes.material.clone();
  mesh.material.side = THREE.FrontSide;
  t.after(() => mesh.material.dispose());
  const { radiusTop, radiusBottom, height, radialSegments, heightSegments, thetaStart, thetaLength } = ropes.geometry.parameters;
  const geometry = new THREE.CylinderGeometry(radiusTop, radiusBottom, height, radialSegments, heightSegments, false, thetaStart, thetaLength);
  mesh.geometry = geometry;
  t.after(() => geometry.dispose());
  const [walls, top, bottom] = geometry.groups;
  assert.deepEqual(geometry.index.array.slice(0, walls.count), ropes.geometry.index.array.slice(0, walls.count));
  assert.ok(solidAudit(mesh).edgeClosed);
  assert.equal(passes.length, 2);
  for (const last of [walls, top, bottom]) {
    const count = last.start + last.count;
    geometry.setDrawRange(0, count);
    assert.equal(solidAudit(mesh).certified, last === bottom);
    assert.equal(activeSurface(geometry, drawnRanges(mesh)).boundary, (geometry.index.count - count) / 3);
    for (const { camera } of passes) {
      const [packet] = packetMeshDraws([mesh], camera);
      assert.deepEqual([packet.first, packet.count, packet.instances, packet.cull], [0, count, ropes.count, 1]);
    }
  }
});
