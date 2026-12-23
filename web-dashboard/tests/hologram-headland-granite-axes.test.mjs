import assert from 'node:assert/strict';
import test from 'node:test';
import { inflateRawSync } from 'node:zlib';
import * as THREE from 'three';
import { createWorld } from '../hologram/stage.js';
import { scenery, scenerySource } from '../hologram/worlds/scenery.js';
import { bakeScenery } from '../../scripts/hologram/metal/scenery.mjs';
import { installScenery } from '../../ios-app/Renderer/scenery.js';
import { byteFormat } from '../../ios-app/Renderer/programs.js';
import { exhibit } from './browser/optics/samples.js';

const share = .1, edgeOn = .02;
const excess = Math.sin(Math.atan((share/(1-share)/2)**.25));
const serves = (axis, face) => face.dot(axis)>0 && [0,1,2].every(i=>Math.abs(axis.getComponent(i))/axis.length()-Math.abs(face.getComponent(i))<=excess+1e-6);
const ceiling = coverage => { const c = Math.min(1,coverage+excess); return c**4/(c**4+(1-c*c)**2/2); };

function headland(t, name='Weathered headland') {
  let scene;
  const stage = createWorld({
    textures:{acquire:()=>null,dispose(){}},
    label:(_,w,h)=>new THREE.Mesh(new THREE.PlaneGeometry(w,h)),
    init(root){scene=root;}, measure:()=>({width:626,height:890,bufferWidth:1878,bufferHeight:2670,top:104,bottom:748}),
    begin(){}, draw(){}, reflect(){}, present(){}, dispose(){},
  });
  t.after(()=>stage.dispose());
  const chart = exhibit('heat');
  stage.resize();
  stage.set(chart,chart.items[0].id,'cinematic',true,'entry');
  return scene.getObjectByName(name);
}

function corners(mesh) {
  const {position, normal, finish, grainAxis} = mesh.geometry.attributes, faces = mesh.geometry.index.array, out = [];
  const a = new THREE.Vector3(), b = new THREE.Vector3(), c = new THREE.Vector3();
  for (let t=0;t<faces.length;t+=3) {
    const ids = [faces[t],faces[t+1],faces[t+2]];
    if (!ids.some(id=>finish.getX(id)<.5)) continue;
    a.fromBufferAttribute(position,ids[0]); b.fromBufferAttribute(position,ids[1]); c.fromBufferAttribute(position,ids[2]);
    const face = new THREE.Vector3().subVectors(b,a).cross(new THREE.Vector3().subVectors(c,a));
    if (face.lengthSq()<1e-18) continue;
    face.normalize();
    for (const id of ids) out.push({ id, face, axis:new THREE.Vector3().fromBufferAttribute(grainAxis,id), normal:new THREE.Vector3().fromBufferAttribute(normal,id) });
  }
  return out;
}

const weights = v => { const w = [v.x**4,v.y**4,v.z**4], s = w[0]+w[1]+w[2]; return w.map(x=>x/s); };
const projectsEdgeOn = (face, v) => weights(v).some((w,i)=>w>share && Math.abs(face.getComponent(i))<edgeOn);
const withinCeiling = (face, v) => weights(v).every((w,i)=>w<=ceiling(Math.abs(face.getComponent(i)))+1e-6);

test('Headland granite relief never weights a projection beyond what the face covers along it', t => {
  const mesh = headland(t);
  const vertex = mesh.material.vertexShader.replace(/\s+/g,''), fragment = mesh.material.fragmentShader.replace(/\s+/g,'');
  assert.ok(vertex.includes('attributevec3finish,grainAxis;'));
  assert.ok(vertex.includes('vec3squared=grainAxis*grainAxis;vec3fourth=squared*squared;veinWeight=fourth/max(.001,dot(fourth,vec3(1.)));'));
  const fracture = fragment.match(/vec3fracture=([^;]+);/)[1];
  assert.deepEqual(fracture.match(/veinWeight\.[xyz]/g),['veinWeight.x','veinWeight.y','veinWeight.z']);
  const list = corners(mesh);
  assert.ok(list.length>70000);
  assert.ok(list.filter(({face,normal})=>projectsEdgeOn(face,normal)).length>500,'Headland no longer has creases whose smooth normals project edge-on');
  for (const {face, axis} of list) {
    assert.ok(serves(axis,face));
    assert.ok(withinCeiling(face,axis));
  }
});

test('Headland granite relief stays within the face coverage ceiling between corners', t => {
  const list = corners(headland(t));
  const mapped = list.map(({axis})=>weights(axis));
  let excess = 0;
  for (const [x,y,z] of [[1/3,1/3,1/3],[.5,.5,0],[0,.5,.5],[.5,0,.5],[.05,.2,.75],[.7,.25,.05]]) {
    for (let k=0;k<list.length;k+=3) {
      const mix = list[k].axis.clone().multiplyScalar(x).addScaledVector(list[k+1].axis,y).addScaledVector(list[k+2].axis,z);
      if (!withinCeiling(list[k].face,mix)) excess++;
      let sum=0;
      for (let i=0;i<3;i++) {
        const w=mapped[k][i]*x+mapped[k+1][i]*y+mapped[k+2][i]*z;
        assert.ok(w>=0 && w<=ceiling(Math.abs(list[k].face.getComponent(i)))+1e-6);
        sum+=w;
      }
      assert.ok(Math.abs(sum-1)<1e-6);
    }
  }
  assert.ok(excess>0,'the control must include directions that cancel inside a triangle');
});

test('Headland corners whose smooth normal already serves the face keep it as their mapping axis bit for bit', t => {
  const mesh = headland(t), list = corners(mesh), {normal, grainAxis} = mesh.geometry.attributes;
  const kept = list.filter(({face, normal})=>serves(normal,face));
  assert.ok(kept.length>list.length/2);
  for (const {id} of kept) for (let k=0;k<3;k++) assert.equal(grainAxis.array[id*3+k],normal.array[id*3+k]);
});

test('Headland mapping axes pack and unpack through native scenery unchanged', t => {
  const geometry = headland(t).geometry, copy = new THREE.BufferGeometry();
  for (const [name, attribute] of Object.entries(geometry.attributes)) copy.setAttribute(name, attribute.clone());
  copy.setIndex(geometry.index.clone());
  const {directory, bytes} = bakeScenery(()=>scenery('headland/rock',()=>copy),{packed:true});
  t.after(()=>scenerySource(undefined));
  installScenery(directory,(start,size,stored)=>new Uint8Array(stored ? inflateRawSync(bytes.subarray(start,start+stored)) : bytes.subarray(start,start+size)));
  const restored = scenery('headland/rock',()=>assert.fail('Headland scenery was not baked'));
  assert.equal(byteFormat(restored.attributes.grainAxis),undefined);
  assert.equal(restored.attributes.grainAxis.itemSize,3);
  assert.deepEqual(restored.attributes.grainAxis.array,geometry.attributes.grainAxis.array);
  assert.deepEqual(restored.index.array,geometry.index.array);
});

test('Headland surfaces without granite never split a vertex for a mapping axis they do not read', t => {
  let plain = 0;
  for (const name of ['Weathered headland','Sea grass','Keeper trail','Lantern halos']) {
    const {position, normal, finish, grainAxis} = headland(t,name).geometry.attributes, faces = headland(t,name).geometry.index.array;
    const granite = new Set();
    for (let k=0;k<faces.length;k+=3) if ([0,1,2].some(i=>finish.getX(faces[k+i])<.5)) for (let i=0;i<3;i++) granite.add(faces[k+i]);
    const ids = Array.from({length:position.count},(_,id)=>id).filter(id=>!granite.has(id));
    const keys = new Set(ids.map(id=>[position,finish,normal].flatMap(a=>[a.getX(id),a.getY(id),a.getZ(id)]).join(',')));
    assert.equal(ids.length-keys.size,0,name+' splits '+(ids.length-keys.size)+' of '+ids.length+' vertices without granite');
    for (const id of ids) assert.deepEqual([grainAxis.getX(id),grainAxis.getY(id),grainAxis.getZ(id)],[normal.getX(id),normal.getY(id),normal.getZ(id)]);
    plain += ids.length;
  }
  assert.ok(plain>14000);
});
