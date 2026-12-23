import assert from 'node:assert/strict';
import test from 'node:test';
import {Vector3,Vector4} from 'three';
import {foldedWorld} from './fixtures/hologram-fold.mjs';
import {exhibit} from './browser/optics/samples.js';

for (const [sceneName, meshName] of [['deck','Mist over Higashiyama'],['skyline','Outer boroughs'],['beams','Singapore Strait']]) {
  test(sceneName+' keeps distant relief positive and below a fifth of its original excess travel',t=>{
    const {frame,scene,display}=foldedWorld(t,exhibit(sceneName));
    for (const [opening,x,y,z] of [[130.851,2,242,171],[126.02,15.64,247.1,180.62]]) {
      const seat = new Vector3(x,y,z);
      for (const heading of [0,28,-60,121]) {
        frame(seat,heading,opening,0,seat);
        const mesh=scene.getObjectByName(meshName);
        const local=mesh.worldToLocal(seat.clone());
        const {scenicPlane,scenicLift}=mesh.material.uniforms;
        const lift=scenicLift.value;
        const plane=scenicPlane.value;
        const center=new Vector3(plane.x,0,plane.z).multiplyScalar(70);
        for(const ratio of [.85,1,1.19,1.6]){
          const original=local.clone().lerp(center,ratio);
          const p=new Vector4(...original.toArray(),1);
          const q=p.clone().addScaledVector(lift,Math.max(0,p.dot(plane)));
          const shaped=mesh.localToWorld(new Vector3(q.x,q.y,q.z).divideScalar(q.w));
          const source=mesh.localToWorld(original);
          if(ratio<=1){
            assert.ok(shaped.distanceTo(source)<1e-8);
            continue;
          }
          const pts=[mesh.localToWorld(center.clone()),source,shaped];
          const project=dx=>{
            frame(seat.clone().setX(seat.x+dx),heading,opening,0,seat);
            return pts.map(v=>display(v)[0]*110.93);
          };
          const left=project(-2),right=project(2);
          const [stage,old,actual]=right.map((v,i)=>v-left[i]);
          const residual=(actual-stage)/(old-stage);
          assert.ok(residual>.10 && residual<.20,'Residual above the stage is '+residual.toFixed(4)+' of original');
        }
      }
    }
  });
}
