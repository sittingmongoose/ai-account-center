import test from 'node:test';
import assert from 'node:assert/strict';
import { controlsHidden, controlsShown, emerged, fullest, keepCalm, mate, mateCentre, shown } from './fixtures/hologram-flights.mjs';

keepCalm([
  {kind:'skyline',name:'Night airship',starts:[35,46,51,70,76,82],turns:[-195,-67],jolt:1,least:8},
  {kind:'stack',name:'Balloon over the rim',starts:[42,58,74,90],jolt:1.5,least:2},
  {kind:'stack',name:'Red-tailed hawk',guest:'mate of the hawk',starts:[42,54,66,78],spots:mateCentre,jolt:3,surface:mate,least:2},
  {kind:'stack',name:'Red-tailed hawk',starts:[48,60,72,84],jolt:3},
  {kind:'deck',name:'Umbrella in the gust',starts:[42,46,54],turns:[-67,0],jolt:1},
  {kind:'ribbon',name:'Rescue helicopter',starts:[42,54,66,78],jolt:3,least:3.5},
  {kind:'ribbon',name:'Rescue helicopter',guest:'helicopter with the controls hidden',starts:[41,44,47,50,53,59,66,77],turns:[-195,-67,60],jolt:3,data:fullest,pane:controlsHidden,least:3.5},
  {kind:'ribbon',name:'Rescue helicopter',guest:'helicopter with the controls shown',starts:[42,47,52,77],turns:[-195,-67,60],jolt:3,data:fullest,pane:controlsShown,least:3.5},
  {kind:'columns',name:'Tractor in the storm',starts:[42,50,57],turns:[-195,-67,60],jolt:1,least:3.5},
  {kind:'heat',name:'Breaching whale',starts:[49.5,57,72.5,76,79.5],turns:[-195,-67,60],spots:emerged,jolt:3},
]);

test('The airship warms the frame as softly as its searchlight comes and goes',t=>{
  const {rig,show,follow}=shown(t,{kind:'skyline'}),levels=[],second=60,lap=32;
  show(30,0,0);
  for (let i=0;i<=lap*second;i++) {
    follow(30+i/second,0,0,1000/second);
    levels.push(rig().phase.lamps[0].level);
  }
  const most=Math.max(...levels.slice(1).map((level,i)=>Math.abs(level-levels[i])));
  assert.equal(Math.min(...levels),0);
  assert.ok(Math.max(...levels)>1.6,'the airship never warms the frame');
  assert.ok(most<=.05,`its light on the frame changes by ${most.toFixed(2)} in one picture`);
});
