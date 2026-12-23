import assert from 'node:assert/strict';
import test from 'node:test';
import { Group, Mesh, Raycaster, Vector3 } from 'three';
import { tractorPose } from '../hologram/worlds/farm-ground.js';
import { lantern, leaves, metal, shingle, tire, plank, hay } from '../hologram/worlds/farm-mesh.js';
import { prairieWind } from '../hologram/worlds/farm-wind.js';
import { twister } from '../hologram/worlds/twister.js';
import { wheat } from '../hologram/worlds/wheat.js';

function field(count) {
  const root = new Group();
  const phase = { enabled: true };
  const ticks = [];
  const kit = {
    root, phase, exhibit: { items: Array(count) },
    tick: fn => ticks.push(fn), prepareView() {}, animate() {},
    release(fn) { kit.cleanup = fn; },
  };
  wheat(kit,5.2*(count-1));
  return { kit, ticks, land: root.children[0], wheat: root.children[1] };
}

function storm(t) {
  const scene = field(5);
  twister(scene.kit);
  t.after(scene.kit.cleanup);
  return { ...scene, farm: scene.kit.root.getObjectByName('Wind damage') };
}

function onRoad(x,z) {
  const dx = x-tractorPose.x, dz = z-tractorPose.z;
  const c = Math.cos(tractorPose.yaw), s = Math.sin(tractorPose.yaw);
  return [c*dx-s*dz,s*dx+c*dz];
}

test('wheat roots meet the actual terrain and clear the silo yard and tire tracks on every page', () => {
  for (let count=1; count<=5; count++) {
    const { land, wheat } = field(count);
    const terrain = new Mesh(land.geometry,land.material);
    const ray = new Raycaster();
    const roots = wheat.geometry.attributes.rootSeed;
    assert.equal(roots.count,wheat.geometry.instanceCount);
    assert.ok(roots.count>6300 && roots.count<=6950);
    const coverage = new Set();
    for (let i=0; i<roots.count; i++) {
      const x = roots.getX(i), z = roots.getZ(i);
      const [u,v] = onRoad(x,z);
      assert.ok(Math.abs(u-1)>3 || Math.abs(v)>1.81);
      assert.ok(Math.hypot(Math.max(0,Math.abs(x+3)-5.2*(count-1)),z+2)>5.9);
      if (x>=-24 && x<24 && z>=6 && z<18) coverage.add(Math.floor(x/2)+':'+Math.floor(z/2));
      if (i%191) continue;
      ray.set(new Vector3(x,30,z),new Vector3(0,-1,0));
      const hit = ray.intersectObject(terrain)[0];
      assert.ok(hit);
      const burial = hit.point.y-roots.getY(i);
      assert.ok(burial>0 && burial<.1);
    }
    assert.equal(coverage.size,24*6);
  }
});

test('the field, trees, fence and flying debris share one wind function and freeze on the same tick', t => {
  const { kit, ticks, land, wheat, farm } = storm(t);
  for (const shader of [land.material.fragmentShader,wheat.material.vertexShader,farm.material.vertexShader]) {
    assert.ok(shader.includes(prairieWind));
  }
  for (const [enabled,time] of [[true,.438],[true,12.25],[false,24],[true,37.85]]) {
    kit.phase.enabled = enabled;
    for (const tick of ticks) tick(time);
    for (const mesh of [land,wheat,farm]) {
      assert.equal(mesh.material.uniforms.seconds.value,enabled ? time : 0);
      assert.equal(mesh.raycast(),undefined);
    }
  }
});

test('every tree has seeded two-ended leaf sprays and grounded branches', t => {
  const { position, motion, surface, finish } = storm(t).farm.geometry.attributes;
  const trees = new Map();
  for (let i=0; i<position.count; i++) {
    if (motion.getW(i)>=0 || motion.getW(i)<=-.04) continue;
    const root = motion.getX(i);
    if (!trees.has(root)) trees.set(root,{ min: Infinity, sprays: new Set() });
    const tree = trees.get(root);
    tree.min = Math.min(tree.min,position.getY(i));
    if (finish.getX(i)!==leaves) continue;
    const seed = surface.getZ(i);
    assert.ok(seed>0);
    assert.deepEqual([0,1,2,3].map(j => surface.getZ(i+j)),Array(4).fill(seed));
    assert.deepEqual([0,1,2,3].map(j => surface.getY(i+j)),[0,0,1,1]);
    tree.sprays.add(seed);
    i+=3;
  }
  assert.equal(trees.size,3);
  for (const tree of trees.values()) assert.ok(tree.min<=0 && tree.sprays.size>800);
});

test('all four tires touch the road, the barn opens to a lit recess and every shed shingle retains relief', t => {
  const { farm } = storm(t);
  const { position, surface, finish, motion } = farm.geometry.attributes;
  const wheels = new Map();
  let porch = 0;
  for (let i=0; i<position.count; i++) {
    const x = position.getX(i), y = position.getY(i), z = position.getZ(i);
    if (finish.getX(i)===lantern && x>37 && y>2) porch++;
    const move=motion.getW(i);
    if (move>0 && motion.getY(i)>0) {
      const cover=move<=48 || move===50;
      assert.equal(finish.getX(i),cover?metal:plank);
      assert.equal(surface.getW(i),cover?shingle.relief:move>=100?hay.relief:0);
    }
    if(finish.getX(i)===plank && surface.getW(i)===hay.relief){
      assert.ok(y>=0 && y<1.83 && x>39 && x<45);
      continue;
    }
    if (surface.getW(i)!==tire.relief) continue;
    assert.equal(finish.getX(i),metal);
    const [u,v] = onRoad(x,z);
    const wheel = Math.sign(u)+':'+Math.sign(v);
    wheels.set(wheel,Math.min(wheels.get(wheel) ?? Infinity,y));
  }
  assert.ok(porch>=8);
  assert.equal(wheels.size,4);
  for (const y of wheels.values()) assert.ok(Math.abs(y)<.01);
  const ray = new Raycaster(new Vector3(31.15,1.62,-6.8),new Vector3(0,0,-1));
  const hit = ray.intersectObject(new Mesh(farm.geometry,farm.material))[0];
  assert.ok(hit.point.z< -8.5);
  assert.equal(finish.getX(hit.face.a),lantern);
});

test('distant hedges, cypresses and farm roofs break the ridges around all four sides', () => {
  const { kit, land } = field(5);
  const mesh = kit.root.getObjectByName('Prairie shelterbelts');
  const { position, detail } = mesh.geometry.attributes;
  const areas = Array.from({length:4},() => ({ types: new Set(), lines: new Set() }));
  assert.ok(mesh.geometry.index.count/3<6000);
  assert.equal(mesh.material.uniforms.seconds,land.material.uniforms.seconds);
  for (let i=0; i<position.count; i++) {
    const x = position.getX(i), z = position.getZ(i);
    const depth = Math.max(Math.abs(x),Math.abs(z));
    assert.ok(depth>43 && depth<240);
    const side = Math.abs(x)>Math.abs(z) ? (x<0 ? 0 : 1) : (z<0 ? 2 : 3);
    const area = areas[side];
    area.types.add(detail.getZ(i));
    if (detail.getZ(i)===2 && detail.getY(i)>0) area.lines.add(Math.floor(depth/45));
  }
  for (const area of areas) {
    assert.equal(area.types.size,5);
    assert.ok(area.lines.size>=4 && area.lines.has(5));
  }
});
