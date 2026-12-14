import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { balloons } from '../hologram/worlds/canyon-balloon.js';

function fleet(t) {
  const root = new THREE.Group(), ticks = [], views = [];
  const phase = {time:{value:0}};
  const shadows = balloons({
    root, phase, tick:fn=>ticks.push(fn), prepareView:fn=>views.push(fn),
  },{value:.38}).value;
  t.after(()=>{
    root.children[0].geometry.dispose();
    for (const craft of root.children) craft.material.dispose();
  });
  function frame(time,folded=false,enabled=true) {
    phase.folded = folded;
    phase.enabled = enabled;
    phase.time.value = enabled ? time : 0;
    for (const tick of ticks) tick(time);
    for (const view of views) view(new THREE.Vector3(0,260,350));
    root.updateMatrixWorld(true);
    return root.children.map((craft,i)=>{
      const {sunlight,burn} = craft.material.uniforms;
      const sun = sunlight.value.clone().applyQuaternion(craft.quaternion);
      assert.ok(sun.distanceTo(new THREE.Vector3(-.86,.46,-.55).normalize())<1e-12);
      assert.deepEqual(shadows[i].toArray(),[...craft.position.toArray(),craft.scale.x]);
      return {pose:craft.matrixWorld.toArray(),burn:burn.value};
    });
  }
  return {crafts:root.children,frame};
}

test('the envelope, basket, rigging, burner and pilot share one draw per craft',t=>{
  const {crafts} = fleet(t);
  assert.equal(crafts.length,2);
  const {geometry} = crafts[0];
  assert.equal(geometry,crafts[1].geometry);
  assert.ok(geometry.index.count/3<=920);
  assert.equal(geometry.groups.length,0);
  for (const craft of crafts) {
    assert.ok(craft.isMesh && !craft.children.length && craft.material.isShaderMaterial);
    assert.equal(craft.material.transparent,false);
  }
  const {position,panel} = geometry.attributes;
  const bounds = Array.from({length:6},()=>new THREE.Box3());
  for (let i=0;i<position.count;i++) {
    bounds[panel.getX(i)].expandByPoint(new THREE.Vector3().fromBufferAttribute(position,i));
  }
  const [envelope,basket,lines,flame,pilot,mount] = bounds;
  assert.ok(lines.intersectsBox(basket) && lines.intersectsBox(envelope));
  assert.ok(pilot.intersectsBox(basket) && pilot.max.y>basket.max.y);
  assert.ok(lines.intersectsBox(mount) && pilot.max.y<mount.min.y);
  assert.ok(flame.intersectsBox(mount) && flame.intersectsBox(envelope));
});

test('independent burner cycles and rolling baskets replay with a fixed canyon sun and matching shadows',t=>{
  const {frame} = fleet(t);
  for (const folded of [false,true]) {
    const first = frame(0,folded);
    const poses = Array.from({length:136},(_,time)=>frame(time,folded));
    const [near,far] = poses[1];
    assert.notEqual(near.burn-first[0].burn,far.burn-first[1].burn);
    for (const i of [0,1]) {
      assert.ok(poses.some(pair=>pair[i].pose[1]>.01));
      assert.ok(poses.some(pair=>pair[i].pose[1]<-.01));
    }
    for (const time of [97,12,134,0,71]) {
      assert.deepEqual(frame(time,folded),poses[time]);
      assert.deepEqual(frame(time,folded,false),first);
    }
  }
});
