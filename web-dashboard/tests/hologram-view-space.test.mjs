import assert from 'node:assert/strict';
import test from 'node:test';
import { Group, Mesh, MeshBasicMaterial, PlaneGeometry, Texture, Vector3 } from 'three';
import { assembly } from '../hologram/stage.js';
import { createProjection, defaults } from '../hologram/projection.js';
import * as sceneView from '../hologram/worlds/scene-view.js';
import { exhibit } from './browser/optics/samples.js';

test('a view places the root once across scenic depth, both landmarks and sound sources', t => {
  const chart = exhibit('deck');
  const label = (_, w, h) => new Mesh(new PlaneGeometry(w, h), new MeshBasicMaterial({ map: new Texture() }));
  const model = assembly(chart, chart.items[0].id, 'cinematic', true, label);
  t.after(() => model.dispose());
  const { root, phase } = model;
  const parent = new Group();
  parent.add(root);
  const seat = new Vector3(11, 314, 223);
  const config = { ...defaults, mode: 'duo', tabletop: true, auto: true, angle: 134.06, seat };
  const passes = createProjection().update({ width: 626, height: 890, bufferWidth: 1252, bufferHeight: 1780, config, eye: seat });
  Object.assign(phase, { config, passes, folded: true });
  let products = 0;
  const multiply = root.matrixWorld.multiplyMatrices;
  root.matrixWorld.multiplyMatrices = function(a, b) {
    products++;
    return multiply.call(this, a, b);
  };
  function sample() {
    products = 0;
    model.prepareView(seat);
    return {
      lift: phase.scenicDepth.scenicLift.value.toArray(),
      temple: root.getObjectByName('Hillside temple').matrixWorld.toArray(),
      pan: phase.soundPan.slice(),
    };
  }
  let previous;
  for (const yaw of [0, .61, -.42]) {
    root.rotation.y = yaw;
    parent.position.set(3 * yaw, -yaw, 12 * yaw);
    const view = sample();
    assert.equal(products, 1, 'repeated root products during a single view');
    assert.notDeepEqual(view, previous);
    previous = view;
    parent.updateWorldMatrix = Group.prototype.updateWorldMatrix.bind(parent);
    assert.deepEqual(sample(), view);
    assert.ok(products > 1);
    delete parent.updateWorldMatrix;
  }
});

test('view transforms respect moved children, other roots, custom conversions and scope exit', () => {
  const space = sceneView.viewSpace();
  const parent = new Group(), root = new Group(), child = new Group(), grandchild = new Group();
  parent.add(root);
  root.add(child);
  child.add(grandchild);
  const eye = new Vector3(-0, 23, 87);
  const point = new Vector3(3, -0, -15);
  const kit = { root, space };
  for (const scale of [1, -2, 0, .001]) {
    parent.scale.set(scale, .87, 1.31);
    root.rotation.set(.24, scale, -.38);
    root.position.z = scale * 8;
    const local = root.worldToLocal(point.clone());
    const expected = root.worldToLocal(eye.clone());
    space.prepare(root, eye, [
      viewer => {
        assert.deepEqual(viewer, expected);
        assert.deepEqual(sceneView.viewLocal(kit, point.clone()), local);
        assert.deepEqual(space.toWorld(root, point.clone()), root.localToWorld(point.clone()));
        child.position.x += 1.2;
      },
      () => {
        assert.deepEqual(space.toWorld(child, point.clone()), child.localToWorld(point.clone()));
        assert.deepEqual(sceneView.viewLocal({root: child, space}, point.clone()), child.worldToLocal(point.clone()));
        child.position.y -= .7;
        assert.deepEqual(space.toWorld(grandchild, point.clone()), grandchild.localToWorld(point.clone()));
      },
    ]);
  }
  child.localToWorld = p => p.set(3, 2, 1);
  assert.throws(() => space.prepare(root, eye, [() => {
    assert.deepEqual(space.toWorld(child, point.clone()), new Vector3(3, 2, 1));
    throw Error('layout aborted');
  }]), /layout aborted/);
  root.position.x += 8;
  assert.deepEqual(sceneView.viewLocal(kit, point.clone()), root.worldToLocal(point.clone()));
  assert.deepEqual(sceneView.viewLocal({ root }, point.clone()), root.worldToLocal(point.clone()));
});
