import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { coveCorals } from '../hologram/worlds/cove-corals.js';

function scene() {
  const root=new THREE.Group();
  const light={eye:{value:new THREE.Vector3(0,28,72)}};
  for(const key of ['seconds','flash','flare','reveal','horizon']) light[key]={value:1};
  coveCorals({root},light);
  return {meshes:root.children,light};
}

test('the reef shares the cove clock, writes depth and leaves chart picking alone',()=>{
  const {meshes,light}=scene();
  let triangles=0;
  assert.deepEqual(meshes.map(m=>m.name),['Cove coral gardens','Cove reef fish','Spotted eagle ray','Spotted eagle ray shadow']);
  for(const mesh of meshes.slice(0,2)) {
    assert.equal(mesh.userData.light,true);
    assert.equal(mesh.material.transparent,false);
    assert.equal(mesh.material.depthWrite,true);
    assert.equal(mesh.material.depthTest,true);
    for(const [key,value] of Object.entries(light)) assert.equal(mesh.material.uniforms[key],value);
    const hits=[];
    mesh.raycast(new THREE.Raycaster(),hits);
    assert.deepEqual(hits,[]);
    const {index,attributes}=mesh.geometry;
    triangles+=index.count/3;
    for(const attribute of Object.values(attributes)) {
      assert.equal(attribute.count,attributes.position.count);
      assert.ok(attribute.array.every(Number.isFinite));
    }
    assert.ok(index.array.every(i=>i<attributes.position.count));
    const points=[new THREE.Vector3(),new THREE.Vector3(),new THREE.Vector3()];
    const face=new THREE.Triangle(...points);
    for(let i=0;i<index.count;i+=3) {
      points.forEach((p,k)=>p.fromBufferAttribute(attributes.position,index.getX(i+k)));
      assert.ok(face.getArea()>1e-8);
    }
  }
  assert.ok(triangles<=19000);
});

test('six rooted gardens and eight outer banks stay submerged through current, folding and refraction',()=>{
  const {meshes:[reef]}=scene();
  const {position,mark,expansion}=reef.geometry.attributes;
  const centers=[[21,12],[-21,12],[14,21],[-14,21],[26,3],[-26,3]];
  const banks=[[-22,26.5,-49,32],[20,27,43,44],[-12,32,-26,54],[8,34,19,59],
    [-26,15.8,-57,20],[26,15.2,51,24],[-20,-10,-33,13],[19,-12,31,14]];
  const colonies=banks.map(()=>({roots:0,crown:0,sway:0}));
  const gardens=centers.map(()=>({roots:0,crown:0,sway:0}));
  for(let i=0;i<position.count;i++) {
    const x=position.getX(i),y=position.getY(i),z=position.getZ(i);
    const r=Math.hypot(x,z);
    const drift=Math.SQRT2*(mark.getW(i)-.017*y);
    assert.ok(y>=-2.2&&y<-.08);
    let garden;
    const dx=expansion.getX(i),dz=expansion.getY(i);
    if(dx===0&&dz===0) {
      assert.ok(r-drift>22&&r+drift<=31);
      garden=gardens[centers.findIndex(([u,v])=>Math.hypot(x-u,z-v)<2.1)];
    } else {
      assert.ok(Math.hypot(x,z-5.5)-drift>22&&r+drift<37);
      assert.ok(Math.hypot(x+dx,z+dz-3.15)-drift>26);
      assert.ok(Math.hypot(x+dx,y,z+dz)+drift<reef.geometry.boundingSphere.radius);
      garden=colonies[banks.findIndex(([u,v,a,b])=>Math.hypot(x-u,z-v)<3.2 &&
        Math.hypot(x+dx-a,z+dz-b)<5.6)];
    }
    assert.ok(garden);
    if(y< -2.1) garden.roots++;
    if(y>-.5) garden.crown++;
    if(mark.getW(i)>(dx||dz ? .012 : .025)) garden.sway++;
  }
  for(const garden of gardens) {
    assert.ok(garden.roots>30&&garden.crown>12&&garden.sway>50);
  }
  for(const colony of colonies) {
    assert.ok(colony.roots>=18&&colony.crown>=8&&colony.sway>=50,JSON.stringify(colony));
  }
});

test('both panels have identical schools, three species, flexible fins and paired gill covers',()=>{
  const fish=()=>scene().meshes[1].geometry.attributes;
  const a=fish(),b=fish();
  for(const key of Object.keys(a)) assert.deepEqual(a[key].array,b[key].array);
  const schools=new Map(), species=new Set();
  for(let i=0;i<a.position.count;i++) {
    const bearing=a.route.getX(i), phase=a.route.getZ(i);
    if(!schools.has(bearing)) schools.set(bearing,new Map());
    const school=schools.get(bearing);
    if(!school.has(phase)) school.set(phase,new Set());
    school.get(phase).add(a.mark.getW(i)*Math.sign(a.position.getZ(i))||a.mark.getW(i));
    species.add(a.mark.getX(i));
  }
  assert.equal(schools.size,6);
  assert.equal(species.size,3);
  for(const school of schools.values()) {
    assert.equal(school.size,5);
    for(const parts of school.values()) assert.deepEqual(parts,new Set([0,1,2,3,-3,4,-4]));
  }
});
