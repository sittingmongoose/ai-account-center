import { flock, fullest, hull, keepClear, turned } from './fixtures/hologram-flights.mjs';

keepClear([
  {kind:'deck',name:'Umbrella in the gust',lap:20,begin:38,every:1,least:2,from:turned,surface:hull},
  {kind:'ribbon',name:'Rescue helicopter',lap:42,every:1,least:3,data:fullest,from:turned},
  {kind:'ring',name:'Lava bombs',guest:'lava bombs between the crater and the water',begin:57,lap:6,every:.5,least:6,from:turned},
  {kind:'beams',name:'Harbor gulls',guest:'gulls around the harbor frame',lap:60,every:2,least:2,from:turned.filter(([progress,turn])=>!(progress===1 && turn===-60)),surface:flock},
  {kind:'heat',name:'Gulls around the frame',lap:60,every:2,least:2,from:turned,surface:flock},
]);
