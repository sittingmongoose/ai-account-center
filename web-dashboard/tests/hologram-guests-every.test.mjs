import test from 'node:test';
import assert from 'node:assert/strict';
import { reel } from './browser/optics/samples.js';
import { flyersIn, inSight, keepClear } from './fixtures/hologram-flights.mjs';

const from=[[0,0],[.5,0],[1,0]];
const guests=[
  {kind:'skyline',name:'Night airship',others:['Grand touring cars','Distant traffic'],lap:96,every:.7},
  {kind:'stack',name:'Balloon over the rim',others:['Sunrise balloon','Far balloon','Red-tailed hawk'],lap:132,every:.7},
  {kind:'ring',name:'Lava bombs',meets:['Cove shallows','Sunset tide pools','Stratovolcano and lava deltas'],level:0,lap:36,every:.4,least:2.5},
  {kind:'beams',name:'Hoisted container',others:['Harbor tug','Strait feeder'],meets:['Singapore Strait'],level:0,lap:88,every:.6,from:[...from,[.7,0]]},
  {kind:'heat',name:'Breaching whale',others:['Island cutters'],meets:['Atlantic swell'],level:0,lap:69,every:.6},
  {kind:'deck',name:'Umbrella in the gust',surface:inSight,lap:102,every:.6},
  {kind:'columns',name:'Tractor in the storm',meets:['Prairie and wagon road'],lap:108,every:.7},
  {kind:'ribbon',name:'Rescue helicopter',others:['Glacier lift'],lap:126,every:.7},
];

keepClear(guests.map(guest=>({from,least:3.5,often:.3,among:'all that stands or moves',...guest,guest:`${guest.name}, for several rounds,`})));

test('Every world has its guest in the list above, and none sends another one',t=>{
  for (const {kind} of reel.scenes) {
    const {name,others=[]}=guests.find(guest=>guest.kind===kind);
    assert.deepEqual(flyersIn(t,kind).filter(flyer=>![name,...others].includes(flyer)),[],kind);
  }
});
