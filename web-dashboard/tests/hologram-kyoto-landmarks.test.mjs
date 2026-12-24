import assert from 'node:assert/strict';
import test from 'node:test';
import { MathUtils, Vector3, Vector4 } from 'three';
import { exhibit } from './browser/optics/samples.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';

const seat=new Vector3(0.279,226.632,144.130);
const measured=124.8481;
const landmarks=['Five storeys of Yasaka','Hillside temple'];

function glassOf(opening){
  const tilt=MathUtils.degToRad(opening-90);
  return new Vector3(0,Math.sin(tilt),Math.cos(tilt));
}

function streetPoint(mesh,x,y,z){
  const {x:a,y:b,z:slope,w:advance}=mesh.material.uniforms.vista.value;
  const back=x*a+z*b;
  return new Vector4(x+a*advance*back,y*(slope>0?1.18:1),z+b*advance*back,1+slope*back);
}

function corners(mesh){
  const box=mesh.geometry.boundingBox;
  return Array.from({length:8},(_,i)=>streetPoint(mesh,i&1?box.max.x:box.min.x,i&2?box.max.y:box.min.y,i&4?box.max.z:box.min.z));
}

function world(mesh,q){
  const p=q.clone().applyMatrix4(mesh.matrixWorld);
  return new Vector3(p.x,p.y,p.z).divideScalar(p.w);
}

function kyoto(t){
  return foldedWorld(t,exhibit('deck'),2,'cinematic',{gentle:true});
}

test('Distant Kyoto landmarks stand on the ground that the hills share at their support',t=>{
  const {frame,scene}=kyoto(t);
  for(const turn of [0,28]){
    frame(seat,turn,measured,0,seat,7.61);
    for(const name of landmarks){
      const mesh=scene.getObjectByName(name);
      if(!mesh.visible) continue;
      const {scenicLift:{value:lift},scenicPlane:{value:plane}}=mesh.material.uniforms;
      const box=mesh.geometry.boundingBox;
      const center=box.getCenter(new Vector3());
      const ground=streetPoint(mesh,center.x,box.min.y,center.z);
      mesh.updateMatrix();
      const placed=ground.clone().applyMatrix4(mesh.matrix);
      const rest=placed.clone();
      const keep=mesh.userData.recession??1;
      const local=new Vector3(lift.x,lift.y,lift.z).divideScalar(lift.w);
      const before=new Vector3(rest.x,rest.y,rest.z).divideScalar(rest.w).sub(local).divideScalar(keep).add(local);
      const shared=new Vector4(before.x,before.y,before.z,1);
      shared.addScaledVector(lift,Math.max(0,shared.dot(plane)));
      shared.divideScalar(shared.w);
      const after=new Vector3(rest.x,rest.y,rest.z).divideScalar(rest.w);
      assert.ok(after.distanceTo(new Vector3(shared.x,shared.y,shared.z))<1e-6,`${name} at ${turn} degrees left its support by ${after.distanceTo(new Vector3(shared.x,shared.y,shared.z))}`);
      assert.ok(keep<1,`${name} at ${turn} degrees kept ${keep}`);
    }
  }
});

test('Distant Kyoto landmarks keep the seated photograph, stay rigid and move less for small leans',t=>{
  const {frame,scene}=kyoto(t);
  for(const turn of [0,28]){
    frame(seat,turn,measured,0,seat,7.61);
    const glass=glassOf(measured),h=seat.dot(glass);
    for(const name of landmarks){
      const mesh=scene.getObjectByName(name);
      if(!mesh.visible) continue;
      const keep=mesh.userData.recession??1;
      const local=mesh.parent.worldToLocal(seat.clone());
      const travel=[];
      for(const q of corners(mesh)){
        const anchored=world(mesh,q);
        const rigid=new Vector3(q.x,q.y,q.z).divideScalar(q.w).applyMatrix4(mesh.matrix).sub(local).divideScalar(keep).add(local).applyMatrix4(mesh.parent.matrixWorld);
        const a=anchored.clone().sub(seat).normalize(),b=rigid.clone().sub(seat).normalize();
        assert.ok(a.distanceTo(b)<1e-9,`${name} corner left its seated sightline by ${a.distanceTo(b)}`);
        const depth=-anchored.dot(glass),old=-rigid.dot(glass);
        travel.push([16*depth/(h+depth),16*old/(h+old)]);
      }
      const median=k=>{
        const v=travel.map(r=>r[k]).sort((x,y)=>x-y);
        return (v[3]+v[4])/2;
      };
      assert.ok(median(0)<(turn?1:.8)*median(1),`${name} at ${turn} degrees travels ${median(0)} mm against ${median(1)} mm`);
    }
  }
});

test('Anchoring never pushes a distant landmark through the upper glass at any opening',t=>{
  const {frame,scene}=kyoto(t);
  for(const opening of [90,105,124.8481,140,150]) for(const turn of [0,28,-35]){
    frame(seat,turn,opening,0,seat,7.61);
    const glass=glassOf(opening);
    for(const name of landmarks){
      const mesh=scene.getObjectByName(name);
      const keep=mesh.userData.recession??1;
      const local=mesh.parent.worldToLocal(seat.clone());
      for(const q of corners(mesh)){
        const anchored=-world(mesh,q).dot(glass);
        const rigid=-new Vector3(q.x,q.y,q.z).divideScalar(q.w).applyMatrix4(mesh.matrix).sub(local).divideScalar(keep).add(local).applyMatrix4(mesh.parent.matrixWorld).dot(glass);
        if(rigid>=0) assert.ok(anchored>=-1e-9,`${name} crossed the glass by ${-anchored} at ${opening} and ${turn}`);
        else assert.equal(keep,1);
      }
    }
  }
});

test('A turned view keeps the hills, houses and terraces on the shared map',t=>{
  const {frame,scene}=kyoto(t);
  frame(seat,-35,measured,0,seat,7.61);
  for(const name of ['Machiya and shoji','Higashiyama terraces','Mist over Higashiyama']){
    const mesh=scene.getObjectByName(name);
    assert.ok(mesh.position.lengthSq()===0&&mesh.scale.x===1&&mesh.userData.recession===undefined,name);
  }
});
