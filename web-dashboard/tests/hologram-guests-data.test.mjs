import { first, fullest, inSight, keepClear, mate, resident, views } from './fixtures/hologram-flights.mjs';

const lanterns=count=>({kind:'deck',name:'Umbrella in the gust',guest:`umbrella over ${count} lanterns`,lap:20,begin:38,every:1,least:1.5,data:first(count),surface:inSight});

keepClear([
  {...lanterns(1),from:views},
  {...lanterns(2),from:[[0,0],[1,0]],chosen:1},
  {...lanterns(3),from:views,chosen:2},
  {...lanterns(5),from:views},
  {kind:'ribbon',name:'Rescue helicopter',guest:'helicopter over the tallest bars',lap:42,every:1,least:3,data:fullest,from:[...views,[.1,0],[.65,0],[.9,0]]},
  {kind:'stack',name:'Balloon over the rim',guest:'balloon beside the tallest columns',lap:66,every:3,least:6,data:fullest,from:views},
  {kind:'stack',name:'Red-tailed hawk',guest:'mate of the hawk beside the tallest columns',lap:60,every:3,least:6,data:fullest,from:views,surface:mate},
  {kind:'stack',name:'Red-tailed hawk',guest:'hawk among the tallest columns',lap:66,every:2,least:2,data:fullest,from:views,surface:resident},
]);
