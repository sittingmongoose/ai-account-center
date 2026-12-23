import test from 'node:test';
import assert from 'node:assert/strict';
import { Box3, Matrix4, Ray, Vector3 } from 'three';
import { exhibit } from './browser/optics/samples.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { hornPeriod } from '../hologram/worlds/tug-clock.js';
import { surface } from '../hologram/worlds/port-light.js';
import { terminal } from './fixtures/harbor-terminal.mjs';

const seats=[
  [130.851,new Vector3(17.143,228.392,138.96)],
  [126.02,new Vector3(15,247,182)],
];

function harbor(t) {
  const chart=exhibit('beams');
  const view=foldedWorld(t,chart);
  Object.assign(view.size,{width:939,height:1335,top:157,bottom:1148});
  view.stage.resize();
  const get=name=>view.scene.getObjectByName(name);
  const water=get('Singapore Strait');
  return {...view,chart,root:water.parent,water,yard:terminal(view.scene),
    tug:get('Harbor tug'),ship:get('Strait feeder'),rows:view.scene.getObjectsByProperty('name','Mooring berth')};
}

const step=72, size=step*3;
const levels=[1,3,5,8,12];

function surfaces(view,opening,eye,yaw) {
  const {root,display}=view;
  const offset=(.5-display(new Vector3(0,0,8))[1])*157.72+8;
  const floor=8+offset;
  const rigid=new Float64Array(size*size),labels=new Float64Array(size*size);
  const pos=new Vector3(), matrix=new Matrix4(), vertex=new Float64Array(3*32);
  const inverse=root.matrixWorld.clone().invert();
  const axis=view.water.material.uniforms.portAxis.value;
  function project(mesh,buffer) {
    const {index,attributes:{position,section},drawRange}=mesh.geometry;
    const points=position.count>32 ? new Float64Array(3*position.count) : vertex;
    const last=mesh.isInstancedMesh ? index.count : Math.min(index.count,drawRange.start+drawRange.count);
    for(let i=0;i<(mesh.count??1);i++){
      const kind=section?.getX(i);
      if(kind<0 || kind===surface.horizon) continue;
      if(mesh.isInstancedMesh) {
        mesh.getMatrixAt(i,matrix);
        if(kind===54||kind===56) matrix.elements[12]+=mesh.material.uniforms.transfer.value[matrix.elements[14]>-29.94?'x':'y'];
        matrix.premultiply(mesh.matrixWorld).premultiply(inverse);
      } else matrix.copy(mesh.matrixWorld);
      for(let j=0;j<position.count;j++){
        pos.fromBufferAttribute(position,j);
        if(kind===surface.hull) pos.z*=section.getY(i)*(.5-pos.x)+section.getZ(i)*(.5+pos.x);
        pos.applyMatrix4(matrix);
        if(mesh.isInstancedMesh){
          const bend=axis.w*Math.max(0,pos.x*axis.x+pos.z*axis.y-.365*axis.z);
          pos.x-=bend*axis.x;
          pos.z-=bend*axis.y;
          pos.applyMatrix4(root.matrixWorld);
        }
        const scale=eye.y/(eye.y-pos.y);
        points[3*j]=((pos.x-eye.x)*scale+eye.x+34)*size/68-.5;
        points[3*j+1]=((pos.z-eye.z)*scale+eye.z-floor)*size/52-.5;
        points[3*j+2]=pos.y*scale;
      }
      for(let k=drawRange.start;k<last;k+=3){
        const a=index.getX(k)*3,b=index.getX(k+1)*3,c=index.getX(k+2)*3;
        const x=points[a],z=points[a+1],x1=points[b],z1=points[b+1],x2=points[c],z2=points[c+1];
        const left=Math.max(0,Math.ceil(Math.min(x,x1,x2))),right=Math.min(size-1,Math.floor(Math.max(x,x1,x2)));
        const back=Math.max(0,Math.ceil(Math.min(z,z1,z2))),front=Math.min(size-1,Math.floor(Math.max(z,z1,z2)));
        if(left>right||back>front) continue;
        const u=x1-x,v=z1-z,r=x2-x,s=z2-z,area=u*s-v*r;
        if(Math.abs(area)<1e-11) continue;
        for(let line=back;line<=front;line++) for(let col=left;col<=right;col++){
          const one=((col-x)*s-(line-z)*r)/area,two=(u*(line-z)-v*(col-x))/area;
          if(one<0||two<0||one+two>1) continue;
          const depth=(1-one-two)*points[a+2]+one*points[b+2]+two*points[c+2];
          const key=col+line*size;
          buffer[key]=Math.max(buffer[key],eye.y*depth/(eye.y+depth));
        }
      }
    }
  }
  for(const mesh of [view.yard,view.ship,view.tug,...view.rows,...root.children.filter(n=>n.name==='Lattice crane')]) project(mesh,rigid);
  for(const mesh of view.rows) for(const sign of mesh.parent.children.slice(1)) project(sign,labels);
  const heights=Object.fromEntries(levels.map(l=>[l,Array(9).fill(0)]));
  const mask=Array(9).fill(0);
  const checks=[];
  for(let i=0;i<rigid.length;i++) {
    const x=i%size,z=Math.floor(i/size),cell=Math.floor(x/step)+3*Math.floor(z/step);
    if(labels[i]>rigid[i]) {mask[cell]++;continue;}
    for(const h of levels) if(rigid[i]>h) heights[h][cell]++;
    if(rigid[i]>0 && i%113===0) {
      const point=new Vector3((x+.5)*68/size-34,0,floor+(z+.5)*52/size).lerp(eye,rigid[i]/eye.y);
      checks.push({point,x:(x+.5)*68/size-34,z:8+(z+.5)*52/size});
    }
  }
  let worst=0;
  const anchor=root.matrixWorld.clone();
  for(const lean of [-8,8,0]) {
    const from=eye.clone();
    from.x+=lean;
    view.frame(from,yaw,opening,0,eye,0,false);
    assert.ok(root.matrixWorld.equals(anchor));
    for(const check of checks) {
      const [u,v]=display(check.point);
      const x=(u-.5)*110.93;
      worst=Math.max(worst,Math.abs((v-.5)*157.72-check.z));
      if(lean===0)worst=Math.max(worst,Math.abs(x-check.x));
      if(lean<0)check.left=x;
      if(lean>0) {
        const shift=x-check.left;
        worst=Math.max(worst,Math.abs(-eye.y*shift/(16-shift)-check.point.y));
      }
    }
  }
  assert.ok(checks.length>100 && worst<1e-8,String(worst));
  const share=value=>Math.round(value*1000/(step*step))/10;
  for(const h of levels) heights[h]=heights[h].map(share);
  return {opening,yaw,samples:rigid.length,checks:checks.length,worst,mask:mask.map(share),heights};
}

test('Mounted waterline and raised silhouettes span each third of the near basin',t=>{
  const view=harbor(t);
  const measurements=[];
  for(const [opening,eye] of seats)for(const yaw of [0,28]) {
    view.frame(eye,yaw,opening,0,eye,0,false);
    const report=surfaces(view,opening,eye,yaw);
    t.diagnostic(JSON.stringify(report));
    measurements.push(report);
  }
  for(const {heights} of measurements) {
    assert.ok(heights[5].slice(6).every(v=>v>=25),'Near third over 5 mm '+heights[5].slice(6));
    assert.ok(heights[5].every(v=>v>=25),'All cells over 5 mm '+heights[5]);
    assert.ok(heights[8].every(v=>v>10));
    assert.ok(heights[1].slice(6).every(v=>v<78),'Open water between docks');
  }
});

test('Both mounts keep the two readings and working deck visible from each side of the seat',t=>{
  const {frame,display,stage,yard,rows,chart}=harbor(t);
  const hit=new Vector3(),ray=new Ray(),matrix=new Matrix4();
  const cube=new Box3(new Vector3(-.5,-.5,-.5),new Vector3(.5,.5,.5));
  const obstacles=[];
  const section=yard.geometry.attributes.section;
  for(let i=0;i<yard.count;i++) {
    if(section.getX(i)<0)continue;
    yard.getMatrixAt(i,matrix);
    const box=cube.clone().applyMatrix4(matrix);
    if(box.max.x> -76&&box.min.x<76&&box.max.z> -26)obstacles.push(i);
  }
  let picks=0,rays=0;
  for(const [opening,seat] of seats)for(const yaw of [0,28,90,180,270,332]){
    for(const lean of [-8,8]){
      const eye=seat.clone();
      eye.x+=lean;
      frame(eye,yaw,opening,0,seat,4.46,true);
      const blockers=[];
      for(const i of obstacles){
        yard.getMatrixAt(i,matrix);
        matrix.premultiply(yard.matrixWorld);
        blockers.push(cube.clone().applyMatrix4(matrix));
      }
      for(const [i,berth] of rows.entries()){
        const points=[berth.localToWorld(new Vector3(berth.parent.children[2].position.x-6.03,2.19,0))];
        for(const sign of berth.parent.children.slice(1)) {
          const center=sign.getWorldPosition(new Vector3());
          assert.equal(stage.point(...display(center))?.item.id,chart.items[i].id);
          picks++;
          for(const side of [-.48,.48])for(const end of [-1.24,1.24]){
            points.push(sign.localToWorld(new Vector3(side*sign.geometry.parameters.width,end,0)));
          }
        }
        for(const target of points){
          ray.origin.copy(eye);
          ray.direction.subVectors(target,eye).normalize();
          for(const box of blockers) {
            if(box.max.y<target.y)continue;
            if(ray.intersectBox(box,hit))assert.ok(hit.distanceToSquared(eye)>target.distanceToSquared(eye));
          }
          rays++;
        }
      }
    }
  }
  t.diagnostic(JSON.stringify({picks,rays}));
});

test('A frozen frame restores the berth, tug, pontoon and reflected lights together',t=>{
  const {frame,yard,tug,water}=harbor(t);
  const [opening,seat]=seats[0];
  assert.ok(water.material.uniforms.quayPose,'Shared motion for floating dock and reflected lights');
  assert.equal(yard.material.uniforms.quayPose,water.material.uniforms.quayPose);
  const state=()=>[tug.matrixWorld.toArray(),yard.instanceMatrix.array.slice(),
    water.material.uniforms.quayPose.value.toArray(),yard.material.uniforms.davits.value.toArray()];
  frame(seat,28,opening,0,seat,0,false);
  const still=state();
  frame(seat,28,opening,0,seat,6.7,true);
  const passing=state();
  for(let i=0;i<still.length;i++)assert.notDeepEqual(passing[i],still[i]);
  frame(seat,28,opening,0,seat,9,false);
  assert.deepEqual(state(),still);
  frame(seat,28,opening,0,seat,46,false);
  assert.deepEqual(state(),still);
});

test('The tug cabin and feeder bridge keep clear sightlines inside the working basin',t=>{
  const {frame,yard,root,tug,ship}=harbor(t);
  const pose=new Matrix4(),start=new Vector3(),end=new Vector3(),hit=new Vector3();
  const ray=new Ray();
  const cube=new Box3(new Vector3(-.5,-.5,-.5),new Vector3(.5,.5,.5));
  const obstacles=[];
  const section=yard.geometry.attributes.section;
  let checks=0,feederChecks=0;
  const cabin=[[0,1.7,0],[0,1.2,0],[.61,1.27,0]];
  const bridge=[[-10.45,5.62],[-8.8,5.81],[-12,5.81]];
  const cargo=[[-14,2.3],[13.48,4.59],[11.5,2.4],[-6,4],[0,4],[6,4]];
  for(const [opening,seat] of seats)for(const yaw of [28,-28,-55,...Array.from({length:36},(_,i)=>180-10*i)])for(const lean of [-8,8]){
    const eye=seat.clone();
    eye.x+=lean;
    for(let i=0;i<72;i++){
      const time=hornPeriod*i/72;
      frame(eye,yaw,opening,0,seat,time,true);
      if(!i){
        obstacles.length=0;
        for(let id=0;id<yard.count;id++){
          if(section.getX(id)<0)continue;
          yard.getMatrixAt(id,pose);
          pose.premultiply(yard.matrix);
          const box=cube.clone().applyMatrix4(pose);
          if(box.min.z>15&&box.min.x<38&&box.max.x> -70)obstacles.push({box,id});
        }
      }
      const updated=yard.instanceMatrix.updateRanges;
      for(const {id,box} of obstacles) {
        if(updated.length&&id*16<updated[0].start)continue;
        yard.getMatrixAt(id,pose);
        box.copy(cube).applyMatrix4(pose.premultiply(yard.matrix));
      }
      start.copy(eye);
      root.worldToLocal(start);
      function visible(vessel,a,b,c) {
        end.set(a,b,c).applyMatrix4(vessel.matrix);
        ray.origin.copy(start);
        ray.direction.subVectors(end,start).normalize();
        for(const {box,id} of obstacles){
          if(box.max.y<end.y || !ray.intersectBox(box,hit) || hit.distanceToSquared(start)>=end.distanceToSquared(start))continue;
          yard.getMatrixAt(id,pose);
          pose.premultiply(yard.matrix).invert();
          const local=ray.clone().applyMatrix4(pose);
          assert.ok(!local.intersectBox(cube,hit)||hit.distanceToSquared(local.origin)>end.clone().applyMatrix4(pose).distanceToSquared(local.origin),
            JSON.stringify({opening,yaw,lean,time,id,a,b,c,vessel:vessel.name,box}));
        }
      }
      for(const point of cabin){
        visible(tug,...point);
        checks++;
      }
      if(i===0) {
        const features=[0,28,-28].includes(yaw)?bridge.concat(cargo):bridge;
        for(const [a,b] of features)for(const c of [-1,0,1]){
          visible(ship,a,b,c);
          feederChecks++;
        }
      }
    }
  }
  t.diagnostic(JSON.stringify({checks,feederChecks}));
});
