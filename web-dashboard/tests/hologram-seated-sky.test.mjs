import assert from 'node:assert/strict';
import test from 'node:test';
import { Vector3 } from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { skyPlane } from '../hologram/worlds/firmament.js';

const seat = {x:0,y:314,z:223};

for (const kind of ['skyline','deck']) {
  test(kind+' holds its panoramic wall on the glass as the viewer leans, keeping the reflection and the optional recess aligned',t=>{
    const reference={x:-18,y:400,z:382};
    for (const deepSpace of [false,true]) {
      const {frame,scene}=foldedWorld(t,exhibit(kind),0,'cinematic',{viewResponse:'window',deepSpace});
      for (const fold of [110,125,141]) {
        const tilt=(fold-90)*Math.PI/180;
        const normal=new Vector3(0,Math.sin(tilt),Math.cos(tilt));
        const glass=new Vector3(-17,35*normal.z,-35*normal.y);
        for (const turn of [0,70,173]) {
          let initial;
          for (const eye of [reference,{x:-63,y:348,z:359},{x:-63,y:465,z:367},{x:24,y:300,z:239}]) {
            frame(eye,turn,fold,0,reference);
            let sky;
            scene.traverse(o=>{if(o.material?.uniforms?.skyAxis && o.name!=='Rain garden') sky=o.material.uniforms;});
            const {skyOffset,skyAxis}=sky;
            const depth=1/skyAxis.value.length()-normal.dot(eye);
            if(deepSpace) assert.ok(depth>34);
            else assert.ok(Math.abs(depth)<1e-6,`Backdrop moves on its own at depth ${depth} mm`);
            const ray=glass.clone().addScaledVector(normal,-depth).sub(eye);
            ray.addScaledVector(skyOffset.value,-ray.y*skyAxis.value.x-ray.z*skyAxis.value.y).normalize();
            initial ??= ray.clone();
            assert.ok(ray.distanceTo(initial)<1e-6);
            if(kind==='skyline') {
              const street=scene.getObjectByName('Rain garden').material.uniforms;
              for(const k of ['skyAxis','skyOffset','metropolis','heading','outlook']) assert.deepEqual(street[k].value,sky[k].value,k);
            }
          }
        }
      }
    }
  });
}

for (const [kind,distance] of [['columns',21],['skyline',34],['stack',32],['deck',34]]) {
  test(kind+' keeps its horizon on a finite plane behind the upper pane during leans and turns', t=>{
    const {frame,scene} = foldedWorld(t,exhibit(kind));
    for (const fold of [111.13,121.71,134.06]) {
      const angle = (fold-90)*Math.PI/180;
      const normal = new Vector3(0,Math.sin(angle),Math.cos(angle));
      const summit = new Vector3(17,39*normal.z,-39*normal.y).addScaledVector(normal,-distance);
      const bearing = summit.clone().sub(seat);
      for (const yaw of [0,56,135,240,294]) {
        let relief;
        for (const [x,y,z] of [[0,314,223],[90,314,223],[-90,314,223],[-24,344,205],[32,284,241]]) {
          const eye = {x,y,z};
          frame(eye,yaw,fold,0,seat);
          let sky;
          scene.traverse(o=>{if(o.material?.uniforms?.skyAxis && o.name!=='Rain garden') sky=o.material;});
          const {skyOffset,skyAxis} = sky.uniforms;
          const ray = summit.clone().sub(eye);
          const through = ray.y*skyAxis.value.x + ray.z*skyAxis.value.y;
          ray.addScaledVector(skyOffset.value,-through);
          assert.ok(ray.distanceTo(bearing)<1e-6);
          const motion = distance/(normal.dot(eye)+distance);
          assert.ok(motion>.025 && motion<.12);
          if(kind==='skyline') {
            const street=scene.getObjectByName('Rain garden').material.uniforms;
            for(const key of ['skyOffset','skyAxis','metropolis','heading','outlook'])
              assert.deepEqual(street[key].value,sky.uniforms[key].value,key);
            const ground=new Vector3(33,0,-104).sub(eye);
            const aerial=ground.clone().normalize();
            for(const [d,{skyOffset,skyAxis}] of [[ground,street],[aerial,sky.uniforms]]) {
              const v=skyAxis.value;
              d.addScaledVector(skyOffset.value,-d.y*v.x-d.z*v.y).normalize();
            }
            assert.ok(ground.distanceTo(aerial)<1e-6);
          }
          if(kind==='stack') {
            const scale=scene.getObjectByName('Painted dunes').material.uniforms.foreshorten.value;
            relief ??= scale;
            assert.equal(scale,relief);
          }
        }
      }
    }
  });
}

test('the flat preview clears the folded sky transform on the same material',()=>{
  const sky = skyPlane();
  const phase = {passes:[{camera:{position:new Vector3(50,310,240)}}], config:{seat,mode:'duo',angle:134.06}};
  sky.place(phase,32);
  assert.ok(sky.uniforms.skyOffset.value.length()>50);
  phase.config.mode='flat';
  sky.place(phase,32);
  assert.equal(sky.uniforms.skyOffset.value.length(),0);
  assert.equal(sky.uniforms.skyAxis.value.length(),0);
});

test('the upper funnel stays attached to the cloud and the foot stays planted during a seated lean',t=>{
  const {frame,scene,display,size,stage}=foldedWorld(t,exhibit('columns'));
  size.top=size.height*2/17;
  size.bottom=size.height*.86;
  stage.resize();
  for(const opening of [112,122,134.06,145]) for(const yaw of [-38,0,38,90,180]){
    let previous,stationary;
    for(const x of [-75,0,75]){
      frame({...seat,x},yaw,opening,0,seat);
      const mesh=scene.getObjectByName('Supercell');
      const {bank,profile}=mesh.material.uniforms;
      const {data,width}=profile.value.image;
      const point=h=>{
        const i=Math.round(h/82*(width-1))*4;
        const p=new Vector3(4+28*data[i]/255,h,-36+8*data[i+1]/255);
        return mesh.localToWorld(p.addScaledVector(bank.value,h));
      };
      const world=[point(1),point(23.75),point(53),point(64)];
      if(stationary) world.forEach((p,i)=>assert.ok(p.distanceTo(stationary[i])<1e-5));
      stationary=world;
      if(Math.abs(yaw)>38) continue;
      let sky;
      scene.traverse(o=>{if(o.material?.uniforms?.stormCrown) sky=o.material.uniforms;});
      const axis=mesh.localToWorld(new Vector3(12,53,-32).addScaledVector(bank.value,53));
      assert.ok(axis.distanceTo(sky.stormCrown.value)<1e-5);
      if(yaw!==0) continue;
      const positions=world.map(p=>display(p)[0]*110.93);
      previous??=positions;
      const limits=[1.2,.9,2.4,2.9];
      positions.forEach((v,i)=>assert.ok(Math.abs(v-previous[i])<limits[i],opening+' degrees, sample '+i));
    }
  }
});
