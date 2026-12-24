import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { skyMotion } from '../../ios-app/Renderer/sky-motion.js';
import { terminal } from './fixtures/harbor-terminal.mjs';

for(const kind of ['columns','deck']) {
  test(kind+' keeps the temporal sky at its rendered bearing on a calibrated window',()=>{
    const seat=new THREE.Vector3(9,87,217), lean=new THREE.Vector3(-33,106,165), wall=-302;
    const uniforms={
      skyAxis:{value:new THREE.Vector2()}, skyOffset:{value:new THREE.Vector3()}, outlook:{value:.344},
      stormCrown:{value:new THREE.Vector3(19,48,wall)},
      metropolis:{value:new THREE.Vector4(-9,6,-24,1)}, heading:{value:.38},
    };
    const sample=skyMotion();
    const same=(a,b)=>a.distanceTo(b)<1e-6;
    const look=eye=>{
      const data=sample(kind,eye,uniforms), rays=new THREE.Matrix3().fromArray(data);
      return {aim:new THREE.Vector2(data[9],data[10]),
        cloud:new THREE.Vector3(-140,95,wall).sub(eye).applyMatrix3(rays).normalize()};
    };
    const straight=look(seat), free=look(lean);
    assert.ok(!same(free.aim,straight.aim) && !same(free.cloud,straight.cloud));
    uniforms.skyOffset.value.copy(lean).sub(seat);
    uniforms.skyAxis.value.set(0,1/(lean.z-wall));
    const seated=look(lean);
    assert.ok(same(seated.aim,straight.aim) && same(seated.cloud,straight.cloud));
  });
}

const {Vector3,Vector4}=THREE;
const cases=[
  ['beams','Singapore Strait','Pasir Panjang terminal','Harbor landing','Drifting sea mist'],
  ['skyline','Outer boroughs','Rain garden','Distant neighborhood','Arcade light pools','Cloudburst'],
  ['deck','Mist over Higashiyama'],
];

function relief(mesh,p) {
  const {scenicLift,scenicPlane}=mesh.material.uniforms;
  const result=new Vector4(p.x,p.y,p.z,1);
  if(scenicLift) result.addScaledVector(scenicLift.value,Math.max(0,result.dot(scenicPlane.value)));
  result.applyMatrix4(mesh.matrixWorld);
  return new Vector3(result.x,result.y,result.z).divideScalar(result.w);
}

function farPoint(mesh,axis) {
  const {position,ridge}=mesh.geometry.attributes;
  const {portAxis,horizon}=mesh.material.uniforms;
  if(portAxis){
    const a=portAxis.value;
    return axis.clone().multiplyScalar(a.z*(1-.635*a.w));
  }
  let back=0,p=new Vector3(),tip=new Vector3();
  for(let i=0;i<position.count;i++){
    if(ridge && ridge.getY(i)!==1)continue;
    p.fromBufferAttribute(position,i);
    if(p.dot(axis)>back){back=p.dot(axis);tip.copy(p);}
  }
  const bend=horizon?.value.w??47;
  return tip.addScaledVector(axis,-bend).divideScalar(1+(horizon?.value.z??.0134)*(back-bend)).addScaledVector(axis,bend);
}

function joinWater(mesh,axis,edge,eye) {
  const {eye:sky,viewer}=mesh.material.uniforms;
  const local=mesh.worldToLocal(eye.clone());
  assert.ok(local.distanceTo(viewer.value)<1e-8);
  for(const side of [-82,0,87]){
    const p=edge.clone().addScaledVector(new Vector3(-axis.z,0,axis.x),side);
    const ray=mesh.worldToLocal(relief(mesh,p)).sub(local);
    const meet=sky.value.clone().addScaledVector(ray,(edge.dot(axis)-sky.value.dot(axis))/ray.dot(axis));
    assert.ok(meet.distanceTo(p)<1e-7);
  }
}

function joinHills(mesh,ground,axis,eye) {
  const {scenicLift,scenicPlane}=ground.material.uniforms;
  const {x,y,z,w}=scenicLift.value;
  const e=mesh.worldToLocal(eye.clone());
  assert.match(ground.material.fragmentShader,/recession=horizon.z\*max\(0\.,dot\(foothill,horizon.xy\)/);
  for(const depth of [63,86,100]){
    const p=axis.clone().multiplyScalar(depth).addScaledVector(new Vector3(-axis.z,0,axis.x),27);
    const q=mesh.worldToLocal(relief(mesh,p));
    const site=e.clone().lerp(q,e.y/(e.y-q.y));
    const shift=new Vector3(x,0,z).addScaledVector(site,-w).addScaledVector(site.clone().sub(e),y/e.y);
    shift.y=0;
    const travel=Math.max(0,site.dot(axis)+scenicPlane.value.w)/(1+shift.dot(axis));
    assert.ok(site.addScaledVector(shift,-travel).distanceTo(p)<1e-7);
  }
}

for(const [kind,name,...joined] of cases) {
  test(name+' retains positive distant parallax within half the original excess over the working stage',t=>{
    const {frame,scene,display}=foldedWorld(t,exhibit(kind));
    const seat=new Vector3(12.8,237,167);
    for(const fold of [122,109.3,135.5]) for(const turn of [0,28,-41,90,165,246,335]){
      frame(seat,turn,fold,0,seat);
      const mesh=scene.getObjectByName(name);
      const axis=new Vector3(0,0,-1).applyAxisAngle(new Vector3(0,1,0),-mesh.parent.rotation.y);
      const distant=farPoint(mesh,axis);
      const rim=axis.clone().multiplyScalar(70);
      const source=distant.clone().applyMatrix4(mesh.matrixWorld);
      const offset=relief(mesh,distant);
      assert.ok(source.clone().sub(seat).normalize().distanceTo(offset.clone().sub(seat).normalize())<1e-9);
      const boundary=relief(mesh,rim);
      const local=rim.clone().multiplyScalar(.94);
      assert.ok(relief(mesh,local).distanceTo(local.applyMatrix4(mesh.matrixWorld))<1e-8);
      const beside=axis.clone().multiplyScalar(79).setY(9/Math.tan((fold-90)*Math.PI/180));
      assert.ok(relief(mesh,beside).distanceTo(beside.applyMatrix4(mesh.matrixWorld))<1e-8);
      const points=[boundary,source,offset];
      const lean=x=>{
        frame(seat.clone().setX(x+seat.x),turn,fold,0,seat);
        assert.ok(relief(mesh,distant).distanceTo(offset)<1e-8);
        return points.map(p=>display(p)[0]*110.93);
      };
      const left=lean(-8),right=lean(8);
      const [fixed,before,after]=right.map((v,i)=>v-left[i]);
      const excess=(after-fixed)/(before-fixed);
      assert.ok(fixed>0 && after>0 && excess>.1 && excess<=.5+1e-6,
        name+' residual motion fraction '+excess.toFixed(4)+' for '+before.toFixed(3)+' mm vs '+fixed.toFixed(3)+' mm at the working edge');
      const {scenicLift,scenicPlane}=mesh.material.uniforms;
      for(const o of [mesh,...joined.map(n=>scene.getObjectByName(n))]){
        assert.equal(o.material.uniforms.scenicLift,scenicLift);
        assert.equal(o.material.uniforms.scenicPlane,scenicPlane);
        assert.match(o.material.vertexShader,/void main\(\)[^]*scenic(?:Point|Offset)\(/);
      }
      for(const side of [-1,1]){
        const eye=seat.clone().addScaledVector(new Vector3(85,31,-35),side);
        frame(eye,turn,fold,0,seat);
        assert.ok(relief(mesh,distant).distanceTo(offset)<1e-8);
        if(kind==='beams')joinWater(mesh,axis,distant,eye);
        if(kind==='deck')joinHills(mesh,scene.getObjectByName('Rain polished flagstones'),axis,eye);
      }
    }
  });
}

test('The distant grade fades through inspection and releases on flat or unregistered views',async()=>{
  const {scenicDepth}=await import('../hologram/worlds/scenic-depth.js');
  const config={angle:130,seat:new Vector3(14,233,177)};
  const phase={folded:true,config,closeup:0};
  const callbacks=[];
  const kit={phase,root:new THREE.Group(),prepareView:f=>callbacks.push(f)};
  const {scenicLift}=scenicDepth(kit,THREE);
  assert.equal(scenicDepth(kit,THREE).scenicLift,scenicLift);
  assert.equal(callbacks.length,1);
  const amount=()=>{callbacks[0]();return scenicLift.value.w;};
  const full=amount();
  assert.ok(full>0);
  phase.closeup=.5;
  assert.equal(amount(),full*.5);
  phase.closeup=1;
  assert.equal(amount(),0);
  phase.closeup=0;
  phase.folded=false;
  assert.equal(amount(),0);
  phase.folded=true;
  assert.equal(amount(),full);
  delete config.seat;
  assert.equal(amount(),0);
});

test('The Harbor horizon stays behind the top of the glass and agrees with the water at both edges',async t=>{
  const rays=skyMotion();
  const {frame,scene}=foldedWorld(t,exhibit('beams'));
  const sea=scene.getObjectByName('Singapore Strait');
  const u=sea.material.uniforms;
  for(const [fold,y,z] of [[136.78,170,290],[109,248,183],[135.5,237,167]])for(const yaw of [0,36,90,193,246]){
    const seat=new Vector3(8,y,z);
    const tilt=(fold-90)*Math.PI/180;
    const up=new Vector3(0,Math.cos(tilt),-Math.sin(tilt));
    const normal=new Vector3(0,Math.sin(tilt),Math.cos(tilt));
    frame(seat,yaw,fold,0,seat);
    const target=up.clone().multiplyScalar(78.86).sub(seat).applyMatrix3(new THREE.Matrix3().fromArray(rays('beams',seat,u)));
    const sweep=[-8,8].map(dx=>{
      const eye=seat.clone().setX(seat.x+dx);
      frame(eye,yaw,fold,0,seat);
      const a=u.portAxis.value;
      const edge=a.z*(1-.635*a.w);
      const basis=new THREE.Matrix3().fromArray(rays('beams',eye,u));
      const axis=new Vector3(a.x,0,a.y);
      for(const x of [-67,0,67])for(const h of [-3,0,14,56]){
        const p=axis.clone().multiplyScalar(edge).addScaledVector(new Vector3(-a.y,0,a.x),x).setY(h);
        const q=new Vector4(p.x,p.y,p.z,1);
        q.addScaledVector(u.scenicLift.value,q.dot(u.scenicPlane.value)).applyMatrix4(sea.matrixWorld);
        const ray=new Vector3(q.x,q.y,q.z).addScaledVector(eye,-q.w).normalize();
        assert.ok(ray.applyMatrix3(basis).normalize().distanceTo(p.normalize())<1e-6);
      }
      const ray=target.clone().applyMatrix3(basis.invert());
      return eye.clone().addScaledVector(ray,-eye.dot(normal)/ray.dot(normal)).x;
    });
    assert.ok(sweep[1]>sweep[0]);
  }
});

test('The Harbor sky keeps its horizon on the far water while the world comes closer or moves away',t=>{
  const rays=skyMotion(), {frame,scene,passes}=foldedWorld(t,exhibit('beams'));
  const sea=scene.getObjectByName('Singapore Strait'), u=sea.material.uniforms, seat=new Vector3(8,237,167);
  for(const yaw of [0,36,193]) for(const growth of [.9,1.12]) {
    frame(Object.assign(seat.clone(),{growth}),yaw,135.5,0,seat);
    const {position}=passes()[0].camera, a=u.portAxis.value, edge=a.z*(1-.635*a.w);
    const basis=new THREE.Matrix3().fromArray(rays('beams',position,u));
    const seen=(x,h)=>{
      const q=new Vector4(a.x*edge-a.y*x,h,a.y*edge+a.x*x,1);
      q.addScaledVector(u.scenicLift.value,q.dot(u.scenicPlane.value)).applyMatrix4(sea.matrixWorld);
      return new Vector3(q.x,q.y,q.z).addScaledVector(position,-q.w).applyMatrix3(basis).normalize().y;
    };
    for(const x of [-67,0,67]) {
      assert.ok(Math.abs(seen(x,0))<1e-6,JSON.stringify({yaw,growth,x,horizon:seen(x,0)}));
      assert.ok((seen(x,56)-56/Math.hypot(edge,x,56))*(growth-1)>0,JSON.stringify({yaw,growth,x,sky:seen(x,56),shore:56/Math.hypot(edge,x,56)}));
    }
  }
});

test('Harbor wall selection agrees with the signed projection of the full upright span',t=>{
  const {frame,scene,display}=foldedWorld(t,exhibit('beams'));
  const seat=new Vector3(-4.915,228.352,142.099);
  const yard=terminal(scene);
  const {portAxis,scenicPlane,fromWorld,eye:viewer}=yard.material.uniforms;
  const {section}=yard.geometry.attributes;
  const matrix=new THREE.Matrix4();
  let originalMiss=0,checked=0;
  for(const dx of [0,-80,80])for(const yaw of [0,25,95,170,270]){
    const eye=seat.clone().add(new Vector3(dx,-.5*dx,.4*dx));
    frame(eye,yaw,125.83,0,seat,7.61);
    const axis=portAxis.value;
    const normal=new Vector3().copy(scenicPlane.value);
    const e=viewer.value;
    const root=fromWorld.value.clone().multiply(yard.matrixWorld);
    const sea=scene.getObjectByName('Singapore Strait');
    for(let i=0;i<yard.count;i++){
      if(section.getZ(i)!==-3)continue;
      yard.getMatrixAt(i,matrix);
      const b=matrix.premultiply(root).elements;
      if(b[12]*axis.x+b[14]*axis.y<70)continue;
      for(const j of [0,8])for(const sign of [1,-1]){
        const mx=b[12]+sign*b[j]/2,mz=b[14]+sign*b[j+2]/2;
        const vx=sign*(j===0?1:-1)*b[8-j]/2,vz=sign*(j===0?1:-1)*b[10-j]/2;
        const points=[],views=[],base=[];
        for(const [side,top] of [[-1,-1],[1,-1],[1,1],[-1,1]]){
          const p=new Vector3(mx+side*vx,b[13]+top*b[5]/2,mz+side*vz);
          const d=axis.w*Math.max(0,p.x*axis.x+p.z*axis.y-.365*axis.z);
          p.x-=axis.x*d;
          p.z-=axis.y*d;
          const q=relief(sea,p);
          const facing=e.clone().sub(sea.worldToLocal(q.clone()));
          views.push(facing.divideScalar(-normal.dot(facing)));
          const flat=e.clone().sub(sea.worldToLocal(relief(sea,p.setY(0))));
          base.push(flat);
          const ray=q.clone().sub(eye);
          const tilt=(125.83-90)*Math.PI/180;
          const up=new Vector3(0,Math.cos(tilt),-Math.sin(tilt));
          const n=new Vector3(0,Math.sin(tilt),Math.cos(tilt));
          const h=eye.clone().addScaledVector(ray,-eye.dot(n)/ray.dot(n));
          if(Math.abs(h.x)>53||h.dot(up)>73||h.dot(up)<10)break;
          points.push(display(q));
        }
        if(points.length!==4)continue;
        const area=points.reduce((a,[x,y],i)=>a+x*points[(i+1)%4][1]-y*points[(i+1)%4][0],0);
        if(Math.abs(area)<1e-8)continue;
        const [a,bottom,c,d]=views;
        const prior=base[0].z*base[1].x-base[0].x*base[1].z;
        if(area*prior<0)originalMiss++;
        assert.ok(area*a.sub(c).cross(bottom.sub(d)).dot(normal)>0);
        checked++;
      }
    }
  }
  assert.ok(checked>0&&originalMiss>0);
  assert.match(yard.material.vertexShader,/cross\(lowA-highB,lowB-highA\)/);
});
