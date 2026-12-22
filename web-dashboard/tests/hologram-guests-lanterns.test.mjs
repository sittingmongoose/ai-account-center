import { first, inSight, keepClear, views } from './fixtures/hologram-flights.mjs';

keepClear([1,2,3,4,5].map(count=>(
  {kind:'deck',name:'Umbrella in the gust',guest:`umbrella over ${count} lanterns`,lap:20,begin:38,every:1,least:1.5,from:views,data:first(count),surface:inSight}
)));
