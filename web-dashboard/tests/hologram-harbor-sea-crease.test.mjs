import assert from 'node:assert/strict';
import test from 'node:test';
import * as T from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { stageReach } from '../hologram/worlds/scenic-depth.js';
import { surfaceVertex } from '../hologram/worlds/wash-surface.js';

const seated=new T.Vector3(.279,226.632,144.13);
const folds=[90.5,109.3,124.8481];
const turns=[...Array.from({length:31},(_,i)=>-75+5*i),28,-41];
const corners=[[-1200,1200],[1200,1200],[-1200,-stageReach],[1200,-stageReach],[-1200,-1200],[1200,-1200]];
const triangles=[[0,2,1],[2,3,1],[2,4,3],[4,5,3]];

function harbor(t,gentle) {
  const view=foldedWorld(t,exhibit('beams'),0,'cinematic',{gentle});
  view.size.top=64;
  view.size.bottom=810;
  view.stage.resize();
  return view;
}

function seaState(view,fold,turn,eye) {
  view.frame(eye,turn,fold,0,seated,7.61);
  const u=view.scene.getObjectByName('Singapore Strait').material.uniforms;
  return {axis:u.portAxis.value.clone(),lift:u.scenicLift.value.clone(),plane:u.scenicPlane.value.clone(),viewer:u.viewer.value.clone()};
}

function openSeaRun([x,z],{axis,lift,plane},layout) {
  const horizon=axis.z*(1-.635*axis.w);
  if(z<-stageReach) return horizon;
  if(z!==-stageReach) return -z;
  if(layout==='fixed') return stageReach;
  const facing=axis.x*plane.x+axis.y*plane.z;
  if(!(lift.w>0 && facing>0)) return stageReach;
  return Math.min(horizon,-(plane.w+x*(-axis.y*plane.x+axis.x*plane.z))/facing);
}

function shoreAt(axis,run,x) {
  return new T.Vector2(axis.x*run-axis.y*x,axis.y*run+axis.x*x);
}

function warp({lift,plane},shore) {
  const q=new T.Vector4(shore.x,0,shore.y,1);
  q.addScaledVector(lift,Math.max(0,q.dot(plane)));
  return {point:new T.Vector3(q.x,q.y,q.z).divideScalar(q.w),w:q.w};
}

function rasterHit(origin,direction,mesh) {
  let best=null;
  const e1=new T.Vector3(), e2=new T.Vector3(), p=new T.Vector3(), s=new T.Vector3(), q=new T.Vector3();
  for(const [a,b,c] of triangles) {
    e1.subVectors(mesh[b].point,mesh[a].point);
    e2.subVectors(mesh[c].point,mesh[a].point);
    p.crossVectors(direction,e2);
    const det=e1.dot(p);
    if(Math.abs(det)<1e-12) continue;
    s.subVectors(origin,mesh[a].point);
    const v=s.dot(p)/det;
    q.crossVectors(s,e1);
    const w=direction.dot(q)/det;
    const along=e2.dot(q)/det;
    if(v<-1e-9 || w<-1e-9 || v+w>1+1e-9 || !(along>0)) continue;
    if(best && best.along<=along) continue;
    const weights=[1-v-w,v,w].map((share,k)=>share/mesh[[a,b,c][k]].w);
    const total=weights[0]+weights[1]+weights[2];
    const shore=mesh[a].shore.clone().multiplyScalar(weights[0]/total).addScaledVector(mesh[b].shore,weights[1]/total).addScaledVector(mesh[c].shore,weights[2]/total);
    best={along,shore};
  }
  return best;
}

function chordError(state,eye,layout) {
  const mesh=corners.map(corner=>{
    const shore=shoreAt(state.axis,openSeaRun(corner,state,layout),corner[0]);
    return {shore,...warp(state,shore)};
  });
  for(const column of [0,1]) {
    const [front,middle,far]=[0,2,4].map(row=>openSeaRun(corners[row+column],state,layout));
    assert.ok(front<middle && middle<=far+1e-9);
  }
  const horizon=state.axis.z*(1-.635*state.axis.w);
  let shoreMm=0, depthMm=0;
  for(let run=1;run<horizon;run+=.75) for(const x of [-40,-20,0,20,40]) {
    const truth=shoreAt(state.axis,run,x);
    const {point:target}=warp(state,truth);
    const direction=target.clone().sub(eye);
    const hit=rasterHit(eye,direction,mesh);
    assert.ok(hit,`sea ray at run ${run} across ${x} misses every open-sea triangle`);
    shoreMm=Math.max(shoreMm,hit.shore.distanceTo(truth));
    depthMm=Math.max(depthMm,Math.abs(hit.along-1)*direction.length());
  }
  return {shoreMm,depthMm};
}

test('The open-sea vertex places its middle row on the live scenic crease and keeps the measured row',()=>{
  assert.match(surfaceVertex,/vec2 across=vec2\(-portAxis\.y,portAxis\.x\);/);
  assert.match(surfaceVertex,/float facing=dot\(portAxis\.xy,scenicPlane\.xz\);/);
  assert.match(surfaceVertex,/float crease=scenicLift\.w>0\. && facing>0\. \? min\(horizon,-\(scenicPlane\.w\+position\.x\*dot\(across,scenicPlane\.xz\)\)\/facing\) : 70\.;/);
  assert.match(surfaceVertex,/float run=position\.z<-70\. \? horizon : position\.z==-70\. \? crease : -position\.z;/);
  assert.match(surfaceVertex,/shore=portAxis\.xy\*run\+across\*position\.x;/);
});

test('Harbor sea triangles never straddle the scenic crease at the real seat across 150 degrees, three folds and both modes',t=>{
  const worst={gentle:{shoreMm:0,depthMm:0,fixedShoreMm:0,fixedDepthMm:0},measured:{shoreMm:0,depthMm:0,fixedShoreMm:0,fixedDepthMm:0}};
  for(const gentle of [true,false]) {
    const view=harbor(t,gentle);
    const record=worst[gentle?'gentle':'measured'];
    for(const fold of folds) {
      const tilt=(fold-90)*Math.PI/180;
      const normal=new T.Vector3(0,Math.sin(tilt),Math.cos(tilt));
      for(const turn of turns) {
        for(const step of [new T.Vector3(),new T.Vector3(8,0,0),new T.Vector3(-8,0,0),normal.clone().multiplyScalar(-8),normal.clone().multiplyScalar(8)]) {
          const state=seaState(view,fold,turn,seated.clone().add(step));
          assert.ok(state.lift.w>0,`fold ${fold} turn ${turn} keeps the scenic depth`);
          const live=chordError(state,state.viewer,'live');
          const fixed=chordError(state,state.viewer,'fixed');
          for(const [x,z] of corners.filter(([,z])=>z===-stageReach)) {
            const shore=shoreAt(state.axis,openSeaRun([x,z],state,'live'),x);
            assert.ok(Math.abs(state.plane.x*shore.x+state.plane.z*shore.y+state.plane.w)<1e-9);
            if(!gentle) assert.ok(Math.abs(openSeaRun([x,z],state,'live')-stageReach)<1e-9);
          }
          assert.ok(live.shoreMm<1e-6,`fold ${fold} turn ${turn}: shore error ${live.shoreMm}`);
          assert.ok(live.depthMm<1e-6,`fold ${fold} turn ${turn}: depth error ${live.depthMm}`);
          record.shoreMm=Math.max(record.shoreMm,live.shoreMm);
          record.depthMm=Math.max(record.depthMm,live.depthMm);
          record.fixedShoreMm=Math.max(record.fixedShoreMm,fixed.shoreMm);
          record.fixedDepthMm=Math.max(record.fixedDepthMm,fixed.depthMm);
        }
      }
    }
  }
  t.diagnostic(JSON.stringify(worst));
  assert.ok(worst.gentle.fixedShoreMm>.5 && worst.gentle.fixedDepthMm>10,'the row at 70 mm straddles the gentle crease');
  assert.ok(worst.measured.fixedShoreMm<1e-6 && worst.measured.fixedDepthMm<1e-6,'measured mode already folds on the 70 mm row');
});

test('The drifting mist folds on the live scenic crease row in Gentle mode and keeps the measured row',t=>{
  const pattern=/float reach=position\.y==0\. \? clamp\(\(scenicLift\.w>0\. \? -scenicPlane\.w : 70\.\)-dot\(axis,center\)-1\.56\*scenicPlane\.y,-far,far\)/;
  let gentleGap=0;
  for(const gentle of [true,false]) {
    const view=harbor(t,gentle);
    const mist=view.scene.getObjectByName('Drifting sea mist');
    assert.match(mist.material.vertexShader,pattern);
    for(const fold of folds) for(const turn of turns) {
      view.frame(seated,turn,fold,0,seated,7.61);
      const {scenicLift:{value:lift},scenicPlane:{value:plane}}=mist.material.uniforms;
      assert.ok(lift.w>0);
      const axis=new T.Vector2(plane.x,plane.z), center=new T.Vector2(0,-86), extent=new T.Vector2(97,46);
      const far=Math.abs(axis.x)*extent.x+Math.abs(axis.y)*extent.y;
      const crease=(row,y)=>{
        const reach=Math.min(far,Math.max(-far,row-axis.dot(center)-1.56*plane.y));
        const site=center.clone().addScaledVector(axis,reach);
        return site.x*plane.x+1.56*plane.y+site.y*plane.z+plane.w;
      };
      assert.ok(Math.abs(crease(-plane.w))<1e-9,`fold ${fold} turn ${turn}`);
      if(!gentle) assert.ok(Math.abs(plane.w+stageReach)<1e-12);
      else gentleGap=Math.max(gentleGap,Math.abs(crease(stageReach)));
    }
  }
  assert.ok(gentleGap>10,'a 70 mm mist row misses the gentle crease');
});
