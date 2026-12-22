import assert from 'node:assert/strict';
import test from 'node:test';
import { Matrix3, Vector3 } from 'three';
import { skyMotion } from '../../ios-app/Renderer/sky-motion.js';
import { exhibit } from './browser/optics/samples.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';

const seat={x:0,y:246,z:190};
const normal=new Vector3(0,.72,.694);
const cape=new Vector3(0,39,-28);
const anchoredDepth=11.25;

function glassNormal(fold) {
  const tilt=(fold-90)*Math.PI/180;
  return new Vector3(0,Math.sin(tilt),Math.cos(tilt));
}

function retiredDepth(fold,level) {
  return -glassNormal(fold).dot(new Vector3(0,level,-47));
}

function seaPlane(ray,eye,level,fold,depth,origin) {
  const n=glassNormal(fold);
  const shore=new Vector3(0,level,-47);
  const reference=new Vector3().copy(origin);
  const crossing=reference.clone().lerp(shore,(depth+n.dot(reference))/(n.dot(reference)-n.dot(shore)));
  const anchor=new Vector3(crossing.x,reference.y,reference.z);
  const at=-(depth+eye.dot(n))/ray.dot(n);
  const sight=eye.clone().addScaledVector(ray,at).sub(anchor).normalize();
  return new Vector3(Math.asin(sight.x),
    Math.atan2(sight.y,-sight.z)+Math.atan2(reference.y-shore.y,reference.z-shore.z),0);
}

function horizonLine(fold,level,origin,depth) {
  const n=glassNormal(fold);
  const shore=new Vector3(0,level,-47);
  const reference=new Vector3().copy(origin);
  return reference.lerp(shore,(depth+n.dot(reference))/(n.dot(reference)-n.dot(shore)));
}

function coordinates(kind,ray,eye,u,fold,yaw) {
  const guide=eye.clone();
  if (kind==='heat') return seaPlane(ray,eye,u.waterLevel.value,fold,anchoredDepth,seat);
  if (kind==='ring' || kind==='ribbon') {
    guide.sub(cape);
    return guide.addScaledVector(ray,-(30+guide.dot(normal))/ray.dot(normal)).normalize();
  }
  if (kind==='beams') {
    const axis=u.portAxis.value;
    const n=new Vector3(axis.x,0,axis.y);
    const local=ray.clone().applyAxisAngle(new Vector3(0,1,0),-yaw);
    guide.copy(u.eye.value);
    const meet=guide.addScaledVector(local,(axis.z*(1-.635*axis.w)-guide.dot(n))/local.dot(n));
    if(u.skySlope)meet.addScaledVector(u.skySlope.value,-meet.y);
    return meet.normalize();
  }
  const tilt=(fold-90)*Math.PI/180;
  const axis=new Vector3(0,Math.sin(tilt),Math.cos(tilt));
  const reach={skyline:34,deck:34,stack:32,columns:21}[kind];
  const plane=guide.addScaledVector(ray,-(guide.dot(axis)+reach)/ray.dot(axis)).sub(seat).normalize();
  if(kind==='stack')plane.applyAxisAngle(new Vector3(0,1,0),-yaw);
  if(kind!=='deck')return plane;
  const city=u.metropolis.value;
  const base=new Vector3().copy(seat).sub(city);
  const a=Math.asin(plane.x)+Math.atan2(base.x,base.z+113*city.w);
  const b=Math.atan2(plane.y,-plane.z)+Math.atan2(base.y,base.z+96*city.w);
  return new Vector3(a+(.39*Math.sin(yaw)+.14*(Math.cos(yaw)-1))/3.35,b,0);
}

for(const kind of ['heat','skyline','deck','stack','columns','ribbon','beams','ring']) {
  test(kind+' maps clear-depth history through the same scene as the seated sky',t=>{
    const sky=skyMotion(), {scene,frame}=foldedWorld(t,exhibit(kind));
    for(const fold of [108.7,124.303,136.78]) for(const turn of [0,34,165]) {
      for(const eye of [new Vector3().copy(seat),new Vector3(1,246,190.01),new Vector3(-80,215,210)]) {
        frame(eye,turn,fold,0,seat);
        const u=scene.children.find(o=>o.renderOrder===1000 && o.geometry?.type==='SphereGeometry').material.uniforms;
        const data=sky(kind,eye,u);
        assert.ok(data.every(Number.isFinite));
        const basis=new Matrix3().fromArray(data);
        assert.ok(basis.determinant()>1e-6);
        if(kind==='columns') {
          const bearing=u.stormCrown.value.clone().sub(eye).normalize();
          const deck=coordinates(kind,bearing,eye,u,fold,turn*Math.PI/180);
          assert.ok(Math.abs(data[9]-Math.atan2(deck.x,-deck.z))<1e-6);
          assert.ok(Math.abs(data[10]-Math.asin(deck.y))<1e-6);
        }
        for(const x of [-.18,0,.18]) {
          const ray=new Vector3(x,-.66,-.78).normalize();
          if(kind==='beams'){
            const water=scene.getObjectByName('Singapore Strait');
            const {viewer,portAxis,swing,eye:origin,skySlope}=water.material.uniforms;
            assert.ok(viewer.value.distanceTo(water.parent.worldToLocal(eye.clone()))<1e-6);
            assert.equal(origin,u.eye);
            assert.equal(skySlope,u.skySlope);
            assert.equal(portAxis,u.portAxis);
            assert.equal(swing,u.swing);
            const legacy={eye:viewer,portAxis,swing};
            const old=coordinates(kind,ray,eye,legacy,fold,turn*Math.PI/180);
            const plain=new Matrix3().fromArray(sky(kind,eye,legacy));
            assert.ok(plain.determinant()>1e-6 && ray.clone().applyMatrix3(plain).normalize().distanceTo(old)<1e-6);
          }
          const target=coordinates(kind,ray,eye,u,fold,turn*Math.PI/180);
          const result=ray.clone().applyMatrix3(basis).normalize();
          if(kind==='deck'||kind==='heat')result.set(Math.asin(result.x)+data[9],Math.atan2(result.y,-result.z)+data[10],0);
          assert.ok(result.distanceTo(target)<1e-6,[kind,fold,turn,eye.x,result.toArray(),target.toArray()].join(' '));
          if(kind==='heat') {
            const level=u.waterLevel.value, seated=eye.distanceTo(seat)===0;
            const retired=seaPlane(ray,eye,level,fold,retiredDepth(fold,level),seat);
            const shifted=seaPlane(ray,eye,level,fold,anchoredDepth+.5,seat);
            if(seated) {
              assert.ok(result.distanceTo(retired)<1e-6 && result.distanceTo(shifted)<1e-6);
            } else {
              assert.ok(result.distanceTo(retired)>=1e-6,'retired shore still matches at '+[fold,turn,eye.x]);
              assert.ok(result.distanceTo(shifted)>=1e-6,'depth fault undetected at '+[fold,turn,eye.x]);
            }
          }
        }
      }
    }
  });
}

test('The light, cliffs and swell keep one horizon and one scale through a seated lean',t=>{
  const sky=skyMotion(), {scene,frame}=foldedWorld(t,exhibit('heat'));
  for(const fold of [108.7,126.02,136.78]) {
    const rotation=(fold-90)*Math.PI/180;
    const axis=new Vector3(0,Math.sin(rotation),Math.cos(rotation));
    const up=new Vector3(0,axis.z,-axis.y);
    const fixed=new Vector3().copy(seat);
    const samples=[];
    for(const distance of [0,8,-8]) {
      const eye=fixed.clone().setLength(fixed.length()+distance);
      frame(eye,0,fold,0,seat);
      const u=scene.children.find(o=>o.renderOrder===1000 && o.geometry?.type==='SphereGeometry').material.uniforms;
      const data=sky('heat',eye,u);
      const basis=new Matrix3().fromArray(data);
      const level=u.waterLevel.value;
      const pole=horizonLine(fold,level,seat,anchoredDepth);
      const retired=new Vector3(0,level,-47);
      const shifted=horizonLine(fold,level,seat,anchoredDepth+.5);
      const line=point=>{
        const r=point.clone().sub(eye).applyMatrix3(basis).normalize();
        return [Math.asin(r.x)+data[9],Math.atan2(r.y,-r.z)+data[10]];
      };
      for(const x of [-70,0,70]) {
        assert.ok(Math.abs(line(pole.clone().setX(x))[1])<1e-6);
        const drift=[retired,shifted].map(point=>Math.abs(line(point.clone().setX(x))[1]));
        if(distance===0) assert.ok(drift.every(d=>d<1e-6));
        else assert.ok(drift.every(d=>d>=1e-6),'lean fault undetected '+drift+' at '+fold);
      }
      const clouds=up.clone().multiplyScalar(53);
      const span=line(clouds.clone().setX(34))[0]-line(clouds.clone().setX(-34))[0];
      samples.push(span);
    }
    const change=Math.abs(samples[1]-samples[2])/samples[0];
    assert.ok(change<.012,'Distant sky enlarged by '+(change*100).toFixed(3)+'% at '+fold);
  }
});

test('The Atlantic horizon follows the anchored sea plane at off-axis seats, turns and leans',t=>{
  const sky=skyMotion(), {scene,frame}=foldedWorld(t,exhibit('heat'));
  const seats=[[124.8481,.279,226.632,144.13],[125.83,-4.915,228.352,142.099],[130.851,2,242,171],[126.02,15.64,247.1,180.62],[111.13,0,150,185],[147,0,335,260]];
  for(const [fold,...s] of seats) {
    const origin=new Vector3(...s);
    for(const turn of [0,28,190]) for(const lean of [[0,0,0],[8,0,0],[-8,0,0],[0,0,8],[30,-12,-21]]) {
      const eye=origin.clone().add(new Vector3(...lean));
      frame(eye,turn,fold,0,origin);
      const u=scene.children.find(o=>o.renderOrder===1000 && o.geometry?.type==='SphereGeometry').material.uniforms;
      const data=sky('heat',eye,u), basis=new Matrix3().fromArray(data), level=u.waterLevel.value;
      assert.ok(data[11]>0 && data[9]===0 && data[10]===0 && basis.determinant()>1e-6);
      const seated=lean.every(v=>v===0);
      for(const x of [-.18,0,.18]) {
        const ray=new Vector3(x,-.66,-.78).normalize();
        const r=ray.clone().applyMatrix3(basis).normalize();
        const result=new Vector3(Math.asin(r.x),Math.atan2(r.y,-r.z),0);
        assert.ok(result.distanceTo(seaPlane(ray,eye,level,fold,anchoredDepth,origin))<1e-6,[fold,turn,lean,x].join(' '));
        const faults=[retiredDepth(fold,level),anchoredDepth+.5].map(d=>result.distanceTo(seaPlane(ray,eye,level,fold,d,origin)));
        if(seated) assert.ok(faults.every(d=>d<1e-6));
        else assert.ok(faults.every(d=>d>=1e-6),'fault undetected '+faults+' at '+[fold,turn,lean,x]);
      }
      const pole=horizonLine(fold,level,origin,anchoredDepth);
      for(const x of [-70,0,70]) {
        const r=pole.clone().setX(x).sub(eye).applyMatrix3(basis).normalize();
        assert.ok(Math.abs(Math.atan2(r.y,-r.z))<1e-6);
      }
    }
  }
});

test('The photographed seat keeps the measured sideways horizon travel through an 8 mm lean',t=>{
  const {scene,frame}=foldedWorld(t,exhibit('heat'));
  const fold=124.8481, origin=new Vector3(.279,226.632,144.13), n=glassNormal(fold);
  const spots=[-8,8].map(x=>{
    const eye=origin.clone().setX(origin.x+x);
    frame(eye,0,fold,0,origin);
    const u=scene.getObjectByName('Atlantic swell').material.uniforms;
    const bearing=new Vector3(0,0,-1).applyMatrix3(u.horizonRays.value.clone().invert());
    return eye.clone().addScaledVector(bearing,-eye.dot(n)/bearing.dot(n));
  });
  const level=scene.getObjectByName('Atlantic swell').material.uniforms.waterLevel.value;
  const travel=depth=>16*depth/(n.dot(origin)+depth);
  const rendered=spots[1].x-spots[0].x;
  assert.ok(Math.abs(rendered-travel(anchoredDepth))<1e-6,'rendered travel '+rendered);
  assert.ok(Math.abs(rendered-.695)<.01,'photographed .695 mm, rendered '+rendered);
  assert.ok(Math.abs(travel(retiredDepth(fold,level))-2.157)<.01,'retired shore estimate '+travel(retiredDepth(fold,level)));
  assert.ok(Math.abs(spots[1].y-spots[0].y)<1e-6 && Math.abs(spots[1].z-spots[0].z)<1e-6);
});
