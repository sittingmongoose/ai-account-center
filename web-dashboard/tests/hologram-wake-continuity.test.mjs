import assert from 'node:assert/strict';
import test from 'node:test';
import { laneSpeed, track } from '../hologram/worlds/traffic-routes.js';
import { roadWater, wake } from '../hologram/worlds/tyre-water.js';
import { ramp } from '../hologram/worlds/motion-phase.js';
import { projectWake } from './fixtures/hologram-wake.mjs';

const wakeInCarFrame=(i,source=wake)=>projectWake(roadWater,source,ramp,laneSpeed(1),i);
const [longitudinal,lateral,rut,ridge]=[0,1,2,3].map(i=>wakeInCarFrame(i));
const axle=1.435*.803,rear=-1.415*.803;

test('Opposing wet tire waves meet continuously even when only one tire hits a puddle',()=>{
  for(const speed of [laneSpeed(0),laneSpeed(1)]) for(const aa of [.008,.04,.16]){
    const x=axle-.75*speed;
    for(const depth of [()=>.2,(x,t,z)=>z>0?.2:-.2]){
      const across=z=>lateral(x,z,aa,speed,depth);
      const delta=Math.abs(across(-1e-6)-across(1e-6));
      assert.ok(delta<.001,'normal jumps by '+delta+' across the centerline');
      assert.ok(Math.max(...[-.07,-.04,-.02,.02,.04,.07].map(z=>Math.abs(across(z))))>.04);
    }
    for(const z of [-.04,0,.04]){
      const left=lateral(x,z,aa,speed,(x,t,z)=>z<0?.2:-.2);
      const right=lateral(x,z,aa,speed,(x,t,z)=>z>0?.2:-.2);
      assert.ok(Math.abs(left)+Math.abs(right)>.1);
      assert.ok(Math.abs(lateral(x,z,aa,speed)-left-right)<1e-6);
    }
    assert.ok(Math.abs(lateral(x,0,aa,speed))<1e-6);
    assert.ok(Math.abs(lateral(x,0,aa,speed,(x,t,z)=>z>0?.2:-.2))>.01);
  }
});

test('The bow wave reaches its actual zero without clipping a live ripple ahead of either axle',()=>{
  for(const active of [axle,rear]) for(const aa of [.008,.025,.12,.26]) for(const z of [track,-track]){
    const along=d=>longitudinal(active+d,z,aa,laneSpeed(1),(_,when)=>when===0?.2:-.2);
    for(const boundary of [.22,1.38-axle]){
      const delta=Math.abs(along(boundary+1e-6)-along(boundary-1e-6));
      assert.ok(delta<.001,'bow normal jumps by '+delta+' at '+boundary);
    }
    assert.ok(Math.abs(along(.3))>.0001);
    assert.equal(along(.6),0);
  }
});

test('The two wake speeds meet through the pixel footprint at the wheel track',()=>{
  for(const sign of [-1,1]){
    const intensity=d=>ridge(axle-.4,sign*(track+d),.19);
    const delta=Math.abs(intensity(-1e-6)-intensity(1e-6));
    assert.ok(delta<.001,'ridge jumps by '+delta+' at a tire');
    assert.ok(intensity(.18)>.8);
  }
});

test('Wet wheel contact, dry ground, disabled movement, car fade and wake expiry stay distinct',()=>{
  for(const z of [track,-track]) for(const speed of [laneSpeed(0),laneSpeed(1)]){
    const args=[axle,z,.02,speed];
    assert.equal(rut(...args),1);
    assert.equal(rut(...args,()=>-.1),0);
    assert.equal(rut(...args,()=>.2,.35),.35);
    assert.equal(rut(...args,()=>.2,1,0),0);
    assert.equal(rut(rear-1.42*speed,z,.02,speed),0);
    assert.ok(ridge(axle,z+.104,.02,speed)>.99);
    assert.ok(Math.abs(lateral(axle,z+.14,.02,speed))>.1);
  }
});

test('Wake bounds reject only zero energy on both routes, including far tire crossings',()=>{
  const direct=wake
    .replace(/if \(behind[^;]+;|if \(abs\(crest[^;]+;|if \(roadSlope[^;]+;|if \(x>[^;]+;|if \(lanes\[r\][^;]+;/g,'')
    .replace(/ \|\| dot\(offset,offset\)[^)]*/,'');
  const filtered=[longitudinal,lateral,rut,ridge];
  const unbounded=filtered.map((_,i)=>wakeInCarFrame(i,direct));
  for(const speed of [laneSpeed(0),laneSpeed(1)]) for(const aa of [.004,.14,.37,1.2]){
    for(let i=0;i<700;i++){
      const x=-9+12*((i*263)%701)/701,z=-4+8*i/700;
      const args=[x,z,aa,speed,()=>.2,1,1,1.4+Math.abs(z)];
      for(const [k,run] of filtered.entries()){
        assert.equal(run(...args),unbounded[k](...args),'clipped channel '+k+' at '+[x,z,aa,speed]);
      }
    }
  }
});
