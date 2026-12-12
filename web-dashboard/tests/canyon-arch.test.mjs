import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { sandstone } from '../hologram/worlds/canyon-cliffs.js';

function cliffs(t) {
  let state = 731;
  const draw = ()=>(state=Math.imul(1664525,state)+1013904223>>>0)/4294967296;
  for (let i=0;i<256*256;i++) draw();
  const mesh = new THREE.Mesh(sandstone(draw),new THREE.MeshBasicMaterial());
  t.after(()=>{
    mesh.geometry.dispose();
    mesh.material.dispose();
  });
  return mesh;
}

for (const [name,r,yaw,pitch,x,y,z] of [
  ['survey',154,.22,.36,0,16,0],
  ['close-up',154/1.519,.27,.177,-8,17/1.519,6],
]) {
  test(name+' frames the arch window and an open valley between the distant fins',t=>{
    const mesh = cliffs(t);
    const eye = new THREE.Vector3(x+r*Math.cos(pitch)*Math.sin(yaw),y+r*Math.sin(pitch),z+r*Math.cos(pitch)*Math.cos(yaw));
    function hit(x,y,z,extra=Infinity) {
      const target = new THREE.Vector3(x,y,z);
      const far = target.distanceTo(eye)+extra;
      const ray = new THREE.Raycaster(eye,target.sub(eye).normalize(),0,far);
      return ray.intersectObject(mesh)[0];
    }
    const arch = (u,h)=>hit(-61+.866*u,h,-66-.5*u,9);
    for (let u=-7;u<=7;u++) {
      for (const h of [7,8,9,10]) assert.equal(arch(u,h),undefined);
      assert.ok(arch(u,14));
    }
    for (const u of [-13,13]) assert.ok(arch(u,7));
    for (let u=-44;u<=12;u+=2) assert.equal(hit(u,10,-118),undefined);
    for (const u of [-58,30]) assert.ok(hit(u,13,-118));
  });
}

test('the cliff skin has no open edges above ground, collapsed facets or missing normals',t=>{
  const {geometry} = cliffs(t);
  const {position,normal,shade} = geometry.attributes;
  const indices = geometry.index.array;
  assert.ok(indices.length/3<=8750);
  const edges = new Map();
  const vertices = Array.from({length:position.count},(_,i)=>{
    assert.ok(shade.getX(i)>0);
    assert.ok(new THREE.Vector3().fromBufferAttribute(normal,i).length()>.99);
    return new THREE.Vector3().fromBufferAttribute(position,i);
  });
  for (let i=0;i<indices.length;i+=3) {
    const a = indices[i], b = indices[i+1], c = indices[i+2];
    assert.ok(new THREE.Triangle(vertices[a],vertices[b],vertices[c]).getArea()>.001);
    for (const [u,v] of [[a,b],[b,c],[c,a]]) {
      if (vertices[u].y<0 && vertices[v].y<0) continue;
      const key = u*vertices.length+v;
      assert.equal(edges.has(key),false);
      edges.set(key,v*vertices.length+u);
    }
  }
  for (const reverse of edges.values()) assert.ok(edges.has(reverse));
});
