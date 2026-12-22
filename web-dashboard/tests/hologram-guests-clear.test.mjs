import { aloft, flock, inSight, keepClear, laptop, views } from './fixtures/hologram-flights.mjs';

const widest={...laptop,widthMm:344.6,heightMm:222.6};

keepClear([
  {kind:'deck',name:'Umbrella in the gust',lap:34,every:1,least:2.5,from:views,surface:inSight},
  {kind:'ribbon',name:'Rescue helicopter',lap:42,every:1,least:5,from:views},
  {kind:'ring',name:'Lava bombs',guest:'lava bombs thrown to one side',begin:54.5,lap:2.8,every:.1,least:3.5,from:views,surface:aloft},
  {kind:'ring',name:'Lava bombs',guest:'lava bombs thrown to the other side',begin:60.4,lap:2.8,every:.1,least:3.5,from:views,surface:aloft},
  {kind:'ring',name:'Lava bombs',guest:'lava bombs thrown to one side of the widest screen',config:widest,begin:54.5,lap:2.8,every:.1,least:3.5,from:views,surface:aloft},
  {kind:'ring',name:'Lava bombs',guest:'lava bombs thrown to the other side of the widest screen',config:widest,begin:60.4,lap:2.8,every:.1,least:3.5,from:views,surface:aloft},
  {kind:'beams',name:'Harbor gulls',guest:'gulls around the harbor frame',lap:60,every:2,least:2,from:views,surface:flock},
  {kind:'heat',name:'Gulls around the frame',lap:60,every:2,least:2,from:views,surface:flock},
]);
