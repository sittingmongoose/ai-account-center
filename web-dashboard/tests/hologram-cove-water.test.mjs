import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { shaderPair } from '../../scripts/hologram/metal/shaders-glsl.mjs';
import { lagoonWater } from '../hologram/worlds/cove-water.js';
import { gardens, banks } from '../hologram/worlds/cove-tidepools.js';
import { coveCorals } from '../hologram/worlds/cove-corals.js';

function pool() {
  const root=new THREE.Group();
  const maps=[];
  const light={seconds:{value:2},horizon:{value:.003},circle:{value:new THREE.Vector2(5.5,1.02)}};
  lagoonWater({root,textures:{acquire(name){maps.push(name);return name;}}},light);
  return {root,light,maps,bed:root.getObjectByName('Cove shallows'),water:root.getObjectByName('Cove surface')};
}

function soundings(geometry,folded) {
  const floor=new THREE.BufferGeometry();
  floor.setAttribute('position',geometry.attributes[folded?'foldedPlace':'position']);
  floor.setIndex(geometry.index);
  const mesh=new THREE.Mesh(floor);
  const ray=new THREE.Raycaster(new THREE.Vector3(),new THREE.Vector3(0,-1,0));
  return (x,z)=>{
    ray.ray.origin.set(x,8,z);
    const [hit]=ray.intersectObject(mesh);
    assert.ok(hit,'Missing lagoon floor at '+[x,z]);
    return hit.point.y;
  };
}

test('contact shadows and reef color line up with all colonies in both projections',()=>{
  const {bed,water}=pool();
  const shelf=bed.material.uniforms.shoals.value;
  assert.equal(water.material.uniforms.shoals.value,shelf);
  const {width,height,data}=shelf.image;
  assert.equal(data.length,width*height*4);
  function sample(x,z,channel) {
    const col=Math.floor((x+70)*width/140),row=Math.floor((z+26)*height/105);
    const start=(row*width+col)*4+channel;
    return [...data.subarray(start,start+2)];
  }
  for(const [x,z,fx=x,fz=z] of [...gardens,...banks]) {
    assert.deepEqual(sample(x,z,0),[255,255]);
    assert.deepEqual(sample(fx,fz,2),[255,255]);
  }
  assert.deepEqual(sample(0,0,0),[0,0]);
  assert.deepEqual(sample(0,0,2),[0,0]);
  assert.deepEqual(sample(43,44,0),[0,0]);
  assert.deepEqual(sample(43,44,2),[255,255]);
});

test('Cove keeps Metal mirror orientation and filters light and reef textures across shore and horizon edges',()=>{
  const {bed,water}=pool();
  const {frag}=shaderPair(water.material);
  assert.equal(frag.match(/aacMirror\(planar,/g)?.length,1);
  assert.match(frag,/1\.0 - uv\.y/);
  const {fragmentShader:surface}=water.material;
  const gate=surface.indexOf('if(horizonLine<1.)');
  for(const term of ['swell(p*','dFdx(vec3(bearings','dFdy(reefUV)','dFdx(outside.xy)']) {
    const before=surface.indexOf(term);
    assert.ok(before>=0&&before<gate,term);
  }
  assert.match(surface,/textureGrad\(shoals,reefUV,reefX,reefY\)/);
  const {fragmentShader:sand}=bed.material;
  assert.match(sand,/dFdx\(lens\)\*exp2\(-\.42\).*dFdy\(lens\)\*exp2\(-\.42\)/);
  assert.match(sand,/textureGrad\(caustic,lens,lensX,lensY\)/);
});

test('Cove takes the gradients of its sky and its reef before the branches that use them',()=>{
  const {fragmentShader:sea}=pool().water.material;
  assert.match(sea,/oX=dFdx\(outside\.xy\),oY=dFdy\(outside\.xy\);[\s\S]+if\(openSky>\.5\) return vec4\(at,1\.\);/);
  assert.match(sea,/reefX=dFdx\(reefUV\),reefY=dFdy\(reefUV\);\s+if\(p\.y>24\.\)\{\s+vec4 rf=textureGrad\(shoals,reefUV,reefX,reefY\);/);
  const gate=sea.indexOf('if(horizonLine<1.)');
  for(const term of ['swell(p*vec2(.013,.027)+drift.zw)','dFdx(vec3(bearings','vec3 rim=prism(p+g*1.48);']) {
    const at=sea.indexOf(term);
    assert.ok(at>=0&&at<gate,term);
  }
});

test('surface and bed share one shelf, clock and projection within the water budget',()=>{
  const {root,light,maps,bed,water}=pool();
  assert.equal(root.children.length,2);
  assert.equal(bed.geometry,water.geometry);
  assert.ok(bed.geometry.index.count*2/3<=15000);
  assert.equal(water.material.transparent,true);
  assert.equal(water.material.depthWrite,false);
  assert.equal(bed.material.depthWrite,true);
  assert.deepEqual(maps,['caustic','northsea','basalt','arid']);
  for(const mesh of root.children) {
    for(const [key,uniform] of Object.entries(light)) assert.equal(mesh.material.uniforms[key],uniform);
    assert.equal(mesh.material.uniforms.northsea,water.material.uniforms.northsea);
    assert.match(mesh.material.vertexShader,/horizon>.3\?foldedPlace:position/);
    assert.equal(mesh.userData.light,true);
    const hits=[];
    mesh.raycast(new THREE.Raycaster(),hits);
    assert.deepEqual(hits,[]);
  }
  for(const attr of [bed.geometry.attributes.position,bed.geometry.attributes.foldedPlace]) {
    assert.ok(attr.array.every(Number.isFinite));
    assert.equal(attr.count,bed.geometry.attributes.position.count);
    const p=new THREE.Vector3();
    for(let i=0;i<attr.count;i++) assert.ok(bed.geometry.boundingSphere.containsPoint(p.fromBufferAttribute(attr,i)));
  }
});

for(const folded of [false,true]) {
  const display=folded?'Folded':'Flat';
  test(display+' lagoon has a deep center, submerged reef apron and a sloping beach at both corners',()=>{
    const {bed}=pool();
    const floor=soundings(bed.geometry,folded);
    const width=folded?63:22,front=folded?75:40;
    assert.ok(floor(0,folded?3.15:5.5)<-3.9);
    assert.ok(floor(0,-30)<-2);
    assert.ok(floor(0,front*.86)<-1.25);
    for(const side of [-1,1]) {
      const x=side*width;
      let last=floor(x,front*.6);
      assert.ok(last<-2);
      let shallows=0;
      for(let z=front*.6+1;z<=front;z++) {
        const level=floor(x,z);
        assert.ok(level>=last-1e-5);
        if(level>-.94&&level<0) shallows++;
        last=level;
      }
      assert.ok(shallows>=2);
      assert.ok(last>.12);
    }
  });

  test(display+' reef roots reach the bed while their tallest branches clear the sand',()=>{
    const {root,light,bed}=pool();
    coveCorals({root},light);
    const floor=soundings(bed.geometry,folded);
    const {position,expansion}=root.getObjectByName('Cove coral gardens').geometry.attributes;
    const roots=[],crowns=[];
    for(let i=0;i<position.count;i++) {
      const y=position.getY(i);
      if(y>=-2.12&&y<=-.5) continue;
      const x=position.getX(i)+(folded?expansion.getX(i):0);
      const z=position.getZ(i)+(folded?expansion.getY(i):0);
      const clearance=y-floor(x,z);
      if(y<-2.12) roots.push(clearance);
      else crowns.push(clearance);
    }
    assert.ok(roots.length>350&&Math.max(...roots)<0);
    assert.ok(crowns.length>180&&Math.min(...crowns)>.64);
  });
}

test('Folded sea shades the full horizon and keeps depth for the hidden floor under every corner of a triangle',()=>{
  const {bed,water}=pool();
  const {index,attributes:{foldedPlace:shelf}}=bed.geometry;
  const {vertexShader:floor,fragmentShader:sand}=bed.material;
  const {vertexShader:waves,fragmentShader:sea}=water.material;
  assert.equal(bed.geometry,water.geometry);
  assert.ok(bed.material.depthWrite);
  assert.ok(!water.material.depthWrite);
  for(const shader of [waves,sea]) assert.match(shader,/flat varying float openSky;/);
  for(const shader of [floor,sand]) assert.match(shader,/flat varying float buriedFloor;/);
  assert.match(waves,/openSky=float\(horizon>\.3 && p\.z< -66\.\)/);
  assert.match(sea,/smoothstep\(37\.,61\.,-p\.y\)/);
  assert.match(sea,/if\(openSky>\.5\) return vec4\(at,1\.\)/);
  assert.ok(sea.indexOf('at=atmosphereAt(')<sea.indexOf('if(openSky'));
  assert.doesNotMatch(sand,/discard/);
  assert.match(sand,/if\(buriedFloor>\.5\) \{/);
  assert.match(floor,/localPlace\.z< -78\./);
  assert.match(floor,/reach>\(span\+opaqueBand\)\*\(floorDepth\+crest\)/);
  let opaque=0,buried=0;
  const extent=Math.max(...Array.from({length:shelf.count},(_,i)=>Math.abs(shelf.getX(i))));
  for(let i=0;i<index.count;i+=3){
    const triangle=[index.getX(i),index.getX(i+1),index.getX(i+2)];
    const zs=triangle.map(v=>shelf.getZ(v));
    if(Math.min(...zs)>=-66)continue;
    assert.ok(Math.max(...zs)<-61);
    opaque++;
    if(Math.min(...zs)>=-78)continue;
    assert.ok(Math.max(...zs)<-74);
    buried++;
    for(const v of triangle) {
      const x=shelf.getX(v),y=shelf.getY(v),z=shelf.getZ(v);
      assert.ok(Math.abs(y+2.12)<1e-6);
      for(const span of [0,25,150,200,500,639.999]){
        const height=Math.max(25,.15+(span+62)*2.27/12);
        const t=(.15-y)/(height-y);
        assert.ok(z+(span-z)*t<=-62+.00001);
        assert.ok(Math.abs(x)*(1-t)+t*span<extent);
      }
    }
  }
  assert.ok(opaque>buried && buried>0);
});
