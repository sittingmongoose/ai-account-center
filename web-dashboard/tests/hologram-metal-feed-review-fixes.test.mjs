import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync } from 'node:fs';
import { gunzipSync } from 'node:zlib';
import * as THREE from 'three';
import { nativeLayouts } from '../../scripts/hologram/metal/fields.mjs';
import { assets } from '../../ios-app/Renderer/assets.js';
import { createFeed } from '../../ios-app/Renderer/feed.mjs';
import { pickHistory } from '../../ios-app/Renderer/picking.js';
import { assembly } from '../hologram/stage.js';
import { surfaceMap } from '../hologram/worlds/textures.js';
import { exhibit } from './browser/optics/samples.js';

const archive = new URL('../../ios-app/Renderer/Landscapes.gz', import.meta.url);
const { layouts } = JSON.parse(gunzipSync(readFileSync(archive)));
const source = 'export default ' + nativeLayouts(layouts);
const { default: packed } = await import('data:text/javascript;base64,' + Buffer.from(source).toString('base64'));

function makeCam() {
  const c = new THREE.PerspectiveCamera(50, 0.75, 1, 1000);
  c.position.set(0, 40, 120);
  c.lookAt(0, 0, 0);
  c.updateMatrixWorld(true);
  c.updateProjectionMatrix();
  return c;
}

const pass = { camera: makeCam(), width: 320, height: 240, y: 0, widthMm: 60, heightMm: 45, halfWidthMm: 30, nearMm: 10, farMm: 1000, frameDepth: 0, rim: new THREE.Vector4() };
const size = { width: 320, height: 240, bufferWidth: 320, bufferHeight: 240 };

function runSharedBasicObr(mutateFn, startOpacity) {
  const scene = new THREE.Scene();
  const map = new THREE.DataTexture(new Uint8Array(16), 2, 2);
  map.needsUpdate = true;
  const sharedMat = new THREE.MeshBasicMaterial({ map, color: new THREE.Color(0.2, 0.4, 0.6), opacity: startOpacity, transparent: true, depthWrite: false });
  const staticMesh = new THREE.Mesh(new THREE.BoxGeometry(2, 2, 2), sharedMat);
  staticMesh.name = 'StaticBox';
  staticMesh.updateMatrixWorld(true);
  const dynMesh = new THREE.Mesh(new THREE.BoxGeometry(2, 2, 2), sharedMat);
  dynMesh.name = 'DynBox';
  dynMesh.updateMatrixWorld(true);
  scene.add(staticMesh, dynMesh);
  let arm = false;
  dynMesh.onBeforeRender = () => { if (arm) mutateFn(sharedMat); };
  const st = assets(packed, () => {});
  const feed = createFeed({ layouts: packed, storage: st, scene });
  st.next();
  feed.frame({ size, passes: [pass] });
  arm = true;
  st.next();
  try {
    const out = feed.frame({ size, passes: [pass] });
    return { threw: null, hazard: out.stats.hazard, opacityAfter: sharedMat.opacity, colorIsNull: sharedMat.color === null };
  } catch (err) {
    return { threw: err.name + ': ' + err.message, opacityAfter: sharedMat.opacity, colorIsNull: sharedMat.color === null };
  } finally {
    feed.dispose();
    st.dispose();
  }
}

test('F-FEED-1 shared K_OPACITY null in onBeforeRender throws exact baseline Missing uniform error for 0 and non-zero start opacity, while numeric and no-op mutations match baseline', () => {
  const zeroCase = runSharedBasicObr(m => { m.opacity = null; }, 0);
  assert.equal(zeroCase.threw, 'Error: Missing uniform opacity on StaticBox');
  const halfCase = runSharedBasicObr(m => { m.opacity = null; }, 0.5);
  assert.equal(halfCase.threw, 'Error: Missing uniform opacity on StaticBox');
  const undefCase = runSharedBasicObr(m => { m.opacity = undefined; }, 0);
  assert.equal(undefCase.threw, 'Error: Missing uniform opacity on StaticBox');
  const reviewerNeighbor = runSharedBasicObr(m => { m.opacity = 0.25; }, 0.5);
  assert.equal(reviewerNeighbor.threw, null);
  assert.equal(reviewerNeighbor.hazard, true);
  assert.equal(reviewerNeighbor.opacityAfter, 0.5);
  const noopNeighbor = runSharedBasicObr(m => { m.opacity = 0; }, 0);
  assert.equal(noopNeighbor.threw, null);
  assert.equal(noopNeighbor.hazard, false);
  assert.equal(noopNeighbor.opacityAfter, 0);
});

test('F-FEED-2 shared K_TINT null color in onBeforeRender throws exact baseline Missing uniform error instead of TypeError, while RGB mutation and same-color replacement match baseline', () => {
  const nullCase = runSharedBasicObr(m => { m.color = null; }, 0.5);
  assert.equal(nullCase.threw, 'Error: Missing uniform tint on StaticBox');
  const reviewerNeighbor = runSharedBasicObr(m => { m.color.setRGB(0.9, 0.1, 0.2); }, 0.5);
  assert.equal(reviewerNeighbor.threw, null);
  assert.equal(reviewerNeighbor.hazard, true);
  assert.equal(reviewerNeighbor.colorIsNull, false);
  const sameColorNeighbor = runSharedBasicObr(m => { m.color = new THREE.Color(0.2, 0.4, 0.6); }, 0.5);
  assert.equal(sameColorNeighbor.threw, null);
  assert.equal(sameColorNeighbor.hazard, false);
});

test('F-FEED-3 topology check detects reassigned group.layers and node.children arrays, while in-place mutations and unchanged scenes behave identically to baseline', () => {
  function testLayers(mode) {
    const scene = new THREE.Scene();
    const grp = new THREE.Group();
    grp.renderOrder = 7;
    const map = new THREE.DataTexture(new Uint8Array(16), 2, 2);
    map.needsUpdate = true;
    const mesh = new THREE.Mesh(new THREE.BoxGeometry(2, 2, 2), new THREE.MeshBasicMaterial({ map, color: 0xffffff, depthWrite: false }));
    mesh.name = 'GrpChild';
    grp.add(mesh);
    scene.add(grp);
    scene.updateMatrixWorld(true);
    const st = assets(packed, () => {});
    const feed = createFeed({ layouts: packed, storage: st, scene });
    st.next();
    feed.frame({ size, passes: [pass] });
    if (mode === 'inPlace') grp.layers.set(3);
    else if (mode === 'reassignDiff') {
      const nl = new THREE.Layers();
      nl.set(3);
      grp.layers = nl;
    } else if (mode === 'reassignSame') {
      grp.layers = new THREE.Layers();
    }
    st.next();
    const out = feed.frame({ size, passes: [pass] });
    feed.dispose();
    st.dispose();
    return out.stable !== null;
  }

  function testChildren(mode) {
    const scene = new THREE.Scene();
    const grp = new THREE.Group();
    const map = new THREE.DataTexture(new Uint8Array(16), 2, 2);
    map.needsUpdate = true;
    const m1 = new THREE.Mesh(new THREE.BoxGeometry(2, 2, 2), new THREE.MeshBasicMaterial({ map, color: 0xffffff, depthWrite: false }));
    m1.name = 'C1';
    const m2 = new THREE.Mesh(new THREE.BoxGeometry(2, 2, 2), new THREE.MeshBasicMaterial({ map, color: 0xff0000, depthWrite: false }));
    m2.name = 'C2';
    grp.add(m1);
    scene.add(grp);
    scene.updateMatrixWorld(true);
    const st = assets(packed, () => {});
    const feed = createFeed({ layouts: packed, storage: st, scene });
    st.next();
    feed.frame({ size, passes: [pass] });
    if (mode === 'add') grp.add(m2);
    else if (mode === 'reassignAdd') {
      m2.parent = grp;
      grp.children = [m1, m2];
    } else if (mode === 'reassignSame') {
      grp.children = [m1];
    }
    scene.updateMatrixWorld(true);
    st.next();
    const out = feed.frame({ size, passes: [pass] });
    feed.dispose();
    st.dispose();
    return { rebuilt: out.stable !== null, records: out.stats.records };
  }

  assert.equal(testLayers('reassignDiff'), true);
  assert.equal(testLayers('inPlace'), true);
  assert.equal(testLayers('reassignSame'), false);
  assert.deepEqual(testChildren('reassignAdd'), { rebuilt: true, records: 2 });
  assert.deepEqual(testChildren('add'), { rebuilt: true, records: 2 });
  assert.deepEqual(testChildren('reassignSame'), { rebuilt: false, records: 1 });
});

test('F-FEED-4 picking.js swaps live node.layers.mask after mesh.layers reassignment, in-place set, and expanded-group reassignment', () => {
  function runCase(mode) {
    const ph = pickHistory();
    const root = new THREE.Group();
    const expanded = new THREE.Group();
    expanded.visible = true;
    const mesh = new THREE.Mesh(new THREE.BoxGeometry(1, 1, 1), new THREE.MeshBasicMaterial());
    const expMesh = new THREE.Mesh(new THREE.BoxGeometry(1, 1, 1), new THREE.MeshBasicMaterial());
    root.add(mesh);
    expanded.add(expMesh);
    root.updateMatrixWorld(true);
    expanded.updateMatrixWorld(true);
    const model = { root, expanded, targets: new Map([[mesh, () => ({ id: 1 })]]), kind: 'test' };
    ph.remember(1, model, [pass], 240);
    if (mode === 'inPlace') mesh.layers.set(5);
    else if (mode === 'reassignRoot') {
      const nl = new THREE.Layers();
      nl.set(5);
      mesh.layers = nl;
    } else if (mode === 'reassignExpanded') {
      const nl = new THREE.Layers();
      nl.set(4);
      expMesh.layers = nl;
    }
    ph.remember(2, model, [pass], 240);
    let maskDuring = null;
    const target = mode === 'reassignExpanded' ? expMesh : mesh;
    ph.point(() => { maskDuring = target.layers.mask; return null; }, 0.5, 0.5, 1, false);
    const maskAfter = target.layers.mask;
    ph.reset();
    return { maskDuring, maskAfter };
  }

  assert.deepEqual(runCase('reassignRoot'), { maskDuring: 1, maskAfter: 32 });
  assert.deepEqual(runCase('inPlace'), { maskDuring: 1, maskAfter: 32 });
  assert.deepEqual(runCase('reassignExpanded'), { maskDuring: 1, maskAfter: 16 });
});

test('F-FEED-5 picking.js preserves custom pickInputs with return-only toArray(), mutating toArray(), and Three.js Vector3', () => {
  function runCustom(mutating) {
    const ph = pickHistory();
    const vec = {
      x: 1, y: 2,
      toArray(arr, off = 0) {
        if (mutating && arr) { arr[off] = this.x; arr[off + 1] = this.y; return arr; }
        return [this.x, this.y];
      },
      fromArray(arr, off = 0) { this.x = arr[off]; this.y = arr[off + 1]; return this; },
    };
    const root = new THREE.Group();
    root.pickInputs = [vec];
    const expanded = new THREE.Group();
    expanded.visible = false;
    const model = { root, expanded, targets: new Map(), kind: 'test' };
    ph.remember(1, model, [pass], 240);
    vec.x = 99;
    vec.y = 88;
    ph.remember(2, model, [pass], 240);
    let during = null;
    ph.point(() => { during = [vec.x, vec.y]; return null; }, 0.5, 0.5, 1, false);
    const after = [vec.x, vec.y];
    ph.reset();
    return { during, after };
  }

  assert.deepEqual(runCustom(false), { during: [1, 2], after: [99, 88] });
  assert.deepEqual(runCustom(true), { during: [1, 2], after: [99, 88] });

  const ph3 = pickHistory();
  const v3 = new THREE.Vector3(3, 4, 5);
  const root3 = new THREE.Group();
  root3.pickInputs = [v3];
  const exp3 = new THREE.Group();
  exp3.visible = false;
  const m3 = { root: root3, expanded: exp3, targets: new Map(), kind: 'test' };
  ph3.remember(1, m3, [pass], 240);
  v3.set(7, 8, 9);
  ph3.remember(2, m3, [pass], 240);
  let during3 = null;
  ph3.point(() => { during3 = [v3.x, v3.y, v3.z]; return null; }, 0.5, 0.5, 1, false);
  assert.deepEqual(during3, [3, 4, 5]);
  assert.deepEqual([v3.x, v3.y, v3.z], [7, 8, 9]);
  ph3.reset();
});

test('F-FEED-6 computeFastSphere normalizes -0 translation to +0 across all axes while preserving non-zero translations', () => {
  const maps = new Map();
  const textures = { acquire(n) { if (!maps.has(n)) maps.set(n, surfaceMap(n)); return maps.get(n); } };
  const mkLabel = (_, w, h) => new THREE.Mesh(new THREE.PlaneGeometry(w, h), new THREE.MeshBasicMaterial({ color: 0xffffff, transparent: true }));
  const kit = assembly(exhibit('heat'), exhibit('heat').items[1].id, 'cinematic', true, mkLabel, textures, true);
  let sampleInst = null;
  kit.root.traverse(n => { if (n.isInstancedMesh && !sampleInst) sampleInst = n; });
  try {
    function runVec(tx, ty, tz) {
      const scene = new THREE.Scene();
      const g = sampleInst.geometry.clone();
      g.boundingSphere = new THREE.Sphere(new THREE.Vector3(0, 0, 0), 1);
      const mesh = new THREE.InstancedMesh(g, sampleInst.material, 1);
      mesh.name = sampleInst.name;
      const m = new THREE.Matrix4();
      m.elements[12] = tx;
      m.elements[13] = ty;
      m.elements[14] = tz;
      mesh.setMatrixAt(0, m);
      mesh.boundingSphere = null;
      mesh.updateMatrixWorld(true);
      scene.add(mesh);
      const st = assets(packed, () => {});
      const feed = createFeed({ layouts: packed, storage: st, scene });
      st.next();
      feed.frame({ size, passes: [pass] });
      const c = mesh.boundingSphere.center;
      const res = {
        x: c.x, y: c.y, z: c.z,
        negX: Object.is(c.x, -0), negY: Object.is(c.y, -0), negZ: Object.is(c.z, -0),
      };
      feed.dispose();
      st.dispose();
      g.dispose();
      return res;
    }
    assert.deepEqual(runVec(-0, -0, -0), { x: 0, y: 0, z: 0, negX: false, negY: false, negZ: false });
    assert.deepEqual(runVec(0, 0, 0), { x: 0, y: 0, z: 0, negX: false, negY: false, negZ: false });
    assert.deepEqual(runVec(-2.5, 4.25, -0), { x: -2.5, y: 4.25, z: 0, negX: false, negY: false, negZ: false });
  } finally {
    kit.dispose();
    for (const m of maps.values()) m.dispose();
  }
});

test('feed.mjs cold uniform null checks and mesh.layers reassignment invalidate caches cleanly', () => {
  const scene = new THREE.Scene();
  const map = new THREE.DataTexture(new Uint8Array(16), 2, 2);
  map.needsUpdate = true;
  const mat = new THREE.MeshBasicMaterial({ map, color: new THREE.Color(0.2, 0.4, 0.6), opacity: 0.5, transparent: true, depthWrite: false });
  const mesh = new THREE.Mesh(new THREE.BoxGeometry(2, 2, 2), mat);
  mesh.name = 'ColdBox';
  mesh.updateMatrixWorld(true);
  scene.add(mesh);
  const st = assets(packed, () => {});
  const feed = createFeed({ layouts: packed, storage: st, scene });
  try {
    st.next();
    feed.frame({ size, passes: [pass] });
    const nl = new THREE.Layers();
    nl.set(2);
    mesh.layers = nl;
    st.next();
    const fLayers = feed.frame({ size, passes: [pass] });
    assert.equal(fLayers.stats.patches >= 1, true);
    assert.equal(feed.built.records[0].layersObj, nl);
    mat.color = null;
    st.next();
    assert.throws(() => feed.frame({ size, passes: [pass] }), /^Error: Missing uniform tint on ColdBox$/);
    mat.color = new THREE.Color(0.2, 0.4, 0.6);
    mat.opacity = null;
    st.next();
    assert.throws(() => feed.frame({ size, passes: [pass] }), /^Error: Missing uniform opacity on ColdBox$/);
  } finally {
    feed.dispose();
    st.dispose();
  }
});
