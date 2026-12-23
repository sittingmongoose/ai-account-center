import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { alpine } from '../hologram/worlds/alpine.js';
import { createProjection, fitScale } from '../hologram/projection.js';
import { manipulate, poseModel } from '../hologram/choreography.js';

const crest = -16+.33*22;
const height = value => .6+.314*value;

function range(items) {
  const root = new THREE.Group(), picks = new Map(), frames = [], views = [];
  alpine({
    root, style:'cinematic', exhibit:{ items, max:100, unit:'%' },
    phase:{ time:{ value:0 }, enabled:true }, color:()=>'#39b8ee',
    pick:(mesh,item)=>picks.set(mesh,item), animate:fn=>frames.push(fn), prepareView:fn=>views.push(fn),
  });
  const frame = t=>frames.forEach(fn=>fn(t));
  const orient = eye=>views.forEach(fn=>fn(root.worldToLocal(eye.clone())));
  const pick = hit=>picks.get(hit.object)(hit);
  frame(1);
  const ice = root.getObjectByName('Alpine ridge'), trace = root.getObjectByName('Summit trace');
  return { root, frame, orient, pick, ice, trace };
}

test('step faces close into a shared slope and both snow margins taper to an irregular ground edge',()=>{
  const items = Array.from({length:43},(_,i)=>({ at:i,end:i+1,id:i,value:i%2 ? 100 : 12 }));
  const { ice,trace } = range(items);
  const { position,geology,normal } = ice.geometry.attributes;
  const { index } = ice.geometry;
  const front = [], rear = [];
  let shadows = 0;
  for (let k=0;k<position.count;k++) {
    const y = position.getY(k), z = position.getZ(k);
    const d = geology.getX(k);
    assert.ok(y >= 0 && y <= 32);
    if (d === 1) {
      assert.equal(y,0);
      (z > crest ? front : rear).push(z);
    }
    if (geology.getZ(k) > .5 && y > .1) shadows++;
  }
  assert.ok(shadows > 0);
  assert.ok(Math.max(...front)-Math.min(...front)>3);
  assert.ok(Math.max(...rear)-Math.min(...rear)>1.5);
  assert.ok(normal.array.every(Number.isFinite));
  for (let i=0;i<index.count;i+=3) {
    const a = index.getX(i), b = index.getX(i+1), c = index.getX(i+2);
    if (position.getX(a) === position.getX(b) && position.getX(a) === position.getX(c)) {
      assert.ok(Math.max(geology.getX(a),geology.getX(b),geology.getX(c)) < .3);
    }
  }
  assert.ok((index.count+trace.geometry.index.count)/3 < 55000);
  assert.equal(ice.material.transparent,true);
  assert.equal(ice.material.depthWrite,true);
  assert.ok(trace.renderOrder > ice.renderOrder);
});

test('dense readings keep their exact endpoints, projection flags, and breaks through the ice',()=>{
  const items = Array.from({length:4096},(_,i)=>({
    id:i,at:i,value:i===2200 ? null : i%101,state:i>3500 ? 'projected' : 'measured',
  }));
  const { ice,trace,pick } = range(items);
  const { position,mark } = trace.geometry.attributes;
  const seen = new Set();
  for (let k=0;k<mark.count;k+=4) {
    if (mark.getX(k)) continue;
    for (const endpoint of [k,k+2]) {
      const x = (position.getX(endpoint)+position.getX(endpoint+1))/2;
      const t = Math.round((x+35)*4095/35)/2;
      assert.ok(t <= 2199 || t >= 2201);
      const a = items[Math.floor(t)], b = items[Math.ceil(t)];
      const y = height((a.value+b.value)/2);
      assert.ok(Math.abs(mark.getZ(endpoint)-y) < .00001);
      if (endpoint === k) assert.equal(mark.getY(k),+(t>=3500));
      if (a === b) seen.add(t);
    }
  }
  assert.equal(seen.size,items.length-1);
  for (const t of [30.2,2199.6,2200,2200.4,3500.8,4094.7]) {
    const origin = new THREE.Vector3(70*(t/4095-.5),40,crest);
    const hits = new THREE.Raycaster(origin,new THREE.Vector3(0,-1,0)).intersectObject(ice);
    if (t===2199.6 || t===2200.4) assert.equal(hits.length,0);
    else assert.equal(pick(hits[0]),items[Math.round(t)]);
  }
  assert.ok((ice.geometry.index.count+trace.geometry.index.count)/3 < 140000);
});

test('sample centers remain the pick target through a full folded rotation on both panels',()=>{
  const items = [9,52,97,31,71].map((value,i)=>({id:i,at:i,end:i+1,value}));
  const { root,frame,orient,pick,trace } = range(items);
  const world = new THREE.Group(), projection = createProjection();
  const config = {mode:'duo',angle:105,hinge:.5};
  const eye = new THREE.Vector3(-47,260,350);
  const scale = fitScale(config);
  const passes = projection.update({config,eye,width:800,height:1000,bufferWidth:1600,bufferHeight:2000});
  const rig = {root,frame,kind:'ribbon',phase:{sweep:{}}};
  world.add(root);
  world.scale.setScalar(scale);
  poseModel(rig,1,1,false);
  const panels = new Set();
  for (let i=0;i<12;i++) {
    manipulate(rig,Math.PI*i/6,0,0,true);
    world.updateMatrixWorld(true);
    orient(eye);
    for (const item of items) {
      const point = root.localToWorld(new THREE.Vector3(14*(item.at-2),height(item.value),crest));
      const pass = passes[point.y*eye.z >= point.z*eye.y ? 0 : 1];
      panels.add(pass);
      const {x,y} = point.project(pass.camera);
      const hit = projection.pick(400*(1+x),1000-pass.y/2-(1+y)*pass.height/4,[world]);
      assert.equal(hit?.object.name,trace.name);
      assert.equal(pick(hit),item);
    }
  }
  assert.equal(panels.size,2);
});

test('Fast indexed normals and crest bounds match the full mesh and settled replays leave its buffer untouched',()=>{
  const items = Array.from({length:80},(_,i)=>({
    at:i,end:i+1,id:i,value:i===43 ? null : i%2 ? 96 : 4,
  }));
  const {ice,frame,trace} = range(items);
  const {geometry} = ice;
  const {position,normal} = geometry.attributes;
  const reference = geometry.clone();
  reference.computeVertexNormals();
  assert.deepEqual(normal.array,reference.attributes.normal.array);
  const point = new THREE.Vector3();
  const version = position.version;
  frame(1);
  assert.equal(position.version,version);
  for (const t of [.5,0,.24,1]) {
    frame(t);
    for (let i=0;i<position.count;i++) {
      point.fromBufferAttribute(position,i);
      assert.ok(geometry.boundingBox.containsPoint(point));
      assert.ok(geometry.boundingSphere.containsPoint(point));
    }
  }
  assert.ok(position.version>version);
  const {mark,riser} = trace.geometry.attributes;
  let jumps = 0;
  for (let i=0;i<mark.count;i+=4) {
    const vertical = mark.getZ(i)!==mark.getZ(i+2);
    assert.equal(riser.getX(i),Number(vertical));
    if (vertical) jumps++;
  }
  assert.equal(jumps,77);
});
