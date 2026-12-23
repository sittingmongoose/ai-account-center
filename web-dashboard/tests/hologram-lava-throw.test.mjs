import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { laptop } from './fixtures/hologram-flights.mjs';

const step=.05,frame=1/60;

function lagoon(t) {
  const {stage,passes,rig}=foldedWorld(t,exhibit('ring')),spot=new THREE.Vector3();
  const pose=progress=>{ stage.entryPose={...stage.entryPose,inspection:{progress,target:progress>0 ? 1 : 0,sea:0,opening:false}}; };
  const draw=clock=>stage.frame(laptop,laptop.seat,1,clock,true,0,{inspect:stage.inspected>0,angle:0});
  return {
    pose(progress) {
      draw(0);
      pose(progress);
    },
    show(clock,progress) {
      if (progress!==undefined) pose(progress);
      draw(clock);
      const {root}=rig(),bomb=root.getObjectByName('Lava bombs');
      return {visible:bomb.visible,size:bomb.scale.y,millimetres:root.getWorldScale(spot).y/passes()[0].unitsPerMm,at:bomb.position.clone()};
    },
  };
}

function throws(show,progress) {
  const flown=[];
  let now=[];
  for (let clock=1;clock<24.8;clock+=step) {
    const seen=show(clock,progress);
    if (seen.visible && seen.at.y>0) now.push(seen);
    else if (now.length) {
      flown.push(now);
      now=[];
    }
  }
  return flown;
}

for (const [view,progress] of [['wide',0],['close',1]]) test('Every lava bomb in the '+view+' view is thrown up once and falls ever faster, as heavy near the viewer as far away',t=>{
  const {pose,show}=lagoon(t);
  pose(progress);
  const flown=throws(show,progress);
  assert.equal(flown.length,4);
  for (const bombs of flown) {
    const heights=bombs.map(({at:{y},millimetres})=>y*millimetres),speeds=heights.slice(1).map((height,i)=>(height-heights[i])/step);
    const pulls=speeds.slice(1).map((speed,i)=>(speeds[i]-speed)/step),top=heights.indexOf(Math.max(...heights));
    assert.ok(top>5 && top<heights.length-5,`${top} of ${heights.length}`);
    assert.ok(speeds.every((speed,i)=>i<top ? speed>0 : speed<0),speeds.map(Math.round).join());
    assert.ok(Math.min(...pulls)>75 && Math.max(...pulls)<1.02*Math.min(...pulls),`${Math.min(...pulls)} to ${Math.max(...pulls)} mm/s²`);
    assert.ok(speeds.at(-1)<-95,`lands at ${-speeds.at(-1)} mm/s`);
    for (const axis of ['x','z']) {
      const steps=bombs.slice(1).map(({at},i)=>at[axis]-bombs[i].at[axis]);
      assert.ok(Math.max(...steps)-Math.min(...steps)<1e-6,axis);
    }
  }
  const sides=flown.map(bombs=>Math.sign(bombs.at(-1).at.x));
  assert.deepEqual(sides,[sides[0],-sides[0],sides[0],-sides[0]]);
});

test('A bomb in the air keeps its size and its way while the view moves closer, and the next one is thrown for the view at hand',t=>{
  const flight=moving=>{
    const {pose,show}=lagoon(t);
    pose(0);
    const seen=[];
    for (let clock=1.6;clock<3.6;clock+=frame) seen.push(show(clock,moving ? Math.min(1,Math.max(0,(clock-2)/1.2)) : 0));
    return {seen,next:show(9,moving ? 1 : 0)};
  };
  const still=flight(false),moved=flight(true);
  still.seen.forEach(({at,size},i)=>{
    assert.ok(moved.seen[i].at.distanceTo(at)<1e-6,`${moved.seen[i].at.toArray()} for ${at.toArray()}`);
    assert.ok(Math.abs(moved.seen[i].size-size)<1e-9);
  });
  assert.ok(moved.next.size<.6*still.next.size && moved.next.at.z-still.next.at.z>10,`${moved.next.at.z} and ${still.next.at.z}`);
});
