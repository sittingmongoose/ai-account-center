import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { pilot } from '../hologram/worlds/port-tide.js';
import { seaSurface } from '../hologram/worlds/wash-surface.js';

test('The single sea index holds two handed bow folds, prop wash and closed spray volumes',()=>{
  const sea = seaSurface();
  const {washPart:part,position} = sea.attributes;
  const faces = sea.index.array;
  assert.ok(faces.length/3-2<368);
  const kinds = new Map(), edges = new Map();
  for(let i=0;i<faces.length;i+=3){
    const [a,b,c] = faces.subarray(i,i+3);
    const kind = part.getZ(a);
    assert.equal(part.getZ(b),kind);
    assert.equal(part.getZ(c),kind);
    kinds.set(kind,(kinds.get(kind)??0)+1);
    if(kind===0){
      const normal = THREE.Triangle.getNormal(...[a,b,c].map(i=>new THREE.Vector3().fromBufferAttribute(position,i)),new THREE.Vector3());
      assert.equal(normal.y,-1);
    } else if(kind===3){
      for(const [from,to] of [[a,b],[b,c],[c,a]]){
        assert.equal(part.getX(from),part.getX(to));
        edges.set(from+','+to,(edges.get(from+','+to)??0)+1);
      }
    } else {
      const area = (part.getX(b)-part.getX(a))*(part.getY(c)-part.getY(a))
        -(part.getY(b)-part.getY(a))*(part.getX(c)-part.getX(a));
      assert.equal(Math.sign(area),kind>0?-1:1);
    }
  }
  assert.deepEqual([...kinds],[[0,2],[1,96],[-1,96],[2,48],[3,120]]);
  assert.equal(edges.size,360);
  for(const key of edges.keys()){
    assert.equal(edges.get(key.split(',').reverse().join(',')),1);
  }
  sea.dispose();
});

test('Bow loading shares the exact pitch, roll and course history on replay and in both turns',()=>{
  let tick, view;
  const phase = {closeup:0};
  const tug = new THREE.Object3D();
  const {trim,course,trail} = pilot({phase,tick:fn=>tick=fn,prepareView:fn=>view=fn},tug,new THREE.Object3D());
  const initial = [trim.value,course.value,...trail.value];
  const eye = new THREE.Vector3(0,140,430);
  const snapshot = ()=>initial.flatMap(v=>v.toArray());
  tick(0);
  const still = snapshot();
  let loaded = false, turns = 0, prior = 0;
  for(let i=0;i<290;i++){
    tick(i*.1);
    const {x,y,z}=trim.value;
    assert.equal(x,tug.rotation.z);
    assert.equal(y,tug.rotation.x);
    assert.ok(z>=-1e-8 && z<=1);
    assert.ok(Math.abs(prior-z)<.24);
    if(!loaded && z>.95) turns++;
    loaded = z>.95;
    prior = z;
    const values = snapshot();
    view(eye);
    phase.closeup = 1;
    view(eye);
    assert.deepEqual(snapshot(),values);
    phase.closeup = 0;
  }
  assert.equal(turns,2);
  tick(0);
  assert.deepEqual(snapshot(),still);
  [trim.value,course.value,...trail.value].forEach((v,i)=>assert.equal(v,initial[i]));
});
