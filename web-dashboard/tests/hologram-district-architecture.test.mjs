import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { district } from '../hologram/worlds/district.js';
import { finish } from '../hologram/worlds/district-architecture.js';
import { locationView } from '../hologram/inspection.js';
import { createProjection } from '../hologram/projection.js';

function precinct() {
  const root=new THREE.Group(), phase={time:{value:0}};
  const shared=new Map(['asphalt','grain','metropolitan'].map(name=>[name,new THREE.Texture()]));
  const textures={acquire:name=>shared.get(name)};
  let prepare;
  district({root,phase,textures,prepareView:fn=>prepare=fn,animate:()=>{}});
  const inspection=locationView({root,phase,kind:'skyline'});
  const points=[];
  for (const x of [-37.2,36.9]) for (const y of [0,42]) for (const z of [12,40]) {
    points.push(new THREE.Vector3(x,y,z));
  }
  const [{camera}]=createProjection().update({
    width:769,height:1014,bufferWidth:769,bufferHeight:1014,config:{mode:'flat'},
    framing:{kind:'skyline',points,top:156,bottom:801,inspection,detail:1},
  });
  function aim(angle,detail) {
    root.rotation.y=angle;
    root.scale.setScalar(1);
    inspection.place(detail,false);
    const eye=root.worldToLocal(camera.position.clone());
    prepare(eye);
    return eye;
  }
  const [walls,spill]=root.children;
  return {aim,walls,spill,shared};
}

test('The portrait inspection sees both dining rooms, recessed entrance and its projecting canopy',()=>{
  const {aim,walls}=precinct();
  const eye=aim(0,1);
  const architecture=new THREE.Mesh(walls.geometry,walls.material);
  const {finish:surface}=walls.geometry.attributes;
  function through(x,y,z,expected) {
    const direction=new THREE.Vector3(x,y,z).sub(eye).normalize();
    const [hit]=new THREE.Raycaster(eye,direction).intersectObject(architecture);
    assert.ok(hit);
    assert.equal(surface.getX(hit.face.a),finish[expected],expected);
    return hit;
  }
  const door=through(38.42,.884,2.201,'door');
  const sign=through(38,2.677,2.621,'fanlight');
  assert.ok(sign.point.clone().sub(door.point).dot(door.face.normal)>.5);
  const left=through(37.47,1.32,-1.62,'lobby');
  const right=through(41.16,1.6,2.739,'lobby');
  assert.ok(Math.abs(left.face.normal.dot(right.face.normal))<.001);
  for (const hit of [door,left,right]) {
    assert.equal(surface.getW(hit.face.a)%4,1);
    assert.ok(hit.uv.x>0 && hit.uv.x<Math.floor(surface.getW(hit.face.a)/4));
  }
  through(37.45,2.3,-1.28,'canvas');
  through(37.45,2.09,-1.28,'valance');
  through(37.33,.22,.48,'planter');
  through(37.33,.46,.48,'hedge');
  through(37.3,2.13,1.349,'lantern');
});

test('Shop windows share the plaza maps and every light pool matches its four storefronts',()=>{
  const {walls,spill,shared}=precinct();
  const maps=Object.values(walls.material.uniforms).map(u=>u.value).filter(t=>t.isTexture);
  assert.deepEqual(new Set(maps),new Set(shared.values()));
  const {position,finish:surface,uv}=walls.geometry.attributes;
  const shops=[];
  for (let i=0;i<position.count;i++) {
    if (surface.getX(i)!==finish.lobby || uv.getX(i)!==0 || uv.getY(i)!==0) continue;
    const a=new THREE.Vector3().fromBufferAttribute(position,i);
    const b=new THREE.Vector3().fromBufferAttribute(position,i+1);
    const bays=uv.getX(i+1);
    assert.equal(Math.floor(surface.getW(i)/4),bays);
    assert.ok(bays>=2);
    shops.push({middle:a.lerp(b,.5),tenant:surface.getW(i)%4});
  }
  assert.equal(shops.length,58*4);
  assert.deepEqual(new Set(shops.map(s=>s.tenant)),new Set([0,1,2,3]));
  const lights=spill.geometry.attributes;
  let count=0;
  for (let i=0;i<lights.position.count;i+=4) {
    if (lights.finish.getX(i)!==0) continue;
    const hw=lights.finish.getY(i), hd=lights.finish.getZ(i);
    const x=lights.position.getX(i)+hw+2.5, z=lights.position.getZ(i)-hd-2.5;
    const packed=lights.finish.getW(i);
    const sides=[[hw,0],[0,-hd],[-hw,0],[0,hd]];
    for (const [side,[dx,dz]] of sides.entries()) {
      const mid=new THREE.Vector3(x+dx,0,z+dz);
      const shop=shops.find(s=>s.middle.distanceTo(mid)<.001);
      assert.ok(shop);
      assert.equal(shop.tenant,(packed>>(2*side))&3);
    }
    count++;
  }
  assert.equal(count,58);
});

test('The street detail stays out of overview and fits both passes throughout zoom and orbit',t=>{
  const {aim,walls,spill}=precinct();
  const {index,attributes,drawRange}=walls.geometry;
  const visible=kind=>index.array.subarray(0,drawRange.count).some(i=>attributes.finish.getX(i)===kind);
  aim(0,0);
  assert.ok(!visible(finish.canvas) && !visible(finish.hedge));
  aim(0,1);
  assert.ok(visible(finish.canvas) && visible(finish.hedge));
  assert.ok(visible(finish.tank) && visible(finish.copper));
  let peak=0,overview=0;
  for (let step=0;step<=20;step++) {
    for (let degree=0;degree<360;degree++) {
      aim(degree*Math.PI/180,step/20);
      const triangles=(drawRange.count*2+spill.geometry.drawRange.count)/3;
      peak=Math.max(peak,triangles);
      if (!step) overview=Math.max(overview,triangles);
    }
  }
  assert.ok(peak<32000);
  assert.ok(overview<26000);
  t.diagnostic(`Including reflections, overview peaks at ${overview} triangles and all views at ${peak}`);
});

test('Rear roofs have opposing pitches and a lower central skyline behind the readings',()=>{
  const {walls}=precinct();
  const {index,attributes:{position,uv,finish:surface}}=walls.geometry;
  const heights=[0,0,0], slopes=new Set();
  for (let i=0;i<index.count;i+=3) {
    const ids=[index.getX(i),index.getX(i+1),index.getX(i+2)];
    if (surface.getX(ids[0])!==finish.roof || position.getZ(ids[0])>-68) continue;
    const [a,b,c]=ids.map(j=>new THREE.Vector3().fromBufferAttribute(position,j));
    const normal=b.sub(a).cross(c.sub(a)).normalize();
    assert.ok(normal.y>0);
    slopes.add(Math.sign(normal.x));
    const [p,q,r]=ids.map(j=>new THREE.Vector2().fromBufferAttribute(uv,j));
    assert.ok(Math.abs(q.sub(p).cross(r.sub(p)))>0);
    const section=Math.abs(a.x)<11 ? 1 : a.x<0 ? 0 : 2;
    heights[section]=Math.max(heights[section],a.y);
  }
  assert.deepEqual(slopes,new Set([-1,0,1]));
  assert.ok(Math.min(heights[0],heights[2])>heights[1]+5);
});

test('The two curves of recessed lights stay on the pavement as the visible city blocks change',()=>{
  const {aim,spill,shared}=precinct();
  assert.equal(spill.material.uniforms.grain.value,shared.get('grain'));
  const {index,attributes:{position,finish:surface},drawRange}=spill.geometry;
  for (const detail of [0,1]) for (const angle of [0,1,2,3,4,5]) {
    aim(angle,detail);
    const lamps=new Set();
    for (let i=0;i<drawRange.count;i++) {
      const j=index.getX(i);
      if (surface.getX(j)!==-1) continue;
      const x=surface.getY(j), z=surface.getZ(j);
      assert.ok(position.getZ(j)>14.1 && position.getX(j)<28.4);
      assert.ok(position.getY(j)>0 && position.getY(j)<.05);
      lamps.add([x,z].join());
    }
    assert.equal(lamps.size,8);
    for (const lamp of lamps) {
      const [x,z]=lamp.split(',').map(Number);
      assert.ok(lamps.has([-x,z].join()));
    }
  }
});
