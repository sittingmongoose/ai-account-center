import { aloft, flock, fullest, hull, keepClear, turned } from './fixtures/hologram-flights.mjs';

keepClear([
  {kind:'deck',name:'Umbrella in the gust',lap:20,begin:38,every:1,least:2,from:turned,surface:hull},
  {kind:'ribbon',name:'Rescue helicopter',lap:42,every:1,least:3,data:fullest,from:turned},
  {kind:'ring',name:'Lava bombs',guest:'lava bombs thrown to one side',begin:54.5,lap:2.8,every:.1,least:3.5,from:turned,surface:aloft},
  {kind:'ring',name:'Lava bombs',guest:'lava bombs thrown to the other side',begin:60.4,lap:2.8,every:.1,least:3.5,from:turned,surface:aloft},
  {kind:'beams',name:'Harbor gulls',guest:'gulls around the harbor frame',lap:60,every:2,least:2,from:turned,surface:flock},
  {kind:'heat',name:'Gulls around the frame',lap:60,every:2,least:2,from:turned,surface:flock},
]);
