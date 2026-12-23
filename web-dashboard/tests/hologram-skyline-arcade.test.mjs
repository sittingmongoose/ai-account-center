import test from 'node:test';
import assert from 'node:assert/strict';
import { Box3, DoubleSide, Group, Matrix4, Mesh, Ray, Raycaster, Triangle, Vector3 } from 'three';
import { exhibit } from './browser/optics/samples.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { defaults } from '../hologram/projection.js';

import { boulevard } from '../hologram/worlds/boulevard.js';
import { metro } from '../hologram/worlds/metro.js';
import { concourse } from '../hologram/worlds/skyline-arcade.js';
import { servicePeriod } from '../hologram/worlds/metro-clock.js';
import { district } from '../hologram/worlds/district.js';
import { scenerySource } from '../hologram/worlds/scenery.js';
import { pedestrians } from '../hologram/worlds/pedestrians.js';

const stations=[
  [130.851,new Vector3(17.143,228.392,138.96)],
  [126.02,new Vector3(15,247,182)],
];

function city(t,count=3){
  const chart=exhibit('skyline');
  chart.items.length=count;
  const view=foldedWorld(t,chart);
  const find=name=>view.scene.getObjectByName(name);
  const hall=find('West Hall platforms');
  const line=hall.parent;
  const towers=[];
  view.scene.traverse(node=>{if(node.userData.roofY)towers.push(node);});
  return {...view,chart,hall,line,towers,root:line.parent,find};
}

const side=72;
const span=3*side;
const levels=[1,3,5,8,12];

function survey({line,hall,towers,find,display,frame,root},angle,seat,yaw,clock=0){
  frame(seat,yaw,angle,6.2,seat,clock,clock>0);
  const at=z=>(display(new Vector3(0,0,z))[1]-.5)*defaults.heightMm;
  const step=52/(at(60)-at(8));
  const back=8+(8-at(8))*step,depth=52*step;
  const height=new Float64Array(span*span),owner=new Uint8Array(height.length);
  const road=1,station=2,tower=3,background=4;
  const point=new Vector3();
  function project(mesh,source){
    const {attributes,index,drawRange}=mesh.geometry;
    const faces=index.array,pos=attributes.position;
    const vertices=new Float64Array(3*pos.count);
    for(let i=0;i<pos.count;i++){
      point.fromBufferAttribute(pos,i).applyMatrix4(mesh.matrixWorld);
      const ratio=seat.y/(seat.y-point.y);
      vertices[3*i]=(seat.x+(point.x-seat.x)*ratio+34)*span/68-.5;
      vertices[3*i+1]=(seat.z+(point.z-seat.z)*ratio-back)*span/depth-.5;
      vertices[3*i+2]=point.y*ratio;
    }
    const end=Math.min(faces.length,drawRange.start+drawRange.count);
    for(let k=drawRange.start;k<end;k+=3){
      const tag=attributes.finish?.getW(faces[k]);
      if(source===station&&(tag===-8||tag===-9.5))continue;
      const a=faces[k]*3,b=faces[k+1]*3,c=faces[k+2]*3;
      const x=vertices[a],z=vertices[a+1],u=vertices[b],v=vertices[b+1],p=vertices[c],q=vertices[c+1];
      const x0=Math.max(0,Math.ceil(Math.min(x,u,p))),x1=Math.min(span-1,Math.max(x,u,p));
      const z0=Math.max(0,Math.ceil(Math.min(z,v,q))),z1=Math.min(span-1,Math.max(z,v,q));
      if(x1<x0||z1<z0)continue;
      const ex=u-x,ez=v-z,fx=p-x,fz=q-z;
      const area=ex*fz-ez*fx;
      if(Math.abs(area)<1e-10||(mesh.material.side!==DoubleSide&&area>0))continue;
      for(let j=z0;j<=z1;j++)for(let i=x0;i<=x1;i++){
        const s=((i-x)*fz-(j-z)*fx)/area,r=((j-z)*ex-(i-x)*ez)/area;
        if(s<0||r<0||s+r>1)continue;
        const projected=(1-s-r)*vertices[a+2]+s*vertices[b+2]+r*vertices[c+2];
        const y=seat.y*projected/(seat.y+projected);
        const offset=i+j*span;
        if(y>height[offset]){
          height[offset]=y;
          owner[offset]=source;
        }
      }
    }
  }
  project(find('Distant neighborhood'),background);
  for(const node of towers)project(node.children[0],tower);
  for(const key of ['Distant boulevard','Sunburst court'])project(find(key),road);
  for(const mesh of line.children)if(mesh.visible&&!mesh.material.transparent)project(mesh,mesh===hall?station:road);
  const count=()=>Array(9).fill(0);
  const above=levels.map(count),concourse=count(),blocked=count(),readings=count(),sample=[];
  for(let j=0;j<span;j++)for(let i=0;i<span;i++){
    const index=i+j*span,cell=Math.floor(i/side)+3*Math.floor(j/side);
    const y=height[index],source=owner[index];
    if(source===background)blocked[cell]++;
    if(source===tower)readings[cell]++;
    if(source!==station&&source!==road)continue;
    for(let k=0;k<levels.length;k++)if(y>levels[k])above[k][cell]++;
    if(source===station&&y>5)concourse[cell]++;
    if(y>0&&index%19===0){
      const x=(i+.5)*68/span-34,z=(j+.5)*52/span+8;
      const world=new Vector3(x,0,back+(j+.5)*depth/span).lerp(seat,y/seat.y);
      sample.push({x,z,world});
    }
  }
  const fixed=root.matrixWorld.clone();
  for(const dx of [-8,8,0]){
    const eye=seat.clone();
    eye.x+=dx;
    frame(eye,yaw,angle,6.2,seat,clock,clock>0);
    assert.ok(fixed.equals(root.matrixWorld));
    for(const p of sample){
      const [u,v]=display(p.world);
      const x=(u-.5)*defaults.widthMm;
      assert.ok(Math.abs((v-.5)*defaults.heightMm-p.z)<1e-8);
      if(dx<0)p.left=x;
      if(dx>0){
        const shift=x-p.left;
        assert.ok(Math.abs(-seat.y*shift/(16-shift)-p.world.y)<1e-8);
        assert.ok(Math.abs(x+p.left-2*p.x)<1e-8);
      }
      if(dx===0)assert.ok(Math.abs(x-p.x)<1e-8);
    }
  }
  const share=a=>a.map(n=>Math.round(1000*n/(side*side))/10);
  return {angle,yaw,clock,points:height.length,reprojected:sample.length,
    covered:Object.fromEntries(levels.map((level,k)=>[level,above[k].reduce((a,b)=>a+b)])),
    above:Object.fromEntries(levels.map((level,k)=>[level,share(above[k])])),
    hall:share(concourse),towers:share(readings),background:share(blocked)};
}

test('opaque street relief reaches all three rows at both seats without counting the reading towers or the backdrop',t=>{
  const view=city(t),results=[];
  for(const [angle,seat] of stations)for(const yaw of [0,28])for(const clock of [0,2.7,9]){
    const result=survey(view,angle,seat,yaw,clock);
    if(!clock)t.diagnostic(JSON.stringify(result));
    results.push(result);
  }
  for(const {angle,yaw,above} of results){
    for(let i=0;i<9;i+=3){
      assert.ok(above[5].slice(i,i+3).some(value=>value>=15),'No substantial street height over 5 mm at '+[angle,yaw,i/3,above[5]]);
    }
  }
});

function triangles(mesh){
  const {attributes:{position,finish},index}=mesh.geometry;
  const faces=[];
  for(let i=0;i<index.count;i+=3){
    const id=index.getX(i);
    const tri=new Triangle().setFromAttributeAndIndices(position,id,index.getX(i+1),index.getX(i+2));
    const points=[tri.a,tri.b,tri.c];
    faces.push({tri,points,tag:finish.getW(id),box:new Box3().setFromPoints(points)});
  }
  return faces;
}

test('two-bay mullions cross each interchange face on its centre line above and below the deck',t=>{
  const errors={straight:[],tapered:[]};
  concourse((points,tint,tag,uv)=>{
    const sill=points[0][1];
    if(points.length!==4||points[1][1]!==sill||!(sill===.48||sill===5.37+3.43))return;
    assert.deepEqual(uv.slice(0,2),[[0,0,1],[2,0,1]]);
    const [a,b,c,d]=points.map(p=>new Vector3(...p));
    const group=a.distanceTo(b)>d.distanceTo(c)?'tapered':'straight';
    const [u,,weight]=uv[2];
    const crossing=1/(1+u-weight);
    const joint=a.clone().lerp(c,crossing);
    const centre=a.lerp(b,.5).lerp(d.lerp(c,.5),crossing);
    errors[group].push(joint.distanceTo(centre));
  });
  for(const [name,values] of Object.entries(errors)){
    const worst=Math.max(...values);
    t.diagnostic(name+' walls: '+values.length+', maximum offset '+worst);
    assert.equal(values.length,7*4);
    assert.ok(worst<1e-6,name+' mullion bends by '+worst+' at the triangle split');
  }
});

test('every raised gallery ends in a lit glass front under a ribbed gable at both ends',()=>{
  const panes=[],gables=[];
  concourse((vertices,tint,glow,panels)=>{
    if(!panels)return;
    const [a,b,c]=vertices.map(p=>new Vector3(...p));
    const normal=b.clone().sub(a).cross(c.clone().sub(a)).normalize();
    const face={a,b,c:vertices.at(-1),normal,low:Math.min(...vertices.map(p=>p[1])),high:Math.max(...vertices.map(p=>p[1]))};
    if(glow===-6.5&&Math.abs(face.low-6.69)<1e-6)panes.push(face);
    if(glow===-7.5&&vertices.length===3&&Math.abs(face.high-9.34)<1e-6)gables.push(face);
  });
  const ends=[[-28.38,16.69,-1,0],[-12.06,16.69,1,0],[13.16,16.69,-1,0],[27.83,16.69,1,0],[-10.49,57.41,0,-1],[-10.49,67.9,0,1]];
  for(const [x,z,u,v] of ends)for(const faces of [panes,gables]){
    const front=faces.filter(({normal})=>normal.x*u+normal.z*v>1-1e-6&&Math.abs(normal.y)<1e-6)
      .filter(({a,b})=>Math.abs((a.x+b.x)/2-x)<1e-6&&Math.abs((a.z+b.z)/2-z)<1e-6);
    assert.equal(front.length,1,[x,z].join());
  }
  assert.equal(gables.length,ends.length);
});

test('each vault keeps the glass above its lining through the radial turns',t=>{
  const faces=triangles(city(t).hall);
  const panels=faces.filter(f=>f.tag===-6);
  const lining=faces.filter(f=>Math.abs(f.tag+5.5+.21)<1e-6);
  assert.ok(lining.length>=120,'Missing layered glass roofs');
  const ray=new Ray(new Vector3(),new Vector3(0,1,0)),hit=new Vector3();
  let samples=0;
  for(const {tri,points} of lining){
    assert.ok(tri.getNormal(hit).y<0);
    for(let i=0;i<3;i++){
      tri.getMidpoint(ray.origin);
      ray.origin.lerp(points[i],.47);
      const skin=panels.find(({tri})=>ray.intersectTriangle(tri.a,tri.b,tri.c,false,hit));
      assert.ok(skin,'Glass missing above '+ray.origin.toArray());
      assert.ok(Math.abs(hit.y-ray.origin.y-.21)<1e-4,'Uneven glazing at '+ray.origin.toArray());
      samples++;
    }
  }
  t.diagnostic(samples+' measured sections');
});

test('the stair landings support every foot of the raised pavilions',t=>{
  const faces=triangles(city(t).hall);
  const normal=new Vector3(),hit=new Vector3();
  const flats=faces.filter(({tri,box})=>box.max.y<1&&tri.getNormal(normal).y>.999);
  const ray=new Ray(new Vector3(),new Vector3(0,-1,0));
  const feet=new Set(),unsupported=new Set();
  for(const {box,points} of faces){
    if(box.min.y<.7||box.min.y>1||Math.abs(box.max.y-box.min.y-.49)>1e-5)continue;
    for(const p of points)if(p.y===box.min.y){
      const key=p.toArray().map(v=>v.toFixed(3)).join(',');
      feet.add(key);
      ray.origin.copy(p).y+=.02;
      if(!flats.some(({tri})=>ray.intersectTriangle(tri.a,tri.b,tri.c,true,hit)&&hit.distanceTo(p)<1e-5))unsupported.add(key);
    }
  }
  assert.ok(feet.size>100,'Missing supports over the stairs');
  assert.deepEqual([...unsupported],[]);
  t.diagnostic(feet.size+' foot corners on treads');
});

test('the flared capitals seat on the underside of a lit eave or a skyway deck',t=>{
  const corners=new Map(),faces=triangles(city(t).hall);
  const normal=new Vector3(),hit=new Vector3();
  const bottoms=faces.filter(f=>f.tri.getNormal(normal).y<-.999);
  for(const {tag,tri,points,box} of faces){
    if(tag!==-5.5||box.max.y<5||Math.abs(tri.getNormal(normal).y)<1e-5)continue;
    const height=box.max.y-box.min.y;
    if(Math.abs(height-.45)>1e-5&&Math.abs(height-.98)>1e-5)continue;
    for(const p of points)if(p.y===box.max.y)corners.set(p.toArray().join(','),p);
  }
  const exposed=[];
  for(const point of corners.values()){
    const seated=bottoms.some(({tri})=>tri.closestPointToPoint(point,hit).distanceToSquared(point)<1e-9);
    if(!seated)exposed.push(point.toArray());
  }
  assert.ok(corners.size>200,'Missing flared support caps');
  assert.deepEqual(exposed,[]);
  t.diagnostic(corners.size+' corners touching the underside of an eave or deck');
});

function transit(){
  const hooks=[];
  const kit={root:new Group(),phase:{time:{value:0},enabled:true},tick:f=>hooks.push(f),animate:f=>f(1)};
  metro(kit);
  const line=kit.root.children[0],hall=line.getObjectByName('West Hall platforms');
  const people=pedestrians(kit,true);
  const cars=line.children.slice(1,6);
  const frame=(t,live=true)=>{
    kit.phase.enabled=live;
    kit.phase.time.value=live?t:0;
    for(const f of hooks)f(kit.phase.time.value);
  };
  frame(0);
  return {line,hall,cars,frame,people};
}

test('the covered walks leave the boulevard, all seven umbrellas, the fountain and passing trains clear',t=>{
  const {hall,cars,frame,people}=transit();
  const obstacles=triangles(hall).map(f=>f.box);
  const railSide=obstacles.filter(({max,min})=>max.x>-43||min.z>18.03);
  const low=railSide.filter(box=>box.min.y<2.7);
  assert.ok(low.some(b=>b.min.x>0&&b.max.z>40),'Missing foreground supports');
  for(const {min,max} of low){
    assert.ok(max.x<=28||min.x>=35);
    assert.ok(min.z>=14.5||max.z<=7.5);
  }
  const road=new Group(),matrix=new Matrix4();
  const {cars:traffic}=boulevard({root:road,phase:{time:{value:0}},tick:f=>f(0),animate:f=>f(1)});
  const routes=new Set();
  let tallest=0;
  for(const name of ['Grand touring cars','Distant traffic']){
    const fleet=road.getObjectByName(name);
    for(const [i,car] of traffic.entries()){
      fleet.getMatrixAt(i,matrix);
      const path=new Box3().setFromBufferAttribute(fleet.geometry.attributes.position).applyMatrix4(matrix);
      tallest=Math.max(tallest,path.max.y);
      path.translate(new Vector3(car.x,0,car.z));
      path.expandByVector(new Vector3(car.dx?120:.2,.35,car.dz?84:.2));
      for(const box of obstacles)assert.ok(!path.intersectsBox(box),'Obstructed car '+i);
      routes.add(car.lane);
    }
  }
  assert.equal(routes.size,4);
  const center=new Vector3(1,0,36.5);
  const rim=new Raycaster(center,new Vector3());
  const probe=new Mesh(hall.geometry,hall.material);
  let gap=Infinity;
  for(let i=0;i<360;i++){
    const a=i*Math.PI/180;
    rim.ray.direction.set(Math.sin(a),0,Math.cos(a));
    rim.ray.origin.y=.12;
    const hit=rim.intersectObject(probe,false)[0];
    if(hit)gap=Math.min(gap,hit.distance-4.99);
  }
  assert.ok(gap>.4&&gap<1.5,'Clear paving beyond fountain '+gap);
  const trail=people.material.uniforms.trail.value;
  assert.equal(trail.length,7);
  let nearest=Infinity;
  const range=trail.map(()=>new Box3());
  for(let step=0;step<=1500;step++){
    frame(step/20,step>0);
    for(const [i,path] of trail.entries()){
      center.set(path.x,0,path.y);
      range[i].expandByPoint(center);
      for(const {min,max} of low){
        const dx=Math.max(0,min.x-center.x,center.x-max.x);
        if(dx>=nearest)continue;
        const dz=Math.max(0,min.z-center.z,center.z-max.z);
        nearest=Math.min(nearest,Math.hypot(dx,dz));
      }
    }
  }
  for(const box of range)assert.ok(box.max.x-box.min.x>39);
  assert.ok(nearest>1.28,'Umbrella clearance '+nearest);
  const bounds=cars.map(car=>{
    const box=new Box3().setFromBufferAttribute(car.geometry.attributes.position);
    box.expandByVector(new Vector3(.049,0,0));
    return box;
  });
  const moving=new Box3();
  let positions=0;
  for(let i=0;i<=540;i++){
    frame(i*servicePeriod/540,i!==0);
    for(const [j,car] of cars.entries())if(car.visible){
      moving.copy(bounds[j]).applyMatrix4(car.matrix);
      for(const box of railSide)if(moving.intersectsBox(box))assert.fail('Obstruction near carriage '+j+' at step '+i);
      positions++;
    }
  }
  assert.ok(positions>1000);
  t.diagnostic(JSON.stringify({positions,nearest,gap,tallest}));
});

test('actual roofs cut the rain, directional shadows reach past the eaves and the open roads stay dark',t=>{
  const view=city(t);
  const [angle,seat]=stations[0];
  view.frame(seat,0,angle,6.2,seat,0,false);
  const street=view.find('Rain garden').material.uniforms;
  const drops=view.find('Cloudburst').material.uniforms;
  assert.ok(street.shelter?.value?.isDataTexture,'Missing architectural cover');
  assert.equal(street.shelter,drops.shelter);
  assert.equal(street.rise.value,view.line.scale);
  const map=street.shelter.value;
  const {data,width,height}=map.image;
  const perimeter=[];
  const split=82*3;
  assert.equal(width,92*3);
  assert.equal(height,130*3);
  for(let i=0;i<width;i++)perimeter.push(i+width*split,i+width*(split-1));
  for(let i=0;i<width;i++)perimeter.push(i,i+width*(height-1));
  for(let j=1;j<height-1;j++)perimeter.push(j*width,j*width+width-1);
  for(const i of perimeter)assert.ok(data.subarray(i*4,i*4+4).every(v=>v===0),'Shelter spills past boundary texel '+i);
  const sampleLayer=(x,z,track)=>{
    const i=Math.floor((x+(track?80:56))*3),j=Math.floor((z+(track?26:12))*3);
    if(i<0||i>=width||j<0||j>=(track?height-split:split))return [0,0,0,0];
    const at=4*(i+width*(j+(track?split:0)));
    return [...data.subarray(at,at+4)];
  };
  const sample=(x,z)=>{
    const exposed=sampleLayer(x,z,true);
    return sampleLayer(x,z,false).map((n,i)=>Math.max(n,exposed[i]));
  };
  const empty=[0,0,0,0];
  for(const p of [[31.5,11],[-6,11],[1,36.5]])assert.deepEqual(sample(...p),empty);
  const [vault,shade,,pool]=sample(-7,18);
  assert.ok(vault>100&&shade>220&&pool>220);
  assert.ok(sample(-7,20)[3]<pool*.4);
  assert.ok(sample(-7,22)[0]<8);
  assert.ok(sample(-11,22.14)[2]>165);
  assert.equal(sample(-7,20)[2],0);
  const bridge=sample(-31.4,2);
  assert.ok(bridge[0]>64&&bridge[1]>200&&bridge[3]===0);
  assert.ok(sample(-32,0)[2]>190);
  assert.ok(sample(-12.4,66)[0]>100);
  assert.ok(sampleLayer(-11.29,65.04,false)[2]>200);
  assert.deepEqual(sampleLayer(-11.29,65.04,true),empty);
  assert.ok(sampleLayer(-68.94,15.634,true)[2]>150);
  assert.deepEqual(sampleLayer(-68.94,15.634,false),empty);
  const probe=new Mesh(view.hall.geometry,view.hall.material);
  const down=new Raycaster(new Vector3(-7,18,18),new Vector3(0,-1,0));
  const hits=down.intersectObject(probe,false);
  assert.ok(hits[0].point.y>6.5);
  down.ray.origin.set(1,18,11);
  assert.deepEqual(down.intersectObject(probe,false),[]);
  const before=data.slice();
  view.frame(seat,28,angle,6.2,seat,11,true);
  assert.deepEqual(data,before);
  let disposed=0;
  map.addEventListener('dispose',()=>disposed++);
  view.stage.dispose();
  assert.equal(disposed,1);
});

test('entry raises the shelter clear of the umbrellas and the full swaying tree crowns',t=>{
  const {stage,line,hall,find}=city(t);
  const [angle,seat]=stations[0];
  const config={...defaults,mode:'duo',tabletop:true,auto:true,seat,angle,stripMm:6.2,bendRadius:3.1*360/((180-angle)*Math.PI)};
  const commuters=find('Last train commuters'),crowns=find('Rain soaked crowns');
  const ray=new Raycaster(new Vector3(),new Vector3(0,-1,0));
  const probe=new Mesh(hall.geometry,hall.material);
  let samples=0;
  for(const progress of [.01,.1,.18,.24,.38,.65,.85,1]){
    stage.frame(config,seat,progress,9,true,16);
    for(const path of commuters.material.uniforms.trail.value){
      ray.ray.origin.set(path.x,17,path.y);
      const roof=ray.intersectObject(probe,false)[0];
      if(!roof)continue;
      const headroom=(roof.point.y-.21)*line.scale.y-2.7*commuters.scale.y;
      assert.ok(headroom>0,'Roof intersects commuters at entry '+progress);
      samples++;
    }
    assert.ok(samples>0,'No canopy over the commuter route');
    assert.ok(line.scale.y>=crowns.scale.y,'Roof rises through foliage at entry '+progress);
  }
  assert.ok(samples>=8);
  assert.equal(commuters.scale.y,1);
  const {basePoint,span,across,position}=crowns.geometry.attributes;
  const obstacles=triangles(hall).filter(f=>f.box.min.y<6.4);
  const point=new Vector3(),box=new Box3(),vertex=new Vector3();
  let highest=0;
  for(let i=0;i<basePoint.count;i++){
    const root=new Vector3().fromBufferAttribute(basePoint,i);
    const length=new Vector3().fromBufferAttribute(span,i);
    const width=new Vector3().fromBufferAttribute(across,i);
    const normal=new Vector3().crossVectors(length,width).normalize().multiplyScalar(length.length());
    box.makeEmpty();
    for(let j=0;j<position.count;j++){
      point.fromBufferAttribute(position,j);
      vertex.copy(root).addScaledVector(length,point.y).addScaledVector(width,point.x).addScaledVector(normal,point.z);
      box.expandByPoint(vertex);
    }
    box.expandByScalar(.1);
    highest=Math.max(highest,box.max.y);
    for(const f of obstacles)if(box.intersectsBox(f.box)&&box.intersectsTriangle(f.tri))assert.fail('Crown touches station at leaf '+i);
  }
  assert.ok(highest<6.4);
  t.diagnostic(JSON.stringify({samples,leaves:basePoint.count,highest}));
});

test('the station end stays seated and the other end follows the surrounding blocks on a reverse turn',t=>{
  const {hall}=transit();
  const kit={root:new Group(),phase:{time:{value:0}},animate(){},prepareView(){}};
  let blocks;
  scenerySource({collect(name,value){
    if(name==='district/2')blocks=new Float64Array(value.buffer,value.byteOffset,value.byteLength/8);
  }});
  try{district(kit);}finally{scenerySource();}
  const neighborhood=kit.root.getObjectByName('Distant neighborhood').geometry;
  const {geometry,material}=hall;
  const {finish}=geometry.attributes;
  const city=i=>finish.getW(i)<=-5.5&&finish.getW(i)>-10;
  const faces=[],joint=new Set();
  for(let i=0;i<geometry.index.count;i+=3){
    const ids=[0,1,2].map(n=>geometry.index.getX(i+n));
    if(!ids.some(city))continue;
    faces.push(ids);
    for(const id of ids)if(!city(id))joint.add(id);
  }
  assert.ok(joint.size>12,'Missing station collar');
  const point=new Vector3();
  assert.match(material.vertexShader,/city\s*\?\s*ward\(point\)\s*:\s*point/);
  const ray=new Ray(),hit=new Vector3();
  const intersects=(points,[a,b,c])=>{
    for(let k=0;k<3;k++){
      ray.origin.copy(points[k]);
      ray.direction.subVectors(points[(k+1)%3],ray.origin);
      if(!ray.intersectTriangle(a,b,c,false,hit))continue;
      if(hit.distanceToSquared(ray.origin)+1e-6<ray.direction.lengthSq())return true;
    }
    return false;
  };
  let checks=0;
  const scale=4;
  for(const angle of [0,28,90,120,150,180,195,215,230,245,260,270,300,330]){
    const x=Math.sin(angle*Math.PI/180),z=-Math.cos(angle*Math.PI/180);
    function transform(pos,id,apply=true){
      const p=new Vector3().fromBufferAttribute(pos,id);
      if(!apply)return p;
      const q=1/(1+.0134*Math.max(0,p.x*x+p.z*z-47));
      return p.set(47*x+(p.x-47*x)*q,p.y*q,47*z+(p.z-47*z)*q);
    }
    for(const id of joint){
      point.fromBufferAttribute(geometry.attributes.position,id);
      assert.ok(Math.abs(point.z-18.028)<1e-5);
    }
    const grid=new Map();
    function bins(box,visit){
      const {min,max}=box;
      for(let i=Math.floor(min.x/scale);i<=Math.floor(max.x/scale);i++)
        for(let j=Math.floor(min.z/scale);j<=Math.floor(max.z/scale);j++)visit(i+j*128);
    }
    const bounds=new Box3();
    for(const ids of faces){
      const local=ids.map(id=>transform(geometry.attributes.position,id,city(id)));
      const box=new Box3().setFromPoints(local);
      bounds.union(box);
      bins(box,key=>{
        if(!grid.has(key))grid.set(key,[]);
        grid.get(key).push({local,box});
      });
    }
    const tri=new Box3();
    for(let site=0;site<blocks.length;site+=9){
      const start=blocks[site+4],end=blocks[site+6];
      for(let i=start;i<end;i+=3){
        const other=[0,1,2].map(n=>transform(neighborhood.attributes.position,neighborhood.index.getX(i+n)));
        tri.setFromPoints(other);
        if(!bounds.intersectsBox(tri))continue;
        bins(tri,key=>{
          for(const {local,box} of grid.get(key)??[]){
            if(!box.intersectsBox(tri))continue;
            checks++;
            if(intersects(local,other)||intersects(other,local))assert.fail('District intersects walk at '+angle+' near '+hit.toArray());
          }
        });
      }
    }
  }
  assert.ok(checks>100);
  t.diagnostic(checks+' overlapping box pairs tested for triangle crossings');
});

test('inspection changes the traffic detail while keeping the station, shadow field and return picks',t=>{
  const {stage,frame,hall,find,size,display,chart}=city(t);
  const [angle,seat]=stations[0];
  const config={...defaults,mode:'duo',tabletop:true,auto:true,seat,angle,stripMm:6.2,bendRadius:3.1*360/((180-angle)*Math.PI)};
  frame(seat,28,angle,6.2,seat,0,false);
  const shade=find('Rain garden').material.uniforms.shelter?.value;
  assert.ok(shade,'Missing cover before inspection');
  const text=find('Skyline reading').children.find(n=>n.userData.text===chart.items[0].text);
  const locate=()=>{
    const [x,y]=display(text.getWorldPosition(new Vector3()));
    return stage.pick(x*size.width,y*size.height)?.id;
  };
  assert.equal(locate(),chart.items[0].id);
  for(const inspect of [true,false]){
    stage.inspected=inspect;
    stage.frame(config,seat,1,9,true,16,{angle:28*Math.PI/180,inspect});
    assert.equal(stage.inspected,Number(inspect));
    assert.equal(find('Boulevard').layers.isEnabled(0),inspect);
    assert.equal(find('Distant boulevard').layers.isEnabled(0),!inspect);
    assert.ok(hall.visible&&hall.parent.visible);
    assert.equal(find('Rain garden').material.uniforms.shelter.value,shade);
    assert.equal(find('Cloudburst').material.uniforms.shelter.value,shade);
    if(inspect)assert.equal(stage.pick(size.width/2,size.height/2),null);
  }
  frame(seat,28,angle,6.2,seat,9,true);
  assert.equal(locate(),chart.items[0].id);
});
