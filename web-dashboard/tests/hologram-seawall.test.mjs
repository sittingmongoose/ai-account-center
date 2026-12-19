import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { seawall } from '../hologram/worlds/seawall.js';

function coast(mode) {
  const root=new THREE.Group(), callbacks={};
  const light={
    daylight:{value:0}, twilight:{value:0}, sun:{value:new THREE.Vector3(-1,.4,-.4).normalize()},
    perspective:{value:new THREE.Vector3(0,50,145)}, sweepAngle:{value:.12},
    seconds:{value:0}, grain:{value:null}, litStone:{value:new THREE.Vector2()},
  };
  const kit={root};
  for (const key of ['animate','tick','release']) kit[key]=fn=>{ callbacks[key]=fn; };
  seawall(kit,light,mode);
  const [wall,vents,rock,water,drops]=root.children;
  return {root,light,wall,vents,rock,water,drops,...callbacks};
}

function top(mesh,x,z) {
  const hits=[];
  const ray=new THREE.Raycaster(new THREE.Vector3(x,10,z),new THREE.Vector3(0,-1,0));
  THREE.Mesh.prototype.raycast.call(mesh,ray,hits);
  return hits.reduce((y,hit)=>Math.max(y,hit.point.y),-Infinity);
}

function bounds(mesh) {
  mesh.geometry.computeBoundingBox();
  return mesh.geometry.boundingBox;
}

test('The seawall stays out of week and city views and keeps the shore, pick and draw budgets',()=>{
  for (const mode of ['map','week','city']) assert.equal(coast(mode).root.children.length,0);
  for (const mode of ['day','dial']) {
    const {root,release}=coast(mode);
    let draws=0, triangles=0;
    for (const mesh of root.children) {
      const {material,geometry}=mesh;
      draws+=material.transparent && material.side===THREE.DoubleSide && !material.forceSinglePass?2:1;
      assert.equal(mesh.userData.light,true);
      assert.equal(mesh.userData.unlit,true);
      const hits=[];
      mesh.raycast(null,hits);
      assert.deepEqual(hits,[]);
      assert.ok(mesh.layers.isEnabled(0));
      assert.equal(mesh.layers.isEnabled(2),!material.transparent);
      assert.equal(material.depthWrite,!material.transparent);
      assert.ok(bounds(mesh).min.z>=2.4);
      for (const {array} of Object.values(geometry.attributes)) assert.ok(array.every(Number.isFinite));
      if (!mesh.isMesh) continue;
      const {position}=geometry.attributes;
      const {array}=geometry.index;
      assert.ok(array.every(i=>i<position.count));
      triangles+=array.length/3;
      const a=new THREE.Vector3(), b=a.clone(), c=a.clone();
      for (let i=0;i<array.length;i+=3) {
        a.fromBufferAttribute(position,array[i]);
        b.fromBufferAttribute(position,array[i+1]);
        c.fromBufferAttribute(position,array[i+2]);
        assert.ok(b.sub(a).cross(c.sub(a)).lengthSq()>1e-14,mesh.name);
      }
    }
    assert.ok(draws<=5);
    assert.ok(triangles>0 && triangles<24000,String(triangles));
    release();
  }
});

test('Two staggered courses support every hour at the glass base and each hour has one recessed rim light',()=>{
  for (const mode of ['dial','day']) {
    const {wall,vents,rock,release}=coast(mode);
    const {position,finish}=wall.geometry.attributes;
    const joints=[[],[]];
    for (let i=0;i<position.count;i++) {
      if (finish.getY(i)<.99 && Math.abs(finish.getY(i)-.24)>.001) continue;
      joints[finish.getW(i)].push(new THREE.Vector3().fromBufferAttribute(position,i));
    }
    assert.ok(joints[0].length>=32 && joints[1].length>=32);
    for (const p of joints[0]) {
      assert.ok(joints[1].every(q=>Math.hypot(q.x-p.x,q.z-p.z)>.29));
    }
    if (mode==='day') {
      const {min,max}=bounds(wall);
      assert.ok(Math.abs(min.x+34)<.04 && Math.abs(max.x-34)<.04);
      assert.ok(Math.abs(max.z-min.z-2.54)<.06);
    }
    const lamps=new Map();
    const lens=vents.geometry.attributes;
    for (let i=0;i<lens.position.count;i++) {
      if (lens.finish.getY(i)!==3 || lens.finish.getZ(i)!==0) continue;
      lamps.set(lens.finish.getW(i),new THREE.Vector3().fromBufferAttribute(lens.position,i));
    }
    assert.equal(lamps.size,24);
    for (let i=0;i<24;i++) {
      const a=i*Math.PI/12;
      const x=mode==='day'?(i-11.5)*2.78:26*Math.sin(a);
      const z=mode==='day'?15.6:12.8-10.4*Math.cos(a);
      const y=top(wall,x,z+.0001);
      assert.ok(Math.abs(y-1.32)<.0001,`${mode} hour ${i} height ${y}`);
      assert.ok(top(rock,x,z)<1.32);
      const lamp=lamps.get(i);
      assert.ok(lamp.y>1.32 && lamp.y<1.38);
      const distance=Math.hypot(x-lamp.x,z-lamp.z);
      assert.ok(distance>1.09 && distance<1.31);
      assert.ok(lamp.z>=z-.0001);
    }
    release();
  }
});

test('The dial reef has separate crags and shoals while both day outcrops stay at the ends',()=>{
  const dial=coast('dial'), day=coast('day');
  const {min,max}=bounds(dial.rock);
  assert.ok(min.x< -10 && max.x>8 && min.z>8 && max.z<17);
  assert.ok(min.y<-.35 && max.y>2.25 && max.y<3);
  assert.ok(top(dial.rock,-6,11.3)>1.8 && top(dial.rock,1.7,11.1)>1.8);
  assert.ok(top(dial.rock,-3,12.6)<1.4);
  assert.ok(bounds(day.rock).min.x< -37 && bounds(day.rock).max.x>37);
  const {position}=day.rock.geometry.attributes;
  for (let i=0;i<position.count;i++) assert.ok(Math.abs(position.getX(i))>32);
  day.release();
  dial.release();
});

test('Water spills from the lip through sea level with a breaking crest and ballistic spray at the reef',()=>{
  const {water,drops,release}=coast('dial');
  const {position,finish}=water.geometry.attributes;
  const ribbons=new Map();
  let jets=0, foam=0;
  for (let i=0;i<position.count;i++) {
    const p=new THREE.Vector3().fromBufferAttribute(position,i);
    if (finish.getX(i)===0) foam++;
    if (finish.getX(i)===2 && p.y>1.2 && p.z>14 && Math.abs(p.x)<6) jets++;
    if (finish.getX(i)!==1) continue;
    const stream=finish.getW(i);
    if (!ribbons.has(stream)) ribbons.set(stream,new THREE.Box3());
    ribbons.get(stream).expandByPoint(p);
  }
  assert.ok(ribbons.size>=20 && jets>10 && foam>500);
  for (const {min,max} of ribbons.values()) assert.ok(max.y>1.32 && min.y<0);
  const spray=drops.geometry.attributes;
  let high=0;
  for (let i=0;i<spray.position.count;i++) {
    const vy=spray.velocity.getY(i), y=spray.position.getY(i);
    const peak=y+vy*vy/19.62;
    const t=(vy+Math.sqrt(vy*vy+19.62*y))/9.81;
    const z=spray.position.getZ(i)+t*(spray.velocity.getZ(i)-.18*t);
    assert.ok(vy>0 && peak<3.1 && z>=2.4);
    if (peak>1.7 && spray.position.getZ(i)>14) high++;
  }
  assert.ok(high>40);
  release();
});

test('Shared light, repeatable reveal, reduced motion clock and relief texture cleanup',()=>{
  const {root,light,wall,animate,tick,release}=coast('dial');
  const {uniforms}=wall.material;
  for (const mesh of root.children) {
    assert.equal(mesh.material.uniforms,uniforms);
    for (const key of Object.keys(light)) assert.equal(uniforms[key],light[key]);
  }
  animate(0);
  assert.ok(root.children.every(mesh=>!mesh.visible));
  animate(.21);
  const mid=uniforms.rise.value;
  assert.ok(mid>0 && mid<1);
  tick(1.5);
  assert.ok(uniforms.pulse.value.x<-.9);
  animate(1);
  tick(0);
  assert.ok(root.children.every(mesh=>mesh.visible));
  assert.equal(uniforms.rise.value,1);
  assert.deepEqual(uniforms.pulse.value.toArray(),[1,0]);
  animate(.21);
  assert.equal(uniforms.rise.value,mid);
  let disposed=0;
  uniforms.relief.value.addEventListener('dispose',()=>disposed++);
  release();
  assert.equal(disposed,1);
});
