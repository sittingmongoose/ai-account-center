import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { volcanic } from '../hologram/worlds/volcanic.js';
import { turn } from '../hologram/worlds/basalt.js';

function lagoon(t,shares=8) {
  const root=new THREE.Group(), phase={enabled:true}, picks=new Set(), ticks=[], frames=[];
  const items=Array.from({length:shares},(_,id)=>({id,value:1}));
  volcanic({
    root,phase,exhibit:{items,max:shares},style:'cinematic',selected:-1,
    tick:fn=>ticks.push(fn),animate:fn=>frames.push(fn),pick:m=>picks.add(m),
    color:()=>0x297eb9,release:fn=>t.after(fn),prepareView(){},
  });
  const streams=root.getObjectByName('Cove stepped waterfalls');
  const spray=root.getObjectByName('Cove waterfall spray');
  return {root,phase,picks,streams,spray,frame:(progress,seconds)=>{
    frames.forEach(fn=>fn(progress));
    ticks.forEach(fn=>fn(seconds));
  }};
}

test('falls use two single passes, share the replay clock and never intercept picks',t=>{
  for (const count of [8,128]) {
    const {root,phase,picks,streams,spray,frame}=lagoon(t,count);
    const shelf=root.getObjectByName('Caldera').material.uniforms;
    assert.ok(streams.isMesh && streams.geometry.index.count/3<=3000);
    assert.ok(spray.isPoints && spray.geometry.attributes.position.count<=1000);
    for (const mesh of [streams,spray]) {
      assert.ok(mesh.userData.light && mesh.material.forceSinglePass && !mesh.material.depthWrite);
      assert.ok(mesh.material.transparent && mesh.material.depthTest);
      assert.equal(mesh.geometry.groups.length,0);
      assert.equal(mesh.material.uniforms.reveal,shelf.reveal);
      assert.equal(mesh.material.uniforms.seconds,shelf.seconds);
      assert.ok(!picks.has(mesh));
      const hits=[];
      mesh.raycast(null,hits);
      assert.deepEqual(hits,[]);
      for (const attr of Object.values(mesh.geometry.attributes)) {
        assert.equal(attr.count,mesh.geometry.attributes.position.count);
        assert.ok(attr.array.every(Number.isFinite));
      }
    }
    for (const [progress,enabled] of [[.4,true],[0,false],[1,false],[.1,true],[.4,true]]) {
      phase.enabled=enabled;
      frame(progress,4.2);
      assert.ok(Math.abs(shelf.sweep.value-turn*Math.min(1,progress/.62))<1e-6);
      assert.equal(shelf.reveal.value,THREE.MathUtils.smootherstep(progress,0,.61));
      assert.equal(shelf.seconds.value,enabled ? 4.2 : 0);
    }
    assert.match(streams.material.fragmentShader,/\(t\s*-\s*clock\)/);
    assert.match(streams.material.vertexShader,/seconds\s*\*[^;]*-\s*mark\.y/);
  }
});

test('each cascade accelerates down its ledge into raised foam and spray, with separate narrow braids',t=>{
  const {streams,spray}=lagoon(t);
  const {position,traits}=streams.geometry.attributes;
  const paths=new Map(), pools=new Map();
  for (let i=0;i<position.count;i++) {
    const phase=traits.getZ(i);
    if (traits.getW(i)<0) {
      if (traits.getY(i)===0) pools.set(phase,new THREE.Vector3().fromBufferAttribute(position,i));
      continue;
    }
    if (!paths.has(phase)) paths.set(phase,new Map());
    const columns=paths.get(phase), u=traits.getX(i);
    if (!columns.has(u)) columns.set(u,[]);
    columns.get(u).push(i);
  }
  const tiers=[0,0,0], braids=[0,0,0];
  const particles=spray.geometry.attributes.position;
  const drops=Array.from({length:particles.count},(_,i)=>new THREE.Vector3().fromBufferAttribute(particles,i));
  for (const [phase,columns] of paths) {
    assert.ok(columns.has(0) && columns.has(1));
    const ends=[];
    for (const path of columns.values()) {
      const first=path[0], last=path.at(-1);
      assert.equal(traits.getY(first),0);
      assert.equal(traits.getY(last),1);
      let speed=-Infinity;
      for (let j=1;j<path.length;j++) {
        const from=path[j-1], to=path[j];
        const dt=traits.getY(to)-traits.getY(from);
        const next=(position.getY(from)-position.getY(to))/dt;
        assert.ok(dt>0 && next>speed,'flow stalled at '+to);
        speed=next;
      }
      assert.ok(position.getY(first)>position.getY(last)+1);
      assert.ok(position.getZ(last)>position.getZ(first));
      ends.push(new THREE.Vector3().fromBufferAttribute(position,last));
    }
    const tier=ends[0].y<.5 ? 0 : ends[0].y<6 ? 1 : 2;
    const pool=pools.get(phase);
    if (!pool) {
      braids[tier]++;
      assert.ok(traits.getW(columns.get(0)[0])<.5);
      continue;
    }
    tiers[tier]++;
    assert.ok(ends.some(end=>pool.y>end.y && pool.distanceTo(end)<.4));
    assert.ok(drops.some(drop=>drop.distanceTo(pool)<.4));
  }
  assert.equal(pools.size,21);
  assert.deepEqual(tiers,[8,7,6]);
  assert.deepEqual(braids,[1,3,2]);
});

test('droplets arc back to their ledge while vapor drifts forward on staggered lifetimes',t=>{
  const {spray}=lagoon(t);
  const {position,traits}=spray.geometry.attributes;
  const motion=spray.material.vertexShader.replace(/\s+/g,'');
  assert.ok(motion.includes('age=fract(seconds*mark.w+mark.z)'));
  assert.ok(motion.includes('vapor=step(.61,mark.y)'));
  assert.ok(motion.includes('mix(4.*age*(1.-age),age,vapor)'));
  assert.ok(motion.includes('p.z+=age*(.39+mark.y)'));
  const lifetimes=new Set(), phases=new Set();
  let mist=0, splash=0, sea=0;
  for (let i=0;i<position.count;i++) {
    const height=traits.getY(i), phase=traits.getZ(i), duration=1/traits.getW(i);
    assert.ok(duration>.8 && duration<2.5 && phase>=0 && phase<1);
    assert.ok(height>=0 && height<=1 && position.getY(i)>0);
    lifetimes.add(duration);
    phases.add(phase);
    if (position.getY(i)<.3) sea++;
    if (height>=.61) mist++;
    else splash++;
  }
  assert.equal(sea,8*61);
  assert.ok(mist>200 && splash>mist);
  assert.ok(lifetimes.size>.95*position.count && phases.size>.95*position.count);
});
