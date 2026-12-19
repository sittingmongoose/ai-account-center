import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { coastLight } from '../hologram/worlds/coast-light.js';
import { glass, prism } from '../hologram/worlds/hour-crystal.js';
import { hourGlass } from '../hologram/worlds/hour-glass.js';

test('The crystal is one closed, outward-facing cut solid within the hourly triangle budget',()=>{
  const shape = prism();
  shape.computeBoundingBox();
  assert.deepEqual(shape.boundingBox.min.toArray(),[-.5,0,-.5]);
  assert.deepEqual(shape.boundingBox.max.toArray(),[.5,1,.5]);
  assert.equal(shape.groups.length,0);
  const {position,normal} = shape.attributes;
  const count = shape.index?.count ?? position.count;
  assert.ok(count/3<=180);
  const edges = new Map();
  const center = new THREE.Vector3(0,.5,0);
  let bevels = 0, corners = 0, capArea = 0;
  for (let i=0; i<count; i+=3) {
    const indices = [i,i+1,i+2].map(j=>shape.index?.getX(j) ?? j);
    const points = indices.map(j=>new THREE.Vector3().fromBufferAttribute(position,j));
    const face = new THREE.Triangle(...points);
    const n = face.getNormal(new THREE.Vector3());
    assert.ok(n.dot(points[0].clone().sub(center))>0);
    for (const j of indices) assert.ok(n.distanceTo(new THREE.Vector3().fromBufferAttribute(normal,j))<1e-5);
    if (Math.abs(n.y)>.001 && Math.abs(n.y)<.999) bevels++;
    if (n.y===0 && Math.abs(n.x*n.z)>.1) corners++;
    if (n.y>.999) capArea += face.getArea();
    for (let j=0; j<3; j++) {
      const key = [points[j],points[(j+1)%3]].map(v=>v.toArray().join(',')).join('/');
      assert.ok(!edges.has(key));
      edges.set(key,true);
    }
  }
  for (const key of edges.keys()) assert.ok(edges.has(key.split('/').reverse().join('/')));
  assert.ok(bevels>0 && corners>0 && capArea>.85 && capArea<1);
});

test('Picking hits the exact measured top for rotated zero, unavailable, small and full prisms',()=>{
  for (const [mode,width,depth,span] of [['dial',2.6,2,5.4],['day',1.7,1.7,10],['map',2.49,2.17,.26],['city',2.24,1.91,12.5]]) {
    const shape = prism();
    const values = [[0,1,0,0],[-1,0,0,0],[.001,0,1,0],[.375,0,2,1],[1,0,0,0]];
    const reading = new THREE.InstancedBufferAttribute(new Float32Array(values.flat()),4);
    shape.setAttribute('reading',reading);
    const field = new THREE.InstancedMesh(shape,glass({style:'cinematic'},mode,{}),values.length);
    for (const [i,[ratio]] of values.entries()) {
      const height = .21+Math.max(0,ratio)*span;
      const matrix = new THREE.Matrix4().makeRotationY(i*.54).scale(new THREE.Vector3(width,height,depth));
      field.setMatrixAt(i,matrix.setPosition(5*i,1.8,3));
    }
    for (const [i,[ratio]] of values.entries()) {
      const ray = new THREE.Raycaster(new THREE.Vector3(5*i+.17,25,3.08),new THREE.Vector3(0,-1,0));
      const [hit] = ray.intersectObject(field);
      assert.equal(hit.instanceId,i);
      assert.ok(Math.abs(hit.point.y-(1.8+.21+Math.max(0,ratio)*span))<1e-5);
      assert.equal(reading.getY(hit.instanceId),Number(i===0));
    }
  }
});

test('Sorting the dial and selecting zero keeps the reading, status and picked hour together',()=>{
  const samples = [
    [0,'available',[0,0,0]], [null,'unavailable',[-1,0,0]], [2,'projected',[.125,1,0]],
    [4,'partial',[.25,2,0]], [8,'cached',[.5,0,1]], [12,'available',[.75,0,0]],
  ];
  const items = samples.map(([value,state],col)=>({id:String(col),col,row:2,value,state}));
  let animate, pick;
  const kit = {
    root:new THREE.Group(), phase:{}, exhibit:{heatView:'dial',items,max:16},
    animate(fn){animate=fn;}, pick(mesh,fn){pick=fn;},
  };
  const {field,update,sort} = hourGlass(kit,{litStone:{value:new THREE.Vector2()}},items[4]);
  const {reading} = field.geometry.attributes;
  const version = field.material.version;
  animate(1);
  for (const col of [4,1,0]) {
    update(items[col]);
    sort(new THREE.Vector3(col===1?-50:50,40,15));
    const order=items.map((_,i)=>pick({instanceId:i}).col);
    assert.deepEqual(order,col===1 ? [5,4,3,2,1,0] : [0,1,2,3,4,5]);
    assert.equal(field.count,items.length);
    assert.equal(field.material.version,version);
    for (let i=0; i<field.count; i++) {
      const item = pick({instanceId:i});
      const [ratio,state,cached] = samples[item.col][2];
      const data = new THREE.Vector4().fromBufferAttribute(reading,i);
      assert.deepEqual(data.toArray(),[ratio,Number(item.col===col),state,cached]);
    }
  }
});

test('A stable hour order skips uploads, while a permutation refreshes the culling bounds',()=>{
  const items=Array.from({length:24},(_,col)=>({col,id:String(col),row:0,value:col+1}));
  let animate;
  const kit={
    root:new THREE.Group(),phase:{},exhibit:{heatView:'dial',items},
    animate(fn){animate=fn;},pick(){},
  };
  const {field,sort}=hourGlass(kit,{litStone:{value:new THREE.Vector2()}},items[0]);
  animate(1);
  sort({x:1,z:111});
  field.computeBoundingSphere();
  field.computeBoundingBox();
  const {instanceMatrix,boundingSphere,boundingBox}=field;
  const version=instanceMatrix.version;
  sort({x:4,z:111});
  assert.equal(instanceMatrix.version,version);
  assert.equal(field.boundingSphere,boundingSphere);
  assert.equal(field.boundingBox,boundingBox);
  sort({x:-90,z:15});
  assert.equal(instanceMatrix.version,version+1);
  assert.equal(field.boundingSphere,null);
  assert.equal(field.boundingBox,null);
  field.computeBoundingSphere();
  assert.ok(!field.boundingSphere.equals(boundingSphere));
  field.geometry.dispose();
  field.material.dispose();
  field.dispose();
});

test('All finishes and views share the coast clock and daylight without new textures or shader rebuilds',()=>{
  const kit = {phase:{time:{value:0}},prepareView(){},tick(){}};
  const coast = coastLight(kit,0);
  const materials = [];
  for (const [finish,style] of ['cinematic','sculpted','mechanical','holographic'].entries()) {
    for (const mode of ['dial','day','map','city']) {
      const material = glass({...kit,style},mode,coast.light);
      assert.equal(material.uniforms,coast.light);
      assert.equal(material.side,THREE.FrontSide);
      assert.equal(material.transparent,true);
      assert.equal(material.depthWrite,false);
      assert.deepEqual(material.defines,{FINISH:finish,WEEK_MAP:Number(mode==='map')});
      assert.equal(material.uniforms.daylight.value,0);
      materials.push([material,material.version]);
    }
  }
  coast.set(12);
  coast.advance(1000);
  kit.phase.time.value = 9;
  for (const [material,version] of materials) {
    assert.equal(material.uniforms.daylight.value,1);
    assert.equal(material.uniforms.seconds.value,9);
    assert.equal(material.version,version);
  }
});
