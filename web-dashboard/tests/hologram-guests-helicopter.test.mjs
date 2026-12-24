import test from 'node:test';
import assert from 'node:assert/strict';
import { controlsHidden, controlsShown, fromGlass, fullest, keepClear, keepOnScreen, keepOverFrame, shown } from './fixtures/hologram-flights.mjs';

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

test('A full turn of the world leaves the helicopter its way through the zoom',t=>{
  const view=shown(t,{...helicopter,pane:controlsHidden}),{rig,show}=view,turnedAside=40;
  const at=(progress,turn)=>{
    show(50,progress,turn);
    return fromGlass(view,rig().root.getObjectByName(helicopter.name).getWorldPosition(rig().root.position.clone()));
  };
  for (const progress of [0,.2,.4,.6,.8,1]) for (const turn of [0,turnedAside]) {
    const once=at(progress,turn),around=at(progress,turn+360).distanceTo(once),back=at(progress,turn-360).distanceTo(once);
    assert.ok(Math.max(around,back)<.1,`the helicopter is ${Math.max(around,back).toFixed(1)} mm elsewhere after a full turn, zoom ${progress}, turn ${turn}`);
  }
});
