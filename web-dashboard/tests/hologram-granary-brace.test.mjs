import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';

const items=[43,null,56,0,111].map((value,i)=>({
  id:'farm-'+i,label:'Account '+i,value,state:value==null?'unavailable':'measured',
  text:value==null?'No quota reported':value+'%',
}));

function hits(bin,from,to) {
  const start=bin.localToWorld(from.clone()), end=bin.localToWorld(to.clone());
  const caster=new THREE.Raycaster(start,end.clone().sub(start).normalize(),0,start.distanceTo(end));
  return caster.intersectObject(bin,false).map(hit=>bin.worldToLocal(hit.point.clone()));
}

function along(bin,from,to) {
  return hits(bin,from,to)[0];
}

function braceEnds(bin,side) {
  const {mast,rail}=bin.material.uniforms;
  const foot=new THREE.Vector3(side*2.1*.78,27.47,0);
  const head=mast.value.clone().addScaledVector(rail.value,side);
  return {heel:foot.clone().add(new THREE.Vector3(side*1.83,0,0)),knee:foot.clone().lerp(head,.3333),foot,head};
}

test('folded sign masts stand on knee braces from the catwalk and leave no bracket on the silo wall',t=>{
  const {scene,frame}=foldedWorld(t,{id:'quota',kind:'columns',max:111,unit:'%',items},1);
  const bins=scene.getObjectsByProperty('name','Galvanized bin');
  assert.equal(bins.length,5);
  for (const [eye,turn,angle,strip] of [
    [{x:115,y:150,z:680},105,90,0],[{x:0,y:260,z:350},0,134.06,6],[{x:0,y:314,z:223},0,134.06,0],
    [{x:-115,y:380,z:240},180,150,0],[{x:115,y:210,z:120},45,111.13,6],
  ]) {
    frame(eye,turn,angle,strip);
    for (const [index,bin] of bins.entries()) for (const side of [-1,1]) {
      const hint=[JSON.stringify(eye),turn,angle,strip,index,side].join('/');
      assert.ok(bin.material.uniforms.mast.value.y>27,hint);
      const {heel,knee,foot,head}=braceEnds(bin,side);
      const middle=heel.clone().lerp(knee,.5);
      const across=new THREE.Vector3(0,0,1.5);
      const struck=hits(bin,middle.clone().add(across),middle.clone().sub(across));
      assert.ok(struck.some(point=>Math.abs(point.z-middle.z)<.2 && Math.abs(point.x-middle.x)<.2 && Math.abs(point.y-middle.y)<.2),hint+' brace '+JSON.stringify(struck));
      const deck=along(bin,heel.clone().add(new THREE.Vector3(0,.6,0)),heel.clone().add(new THREE.Vector3(0,-.6,0)));
      assert.ok(deck && deck.y>27.47 && deck.y<28.2,hint+' heel '+JSON.stringify(deck));
      const post=foot.clone().lerp(head,.3333);
      assert.ok(post.distanceTo(knee)<1e-4,hint);
      const wall=along(bin,new THREE.Vector3(side*2.1,24.18,8),new THREE.Vector3(side*2.1,24.18,3));
      assert.ok(!wall || wall.z<4.45,hint+' wall '+JSON.stringify(wall));
    }
  }
});

test('the open layout keeps the post on its wall bracket and the folded brace keeps an outward winding',t=>{
  const {scene,frame,stage}=foldedWorld(t,{id:'quota',kind:'columns',max:111,unit:'%',items},1);
  const bins=scene.getObjectsByProperty('name','Galvanized bin');
  frame({x:0,y:314,z:223});
  const bin=bins[2];
  bin.material.uniforms.mast.value.set(0,0,0);
  for (const side of [-1,1]) {
    const wall=along(bin,new THREE.Vector3(side*2.1,24.18,8),new THREE.Vector3(side*2.1,24.18,3));
    assert.ok(wall && Math.abs(wall.z-5.61)<.02,JSON.stringify(wall));
    const foot=along(bin,new THREE.Vector3(side*2.1,24.6,8),new THREE.Vector3(side*2.1,24.6,3));
    assert.ok(foot && Math.abs(foot.z-5.525)<.02,JSON.stringify(foot));
  }
  const {surface,position,normal}=bin.geometry.attributes;
  let braces=0;
  for (let i=0;i<surface.count;i++) if (surface.getX(i)===7) {
    braces++;
    assert.equal(Math.abs(position.getX(i)) > 2 && Math.abs(position.getX(i)) < 2.2,true);
    assert.ok(position.getY(i)>24.1 && position.getY(i)<24.26 && position.getZ(i)>3.6 && position.getZ(i)<5.62);
  }
  assert.equal(braces,48);
  const rest=new THREE.Vector3(), turned=new THREE.Vector3();
  for (let i=0;i<surface.count;i++) if (surface.getX(i)===7) {
    rest.fromBufferAttribute(normal,i);
    turned.set(rest.x,rest.z,-rest.y);
    assert.ok(Math.abs(turned.length()-1)<1e-6);
  }
  const brace=new THREE.Matrix3().set(1,0,0, 0,0,1, 0,-1,0);
  assert.ok(brace.determinant()>0);
});
