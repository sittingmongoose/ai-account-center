import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { cabinTrip, tramCycle } from '../hologram/worlds/lift-clock.js';
import { tramway } from '../hologram/worlds/alpine-tram.js';
import { clearance } from '../hologram/worlds/snow-valley.js';
import { snowfall } from '../hologram/worlds/snowfall.js';

test('Glacier line eases into opposite stops and leaves level after boarding',()=>{
  const {tram,update}=tramway(THREE,{});
  for (const [arrive,stop] of [[7.5,0],[23.5,1]]) {
    update(arrive);
    const still=tram.value.clone();
    for (let i=0;i<=300;i++) {
      const time=arrive+i/120;
      assert.equal(cabinTrip(time),stop);
      update(time);
      assert.ok(still.equals(tram.value));
      assert.equal(tram.value.w,0);
    }
    for(const direction of [-1,1]) {
      update(arrive+(direction===1?2.5:0)+direction/120);
      assert.ok(Math.abs(tram.value.x-still.x)<.0001);
    }
  }
  let topSpeed=0;
  for(let i=1;i<=tramCycle*120;i++) {
    const phase=cabinTrip(i/120);
    assert.ok(Math.abs(cabinTrip(i/120+tramCycle)-phase)<1e-12);
    assert.ok(Math.abs(phase+cabinTrip(i/120+tramCycle/2)-1)<1e-12);
    topSpeed=Math.max(topSpeed,Math.abs(phase-cabinTrip((i-1)/120))*120);
  }
  assert.ok(topSpeed>.087 && topSpeed<.089);
});

test('Cabin suspension rides the sagging cable and clears glass readings and platforms throughout the journey',()=>{
  const {mesh,tram,update}=tramway(THREE,{});
  const {position,component}=mesh.geometry.attributes;
  const knots=[],passengers=[];
  for(let i=0;i<component.count;i++){
    const kind=component.getW(i);
    if(kind===2 || kind===3) {
      passengers.push(new THREE.Vector3().fromBufferAttribute(component,i));
    } else {
      const v=new THREE.Vector3().fromBufferAttribute(position,i);
      assert.ok(v.y<clearance(v.x,v.z));
      if(!kind && knots.length<11 && i%2===0) {
        knots.push(v.lerp(new THREE.Vector3().fromBufferAttribute(position,i+1),.5));
      }
    }
  }
  assert.equal(knots.length,11);
  assert.ok(passengers.length>24);
  let left=0,right=0;
  for(let i=0;i<=tramCycle*48;i++) {
    update(i/48);
    const {x,y,z,w}=tram.value;
    const knot=cabinTrip(i/48)*10;
    const index=Math.min(9,Math.floor(knot));
    const expected=knots[index].clone().lerp(knots[index+1],knot-index);
    assert.ok(expected.distanceTo(new THREE.Vector3(x,y,z))<.00001);
    left=Math.min(left,w);
    right=Math.max(right,w);
    for (const v of passengers) {
      const u=v.x*Math.cos(w)-v.y*Math.sin(w);
      const X=x+.958286*u+.285805*v.z;
      const Y=y+v.x*Math.sin(w)+v.y*Math.cos(w);
      const Z=z+.958286*v.z-.285805*u;
      assert.ok(Y<clearance(X,Z));
      for (const stop of [knots[0],knots[10]]) {
        if(Math.abs(stop.x-X)<3) assert.ok(Y>stop.y-4.24+.05);
      }
    }
  }
  assert.ok(left<-.038 && right>.038);
});

test('The shadow follows the moving cabin, with the timber trim counted in the complete valley budget of 82,450 far and 109,420 near triangles that keeps the twelve tour ridge rows and lets snow fall in front of the valley and over the ice, beside the outer range of the lower pane',()=>{
  const root=new THREE.Group(), detail=[];
  let tick;
  snowfall({root,phase:{time:{value:0}},textures:{},animate(){},tick:fn=>tick=fn,detail:fn=>detail.push(fn)});
  const lift=root.getObjectByName('Glacier lift');
  const tracks=lift.material.uniforms.tram;
  assert.equal(root.getObjectByName('Snowfields').material.uniforms.tram,tracks);
  tick(2);
  const start=tracks.value.clone();
  tick(13);
  assert.ok(!start.equals(tracks.value));
  const counts=[];
  for (const [ratio,width] of [[.6,420],[1,1600]]) {
    for(const update of detail) update(ratio,width);
    let triangles=0;
    for(const {name,geometry:g} of root.children[0].children) if(name!=='Outer range') triangles+=Math.min(g.index.count,g.drawRange.count)/3*(g.instanceCount??1);
    counts.push(triangles);
  }
  assert.ok(counts[0]<82450 && counts[1]<109420,counts.join());
  assert.equal(root.getObjectByName('Outer range').geometry.index.count,3*14400);
  assert.ok(lift.geometry.drawRange.count>lift.geometry.userData.farCount);
});

test('Near terminal detail keeps overhead far budget, uniform contract, roof snow lift and docking soffit clearance',()=>{
  const root=new THREE.Group(), detail=[];
  snowfall({root,phase:{time:{value:0}},textures:{},animate(){},tick(){},detail:fn=>detail.push(fn)});
  const lift=root.getObjectByName('Glacier lift');
  const g=lift.geometry;
  assert.equal(g.userData.farCount,528);
  assert.ok(g.index.count/3<=800);
  assert.deepEqual(Object.keys(lift.material.uniforms).sort(),['buildup','clock','reveal','sunrise','tram']);
  const {component,position}=g.attributes;
  const triangle=new THREE.Triangle();
  for(let i=0;i<g.index.count;i+=3) {
    const kind=component.getW(g.index.getX(i));
    for(const [j,corner] of [triangle.a,triangle.b,triangle.c].entries()) {
      const index=g.index.getX(i+j);
      assert.ok(index<position.count);
      assert.equal(component.getW(index),kind);
      corner.fromBufferAttribute(position,index);
    }
    assert.ok(triangle.getArea()>1e-8,`Collapsed fitting at triangle ${i/3}`);
  }
  const nearKinds=new Set();
  for(let i=g.userData.farCount;i<g.index.count;i++) nearKinds.add(component.getW(g.index.getX(i)));
  for(const kind of [0,2,3,4,5,6,7,8,9]) assert.ok(nearKinds.has(kind),`missing near kind ${kind}`);
  const roofY=u=>1.48-.92*(u<.62?(.62-u)/2.74:(u-.62)/2.84);
  for(let i=0;i<component.count;i++) {
    const k=component.getW(i);
    if(k===8) {
      assert.ok(component.getY(i)-roofY(component.getX(i))>=.02);
      assert.ok(position.getY(i)<clearance(position.getX(i),position.getZ(i)));
    }
    if(k===2 || k===3) assert.ok(component.getY(i)<.09);
  }
});

test('Tramway local view derivation matches worldToLocal across 360 degree turns and vertical valley compression',()=>{
  const {mesh}=tramway(THREE,{clock:{value:0},buildup:{value:0},reveal:{value:1},sunrise:{value:0}});
  assert.match(mesh.material.vertexShader,/modelViewMatrix/);
  assert.doesNotMatch(mesh.material.vertexShader,/cameraPosition|modelMatrix|viewMatrix/);
  const cam=new THREE.PerspectiveCamera(40,1,1,500);
  cam.position.set(12,24,52);
  cam.lookAt(0,6,20);
  cam.updateMatrixWorld();
  const sample=new THREE.Vector3(7.65,6.2,30.6);
  for(let deg=0;deg<360;deg+=15) {
    for(const sy of [.43,.72,1]) {
      const model=new THREE.Matrix4().compose(
        new THREE.Vector3(-4,2,7),
        new THREE.Quaternion().setFromAxisAngle(new THREE.Vector3(0,1,0),deg*Math.PI/180),
        new THREE.Vector3(1,sy,1),
      );
      const mvM=new THREE.Matrix4().multiplyMatrices(cam.matrixWorldInverse,model);
      const mv=sample.clone().applyMatrix4(mvM);
      const e=mvM.elements;
      const c0=new THREE.Vector3(e[0],e[1],e[2]);
      const c1=new THREE.Vector3(e[4],e[5],e[6]);
      const c2=new THREE.Vector3(e[8],e[9],e[10]);
      const derived=new THREE.Vector3(-mv.dot(c0)/c0.lengthSq(),-mv.dot(c1)/c1.lengthSq(),-mv.dot(c2)/c2.lengthSq());
      const exact=cam.position.clone().applyMatrix4(model.clone().invert()).sub(sample);
      assert.ok(derived.distanceTo(exact)<1e-6);
    }
  }
});
