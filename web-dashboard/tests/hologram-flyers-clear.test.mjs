import test from 'node:test';
import assert from 'node:assert/strict';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { keepClear, laptop, mate, phone, resident, turned, views } from './fixtures/hologram-flights.mjs';
import { exhibit } from './browser/optics/samples.js';
import { rooftops } from '../hologram/worlds/rooftops.js';

keepClear([
  {kind:'skyline',name:'Night airship',lap:32,every:1,least:8,from:[...views,...turned]},
  {kind:'stack',name:'Balloon over the rim',lap:66,every:2,least:6,from:[...views,...turned]},
  {kind:'stack',name:'Sunrise balloon',lap:80,every:4,least:8,from:views},
  {kind:'stack',name:'Far balloon',lap:104,every:4,least:8,from:views},
  {kind:'stack',name:'Sunrise balloon',lap:80,every:4,least:8,from:views,config:phone},
  {kind:'stack',name:'Far balloon',lap:104,every:4,least:8,from:views,config:phone},
  {kind:'stack',name:'Red-tailed hawk',guest:'mate of the hawk',lap:60,every:2,least:6,from:[...views,...turned],surface:mate},
  {kind:'stack',name:'Red-tailed hawk',lap:66,every:2,least:2,from:views,surface:resident},
  {kind:'stack',name:'Red-tailed hawk',lap:66,every:2,least:.5,from:views,config:phone,surface:resident},
]);

for (const kind of ['skyline','stack','beams','heat']) test(`The scenery of ${kind} is read at full height and in its place, however early in the entrance it is asked for`,t=>{
  const {stage,rig}=foldedWorld(t,exhibit(kind)),heights=[];
  for (const entered of [.02,.4,1,1]) {
    stage.frame(laptop,laptop.seat,entered,40,true,0,{});
    const {root,phase}=rig(),read=phase.rooftops ?? rooftops({root,fullGrown:look=>look()});
    heights.push(read.within(0));
    phase.rooftops=undefined;
  }
  const last=heights.at(-1);
  assert.ok(last.filter(height=>height>5).length>50);
  for (const early of heights) assert.ok(early.every((height,i)=>Math.abs(height-last[i])<.6),`${kind} is read ${Math.max(...early.map((height,i)=>Math.abs(height-last[i])))} off`);
});
