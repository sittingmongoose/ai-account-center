import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { canyon } from '../hologram/worlds/canyon.js';

function setting(t,textures,items=[]) {
  const root = new THREE.Group(), cleanup = [], animations = [];
  canyon({
    root,textures,phase:{time:{value:0}},exhibit:{id:'daily',items,max:100},
    color:()=> '#ffbb77',label:()=>new THREE.Mesh(new THREE.PlaneGeometry(6,2)),
    animate:fn=>animations.push(fn),pick:()=>{},
    tick:fn=>fn(0),release:fn=>cleanup.push(fn),
  });
  function dispose() {
    const resources = new Set();
    for (const mesh of root.children) {
      resources.add(mesh.geometry);
      resources.add(mesh.material);
      if (mesh.isInstancedMesh) resources.add(mesh);
    }
    for (const resource of resources) resource.dispose();
    for (const fn of cleanup.splice(0)) fn();
    root.clear();
  }
  t.after(dispose);
  return {root,dispose,frame:t=>animations.forEach(fn=>fn(t))};
}

test('the left arch frames an open window from the survey camera and every cliff crest joins a buried foot',t=>{
  const {root} = setting(t);
  const cliff = root.getObjectByName('Painted cliffs');
  const {geometry} = cliff;
  const eye = new THREE.Vector3(154*Math.cos(.49)*Math.sin(.36),16+154*Math.sin(.49),154*Math.cos(.49)*Math.cos(.36));
  const stone = new THREE.Mesh(geometry,cliff.material);
  function blocked(offset,y) {
    const target = new THREE.Vector3(-61+.866*offset,y,-66-.5*offset);
    const distance = target.distanceTo(eye);
    const ray = new THREE.Raycaster(eye,target.sub(eye).normalize(),0,distance+8);
    return ray.intersectObject(stone).length>0;
  }
  for (const x of [-5,0,5]) {
    assert.equal(blocked(x,8),false);
    assert.equal(blocked(x,14),true);
  }
  for (const x of [-13,13]) assert.equal(blocked(x,7),true);
  const {position} = geometry.attributes;
  const links = Array.from({length:position.count},()=>[]);
  const index = geometry.index.array;
  for (let i=0;i<index.length;i+=3) {
    const a=index[i], b=index[i+1], c=index[i+2];
    links[a].push(b,c);
    links[b].push(a,c);
    links[c].push(a,b);
  }
  const buried = new Set();
  for (let i=0;i<position.count;i++) if (position.getY(i)<0) buried.add(i);
  for (const vertex of buried) for (const next of links[vertex]) buried.add(next);
  assert.equal(buried.size,position.count);
});

test('all instances fit the triangle budget and leave the dates and spires visible',t=>{
  const {root} = setting(t);
  let triangles=0, lowStones=0;
  const matrix = new THREE.Matrix4(), point = new THREE.Vector3();
  for (const mesh of root.children) {
    assert.equal(mesh.userData.light,true);
    const {position} = mesh.geometry.attributes;
    const count = mesh.isInstancedMesh ? mesh.count : 1;
    triangles += (mesh.geometry.index||position).count/3*count;
    if (!mesh.isInstancedMesh) continue;
    for (let i=0;i<count;i++) {
      mesh.getMatrixAt(i,matrix);
      for (let j=0;j<position.count;j++) {
        const {x,y,z} = point.fromBufferAttribute(position,j).applyMatrix4(matrix);
        const distance = Math.hypot(Math.max(0,Math.abs(x)-36),Math.max(0,Math.abs(z)-14));
        assert.ok(y<.31*distance);
        assert.ok(Math.abs(x+y*.86/.46)<=52 && Math.abs(z+y*.55/.46)<=40);
        if (!j && distance===0) lowStones++;
      }
    }
  }
  assert.ok(lowStones>30);
  assert.ok(triangles<=40000,String(triangles));
});

test('the foreground fins and far terraces block sunlight at the ground beyond both ends of the central shadow map',t=>{
  const {root} = setting(t);
  const floor = root.getObjectByName('Painted dunes');
  const depth = floor.material.uniforms.sceneryDepth.value;
  const {width,height,data} = depth.image;
  const material = new THREE.MeshBasicMaterial({side:THREE.DoubleSide});
  t.after(()=>material.dispose());
  const ground = new THREE.Mesh(floor.geometry,material);
  const cliffs = new THREE.Mesh(root.getObjectByName('Painted cliffs').geometry,material);
  const sun = new THREE.Vector3(-.86,.46,-.55).normalize();
  for (const [x,z,blocked] of [[17,82,true],[26,82,false],[-17,-110,true],[-7,-110,false]]) {
    const vertical = new THREE.Raycaster(new THREE.Vector3(x,40,z),new THREE.Vector3(0,-1,0));
    const [{point}] = vertical.intersectObject(ground);
    const ray = new THREE.Raycaster(point,sun);
    assert.equal(ray.intersectObject(cliffs).length>0,blocked);
    const projected = point.clone().addScaledVector(sun,-point.y/sun.y);
    const row = Math.sign(z)*(45+.21*(Math.abs(projected.z)-45));
    const i = Math.floor((projected.x/192+.5)*width);
    const j = Math.floor((row/128+.5)*height);
    assert.equal(data[j*width+i]*.1-2>point.y+.24,blocked);
  }
});

test('the sand and cliff surfaces borrow separate photo pairs and release only their own shadow atlas',t=>{
  const maps = new Map();
  let releases = 0;
  const textures = {acquire(name) {
    const map = new THREE.Texture();
    map.addEventListener('dispose',()=>releases++);
    maps.set(name,map);
    return map;
  }};
  let freed = 0;
  const {root,dispose} = setting(t,textures);
  t.after(()=>{ for (const map of maps.values()) map.dispose(); });
  assert.equal(maps.size,4);
  for (const [name,key] of [['Painted dunes','arid'],['Painted cliffs','sandstone']]) {
    const {uniforms} = root.getObjectByName(name).material;
    assert.equal(uniforms.photo.value,maps.get(key));
    assert.equal(uniforms.normalPhoto.value,maps.get(key+'-relief'));
  }
  const map = root.getObjectByName('Painted dunes').material.uniforms.sceneryDepth.value;
  map.addEventListener('dispose',()=>freed++);
  const {data,width,height} = map.image;
  const footprint = (x,z)=>data[Math.floor((z/128+.5)*height)*width+Math.floor((x/192+.5)*width)];
  assert.ok(footprint(-21+2*.86/.46,29+2*.55/.46)>36);
  assert.equal(footprint(0,0),0);
  dispose();
  assert.equal(releases,0);
  assert.equal(freed,1);
});

test('spires, cliffs, plants and sand share one measured silhouette as the survey finishes rising',t=>{
  const {root,frame} = setting(t,undefined,[
    {id:'day',at:0,row:0,label:'Day',value:85,state:'measured'},
  ]);
  const source = root.getObjectByName('Navajo sandstone').material.uniforms;
  for (const name of ['Painted dunes','Painted cliffs','Yucca and scree','Alluvial talus']) {
    const {uniforms} = root.getObjectByName(name).material;
    assert.equal(uniforms.depths,source.depths);
    assert.equal(uniforms.reveal,source.reveal);
    assert.deepEqual(uniforms.offsetXZ.value.toArray(),[0,0]);
  }
  const floor = root.getObjectByName('Painted dunes').material.uniforms;
  assert.notEqual(floor.depths.value,floor.sceneryDepth.value);
  assert.ok(floor.depths.value.image.data.some(value=>value>0));
  frame(.2);
  assert.equal(floor.reveal.value,0);
  assert.ok(floor.mesas.value[0].z>0);
  frame(1);
  assert.equal(floor.reveal.value,1);
});
