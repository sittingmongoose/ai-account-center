import { flock, inSight, keepClear, views } from './fixtures/hologram-flights.mjs';

keepClear([
  {kind:'deck',name:'Umbrella in the gust',lap:34,every:1,least:2.5,from:views,surface:inSight},
  {kind:'ribbon',name:'Rescue helicopter',lap:42,every:1,least:5,from:views},
  {kind:'ring',name:'Lava bombs',guest:'lava bombs between the crater and the water',begin:57,lap:6,every:.5,least:6,from:views},
  {kind:'beams',name:'Harbor gulls',guest:'gulls around the harbor frame',lap:60,every:2,least:2,from:views,surface:flock},
  {kind:'heat',name:'Gulls around the frame',lap:60,every:2,least:2,from:views,surface:flock},
]);
