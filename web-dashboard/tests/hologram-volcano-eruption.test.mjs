import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { eruptionLight, volcanoEruption } from '../hologram/worlds/volcano-eruption.js';

function scene() {
  const root = new THREE.Group(), phase = {enabled:true};
  const light = {
    seconds:{value:0},flare:{value:0},flash:{value:0},reveal:{value:1},
    eye:{value:new THREE.Vector3(0,22,75)},
  };
  volcanoEruption({root,phase},light);
  return {objects:root.children,phase,light};
}

test('The vent starts hot, pulses in the opening shot and gives three isolated soft strikes',()=>{
  let last = eruptionLight(0), starts = 0, lit = 0, low = 1, high = 0;
  assert.ok(last.flare>.8);
  for (let frame=1;frame<=8600;frame++) {
    const t = frame/100, {flare,flash} = eruptionLight(t);
    assert.ok(flare>=0 && flare<=1 && flash>=0 && flash<=1);
    if (t<5) {
      assert.equal(flash,0);
      low = Math.min(low,flare);
      high = Math.max(high,flare);
    }
    if (flash>0 && last.flash===0) starts++;
    if (flash>0) lit++;
    assert.ok(Math.abs(last.flash-flash)<.05);
    assert.ok(Math.abs(last.flare-flare)<.03);
    last = {flare,flash};
  }
  assert.ok(high-low>.55);
  assert.equal(starts,3);
  assert.ok(lit>=300 && lit<320);
  assert.deepEqual(eruptionLight(0),eruptionLight(0));
});

test('Seeded mesh and spark buffers fit the reflection pass and never intercept picks',()=>{
  const {objects,light} = scene(), repeat = scene();
  let triangles = 0, points = 0;
  assert.ok(objects.length<=5);
  for (const [i,object] of objects.entries()) {
    const {geometry,material} = object;
    const count = geometry.attributes.position.count;
    assert.equal(object.userData.light,true);
    assert.equal(material.depthTest,true);
    assert.equal(material.uniforms.seconds,light.seconds);
    assert.equal(material.uniforms.reveal,light.reveal);
    assert.equal(material.uniforms.flare,light.flare);
    assert.match(material.fragmentShader,/<tonemapping_fragment>/);
    assert.match(material.fragmentShader,/<colorspace_fragment>/);
    const hits = [];
    object.raycast(new THREE.Raycaster(),hits);
    assert.deepEqual(hits,[]);
    for (const [key,attribute] of Object.entries(geometry.attributes)) {
      assert.equal(attribute.count,count);
      assert.ok(attribute.array.every(Number.isFinite));
      assert.deepEqual(attribute.array,repeat.objects[i].geometry.attributes[key].array);
    }
    if (geometry.index) assert.ok(geometry.index.array.every(index=>index<count));
    if (object.isPoints) points += count;
    else triangles += (geometry.index?.count ?? count)/3;
  }
  assert.ok(triangles<=14000 && triangles>0);
  assert.ok(points<=10000 && points>0);
});

test('Launched streams cover both sides of the rim with a high crown and aligned luminous spray',()=>{
  const {objects} = scene();
  const jets = objects.find(o=>o.name==='Molten fountain').geometry.attributes;
  const spray = objects.find(o=>o.name==='Airborne cinders').geometry.attributes;
  const peaks = [], sides = new Set();
  for (let i=0;i<jets.launch.count;i+=4) {
    const launch = new THREE.Vector4().fromBufferAttribute(jets.launch,i);
    assert.deepEqual(launch,new THREE.Vector4().fromBufferAttribute(spray.launch,i/4));
    assert.equal(jets.position.getZ(i),spray.position.getX(i/4));
    if (jets.position.getZ(i)!==0) continue;
    const peak = 41.6+launch.w**2/19.62;
    peaks.push(peak);
    if (launch.z>6) sides.add(Math.sign(Math.cos(launch.y)));
  }
  assert.equal(sides.size,2);
  assert.ok(Math.max(...peaks)>64 && Math.max(...peaks)<65.1);
  assert.ok(peaks.some(height=>height<53));
});

test('The forked discharge reaches the lower cloud and stays dark with motion disabled',()=>{
  const {objects,light,phase} = scene();
  const bolt = objects.find(o=>o.name==='Volcanic lightning');
  const glow = objects.find(o=>o.name==='Ionized air');
  const path = bolt.geometry.attributes.position;
  assert.deepEqual(new THREE.Vector3().fromBufferAttribute(path,0).toArray(),[18,65,-96]);
  assert.equal(Math.min(...Array.from({length:path.count},(_,i)=>path.getY(i))),23);
  light.seconds.value = 12.54;
  light.flash.value = eruptionLight(light.seconds.value).flash;
  for (const enabled of [true,false,true]) {
    phase.enabled = enabled;
    for (const part of [bolt,glow]) {
      assert.equal(part.material.uniforms.flash.value,enabled ? light.flash.value : 0);
    }
  }
  assert.ok(light.flash.value>.75);
});

test('Cinders and discharge leave the clip volume through one exit only when they add no light',()=>{
  const {objects} = scene();
  const shader = name => objects.find(o=>o.name===name).material.vertexShader;
  const cinders = shader('Airborne cinders'), bolts = [shader('Volcanic lightning'),shader('Ionized air')];
  for (const source of [cinders,...bolts]) {
    assert.equal(source.match(/void retire\(\)/g)?.length,1);
    assert.equal(source.match(/vec4\(2\.,2\.,2\.,1\.\)/g)?.length,1);
  }
  assert.match(cinders,/radiance\s*\*=\s*min\(1\.,\s*diameter\/gl_PointSize\);\s*if\s*\(\s*all\(\s*equal\(\s*radiance\s*,\s*vec3\(0\.\)\s*\)\s*\)\s*\)\s*retire\(\);\s*\}\s*$/);
  assert.equal(cinders.match(/retire\(\);/g).length,1);
  for (const source of bolts) assert.match(source,/if\s*\(\s*flash\s*<=\s*0\.\s*\)\s*\{\s*retire\(\);\s*halo\s*=\s*0\.;\s*return;\s*\}/);
  for (const name of ['Molten fountain','Spinning lava clots']) {
    assert.doesNotMatch(shader(name),/retire|gl_PointSize|vec4\(2\.,2\.,2\.,1\.\)/);
  }
});

test('Cinders thrown past the frame belong to the upright window, and the folded phone keeps the ones it had',()=>{
  const {objects,phase}=scene(),cinders=objects.find(({name})=>name==='Airborne cinders'),{launch,position}=cinders.geometry.attributes;
  const drawn=folded=>{ phase.folded=folded; cinders.onBeforeRender({getCurrentViewport:view=>view.set(0,0,1280,832)}); const {start,count}=cinders.geometry.drawRange; return [start,start+count]; };
  const [first,held]=drawn(true),[start,all]=drawn(false),speed=(from,to)=>Math.max(...Array.from({length:to-from},(_,i)=>launch.getZ(from+i)));
  assert.deepEqual([first,start],[0,0]);
  assert.equal(all,position.count);
  assert.equal(all-held,120);
  assert.ok(speed(held,all)>1.5*speed(0,held),`${speed(held,all)} against ${speed(0,held)}`);
});
