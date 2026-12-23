import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { alley } from '../hologram/worlds/alley.js';
import { streetLight } from '../hologram/worlds/kyoto-light.js';

function lane(t){
  const root=new THREE.Group();
  const clock={value:0};
  const lights=[new THREE.Vector3(0,1.4,1)];
  let view;
  alley({root,style:'cinematic',phase:{time:clock},exhibit:{items:lights},prepareView(fn){view=fn;}},lights);
  t.after(()=>{
    const resources=new Set();
    for(const mesh of root.children){
      resources.add(mesh.geometry);
      resources.add(mesh.material);
      if(mesh.isInstancedMesh) resources.add(mesh);
    }
    for(const resource of resources) resource.dispose();
  });
  return {root,view,clock};
}

function shadeAt(map,x,y,z){
  const {data,width}=map.image;
  const u=Math.floor((x+.52*y+64)*3),v=Math.floor((z-.49*y+141)*3);
  return data[u+width*v]/4;
}

test('the shadow field respects holes in a leaf spray and the height of the nearest roof',()=>{
  const uniforms={};
  const light=streetLight(uniforms);
  const map=uniforms.shadowHeights.value;
  const card=new THREE.Matrix4().makeRotationX(Math.PI/2).scale(new THREE.Vector3(8,8,1)).setPosition(0,24,-30);
  const mask=new Uint8Array(256*256*4);
  for(let y=0;y<256;y++) for(let x=0;x<128;x++) mask[4*(x+y*256)+3]=255;
  light.spray(card,{data:mask,width:256,height:256});
  assert.equal(shadeAt(map,-2,24,-30),24);
  assert.equal(shadeAt(map,2,24,-30),0);
  light.solid([[0,10,-43],[16,10,-43],[16,10,-31],[0,10,-31]]);
  assert.equal(shadeAt(map,-2,24,-30),24);
  assert.equal(shadeAt(map,2,24,-30),10);
  light.dispose();
});

test('fine maple sprays cast partial shade across the canopy and share the street shadow field',t=>{
  const {root,view,clock}=lane(t);
  const trees=root.getObjectByName('Autumn maples');
  const field=trees.material.uniforms.shadowHeights;
  const m=new THREE.Matrix4(),v=new THREE.Vector3();
  let shaded=0;
  for(let i=0;i<trees.count;i++){
    trees.getMatrixAt(i,m);
    assert.ok(v.setFromMatrixScale(m).x<3.8);
    v.setFromMatrixPosition(m);
    if(shadeAt(field.value,v.x,v.y,v.z)>v.y+1) shaded++;
  }
  assert.ok(shaded>trees.count*.18&&shaded<trees.count*.7);
  for(const name of ['Machiya and shoji','Rain polished flagstones','Japanese maple boughs']){
    const uniforms=root.getObjectByName(name).material.uniforms;
    assert.equal(uniforms.shadowHeights,field);
    assert.equal(uniforms.clock,clock);
  }
  const bytes=field.value.image.data.slice();
  clock.value=6;
  view(new THREE.Vector3(-40,57,111));
  assert.deepEqual(field.value.image.data,bytes);
  const maps=[field.value,trees.material.uniforms.relief.value,trees.material.uniforms.leaves.value,
    root.getObjectByName('Fallen and drifting momiji').material.uniforms.leaves.value];
  const released=[];
  for(const map of maps) map.addEventListener('dispose',()=>released.push(map));
  t.after(()=>{
    assert.equal(released.length,maps.length);
    assert.ok(maps.every(map=>released.includes(map)));
  });
});

test('shop light reaches timber near the eaves and fades away from the lanterns',t=>{
  const {root}=lane(t);
  const shops=root.getObjectByName('Machiya and shoji');
  const {lamplight,surface,position}=shops.geometry.attributes;
  const halos=root.getObjectByName('Chochin haloes');
  const m=new THREE.Matrix4(),p=new THREE.Vector3(),a=new THREE.Vector3();
  const lamps=Array.from({length:halos.count},(_,i)=>{
    halos.getMatrixAt(i,m);
    return new THREE.Vector3().setFromMatrixPosition(m);
  });
  let amber=0,red=0,shade=0;
  const streams=new Set();
  for(let i=0;i<position.count;i++){
    p.fromBufferAttribute(position,i);
    if(surface.getX(i)===6&&p.y>12) streams.add(Math.round(p.z));
    if(surface.getX(i)!==0) continue;
    a.fromBufferAttribute(lamplight,i);
    if(lamps.every(l=>l.distanceToSquared(p)>256)){
      assert.equal(a.lengthSq(),0);
      shade++;
    }
    if(a.x>.08&&a.y>.19*a.x) amber++;
    if(a.x>.08&&a.y<.1*a.x) red++;
  }
  assert.ok(amber>100&&red>100&&shade>100);
  assert.equal(streams.size,6);
});

test('both drains carry fallen leaves between the grates outside the lanterns',t=>{
  const {root,clock}=lane(t);
  const leaves=root.getObjectByName('Fallen and drifting momiji');
  const rain=root.getObjectByName('Rain across Gion');
  const paving=root.getObjectByName('Rain polished flagstones');
  const shops=root.getObjectByName('Machiya and shoji');
  const m=new THREE.Matrix4(),p=new THREE.Vector3();
  const channels=[0,0];
  for(let i=0;i<leaves.count;i++){
    leaves.getMatrixAt(i,m);
    p.setFromMatrixPosition(m);
    if(p.y<1&&Math.abs(Math.abs(p.x)-38.1)<.39&&p.z>.39&&p.z<19){
      channels[Number(p.x>0)]++;
    }
  }
  assert.ok(channels.every(count=>count>=9));
  for(const mesh of [rain,leaves,paving,shops]) assert.equal(mesh.material.uniforms.clock,clock);
});
