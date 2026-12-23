import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { avenue, streetscape } from '../hologram/worlds/boulevard-art.js';

function crowns(t) {
  const root = new THREE.Group(), time = { value:0 };
  let animate;
  avenue({root,phase:{time},animate:fn => animate = fn});
  assert.equal(root.children.length,1);
  const [mesh] = root.children;
  const {geometry,material} = mesh;
  let disposed = false;
  material.uniforms.leaves.value.addEventListener('dispose',() => disposed = true);
  t.after(() => {
    geometry.dispose();
    material.dispose();
    assert.equal(disposed,true);
  });
  return {mesh,geometry,material,animate,time};
}

test('Curved foliage uses one depth-writing draw within the mobile budget and follows the street reveal',t => {
  const {mesh,geometry,material,time,animate} = crowns(t);
  assert.ok(geometry.isInstancedBufferGeometry);
  assert.ok(geometry.index.count/3*geometry.instanceCount <= 26000);
  assert.ok(geometry.attributes.position.array.some((v,i) => i%3 === 2 && v !== 0));
  for (const attr of Object.values(geometry.attributes)) {
    assert.ok(attr.array.every(Number.isFinite));
    if (attr.isInstancedBufferAttribute) assert.equal(attr.count,geometry.instanceCount);
  }
  assert.equal(mesh.userData.light,true);
  const hits = [];
  mesh.raycast({},hits);
  assert.deepEqual(hits,[]);
  assert.ok(material.depthWrite && !material.transparent && material.forceSinglePass);
  assert.equal(material.uniforms.clock,time);
  const map = material.uniforms.leaves.value;
  assert.ok(map.generateMipmaps);
  const alpha = map.image.data.filter((_,i) => i%4 === 3);
  const coverage = alpha.filter(v => v > 0).length/alpha.length;
  assert.ok(coverage > .32 && coverage < .65);
  animate(0);
  assert.equal(mesh.visible,false);
  for (const time of [.35,1]) {
    animate(time);
    assert.ok(mesh.visible);
    assert.equal(mesh.scale.y,time);
  }
});

test('Every spray grows from a branch tip and receives light from a real lantern',t => {
  const {geometry} = crowns(t);
  const {basePoint,span,across,lamp} = geometry.attributes;
  const wood = [], lamps = [];
  streetscape((id,kind,color,points) => {
    if (kind === 0 && points[0][1] > 1) wood.push(...points);
  },() => {},() => {},lamps);
  const tips = new Set();
  for (let i = 0; i < basePoint.count; i++) {
    const base = new THREE.Vector3().fromBufferAttribute(basePoint,i);
    const axis = new THREE.Vector3().fromBufferAttribute(span,i);
    const side = new THREE.Vector3().fromBufferAttribute(across,i);
    const light = new THREE.Vector3().fromBufferAttribute(lamp,i);
    assert.ok(lamps.some(({x,y,z}) => light.distanceToSquared({x,y,z}) < 1e-9));
    assert.ok(base.y-axis.length() > 1.8);
    assert.ok(Math.abs(axis.dot(side)) < .00001);
    assert.ok(axis.length() > .4 && side.length() > .4);
    const key = base.toArray().join(',');
    if (tips.has(key)) continue;
    tips.add(key);
    assert.ok(wood.some(([x,y,z]) => base.distanceToSquared({x,y,z}) < .02**2));
  }
  assert.ok(tips.size >= 16*30);
});

test('Each lantern has lit panes, a suspended iron crown, and a matching halo above clear lanes',() => {
  const lamps = [], halos = [], panes = [], iron = [];
  const solid = (id,kind,color,points) => {
    if (kind === 3) panes.push(...points);
    if (kind === 1) iron.push(...points);
    for (const [x,y,z] of points) {
      if (y < .03 || y > 2) continue;
      assert.ok(Math.abs(x-31.5) > 3 && Math.abs(z-11) > 3);
      if (Math.abs(z-11) < 3.6) {
        for (const crossing of [-12,26,37]) assert.ok(Math.abs(x-crossing) > .9);
      }
    }
  };
  streetscape(solid,(id,kind,color,points) => {
    if (kind === 5) halos.push(points[0]);
  },() => {},lamps);
  assert.equal(lamps.length,20);
  assert.deepEqual(halos,lamps.map(({x,y,z}) => [x,y,z]));
  for (const {x,y,z} of lamps) {
    const nearby = ([u,v,w]) => Math.hypot(x-u,z-w) < .32;
    const glass = panes.filter(nearby);
    assert.ok(glass.some(p => p[1] > y) && glass.some(p => p[1] < y));
    assert.ok(iron.some(p => nearby(p) && p[1] > y+.55));
  }
});

test('The street crowns skip an empty pane and return for the mirror and the next pane', t=>{
  const {mesh,geometry,animate}=crowns(t);
  animate(1);
  const {basePoint,span,across}=geometry.attributes;
  const box=new THREE.Box3().setFromBufferAttribute(basePoint).expandByScalar(1.5);
  const p=new THREE.Vector3(),up=new THREE.Vector3(),side=new THREE.Vector3();
  for(let i=0;i<basePoint.count;i++){
    p.fromBufferAttribute(basePoint,i);
    up.fromBufferAttribute(span,i);
    side.fromBufferAttribute(across,i);
    for(const sign of [-1,1]){
      const extent=p.clone().add(up).addScaledVector(side,sign*.5);
      assert.ok(box.containsPoint(extent));
    }
  }
  const center=box.getCenter(new THREE.Vector3());
  mesh.rotation.y=.84;
  mesh.position.set(3,5,0);
  mesh.updateMatrixWorld(true);
  center.applyMatrix4(mesh.matrixWorld);
  const camera=new THREE.PerspectiveCamera(70,1,.1,500);
  const render=(y,away)=>{
    camera.position.copy(center).add(new THREE.Vector3(0,y,15));
    camera.lookAt(away?camera.position.clone().multiplyScalar(2):center);
    camera.updateMatrixWorld(true);
    mesh.onBeforeRender(null,null,camera,geometry);
    return geometry.drawRange.count;
  };
  for(const y of [90,-90,90]){
    assert.equal(render(y,true),0);
    assert.equal(render(y,false),geometry.index.count);
  }
});
