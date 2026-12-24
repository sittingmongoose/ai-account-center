import assert from 'node:assert/strict';
import test from 'node:test';
import { Mesh, Raycaster, Triangle, Vector3 } from 'three';
import { prairieDamage } from '../hologram/worlds/prairie-damage.js';
import { glass, leaves, metal, plank } from '../hologram/worlds/farm-mesh.js';

function farm() {
  let seed = 715;
  const random = () => (seed = (Math.imul(seed,1664525)+1013904223) >>> 0)/4294967296;
  const seconds = { value: 0 };
  const draws = [];
  const result = prairieDamage((name,geometry,material,order) => {
    const mesh = new Mesh(geometry,material);
    draws.push({ name,order });
    return mesh;
  },random,seconds);
  assert.deepEqual(draws,[{ name: 'Wind damage',order: 0 }]);
  assert.equal(result.material.uniforms.seconds,seconds);
  return result;
}

test('the farm shares one indexed draw with wind and debris within the mobile storm budget', t => {
  const { geometry } = farm();
  const { position, finish, motion } = geometry.attributes;
  const index = geometry.index.array;
  t.diagnostic(position.count+' vertices and '+index.length/3+' triangles');
  assert.ok(index.length/3<22000);
  assert.ok(index instanceof Uint16Array);
  for (const attr of Object.values(geometry.attributes)) {
    assert.equal(attr.count,position.count);
    assert.ok(attr.array.every(Number.isFinite));
  }
  const tri = new Triangle();
  for (let i=0; i<index.length; i+=3) {
    const a = index[i], b = index[i+1], c = index[i+2];
    tri.setFromAttributeAndIndices(position,a,b,c);
    assert.ok(tri.getArea()>0);
    for (const j of [b,c]) {
      assert.equal(finish.getX(j),finish.getX(a));
      assert.equal(motion.getW(j),motion.getW(a));
      if (motion.getW(a)>0) {
        assert.equal(motion.getX(j),motion.getX(a));
        assert.equal(motion.getY(j),motion.getY(a));
        assert.equal(motion.getZ(j),motion.getZ(a));
      }
    }
  }
});

test('barn braces, recessed door gap, broken pane, sagging gutter and roof tear have physical depth', () => {
  const mesh = farm();
  const ray = new Raycaster();
  function surface(origin,direction) {
    ray.set(new Vector3(...origin),new Vector3(...direction));
    const hit = ray.intersectObject(mesh)[0];
    assert.ok(hit);
    return { ...hit.point, finish: mesh.geometry.attributes.finish.getX(hit.face.a) };
  }
  const front = (x,y) => surface([x,y,-6.15],[0,0,-1]);
  const top = x => surface([x,5.2,-9.55],[0,-1,0]);
  const brace = front(30.19,1.61), plankFace = front(29.95,1.63), gap = front(31.28,1.62);
  assert.ok(brace.z>plankFace.z+.07 && plankFace.z>gap.z+.42);
  assert.equal(front(29.66,2.701).finish,metal);
  assert.equal(front(35.69,1.95).finish,glass);
  assert.equal(front(39.15,1.932).finish,plank);
  assert.equal(front(36.4,4.06).finish,glass);
  assert.equal(front(39.66,2.28).finish,metal);
  assert.equal(top(37.65).finish,metal);
  assert.ok(top(37.65).y>top(38.122).y+.8);
});

test('foliage moves from rooted trees and the tractor stays on the road clear of all five readings', () => {
  const mesh = farm();
  const { position, motion, finish } = mesh.geometry.attributes;
  const trees = new Set();
  let tractorHeight = 0, wheels = 0;
  for (let i=0; i<position.count; i++) {
    const x = position.getX(i), y = position.getY(i), z = position.getZ(i);
    if (finish.getX(i)===leaves) {
      assert.ok(motion.getW(i)<0);
      if (y>4) trees.add(motion.getX(i));
    }
    if (z>0 && finish.getX(i)===metal) {
      const road = 24+.38*z+4*Math.sin(.077*z);
      assert.ok(Math.abs(x-road)<2.74);
      assert.equal(motion.getW(i),0);
      tractorHeight = Math.max(tractorHeight,y);
      if (y<.18) wheels++;
    }
  }
  assert.equal(trees.size,3);
  assert.ok(tractorHeight>2.7 && wheels>20);
  for (const x of [-65,0,65]) {
    const eye = new Vector3(x,41,139);
    for (let i=0; i<5; i++) {
      for (const y of [.6,13,24]) {
        const target = new Vector3(-23.8+i*10.4,y,2.5);
        const distance = target.distanceTo(eye);
        const ray = new Raycaster(eye,target.sub(eye).normalize(),0,distance);
        assert.deepEqual(ray.intersectObject(mesh),[]);
      }
    }
  }
});

test('roof faces and folded edges share release times while looping debris stays separate', () => {
  const { motion } = farm().geometry.attributes;
  const releases = new Map();
  const parts = new Map();
  let debris = 0;
  for (let i=0; i<motion.count; i++) {
    const w = motion.getW(i);
    if (w<=0) continue;
    if (motion.getY(i)<0) {
      assert.ok(w<1.02);
      debris++;
    } else if (w>=48) {
      const axis=[motion.getX(i),motion.getY(i),motion.getZ(i)];
      const part=parts.get(w)??{axis,count:0};
      assert.deepEqual(axis,part.axis);
      part.count++;
      parts.set(w,part);
    } else {
      assert.ok(w>=3 && motion.getY(i)>4);
      releases.set(w,(releases.get(w) || 0)+1);
    }
  }
  assert.ok(releases.size>40 && releases.size<120);
  assert.ok([...releases.values()].every(count => count===8));
  assert.equal(debris,113*8);
  assert.deepEqual([...parts].sort(([a],[b])=>a-b).map(([w,v])=>[w,v.count]),[
    [48,16],[49,8],[50,12],[51,8],[52,8],[100,10],[101,10],[102,10],[103,10],
  ]);
  for(let w=100;w<=103;w++){
    assert.ok(parts.get(w).axis.every((a,i)=>Math.abs(a-[40.85,.88,-3.65][i])<1e-4));
  }
});
