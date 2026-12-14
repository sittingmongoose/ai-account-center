import assert from 'node:assert/strict';
import test from 'node:test';
import { Matrix3, Vector3 } from 'three';
import { skyMotion } from '../../ios-app/Renderer/sky-motion.js';
import { exhibit } from './browser/optics/samples.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';

const seat={x:0,y:246,z:190};
const normal=new Vector3(0,.72,.694);
const cape=new Vector3(0,39,-28);

function coordinates(kind,ray,eye,u,fold,yaw) {
  const guide=eye.clone();
  if (kind==='heat') {
    guide.y-=u.waterLevel.value;
    guide.z+=47;
    return new Vector3(Math.asin(ray.x)+Math.asin(guide.normalize().x),
      Math.atan2(ray.y,-ray.z)+Math.atan2(guide.y,guide.z),0);
  }
  if (kind==='ring' || kind==='ribbon') {
    guide.sub(cape);
    return guide.addScaledVector(ray,-(30+guide.dot(normal))/ray.dot(normal)).normalize();
  }
  if (kind==='beams') {
    const axis=u.portAxis.value;
    const n=new Vector3(axis.x,0,axis.y);
    const local=ray.clone().applyAxisAngle(new Vector3(0,1,0),-yaw);
    guide.copy(u.eye.value);
    return guide.addScaledVector(local,(axis.z*(1-.635*axis.w)-guide.dot(n))/local.dot(n)).normalize();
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
          const target=coordinates(kind,ray,eye,u,fold,turn*Math.PI/180);
          const result=ray.clone().applyMatrix3(basis).normalize();
          if(kind==='deck'||kind==='heat')result.set(Math.asin(result.x)+data[9],Math.atan2(result.y,-result.z)+data[10],0);
          assert.ok(result.distanceTo(target)<1e-6,[kind,fold,turn,eye.x,result.toArray(),target.toArray()].join(' '));
        }
      }
    }
  });
}
