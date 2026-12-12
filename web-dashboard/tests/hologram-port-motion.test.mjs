import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { createProjection, defaults, fitScale, landscapeScale } from '../hologram/projection.js';
import { breakwater } from '../hologram/worlds/breakwater.js';
import { metalwork } from '../hologram/worlds/cargo.js';
import { surface } from '../hologram/worlds/port-light.js';

function terminal(t) {
  const root = new THREE.Group();
  const ticks = [], views = [], cleanup = [];
  const phase = {time:{value:0}};
  const wave = new THREE.Texture();
  const kit = {
    root, phase, style:'cinematic', exhibit:{items:Array(9)},
    textures:{acquire:name=>name==='northsea'?wave:null},
    tick:fn=>ticks.push(fn), prepareView:fn=>views.push(fn), release:fn=>cleanup.push(fn),
  };
  breakwater(kit,metalwork(kit),4.75);
  const water = root.getObjectByName('Singapore Strait').material.uniforms;
  const boat = root.getObjectByName('Harbor tug');
  function frame(seconds,eye=new THREE.Vector3(0,126,89)) {
    phase.time.value = seconds;
    ticks.forEach(fn=>fn(seconds));
    views.forEach(fn=>fn(eye));
    root.updateMatrixWorld(true);
  }
  t.after(()=>{
    cleanup.forEach(fn=>fn());
    root.traverse(node=>{
      node.geometry?.dispose();
      node.material?.dispose();
      node.dispose?.();
    });
    wave.dispose();
  });
  return {root,boat,water,frame,wave,cleanup,phase};
}

const near = (a,b)=>assert.ok(Math.abs(a-b)<.00001,a+' differs from '+b);

test('The stern trail follows earlier hull poses through both bends, replay and head movement',t=>{
  const {boat,water,frame,phase} = terminal(t);
  const pos = ()=>new THREE.Vector2(boat.position.x,boat.position.z);
  const stern = ()=>pos().add(water.trail.value[0]);
  for(const seconds of [0,5.3,8.1,13.9,19,21.47,28.9,57.6]){
    frame(seconds);
    const center = pos();
    const samples = water.trail.value.map(offset=>offset.clone().add(center));
    near(water.course.value.length(),1);
    const aft = new THREE.Vector3(-3.31,0,0).applyAxisAngle(new THREE.Vector3(0,1,0),boat.rotation.y);
    near(samples[0].x,center.x+aft.x);
    near(samples[0].y,center.y+aft.z);
    for(const [i,sample] of samples.entries()){
      frame(seconds-i*1.66/1.89);
      near(sample.distanceTo(stern()),0);
    }
    frame(seconds,new THREE.Vector3(70,180,464));
    near(pos().distanceTo(center),0);
    near(stern().distanceTo(samples[0]),0);
    phase.closeup = 1;
    frame(seconds,new THREE.Vector3(70,180,464));
    near(samples[0].distanceTo(stern()),0);
    phase.closeup = 0;
  }
});

test('Water keeps the shared wave map and the tug stays immersed at both ends throughout a circuit',t=>{
  const {boat,water,wave,frame,cleanup} = terminal(t);
  assert.equal(water.northsea.value,wave);
  assert.notEqual(water.sea.value,wave);
  let released = false;
  wave.addEventListener('dispose',()=>released=true);
  const positions = boat.geometry.attributes.position;
  const point = new THREE.Vector3();
  const ends = [-1,1].map(side=>{
    const keel = new THREE.Vector3(0,Infinity,0);
    for(let i=0;i<positions.count;i++) {
      point.fromBufferAttribute(positions,i);
      if(point.x*side>1.75 && point.y<keel.y) keel.copy(point);
    }
    return keel;
  });
  let low = 1, high = -1;
  for(let i=0;i<=300;i++){
    frame(i*.1);
    low = Math.min(low,boat.position.y);
    high = Math.max(high,boat.position.y);
    for(const keel of ends) {
      assert.ok(point.copy(keel).applyMatrix4(boat.matrixWorld).y<-.08);
      point.set(keel.x,.44,keel.z).applyMatrix4(boat.matrixWorld);
      assert.ok(point.y>.21);
    }
  }
  assert.ok(high-low>.09);
  cleanup.splice(0).forEach(fn=>fn());
  assert.equal(released,false);
});

test('Each crane raises its load in transit with paired ropes attached at the trolley and spreader',t=>{
  const {root,frame} = terminal(t);
  const cranes = root.children.filter(n=>n.name==='Lattice crane');
  assert.equal(cranes.length,2);
  const state = cranes.map(()=>({middle:0,inner:0,outer:0}));
  for(let i=0;i<=160;i++){
    frame(i*.1);
    for(const [index,crane] of cranes.entries()){
      const start = crane.instanceMatrix.updateRanges[0].start/16;
      const parts = [];
      for(let j=start;j<crane.count;j++){
        const part = new THREE.Matrix4();
        crane.getMatrixAt(j,part);
        parts.push(part.elements);
      }
      const trolley = parts[0];
      const load = parts.at(-1);
      const ropes = parts.filter(m=>m[5]>1.8 && m[0]<.06);
      assert.equal(ropes.length,8);
      for(const line of ropes){
        near(line[13]+line[5]/2,9.41);
        near(line[13]-line[5]/2,load[13]+.94);
        near(line[12]+line[4]/2-trolley[12],line[12]-line[4]/2-load[12]);
        near(line[0]*line[4]+line[1]*line[5],0);
      }
      const sample = state[index];
      if(trolley[12]<4.8) sample.inner = load[13];
      if(trolley[12]>11.4) sample.outer = load[13];
      if(Math.abs(trolley[12]-8.08)<.1) sample.middle = load[13];
    }
  }
  for(const {middle,inner,outer} of state){
    assert.ok(Math.min(inner,outer)>0 && middle>Math.max(inner,outer)+2);
  }
});

test('The three distant ships stay in open water outside the measured berths and pick targets',t=>{
  const {root,frame} = terminal(t);
  frame(8);
  const hulls = [], quays = [], vessels = [];
  const unit = new THREE.Box3(new THREE.Vector3(-.5,-.5,-.5),new THREE.Vector3(.5,.5,.5));
  root.traverse(mesh=>{
    const parts = mesh.geometry?.attributes.section;
    if(!parts) return;
    for(let i=0;i<parts.count;i++) {
      const kind = parts.getX(i);
      if(kind!==surface.horizon && kind!==surface.asphalt) continue;
      assert.ok(mesh.userData.light);
      const part = new THREE.Matrix4();
      mesh.getMatrixAt(i,part);
      part.premultiply(mesh.matrixWorld);
      const bounds = unit.clone().applyMatrix4(part);
      if(kind===surface.asphalt) {
        quays.push(bounds);
        continue;
      }
      assert.ok(bounds.min.z>66 || bounds.max.z<-82 && bounds.min.z>-129);
      vessels.push(bounds);
      const size = new THREE.Vector3().setFromMatrixScale(part);
      if(size.x>22 && bounds.min.y<0 && bounds.max.y>0) hulls.push(bounds);
    }
  });
  assert.equal(quays.length,3);
  assert.equal(hulls.length,3);
  for(const ship of vessels) assert.ok(quays.every(quay=>!quay.intersectsBox(ship)));
});

test('Both freighters fit the upper panel with clear waterlines as the folded viewer moves',t=>{
  const {root,frame} = terminal(t);
  const config = {...defaults,mode:'duo'};
  const size = {width:625,height:890,bufferWidth:1250,bufferHeight:1780,bottom:765};
  const yard = root.getObjectByName('Pasir Panjang terminal');
  const parts = yard.geometry.attributes.section;
  const corners = [], hulls = [];
  delete yard.raycast;
  for(let i=0;i<parts.count;i++) {
    if(parts.getX(i)!==surface.horizon) continue;
    const m = new THREE.Matrix4();
    yard.getMatrixAt(i,m);
    for(let k=0;k<8;k++) {
      corners.push(new THREE.Vector3((k&1)-.5,((k>>1)&1)-.5,((k>>2)&1)-.5).applyMatrix4(m));
    }
    if(m.elements[0]>22 && m.elements[5]>1) hulls.push(m);
  }
  assert.equal(hulls.length,2);
  const projection = createProjection();
  for(const scale of [fitScale(config)*1.25,fitScale(config)*1.45,landscapeScale(config,{kind:'beams'},size)]) {
    for(const phase of [0,Math.PI/2,-Math.PI/2,Math.PI,1.5*Math.PI,-1.5*Math.PI]) {
      const eye = new THREE.Vector3(62*Math.sin(phase),260+35*Math.sin(phase*.5),350+26*Math.sin(phase*.75));
      const [{camera}] = projection.update({...size,config,eye});
      eye.divideScalar(scale).z -= 26;
      frame(8,eye);
      for(const corner of corners) {
        const point = corner.clone();
        point.z += 26;
        point.multiplyScalar(scale).project(camera);
        assert.ok(Math.max(Math.abs(point.x),Math.abs(point.y))<.99,point.toArray().join());
      }
      for(const hull of hulls) for(const x of [-.49,-.25,0,.25,.49]) {
        const point = new THREE.Vector3(x,0,0).applyMatrix4(hull);
        const ray = new THREE.Raycaster(eye,point.sub(eye).normalize());
        const [hit] = ray.intersectObject(yard,false);
        assert.equal(parts.getX(hit.instanceId),surface.horizon);
      }
    }
  }
});
