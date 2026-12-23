import { aloft, controlsHidden, flock, fullest, hull, inSight, keepClear, keepOverFrame, turned } from './fixtures/hologram-flights.mjs';

const around=[0,.5,1].flatMap(progress=>[-150,-120,-90,-60,-30,30,60,75,90,105,120,135].map(turn=>[progress,turn]));
const behindTheRack={kind:'deck',name:'Umbrella in the gust',guest:'umbrella behind the turned rack',begin:38,lap:20,pane:controlsHidden};
const besideTheAlley=[0,.5,1].flatMap(progress=>[-170,-120,-90,-50,-14,-10,5,10,50,100,140].map(turn=>[progress,turn]));
keepOverFrame({...behindTheRack,every:1,from:turned,share:.04,least:8,most:20,lead:0});
keepClear([
  {...behindTheRack,every:2,least:3.5,often:.6,from:besideTheAlley,surface:inSight},
  {kind:'deck',name:'Umbrella in the gust',lap:20,begin:38,every:1,least:2,from:turned,surface:hull},
  {kind:'ribbon',name:'Rescue helicopter',lap:42,every:1,least:3,data:fullest,from:turned},
  {kind:'ring',name:'Lava bombs',guest:'lava bombs thrown to one side',begin:54.5,lap:2.8,every:.1,least:3.5,from:turned,surface:aloft},
  {kind:'ring',name:'Lava bombs',guest:'lava bombs thrown to the other side',begin:60.4,lap:2.8,every:.1,least:3.5,from:turned,surface:aloft},
  {kind:'beams',name:'Harbor gulls',guest:'gulls around the harbor frame',lap:60,every:2,least:2,from:turned,surface:flock},
  {kind:'heat',name:'Gulls around the frame',lap:60,every:2,least:2,from:turned,surface:flock},
  {kind:'heat',name:'Breaching whale',others:['Island cutters'],meets:['Atlantic swell'],level:0,begin:46,lap:69,every:.6,least:3,often:.4,from:[...around,[0,150],[0,180],[1,180]],pane:controlsHidden},
]);
