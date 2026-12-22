import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { bakeScenery } from '../../scripts/hologram/metal/scenery.mjs';
import { installScenery } from '../../ios-app/Renderer/scenery.js';
import { createProjection, landscapeScale } from '../hologram/projection.js';
import { alley } from '../hologram/worlds/alley.js';
import { reflections } from '../hologram/worlds/mirror.js';
import { scenerySource } from '../hologram/worlds/scenery.js';
import { shopRows, streetPoint } from '../hologram/worlds/kyoto-site.js';

function scene(t,style='cinematic',count=5) {
  const root=new THREE.Group(),maps=new Map();
  const clock={value:0};
  const lights=Array.from({length:5},(_,i)=>new THREE.Vector4(i*14-28,1.4,i===1 ? 1.55 : .54,18.9));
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

test('the hillside carries the temple footings and rises into the first storey on both sides',t=>{
  const {root}=scene(t);
  const temple=root.getObjectByName('Hillside temple');
  const {position,surface}=temple.geometry.attributes;
  const points=kind=>{
    const result=[];
    for(let i=0;i<position.count;i++){
      if(surface.getX(i)===kind) result.push(new THREE.Vector3().fromBufferAttribute(position,i));
    }
    return result;
  };
  const walls=points(0),trees=points(7);
  const floor=Math.min(...walls.map(p=>p.y));
  const windows=new THREE.Box3().setFromPoints(points(2));
  const feet=walls.filter(p=>p.y===floor);
  assert.ok(new Set(feet.map(p=>p.x)).size>=4);
  const ray=new THREE.Raycaster();
  ray.ray.direction.set(0,-1,0);
  for(const foot of feet){
    ray.ray.origin.set(foot.x,windows.min.y,foot.z);
    const hits=[];
    THREE.Mesh.prototype.raycast.call(temple,ray,hits);
    assert.ok(hits.some(h=>surface.getX(h.face.a)===7 && h.point.y>floor));
  }
  assert.ok(trees.some(p=>p.y<=0));
  assert.ok(trees.some(p=>p.x<windows.min.x && p.y>windows.min.y));
  assert.ok(trees.some(p=>p.x>windows.max.x && p.y>windows.min.y));
  assert.ok(trees.some(p=>p.z>windows.max.z && p.y>windows.min.y));
});

test('varied shoji light reaches the lower roof facets and leaves the top roof in skylight',t=>{
  const {root}=scene(t);
  for(const name of ['Five storeys of Yasaka','Hillside temple']){
    const {position,surface,lamplight,pigment}=root.getObjectByName(name).geometry.attributes;
    const rooms=[],roof=[];
    let lintel=0;
    for(let i=0;i<position.count;i++){
      if(surface.getX(i)===2){
        rooms.push(pigment.getX(i));
        lintel=Math.max(lintel,position.getY(i));
      }
      if(surface.getX(i)===1) roof.push(i);
    }
    assert.ok(Math.max(...rooms)>4*Math.min(...rooms));
    const top=roof.filter(i=>position.getY(i)>lintel);
    const reflected=roof.filter(i=>lamplight.getX(i)>.055);
    assert.ok(new Set(top.map(i=>pigment.getX(i))).size>=3);
    assert.ok(top.every(i=>lamplight.getX(i)===0));
    assert.ok(reflected.length>roof.length*.05);
    for(const i of reflected){
      assert.ok(lamplight.getX(i)>lamplight.getY(i) && lamplight.getY(i)>lamplight.getZ(i));
    }
  }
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
  const {vista,horizon}=ground.material.uniforms;
  for(const mesh of root.children){
    assert.equal(mesh.material.uniforms.vista,vista);
    assert.match(mesh.material.vertexShader,/void main\(\)[\s\S]*street\(/);
  }
  kit.phase.folded=true;
  const project=createProjection();
  function place(mesh,i){
    const p=new THREE.Vector3().fromBufferAttribute(mesh.geometry.attributes.position,i);
    if(mesh!==hills) return streetPoint(p,vista.value).applyMatrix4(mesh.matrixWorld);
    const {x,y,z,w:bend}=horizon.value;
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
  assert.equal(horizon.value.z,.0111);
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
  assert.equal(horizon.value.w,bend);
  for(const heightMm of [95,157.72]) for(const widthMm of [80,110.93,150]){
    for(const angle of [90,105,120,150]) for(const hinge of [.4,.5,.6]){
      Object.assign(config,{heightMm,widthMm,angle,hinge,stripMm:6});
      const fitted=landscapeScale(config,{kind:'deck'},size);
      root.position.z=26*fitted;
      root.scale.setScalar(fitted);
      for(const x of [-70,0,70]){
        const {apex,panes}=observe(new THREE.Vector3(x,380,240));
        assert.ok(apex.y<.975 && Math.abs(apex.x)<1);
        assert.ok(panes.every(p=>p<apex.y && p> -1));
      }
    }
  }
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

test('turned shopfronts stay whole, with furnished rear facades and room for the rotating posts',t=>{
  const {root,kit}=scene(t);
  const houses=root.getObjectByName('Machiya and shoji');
  const {position,surface}=houses.geometry.attributes;
  const backs=[];
  for(const s of [-1,1]){
    shopRows[+(s>0)].forEach((x,i)=>backs.push({x:s*(x+16),z:7-i*24+s*2,levels:new Set()}));
  }
  const a=new THREE.Vector3(),b=new THREE.Vector3(),near=new THREE.Vector3();
  const street=new THREE.Line3(a,b);
  const indices=houses.geometry.index;
  const center=new THREE.Vector3();
  for(let i=0;i<indices.count;i+=3){
    const kind=surface.getX(indices.getX(i));
    for(let j=0;j<3;j++){
      a.fromBufferAttribute(position,indices.getX(i+j));
      b.fromBufferAttribute(position,indices.getX(i+(j+1)%3));
      if(kind===2) for(const back of backs){
        if(Math.abs(back.x-a.x)<.35&&Math.abs(back.z-a.z)<12) back.levels.add(a.y<12?'street':'upstairs');
      }
      if(kind===5&&Math.max(a.y,b.y)<.5) continue;
      a.y=b.y=0;
      street.closestPointToPoint(center,true,near);
      assert.ok(near.length()>45,'lantern standard under an eave at '+near.toArray());
    }
  }
  for(const back of backs) assert.equal(back.levels.size,2);
  kit.phase.folded=true;
  for(const mesh of [houses,root.getObjectByName('Japanese maple boughs'),root.getObjectByName('Autumn maples')]){
    assert.doesNotMatch(mesh.material.fragmentShader,/dot\(p\.xz,normalize\(viewer\.xz\)\)>32\./);
  }
  for(const yaw of [0,Math.PI,Math.PI*2]){
    root.rotation.y=yaw;
    kit.view(new THREE.Vector3(0,314,223));
    assert.ok(houses.visible);
    for(const name of ['Five storeys of Yasaka','Hillside temple']){
      assert.equal(root.getObjectByName(name).visible,yaw!==Math.PI);
    }
  }
});

test('the maple crowns curve over the lane without entering the tiled roofs or blocking the pagoda',t=>{
  const {root}=scene(t);
  const {index,attributes:{position,surface}}=root.getObjectByName('Machiya and shoji').geometry;
  const roofs=[];
  for(let i=0;i<index.count;i+=3){
    if(surface.getX(index.getX(i))!==1) continue;
    const vertices=[0,1,2].map(k=>new THREE.Vector3().fromBufferAttribute(position,index.getX(i+k)));
    roofs.push(new THREE.Box3().setFromPoints(vertices));
  }
  assert.ok(roofs.length>0);
  const branches=root.getObjectByName('Japanese maple boughs').geometry.attributes.position;
  const point=new THREE.Vector3(),matrix=new THREE.Matrix4();
  for(let i=0;i<branches.count;i++){
    point.fromBufferAttribute(branches,i);
    assert.ok(!roofs.some(roof=>roof.containsPoint(point)));
  }
  const crown=root.getObjectByName('Autumn maples');
  const {normal}=crown.geometry.attributes;
  const base=new THREE.Vector3().fromBufferAttribute(normal,0);
  let curve=0;
  for(let i=1;i<normal.count;i++) curve=Math.max(curve,base.angleTo(point.fromBufferAttribute(normal,i)));
  assert.ok(curve>25*Math.PI/180);
  const vertices=crown.geometry.attributes.position;
  for(let i=0;i<crown.count;i++){
    crown.getMatrixAt(i,matrix);
    const bounds=new THREE.Box3();
    for(let i=0;i<vertices.count;i++) bounds.expandByPoint(point.fromBufferAttribute(vertices,i).applyMatrix4(matrix));
    assert.ok(!roofs.some(roof=>roof.intersectsBox(bounds)));
    point.setFromMatrixPosition(matrix);
    if(point.z< -85) assert.ok(Math.abs(point.x)>6.5);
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
  assert.ok(root.children.length<=13);
  for(const mesh of root.children){
    assert.ok(mesh.userData.light);
    const {geometry:g}=mesh;
    const hits=[];
    mesh.raycast(new THREE.Raycaster(),hits);
    assert.deepEqual(hits,[]);
    for(const attr of Object.values(g.attributes)){
      assert.equal(attr.count,attr.isInstancedBufferAttribute ? g.instanceCount : g.attributes.position.count);
      assert.ok(attr.array.every(Number.isFinite));
    }
    assert.ok(g.index.array.every(i=>i<g.attributes.position.count));
    triangles+=g.index.count/3*(mesh.count??g.instanceCount??1);
  }
  assert.ok(triangles<68000,String(triangles));
});
