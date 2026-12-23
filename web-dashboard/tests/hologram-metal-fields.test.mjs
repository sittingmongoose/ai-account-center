import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync } from 'node:fs';
import { gunzipSync } from 'node:zlib';
import * as THREE from 'three';
import { nativeLayouts } from '../../scripts/hologram/metal/fields.mjs';
import { constants } from '../../ios-app/Renderer/constants.js';
import { assets } from '../../ios-app/Renderer/assets.js';
import { scenePacket } from '../../ios-app/Renderer/packet.js';
import { calibrationModel } from '../../ios-app/Renderer/instrument.js';
import { metalWorld } from '../../ios-app/Renderer/world.js';
import { exhibit } from './browser/optics/samples.js';
import { defaults } from '../hologram/eye.js';

const archive = new URL('../../ios-app/Renderer/Landscapes.gz',import.meta.url);
const {layouts} = JSON.parse(gunzipSync(readFileSync(archive)));
const source = 'export default '+nativeLayouts(layouts);
const {default:packed}=await import('data:text/javascript;base64,'+Buffer.from(source).toString('base64'));

function fixture({type,count},variant) {
  if (type==='mat4') return new THREE.Matrix4().makeRotationY(.17);
  if (type==='mat3') return new THREE.Matrix3().makeRotation(.32);
  const width=type.startsWith('vec') ? Number(type[3]) : 1;
  const values=Array.from({length:count*width},(_,i)=>i*.25-6);
  if (count===1 && width===1) return values[0];
  if (variant===0 || width===1) return new Float32Array(values);
  const vectors=Array.from({length:count},(_,i)=>{
    const name=width===3 && variant===2 ? 'Color' : 'Vector'+width;
    return new THREE[name]().fromArray(values,i*width);
  });
  return count>1?vectors:vectors[0];
}

function encode(layout,material,second=false) {
  const uniforms=constants(),camera=new THREE.PerspectiveCamera(54,.75,6,600);
  camera.position.set(-4,314,223);
  camera.updateMatrixWorld();
  uniforms.prepare(camera,2670,1878,1335,.21,-.38);
  const mesh=new THREE.Mesh(undefined,material);
  mesh.position.set(15,2,19);
  mesh.rotation.y=.38;
  mesh.scale.set(2,1,3);
  mesh.updateMatrixWorld();
  const data=new Float32Array(16+layout.bytes/4).fill(-3.125);
  const bits=new Uint32Array(data.buffer);
  const draw={layout,view:true,inverse:true};
  uniforms.write(data,bits,8,mesh,draw);
  if(second){
    camera.position.set(23,200,184);
    camera.rotation.x=.54;
    camera.updateMatrixWorld();
    camera.aspect=.87;
    camera.updateProjectionMatrix();
    uniforms.prepare(camera,2612,1843,1420,-.15,.22);
    uniforms.write(data,bits,8,mesh,draw,!!layout.panel);
  }
  return new Uint8Array(data.buffer);
}

test('Offline Metal writers preserve every constant, matrix, array stride and padding byte',()=>{
  assert.ok(Object.keys(layouts).length>90);
  for(const [name,layout] of Object.entries(layouts)){
    const writer=packed[name];
    assert.equal(typeof writer.write,'function');
    for(const variation of [0,1,2]){
      const uniforms=Object.fromEntries(layout.uniforms.map(field=>[field.name,{value:fixture(field,variation)}]));
      const material=new THREE.ShaderMaterial({uniforms});
      assert.deepEqual(encode(writer,material),encode(layout,material),name);
      assert.deepEqual(encode(writer,material,true),encode(layout,material,true),name);
    }
    if(layout.uniforms.some(field=>field.name==='tint')){
      const material=new THREE.MeshBasicMaterial({color:0x1aabbc,opacity:.29});
      assert.deepEqual(encode(writer,material),encode(layout,material),name);
      assert.deepEqual(encode(writer,material,true),encode(layout,material,true),name);
    }
  }
});

test('the packed calibration grid uses each pane’s span and opens the vault only on the upright pane',t=>{
  const size={width:626,height:890,bufferWidth:1878,bufferHeight:2670};
  const model=calibrationModel();
  t.after(()=>model.dispose());
  const [full,shared]=[layouts,packed].map(programs=>{
    const packet=scenePacket(programs,null,()=>{});
    packet.size(size,0,0);
    t.after(()=>packet.dispose());
    return packet;
  });
  for(const [angle,hinge,stripMm,bendRadius] of [[90,.5,0,0],[134.06,.54,0,7.7],[120,.46,6,0]]){
    const config={...defaults,mode:'duo',angle,hinge,stripMm,bendRadius};
    const render=out=>model.render(out,size,config,{x:45,y:314,z:223},1).slice();
    const expected=render(full),actual=render(shared);
    assert.equal(actual[0],2);
    assert.deepEqual(actual,expected);
  }
});

test('sharing material inputs preserves the two panels, reflected geometry and isolated storm viewports',()=>{
  const size={width:626,height:890,bufferWidth:1127,bufferHeight:1602,outputWidth:1878,outputHeight:2670,top:92,bottom:773};
  const config={...defaults,mode:'duo',angle:134.06,hinge:.54,tabletop:true,auto:true,bendRadius:7.7};
  const label=(_,w,h)=>new THREE.Mesh(new THREE.PlaneGeometry(w,h),new THREE.MeshBasicMaterial({
    map:new THREE.DataTexture(new Uint8Array([58,93,61,255]),1,1),transparent:true,depthWrite:false,
  }));
  function render(programs,chart){
    const bound=new Set();
    const world=metalWorld(programs,label,(kind,id)=>{
      if(kind) bound.add(id);
      else assert.ok(bound.delete(id));
    });
    const packets=[];
    try {
      world.set(chart,chart.items[0].id,'cinematic',true,'entry');
      for(const [i,angle] of [0,.86,1.52,3.12].entries()){
        if(i===2) world.set(chart,chart.items[1].id,'cinematic',true,'selection');
        const packet=world.frame({size,config,eye:{x:57,y:314,z:223},time:8+i*.33,progress:1,effects:true,
          delta:17,quality:.6,control:{angle},jx:.25,jy:-.29});
        assert.equal(packet[0],chart.kind==='columns'||chart.id==='models'?2:3);
        if(chart.kind==='columns') assert.ok(packet[3]&1);
        packets.push(packet.slice());
        packet.fill(0);
      }
    } finally {
      world.dispose();
      assert.equal(bound.size,0);
    }
    return packets;
  }
  for(const name of ['columns','skyline','heat','beams']){
    const chart=exhibit(name);
    if(name==='heat') chart.heatView='dial';
    assert.deepEqual(render(packed,chart),render(layouts,chart),name);
  }
});

test('The packed path still rejects missing shader input and malformed archive fields',()=>{
  const harbor=Object.values(layouts).find(l=>l.uniforms.some(f=>f.name==='ends' && f.count===9));
  const ends=harbor.uniforms.find(f=>f.name==='ends');
  for(const change of [{type:'ivec3'},{type:'int'},{type:'mat4'},{offset:harbor.bytes},
    {count:100},{offset:ends.offset+4},{offset:0},{name:harbor.uniforms[0].name}]){
    const uniforms=harbor.uniforms.map(f=>f===ends ? {...f,...change} : f);
    assert.throws(()=>nativeLayouts({test:{...harbor,uniforms}}),/Metal/);
  }
  const tint=Object.values(packed).find(l=>l.uniforms.some(f=>f.name==='tint'));
  assert.throws(()=>encode(tint,new THREE.ShaderMaterial()),/Missing uniform/);
  for(const field of [{offset:2},{count:-1},{type:'unrecognized'}]){
    assert.throws(()=>nativeLayouts({test:{bytes:16,uniforms:[{name:'a',count:1,type:'float',offset:0,...field}]}}),/Metal/);
  }
});

test('one traversal keeps independent visibility, layer order and draw ranges on both folded panes',t=>{
  const size={bufferWidth:1188,bufferHeight:1610};
  const panes=[-6,6].map((x,i)=>{
    const camera=new THREE.PerspectiveCamera(52,1.2,1,80);
    camera.position.set(x,0,10);
    camera.layers.enable(i+1);
    camera.updateMatrixWorld();
    return {camera,width:size.bufferWidth,height:i?810:800,y:i?0:810};
  });
  const draw=paired=>{
    const scene=new THREE.Scene(),group=new THREE.Group(),calls=[],binds=[];
    const packet=scenePacket(packed,null,(kind,id,info)=>binds.push([kind,id,info]));
    t.after(()=>packet.dispose());
    group.layers.set(1);
    group.renderOrder=13;
    scene.add(group);
    const geometry=new THREE.PlaneGeometry(2,2);
    const material=new THREE.MeshBasicMaterial({depthWrite:false});
    t.after(()=>{geometry.dispose();material.dispose()});
    let transforms=0;
    const indices=[];
    for(const [i,x] of [-7,0,7,-2,2,0].entries()){
      const mesh=new THREE.Mesh(geometry,material);
      mesh.position.set(x,0,i===5?-3:0);
      mesh.layers.set(i===3?1:i===4?2:0);
      mesh.onBeforeRender=(_,scene,camera)=>{
        const lower=camera===panes[1].camera;
        calls.push([i,lower]);
        geometry.setDrawRange(lower?3:0,3);
      };
      if(i===1) {
        const scale=mesh.matrixWorld.getMaxScaleOnAxis;
        mesh.matrixWorld.getMaxScaleOnAxis=function(){transforms++;return scale.call(this)};
      }
      (i%2?group:scene).add(mesh);
      indices.push(mesh);
    }
    const frames=[];
    for(const step of [0,1,2,3]){
      indices[2].visible=step!==1;
      group.visible=step!==2;
      indices[4].layers.set(step===3 ? 0 : 2);
      indices[4].position.x=step===3 ? -7 : 2;
      scene.updateMatrixWorld(true);
      packet.size(size,.23,-.17);
      packet.begin(size,panes);
      if(paired)packet.pair(scene,...panes);
      else for(const pane of panes)packet.draw(scene,pane);
      packet.present();
      frames.push(packet.result(false).slice());
    }
    assert.equal(transforms,paired?3:6);
    assert.ok(calls.some(([i,b])=>i===3&&!b)&&calls.some(([i,b])=>i===4&&b));
    assert.ok(calls.every(([i,b])=>i!==0||!b));
    return {calls,frames,binds};
  };
  assert.deepEqual(draw(true),draw(false));
});

test('Only an adjacent update on the same storage can reuse a prefix or a suffix of a flight buffer',t=>{
  const mesh=new THREE.Mesh(new THREE.PlaneGeometry(),new THREE.MeshBasicMaterial({depthWrite:false}));
  const bound=[];
  const storage=assets(packed,(kind,id,info,bytes)=>{
    if (kind===1 || kind===4) bound.push({id,info,bytes});
  });
  t.after(()=>{storage.dispose();mesh.geometry.dispose();mesh.material.dispose()});
  const {index,attributes:{position}}=mesh.geometry;
  const render=()=>{
    storage.next();
    storage.draw(mesh);
    storage.trim();
  };
  render();
  const positionID=bound.find(entry=>entry.bytes===position.array).id;
  const indexID=bound.find(entry=>entry.bytes===index.array).id;
  function edit(attribute,expected,ranges,versions=1) {
    attribute.clearUpdateRanges();
    for (const [start,count] of ranges) {
      attribute.addUpdateRange(start,count);
      attribute.array.fill(1,start,start+count);
    }
    bound.length=0;
    for (let i=0;i<versions;i++) attribute.needsUpdate=true;
    render();
    assert.equal(bound.length,1);
    assert.equal(bound[0].id,attribute===index?indexID:positionID);
    assert.equal(bound[0].info,expected);
  }
  edit(position,'12',[[0,3]]);
  edit(position,'-24',[[6,6]]);
  edit(index,'6',[[0,3]]);
  edit(index,'-4',[[4,2]]);
  edit(position,'',[[3,6]]);
  edit(index,'',[[0,2],[4,2]]);
  edit(position,'',[[0,6]],2);
  position.array=new Float32Array(position.array.length);
  edit(position,'',[[9,3]]);
  edit(position,'-12',[[9,3]]);
  edit(position,'',[]);
  edit(index,'',[[0,6]]);
});
