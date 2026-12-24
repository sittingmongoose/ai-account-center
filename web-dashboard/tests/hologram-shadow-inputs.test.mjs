import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { keyLight, shadowInputs } from '../hologram/studio.js';

function setup() {
  const scene = new THREE.Scene();
  const eye = new THREE.PerspectiveCamera();
  const key = keyLight();
  const root = new THREE.Group();
  const mesh = new THREE.Mesh(new THREE.BoxGeometry(), new THREE.MeshStandardMaterial());
  mesh.castShadow = true;
  root.add(mesh);
  scene.add(root, key, key.target);
  const needsMap = shadowInputs({ key });
  function draw(dirty = false) {
    scene.updateMatrixWorld();
    return needsMap(scene, eye, dirty);
  }
  assert.equal(draw(), true);
  key.shadow.map = new THREE.WebGLRenderTarget(1024, 1024);
  assert.equal(draw(), false);
  function redraw(mutate) {
    mutate();
    assert.equal(draw(), true);
    assert.equal(draw(), false);
  }
  return { root, mesh, key, eye, draw, redraw };
}

test('Shadow changes follow the final caster pose and clear the last silhouette once', () => {
  const { root, mesh, eye, draw, redraw } = setup();
  eye.position.x += 5;
  mesh.material.color.setRGB(.8, .4, .2);
  assert.equal(draw(), false);
  redraw(() => root.rotateY(.3));
  redraw(() => mesh.position.z += 1);
  redraw(() => mesh.visible = false);
  root.position.x += 2;
  eye.layers.enable(1);
  assert.equal(draw(true), false);
  redraw(() => mesh.visible = true);
  redraw(() => root.visible = false);
  redraw(() => root.visible = true);
  redraw(() => mesh.castShadow = false);
  assert.equal(draw(true), false);
  redraw(() => mesh.castShadow = true);
  redraw(() => eye.layers.disable(1));
});

test('The light orientation, target and projection each invalidate a stationary shadow', () => {
  const { key, draw, redraw } = setup();
  key.shadow.updateMatrices(key);
  const prior = key.shadow.matrix.clone();
  redraw(() => key.shadow.camera.up.set(1, 0, 0));
  key.shadow.updateMatrices(key);
  assert.ok(!prior.equals(key.shadow.matrix));
  redraw(() => key.target.position.x -= 3);
  redraw(() => key.position.z += 4);
  redraw(() => {
    key.shadow.camera.zoom = 1.5;
    key.shadow.camera.updateProjectionMatrix();
  });
  key.shadow.map.dispose();
  key.shadow.map = null;
  assert.equal(draw(), true);
  assert.equal(draw(), true);
});

test('Changing uploads and replacing a buffer with the same version both refresh depth', () => {
  const { mesh, root, redraw } = setup();
  const { geometry, material } = mesh;
  redraw(() => geometry.setAttribute('position', geometry.attributes.position.clone()));
  redraw(() => geometry.attributes.position.needsUpdate = true);
  redraw(() => geometry.setIndex(geometry.index.clone()));
  redraw(() => geometry.index.needsUpdate = true);
  redraw(() => geometry.setDrawRange(0, 3));
  redraw(() => material.shadowSide = THREE.DoubleSide);
  redraw(() => material.visible = false);
  redraw(() => material.visible = true);
  const trees = new THREE.InstancedMesh(geometry, material, 2);
  trees.castShadow = true;
  redraw(() => root.add(trees));
  redraw(() => {
    trees.setMatrixAt(0, new THREE.Matrix4().makeTranslation(4, 0, 2));
    trees.instanceMatrix.needsUpdate = true;
  });
  redraw(() => trees.count--);
});

test('Unknown shadow callbacks and cutouts always redraw until a stable opaque pass', () => {
  const { mesh, draw, redraw } = setup();
  mesh.onBeforeShadow = () => {};
  assert.equal(draw(), true);
  assert.equal(draw(), true);
  redraw(() => delete mesh.onBeforeShadow);
  mesh.material.alphaTest = .5;
  assert.equal(draw(), true);
  assert.equal(draw(), true);
  redraw(() => mesh.material.alphaTest = 0);
});
