import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { bakeScenery } from '../../scripts/hologram/metal/scenery.mjs';
import { installScenery } from '../../ios-app/Renderer/scenery.js';
import { createProjection, landscapeScale } from '../hologram/projection.js';
import { alley } from '../hologram/worlds/alley.js';
import { reflections } from '../hologram/worlds/mirror.js';
import { scenerySource } from '../hologram/worlds/scenery.js';

function scene(t,style='cinematic',count=5) {
  const root=new THREE.Group(),maps=new Map();
  const clock={value:0};
  const lights=Array.from({length:5},(_,i)=>new THREE.Vector3(i*14-28,1.4,i===1 ? 1.55 : .54));
  const kit={
    root,style,phase:{time:clock},exhibit:{items:lights.slice(0,count)},
    prepareView(fn){ this.view=fn; },
    textures:{ acquire(name){
      if(!maps.has(name)) maps.set(name,new THREE.Texture());
      return maps.get(name);
    } },
  };
  alley(kit,lights);
  root.updateMatrixWorld(true);
  t.after(()=>{
    const resources=new Set(maps.values());
    for(const m of root.children){
      resources.add(m.geometry);
      resources.add(m.material);
      if(m.isInstancedMesh) resources.add(m);
    }
    for(const resource of resources) resource.dispose();
  });
  return {root,kit,clock,lights,maps};
}

test('each baked Kyoto finish preserves lighting, instance placement and independent views on refresh',t=>{
  t.after(()=>scenerySource(undefined));
  const finishes=['cinematic','sculpted','mechanical','holographic'];
  const {directory,bytes,result}=bakeScenery(()=>finishes.map(style=>scene(t,style)));
  const layouts=Object.values(directory).filter(entry=>entry.attributes?.some(a=>a.name==='instanceMatrix'));
  assert.equal(layouts.length,5);
  assert.ok(layouts.every(entry=>entry.sphere));
  installScenery(directory,(start,size)=>new Uint8Array(bytes.subarray(start,start+size)));
  for(const [i,style] of finishes.entries()){
    const original=result[i].root.children;
    const {root,kit,clock,lights}=scene(t,style,1);
    assert.deepEqual(root.children.map(m=>m.name),original.map(m=>m.name));
    for(const [j,mesh] of root.children.entries()){
      const source=original[j];
      assert.equal(mesh.count,source.count);
      assert.deepEqual(mesh.boundingSphere,source.boundingSphere);
      assert.deepEqual(mesh.geometry.index.array,source.geometry.index.array);
      for(const [name,attr] of Object.entries(source.geometry.attributes)){
        assert.deepEqual(mesh.geometry.attributes[name].array,attr.array);
      }
      for(const key of ['instanceMatrix','instanceColor']){
        assert.deepEqual(mesh[key]?.array,source[key]?.array);
        if(mesh[key]) assert.notEqual(mesh[key].array.buffer,source[key].array.buffer);
      }
      for(const [key,{value}] of Object.entries(source.material.uniforms)){
        if(value?.image?.data) assert.deepEqual(mesh.material.uniforms[key].value.image.data,value.image.data);
      }
    }
    const street=root.getObjectByName('Rain polished flagstones').material.uniforms;
    assert.equal(street.count.value,1);
    assert.equal(street.lights.value,lights);
    clock.value=8;
    kit.phase.folded=true;
    kit.view(new THREE.Vector3(70,380,240));
    assert.equal(street.clock.value,8);
    assert.equal(street.viewer.value.x,70);
    assert.ok(street.vista.value.z>0);
    assert.equal(original[0].material.uniforms.vista.value.z,0);
    assert.equal(result[i].clock.value,0);
  }
});

test('four closed mountain ridges overlap the paving before its edge in every direction',t=>{
  const {root}=scene(t);
  const mountains=root.getObjectByName('Mist over Higashiyama');
  const ground=root.getObjectByName('Rain polished flagstones');
  ground.geometry.computeBoundingBox();
  const span=ground.geometry.boundingBox.max;
  const ray=new THREE.Raycaster();
  for(let i=0;i<36;i++){
    const angle=Math.PI*2*i/36+.001;
    ray.ray.origin.set(0,1,0);
    ray.ray.direction.set(Math.sin(angle),0,Math.cos(angle));
    const hits=[];
    THREE.Mesh.prototype.raycast.call(mountains,ray,hits);
    const layers=hits.map(h=>mountains.geometry.attributes.ridge.getX(h.face.a));
    assert.deepEqual(new Set(layers),new Set([0,1,2,3]));
    assert.ok(hits.every(hit=>hit.distance<Math.min(span.x,span.z)));
  }
});

test('the pagoda has five illuminated storeys, swept eaves and a raised finial',t=>{
  const {root}=scene(t);
  const {position,surface}=root.getObjectByName('Five storeys of Yasaka').geometry.attributes;
  const windows=new Set(),roof=new Set();
  let highest=0;
  for(let i=0;i<position.count;i++){
    const y=position.getY(i);
    if(surface.getX(i)===2) windows.add(Math.round(y*100));
    if(surface.getX(i)===1) roof.add(Math.round(y*100));
    highest=Math.max(highest,y);
  }
  assert.equal(windows.size,10);
  assert.ok(roof.size>100);
  assert.ok(highest-Math.max(...roof)/100>10);
});

test('the folded street keeps the finial above four ridges and the illuminated tiers below it through head motion',t=>{
  const {root,kit}=scene(t);
  const config={mode:'duo'};
  const size={width:960,height:1280,bottom:1280*.86,bufferWidth:1920,bufferHeight:2560};
  const scale=landscapeScale(config,{kind:'deck'},size);
  root.position.z=26*scale;
  root.scale.setScalar(scale);
  const tower=root.getObjectByName('Five storeys of Yasaka');
  const hills=root.getObjectByName('Mist over Higashiyama');
  const ground=root.getObjectByName('Rain polished flagstones');
  const bend=-ground.geometry.attributes.position.getZ(2);
  const vista=ground.material.uniforms.vista;
  for(const mesh of root.children){
    assert.equal(mesh.material.uniforms.vista,vista);
    assert.match(mesh.material.vertexShader,/void main\(\)[\s\S]*street\(/);
  }
  kit.phase.folded=true;
  const project=createProjection();
  function place(mesh,i){
    const p=new THREE.Vector3().fromBufferAttribute(mesh.geometry.attributes.position,i);
    const {x,y,z}=vista.value;
    const shift=Math.max(0,x*p.x+y*p.z-bend)*z;
    p.x+=bend*x*shift;
    p.z+=bend*y*shift;
    return p.divideScalar(1+shift).applyMatrix4(mesh.matrixWorld);
  }
  const {position,surface}=tower.geometry.attributes;
  const windows=new Map(),finial=[];
  tower.geometry.computeBoundingBox();
  for(let i=0;i<position.count;i++){
    if(position.getY(i)===tower.geometry.boundingBox.max.y) finial.push(i);
    if(surface.getX(i)===2){
      const y=position.getY(i);
      if(!windows.has(y)||position.getZ(windows.get(y))<position.getZ(i)) windows.set(y,i);
    }
  }
  const ridgeTops=[];
  const {ridge,position:terrain}=hills.geometry.attributes;
  for(let i=0;i<ridge.count;i++){
    if(!ridge.getY(i)) continue;
    const layer=ridge.getX(i);
    if(ridgeTops[layer]===undefined||terrain.getZ(i)<terrain.getZ(ridgeTops[layer])) ridgeTops[layer]=i;
  }
  assert.equal(ridgeTops.length,4);
  assert.equal(windows.size,10);
  function observe(eye){
    kit.phase.passes=project.update({...size,config,eye});
    const [{camera}]=kit.phase.passes;
    kit.view(root.worldToLocal(eye.clone()));
    root.updateMatrixWorld(true);
    const apex=finial.map(i=>place(tower,i).project(camera)).reduce((a,b)=>a.y>b.y?a:b);
    const ridges=ridgeTops.map(i=>place(hills,i).project(camera).y);
    const panes=Array.from(windows.values(),i=>place(tower,i).project(camera).y);
    return {apex,ridges,panes};
  }
  const lateral=[];
  for(let i=0;i<16;i++){
    const t=i*Math.PI/4;
    const eye=new THREE.Vector3(62*Math.sin(t),260+35*Math.sin(.5*t),350+26*Math.sin(.75*t));
    const {apex,ridges,panes}=observe(eye);
    lateral.push(apex.x);
    assert.ok(Math.abs(apex.x)<.28 && apex.y>.6 && apex.y<.94);
    assert.ok(ridges.every(v=>v<apex.y-.12));
    assert.ok(Math.max(...ridges)-Math.min(...ridges)>.16);
    assert.ok(Math.min(...panes)>-.14 && Math.max(...panes)<apex.y-.12);
    assert.ok(Math.max(...panes)-Math.min(...panes)>.38);
  }
  assert.ok(Math.max(...lateral)-Math.min(...lateral)>.22);
  const home=new THREE.Vector3(0,260,350);
  const start=observe(home);
  assert.equal(vista.value.z,.0111);
  assert.ok(Math.abs(start.apex.y-.789)<.001);
  const high=observe(new THREE.Vector3(0,320,290));
  const right=observe(new THREE.Vector3(70,380,240));
  const left=observe(new THREE.Vector3(-70,380,240));
  for(const {apex,ridges,panes} of [high,right,left]){
    assert.ok(apex.y<.97 && Math.abs(apex.x)<.28);
    assert.ok(Math.max(...ridges)<apex.y-.12);
    assert.ok(Math.max(...panes)<apex.y-.12 && Math.max(...panes)-Math.min(...panes)>.26);
  }
  assert.ok(right.apex.x-left.apex.x>.3);
  assert.ok(right.apex.y>high.apex.y && high.apex.y>start.apex.y);
  assert.deepEqual(observe(home),start);
  kit.phase.folded=false;
  kit.view(new THREE.Vector3(-13,51,149));
  assert.equal(vista.value.z,0);
  for(const mesh of root.children){
    assert.deepEqual(mesh.position.toArray(),[0,0,0]);
    assert.deepEqual(mesh.scale.toArray(),[1,1,1]);
  }
});

test('rain and lantern reflections follow the camera without feedback or new geometry',t=>{
  const {root,kit,clock,lights,maps}=scene(t);
  const ground=root.getObjectByName('Rain polished flagstones');
  const rain=root.getObjectByName('Rain across Gion');
  const u=ground.material.uniforms;
  assert.equal(u.planar,kit.mirror.planar);
  assert.equal(u.projector,kit.mirror.projector);
  assert.equal(u.stone.value,maps.get('asphalt'));
  assert.equal(u.grain.value,maps.get('grain'));
  assert.equal(u.lights.value,lights);
  assert.equal(u.clock,clock);
  assert.equal(rain.material.uniforms.clock,clock);
  assert.equal(rain.material.depthWrite,false);
  for(const mesh of [ground,rain]) assert.equal(mesh.layers.isEnabled(reflections),false);
  for(const name of ['Machiya and shoji','Five storeys of Yasaka','Autumn maples']){
    assert.ok(root.getObjectByName(name).layers.isEnabled(reflections));
  }
  const rainData=rain.instanceMatrix.version;
  for(const eye of [new THREE.Vector3(-13,51,149),new THREE.Vector3(90,110,-108)]){
    clock.value+=4.3;
    kit.view(eye);
    assert.deepEqual(u.viewer.value,eye);
    const direction=eye.clone().negate().normalize();
    assert.deepEqual(new THREE.Raycaster(eye,direction).intersectObject(root),[]);
    assert.equal(rain.instanceMatrix.version,rainData);
  }
});

test('the maple sprays use fine cutout leaves and leave the lantern volume clear',t=>{
  const {root}=scene(t);
  const maples=root.getObjectByName('Autumn maples');
  const {data,width,height}=maples.material.uniforms.leaves.value.image;
  let coverage=0;
  for(let i=3;i<data.length;i+=4) if(data[i]) coverage++;
  assert.ok(coverage>width*height*.12 && coverage<width*height*.42);
  const m=new THREE.Matrix4(),v=new THREE.Vector3();
  for(let i=0;i<maples.count;i++){
    maples.getMatrixAt(i,m);
    assert.ok(v.setFromMatrixScale(m).x<5.5);
    for(const x of [-.5,.5]) for(const y of [-.5,.5]){
      assert.ok(v.set(x,y,0).applyMatrix4(m).z<-14);
    }
  }
  const scatter=root.getObjectByName('Fallen and drifting momiji');
  for(let i=0;i<scatter.count;i++){
    scatter.getMatrixAt(i,m);
    assert.ok(v.setFromMatrixScale(m).x<.5);
  }
});

test('both the canopy and scattered leaves span burgundy, copper, gold and olive without emissive red',t=>{
  const {root}=scene(t);
  const color=new THREE.Color();
  for(const name of ['Autumn maples','Fallen and drifting momiji']){
    const leaves=root.getObjectByName(name);
    const bins=[0,0,0,0];
    for(let i=0;i<leaves.count;i++){
      leaves.getColorAt(i,color);
      assert.ok(color.r<.75&&color.r>.07&&color.b>.01);
      const ratio=color.g/color.r;
      bins[ratio<.17 ? 0 : ratio<.38 ? 1 : ratio<.62 ? 2 : 3]++;
    }
    assert.ok(bins.every(count=>count>.07*leaves.count),name+' '+bins);
  }
});

test('Kyoto scenery stays batched, finite and outside dashboard picking and framing',t=>{
  const {root}=scene(t);
  let triangles=0;
  assert.ok(root.children.length<=10);
  for(const mesh of root.children){
    assert.ok(mesh.userData.light);
    const {geometry:g}=mesh;
    const hits=[];
    mesh.raycast(new THREE.Raycaster(),hits);
    assert.deepEqual(hits,[]);
    for(const attr of Object.values(g.attributes)){
      assert.equal(attr.count,g.attributes.position.count);
      assert.ok(attr.array.every(Number.isFinite));
    }
    assert.ok(g.index.array.every(i=>i<g.attributes.position.count));
    triangles+=g.index.count/3*(mesh.count??1);
  }
  assert.ok(triangles<68000,String(triangles));
});
