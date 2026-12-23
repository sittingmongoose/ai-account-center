import assert from 'node:assert/strict';
import test from 'node:test';
import { Raycaster, Vector3 } from 'three';
import { defaults } from '../hologram/projection.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';

test('the stereo positions follow both swinging burners after fitting the side view',t=>{
  const items=[{id:'d',label:'Dec 4',value:100,state:'measured',row:0,at:0}];
  const {stage,scene,display}=foldedWorld(t,{id:'daily',kind:'stack',items,max:100});
  const seat={x:0,y:314,z:223};
  const config={...defaults,mode:'duo',auto:true,tabletop:true,seat,angle:134.06,bendRadius:3.1*360/(Math.PI*45.94)};
  const fleet=['Sunrise balloon','Far balloon'].map(name=>scene.getObjectByName(name));
  for(const turn of [-50,0,50]) for(const x of [90,0,-90]) for(const t of [.13,7.23,23,38]){
    stage.frame(config,{...seat,x},1,t,true,16,{angle:turn*Math.PI/180});
    if(turn===-50 && x===90 && t===.13) assert.ok(stage.soundPan[0]<0);
    fleet.forEach((craft,i)=>{
      const phase=.89*t+i*3;
      const side=.133*Math.sin(phase),forward=.078*Math.sin(.73*phase+1.4);
      const origin=new Vector3(0,-7.44,0).addScaledVector(new Vector3(side,(side**2+forward**2)*.5,forward),1.58);
      const [u]=display(craft.localToWorld(origin));
      assert.ok(Math.abs(stage.soundPan[i]-(u*2-1))<.0001);
    });
  }
});

test('the sunrise pass and the distant balloon move in opposite parallax across the folded canyon',t=>{
  const items = Array.from({length:9},(_,at)=>({
    at,row:0,id:String(at),label:'Dec '+(at+1),value:100,state:'measured',
  }));
  const {stage,scene,size,display} = foldedWorld(t,{id:'daily',kind:'stack',items,max:100});
  const seat = {x:0,y:314,z:223};
  const config = {...defaults,mode:'duo',auto:true,tabletop:true,seat,angle:134.06,bendRadius:3.1*360/(Math.PI*45.94)};
  const fleet = ['Sunrise balloon','Far balloon'].map(name=>scene.getObjectByName(name));
  const shadows = scene.getObjectByName('Painted dunes').material.uniforms.aerostats.value;
  const point = new Vector3();
  const {position,panel} = fleet[0].geometry.attributes;
  for (const stripMm of [0,6]) {
    config.stripMm = stripMm;
    for (let time=0;time<=135;time+=3) {
      const centers = [];
      for (const x of [-90,0,90]) {
        stage.frame(config,{...seat,x},1,time,true,16);
        scene.updateMatrixWorld(true);
        centers.push(fleet.map((craft,i)=>{
          assert.ok(craft.visible);
          assert.deepEqual(shadows[i].toArray(),[...craft.position.toArray(),craft.scale.x]);
          let bottom = 0, basket = 1;
          for (let j=0;j<position.count;j++) {
            const [u,v] = display(point.fromBufferAttribute(position,j).applyMatrix4(craft.matrixWorld));
            if (!(u>0 && u<1 && v*size.height>size.top && v<.5-stripMm/(2*config.heightMm))) {
              assert.fail([craft.name,time,x,stripMm,u,v].join('/'));
            }
            if (panel.getX(j)===0) bottom = Math.max(bottom,v);
            if (panel.getX(j)===1) basket = Math.min(basket,v);
          }
          assert.ok(basket>bottom+(i ? 0 : 2)/size.height,craft.name+' silhouette at '+time);
          return display(craft.getWorldPosition(point))[0];
        }));
      }
      assert.ok(centers[0][0]>centers[2][0] && centers[0][1]<centers[2][1]);
      assert.ok(centers[0][0]-centers[2][0]+centers[2][1]-centers[0][1]>.08);
    }
  }
  for (const degrees of [-50,-30,30,50]) for (const time of [0,16,46,71]) for (const x of [-90,0,90]) {
    stage.frame(config,{...seat,x},1,time,true,16,{angle:degrees*Math.PI/180});
    scene.updateMatrixWorld(true);
    for (const [i,craft] of fleet.entries()) {
      assert.ok(craft.visible);
      assert.deepEqual(shadows[i].toArray(),[...craft.position.toArray(),craft.scale.x]);
      for (let j=0;j<position.count;j++) {
        const [u,v] = display(point.fromBufferAttribute(position,j).applyMatrix4(craft.matrixWorld));
        assert.ok(u>.068 && u<.932 && v*size.height>size.top && v<.5-3/config.heightMm,
          craft.name+' at '+[degrees,x,time,u,v]);
      }
    }
  }
});

test('the swifts climb above the selected spire even from the low seat',t=>{
  const items=[52,70,44,100,63,32,77].map((value,at)=>({
    at,row:0,id:String(at),label:'Dec '+(at+1),value,state:'measured',
  }));
  const {stage,scene}=foldedWorld(t,{id:'daily',kind:'stack',items,max:100},3);
  const seat={x:0,y:240,z:340};
  const config={...defaults,mode:'duo',auto:true,tabletop:true,seat,angle:134.06,bendRadius:3.1*360/(Math.PI*45.94)};
  const birds=scene.getObjectByName('Soaring swifts');
  const stones=scene.getObjectsByProperty('name','Navajo sandstone');
  assert.equal(stones.length,7);
  const point=new Vector3(),ray=new Raycaster(),p=birds.geometry.attributes.position;
  for (const x of [-32,0,32]) {
    const eye=new Vector3(x,seat.y,seat.z);
    stage.frame(config,eye,1,6.28,true,16);
    scene.updateMatrixWorld(true);
    for (let i=0;i<p.count;i++) {
      point.fromBufferAttribute(p,i).applyMatrix4(birds.matrixWorld);
      ray.far=eye.distanceTo(point);
      ray.set(eye,point.sub(eye).normalize());
      assert.equal(ray.intersectObjects(stones).length,0,'wing '+i+' from '+x);
    }
  }
});
