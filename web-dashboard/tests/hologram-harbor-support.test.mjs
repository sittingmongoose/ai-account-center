import assert from 'node:assert/strict';
import test from 'node:test';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { harborSupports } from '../hologram/worlds/harbor.js';
import { terminal } from './fixtures/harbor-terminal.mjs';

const seat={x:0,y:226.632,z:144.13};
const cardinals=[[0,-1],[1,0],[0,1],[-1,0]];
const sway=1e-9;
const guards=[0,40,80,100,1e5];

function terminalSupport(t) {
  const view=foldedWorld(t,exhibit('beams'),0,'cinematic',{gentle:true});
  view.frame(seat,28,124.8481,0,seat,7.61);
  const mesh=terminal(view.scene);
  let root=mesh;
  while(root.parent && Math.abs(root.rotation.y-28*Math.PI/180)>1e-9) root=root.parent;
  return harborSupports({root},mesh);
}

test('Harbor sailing vessels support the sightline at every cardinal heading as they do just beside it',t=>{
  const top=terminalSupport(t);
  const beyondTerminal=1e5;
  for(const [x,z] of cardinals) {
    const beside=top(x+sway*z,z-sway*x,beyondTerminal);
    assert.ok(beside>0,`sailing support beside ${x},${z}`);
    assert.equal(top(x,z,beyondTerminal),beside,`cardinal ${x},${z}`);
  }
});

test('Harbor support at the measured off-cardinal headings follows the tallest reaching part just beside them',t=>{
  const top=terminalSupport(t);
  for(const turn of [28,-41,7.61]) {
    const x=Math.sin(turn*Math.PI/180), z=-Math.cos(turn*Math.PI/180);
    for(const guard of guards) {
      const value=top(x,z,guard);
      assert.ok(Number.isFinite(value),`turn ${turn} guard ${guard}`);
      assert.equal(value,top(x+sway*z,z-sway*x,guard),`turn ${turn} guard ${guard}`);
    }
  }
});
