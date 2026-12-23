import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { controlsHidden, fromGlass, keepClear, keepOnScreen, keepOverFrame, shown } from './fixtures/hologram-flights.mjs';

const lap=36,takesOff=38.4,stands=64,leaves=72.6,tractor={kind:'columns',name:'Tractor in the storm'};
const turns=[-150,-120,-90,-60,-30,-15,15,30,60,90,120,135,150,180],around=[0,.5,1].flatMap(zoom=>turns.map(turn=>[zoom,turn]));

keepClear([
  {...tractor,guest:'tractor in turned worlds',meets:['Prairie and wagon road','Harvest and twin ruts'],begin:takesOff,lap,every:.6,least:3.5,from:around,pane:controlsHidden},
]);
keepOverFrame({...tractor,guest:'tractor in turned worlds',begin:takesOff,lap,every:.3,from:around,share:.04,least:3,most:12,lead:0,pane:controlsHidden});
keepOnScreen({...tractor,guest:'tractor in turned worlds',begin:48,lap:8,every:.4,from:around,pane:controlsHidden});

test('The tractor stands still in the yard from its landing to the next take-off',t=>{
  const {rig,show}=shown(t,{...tractor,pane:controlsHidden}),pose=()=>{
    const {position,quaternion}=rig().root.getObjectByName(tractor.name);
    return {position:position.clone(),quaternion:quaternion.clone()};
  };
  for (const [zoom,turn] of [[0,0],[1,0],[0,120]]) {
    show(stands,zoom,turn);
    const landed=pose();
    for (let clock=stands;clock<leaves;clock+=.3) {
      show(clock,zoom,turn);
      const {position,quaternion}=pose(),turned=THREE.MathUtils.radToDeg(quaternion.angleTo(landed.quaternion));
      assert.ok(turned<.5 && position.distanceTo(landed.position)<.05,`the parked tractor turns by ${turned.toFixed(0)} degrees and moves by ${position.distanceTo(landed.position).toFixed(2)} at ${clock.toFixed(1)} s, zoom ${zoom}, turn ${turn}`);
    }
  }
});
