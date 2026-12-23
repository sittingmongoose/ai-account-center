import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { alpine } from '../hologram/worlds/alpine.js';

const crest = -16 + .33*22;
const bucket = (at,end,value) => ({ id:String(at), at,end,value });

function ridge(items,vertexMotion) {
  const root = new THREE.Group(), frames = [];
  alpine({
    root, vertexMotion, exhibit:{items,max:100,unit:'%'}, style:'cinematic',
    phase:{time:{value:0}}, color:()=>'#39b8ee',
    animate:fn=>frames.push(fn), pick() {}, prepareView() {},
  });
  return { ice:root.getObjectByName('Alpine ridge'), frame:t=>frames.forEach(fn=>fn(t)) };
}

function compare(ice,origin,direction,near=0,far=Infinity) {
  const caster = new THREE.Raycaster(new THREE.Vector3(...origin),new THREE.Vector3(...direction).normalize(),near,far);
  const range = {...ice.geometry.drawRange};
  const hits = [], full = [];
  ice.raycast(caster,hits);
  assert.deepEqual(ice.geometry.drawRange,range);
  THREE.Mesh.prototype.raycast.call(ice,caster,full);
  assert.deepEqual(hits,full);
  return hits;
}

for (const vertexMotion of [false,true]) {
  test('A local crest pick visits a fraction of the indexed ridge with vertex motion '+vertexMotion,()=>{
    const items = Array.from({length:80},(_,i)=>bucket(i,i+1,i%2 ? 20 : 100));
    const {ice,frame} = ridge(items,vertexMotion);
    frame(1);
    const get = ice.getVertexPosition;
    let visits = 0;
    ice.getVertexPosition = function(i,v) { visits++; return get.call(this,i,v); };
    const hits = new THREE.Raycaster(new THREE.Vector3(.1,40,crest),new THREE.Vector3(0,-1,0)).intersectObject(ice);
    assert.ok(hits.length);
    const total = ice.geometry.index.count;
    assert.ok(visits>0 && visits<total/10,visits+' vertex visits for '+total+' indices');
  });

  test('Ridge hits match the full ordered list through steps, gaps, growth and reversal with vertex motion '+vertexMotion,()=>{
    const {ice,frame} = ridge([bucket(0,1,12),bucket(1,2,100),bucket(2,3,null),bucket(4,5,76)]);
    const depth = Math.fround(crest);
    for (const t of [1,.28,0,.76,1]) {
      frame(t);
      for (const x of [-35,-21.00001,-21,-20.99999,-7,0,7,14,21,35]) {
        const hits = compare(ice,[x,40,depth],[0,-1,0]);
        if (t===0 || x===14) assert.equal(hits.length,0);
        if (t===1 && x===-21) assert.ok(hits.length);
      }
      compare(ice,[-30,10,crest],[1,0,0]);
      compare(ice,[30,4,crest],[-1,0,0],6,50);
      compare(ice,[9,14,60],[-.46,-.1,-1]);
      compare(ice,[-33,30,depth],[1e-14,-1,0]);
    }
  });
}

test('Overlapping time buckets keep both surfaces and their face numbers',()=>{
  const {ice,frame} = ridge([bucket(0,8,35),bucket(1,3,95),bucket(6,10,71)]);
  frame(1);
  const origin = [-19.9,50,crest], down = [0,-1,0];
  const hits = compare(ice,origin,down);
  assert.ok(hits.length>=2);
});

test('A clipped or interrupted pick leaves the renderer draw range intact',()=>{
  const {ice,frame} = ridge([bucket(0,1,65),bucket(1,2,79)]);
  frame(1);
  const origin = [-19.9,50,crest], down = [0,-1,0];
  const hit = compare(ice,origin,down)[0];
  ice.geometry.setDrawRange(hit.faceIndex*3,3);
  assert.deepEqual(compare(ice,origin,down),[hit]);
  ice.geometry.setDrawRange(0,Infinity);
  const get = ice.getVertexPosition;
  ice.getVertexPosition = ()=>{ throw Error('interrupted'); };
  assert.throws(()=>compare(ice,origin,down),/interrupted/);
  ice.getVertexPosition = get;
  assert.deepEqual(ice.geometry.drawRange,{start:0,count:Infinity});
  assert.deepEqual(compare(ice,origin,down)[0],hit);
});
