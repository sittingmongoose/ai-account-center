import { controlsHidden as pane, emerged, keepCalm, keepClear } from './fixtures/hologram-flights.mjs';

const hoist={kind:'beams',name:'Hoisted container',others:['Harbor tug','Strait feeder'],meets:['Singapore Strait'],level:0,among:'all that stands or floats in the harbor',least:3.5,begin:40,lap:29,every:.4,often:.3};
keepClear([
  {...hoist,guest:'hoisted container',from:[[0,0],[.5,0],[.7,0],[1,0],[0,40],[1,120]]},
  {...hoist,guest:'hoisted container with the controls hidden',pane,from:[[0,0],[.5,0],[.7,0],[1,0],[0,40],[1,120]]},
]);
keepCalm([{kind:'beams',name:'Hoisted container',starts:[46.8,48,53.8,54.3],spots:emerged,jolt:6,pane}]);
