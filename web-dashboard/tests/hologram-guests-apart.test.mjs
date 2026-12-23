import { controlsHidden, flock, keepClear, mate } from './fixtures/hologram-flights.mjs';

const among='everything that stands or moves',pane=controlsHidden;
const gulls={kind:'beams',name:'Harbor gulls',others:['Hoisted container','Harbor tug','Strait feeder'],surface:flock,among,least:3.5,begin:170,lap:48,every:1.2};
const coast={kind:'heat',name:'Gulls around the frame',others:['Island cutters','Breaching whale'],surface:flock,among,least:3.5,begin:94,lap:32,every:.8};
const pair={kind:'stack',name:'Red-tailed hawk',others:['Red-tailed hawk','Balloon over the rim'],surface:mate,among,least:3.5,begin:54,lap:12,every:.4};

keepClear([
  {...gulls,guest:'harbor gulls',from:[[0,0],[1,0]]},
  {...gulls,guest:'harbor gulls with the controls hidden',pane,from:[[0,0],[1,0],[0,40]]},
  {...coast,guest:'lighthouse gulls',from:[[0,0],[1,0]]},
  {...coast,guest:'lighthouse gulls with the controls hidden',pane,from:[[0,0],[1,0]]},
  {...pair,guest:'mate of the hawk',from:[[0,0],[.25,0],[1,0],[0,40],[1,-60]]},
  {...pair,guest:'mate of the hawk with the controls hidden',pane,from:[[0,0],[.5,0],[1,0]]},
]);
