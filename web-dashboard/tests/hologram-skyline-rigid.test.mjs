import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { wardFalloff, wardStart } from '../hologram/worlds/city-depth.js';
import { scenerySource } from '../hologram/worlds/scenery.js';

const {Vector2,Vector3,Vector4}=THREE;
const eyes=[[0,400,450],[0,330,440],[0,420,560]].map(e=>new Vector3(...e));
const names=['Distant neighborhood','Outer boroughs'];

function rendered(mesh,i,out) {
  const {position,lotSite}=mesh.geometry.attributes;
  const e=mesh.matrixWorld.elements;
  const axis=new Vector2(-e[2],-e[10]).normalize();
  const p=new Vector3().fromBufferAttribute(position,i);
  const ground=lotSite ? new Vector2(lotSite.getX(i),lotSite.getY(i)) : new Vector2(p.x,p.z);
  const viewer=mesh.material.uniforms.viewer?.value;
  if(viewer) {
    const back=-(viewer.x*ground.x+viewer.z*ground.y)/Math.max(.01,Math.hypot(viewer.x,viewer.z));
    p.y=-1+(p.y+1)*THREE.MathUtils.smoothstep(back,-12,68);
  }
  const keep=1/(1+wardFalloff*Math.max(0,ground.dot(axis)-wardStart));
  const c=axis.clone().multiplyScalar(wardStart);
  const point=new Vector4(c.x+(p.x-c.x)*keep,p.y*keep,c.y+(p.z-c.y)*keep,1);
  const anchor=lotSite ? new Vector4(c.x+(ground.x-c.x)*keep,0,c.y+(ground.y-c.y)*keep,1) : point.clone();
  const {scenicLift,scenicPlane}=mesh.material.uniforms;
  point.addScaledVector(scenicLift.value,Math.max(0,anchor.dot(scenicPlane.value)));
  return out.copy(point.applyMatrix4(mesh.matrixWorld));
}

const flat=v=>new Vector3(v.x,v.y,v.z).divideScalar(v.w);

function walls(mesh,visit) {
  const {position}=mesh.geometry.attributes;
  const index=mesh.geometry.index.array;
  const end=Math.min(index.length,mesh.geometry.drawRange.count);
  const corners=[0,1,2,3].map(()=>new Vector3());
  let count=0;
  for(let j=0;j+5<end;j+=3) {
    const q=[index[j],index[j+1],index[j+2],index[j+5]];
    if(index[j+3]!==q[0] || index[j+4]!==q[2]) continue;
    q.forEach((v,k)=>corners[k].fromBufferAttribute(position,v));
    const [a,b,c,d]=corners;
    if(Math.abs(a.y-b.y)>1e-6 || Math.abs(c.y-d.y)>1e-6 || c.y<b.y+1) continue;
    if(Math.hypot(d.x-a.x,d.z-a.z)>1e-6 || Math.hypot(c.x-b.x,c.z-b.z)>1e-6) continue;
    count++;
    visit(q);
    j+=3;
  }
  return count;
}

function survey(gentle,check) {
  const {frame,scene}=foldedWorld({after(){}},exhibit('skyline'),0,'cinematic',{gentle});
  for(const fold of [133,125]) for(const turn of [0,28,-28]) for(const seat of eyes) {
    for(const eye of [seat,...eyes.filter(e=>e!==seat),seat.clone().setX(-90),seat.clone().setX(90)]) {
      frame(eye,turn,fold,0,seat);
      for(const name of names) check(scene.getObjectByName(name),eye,{fold,turn,seat:seat.toArray(),eye:eye.toArray(),name});
    }
  }
}

for(const gentle of [true,false]) {
  test(`Skyline buildings stay rigid boxes from every tested eye with ${gentle?'gentle':'steady'} travel`,()=>{
    const X=[0,1,2,3].map(()=>new Vector4());
    let measured=0;
    survey(gentle,(mesh,eye,where)=>{
      const uv=mesh.geometry.attributes.uv;
      measured+=walls(mesh,q=>{
        q.forEach((v,k)=>rendered(mesh,v,X[k]));
        const [a,b,c,d]=X.map(flat);
        const left=d.distanceTo(a), right=c.distanceTo(b);
        const normal=new Vector3().subVectors(b,a).cross(new Vector3().subVectors(d,a)).normalize();
        const taper=Math.abs(left-right)/Math.max(left,right,1e-9);
        const lean=Math.asin(Math.min(1,Math.abs(normal.y)))*180/Math.PI;
        assert.ok(taper<1e-5 && lean<1e-3,JSON.stringify({...where,taper,lean}));
        if(!uv || uv.getY(q[2])<2) return;
        const ray=v=>flat(v).sub(eye).normalize();
        const row=[[1,2],[0,2],[0,3]].map(([i,j])=>ray(X[i].clone().lerp(X[j],.5)));
        const plane=new Vector3().crossVectors(row[0],row[2]).normalize();
        const kink=Math.asin(Math.min(1,Math.abs(plane.dot(row[1]))))*eye.length()*1878/110.93;
        assert.ok(kink<.01,JSON.stringify({...where,kink}));
      });
    });
    assert.ok(measured>20000,String(measured));
  });
}

test('Each Skyline lot keeps its compressed place and depth while moving along the seated sightline',()=>{
  let compressed=0;
  survey(false,(mesh,eye,where)=>{
    const {lotSite,position}=mesh.geometry.attributes;
    assert.ok(lotSite,where.name);
    assert.match(mesh.material.vertexShader,/void main\(\)[^]*wardAt\((?:position|point),lotSite\),1\.\)\+scenicOffset\(lotAnchor\(lotSite\)\)/);
    const seat=mesh.worldToLocal(new Vector3(...where.seat));
    const e=mesh.matrixWorld.elements;
    const axis=new Vector2(-e[2],-e[10]).normalize();
    const out=new Vector4(), local=new Vector3();
    for(let i=0;i<position.count;i+=97) {
      const ground=new Vector2(lotSite.getX(i),lotSite.getY(i));
      const keep=1/(1+wardFalloff*Math.max(0,ground.dot(axis)-wardStart));
      if(keep<.62) compressed++;
      rendered(mesh,i,out);
      local.copy(mesh.worldToLocal(flat(out)));
      const before=new Vector3().fromBufferAttribute(position,i);
      const c=axis.clone().multiplyScalar(wardStart);
      if(mesh.material.uniforms.viewer) continue;
      before.set(c.x+(before.x-c.x)*keep,before.y*keep,c.y+(before.z-c.y)*keep);
      const sight=before.clone().sub(seat).normalize();
      assert.ok(local.clone().sub(seat).normalize().distanceTo(sight)<1e-6,JSON.stringify(where));
      assert.ok(local.distanceTo(seat)<=before.distanceTo(seat)+1e-6);
    }
  });
  assert.ok(compressed>1000,String(compressed));
});

test('Every Skyline building, tiers included, keeps one plan scale and one height scale',()=>{
  const stored=new Map();
  let view;
  try {
    scenerySource({collect:(key,value)=>stored.set(key,value)});
    view=foldedWorld({after(){}},exhibit('skyline'),0,'cinematic',{gentle:false});
  } finally {
    scenerySource();
  }
  const lots=new Float64Array(stored.get('district/2').buffer);
  const index=stored.get('district/0').index.array;
  const districtBuildings=[];
  for(let i=0;i<lots.length;i+=9) districtBuildings.push([...new Set(index.subarray(lots[i+4],lots[i+6]))]);
  const boroughPosition=view.scene.getObjectByName('Outer boroughs').geometry.attributes.position;
  const boroughBuildings=[];
  for(let start=0;start<boroughPosition.count;start+=20) {
    if(boroughPosition.getY(start)<0) boroughBuildings.push([]);
    for(let i=start;i<start+20;i++) boroughBuildings.at(-1).push(i);
  }
  const out=new Vector4();
  let checked=0;
  for(const fold of [133,125]) for(const turn of [0,28,-28]) {
    view.frame(eyes[0],turn,fold,0,eyes[0]);
    for(const [name,buildings] of [['Distant neighborhood',districtBuildings],['Outer boroughs',boroughBuildings]]) {
      const mesh=view.scene.getObjectByName(name);
      const {position}=mesh.geometry.attributes;
      for(const members of buildings) {
        const origin=new Vector3().fromBufferAttribute(position,members[0]);
        const placed=flat(rendered(mesh,members[0],out));
        let plan,height;
        for(const i of members) {
          const p=new Vector3().fromBufferAttribute(position,i).sub(origin);
          const q=flat(rendered(mesh,i,out)).sub(placed);
          const across=Math.hypot(p.x,p.z), rise=Math.abs(p.y);
          if(across>1) {
            plan??=Math.hypot(q.x,q.z)/across;
            assert.ok(Math.abs(Math.hypot(q.x,q.z)/across-plan)<1e-5*plan,name+' plan '+fold+' '+turn);
          }
          if(rise>1 && Math.abs(q.y)>1e-9) {
            height??=Math.abs(q.y)/rise;
            assert.ok(Math.abs(Math.abs(q.y)/rise-height)<1e-5*height,name+' height '+fold+' '+turn);
          }
          checked++;
        }
      }
    }
  }
  assert.ok(checked>100000,String(checked));
});
