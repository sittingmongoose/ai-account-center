import assert from 'node:assert/strict';
import test from 'node:test';
import {Matrix3,Vector3} from 'three';
import {foldedWorld} from './fixtures/hologram-fold.mjs';
import {exhibit} from './browser/optics/samples.js';

const points=[[125.83,-4.915,228.352,142.099],[130.851,2,242,171],[126.02,15.64,247.1,180.62],[111.13,0,150,185],[147,0,335,260]];

function shore(angle,seat,level) {
  const tilt=(angle-90)*Math.PI/180;
  const n=new Vector3(0,Math.sin(tilt),Math.cos(tilt));
  const range=n.dot(seat);
  const forward=seat.clone().setX(0).sub(new Vector3(0,level,-47));
  const depth=forward.dot(n);
  forward.normalize();
  const projected=new Matrix3().set(
    1,-seat.x*n.y/depth,-seat.x*n.z/depth,
    0,forward.z,-forward.y,0,forward.y,forward.z
  );
  return {n,range,projected};
}

test('The sea and the sky keep the calibrated bearing at center through both off-axis seats and turns',t=>{
  const {frame,scene}=foldedWorld(t,exhibit('heat'));
  for (const [angle,...s] of points) {
    const seat=new Vector3(...s);
    for (const yaw of [0,28,90,190,280]) {
      frame(seat,yaw,angle,0,seat,7.61);
      const m=scene.getObjectByName('Atlantic swell').material.uniforms;
      const {projected}=shore(angle,seat,m.waterLevel.value);
      const linked=new Set();
      scene.traverse(o=>{if(o.material?.uniforms?.horizonRays)linked.add(o.material)});
      assert.ok(linked.size>=2);
      for (const item of linked) assert.equal(item.uniforms.horizonRays,m.horizonRays);
      for(const [i,v] of m.horizonRays.value.elements.entries())assert.ok(Math.abs(v-projected.elements[i])<1e-12);
    }
  }
});

test('Atlantic horizon remains behind the glass with under five percent lateral travel at the real seats',t=>{
  const {frame,scene}=foldedWorld(t,exhibit('heat'));
  for (const [angle,...s] of points) {
    const seat=new Vector3(...s);
    for (const yaw of [0,28,135,221]) {
      frame(seat,yaw,angle,0,seat,7.61);
      const m=scene.getObjectByName('Atlantic swell').material.uniforms;
      const {n,range,projected}=shore(angle,seat,m.waterLevel.value);
      const vector=new Vector3(14,54*n.z,-54*n.y).sub(seat);
      const source=vector.clone().applyMatrix3(projected);
      const sign=new Vector3(1,0,0);
      let depth;
      for(const x of [-20,20]){
        const eye=seat.clone().addScaledVector(sign,x);
        frame(eye,yaw,angle,0,seat,7.61);
        const bearing=source.clone().applyMatrix3(m.horizonRays.value.clone().invert());
        const spot=eye.clone().addScaledVector(bearing,-eye.dot(n)/bearing.dot(n));
        const slope=(spot.x-14)/x;
        assert.ok(slope>0 && slope<=(range>220?.05:.065),'horizon travel fraction '+slope+' at '+s);
        const d=slope*range/(1-slope);
        if(depth===undefined) depth=d;
        assert.ok(Math.abs(depth-d)<1e-7);
      }
      const target=seat.clone().addScaledVector(vector,1+depth/range);
      for (const [dx,dy,dz] of [[0,0,-8],[0,0,8],[30,-12,-21],[-37,15,16],[0,0,0]]) {
        const eye=seat.clone().add(new Vector3(dx,dy,dz));
        frame(eye,yaw,angle,0,seat,7.61);
        const aim=target.clone().sub(eye).applyMatrix3(m.horizonRays.value).normalize();
        assert.ok(aim.distanceTo(source.clone().normalize())<1e-10);
      }
    }
  }
});
