import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { freighter } from '../hologram/worlds/port-feeder.js';
import { beam, fleet, heave, lap, plates, ribs, seaRim, slipways, voyage, wakePlacement } from '../hologram/worlds/port-current.js';
import { banks, shipyard } from '../hologram/worlds/port-yard.js';
import { metalwork } from '../hologram/worlds/cargo.js';
import { surface } from '../hologram/worlds/port-light.js';
import { terminal } from './fixtures/harbor-terminal.mjs';
import { fleetPlacement, vesselOf } from './fixtures/port-fleet.mjs';
import { functionSource, program } from './glsl-float.mjs';

const seats=[new THREE.Vector3(0,126,89),new THREE.Vector3(62,104,140),new THREE.Vector3(-62,152,96),new THREE.Vector3(0,58,205)];
const moments=(step,from=0,to=lap)=>Array.from({length:Math.ceil((to-from)/step)},(_,i)=>from+i*step);
const outline=[-1,1].flatMap(side=>ribs.slice(1).flatMap(([b,right],i)=>{
  const [a,left]=ribs[i];
  return [0,.25,.5,.75].map(f=>[a+(b-a)*f,side*beam*.5*(left+(right-left)*f)]);
}));
const afloat=(pose,[along,across])=>{
  const c=Math.cos(pose.z),s=Math.sin(pose.z);
  return [pose.x+pose.w*(along*c+across*s),pose.y+pose.w*(across*c-along*s)];
};
function crews() {
  const sail=voyage();
  return fleet.map(ship=>{
    const pose=new THREE.Vector4(),trail=new THREE.Vector4();
    return time=>{
      sail(pose,trail,ship,time);
      return {pose:pose.clone(),trail:trail.clone(),hull:outline.map(point=>afloat(pose,point))};
    };
  });
}

test('Only the observation wheel and road traffic move at the wharf, with supported ends and upright cabins',t=>{
  const kit={root:new THREE.Group(),phase:{time:{value:0}},style:'cinematic',prepareView(){},release:fn=>t.after(fn)};
  shipyard(kit,metalwork(kit));
  const yard=terminal(kit.root);
  const kinds=yard.geometry.attributes.section;
  const shape=new THREE.Box3(new THREE.Vector3(-.5,-.5,-.5),new THREE.Vector3(.5,.5,.5));
  const matrix=new THREE.Matrix4();
  const bounds=new THREE.Box3();
  const deck=new THREE.Box3();
  const ends=[],traffic=new Set();
  let cabins=0,stays=0;
  for(let i=0;i<yard.count;i++) {
    const kind=kinds.getX(i);
    yard.getMatrixAt(i,matrix);
    bounds.copy(shape).applyMatrix4(matrix);
    const [,y,z]=matrix.elements.slice(12,15);
    if(kind===50 || kind===51) {
      assert.ok(bounds.max.x< -99 && Math.abs(z)<20);
      if(kind===51){
        assert.ok(Math.abs(Math.hypot(y-23-kinds.getY(i),z)-19.36)<.00001);
        assert.equal(matrix.elements[6],0);
        cabins++;
      } else stays++;
    }
    if(kind===52) deck.union(bounds);
    if(kind===53) {
      assert.ok(bounds.min.x>99 && bounds.max.x<107);
      assert.ok(Math.abs(z-kinds.getY(i))<2.1);
      traffic.add(kinds.getY(i));
    }
    if(bounds.max.y>14 && bounds.min.y<11 && bounds.min.x>97 && Math.abs(z)>56) ends.push(bounds.clone());
  }
  assert.equal(cabins,60);
  assert.equal(stays,120);
  assert.equal(traffic.size,10);
  assert.ok(deck.min.z< -62 && deck.max.z>62);
  for(const side of [-1,1]) {
    const overlap=ends.filter(end=>end.min.z*side>0 && deck.intersectsBox(end));
    assert.equal(overlap.length,2);
    assert.ok(overlap.some(e=>e.max.x<103) && overlap.some(e=>e.min.x>103));
  }
});

test('Warehouse walls, pitched roofs, lamps and roof vents remain attached as the quay widens',t=>{
  const views=[];
  const kit={root:new THREE.Group(),phase:{time:{value:0}},style:'cinematic',prepareView:fn=>views.push(fn),release:fn=>t.after(fn)};
  const batch=metalwork(kit);
  shipyard(kit,batch);
  const yard=terminal(kit.root);
  const initial=yard.instanceMatrix.array.slice();
  let count=0;
  for(const x of [-250,0,250]){
    views.forEach(fn=>fn(new THREE.Vector3(x,80,0)));
    if(x) assert.ok(batch.setback.x>25);
    for(let k=12;k<initial.length;k+=16){
      const at=initial[k];
      if(Math.abs(at)<74 || Math.abs(initial[k+2]+17)>.01) continue;
      assert.ok(Math.abs(yard.instanceMatrix.array[k]-at-Math.sign(at)*batch.setback.x)<1e-4);
      count++;
    }
  }
  assert.ok(count>=36);
});

test('Both sides of every immersed freighter plate meet the wake contour all along the voyage and after setback',t=>{
  const views = [];
  const kit = {
    root:new THREE.Group(), phase:{time:{value:0}}, style:'cinematic',
    prepareView:fn=>views.push(fn), release:fn=>t.after(fn),
  };
  const batch = metalwork(kit);
  shipyard(kit,batch);
  const yard = kit.root.getObjectByName('Pasir Panjang terminal');
  t.after(()=>{
    yard.geometry.dispose();
    yard.material.dispose();
    yard.dispose();
  });
  const section = yard.geometry.attributes.section;
  const place = fleetPlacement(yard), moored = new THREE.Matrix4(), point = new THREE.Vector3();
  const immersed = [];
  for(let index=0;index<yard.count;index++) {
    if(section.getX(index)!==surface.horizon) continue;
    yard.getMatrixAt(index,moored);
    if(moored.elements[13]<0 && moored.elements[14]<0) immersed.push([index,vesselOf(yard,index)]);
  }
  assert.deepEqual([0,1].map(ship=>immersed.filter(([,vessel])=>vessel===ship).length),[6,6]);
  for(const seconds of [0,7.3,19,31.7,46,58.2]) for(const eye of [new THREE.Vector3(0,126,89),new THREE.Vector3(-110,80,-125)]){
    kit.phase.time.value = seconds;
    views.forEach(fn=>fn(eye));
    kit.root.updateMatrixWorld(true);
    for(const [index,vessel] of immersed) {
      const {x:cx,y:cz,z:yaw,w:scale} = yard.material.uniforms.fleet.value[vessel];
      const c = Math.cos(yaw), s = Math.sin(yaw);
      const part = place(index).premultiply(yard.matrixWorld);
      for(const side of [-1,1]) for(let i=0;i<=8;i++){
        const width = THREE.MathUtils.lerp(section.getY(index),section.getZ(index),i/8);
        point.set(i/8-.5,0,side*width*.5).applyMatrix4(part);
        const dx = point.x-cx, dz = point.z+batch.setback.y-cz;
        const a = (dx*c-dz*s)/scale, b = Math.abs(dx*s+dz*c)/scale;
        const gap = Math.max(...plates.map(([nx,ny,k])=>a*nx+b*ny+k));
        assert.ok(Math.abs(gap)<1e-4,'waterline gap '+gap);
      }
    }
  }
});

test('Both ships sail their whole loop clear of the banks, the working quay and each other',()=>{
  const ships = crews();
  const outside = (x,z,[edge,front,back])=>{
    const side = Math.sign(edge), across = side*(edge-x), along = Math.max(z-front,back-z);
    return across>0 && along>0 ? Math.hypot(across,along) : Math.max(across,along);
  };
  for(const time of moments(.2)) {
    const [one,two] = ships.map(at=>at(time));
    for(const {hull,trail} of [one,two]) for(const [x,z] of hull) {
      assert.ok(z<-65.5,'working quay at '+z);
      if(trail.w<0) for(const bank of banks) assert.ok(outside(x,z,bank)>2.3,`bank ${bank} at ${time}`);
    }
    for(const [ax,az] of one.hull) for(const [bx,bz] of two.hull)
      assert.ok(Math.hypot(ax-bx,az-bz)>10,'ships meet at '+time);
  }
});

test('The far ships travel across the strait and leave and return only below the horizon',()=>{
  const ships = crews();
  for(const at of ships) {
    let hidden = 0, previous = at(0);
    for(const time of moments(1/30,1/30)) {
      const now = at(time);
      const step = Math.hypot(now.pose.x-previous.pose.x,now.pose.y-previous.pose.y);
      if(step>1) {
        hidden++;
        for(const {pose,trail} of [previous,now]) for(const eye of seats) {
          const mast = pose.w*(12+trail.z)-1.4*trail.w;
          const meets = eye.z+(pose.y+16*pose.w-eye.z)*eye.y/(eye.y-mast);
          assert.ok(mast<0 && meets>-seaRim,`the ship shows as it turns round at ${time}`);
        }
      } else assert.ok(step<.12 && Math.abs(now.pose.w-previous.pose.w)<.004,`a jump of ${step} at ${time}`);
      previous = now;
    }
    assert.equal(hidden,1);
    for(const time of moments(1)) {
      const [from,to] = [at(time),at(time+4)];
      if(to.trail.w>-22 || from.trail.w>-22) continue;
      const travel = Math.hypot(to.pose.x-from.pose.x,to.pose.y-from.pose.y);
      assert.ok(travel>8,`only ${travel} in four seconds at ${time}`);
      const heading = Math.atan2(from.pose.y-to.pose.y,to.pose.x-from.pose.x);
      const middle = at(time+2).pose.z;
      assert.ok(Math.cos(heading-middle)>.97,`sails sideways at ${time}`);
    }
  }
});

test('The wake lies on the water the stern passed over, in the loop as on the straight',()=>{
  const ships = crews(), water = program([functionSource(wakePlacement,'wakeCourse')]);
  let longest = 0;
  for(const [i,at] of ships.entries()) for(const time of moments(.75)) {
    const {pose,trail} = at(time);
    if(trail.w>-8) continue;
    const c = Math.cos(pose.z), s = Math.sin(pose.z);
    for(const ago of [.6,1.2,1.8,2.4]) {
      const [x,z] = afloat(at(time-ago).pose,[ribs[0][0],0]);
      const dx = (x-pose.x)/pose.w, dz = (z-pose.y)/pose.w;
      const [age,aside] = water.call('wakeCourse',[[dx*c-dz*s,dx*s+dz*c],[trail.x,trail.y]]);
      if(age>16) continue;
      longest = Math.max(longest,age);
      assert.ok(Math.abs(aside)<1.75,`ship ${i} trails its wake ${aside} aside at ${time}`);
      assert.ok(Math.abs(age-Math.hypot(dx-ribs[0][0]*c,dz+ribs[0][0]*s))<1,`ship ${i} wake is ${age} long at ${time}`);
    }
  }
  assert.ok(longest>14);
});

test('The hulls stay immersed through every swell',()=>{
  const lift = heave[0]+heave[1];
  for(const [i,{tanker}] of fleet.entries()) freighter((x,y,z,w,h)=>{
    if(y>=0) return;
    assert.ok(y+h/2>lift && y-h/2< -lift);
  },...slipways[i],0,1,tanker);
});
