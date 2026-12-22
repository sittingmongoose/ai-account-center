import test from 'node:test';
import assert from 'node:assert/strict';
import { inflateRawSync } from 'node:zlib';
import { createHash } from 'node:crypto';
import * as THREE from 'three';
import { bakeScenery } from '../../scripts/hologram/metal/scenery.mjs';
import { installScenery } from '../../ios-app/Renderer/scenery.js';
import { scenery, scenerySource, imprint } from '../hologram/worlds/scenery.js';
import { assembly } from '../hologram/stage.js';
import { exhibit } from './browser/optics/samples.js';

function load(archive) {
  installScenery(archive.directory,(start,size,packed)=>{
    const contents=archive.bytes.subarray(start,start+(packed || size));
    return new Uint8Array(packed ? inflateRawSync(contents) : contents);
  });
}

test('the app build refuses to bake chart-dependent content or a mutable draw into the landscape',()=>{
  for (const offset of [0,3]) assert.throws(()=>bakeScenery(()=>{
    for(const value of [0,1]) {
      const {pixels,ready}=imprint('shadow',2,2);
      assert.equal(ready,false);
      pixels[offset]=value;
    }
  }),/changes with chart/);
  assert.throws(()=>bakeScenery(()=>scenery('morph',()=>new THREE.InstancedBufferGeometry())),/Only static/);
  assert.equal(scenery('test',()=>47),47);
});

test('read-only geometry and maps use independent, aligned copies and reject incomplete resources',t=>{
  t.after(()=>scenerySource(undefined));
  const skip=()=>assert.fail('Unexpected geometry build');
  const archive=bakeScenery(()=>{
    const source=new THREE.BufferGeometry();
    source.setAttribute('position',new THREE.Float32BufferAttribute([1.125,-1,2,0,1,0,0,0,0],3));
    source.setAttribute('tone',new THREE.Uint8BufferAttribute([0,127,255],1,true));
    source.setAttribute('side',new THREE.Int8BufferAttribute([7,2,-88],1));
    source.setIndex([0,1,2]);
    source.addGroup(0,3,2);
    source.setDrawRange(0,3);
    scenery('mesh',()=>source);
    const span=new THREE.BufferGeometry();
    span.setAttribute('flag',new THREE.Uint8BufferAttribute([5],1));
    span.setAttribute('exact',new THREE.BufferAttribute(Float64Array.of(1/3,-(2**-40),1e300),1));
    scenery('span',()=>span);
    scenery('extent',()=>Float64Array.of(Math.PI,-0.1,2**53+2));
    const {pixels}=imprint('sun',3,3);
    pixels[3]=97;
  });
  load(archive);
  const g=scenery('mesh',skip);
  const bounds=g.boundingBox?.clone(), sphere=g.boundingSphere?.clone();
  assert.ok(bounds && sphere);
  g.computeBoundingBox();
  g.computeBoundingSphere();
  assert.deepEqual(bounds,g.boundingBox);
  assert.deepEqual(sphere,g.boundingSphere);
  assert.equal(g.attributes.tone.normalized,true);
  assert.equal(g.attributes.side.getX(2),-88);
  assert.equal(g.attributes.position.getX(0),1.125);
  assert.deepEqual(g.index.array,Uint16Array.of(0,1,2));
  assert.deepEqual(g.groups,[{start:0,count:3,materialIndex:2}]);
  assert.deepEqual(g.drawRange,{start:0,count:3});
  const span=scenery('span',skip);
  assert.equal(span.attributes.flag.getX(0),5);
  assert.deepEqual(span.attributes.exact.array,Float64Array.of(1/3,-(2**-40),1e300));
  assert.equal(span.attributes.exact.array.byteOffset%8,0);
  assert.deepEqual(scenery('extent',skip),Float64Array.of(Math.PI,-0.1,2**53+2));
  g.attributes.side.setX(2,77);
  assert.equal(scenery('mesh',skip).attributes.side.getX(2),-88);
  const {pixels,ready}=imprint('sun',3,3);
  assert.ok(ready);
  assert.equal(pixels[3],97);
  assert.throws(()=>imprint('sun',9,4),/map size/);
  assert.throws(()=>scenery('other',skip),/Missing scenery/);
  installScenery(archive.directory,()=>null);
  assert.throws(()=>scenery('mesh',skip),/Incomplete/);
});

test('native culling keeps hand-expanded bounds independent of the static vertex envelope',t=>{
  t.after(()=>scenerySource(undefined));
  const source=new THREE.BufferGeometry();
  source.setAttribute('position',new THREE.Float32BufferAttribute([0,0,0,1,1,1,2,2,2],3));
  source.boundingSphere=new THREE.Sphere(new THREE.Vector3(2,21,-4),48);
  source.boundingBox=new THREE.Box3(new THREE.Vector3(-4,-8,-2),new THREE.Vector3(5,66,10));
  const archive=bakeScenery(()=>scenery('wind',()=>source));
  load(archive);
  const first=scenery('wind'),second=scenery('wind');
  first.boundingSphere.center.y=0;
  first.boundingBox.max.y=0;
  assert.deepEqual(second.boundingSphere,source.boundingSphere);
  assert.deepEqual(second.boundingBox,source.boundingBox);
  source.boundingSphere.radius=Infinity;
  assert.throws(()=>bakeScenery(()=>scenery('invalid',()=>source)),/Invalid native scenery bounds/);
});

function signature(name) {
  const chart=exhibit(name);
  const rig=assembly(chart,chart.items[1].id,'cinematic',true,(text,w,h)=>
    new THREE.Mesh(new THREE.PlaneGeometry(w,h),new THREE.MeshBasicMaterial({map:new THREE.Texture()})));
  const hash=createHash('sha256');
  const seen=new Set();
  rig.phase.time.value=5.4;
  rig.frame(.57);
  rig.tick();
  rig.placed();
  rig.prepareView(new THREE.Vector3(23,66,208),1,1878);
  rig.root.updateMatrixWorld(true);
  rig.root.traverse(node=>{
    const geometry=node.geometry;
    if (!geometry) return;
    hash.update(JSON.stringify([node.name,node.matrixWorld.elements,geometry.drawRange]));
    for (const attr of [...Object.values(geometry.attributes),geometry.index].filter(Boolean)) hash.update(attr.array);
    for (const {value} of Object.values(node.material.uniforms??{})) {
      const data=value?.image?.data;
      if (data && !seen.has(data)) {
        hash.update(data);
        seen.add(data);
      }
    }
  });
  rig.dispose();
  return hash.digest('hex');
}

test('the native scenery cache reproduces all geometry, shadow fields and live animation on all eight landscapes',t=>{
  t.after(()=>scenerySource(undefined));
  const scenes=['skyline','columns','ring','stack','ribbon','beams','deck','heat'];
  const archive=bakeScenery(()=>scenes.map(signature),{packed:true});
  const repeated=bakeScenery(()=>scenes.map(signature),{packed:true});
  assert.deepEqual(Object.keys(repeated.directory),Object.keys(archive.directory));
  assert.deepEqual(repeated.directory,archive.directory);
  assert.ok(repeated.bytes.equals(archive.bytes));
  for (const key of ['squall/pixels','squall/final','agate']) assert.ok(repeated.directory[key],key);
  assert.ok(Object.keys(archive.directory).length>=30);
  assert.ok(archive.bytes.length<32*1024*1024);
  const entries=Object.values(archive.directory);
  assert.ok(entries.some(entry=>entry.packed));
  assert.ok(entries.every(entry=>entry.size<=16*1024*1024));
  assert.equal(entries.reduce((size,entry)=>size+(entry.packed ?? entry.size),0),archive.bytes.length);
  load(repeated);
  for (let i=0;i<scenes.length;i++) {
    const name=scenes[i];
    assert.equal(signature(name),archive.result[i],name);
  }
});
