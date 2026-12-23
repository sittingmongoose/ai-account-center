import assert from 'node:assert/strict';
import test from 'node:test';
import { Group, Mesh, Raycaster, Triangle, Vector3, Vector4 } from 'three';
import { shelterbelts } from '../hologram/worlds/farm-horizon.js';
import { prairieWind } from '../hologram/worlds/farm-wind.js';
import { wheat } from '../hologram/worlds/wheat.js';

function hillside() {
  const root = new Group(), phase = { enabled:true };
  let tick,prepare;
  wheat({ root,phase,tick(fn) { tick=fn; },prepareView(fn) { prepare=fn; } },20.8);
  const horizon = root.getObjectByName('Prairie shelterbelts');
  const land = root.getObjectByName('Prairie and wagon road');
  function place(p,anchor=p) {
    const { ridgePlane,recession } = land.material.uniforms;
    const d = ridgePlane.value.dot(new Vector3(anchor.x,anchor.z,1));
    const q = new Vector4(p.x,p.y,p.z,1).addScaledVector(recession.value,Math.max(0,d));
    return new Vector3(q.x,q.y,q.z).divideScalar(q.w);
  }
  return { root,horizon,land,phase,tick,prepare,place };
}

test('folded ridge remains between the storm crown and touchdown across the tracked eye path', () => {
  const { root,horizon,land,phase,prepare,place }=hillside();
  const { position,shape,detail }=horizon.geometry.attributes;
  const skyline=[];
  for (let i=0;i<position.count;i++) {
    if (shape.getW(i) || detail.getZ(i) || position.getZ(i)>-230 || Math.abs(position.getX(i))>55) continue;
    skyline.push(new Vector3().fromBufferAttribute(position,i));
  }
  assert.ok(skyline.length>6);
  for (const mesh of root.children) {
    assert.equal(mesh.material.uniforms.recession,land.material.uniforms.recession);
    assert.match(mesh.material.vertexShader,/void main\(\)[\s\S]*distanceShift\(/);
  }
  phase.folded=true;
  for (const scale of [.782,1.02,1.112,1.17]) {
    root.position.z=26*scale;
    root.scale.setScalar(scale);
    root.updateMatrixWorld();
    for (let i=0;i<=16;i++) {
      const t=i*Math.PI/4;
      const eye=new Vector3(62*Math.sin(t),260+35*Math.sin(t*.5),350+26*Math.sin(.75*t));
      prepare(root.worldToLocal(eye.clone()));
      const altitude=p=>Math.asin(p.applyMatrix4(root.matrixWorld).sub(eye).normalize().y);
      const crown=altitude(new Vector3(12,53,-32)), foot=altitude(new Vector3(25,0,-32));
      for (const point of skyline) {
        const ridge=altitude(place(point));
        assert.ok(ridge<crown-.026 && ridge>foot+.016);
      }
      const yard=new Vector3(33,0,-10);
      assert.deepEqual(place(yard),yard);
    }
  }
  phase.folded=false;
  prepare();
  for (const point of skyline) assert.deepEqual(place(point),point);
});

test('folded farmhouses keep one anchor per roof and buried corners through a full turn', () => {
  const { root,horizon,land,phase,prepare,place }=hillside();
  const { position,detail,root:anchor }=horizon.geometry.attributes;
  const field=new Mesh(land.geometry.clone(),land.material);
  const ray=new Raycaster(new Vector3(),new Vector3(0,-1,0));
  const corners=[], houses=new Set();
  for (let i=0;i<position.count;i++) {
    if (detail.getZ(i)<3) continue;
    const base=new Vector3().fromBufferAttribute(anchor,i);
    houses.add(base.toArray().join(','));
    if (detail.getY(i)>=0) continue;
    const p=new Vector3().fromBufferAttribute(position,i);
    p.y-=4*base.y;
    corners.push([p,base]);
  }
  assert.equal(houses.size,12);
  assert.ok(corners.length>=96);
  phase.folded=true;
  for (let j=0;j<16;j++) {
    root.rotation.y=j*Math.PI/8;
    root.updateMatrixWorld();
    prepare();
    const vertices=field.geometry.attributes.position;
    for (let i=0;i<vertices.count;i++) {
      const p=place(new Vector3().fromBufferAttribute(land.geometry.attributes.position,i));
      vertices.setXYZ(i,p.x,p.y,p.z);
    }
    for (const [point,base] of corners) {
      const p=place(point,base);
      ray.ray.origin.set(p.x,30,p.z);
      assert.ok(ray.intersectObject(field)[0].point.y>p.y);
    }
  }
});

test('the full ridge is stitched around the four corners with only its inner and outer edges open', () => {
  const { geometry } = shelterbelts({},(x,z) => 9+3*Math.sin(.1*x+.14*z));
  const { position,shape,detail,normal } = geometry.attributes;
  const edges = new Map(), rings = new Set();
  const depth = i => Math.max(Math.abs(position.getX(i)),Math.abs(position.getZ(i)));
  for (let i=0; i<geometry.index.count; i+=3) {
    const [a,b,c] = geometry.index.array.subarray(i,i+3);
    if (shape.getW(a)!==0 || detail.getZ(a)!==0) continue;
    for (const [u,v] of [[a,b],[b,c],[c,a]]) {
      assert.ok(normal.getY(u)>0);
      rings.add(depth(u));
      const key = [Math.min(u,v),Math.max(u,v)].join(',');
      edges.set(key,(edges.get(key) ?? 0)+1);
    }
  }
  assert.ok(rings.size>=4);
  const inner=Math.min(...rings), outer=Math.max(...rings);
  const boundary = new Map();
  for (const [edge,count] of edges) {
    if (count===2) continue;
    assert.equal(count,1);
    const [a,b]=edge.split(',').map(Number);
    assert.equal(depth(a),depth(b));
    assert.ok(depth(a)===inner || depth(a)===outer);
    boundary.set(depth(a),(boundary.get(depth(a)) ?? 0)+1);
  }
  assert.ok(boundary.get(inner)>100 && boundary.get(outer)>100);
});

test('rooted groves and all foundation corners land on the actual triangulated field or ridge', () => {
  const { horizon,land } = hillside();
  const { position,shape,detail,root } = horizon.geometry.attributes;
  const surfaces = [land,horizon].map(m => new Mesh(m.geometry,m.material));
  const ray = new Raycaster(new Vector3(),new Vector3(0,-1,0));
  function burial(p) {
    ray.ray.origin.set(p.x,60,p.z);
    const hit = ray.intersectObjects(surfaces).find(({ object,face }) =>
      object===surfaces[0] || (shape.getW(face.a)===0 && detail.getZ(face.a)===0));
    assert.ok(hit);
    return hit.point.y-p.y;
  }
  const roots = new Set();
  let foundations=0, high=0;
  for (let i=0; i<position.count; i++) {
    if (shape.getW(i)===0) {
      if (detail.getZ(i)===3 && detail.getY(i)<0) {
        assert.ok(burial(new Vector3().fromBufferAttribute(position,i))>.18);
        foundations++;
      }
      continue;
    }
    const p=new Vector3().fromBufferAttribute(root,i);
    const key=p.toArray().join(',');
    if (roots.has(key)) continue;
    roots.add(key);
    if (Math.max(Math.abs(p.x),Math.abs(p.z))>225) high++;
    assert.ok(Math.abs(burial(p)-.27)<.001);
  }
  assert.ok(roots.size>750 && high>160 && foundations>=96);
});

test('crowns grow in three dimensions at different scales with forks, tall leaders and understory', () => {
  const { geometry } = shelterbelts({},() => 0);
  const { position,shape,detail,root } = geometry.attributes;
  const trees=new Map();
  for (let i=0; i<position.count; i++) {
    if (!shape.getW(i) || detail.getX(i)!==-1 || detail.getY(i)!==0) continue;
    const p=new Vector3().fromBufferAttribute(root,i);
    const key=p.toArray().join(',');
    if (!trees.has(key)) trees.set(key,{
      kind:detail.getZ(i), depth:Math.max(Math.abs(p.x),Math.abs(p.z)),
      limbs:0, layers:new Set(), radius:0,
    });
    const tree=trees.get(key);
    if (shape.getW(i)<0) tree.limbs++;
    else {
      assert.ok(shape.getX(i)>0 && shape.getY(i)>0 && shape.getZ(i)>0);
      tree.layers.add(position.getZ(i));
      tree.radius=Math.max(tree.radius,shape.getX(i));
    }
  }
  for (const kind of [0,1,2]) {
    const plants=Array.from(trees.values()).filter(t => t.kind===kind);
    const meanRadius = group => group.reduce((r,t) => r+t.radius,0)/group.length;
    assert.ok(plants.length>60);
    assert.ok(meanRadius(plants.filter(t => t.depth<90))>1.3*meanRadius(plants.filter(t => t.depth>220)));
    for (const tree of plants) {
      if (kind!==0) assert.ok(tree.layers.size>=3 && tree.limbs>=1);
      if (kind===1 && tree.depth<90) assert.ok(tree.limbs>=4);
    }
  }
});

test('level eaves and centered gable peaks meet both roof planes on uneven ground', () => {
  const { horizon }=hillside();
  const g=horizon.geometry, { position,shape,detail }=g.attributes;
  const mesh=new Mesh(g,horizon.material);
  const ray=new Raycaster(new Vector3(),new Vector3(0,-1,0));
  let peaks=0;
  for (let i=0; i<position.count; i++) {
    if (detail.getZ(i)!==3 || shape.getX(i)<0 || detail.getY(i)<1.5) continue;
    const [a,peak,b]=[i-1,i,i+1].map(j => new Vector3().fromBufferAttribute(position,j));
    assert.equal(a.y,b.y);
    assert.ok(peak.y>a.y+1);
    assert.ok(Math.hypot(a.x+b.x-2*peak.x,a.z+b.z-2*peak.z)<.0001);
    for (const edge of [a,b]) {
      ray.ray.origin.set(edge.x,30,edge.z);
      const tile=ray.intersectObject(mesh).find(hit => detail.getZ(hit.face.a)===4);
      assert.ok(tile && Math.abs(tile.point.y-edge.y)<.0001);
    }
    peaks++;
  }
  assert.equal(peaks,24);
});

test('one deterministic indexed draw follows the field clock and freezes on replay', t => {
  const { horizon,land,tick,phase }=hillside();
  const g=horizon.geometry, replay=hillside().horizon.geometry;
  t.diagnostic(g.index.count/3+' triangles and '+g.attributes.position.count+' vertices');
  assert.ok(g.index.count/3<6000 && g.index.array instanceof Uint16Array);
  assert.deepEqual(g.index.array,replay.index.array);
  for (const [key,attr] of Object.entries(g.attributes)) {
    assert.ok(attr.array.every(Number.isFinite));
    assert.deepEqual(attr.array,replay.attributes[key].array);
  }
  const tri = new Triangle();
  for (let j=0; j<g.index.count; j+=3) {
    tri.setFromAttributeAndIndices(g.attributes.position,...g.index.array.subarray(j,j+3));
    assert.ok(tri.getArea()>0);
  }
  assert.ok(horizon.material.vertexShader.includes(prairieWind));
  assert.equal(horizon.material.uniforms.seconds,land.material.uniforms.seconds);
  for (const [enabled,time] of [[true,11.1],[false,23.8],[true,11.1]]) {
    phase.enabled=enabled;
    tick(time);
    assert.equal(horizon.material.uniforms.seconds.value,enabled ? time : 0);
  }
});

test('the near windbreak frames an opening with staggered elm and cypress silhouettes', () => {
  const { root,shape,detail } = hillside().horizon.geometry.attributes;
  const trunks = new Map();
  for (let i=0; i<root.count; i++) {
    const x=root.getX(i), z=root.getZ(i);
    if (shape.getW(i)>=0 || Math.abs(x)>22 || z<49 || z>64) continue;
    trunks.set(x,{x,z,kind:detail.getZ(i)});
  }
  const near = [...trunks.values()];
  assert.ok(near.every(tree => Math.abs(tree.x)>8));
  assert.ok(near.some(tree => tree.x>8) && near.some(tree => tree.x< -8));
  assert.deepEqual(new Set(near.map(tree => tree.kind)),new Set([1,2]));
  const depths = near.map(tree => tree.z);
  assert.ok(Math.max(...depths)-Math.min(...depths)>5);
});
