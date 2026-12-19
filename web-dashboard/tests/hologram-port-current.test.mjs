import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { anchorage, freighter } from '../hologram/worlds/port-feeder.js';
import { heave, plates, surge } from '../hologram/worlds/port-current.js';
import { banks, shipyard } from '../hologram/worlds/port-yard.js';
import { metalwork } from '../hologram/worlds/cargo.js';
import { surface } from '../hologram/worlds/port-light.js';

test('Only the observation wheel and road traffic move at the wharf, with supported ends and upright cabins',t=>{
  const kit={root:new THREE.Group(),phase:{time:{value:0}},style:'cinematic',prepareView(){},release:fn=>t.after(fn)};
  shipyard(kit,metalwork(kit));
  const yard=kit.root.getObjectByName('Pasir Panjang terminal');
  const kinds=yard.geometry.attributes.section;
  const shape=new THREE.Box3(new THREE.Vector3(-.5,-.5,-.5),new THREE.Vector3(.5,.5,.5));
  const matrix=new THREE.Matrix4();
  const bounds=new THREE.Box3();
  const deck=new THREE.Box3();
  const ends=[],traffic=new Set();
  let cabins=0,stays=0;
  for(let i=0;i<yard.count;i++) {
    const kind=kinds.getX(i);
    yard.getMatrixAt(i,matrix);
    bounds.copy(shape).applyMatrix4(matrix);
    const [,y,z]=matrix.elements.slice(12,15);
    if(kind===50 || kind===51) {
      assert.ok(bounds.max.x< -99 && Math.abs(z)<20);
      if(kind===51){
        assert.ok(Math.abs(Math.hypot(y-23-kinds.getY(i),z)-19.36)<.00001);
        assert.equal(matrix.elements[6],0);
        cabins++;
      } else stays++;
    }
    if(kind===52) deck.union(bounds);
    if(kind===53) {
      assert.ok(bounds.min.x>99 && bounds.max.x<107);
      assert.ok(Math.abs(z-kinds.getY(i))<2.1);
      traffic.add(kinds.getY(i));
    }
    if(bounds.max.y>14 && bounds.min.y<11 && bounds.min.x>97 && Math.abs(z)>56) ends.push(bounds.clone());
  }
  assert.equal(cabins,60);
  assert.equal(stays,120);
  assert.equal(traffic.size,10);
  assert.ok(deck.min.z< -62 && deck.max.z>62);
  for(const side of [-1,1]) {
    const overlap=ends.filter(end=>end.min.z*side>0 && deck.intersectsBox(end));
    assert.equal(overlap.length,2);
    assert.ok(overlap.some(e=>e.max.x<103) && overlap.some(e=>e.min.x>103));
  }
});

test('Warehouse walls, pitched roofs, lamps and roof vents remain attached as the quay widens',t=>{
  const views=[];
  const kit={root:new THREE.Group(),phase:{time:{value:0}},style:'cinematic',prepareView:fn=>views.push(fn),release:fn=>t.after(fn)};
  const batch=metalwork(kit);
  shipyard(kit,batch);
  const yard=kit.root.getObjectByName('Pasir Panjang terminal');
  const initial=yard.instanceMatrix.array.slice();
  let count=0;
  for(const x of [-250,0,250]){
    views.forEach(fn=>fn(new THREE.Vector3(x,80,0)));
    if(x) assert.ok(batch.setback.x>25);
    for(let k=12;k<initial.length;k+=16){
      const at=initial[k];
      if(Math.abs(at)<74 || Math.abs(initial[k+2]+17)>.01) continue;
      assert.ok(Math.abs(yard.instanceMatrix.array[k]-at-Math.sign(at)*batch.setback.x)<1e-4);
      count++;
    }
  }
  assert.ok(count>=36);
});

test('Both sides of every immersed freighter plate meet the wake contour after yaw and setback',t=>{
  const views = [];
  const kit = {
    root:new THREE.Group(), phase:{time:{value:0}}, style:'cinematic',
    prepareView:fn=>views.push(fn), release:fn=>t.after(fn),
  };
  const batch = metalwork(kit);
  shipyard(kit,batch);
  const yard = kit.root.getObjectByName('Pasir Panjang terminal');
  t.after(()=>{
    yard.geometry.dispose();
    yard.material.dispose();
    yard.dispose();
  });
  const section = yard.geometry.attributes.section;
  const part = new THREE.Matrix4(), point = new THREE.Vector3();
  for(const eye of [new THREE.Vector3(0,126,89),new THREE.Vector3(-110,80,-125)]){
    views.forEach(fn=>fn(eye));
    kit.root.updateMatrixWorld(true);
    const counts = [0,0];
    for(let index=0;index<yard.count;index++) {
      if(section.getX(index)!==surface.horizon) continue;
      yard.getMatrixAt(index,part);
      if(part.elements[13]>=0) continue;
      const vessel = part.elements[12]<-10?1:0;
      counts[vessel]++;
      const [cx,cz,yaw,scale] = anchorage[vessel];
      const c = Math.cos(yaw), s = Math.sin(yaw);
      part.premultiply(yard.matrixWorld);
      for(const side of [-1,1]) for(let i=0;i<=8;i++){
        const width = THREE.MathUtils.lerp(section.getY(index),section.getZ(index),i/8);
        point.set(i/8-.5,0,side*width*.5).applyMatrix4(part);
        const dx = point.x-cx, dz = point.z+batch.setback.y-cz;
        const a = (dx*c-dz*s)/scale, b = Math.abs(dx*s+dz*c)/scale;
        const gap = Math.max(...plates.map(([nx,ny,k])=>a*nx+b*ny+k));
        assert.ok(Math.abs(gap)<1e-5,'waterline gap '+gap);
      }
    }
    assert.deepEqual(counts,[6,6]);
  }
});

test('The full range of tidal travel clears the banks, open sun channel and working quay',()=>{
  const reach = surge[0]+surge[1], lift = heave[0]+heave[1];
  const part = new THREE.Object3D();
  const cube = new THREE.Box3(new THREE.Vector3(-.5,-.5,-.5),new THREE.Vector3(.5,.5,.5));
  for(const ship of anchorage) {
    const [,,yaw,scale,tanker] = ship;
    freighter((x,y,z,w,h,d,paint,roll,angle,pitch)=>{
      part.position.set(x,y,z);
      part.rotation.set(pitch,angle,roll);
      part.scale.set(w,h,d);
      part.updateMatrix();
      const swept = cube.clone().applyMatrix4(part.matrix).expandByVector(new THREE.Vector3(
        reach*Math.abs(Math.cos(yaw)),lift,reach*Math.abs(Math.sin(yaw)),
      ).multiplyScalar(scale));
      assert.ok(swept.max.z<-77 && swept.min.z>-129);
      assert.ok(tanker?swept.max.x<-16:swept.min.x>-8);
      for(const [edge,front,back] of banks) {
        if(swept.max.z<back || swept.min.z>front) continue;
        assert.ok(edge>0?swept.max.x<edge:swept.min.x>edge);
      }
      if(y<0) {
        assert.ok(y+h/2>lift*scale);
        assert.ok(y-h/2< -lift*scale);
      }
    },...ship);
  }
});
