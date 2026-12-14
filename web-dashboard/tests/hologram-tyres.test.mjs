import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { boulevard } from '../hologram/worlds/boulevard.js';
import { plaza } from '../hologram/worlds/rain.js';
import { reflections } from '../hologram/worlds/mirror.js';
import { launch, roadWater, roadSound, axlePressure, wake } from '../hologram/worlds/tyre-water.js';

function scene() {
  const root = new THREE.Group(), phase = {time:{value:0},enabled:true,closeup:0};
  const ticks = [], details = [], reveals = [];
  const kit = {root, phase, tick:f=>ticks.push(f), detail:f=>details.push(f), animate:f=>reveals.push(f)};
  const {uniforms,cars} = boulevard(kit);
  const street = root.children.slice();
  plaza(kit,[],uniforms);
  function frame(t) {
    phase.time.value = t;
    for (const tick of ticks) tick(t);
  }
  return {
    root, phase, street, cars, uniforms, frame,
    drops:root.getObjectByName('Tyre spray'), sheets:root.getObjectByName('Boulevard mist'),
    road:root.getObjectByName('Rain garden'),
    inspect(amount) { phase.closeup = amount; for (const f of details) f(); },
    reveal(amount) { for (const f of reveals) f(amount); },
  };
}

test('Road, crest sheets and ballistic beads use one depth field, set of routes and stage clock',()=>{
  const {uniforms,phase,road,sheets,drops,frame} = scene();
  for (const mesh of [road,sheets,drops]) {
    for (const key of ['traffic','velocity','grain','moving','clock']) {
      assert.equal(mesh.material.uniforms[key],uniforms[key]);
    }
  }
  assert.equal(road.material.uniforms.seconds,phase.time);
  assert.equal(uniforms.clock,phase.time);
  const street = road.material.fragmentShader;
  assert.ok(street.includes(roadWater) && street.includes(wake));
  assert.match(street,/rough \+= trackFlow\.xy/);
  assert.match(street,/water \*= 1\.-\.67\*trackFlow\.z/);
  for (const mesh of [sheets,drops]) assert.ok(mesh.material.vertexShader.includes(launch));
  assert.match(launch,/depthAt\(source,clock-age\)/);
  assert.match(launch,/age\*\(rise-4\.905\*age\)/);
  frame(24.7);
  const snapshot = uniforms.traffic.value.map(p=>p.toArray());
  phase.enabled = false;
  frame(0);
  assert.equal(uniforms.moving.value,0);
  phase.enabled = true;
  frame(24.7);
  assert.equal(uniforms.moving.value,1);
  assert.deepEqual(uniforms.traffic.value.map(p=>p.toArray()),snapshot);
});

test('Both spray layers emerge from all four fastback wheels on every route and stay attached across views',()=>{
  const {root,uniforms,frame,cars,drops,sheets,inspect,reveal} = scene();
  const fleet = root.getObjectByName('Grand touring cars');
  const matrix = new THREE.Matrix4();
  const {position,scatter} = drops.geometry.attributes;
  assert.ok(scatter.array.every(x=>x>=0 && x<=1));
  const {part,position:base} = sheets.geometry.attributes;
  const launches = new Map();
  for (let i=0;i<part.count;i++) {
    assert.notEqual(part.getY(i),6);
    if (part.getY(i)!==7) continue;
    const key = [part.getX(i),base.getX(i),base.getZ(i)].join();
    launches.set(key,(launches.get(key)??0)+1);
  }
  assert.equal(launches.size,48);
  assert.ok([...launches.values()].every(n=>n===48));
  frame(12);
  const previous = cars.map(c=>new THREE.Vector2(c.x,c.z));
  frame(12.1);
  for (const [i,car] of cars.entries()) {
    const v = uniforms.velocity.value[i+1];
    const delta = previous[i].addScaledVector(v,.1).distanceTo(new THREE.Vector2(car.x,car.z));
    if (delta>1e-8) {
      assert.equal(car.fade,0);
      assert.ok(Math.abs(delta-(car.dx ? 120 : 84))<1e-8);
    }
  }
  for (const zoom of [0,1,0]) {
    inspect(zoom);
    const seen = new Map();
    for (let i=0;i<drops.geometry.drawRange.count;i++) {
      const id = position.getZ(i), axle = position.getX(i), side = position.getY(i);
      const key = [id,axle,side].join();
      assert.ok(launches.has(key));
      seen.set(key,(seen.get(key)??0)+1);
      if (seen.get(key)>1) continue;
      fleet.getMatrixAt(id-1,matrix);
      const expected = new THREE.Vector3(axle>0 ? 1.435 : -1.415,0,side*.8).applyMatrix4(matrix);
      const {dx,dz} = cars[id-1];
      assert.ok(expected.distanceTo(new THREE.Vector3(dx*axle-dz*side*.6424,0,dz*axle+dx*side*.6424))<1e-6);
    }
    assert.equal(seen.size,48);
    assert.ok([...seen.values()].every(n=>n===(zoom ? 64 : 32)));
  }
  const frozen = position.array.slice();
  for (const w of [1170,730,1170]) {
    drops.onBeforeRender({getCurrentViewport:v=>v.set(0,0,1000,w)});
    assert.equal(drops.material.uniforms.pixels.value,w);
    assert.deepEqual(position.array,frozen);
    assert.equal(uniforms.clock.value,12.1);
  }
  for (const t of [0,.42,1]) {
    reveal(t);
    assert.equal(drops.visible,sheets.visible);
    assert.equal(drops.scale.y,sheets.scale.y);
  }
});

test('Overview retains 39328 traffic triangles including reflections and one main-view point draw',()=>{
  const {street,root,drops} = scene();
  let triangles = 0;
  for (const mesh of street) for (const layer of [0,reflections]) {
    if (mesh.layers.isEnabled(layer)) triangles += mesh.geometry.index.count/3*(mesh.count??1);
  }
  assert.equal(triangles,39328);
  assert.deepEqual(root.children.filter(n=>n.isPoints),[drops]);
  assert.ok(drops.layers.isEnabled(0) && !drops.layers.isEnabled(reflections));
  assert.ok(drops.material.transparent && !drops.material.depthWrite && drops.material.forceSinglePass);
  const hits = [];
  drops.raycast({},hits);
  assert.deepEqual(hits,[]);
});

test('visible wet wheel contacts set the energy and bearing of road spray',()=>{
  const kit={phase:{},soundPoint(_,x){return {x:x*.01,y:0,z:x*.022};}};
  const left={path:0,x:-15,z:12.4,dx:1,dz:0,fade:1};
  const right={...left,x:15};
  const measure=(cars,t)=>{
    roadSound(kit,cars,t);
    return [...kit.phase.soundLevels];
  };
  assert.deepEqual(measure([{...right,fade:0}],28),[0,0]);
  assert.deepEqual(measure([{...right,x:110}],28),[0,0]);
  const [west,force]=measure([left],28);
  assert.ok(Math.abs(west+.33)<1e-8 && force>.45);
  const [east,other]=measure([right],28);
  assert.ok(Math.abs(east-.33)<1e-8 && other>.45);
  const [pan,both]=measure([right,left],28);
  assert.ok(Math.abs(pan-(west*force**2+east*other**2)/(force**2+other**2))<1e-8);
  assert.ok(both>Math.max(force,other) && both<=1);
  assert.ok(measure([right],0)[1]<other*.1);
  const {cars,frame}=scene();
  frame(10.125);
  const passage=cars.find(c=>c.dx===1 && c.crossing===11.3);
  assert.equal(passage.z,12.4);
  assert.ok(Math.abs(passage.x-25.625)<1e-6);
  assert.ok(axlePressure(passage,1,10.125)>1);
  assert.ok(measure([passage],10.125)[1]>.19);
  kit.soundPoint=()=>undefined;
  assert.deepEqual(measure([left,right],28),[0,0]);
});
