import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { coveCliffs } from '../hologram/worlds/cove-cliffs.js';
import { scenerySource } from '../hologram/worlds/scenery.js';
import { bakeScenery } from '../../scripts/hologram/metal/scenery.mjs';
import { installScenery } from '../../ios-app/Renderer/scenery.js';

function cove(textured=true) {
  const root=new THREE.Group(), maps=new Map(), release=[];
  const light={eye:{value:new THREE.Vector3(0,28,72)}};
  for (const key of ['seconds','reveal','flare','flash']) light[key]={value:1};
  const textures=textured ? {acquire(name) {
    maps.set(name,new THREE.Texture());
    return maps.get(name);
  }} : undefined;
  coveCliffs({root,textures,release:fn=>release.push(fn)},light);
  return {objects:root.children,maps,light,release};
}

test('both ridges enclose the cove and leave clear water around the chart and lava',()=>{
  const {objects}=cove();
  for (const side of [-1,1]) {
    let peak=0, rear=0, beach=0;
    for (const object of objects) {
      const {position:p,traits:t}=object.geometry.attributes;
      for (let i=0;i<p.count;i++) {
        const x=p.getX(i)*side, y=p.getY(i), z=p.getZ(i);
        if (x<0) continue;
        assert.ok(x>16.15 && Math.hypot(x,z)>21.4 && z< -6);
        if (object!==objects[0]) continue;
        if (x<19 && z< -30) rear++;
        if (x>=31 && x<35 && z< -21 && z> -28) peak=Math.max(peak,y);
        if (t.getW(i)===1 && y>0 && y<1) beach++;
      }
    }
    assert.ok(peak>=18 && peak<23);
    assert.ok(rear>10 && beach>100);
  }
});

test('palm roots touch the banks and the canopy has separate frond, broadleaf and vine textures',()=>{
  const {objects:[rock,forest],release}=cove();
  const probe=new THREE.Mesh(rock.geometry,rock.material);
  const {position:p,traits:t}=forest.geometry.attributes;
  const tiles=new Set();
  let roots=0;
  for (let i=0;i<p.count;i++) {
    tiles.add(t.getW(i));
    if (t.getW(i)!==-1 || t.getY(i)!==0) continue;
    const start=new THREE.Vector3().fromBufferAttribute(p,i);
    const ray=new THREE.Raycaster(start,new THREE.Vector3(0,1,0),0,3);
    assert.ok(ray.intersectObject(probe).length>0, start.toArray().join(','));
    roots++;
  }
  assert.ok(roots>=40);
  assert.deepEqual([...tiles].sort(),[-1,0,1,2,3]);
  const atlas=forest.material.uniforms.foliage.value;
  let disposed=false;
  atlas.addEventListener('dispose',()=>{disposed=true;});
  for (const dispose of release) dispose();
  assert.ok(disposed);
});

test('the right falls descend through visible ledges to separate sea foam and spray',()=>{
  const {objects:[rock,,water,spray],light}=cove();
  const probe=new THREE.Mesh(rock.geometry,rock.material);
  const {position:p,traits:t}=water.geometry.attributes;
  const eye=light.eye.value;
  let visible=0, samples=0, pool=0, top=0, middle=0, low=0;
  for (let i=0;i<p.count;i++) {
    const v=new THREE.Vector3().fromBufferAttribute(p,i);
    assert.ok(v.x>18 && v.x<33);
    if (t.getW(i)<0) {
      if (v.y<.5) pool++;
      continue;
    }
    if (i%11===0) {
      const ray=new THREE.Raycaster(eye,v.clone().sub(eye).normalize(),0,v.distanceTo(eye));
      if (!ray.intersectObject(probe).length) visible++;
      samples++;
    }
    if (t.getY(i)!==0) continue;
    if (v.y>14) top++;
    else if (v.y>7) middle++;
    else low++;
  }
  assert.ok(samples>100 && visible/samples>.9);
  assert.ok(pool>100 && top>20 && middle>20 && low>20);
  assert.ok(spray.isPoints && spray.geometry.attributes.position.count<=1000);
  assert.ok(spray.geometry.attributes.position.array.some((v,i)=>i%3===1 && v<.3));
});

test('both ridges descend into the inlet and taper back into the sea beyond the tallest crags',()=>{
  const {objects:[rock]}=cove();
  const p=rock.geometry.attributes.position;
  for (const side of [-1,1]) {
    const heights=[];
    for (let i=0;i<p.count;i++) {
      const bin=Math.floor(p.getX(i)*side);
      if (bin>=0) heights[bin]=Math.max(heights[bin]??0,p.getY(i));
    }
    const crest=Math.max(...heights.slice(29,36));
    const end=heights.length;
    assert.ok(end>50);
    assert.ok(Math.max(...heights.slice(17,21))<crest-5);
    assert.ok(Math.max(...heights.filter(Number.isFinite).slice(-4))<crest-6);
    assert.ok(Math.max(...heights.slice(40,50))>crest*.78);
  }
});

test('hanging roots have narrow tips and varied lengths below the canopy',()=>{
  const {objects:[,forest]}=cove();
  const {position:p,traits:t}=forest.geometry.attributes;
  const lengths=[];
  let start,span;
  for (let i=0;i<p.count;i++) {
    if (t.getW(i)!==3 || t.getX(i)!==1) continue;
    const width=p.getX(i)-p.getX(i-1);
    if (t.getY(i)===0) {
      start=p.getY(i);
      span=width;
    }
    if (t.getY(i)===1) {
      assert.ok(width>0 && width<span*.45);
      lengths.push(start-p.getY(i));
    }
  }
  assert.ok(lengths.length>80);
  assert.ok(Math.min(...lengths)>0 && Math.max(...lengths)>Math.min(...lengths)*3);
});

test('narrow waterfall strands leave the wider sheets and bow out over the stone',()=>{
  const {objects:[,,water]}=cove();
  const {position:p,traits:t}=water.geometry.attributes;
  const streams=new Map();
  for (let i=0;i<p.count;i++) {
    if (t.getW(i)<=0 || t.getX(i)!==0) continue;
    const phase=t.getZ(i);
    if (!streams.has(phase)) streams.set(phase,[]);
    streams.get(phase).push({depth:p.getZ(i),time:t.getY(i),width:t.getW(i)});
  }
  let wisps=0, sheets=0;
  for (const path of streams.values()) {
    const first=path[0], last=path.at(-1);
    assert.equal(first.time,0);
    assert.equal(last.time,1);
    if (first.width>1) sheets++;
    if (first.width<.55 && path.some(({depth,time})=>
      depth>first.depth+(last.depth-first.depth)*time+.72)) wisps++;
  }
  assert.ok(wisps>=4 && sheets>=5);
  assert.ok(water.material.transparent && !water.material.depthWrite);
});

test('the cove shares the clock and texture library and respects the geometry and draw limits',()=>{
  const {objects,light,maps}=cove();
  const fallback=cove(false).objects;
  assert.deepEqual([...maps.keys()],['lichen','lichen-relief','northsea']);
  let triangles=0, draws=0;
  for (const [i,object] of objects.entries()) {
    const {geometry,material}=object;
    draws+=material.transparent && material.side===THREE.DoubleSide && !material.forceSinglePass ? 2:1;
    assert.equal(object.userData.light,true);
    assert.equal(new THREE.Raycaster().intersectObject(object).length,0);
    for (const [key,value] of Object.entries(light)) assert.equal(material.uniforms[key],value);
    assert.match(material.fragmentShader,/#include <tonemapping_fragment>/);
    assert.match(material.fragmentShader,/#include <colorspace_fragment>/);
    assert.deepEqual(geometry.attributes.position.array,fallback[i].geometry.attributes.position.array);
    for (const attribute of Object.values(geometry.attributes)) {
      assert.equal(attribute.count,geometry.attributes.position.count);
      assert.ok(attribute.array.every(Number.isFinite));
    }
    if (object.isMesh) {
      assert.ok(geometry.index.array.every(index=>index<geometry.attributes.position.count));
      triangles+=geometry.index.count/3;
    }
  }
  assert.ok(triangles>0 && triangles<=30000 && draws<=4);
});

test('hanging foliage breaks up both lower cliff faces under the sunlit canopy',()=>{
  const {objects:[rock,forest]}=cove();
  for (const mesh of [rock,forest]) {
    const {position,traits,sunlight}=mesh.geometry.attributes;
    for (const side of [-1,1]) {
      let hanging=0, shade=0, light=0;
      for (let i=0;i<position.count;i++) {
        if (side*position.getX(i)<31 || position.getY(i)<2) continue;
        const sun=sunlight.getX(i);
        assert.ok(sun>=0 && sun<=1);
        if (position.getY(i)>15 && sun>.75) light++;
        if (position.getY(i)<15 && sun<.25) shade++;
        if (traits.getW(i)===3 && traits.getY(i)===0 && traits.getX(i)===1 &&
          position.getY(i)<15 && position.getZ(i)>-20) hanging++;
      }
      assert.ok(shade>50 && light>50);
      if (mesh===forest) assert.ok(hanging>=50);
    }
  }
});

test('slow windblown vapor follows upper waterfall impacts on both sides of the chute',()=>{
  const {objects:[,,water,spray]}=cove();
  const {position,traits}=spray.geometry.attributes;
  const foam=water.geometry.attributes;
  const pools=[];
  for (let i=0;i<foam.position.count;i++) {
    if (foam.traits.getW(i)<0 && foam.traits.getY(i)===0 && foam.position.getY(i)>1) {
      pools.push(new THREE.Vector3().fromBufferAttribute(foam.position,i));
    }
  }
  const plumes=new Set();
  let vapor=0;
  for (let i=0;i<position.count;i++) {
    if (traits.getY(i)<.61 || traits.getX(i)<.6 || traits.getW(i)>.6) continue;
    const point=new THREE.Vector3().fromBufferAttribute(position,i);
    if (point.y<1) continue;
    const near=pools.find(pool=>pool.distanceTo(point)<2);
    if (near) {
      plumes.add(near);
      vapor++;
    }
  }
  assert.ok(plumes.size>=4 && vapor>=75);
});

test('baked cliffs retain waterfall programs and acquire fresh animation uniforms and foliage',t=>{
  t.after(()=>scenerySource(undefined));
  const {directory,bytes,result}=bakeScenery(()=>cove());
  assert.equal(Object.values(directory).filter(entry=>entry.attributes).length,4);
  installScenery(directory,(start,size)=>new Uint8Array(bytes.subarray(start,start+size)));
  const baked=cove();
  assert.deepEqual([...baked.maps.keys()],[...result.maps.keys()]);
  assert.deepEqual(baked.objects.map(o=>o.name),result.objects.map(o=>o.name));
  for (const [i,{material}] of baked.objects.entries()) {
    const original=result.objects[i].material;
    assert.equal(material.vertexShader,original.vertexShader);
    assert.equal(material.fragmentShader,original.fragmentShader);
    assert.equal(material.uniforms.seconds,baked.light.seconds);
  }
  const foliage=scene=>scene.objects[1].material.uniforms.foliage.value;
  assert.notEqual(foliage(baked),foliage(result));
  let disposed=0;
  foliage(baked).addEventListener('dispose',()=>disposed++);
  for (const release of result.release) release();
  assert.equal(disposed,0);
  for (const release of baked.release) release();
  assert.equal(disposed,1);
});
