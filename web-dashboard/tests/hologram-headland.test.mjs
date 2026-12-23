import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { headland } from '../hologram/worlds/headland.js';

const coasts={'the open coast':'day','the coast behind the clock':'dial','the coast behind the week':'map'};

function build(heatView) {
  const root=new THREE.Group(), cleanup=[];
  const phase={time:{value:0}};
  const light={
    daylight:{value:0}, twilight:{value:0}, sweepAngle:{value:0},
    sun:{value:new THREE.Vector3(0,1,0)}, grain:{value:new THREE.Texture()},
  };
  headland({root,phase,release:fn=>cleanup.push(fn),exhibit:{heatView}},light);
  return {
    root, cleanup, light, phase,
    island:root.getObjectByName('Weathered headland'),
    trail:root.getObjectByName('Keeper trail'),
    grass:root.getObjectByName('Sea grass'),
  };
}

function top(mesh,x,z) {
  const ray=new THREE.Raycaster(new THREE.Vector3(x,30,z),new THREE.Vector3(0,-1,0));
  const hits=[];
  THREE.Mesh.prototype.raycast.call(mesh,ray,hits);
  return hits.reduce((h,hit)=>Math.max(h,hit.point.y),-Infinity);
}

test('headland stays inside its shore, draw and triangle limits and never intercepts a pick',()=>{
  const {root}=build();
  const again=build();
  assert.ok(root.children.length<=5);
  let triangles=0;
  for (const mesh of root.children) {
    const {geometry:g}=mesh;
    assert.equal(mesh.userData.unlit,true);
    assert.equal(mesh.userData.light,true);
    const hits=[];
    mesh.raycast(null,hits);
    assert.deepEqual(hits,[]);
    assert.deepEqual(g.attributes.position.array,again.root.getObjectByName(mesh.name).geometry.attributes.position.array);
    g.computeBoundingBox();
    assert.ok(g.boundingBox.min.z>=-22 && g.boundingBox.max.z<=3);
    assert.ok(g.boundingBox.max.y<=14.5 && g.boundingBox.max.z<2.7);
    assert.ok(g.attributes.normal.array.every(Number.isFinite));
    assert.ok(g.boundingBox.min.x>=-40 && g.boundingBox.max.x<=40);
    triangles+=g.index.count/3;
    const a=new THREE.Vector3(), b=a.clone(), c=a.clone();
    for (let i=0; i<g.index.count; i+=3) {
      a.fromBufferAttribute(g.attributes.position,g.index.getX(i));
      b.fromBufferAttribute(g.attributes.position,g.index.getX(i+1));
      c.fromBufferAttribute(g.attributes.position,g.index.getX(i+2));
      assert.ok(b.sub(a).cross(c.sub(a)).lengthSq()>1e-14);
    }
  }
  assert.ok(triangles<=34000,String(triangles));
});

for (const [coast,heatView] of Object.entries(coasts)) {
test('both buildings have level ground, with high crags behind the house and boulders at the wave impact on '+coast,()=>{
  const {island,grass,trail}=build(heatView);
  function landing(x,z) {
    assert.ok(Math.abs(top(island,x,z)-7)<1e-5,`ground at ${x}, ${z}`);
    assert.ok(top(grass,x,z)<7);
  }
  for (let i=0; i<=8; i++) {
    for (let j=0; j<=6; j++) landing(-15.875+(i-4)*1.2,-7.17+(j-3)*3.05/3);
  }
  const c=Math.cos(1.13), s=Math.sin(1.13);
  for (const x of [-2.62,0,2.62]) {
    for (const z of [-4.4,0,4.4]) landing(-15.875+c*x+s*z,-7.782-s*x+c*z);
  }
  for (const [x,z] of [
    [-20.207,-3.317],[-19.212,-3.075],[-17.236,-2.319],[-15.384,-1.582],
    [-13.804,-1.358],[-11.62,-1.808],[-9.439,-3.314],[-7.957,-4.368],[-7.117,-3.677],
    [-5.344,-3.281],[-3.527,-3.464],[-1.86,-4.208],[-.518,-5.432],[.329,-6.897],[.653,-8.102],
  ]) landing(x,z);
  for (let i=0; i<32; i++) {
    const a=i*Math.PI/16;
    for (const r of [2.2,4.4]) landing(-5+Math.cos(a)*r,-9+Math.sin(a)*r);
  }
  landing(-5,-9);
  assert.ok(top(island,-21,-14.6)>10);
  assert.ok(top(island,11,-6)>.65);
  assert.ok(top(island,10.5,-6)>1.4);
  assert.ok(Math.abs(top(trail,-20.008,-4.128)-7)<.06);
});
}

test('broken ridges rise left of the cottage and descend in shelves to the impact rocks',()=>{
  const {island,grass}=build();
  const crest=[[-28.35,-7.3],[-25.71,-10.1],[-23.16,-11.4],[-21,-13.7]].map(([x,z])=>top(island,x,z));
  assert.ok(crest[0]>5 && crest[3]>14);
  for (let i=1;i<crest.length;i++) assert.ok(crest[i]>crest[i-1]+1.25);
  for (const [x,z] of [[-23.16,-11.4],[-22.46,-10.37]]) {
    assert.ok(top(grass,x,z)>top(island,x,z)+.6);
  }
  const apron=[[3.31,-7.1],[6.82,-6.01],[8.23,-7.84],[10.48,-6.03],[11.8,-6.67]]
    .map(([x,z])=>top(island,x,z));
  assert.ok(apron[0]>6.5 && apron.at(-1)>1);
  for (let i=1;i<apron.length;i++) assert.ok(apron[i]<apron[i-1]-.6);
  assert.ok(top(island,4.41,-4.7)<apron[1]);
  assert.ok(top(island,-6.81,.1)>3.8);
  assert.ok(top(island,-10.18,-.87)>6.5);
});

test('the shadow map includes the shrub canopy, descending steps and spray ledges',()=>{
  const {island,grass,trail}=build();
  const {data,width}=island.material.uniforms.heights.value.image;
  for (const [caster,x,z] of [[grass,-23.16,-11.4],[trail,-25,0],[trail,-24.2,1.5],[island,6.82,-6.01]]) {
    const column=Math.floor((x+32)*8), row=Math.floor((z+23)*8);
    assert.ok(Math.abs(data[width*row+column]/8-top(caster,x,z))<.22);
  }
});

for (const [coast,heatView] of Object.entries(coasts)) {
test('descending stone treads stay clear of the rocks and sea grass on both sides of the bend on '+coast,()=>{
  const {trail,island,grass}=build(heatView);
  const {attributes:{position,finish},index}=trail.geometry;
  const treads=new Map(), visible=new Set();
  const direction=new THREE.Vector3(.22,.21,1).normalize();
  for (let i=0; i<index.count; i+=3) {
    if (finish.getX(index.getX(i))!==3) continue;
    const points=[0,1,2].map(k=>new THREE.Vector3().fromBufferAttribute(position,index.getX(i+k)));
    const [a,b,c]=points;
    if (a.y!==b.y || a.y!==c.y) continue;
    assert.ok(b.clone().sub(a).cross(c.clone().sub(a)).y>0);
    const p=a.clone().add(b).add(c).multiplyScalar(1/3);
    for (const v of [a,b,c]) {
      const q=v.clone().lerp(p,.18);
      assert.ok(top(island,q.x,q.z)<p.y);
      assert.ok(top(grass,q.x,q.z)<p.y);
    }
    if (p.y>=7) continue;
    const hits=[];
    const sight=new THREE.Raycaster(p,direction,.001);
    for (const mesh of [trail,island,grass]) THREE.Mesh.prototype.raycast.call(mesh,sight,hits);
    if (!hits.length) visible.add(p.y);
    if (!treads.has(p.y)) treads.set(p.y,[]);
    treads.get(p.y).push(p);
  }
  assert.ok(visible.size>=24);
  const levels=[...treads.keys()].sort((a,b)=>b-a);
  assert.ok(levels.length>=30 && levels[0]>6.7 && levels.at(-1)<1);
  for (let i=1; i<levels.length; i++) {
    const drop=levels[i-1]-levels[i];
    assert.ok(drop>.14 && drop<.23);
    const pair=treads.get(levels[i]);
    assert.equal(pair.length,2);
  }
  const xs=[...treads.values()].flat().map(p=>p.x);
  assert.ok(Math.min(...xs)<-25 && xs.at(-1)>-21);
});
}

test('lanterns sit on the trail and the material shares the sky clock and releases its maps',()=>{
  const {root,trail,light,phase,cleanup}=build();
  const {uniforms}=trail.material;
  for (const key of Object.keys(light)) assert.equal(uniforms[key],light[key]);
  assert.equal(uniforms.breeze,phase.time);
  const {position,finish}=trail.geometry.attributes;
  const lamps=uniforms.lanterns.value;
  assert.equal(lamps.length,2);
  const halos=root.getObjectByName('Lantern halos');
  assert.equal(halos.material.uniforms.daylight,light.daylight);
  assert.equal(halos.material.depthWrite,false);
  assert.equal(halos.material.blending,THREE.AdditiveBlending);
  for (const [i,p] of lamps.entries()) {
    const center=new THREE.Vector3();
    for (let j=0;j<4;j++) {
      center.add(new THREE.Vector3().fromBufferAttribute(halos.geometry.attributes.position,i*4+j));
    }
    assert.ok(center.multiplyScalar(.25).distanceTo(p)<.00001);
    const glass=[];
    for (let i=0; i<position.count; i++) {
      if (finish.getX(i)!==6) continue;
      const v=new THREE.Vector3().fromBufferAttribute(position,i);
      if (v.distanceTo(p)<.4) glass.push(v);
    }
    assert.ok(new THREE.Box3().setFromPoints(glass).containsPoint(p));
  }
  let disposed=0;
  for (const key of ['strata','heights']) uniforms[key].value.addEventListener('dispose',()=>disposed++);
  cleanup.forEach(fn=>fn());
  assert.equal(disposed,2);
});
