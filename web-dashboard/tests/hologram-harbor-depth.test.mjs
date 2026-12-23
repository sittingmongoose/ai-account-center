import assert from 'node:assert/strict';
import test from 'node:test';
import * as T from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { terminal } from './fixtures/harbor-terminal.mjs';

const seated=new T.Vector3(.279,226.632,144.13);
const measuredFold=124.8481;
const guard=129*.365;

function harbor(t,gentle) {
  const view=foldedWorld(t,exhibit('beams'),0,'cinematic',{gentle});
  view.size.top=64;
  view.size.bottom=810;
  view.stage.resize();
  return view;
}

function glass(fold) {
  const tilt=(fold-90)*Math.PI/180;
  return {up:new T.Vector3(0,Math.cos(tilt),-Math.sin(tilt)),normal:new T.Vector3(0,Math.sin(tilt),Math.cos(tilt))};
}

const stride=9;

function corners(view,fold,turn,eye=seated) {
  view.frame(eye,turn,fold,0,seated,7.61);
  const yard=terminal(view.scene);
  const u=yard.material.uniforms;
  const axis=u.portAxis.value, lift=u.scenicLift.value, plane=u.scenicPlane.value, frame=u.portFrame.value;
  const root=u.fromWorld.value.clone().multiply(yard.matrixWorld);
  const m=new T.Matrix4(), q=new T.Vector4(), p=new T.Vector3();
  const data=new Float64Array(yard.count*12*stride);
  let n=0;
  for(let i=0;i<yard.count;i++) {
    yard.getMatrixAt(i,m);
    const b=m.premultiply(root).elements;
    const upright=Math.abs(b[4])+Math.abs(b[6])<=1e-9*Math.abs(b[5]) ? 1 : 0;
    for(const sx of [-1,1])for(const sz of [-1,1])for(const sy of [-1,0,1]) {
      p.set(b[12]+(sx*b[0]+sy*b[4]+sz*b[8])/2,b[13]+(sx*b[1]+sy*b[5]+sz*b[9])/2,b[14]+(sx*b[2]+sy*b[6]+sz*b[10])/2);
      const along=p.x*axis.x+p.z*axis.y;
      const d=axis.w*Math.max(0,along-.365*axis.z);
      q.set(p.x-axis.x*d,p.y,p.z-axis.y*d,1);
      const beyond=q.dot(plane);
      p.set(q.x,q.y,q.z).applyMatrix4(frame);
      data.set([along,beyond,p.x,p.y,p.z],n);
      q.addScaledVector(lift,Math.max(0,beyond));
      p.set(q.x,q.y,q.z).divideScalar(q.w).applyMatrix4(frame);
      data.set([p.x,p.y,p.z,upright],n+5);
      n+=stride;
    }
  }
  return {data,plane:plane.clone()};
}

const world=(data,k,out=new T.Vector3())=>out.set(data[k+5],data[k+6],data[k+7]);
const source=(data,k,out=new T.Vector3())=>out.set(data[k+2],data[k+3],data[k+4]);

function onGlass(eye,point,normal) {
  const ray=point.clone().sub(eye);
  return eye.clone().addScaledVector(ray,-eye.dot(normal)/ray.dot(normal));
}

function upperStrip(data,fold) {
  const {up,normal}=glass(fold);
  const edges=[];
  for(let k=0;k<data.length;k+=3*stride) {
    const inside=[0,1,2].every(j=>{
      const w=world(data,k+j*stride);
      const hit=onGlass(seated,w,normal);
      const height=hit.dot(up);
      return height>41&&height<60&&Math.abs(hit.x)<36&&-w.dot(normal)>0;
    });
    if(inside) edges.push(k);
  }
  return edges;
}

function median(values) {
  const sorted=[...values].sort((a,b)=>a-b);
  return sorted[sorted.length>>1];
}

function sidestep(data,edges,fold) {
  const {normal}=glass(fold);
  const left=seated.clone().setX(seated.x-8), right=seated.clone().setX(seated.x+8);
  return median(edges.flatMap(k=>[k,k+2*stride]).map(k=>{
    const w=world(data,k);
    return onGlass(right,w,normal).distanceTo(onGlass(left,w,normal));
  }));
}

test('Distant Harbor scenery in Gentle mode moves less than 1.6 mm for a 16 mm sidestep at the measured seat',t=>{
  const gentle=harbor(t,true);
  for(const [turn,limit] of [[0,1.6],[28,.9]]) {
    const {data}=corners(gentle,measuredFold,turn);
    const upper=upperStrip(data,measuredFold);
    assert.ok(upper.length>1000);
    const travel=sidestep(data,upper,measuredFold);
    assert.ok(travel<limit,'turn '+turn+' travel '+travel.toFixed(4)+' mm');
  }
});

test('Gentle Harbor keeps the centered photograph, protected stage, straight walls and the glass boundary',t=>{
  const view=harbor(t,true);
  const reached=new Map();
  for(const fold of [90.5,109.3,measuredFold,135.5,150])for(const turn of [0,28,-41,90,165]) {
    const {normal}=glass(fold);
    const {data}=corners(view,fold,turn);
    let compressed=0, upright=0;
    const a=new T.Vector3(), b=new T.Vector3();
    for(let k=0;k<data.length;k+=stride) {
      world(data,k,a);
      source(data,k,b);
      assert.ok(a.clone().sub(seated).normalize().distanceTo(b.clone().sub(seated).normalize())<1e-9);
      if(data[k]<=guard) assert.ok(a.distanceTo(b)<1e-8);
      if(data[k+1]>0) {
        compressed++;
        assert.ok(-a.dot(normal)>0,'compressed point in front of the glass at '+fold+' / '+turn);
      }
    }
    reached.set(fold+'/'+turn,compressed);
    const eye=seated.clone().setX(seated.x+8);
    for(const k of upperStrip(data,fold)) {
      if(!data[k+8]) continue;
      upright++;
      const [p,m,q]=[0,1,2].map(j=>onGlass(eye,world(data,k+j*stride),normal));
      const line=q.clone().sub(p);
      const mid=p.clone().addScaledVector(line,m.clone().sub(p).dot(line)/line.lengthSq());
      assert.ok(m.distanceTo(mid)<1e-6,'bend '+m.distanceTo(mid)+' at '+fold+' / '+turn);
    }
    assert.ok(upright>0||fold>140||turn===165);
  }
  for(const fold of [90.5,109.3,measuredFold,135.5,150])for(const turn of [0,28,-41]) assert.ok(reached.get(fold+'/'+turn)>0,fold+'/'+turn);
});

test('Measured Harbor keeps the original tilted relief and leaves the distant travel unchanged',t=>{
  const view=harbor(t,false);
  const {data,plane}=corners(view,measuredFold,0);
  const tilt=(measuredFold-90)*Math.PI/180;
  assert.ok(Math.abs(plane.y+Math.tan(tilt))<1e-12);
  assert.equal(plane.w,-70);
  const travel=sidestep(data,upperStrip(data,measuredFold),measuredFold);
  assert.ok(travel>2.3&&travel<2.6,'measured travel '+travel.toFixed(4));
});

test('Gentle Harbor sea meets the sky origin at both edges of the far horizon',t=>{
  const view=harbor(t,true);
  for(const turn of [0,28,-41])for(const side of [-1,1]) {
    const eye=seated.clone().addScaledVector(new T.Vector3(85,31,-35),side);
    view.frame(eye,turn,measuredFold,0,seated,7.61);
    const mesh=view.scene.getObjectByName('Singapore Strait');
    const {eye:sky,viewer,portAxis,scenicLift,scenicPlane}=mesh.material.uniforms;
    const local=mesh.worldToLocal(eye.clone());
    assert.ok(local.distanceTo(viewer.value)<1e-8);
    const a=portAxis.value;
    const axis=new T.Vector3(a.x,0,a.y);
    const edge=axis.clone().multiplyScalar(a.z*(1-.635*a.w));
    for(const offset of [-82,0,87]) {
      const p=edge.clone().addScaledVector(new T.Vector3(-axis.z,0,axis.x),offset);
      const q=new T.Vector4(p.x,p.y,p.z,1);
      q.addScaledVector(scenicLift.value,Math.max(0,q.dot(scenicPlane.value)));
      const placed=new T.Vector3(q.x,q.y,q.z).divideScalar(q.w);
      const ray=placed.sub(local);
      const meet=sky.value.clone().addScaledVector(ray,(edge.dot(axis)-sky.value.dot(axis))/ray.dot(axis));
      assert.ok(meet.distanceTo(p)<1e-7);
    }
  }
});
