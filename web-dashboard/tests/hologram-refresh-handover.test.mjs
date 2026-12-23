import test from 'node:test';
import assert from 'node:assert/strict';
import { arrival, kinds, open, refresh, settle } from './fixtures/hologram-native-run.mjs';

function handOver(t,control) {
  const start=open(t);
  for (const [index,kind] of kinds.entries()) {
    const shown=start(), direct=start(), before=kinds[(index+kinds.length-1)%kinds.length];
    for (const run of [shown,direct]) {
      settle(run,arrival(before));
      run.swap(arrival(kind));
      run.world.control(JSON.stringify(control));
      for (const progress of [0,.1,.24,.3]) run.draw(progress);
    }
    const state=shown.world.capture();
    assert.ok(state,kind+' has no state to hand over during its entrance');
    const built=start();
    built.swap(refresh(kind));
    built.world.restore(state);
    built.draw(1,{delta:500});
    for (const run of [shown,direct]) run.draw(.36);
    built.world.restore(shown.world.capture());
    direct.swap(refresh(kind));
    for (const progress of [.38,.5,.72,1]) {
      assert.deepEqual(built.draw(progress),direct.draw(progress),kind+' differs at '+progress);
    }
  }
}

test('a refresh built in the background part-way through an entrance shows the same frames as one applied on the spot',t=>{
  handOver(t,{angle:.53,lift:.17});
});

test('a refresh built in the background part-way through a close-up keeps its zoom and horizon',t=>{
  handOver(t,{inspect:true});
});

test('a replayed scene can be handed over from its first frame and a departing one only after its exit',t=>{
  const start=open(t), run=start();
  settle(run,arrival('skyline'));
  assert.equal(JSON.parse(run.world.capture()).pose.current,1);
  run.world.restart();
  run.draw(0);
  assert.equal(JSON.parse(run.world.capture()).pose.current,0);
  run.draw(1);
  run.swap(arrival('ribbon'));
  run.draw(.1);
  assert.equal(run.world.capture(),'');
  run.draw(.3);
  const {pose}=JSON.parse(run.world.capture());
  assert.ok(pose.cut>0 && pose.current>0 && pose.current<1);
});
