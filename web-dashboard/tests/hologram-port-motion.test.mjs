import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { createProjection, defaults, fitScale, landscapeScale } from '../hologram/projection.js';
import { breakwater } from '../hologram/worlds/breakwater.js';
import { metalwork } from '../hologram/worlds/cargo.js';
import { surface } from '../hologram/worlds/port-light.js';
import { lap } from '../hologram/worlds/port-current.js';
import { terminal as wholeTerminal } from './fixtures/harbor-terminal.mjs';
import { finishOf, fleetPlacement, vesselOf } from './fixtures/port-fleet.mjs';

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

test('Yard shuttles stay in separate lanes with the loads on their decks and room to stop at both ends', t=>{
  const {root,frame}=terminal(t);
  const yard=wholeTerminal(root);
  const transfer=yard.material.uniforms.transfer.value;
  const section=yard.geometry.getAttribute('section');
  const unit=new THREE.Box3(new THREE.Vector3(-.5,-.5,-.5),new THREE.Vector3(.5,.5,.5));
  const matrix=new THREE.Matrix4();
  const lanes=[new THREE.Box3(),new THREE.Box3()];
  const loads=[0,0];
  for(let i=0;i<yard.count;i++) {
    if(![54,56].includes(section.getX(i))) continue;
    yard.getMatrixAt(i,matrix);
    const index=matrix.elements[14]>-29.94?0:1;
    lanes[index].union(unit.clone().applyMatrix4(matrix));
    if(section.getX(i)===56) loads[index]++;
  }
  assert.deepEqual(loads,[1,1]);
  assert.ok(lanes[0].min.z>lanes[1].max.z+.4);
  assert.ok(lanes[0].max.z< -27.5);
  assert.ok(lanes[1].min.z> -32);
  const travel=[new Set(),new Set()];
  for(let i=0;i<=180;i++) {
    frame(i*.1);
    const settled=transfer.clone();
    frame(i*.1,new THREE.Vector3(88,200,300));
    assert.ok(transfer.equals(settled));
    for(const [k,x] of transfer.toArray().entries()) {
      assert.ok(lanes[k].min.x+x> -13 && lanes[k].max.x+x<13);
      if(Math.abs(x)>9.89) travel[k].add(Math.sign(x));
    }
  }
  assert.ok(travel.every(ends=>ends.size===2));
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

const cube = new THREE.Box3(new THREE.Vector3(-.5,-.5,-.5),new THREE.Vector3(.5,.5,.5));
const corner = k=>new THREE.Vector3((k&1)-.5,((k>>1)&1)-.5,((k>>2)&1)-.5);

test('The three distant ships stay in open water outside the measured berths and pick targets',t=>{
  const {root,frame} = terminal(t);
  for(const seconds of [8,22,43,57]) {
    frame(seconds);
    const hulls = [], quays = [], banks = [], vessels = [], moored = new THREE.Matrix4();
    root.traverse(mesh=>{
      const parts = mesh.geometry?.attributes.section;
      if(!parts) return;
      const place = mesh.material.uniforms.fleet && fleetPlacement(mesh);
      for(let i=0;i<parts.count;i++) {
        const kind = finishOf(mesh,i);
        if(kind!==surface.horizon && kind!==surface.asphalt && kind!==surface.bank) continue;
        assert.ok(mesh.userData.light);
        const part = place ? place(i) : new THREE.Matrix4();
        if(!place) mesh.getMatrixAt(i,part);
        part.premultiply(mesh.matrixWorld);
        if(kind!==surface.horizon) {
          (kind===surface.bank?banks:quays).push(cube.clone().applyMatrix4(part));
          continue;
        }
        const corners = Array.from({length:8},(_,k)=>corner(k).applyMatrix4(part));
        vessels.push(corners);
        const length = corners[0].distanceTo(corners[1]), width = corners[0].distanceTo(corners[4]);
        mesh.getMatrixAt(i,moored);
        const waterline = cube.clone().applyMatrix4(moored);
        if(parts.getX(i)===kind && length>4*width && waterline.min.y<0 && waterline.max.y>0) hulls.push(length);
      }
    });
    assert.equal(quays.length,3);
    assert.equal(banks.length,4);
    assert.equal(hulls.length,3);
    assert.ok(hulls.every(length=>length>3 && length<26));
    const quayEdge = Math.min(...quays.map(quay=>quay.min.z));
    for(const corners of vessels) {
      const depths = corners.map(p=>p.z);
      assert.ok(Math.min(...depths)>66 || Math.max(...depths)<quayEdge-5);
      assert.ok([...quays,...banks].every(shore=>corners.every(p=>!shore.containsPoint(p))));
    }
  }
});

test('Both freighters stay inside the upper panel and one always shows most of its waterline as the folded viewer moves',t=>{
  const {root,frame} = terminal(t);
  const config = {...defaults,mode:'duo'};
  const size = {width:625,height:890,bufferWidth:1250,bufferHeight:1780,bottom:765};
  const yard = root.getObjectByName('Pasir Panjang terminal');
  const place = fleetPlacement(yard);
  const shore = [], keels = [];
  for(let i=0;i<yard.count;i++) {
    if(finishOf(yard,i)!==surface.horizon) { shore.push(i); continue; }
    const m = new THREE.Matrix4();
    yard.getMatrixAt(i,m);
    const size = new THREE.Vector3().setFromMatrixScale(m);
    if(size.x>4*size.z && size.y>.25*size.z && size.z>2) keels[vesselOf(yard,i)] = i;
  }
  assert.equal(keels.length,2);
  const inverse = new THREE.Matrix4(), local = new THREE.Ray(), hit = new THREE.Vector3(), m = new THREE.Matrix4();
  const blocked = (eye,point)=>{
    const reach = eye.distanceTo(point), ray = new THREE.Ray(eye,point.clone().sub(eye).normalize());
    return shore.some(i=>{
      yard.getMatrixAt(i,m);
      m.premultiply(yard.matrixWorld);
      return local.copy(ray).applyMatrix4(inverse.copy(m).invert()).intersectBox(cube,hit) && hit.applyMatrix4(m).distanceTo(eye)<reach-.2;
    });
  };
  const projection = createProjection();
  const scale = landscapeScale(config,{kind:'beams'},size);
  for(const pose of [[0,260,350],[62,292,376],[-62,228,324],[0,314,223]]) {
    const eye = new THREE.Vector3(...pose);
    const [{camera}] = projection.update({...size,config,eye});
    eye.divideScalar(scale).z -= 26;
    const clear = [0,0], moments = 24;
    for(let step=0;step<moments;step++) {
      frame(step*lap/moments,eye);
      const shown = keels.map((keel,vessel)=>{
        const beyond = yard.material.uniforms.trails.value[vessel].w;
        const hull = place(keel).premultiply(yard.matrixWorld);
        if(beyond<-10) for(let k=0;k<8;k++) {
          const point = corner(k).applyMatrix4(hull);
          point.z += 26;
          point.multiplyScalar(scale).project(camera);
          assert.ok(Math.abs(point.x)<.99,point.toArray().join());
        }
        if(beyond>-3) return 0;
        const waterline = [-.49,-.25,0,.25,.49].map(x=>new THREE.Vector3(x,0,0).applyMatrix4(hull).setY(0));
        return waterline.filter(point=>!blocked(eye,point)).length/waterline.length;
      });
      assert.ok(Math.max(...shown)>.7,`${pose} sees ${shown} at ${step}`);
      shown.forEach((part,vessel)=>{ clear[vessel] += part/moments; });
    }
    assert.ok(Math.min(...clear)>.6,`${pose} sees ${clear}`);
  }
});

test('The folded sun channel stays open between the banks and a supported side-shore hotel',t=>{
  const {root,frame} = terminal(t);
  const yard = root.getObjectByName('Pasir Panjang terminal');
  delete yard.raycast;
  const towers = [], boxes = [], freight = new Set();
  for(let i=0;i<yard.count;i++) {
    const m = new THREE.Matrix4();
    yard.getMatrixAt(i,m);
    const bounds = cube.clone().applyMatrix4(m);
    const kind = finishOf(yard,i);
    if(kind===surface.hotel) towers.push(bounds);
    if(kind===surface.horizon) freight.add(i);
    boxes.push(bounds);
  }
  assert.equal(towers.length,3);
  assert.ok(towers.every(tower=>tower.min.x>24 && tower.min.y<3 && tower.max.y>22));
  assert.ok(boxes.some(box=>box.min.y>22 && towers.every(tower=>tower.intersectsBox(box))));
  assert.ok(boxes.some(box=>box.max.y<3 && towers.every(tower=>tower.intersectsBox(box))));
  const config = {...defaults,mode:'duo'};
  const size = {width:625,height:890,bufferWidth:1250,bufferHeight:1780,bottom:765};
  const scale = landscapeScale(config,{kind:'beams'},size);
  const projection = createProjection();
  for(const x of [-62,0,62]) {
    const eye = new THREE.Vector3(x,260,350);
    projection.update({...size,config,eye});
    eye.divideScalar(scale).z -= 26;
    frame(8,eye);
    for(let z=-128;z<=-72;z+=4) {
      const glint = (eye.x*(z+129)-12*(eye.z-z))/(eye.z+129);
      for(const across of [-16,-12,-8,glint]) {
        const target = new THREE.Vector3(across,0,z);
        const ray = new THREE.Raycaster(eye,target.clone().sub(eye).normalize(),0,eye.distanceTo(target));
        const walls = ray.intersectObject(yard,false).filter(({instanceId})=>!freight.has(instanceId));
        assert.equal(walls.length,0,'Blocked channel at '+target.toArray());
      }
    }
  }
});
