import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { gzipSync } from 'node:zlib';
import { Box3, Euler, Matrix4, Vector3 } from 'three';
import { createProjection, defaults, landscapeScale } from '../hologram/projection.js';
import { portCity } from '../hologram/worlds/port-city.js';
import { surface } from '../hologram/worlds/port-light.js';

function waterfront() {
  const parts = [];
  function box(x,y,z,w,h,d,tint,roll=0,yaw=0,pitch=0,kind=surface.steel,taper=1) {
    const transform = new Matrix4().makeRotationFromEuler(new Euler(pitch,yaw,roll));
    transform.scale(new Vector3(w,h,d)).setPosition(x,y,z);
    const bounds = new Box3(new Vector3(-.5,-.5,-.5),new Vector3(.5,.5,.5)).applyMatrix4(transform);
    parts.push({bounds,kind,taper,yaw,tint});
  }
  function beam(a,b,w,d,tint) {
    const center = new Vector3(...a).lerp(new Vector3(...b),.5);
    const span = new Vector3(...b).sub(new Vector3(...a));
    box(...center.toArray(),span.length(),w,d,tint,Math.atan2(span.y,Math.hypot(span.x,span.z)),Math.atan2(-span.z,span.x));
  }
  portCity(box,beam);
  return parts;
}

test('The static city fits both budgets with multiple tower profiles, flanking wings and planted arcades',()=>{
  const parts = waterfront();
  assert.ok(parts.length<=345,parts.length);
  const source = readFileSync(new URL('../hologram/worlds/port-city.js',import.meta.url));
  assert.ok(gzipSync(source).length<=2100);
  const glass = parts.filter(p=>p.kind===surface.glass);
  const cores = glass.filter(p=>!p.yaw);
  assert.ok(cores.length>=15);
  assert.ok(new Set(cores.map(p=>p.bounds.max.y)).size>=10);
  assert.ok(new Set(cores.map(p=>p.tint)).size>=3);
  assert.ok(cores.some(p=>p.taper<.8));
  for(const core of cores) {
    assert.ok(Math.abs(core.bounds.min.y-.56)<1e-6);
    const wings = glass.filter(p=>p.yaw && p.bounds.intersectsBox(core.bounds));
    assert.equal(wings.length,2);
    assert.ok(wings.every(p=>p.bounds.max.y<core.bounds.max.y));
  }
  const canopies = parts.filter(p=>p.kind===24);
  const arcades = parts.filter(p=>p.kind===25);
  assert.ok(arcades.length>=4);
  for(const {bounds} of arcades) {
    const roof = bounds.clone().expandByVector(new Vector3(0,3,0));
    assert.ok(canopies.filter(p=>roof.intersectsBox(p.bounds)).length>=6);
  }
});

test('Every part fits behind the beveled quays and outside the hotel and shipping lanes',()=>{
  const hotel = new Box3(new Vector3(26,0,-99),new Vector3(50,30,-85));
  const banks = [[-36,-76,2.5],[-21,-114,2.5],[26,-85,.8],[1,-117,2.5]];
  for(const {bounds} of waterfront()) {
    const {min,max} = bounds;
    assert.ok(!bounds.intersectsBox(hotel));
    assert.ok(min.z>=-128 && banks.some(([edge,front,cut])=>{
      const margin = edge<0 ? edge-max.x : min.x-edge;
      return margin>=0 && front>=max.z && margin+front-max.z>=cut;
    }),JSON.stringify(bounds));
  }
});

test('The skyline clears the folded frame at rest and the entire sun disk at both limits of head travel',()=>{
  const config = {...defaults,mode:'duo'};
  const size = {width:625,height:890,bufferWidth:1250,bufferHeight:1780,bottom:765};
  const scale = landscapeScale(config,{kind:'beams'},size);
  const eye = new Vector3(0,260,350);
  const [{camera}] = createProjection().update({...size,config,eye});
  for(const {bounds:{min,max}} of waterfront()) {
    const top = new Vector3(0,max.y,min.z+26).multiplyScalar(scale).project(camera);
    assert.ok(top.y<.9,String(top.y));
    for(const x of [-70,70]) for(const z of [240,490]) {
      const project = (u,d)=>u+(u-x/scale)*(d+129)/(z/scale-26-d);
      const corners = [min.z,max.z].flatMap(d=>[project(min.x,d),project(max.x,d)]);
      assert.ok(Math.max(...corners)<-16.3 || Math.min(...corners)>-7.7,JSON.stringify(corners));
    }
  }
});
