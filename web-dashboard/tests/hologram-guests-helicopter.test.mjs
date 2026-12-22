import { controlsHidden, controlsShown, fullest, keepClear, keepOnScreen, keepOverFrame } from './fixtures/hologram-flights.mjs';

const lap=42,begin=39,helicopter={kind:'ribbon',name:'Rescue helicopter'};
const zooming=[0,.1,.2,.3,.4,.5,.6,.7,.8,.9,1].map(zoom=>[zoom,0]);
const turning=[[0,-90],[0,-40],[0,-15],[0,40],[0,180],[.5,-20],[.5,20],[1,-90],[1,-40],[1,15],[1,40],[1,90],[1,180]];

for (const [where,pane] of [['with the controls shown',controlsShown],['with the controls hidden',controlsHidden]]) {
  keepOnScreen({...helicopter,guest:`helicopter ${where}, zoomed and turned,`,begin,lap,every:1.5,from:[...zooming,...turning],pane});
  keepOverFrame({...helicopter,guest:`helicopter ${where}`,begin,lap,every:.5,from:[[0,0],[1,0]],share:.04,least:5,most:.6*lap,lead:0,pane});
}

keepClear([
  {...helicopter,guest:'helicopter beside the glacier lift in turned worlds',begin,lap,every:.6,least:3.5,among:'all that stands or moves',others:['Glacier lift'],data:fullest,from:[[0,180],[1,40],[1,180]],pane:controlsHidden},
]);
