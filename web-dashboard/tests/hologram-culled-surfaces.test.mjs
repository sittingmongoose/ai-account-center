import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { topologyOf } from './browser/optics/culled-surfaces/entry.js';
import { exposure } from './browser/optics/culled-surfaces/exposure.js';
import { activeSurface, auditDraws, drawnRanges } from './geometry/culled-surfaces.mjs';

const front = new THREE.MeshBasicMaterial();
const twoSided = new THREE.MeshBasicMaterial({ side: THREE.DoubleSide });

function cameraAt(x, y, z) {
  const camera = new THREE.PerspectiveCamera(70, 1, .01, 100);
  camera.position.set(x, y, z);
  camera.lookAt(0, 0, 0);
  camera.updateMatrixWorld();
  return camera;
}

function audit(scene, camera = cameraAt(0, -3, 3)) {
  scene.updateMatrixWorld(true);
  return auditDraws(scene, camera);
}

test('a later mesh with the same name is audited for its own opening', () => {
  const scene = new THREE.Scene();
  const first = new THREE.Mesh(new THREE.BoxGeometry(), front);
  const second = new THREE.Mesh(first.geometry.clone(), front);
  first.name = second.name = 'Lattice crane';
  scene.add(first, second);
  assert.deepEqual(audit(scene).map(row => row.instances), [[], []]);
  second.geometry.setIndex([...second.geometry.index.array.slice(0, 18), ...second.geometry.index.array.slice(24)]);
  const results = audit(scene);
  assert.deepEqual(results.map(row => row.boundary), [0, 4]);
  assert.deepEqual(results.find(row => row.node === second).instances, [0]);
  assert.deepEqual(results.find(row => row.node === first).instances, []);
});

test('only submitted material groups and the active draw range close a box', () => {
  const scene = new THREE.Scene();
  const box = new THREE.Mesh(new THREE.BoxGeometry(), front);
  scene.add(box);
  const camera = cameraAt(0, 0, -3);
  assert.deepEqual(audit(scene, camera)[0].instances, []);
  box.geometry.setDrawRange(0, 30);
  let [result] = audit(scene, camera);
  assert.equal(result.boundary, 4);
  assert.deepEqual(result.instances, [0]);
  box.geometry.setDrawRange(0, 36);
  const hidden = new THREE.MeshBasicMaterial({ visible: false });
  box.material = Array.from({ length: 6 }, (_, i) => i === 5 ? hidden : front);
  [result] = audit(scene, camera);
  assert.equal(result.boundary, 4);
  assert.deepEqual(result.instances, [0]);
  hidden.visible = true;
  assert.equal(audit(scene, camera)[0].boundary, 0);
  assert.deepEqual(audit(scene, camera)[0].instances, []);
});

test('an instance enclosing the seat is found through the parent transform', () => {
  const scene = new THREE.Scene();
  const parent = new THREE.Group();
  parent.position.set(1, 0, .25);
  const box = new THREE.InstancedMesh(new THREE.BoxGeometry(), front, 2);
  const outside = new THREE.Matrix4().makeTranslation(-1, 0, -.25);
  box.setMatrixAt(0, outside);
  box.setMatrixAt(1, outside);
  scene.add(parent);
  parent.add(box);
  const camera = cameraAt(0, 0, 3);
  assert.deepEqual(audit(scene, camera)[0].instances, []);
  const aroundEye = new THREE.Matrix4().makeTranslation(-1, 0, 2.75);
  box.setMatrixAt(1, aroundEye);
  const [result] = audit(scene, camera);
  assert.equal(result.boundary, 0);
  assert.deepEqual(result.instances, [1]);
});

test('only the submitted walls of a capped cylinder leave open rims', () => {
  const scene = new THREE.Scene();
  const cylinder = new THREE.Mesh(new THREE.CylinderGeometry(.5, .5, 1, 6), front);
  scene.add(cylinder);
  const camera = cameraAt(.08, 2.8, .14);
  assert.deepEqual(audit(scene, camera)[0].instances, []);
  assert.equal(audit(scene, camera)[0].boundary, 0);
  cylinder.geometry.setDrawRange(0, 36);
  const [result] = audit(scene, camera);
  assert.equal(result.boundary, 12);
  assert.deepEqual(result.instances, [0]);
  cylinder.material = twoSided;
  assert.equal(audit(scene, camera)[0].boundary, 12);
  assert.deepEqual(audit(scene, camera)[0].instances, []);
});

test('non-manifold edges are counted even on draws over 1500 triangles', () => {
  const geometry = new THREE.BoxGeometry(1, 1, 1, 22, 22, 22);
  const box = new THREE.Mesh(geometry, front);
  const scene = new THREE.Scene();
  scene.add(box);
  const camera = cameraAt(0, 0, -3);
  const valid = activeSurface(geometry, drawnRanges(box));
  assert.ok(valid.triangles.length > 1500);
  assert.deepEqual(audit(scene, camera)[0].instances, []);
  assert.equal(valid.boundary, 0);
  assert.equal(valid.nonManifold, 0);
  const indices = geometry.index.array;
  geometry.setDrawRange(0, indices.length * 5 / 6);
  const opened = audit(scene, camera)[0];
  assert.ok(opened.triangles > 1500);
  assert.deepEqual(opened.instances, [0]);
  geometry.setDrawRange(0, Infinity);
  geometry.setIndex([...indices, ...indices.slice(0, 3)]);
  const duplicated = activeSurface(geometry, drawnRanges(box));
  assert.equal(duplicated.boundary, 0);
  assert.equal(duplicated.nonManifold, 3);
});

test('pane frustum and local handedness determine which back walls can be seen', () => {
  const scene = new THREE.Scene();
  const box = new THREE.Mesh(new THREE.BoxGeometry(), front);
  scene.add(box);
  const near = cameraAt(0, 0, 2);
  near.near = 2;
  near.updateProjectionMatrix();
  assert.deepEqual(audit(scene, near)[0].instances, [0]);
  near.near = .1;
  near.updateProjectionMatrix();
  box.scale.x = -1;
  assert.deepEqual(audit(scene, near)[0].instances, []);
  const other = new THREE.InstancedMesh(box.geometry, front, 1);
  other.setMatrixAt(0, new THREE.Matrix4().makeScale(-1, 1, 1));
  scene.add(other);
  assert.deepEqual(audit(scene, near)[1].instances, [0]);
  other.layers.set(2);
  assert.equal(audit(scene, near).length, 1);
  near.layers.set(2);
  assert.deepEqual(audit(scene, near)[0].instances, [0]);
});

test('procedurally positioned draws are explicitly handed to GPU coverage', () => {
  const scene = new THREE.Scene();
  const geometry = new THREE.BoxGeometry();
  const material = new THREE.ShaderMaterial({
    vertexShader: 'void main(){gl_Position=projectionMatrix*modelViewMatrix*vec4(position+vec3(0.,1.,0.),1.);}',
  });
  scene.add(new THREE.Mesh(geometry, material));
  assert.match(audit(scene)[0].cpuUnverifiable, /custom vertex positions/);
  material.vertexShader = 'void main(){gl_Position=projectionMatrix*modelViewMatrix*vec4(position,1.);}';
  assert.equal(audit(scene)[0].cpuUnverifiable, null);
});

test('cached audits see index and position changes even at equal versions and draw counts', () => {
  const scene = new THREE.Scene();
  const box = new THREE.Mesh(new THREE.BoxGeometry(), front);
  scene.add(box);
  const cache = new WeakMap();
  const check = () => auditDraws(scene, cameraAt(0, 0, -3), cache)[0];
  const {index, attributes: { position }} = box.geometry;
  const initial = index.array.slice();
  assert.equal(check().boundary, 0);
  for (const [offset, boundary] of [[6, 4], [30, 3]]) {
    index.array.copyWithin(offset, 0, 6);
    const fresh = auditDraws(scene, cameraAt(0, 0, -3))[0];
    assert.equal(fresh.boundary, boundary);
    assert.deepEqual(check(), fresh);
    index.array.set(initial);
    assert.equal(check().boundary, 0);
  }
  const x = position.getX(0);
  position.setX(0, x + 0.5);
  assert.ok(check().boundary > 0);
  position.setX(0, x);
  assert.equal(check().boundary, 0);
});

test('the browser topology summary follows draw ranges and unversioned vertex edits', () => {
  const mesh = new THREE.Mesh(new THREE.BoxGeometry(), front);
  const { index, attributes: { position } } = mesh.geometry;
  const initial = index.array.slice();
  const closed = topologyOf(mesh);
  assert.equal(closed.boundary, 0);
  assert.equal(topologyOf(mesh), closed);
  index.array.copyWithin(6, 0, 6);
  assert.equal(topologyOf(mesh).boundary, 4);
  index.array.set(initial);
  assert.deepEqual(topologyOf(mesh), closed);
  mesh.geometry.setDrawRange(0, 30);
  assert.equal(topologyOf(mesh).boundary, 4);
  mesh.geometry.setDrawRange(0, 36);
  assert.deepEqual(topologyOf(mesh), closed);
  const x = position.getX(0);
  position.setX(0, x + .5);
  assert.ok(topologyOf(mesh).boundary > 0);
  position.setX(0, x);
  assert.deepEqual(topologyOf(mesh), closed);
});

test('shared edges distinguish balanced solid contacts from duplicated faces', () => {
  const solid = new THREE.BoxGeometry();
  const box = new THREE.Mesh(solid, front);
  const indices = solid.index.array;
  solid.setIndex([...indices, ...indices.slice(0, 3)]);
  const duplicate = activeSurface(solid, drawnRanges(box));
  assert.equal(duplicate.boundary, 0);
  assert.equal(duplicate.nonManifold, 3);
  assert.equal(duplicate.sameDir, 3);
  const neighbor = new THREE.BoxGeometry().translate(1, 1, 0);
  const position = solid.attributes.position;
  const joined = new THREE.BufferGeometry();
  joined.setAttribute('position', new THREE.Float32BufferAttribute([...position.array, ...neighbor.attributes.position.array], 3));
  joined.setIndex([...indices, ...indices.map(i => i + position.count)]);
  const contact = activeSurface(joined, drawnRanges(new THREE.Mesh(joined, front)));
  assert.equal(contact.nonManifold, 1);
  assert.equal(contact.boundary, 0);
  assert.equal(contact.sameDir, 0);
});

const row = (...pixels) => ({ width: pixels.length, height: 1, bits: Uint16Array.from(pixels.flatMap(value => [value, value, value, 1])) });

test('back faces count as exposed only where they cover what no front face covers', () => {
  const sky = 40, near = 300, far = 310, paint = 900, glazed = 41, tinted = 60;
  const seen = {
    'a hole shows the inside': [sky, far, sky, paint],
    'the inside wins the depth of a front face': [near, far, paint, paint],
    'glass passes on an inside over a front face': [sky, glazed, tinted, tinted],
    'glass passes on a hole': [sky, glazed, sky, tinted],
    'an inside in the colour of the sky': [sky, sky, sky, paint],
    'nothing drawn': [sky, sky, sky, sky],
  };
  const [before, after, closed, open] = [0, 1, 2, 3].map(i => row(...Object.values(seen).map(pixel => pixel[i])));
  const { exposed, authoredCutout, spots, mask } = exposure({ before, after, closed, open });
  assert.deepEqual(spots.map(([x]) => Object.keys(seen)[x]), ['a hole shows the inside', 'glass passes on a hole']);
  assert.deepEqual([exposed, authoredCutout], [2, 0]);
  assert.deepEqual([...mask], [255, 0, 0, 255, 0, 0]);
});

test('an inside seen through a hole the author cut is told apart from a missing front face', () => {
  const [before, after, closed, open, uncut] = [row(40, 40), row(310, 310), row(40, 40), row(900, 900), row(900, 40)];
  const { exposed, authoredCutout, spots } = exposure({ before, after, closed, open, uncut });
  assert.deepEqual({ exposed, authoredCutout, spots }, { exposed: 1, authoredCutout: 1, spots: [[1, 0]] });
});
