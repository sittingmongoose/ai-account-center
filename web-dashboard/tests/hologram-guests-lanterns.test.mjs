import { controlsHidden, first, hull, inSight, keepClear, views } from './fixtures/hologram-flights.mjs';

const counts=[1,2,3,4,5],umbrella={kind:'deck',name:'Umbrella in the gust'};
keepClear(counts.map(count=>(
  {...umbrella,guest:`umbrella over ${count} lanterns`,begin:38,lap:20,every:1,least:1.5,from:views,data:first(count),surface:inSight}
)));

const sides=[[0,-90],[0,-8],[0,5.5],[0,50],[0,110],[0,180],[.5,90],[1,120]];
keepClear(counts.flatMap(count=>Array.from({length:count},(_,chosen)=>(
  {...umbrella,guest:`umbrella over ${count} lanterns, number ${chosen+1} chosen, in the turned town`,begin:42.5,lap:14,every:1.5,least:2,from:sides,data:first(count),chosen,pane:controlsHidden,surface:hull}
))));
