import test from 'node:test';
import assert from 'node:assert/strict';
import { Group, Vector3, Triangle } from 'three';
import { createProjection, defaults, fitScale } from '../hologram/projection.js';
import { forest } from '../hologram/worlds/forest.js';
import { bakeScenery } from '../../scripts/hologram/metal/scenery.mjs';
import { installScenery } from '../../ios-app/Renderer/scenery.js';
import { scenerySource } from '../hologram/worlds/scenery.js';
import { snowfall } from '../hologram/worlds/snowfall.js';

const textures = {};

function landscape(cache=textures) {
  const root = new Group();
  let advance, reveal, view, release;
  snowfall({
    root, textures:cache, tick: fn => advance=fn, animate: fn => reveal=fn,
    prepareView: fn => view=fn, release: fn => release=fn,
  });
  const [group] = root.children;
  const [field,trees,lodge,weather] = group.children;
  return {group,field,trees,lodge,weather,advance,reveal,view,release};
}

const scene = landscape();

test('The Alpine floor falls behind a ring of summits in every direction',()=>{
  const {position}=scene.field.geometry.attributes;
  const peaks=new Array(24).fill(-Infinity);
  const lip=new Array(24).fill(Infinity);
  for(let i=0;i<position.count;i++){
    const x=position.getX(i),z=position.getZ(i),y=position.getY(i);
    const sector=Math.floor((1+Math.atan2(x,z)/(2*Math.PI))*24)%24;
    const radius=Math.hypot(x,z);
    assert.ok(radius<114);
    peaks[sector]=Math.max(peaks[sector],y);
    if(radius>111) lip[sector]=Math.min(lip[sector],y);
  }
  for(let i=0;i<peaks.length;i++) {
    assert.ok(peaks[i]>22);
    assert.ok(lip[i]<-24);
  }
});

test('Alpine decoration respects the measured valley, picking and the mobile budget',()=>{
  const {group} = scene;
  let triangles = 0;
  assert.ok(group.children.length<=10);
  for (const mesh of group.children) {
    assert.equal(mesh.userData.light,true);
    const hits = [];
    mesh.raycast(null,hits);
    assert.deepEqual(hits,[]);
    const g = mesh.geometry;
    triangles += Math.min(g.index.count,g.drawRange.count)/3*(g.instanceCount??1);
    for (const attr of Object.values(g.attributes)) assert.ok(attr.array.every(Number.isFinite));
    const points = g.attributes.origin ?? g.attributes.position;
    for (let i=0;i<points.count;i++) {
      const x = points.getX(i), z = points.getZ(i);
      const rise = g.attributes.layerData?.getX(i) ?? points.getW(i);
      if (Math.abs(x)<=36 && z>=-16 && z<=6) assert.ok(points.getY(i)+rise<=0);
    }
  }
  assert.ok(triangles<70000, String(triangles));
  const house = scene.lodge.geometry;
  assert.equal(house.drawRange.count,house.userData.farCount);
  assert.ok(house.index.count/3>31000);
  assert.ok(triangles+(house.index.count-house.drawRange.count)/3<97000);
});

test('Chalet snow and terrain share the valley sunrise while the observer moves around the roof',()=>{
  const {lodge,field} = scene;
  const roof=lodge.material,terrain=field.material;
  assert.equal(roof.uniforms.sunrise,terrain.uniforms.sunrise);
  const light=program=>program.fragmentShader.match(/vec3 sun\s*=\s*(normalize\(vec3\(-\.85,[^;]+);/)?.[1];
  assert.ok(light(terrain));
  assert.equal(light(roof),light(terrain));
  assert.match(roof.vertexShader,/#ifdef SNOW\s+n=normalize\(axis\);\s+v=\(v\*mat3\(modelMatrix\)\)\/normLength;/);
  const valley=new Group();
  valley.scale.set(.72,.43,.72);
  valley.position.set(-4,3,26);
  const {position,normal,finish}=lodge.geometry.attributes;
  let i=0;
  while(i<position.count && (finish.getX(i)!==9 || normal.getY(i)<.4)) i++;
  assert.ok(i<position.count);
  const patch=new Vector3().fromBufferAttribute(position,i);
  const eye=new Vector3(38,314,223);
  for(const turn of [0,.4,Math.PI/2,Math.PI]) {
    valley.rotation.y=turn;
    const toEye=eye.clone().sub(valley.localToWorld(patch.clone()));
    const view=new Vector3();
    for(let axis=0;axis<3;axis++){
      const column=new Vector3().setFromMatrixColumn(valley.matrixWorld,axis);
      view.setComponent(axis,column.dot(toEye)/column.lengthSq());
    }
    assert.ok(view.distanceTo(valley.worldToLocal(eye.clone()).sub(patch))<1e-9);
  }
});

test('Snow accumulates on the ground, roof and boughs through 32 seconds and resets on replay',()=>{
  const {group,field,trees,lodge,weather,advance,reveal} = scene;
  reveal(0);
  assert.equal(group.visible,false);
  reveal(1);
  assert.equal(group.visible,true);
  assert.equal(Math.abs(group.position.y),0);
  for (const mesh of [field,trees,lodge]) {
    const {layerData} = mesh.geometry.attributes;
    let growing = 0;
    for (let i=0;i<layerData.count;i++) growing += Number(layerData.getX(i)>.02);
    assert.ok(growing>100);
    assert.equal(mesh.material.uniforms.buildup,weather.material.uniforms.buildup);
  }
  for (const seconds of [0,16,32,96,0]) {
    advance(seconds);
    assert.equal(weather.material.uniforms.buildup.value,Math.min(1,seconds/32));
    assert.equal(weather.material.uniforms.clock.value,seconds);
  }
});

function onSurface(mesh,point,progress) {
  const {index,attributes:{position,layerData}} = mesh.geometry;
  const triangle = new Triangle(), nearest = new Vector3();
  const corners = [triangle.a,triangle.b,triangle.c];
  for (let i=0;i<index.count;i+=3) {
    for (let j=0;j<3;j++) {
      const k = index.getX(i+j);
      corners[j].fromBufferAttribute(position,k);
      corners[j].y += progress*layerData.getX(k);
    }
    triangle.closestPointToPoint(point,nearest);
    if (nearest.distanceTo(point)<.00001) return true;
  }
  return false;
}

test('Individual flake endpoints follow their moving sloped triangles',()=>{
  const {field,trees,lodge,weather} = scene;
  const {origin,motion} = weather.geometry.attributes;
  const kinds = new Set();
  for (let i=0;i<motion.count;i++) kinds.add(motion.getX(i));
  assert.deepEqual([...kinds],[0,1,2,3]);
  for (const [mesh,start] of [[lodge,0],[trees,85],[field,560]]) {
    for (let i=start;i<start+8;i++) {
      assert.equal(motion.getX(i),0);
      assert.ok(origin.getW(i)>0);
      for (const progress of [0,.5,1]) {
        const p = new Vector3().fromBufferAttribute(origin,i);
        p.y += origin.getW(i)*progress;
        assert.ok(onSurface(mesh,p,progress),mesh.name+' flake '+i);
      }
    }
  }
});

test('Even low side and rear views keep the fully loaded landscape below the sightline to every chart edge',()=>{
  const {group,field,trees,lodge,view} = scene;
  const planes = [
    (x,z)=>x-35.5, (x,z)=>-x-35.5, (x,z)=>z-6, (x,z)=>-16-z,
  ];
  const slopes = planes.map(()=>Infinity);
  for (const height of [45,83,180]) {
    for (let i=0;i<72;i++) {
      const angle = i*Math.PI/36;
      const eye = new Vector3(150*Math.cos(angle),height,150*Math.sin(angle));
      view(eye);
      assert.ok(group.scale.y>0 && group.scale.y<=1);
      planes.forEach((plane,k)=>{
        const distance = plane(eye.x,eye.z);
        if (distance>0) slopes[k] = Math.min(slopes[k],height/(distance*group.scale.y));
      });
    }
  }
  for (const mesh of [field,trees,lodge]) {
    const {index,attributes:{position,layerData}} = mesh.geometry;
    const mask = new Uint8Array(position.count);
    for (let i=0;i<position.count;i++) {
      const y = position.getY(i)+layerData.getX(i);
      if (y<0) mask[i] |= 16;
      for (const [k,plane] of planes.entries()) {
        if (plane(position.getX(i),position.getZ(i))*slopes[k]>y) mask[i] |= 1<<k;
      }
    }
    for (let i=0;i<index.count;i+=3) {
      assert.ok(mask[index.getX(i)] & mask[index.getX(i+1)] & mask[index.getX(i+2)],mesh.name+' triangle '+i/3);
    }
  }
  view(new Vector3(-39,83,132));
  assert.equal(group.scale.y,1);
});

test('Two mountain ranges have steep east and west faces above a flush, snow-free chart bed',()=>{
  const {position,normal,layerData} = scene.field.geometry.attributes;
  const ridges = [[0,0],[0,0]];
  let flush = 0;
  for (let i=0;i<position.count;i++) {
    const x = position.getX(i), y = position.getY(i), z = position.getZ(i);
    if (Math.abs(x)>36) continue;
    if (z===6 || z===-16) {
      assert.ok(y<0 && y>-.04);
      assert.equal(layerData.getX(i),0);
      flush++;
    }
    if (y>14 && z< -40 && Math.abs(normal.getX(i))>.48) {
      ridges[Number(z< -74)][Number(normal.getX(i)>0)]++;
    }
  }
  assert.ok(flush>100);
  assert.ok(ridges.flat().every(count=>count>18),JSON.stringify(ridges));
});

test('Exposed evergreen forks remain below increasingly snow-loaded crowns',()=>{
  const high = [], low = [];
  let leaves = 0;
  forest({
    vertex(x,y,z,rgb,snow,depth) {
      if (rgb[1]>rgb[0] && !snow && Math.hypot(x,z)>.65) leaves++;
      if (snow && y<2.3) low.push(depth);
      if (snow && y>4) high.push(depth);
    },
    triangle() {},
  },[{x:0,z:0,h:6,detail:2}],()=>0,()=>.5);
  const mean = a=>a.reduce((sum,value)=>sum+value,0)/a.length;
  assert.ok(leaves>20);
  assert.ok(low.length>10 && high.length>10);
  assert.ok(mean(high)>mean(low)*1.4);
});

test('Shortening shadows retain trunk contact and selection changes have independent weather and resource lifetimes',()=>{
  const first = landscape(), next = landscape();
  const a = first.field.material.uniforms, b = next.field.material.uniforms;
  assert.notEqual(first.field.geometry,next.field.geometry);
  assert.notEqual(a.shadowField.value,b.shadowField.value);
  assert.equal(first.weather.geometry.instanceCount,next.weather.geometry.instanceCount);
  const {data,width} = a.shadowField.value.image;
  const at = (x,z)=>4*(Math.floor((z+72)*3.2)*width+Math.floor((x+80)*3.2));
  assert.ok(data[at(-32,19)]>220);
  assert.ok(data[at(16,18)]>220);
  let dawn = 0, later = 0;
  for (let i=0;i<data.length;i+=4) {
    dawn += data[i+1];
    later += data[i+2];
  }
  assert.ok(dawn>later && later>0);
  first.advance(30);
  assert.ok(a.sunrise.value>0 && a.sunrise.value<1);
  assert.equal(b.sunrise.value,0);
  assert.equal(b.buildup.value,0);
  first.advance(0);
  assert.equal(a.sunrise.value,0);
  let disposals = 0;
  for (const state of [a,b]) state.shadowField.value.addEventListener('dispose',()=>disposals++);
  first.release();
  assert.equal(disposals,1);
  next.release();
  assert.equal(disposals,2);
});

test('The loaded ridges leave open sky across both shoulders in the folded view',()=>{
  const config = {...defaults,mode:'duo'};
  const [upper] = createProjection().update({config,width:626,height:890,bufferWidth:1252,bufferHeight:1780});
  const {position,layerData} = scene.field.geometry.attributes;
  const scale = fitScale(config);
  const skyline = Array.from({length:10},()=>({height:Infinity}));
  const point = new Vector3();
  for (let i=0;i<position.count;i++) {
    point.fromBufferAttribute(position,i);
    point.y += layerData.getX(i);
    point.z += 26;
    point.multiplyScalar(scale).project(upper.camera);
    if (Math.abs(point.x)>=1 || Math.abs(point.z)>1) continue;
    const band = Math.floor(5*(1+point.x));
    const height = (1-point.y)*upper.height*.5;
    if (height<skyline[band].height) skyline[band] = {height,altitude:position.getY(i)};
  }
  for (const {height,altitude} of skyline) {
    assert.ok(height>250 && height<450,String(height));
    assert.ok(altitude>16,String(altitude));
  }
});

test('Snowfall has distinct near and distant layers with large foreground flakes within the original draw',()=>{
  const {origin,motion} = scene.weather.geometry.attributes;
  let near = 0, distant = 0, large = 0;
  for (let i=0;i<origin.count;i++) {
    if (motion.getX(i)!==0) continue;
    if (origin.getZ(i)<-36) distant++;
    if (origin.getZ(i)>14 && Math.abs(origin.getX(i))<38) {
      near++;
      if (motion.getY(i)>.15) large++;
    }
  }
  assert.ok(near>750 && distant>750 && large>175);
  assert.equal(scene.weather.geometry.instanceCount,3082);
});

test('Native snowfall reuses the valley and fixed seeds while each draw owns its instances',t=>{
  t.after(()=>scenerySource(undefined));
  const {directory,bytes,result} = bakeScenery(()=>landscape({}));
  const parts = ['field','branches','powder','origin','motion','flex','descent'];
  assert.ok(parts.reduce((sum,key)=>sum+directory['snow/'+key].size,0)<=4*1024*1024);
  installScenery(directory,(start,size)=>new Uint8Array(bytes.subarray(start,start+size)));
  const restored = landscape({});
  const draw = restored.weather.geometry;
  assert.ok(draw.isInstancedBufferGeometry);
  assert.equal(draw.instanceCount,result.weather.geometry.instanceCount);
  for (const key of ['origin','motion','flex','descent']) {
    assert.ok(draw.attributes[key].isInstancedBufferAttribute);
    assert.deepEqual(draw.attributes[key].array,result.weather.geometry.attributes[key].array);
  }
  draw.attributes.origin.setX(0,999);
  assert.deepEqual(landscape({}).weather.geometry.attributes.origin.array,result.weather.geometry.attributes.origin.array);
});
