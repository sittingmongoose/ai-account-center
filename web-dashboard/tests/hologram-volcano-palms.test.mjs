import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { volcanoPalms } from '../hologram/worlds/volcano-palms.js';

function shore(textured = false) {
  const root = new THREE.Group();
  const light = {eye:{value:new THREE.Vector3(0,22,75)}};
  for (const key of ['seconds','reveal','flare','flash']) light[key] = {value:0};
  const maps = new Map();
  const textures = textured ? {acquire(name) {
    const texture = new THREE.Texture();
    maps.set(name,texture);
    return texture;
  }} : undefined;
  volcanoPalms({root,textures},light);
  return {meshes:root.children,light,maps};
}

test('the volcanic shoreline stays in the side channels with crowns extending over open water',()=>{
  const {meshes} = shore();
  for (const side of [-1,1]) {
    let reach=Infinity, peak=0, outer=0;
    for (const {geometry, name} of meshes) {
      const {position,traits}=geometry.attributes;
      for (let i=0; i<position.count; i++) {
        const x=side*position.getX(i), y=position.getY(i), z=position.getZ(i);
        if (x<0) continue;
        if (name==='Volcano coconut grove') {
          peak=Math.max(peak,y);
          reach=Math.min(reach,x);
          const nearest=x-.42*traits.getX(i)-.056*traits.getY(i);
          const lowest=y-.075*traits.getX(i)-.127*traits.getY(i);
          assert.ok(nearest>=27 || lowest>=18);
        } else {
          assert.ok(z>=-8 && z<=14);
          assert.ok(x-.78*traits.getW(i)*Number(name==='Volcano shore break')>=27);
          outer=Math.max(outer,x);
        }
      }
    }
    assert.ok(peak>29 && peak<33);
    assert.ok(reach>22 && reach<24);
    assert.ok(outer>62 && outer<66);
  }
});

test('palm bases intersect the basalt and the grove has independently animated leaflets',()=>{
  const {meshes:[rocks,grove]}=shore();
  const probe=new THREE.Mesh(rocks.geometry,rocks.material);
  const {position,traits}=grove.geometry.attributes;
  const phases=new Set();
  let roots=0;
  for (let i=0; i<position.count; i++) {
    if (traits.getY(i)>0) phases.add(traits.getZ(i));
    if (traits.getW(i)!==-1) continue;
    const point=new THREE.Vector3().fromBufferAttribute(position,i);
    const ray=new THREE.Raycaster(point,new THREE.Vector3(0,1,0));
    assert.ok(ray.intersectObject(probe).length>0);
    roots++;
  }
  assert.ok(roots>=40);
  assert.ok(phases.size>2000);
});

test('shoreline batches share the scene clock, skip picking and stay under the draw and triangle limits',()=>{
  const {meshes,light,maps}=shore(true);
  const fallback=shore().meshes;
  assert.deepEqual([...maps.keys()],['basalt','basalt-relief','northsea']);
  let triangles=0, draws=0;
  for (const [i,mesh] of meshes.entries()) {
    const {geometry,material}=mesh;
    draws+=material.transparent && material.side===THREE.DoubleSide && !material.forceSinglePass ? 2:1;
    triangles+=geometry.index.count/3;
    assert.equal(mesh.userData.light,true);
    assert.equal(new THREE.Raycaster().intersectObject(mesh).length,0);
    for (const [key,value] of Object.entries(light)) assert.equal(material.uniforms[key],value);
    assert.match(material.fragmentShader,/#include <tonemapping_fragment>/);
    assert.match(material.fragmentShader,/#include <colorspace_fragment>/);
    assert.deepEqual(geometry.attributes.position.array,fallback[i].geometry.attributes.position.array);
    for (const attribute of Object.values(geometry.attributes)) {
      assert.equal(attribute.count,geometry.attributes.position.count);
      assert.ok(attribute.array.every(Number.isFinite));
    }
    assert.ok(geometry.index.array.every(index=>index<geometry.attributes.position.count));
  }
  assert.ok(triangles>0 && triangles<=24000);
  assert.ok(draws<=4);
});

test('each bank has rooted flowers and folded broad leaves at several depths',()=>{
  const {meshes:[rocks,grove]}=shore();
  const probe=new THREE.Mesh(rocks.geometry,rocks.material);
  const {position,traits,uv}=grove.geometry.attributes;
  const at=i=>new THREE.Vector3().fromBufferAttribute(position,i);
  const up=new THREE.Vector3(0,1,0);
  for (const side of [-1,1]) {
    const beds=new Set(), flowers=new Set();
    let near=-Infinity, far=Infinity, folds=0;
    for (let i=0; i<position.count; i++) {
      if (side*position.getX(i)<0 || traits.getW(i)<=0) continue;
      if (traits.getX(i)===0 && uv.getY(i)===0) {
        assert.ok(new THREE.Raycaster(at(i),up).intersectObject(probe).length);
        if (traits.getW(i)>1) beds.add(position.getX(i));
      }
      if (traits.getW(i)>2) {
        flowers.add(traits.getZ(i));
        continue;
      }
      if (traits.getW(i)<=1 || uv.getY(i)!==0 || Math.abs(uv.getX(i)-.5)>.01) continue;
      const left=at(i-1), right=at(i+1);
      const bow=left.clone().lerp(right,.5).distanceTo(at(i));
      if (left.distanceTo(right)>1.5 && bow>.2) folds++;
      near=Math.max(near,position.getZ(i));
      far=Math.min(far,position.getZ(i));
    }
    assert.ok(beds.size>=5 && flowers.size>=2);
    assert.ok(near-far>12 && folds>=20);
  }
});

test('whole foliage triangles stay clear of the reading area at maximum wind displacement',()=>{
  const {meshes:[,grove]}=shore();
  const {position,traits}=grove.geometry.attributes;
  const {array}=grove.geometry.index;
  for (let i=0; i<array.length; i+=3) {
    const face=array.subarray(i,i+3);
    const side=Math.sign(position.getX(face[0]));
    const outside=face.every(k=>side*position.getX(k)-.42*traits.getX(k)-.056*traits.getY(k)>=27);
    const above=face.every(k=>position.getY(k)-.075*traits.getX(k)-.127*traits.getY(k)>=18);
    assert.ok(outside || above);
  }
});

test('folded view outer rocks connect to each planted bank and break the surf',()=>{
  const {meshes:[rocks,grove,surf]}=shore();
  const probe=new THREE.Mesh(rocks.geometry,rocks.material);
  const down=new THREE.Vector3(0,-1,0);
  const {position,traits,uv}=grove.geometry.attributes;
  const foam=surf.geometry.attributes;
  for (const side of [-1,1]) {
    for (const z of [2,4,6]) {
      for (let x=43;x<=58;x++) {
        const above=new THREE.Vector3(side*x,10,z);
        const [hit]=new THREE.Raycaster(above,down).intersectObject(probe);
        assert.ok(hit?.point.y>.2,'gap in outer bank at '+above.toArray());
      }
    }
    const beds=new Set();
    let bracts=0, tips=0, breakers=0;
    for (let i=0;i<position.count;i++) {
      const x=side*position.getX(i);
      if (x<48) continue;
      if (traits.getW(i)>2) bracts++;
      if (traits.getW(i)<=1 || traits.getW(i)>=2 || uv.getY(i)!==0) continue;
      if (traits.getX(i)===0) beds.add(x);
      if (x>52 && uv.getX(i)===1 && position.getY(i)>4) tips++;
    }
    for (let i=0;i<foam.position.count;i++) {
      if (side*foam.position.getX(i)>55 && foam.traits.getW(i)>0) breakers++;
    }
    assert.ok(beds.size>=3 && bracts>50 && tips>5 && breakers>20);
  }
});

test('both sides of the foreground have sunlit and shaded leaves and wet stone',()=>{
  for (const mesh of shore().meshes.slice(0,2)) {
    const {position,sunlight}=mesh.geometry.attributes;
    for (const side of [-1,1]) {
      let exposed=0, shaded=0;
      for (let i=0;i<position.count;i++) {
        if (position.getX(i)*side<0 || position.getY(i)<0) continue;
        const value=sunlight.getX(i);
        assert.ok(value>=0 && value<=1);
        if (value>.8) exposed++;
        if (value<.2) shaded++;
      }
      assert.ok(exposed>50 && shaded>50);
    }
  }
});
