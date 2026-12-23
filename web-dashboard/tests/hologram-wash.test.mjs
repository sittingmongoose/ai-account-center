import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { pilot, tow } from '../hologram/worlds/port-tide.js';
import { stageReach } from '../hologram/worlds/scenic-depth.js';
import { seaSurface } from '../hologram/worlds/wash-surface.js';
import { functionSource, program } from './glsl-float.mjs';

test('The single sea index holds two handed bow folds, prop wash and closed spray volumes',()=>{
  const sea = seaSurface();
  const {washPart:part,position} = sea.attributes;
  const faces = sea.index.array;
  assert.ok(faces.length/3-2<368);
  const kinds = new Map(), edges = new Map(), ocean = new Set();
  for(let i=0;i<faces.length;i+=3){
    const [a,b,c] = faces.subarray(i,i+3);
    const kind = part.getZ(a);
    assert.equal(part.getZ(b),kind);
    assert.equal(part.getZ(c),kind);
    kinds.set(kind,(kinds.get(kind)??0)+1);
    if(kind===0){
      const face = [a,b,c].map(i=>new THREE.Vector3().fromBufferAttribute(position,i));
      const rows = new Set(face.map(p=>p.z));
      assert.equal(rows.size,2);
      assert.ok(rows.has(-stageReach),'Water crosses its bend without an edge');
      assert.ok(face.every(p=>Math.abs(p.x)===1200 && (Math.abs(p.z)===1200 || p.z===-stageReach)));
      ocean.add(face.map(p=>[p.x,p.z].join(',')).sort().join('/'));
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
  assert.equal(ocean.size,4);
  for(const [front,back] of [[1200,-stageReach],[-stageReach,-1200]]){
    const band = [...ocean].map(f=>f.split('/').map(s=>s.split(',').map(Number))).filter(face=>face.every(([,z])=>z===front || z===back));
    assert.equal(band.length,2);
    const shared = band[0].filter(([x,z])=>band[1].some(([a,b])=>x===a && z===b));
    assert.equal(shared.length,2);
    assert.notEqual(shared[0][0],shared[1][0]);
    assert.notEqual(shared[0][1],shared[1][1]);
  }
  assert.deepEqual([...kinds],[[0,4],[1,96],[-1,96],[2,48],[3,120]]);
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

test('The wake grows older evenly along the inside and the outside of both bends',()=>{
  let tick;
  const tug = new THREE.Object3D();
  const {trail} = pilot({phase:{},tick:fn=>tick=fn,prepareView:()=>{}},tug);
  const globals = {trail:trail.value.map(()=>[0,0])}, build = program([functionSource(tow,'wakePath')],globals);
  const step = .02;
  let bends = 0, walked = 0;
  for(let time=0;time<29;time++) {
    tick(time);
    trail.value.forEach((point,i)=>{ globals.trail[i] = point.toArray().map(Math.fround); });
    const turned = trail.value[4].clone().sub(trail.value[0]).cross(trail.value[8].clone().sub(trail.value[4]));
    if(Math.abs(turned)>8) bends++;
    for(const side of [-3.2,-1.8,1.8,3.2]) {
      let before;
      for(let along=.6;along<8.4;along+=step/1.66) {
        const i = Math.floor(along), run = trail.value[i+1].clone().sub(trail.value[i]);
        const from = i ? trail.value[i+1].clone().sub(trail.value[i-1]) : run, to = i<8 ? trail.value[i+2].clone().sub(trail.value[i]) : run;
        const course = from.clone().lerp(to,along-i).normalize();
        const point = trail.value[i].clone().addScaledVector(run,along-i).add(new THREE.Vector2(-course.y,course.x).multiplyScalar(side));
        const [gap,age] = build.call('wakePath',[point.toArray().map(Math.fround)]);
        if(before && Math.abs(gap-Math.abs(side))<.3) {
          walked++;
          assert.ok(Math.abs(age-before)<step*4,`at ${time} s, ${side} beside the wake, its age jumps by ${Math.abs(age-before).toFixed(2)}`);
        }
        before = age;
      }
    }
  }
  assert.ok(bends>5 && walked>20000,`${bends} bends, ${walked} steps`);
});
