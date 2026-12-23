import { controlsHidden as pane, flock, fullest, inSight, keepClear, keepOnScreen, mate, turned, views } from './fixtures/hologram-flights.mjs';

const atRest=[[0,0],[1,0]];
for (const [where,window] of [['with the controls shown',{}],['with the controls hidden',{pane}]]) {
  keepOnScreen({kind:'ribbon',name:'Rescue helicopter',guest:`helicopter ${where}`,begin:39,lap:18,every:.5,from:atRest,...window});
}

keepClear([
  {kind:'ribbon',name:'Rescue helicopter',guest:'helicopter over the tallest bars',lap:42,every:1,least:4,data:fullest,from:[...views,[.1,0],[.7,0],[.9,0],...turned]},
  {kind:'deck',name:'Umbrella in the gust',lap:34,every:2,least:2.5,from:views,surface:inSight},
  {kind:'skyline',name:'Night airship',lap:80,every:4,least:8,from:views},
  {kind:'stack',name:'Balloon over the rim',lap:66,every:4,least:6,from:views},
  {kind:'stack',name:'Red-tailed hawk',guest:'mate of the hawk',lap:60,every:4,least:6,from:views,surface:mate},
  {kind:'beams',name:'Harbor gulls',guest:'gulls around the harbor frame',lap:60,every:4,least:2,from:views,surface:flock},
  {kind:'heat',name:'Gulls around the frame',lap:60,every:4,least:2,from:views,surface:flock},
].map(({guest,name,...flight})=>({...flight,name,guest:`${guest??name} with the controls hidden`,pane})));
