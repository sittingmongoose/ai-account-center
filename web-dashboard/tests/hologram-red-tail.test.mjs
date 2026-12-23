import { architecture } from '../hologram/worlds/architecture.js';
import { flock, installFlightNormals } from '../hologram/worlds/canyon-swifts.js';
import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { redTail } from '../hologram/worlds/red-tail.js';

const {smoothstep}=THREE.MathUtils;
const {sin, cos, hypot}=Math;

function hawk(t) {
  const root=new THREE.Group(), phase={enabled:true};
  let frame;
  const cast=redTail(architecture,{root,phase,tick(f){frame=f;}});
  const bird=root.getObjectByName('Red-tailed hawk');
  t.after(()=>{
    bird.geometry.dispose();
    bird.material.dispose();
  });
  return {bird,frame,phase,shadow:cast.value};
}

function posedWing(bird,p) {
  const {stroke:{value:s},trim:{value:t},rudder:{value:r}}=bird.material.uniforms;
  const x=Math.abs(p.x), side=Math.sign(p.x);
  function turn(a,b,angle,u,v) {
    const h=p[a]-u, k=p[b]-v;
    p[a]=u+h*cos(angle)-k*sin(angle);
    p[b]=v+h*sin(angle)+k*cos(angle);
  }
  turn('y','z',s.z*smoothstep(x,1.15,4.78),.05,-.34);
  turn('x','z',s.w*side*smoothstep(x,2.37,3.44),2.46*side,-.44);
  turn('x','y',side*(s.y*smoothstep(x,2.1,2.92)+t.w*smoothstep(x,2.41,4.98)),2.48*side,.09);
  turn('x','y',(s.x*side+r.w)*smoothstep(x,.28,.84),.32*side,.05);
  return p;
}

function primaries(bird) {
  const {position,plumage}=bird.geometry.attributes;
  const result=[];
  for(let i=0;i<position.count;i++) {
    if(plumage.getX(i)!==6 || plumage.getZ(i)!==1 || plumage.getW(i)!==16) continue;
    result.push(new THREE.Vector3().fromBufferAttribute(position,i));
  }
  return result.sort((a,b)=>b.x-a.x);
}

test('the hawk has two continuous wing roots, individual primaries, a fan and no stray triangles',t=>{
  const {bird}=hawk(t);
  const {attributes:{position,normal,plumage},index}=bird.geometry;
  const vanes=new Set(),fan=new Set(),sides=new Set();
  const point=i=>new THREE.Vector3().fromBufferAttribute(position,i);
  for(let i=0;i<position.count;i++) {
    const axis=new THREE.Vector3().fromBufferAttribute(normal,i);
    assert.ok(Math.abs(axis.length()-1)<.0001);
    const part=plumage.getX(i);
    const side=Math.sign(position.getX(i));
    if (part===6||part===7) (part===6?vanes:fan).add(side+'-'+plumage.getW(i));
    if (part===5 && Math.abs(position.getX(i))<.22) sides.add(side);
  }
  assert.equal(vanes.size,40);
  assert.equal(fan.size,12);
  assert.equal(sides.size,2);
  assert.equal(primaries(bird).length,2);
  assert.ok(index.count/3<2000);
  for(let i=0;i<index.count;i+=3) {
    const a=index.getX(i),b=index.getX(i+1),c=index.getX(i+2);
    assert.equal(plumage.getX(a),plumage.getX(b));
    assert.equal(plumage.getX(a),plumage.getX(c));
    assert.ok(point(b).sub(point(a)).cross(point(c).sub(point(a))).length()>1e-7);
  }
});

test('flight repeats at the same pose, held scenic time parks the bird and the cast together',t=>{
  const {bird,frame,phase,shadow}=hawk(t);
  const versions=Object.values(bird.geometry.attributes).map(a=>a.version);
  function state(time) {
    frame(time);
    return [bird.position,bird.quaternion,...Object.values(bird.material.uniforms).map(s=>s.value),...shadow]
      .flatMap(v=>v.toArray());
  }
  const first=state(0), raised=state(19.44);
  assert.deepEqual(state(66),first);
  assert.notDeepEqual(first,raised);
  assert.deepEqual(state(19.44),raised);
  phase.enabled=false;
  assert.deepEqual(state(19.44),first);
  phase.enabled=true;
  assert.deepEqual(state(19.44),raised);
  const before=state(66-1/120),after=state(1/120);
  for(let i=0;i<before.length;i++)assert.ok(Math.abs(before[i]-2*first[i]+after[i])<.015);
  assert.deepEqual(Object.values(bird.geometry.attributes).map(a=>a.version),versions);
});

test('both distal shadow anchors follow the winding, lifting and sweeping primaries',t=>{
  const {bird,frame,shadow}=hawk(t);
  const tips=primaries(bird);
  const p=new THREE.Vector3(),a=new THREE.Vector3();
  let up=-Infinity,down=Infinity;
  for(let i=0;i<66*30;i++){
    frame(i/30);
    bird.updateMatrix();
    for(let j=0;j<2;j++) {
      posedWing(bird,p.copy(tips[j]));
      up=Math.max(up,p.y);
      down=Math.min(down,p.y);
      p.applyMatrix4(bird.matrix);
      a.copy(shadow[2+2*j]);
      assert.ok(a.distanceTo(p)<.00001);
      assert.ok(p.y>11);
    }
  }
  assert.ok(up>3 && down<-2);
});

function canyon(t) {
  const items=Array.from({length:9},(_,at)=>({at,row:0,id:String(at),label:'Dec '+(at+1),value:100,state:'measured'}));
  const world=foldedWorld(t,{id:'daily',kind:'stack',items,max:100});
  const bird=world.scene.getObjectByName('Red-tailed hawk');
  return {...world,bird};
}

test('the low pass at the tight fold clears the swinging basket even during a wingbeat',t=>{
  const {scene,frame,bird}=canyon(t);
  const balloon=scene.getObjectByName('Sunrise balloon');
  const {position}=bird.geometry.attributes;
  const wicker=balloon.geometry.attributes.position;
  const point=new THREE.Vector3(),toBalloon=new THREE.Matrix4();
  const seat={x:0,y:100,z:290};
  let bottom=0;
  for(let i=0;i<wicker.count;i++){
    const r=hypot(wicker.getX(i),wicker.getZ(i));
    bottom=Math.min(bottom,wicker.getY(i)-r*hypot(.133,.078));
  }
  for(const yaw of [-21,-18,-16,-10]) {
    for(let i=0;i<=100;i++){
      frame(seat,yaw,108.7,6,seat,47.5+i*.025);
      assert.ok(balloon.visible);
      toBalloon.copy(balloon.matrixWorld).invert().multiply(bird.matrixWorld);
      for(let j=0;j<position.count;j++) {
        if (bird.geometry.attributes.plumage.getX(j)!==6) continue;
        point.fromBufferAttribute(position,j);
        posedWing(bird,point).applyMatrix4(toBalloon);
        assert.ok(point.y<bottom-1);
      }
    }
  }
});

test('the seated flight stays clear of the rim and the front glide reveals the mesas below both wings',t=>{
  const {scene,bird,frame,display}=canyon(t);
  const stones=scene.getObjectsByProperty('name','Navajo sandstone');
  assert.equal(stones.length,9);
  const seat={x:15.64,y:247.1,z:180.62};
  const eye=new THREE.Vector3().copy(seat), ray=new THREE.Raycaster();
  const floor=scene.getObjectByName('Painted dunes');
  const ends=primaries(bird);
  const p=new THREE.Vector3(),q=new THREE.Vector3();
  let span=0;
  for(let i=0;i<330;i++){
    const time=i*.2;
    frame(seat,0,126.02,0,seat,time);
    bird.getWorldPosition(p);
    const [x,y]=display(p);
    assert.ok(x>.07 && x<.93 && y>.2 && y<.82);
    assert.ok(p.distanceTo(q.copy(floor.material.uniforms.overflight.value[0]).applyMatrix4(floor.matrixWorld))<.00001);
    if(time>11)continue;
    const wings=ends.map(tip=>{
      posedWing(bird,q.copy(tip)).applyMatrix4(bird.matrixWorld);
      ray.set(eye,p.subVectors(q,eye).normalize());
      ray.far=q.distanceTo(eye);
      assert.equal(ray.intersectObjects(stones).length,0);
      return display(q);
    });
    span=Math.max(span,hypot(...wings[0].map((u,i)=>(u-wings[1][i])*[626,890][i])));
  }
  assert.ok(span>46);
});


test('the front glide clears both rows of daily captions at the mounted and lower seats',t=>{
  const items=Array.from({length:21},(_,i)=>({
    at:i%7,col:i%7,row:Math.floor(i/7),id:String(i),label:'Day '+(i%7+1),value:30,state:'measured',stackTotal:'$90.00',
  }));
  const {scene,frame,display,size}=foldedWorld(t,{id:'daily',kind:'stack',items,max:90},10);
  const bird=scene.getObjectByName('Red-tailed hawk');
  const labels=scene.getObjectsByProperty('name','Survey label');
  assert.equal(labels.length,7);
  const tips=primaries(bird);
  const point=new THREE.Vector3();
  for (const [x,y,z,opening] of [[23.55,246.71,180.18,124.98],[0,200,320,134.06],[0,180,240,110],[0,100,290,108.7]]){
    const seat={x,y,z};
    for (const side of [-29,0,29]) for(let i=0;i<=48;i++){
      frame({...seat,x:x+side},0,opening,0,seat,i*.25);
      let bottom=0;
      for(const label of labels){
        const {position}=label.geometry.attributes;
        for(let j=0;j<position.count;j++){
          point.fromBufferAttribute(position,j).applyMatrix4(label.matrixWorld);
          bottom=Math.max(bottom,display(point)[1]);
        }
      }
      for (const tip of tips){
        posedWing(bird,point.copy(tip)).applyMatrix4(bird.matrixWorld);
        const [u,v]=display(point);
        assert.ok(u>0 && u<1 && v>bottom && v*size.height<size.bottom,`eye ${x+side}/${y}/${z} at ${i*.25}s, ${v} over ${bottom}`);
      }
    }
  }
});

test('the hawk clears the drifting basket and its rigging as the balloon and bird go out of phase',t=>{
  const {scene,bird,frame}=canyon(t);
  const {position,plumage}=bird.geometry.attributes;
  const balloon=scene.getObjectByName('Sunrise balloon');
  const point=new THREE.Vector3(), m=new THREE.Matrix4();
  for(const [y,z,angle,yaw,center] of [
    [100,290,108.7,0,241.5],[100,290,108.7,-18,49],[80,250,136.78,-22,842.44],
    [100,360,136.78,-22,842.44],[100,360,131,-21,841.46],[100,360,123,-19.5,2225.48],
    [110,260,136.78,-26,1834.16],[100,360,136.78,-19,2226.65],
  ]){
    const seat={x:0,y,z};
    for(let i=-20;i<=20;i++){
      const time=center+i*.05;
      frame(seat,yaw,angle,6,seat,time);
      assert.ok(balloon.visible);
      m.copy(balloon.matrixWorld).invert().multiply(bird.matrixWorld);
      const swingX=.133*sin(.89*time), swingZ=.078*sin(.73*.89*time+1.4);
      for(let j=0;j<position.count;j++){
        point.fromBufferAttribute(position,j);
        const kind=plumage.getX(j);
        if(kind===5 || kind===6) posedWing(bird,point);
        point.applyMatrix4(m);
        const d=Math.max(0,Math.min(3.72,-point.y-5.86));
        assert.ok(point.y< -6 || hypot(point.x,point.z)>5.18);
        assert.ok(point.y< -9.81 || hypot(point.x-d*swingX,point.z-d*swingZ)>1.36);
      }
    }
  }
});

test('the same wing shadow reaches the sunlit sand, cliff face and loose stone',t=>{
  const {scene,bird,frame}=canyon(t);
  const seat={x:15.64,y:247.1,z:180.62};
  const floor=scene.getObjectByName('Painted dunes'), wall=scene.getObjectByName('Painted cliffs');
  const stone=scene.getObjectsByProperty('name','Alluvial talus');
  assert.equal(stone.length,2);
  frame(seat,48,126.02,0,seat,18.9);
  for(const mesh of [floor,wall,...stone]){
    const uniform=mesh.material.uniforms.overflight;
    assert.equal(uniform,floor.material.uniforms.overflight);
    assert.ok(bird.position.distanceTo(uniform.value[0])<1e-5);
    assert.match(mesh.material.fragmentShader,/hawkShade\(receiver\)/);
  }
});

test('all seven swifts turn with lit bodies, split tails and folding wings on the same geometry as their shadows',t=>{
  const {scene,frame}=canyon(t);
  const seat={x:0,y:255,z:193};
  const pose=time=>frame(seat,0,126.02,0,seat,time);
  pose(0);
  const birds=scene.getObjectByName('Soaring swifts'), cast=scene.getObjectByName('Swift shadows');
  assert.equal(birds.geometry,cast.geometry);
  assert.equal(birds.material.isShaderMaterial,true);
  const {position,normal,quill}=birds.geometry.attributes;
  const stride=position.count/7;
  const start=position.array.slice();
  const reference=new THREE.BufferGeometry();
  reference.setIndex(birds.geometry.index).setAttribute('position',position);
  const p=new THREE.Vector3(), n=new THREE.Vector3();
  const lo=Array(7).fill(Infinity), hi=Array(7).fill(-Infinity);
  for(let step=0;step<185;step++){
    pose(6.28+step/50);
    if(step%11===0){
      reference.computeVertexNormals();
      assert.deepEqual(normal.array,reference.attributes.normal.array);
    }
    for(let i=0;i<7;i++){
      let head=0,wing=0,tail=0;
      const spans=[],fork=[];
      for(let j=i*stride;j<(i+1)*stride;j++){
        n.fromBufferAttribute(normal,j);
        assert.ok(Math.abs(n.length()-1)<1e-4);
        p.fromBufferAttribute(position,j);
        assert.ok(p.y>11 && p.z< -15);
        const part=quill.getW(j);
        if(part===0)head++;
        if(part===1){
          wing++;
          if(Math.abs(quill.getY(j))>1.51) spans.push(p.clone());
        }
        if(part===2){
          tail++;
          if(quill.getX(j)<-.82)fork.push(p.clone());
        }
      }
      assert.ok(head>=18 && wing>=18 && tail>=6);
      assert.equal(fork.length,2);
      assert.ok(fork[0].distanceTo(fork[1])>.3);
      assert.equal(spans.length,2);
      const width=spans[0].distanceTo(spans[1]);
      lo[i]=Math.min(lo[i],width);
      hi[i]=Math.max(hi[i],width);
    }
  }
  for(let i=0;i<7;i++) assert.ok(hi[i]>3 && lo[i]<hi[i]-.012);
  pose(0);
  assert.deepEqual(position.array,start);
});

test('the reindexed sand below the flight covers the original flat rectangle once, with every perimeter edge joined',t=>{
  const {scene}=canyon(t);
  const {index,attributes:{position,normal}}=scene.getObjectByName('Painted dunes').geometry;
  const center=34*81+40,edges=new Map();
  const a=new THREE.Vector3(),b=new THREE.Vector3(),c=new THREE.Vector3();
  let area=0;
  for(let k=0;k<index.count;k+=3){
    const tri=[index.getX(k),index.getX(k+1),index.getX(k+2)];
    for(let j=0;j<3;j++){
      const x=tri[j],y=tri[(j+1)%3];
      const key=Math.min(x,y)*position.count+Math.max(x,y);
      edges.set(key,(edges.get(key)||0)+1);
    }
    if(!tri.includes(center)) continue;
    for(const i of tri){
      assert.ok(Math.abs(position.getY(i)+.027)<1e-6);
      assert.equal(normal.getY(i),1);
    }
    a.fromBufferAttribute(position,tri[0]);
    b.fromBufferAttribute(position,tri[1]).sub(a);
    c.fromBufferAttribute(position,tri[2]).sub(a);
    const cross=b.cross(c);
    assert.ok(cross.y>0);
    area+=cross.y/2;
  }
  const width=position.getX(34*81+61)-position.getX(34*81+19);
  const length=position.getZ(40*81+40)-position.getZ(28*81+40);
  assert.ok(Math.abs(area-width*length)<1e-5);
  for(let i=0;i<index.count;i+=3){
    const tri=[index.getX(i),index.getX(i+1),index.getX(i+2)];
    if(!tri.includes(center)) continue;
    for(let j=0;j<3;j++) {
      const x=tri[j],y=tri[(j+1)%3];
      assert.equal(edges.get(Math.min(x,y)*position.count+Math.max(x,y)),2);
    }
  }
});

test('camera parallax leaves the basket avoidance and its shadow at their world positions',t=>{
  const {scene,bird,frame}=canyon(t);
  const seat={x:0,y:100,z:360};
  const shade=scene.getObjectByName('Painted cliffs').material.uniforms.overflight;
  const worldPose=x=>{
    frame(seat,-21,131,6,{x,y:100,z:360},841.46);
    assert.ok(bird.position.distanceTo(shade.value[0])<1e-6);
    return [...bird.matrix.elements,...shade.value.flatMap(v=>v.toArray())];
  };
  const state=worldPose(0);
  for(const x of [-80,80,0]) assert.deepEqual(worldPose(x),state);
  const rig=hawk(t);
  rig.frame(841.46);
  assert.ok(bird.position.y<rig.bird.position.y-.4);
});

test('the seven swifts have room to bank through both ends of their flight',()=>{
  const root=new THREE.Group();
  let pose;
  flock(architecture,{root,tick:fn=>{pose=fn;}});
  const {position,quill}=root.getObjectByName('Soaring swifts').geometry.attributes;
  const shadow=root.getObjectByName('Swift shadows').matrix;
  const width=position.count/7;
  const flockBounds=Array.from({length:7},()=>new THREE.Sphere());
  const p=new THREE.Vector3();
  function clearance(t){
    pose(t);
    for(const [i,bounds] of flockBounds.entries()){
      let count=0;
      bounds.center.set(0,0,0);
      for(let j=i*width;j<(i+1)*width;j++){
        if(quill.getW(j)!==0)continue;
        count++;
        bounds.center.add(p.fromBufferAttribute(position,j));
      }
      bounds.center.divideScalar(count);
      bounds.radius=0;
      for(let j=i*width;j<(i+1)*width;j++){
        p.fromBufferAttribute(position,j);
        bounds.radius=Math.max(bounds.radius,p.distanceTo(bounds.center));
        p.applyMatrix4(shadow);
        assert.ok(p.z>-14 && p.z<5.8 && Math.abs(p.x)<36);
      }
      for(let j=0;j<i;j++) assert.ok(!bounds.intersectsSphere(flockBounds[j]),'crowded turn at '+t);
    }
  }
  clearance(7.083);
  clearance(7.40);
  for(let i=0;i<5400;i++)clearance(i/60);
});

test('both swift meshes share the native normals and recover on a declined frame',async t=>{
  const root=new THREE.Group();
  let tick, expected, calls=0;
  const prior=globalThis.__aacNormals;
  t.after(()=>{
    installFlightNormals(undefined);
    if(prior===undefined) delete globalThis.__aacNormals;
    else globalThis.__aacNormals=prior;
  });
  flock(THREE,{root,tick:fn=>{tick=fn;}});
  const bird=root.getObjectByName('Soaring swifts').geometry;
  const {normal,position}=bird.attributes;
  assert.equal(bird,root.getObjectByName('Swift shadows').geometry);
  const reference=new THREE.BufferGeometry().setIndex(bird.index).setAttribute('position',position);
  globalThis.__aacNormals=(points,indices,out)=>{
    assert.equal(points,position.array);
    assert.equal(indices,bird.index.array);
    assert.ok(indices.length>0 && indices.every(v=>v<points.length/3));
    assert.equal(out,normal.array);
    reference.computeVertexNormals();
    expected=reference.attributes.normal.array;
    if(++calls===2){
      out.fill(NaN);
      return false;
    }
    out.set(expected);
    return true;
  };
  await import('../../ios-app/Renderer/shadows.js?swifts');
  for(const time of [0,7.083,7.4,241.5]){
    const version=normal.version;
    tick(time);
    assert.equal(normal.version,version+1);
    assert.deepEqual(normal.array,expected);
  }
  assert.equal(calls,4);
});

test('the folded renderer receives one whole flock and a declined pose is recomputed before lighting',async t=>{
  const saved=globalThis.__aacPose;
  t.after(()=>{
    installFlightNormals(undefined);
    if(saved===undefined)delete globalThis.__aacPose;
    else globalThis.__aacPose=saved;
  });
  let tick;
  const root=new THREE.Group();
  flock(THREE,{root,tick:update=>{tick=update;}});
  const visible=root.getObjectByName('Soaring swifts').geometry;
  const cast=root.getObjectByName('Swift shadows').geometry;
  assert.equal(cast,visible);
  const {position,normal}=visible.attributes;
  const clocks=[0,7.083,7.4,241.5,1200,0];
  const expected=clocks.map(time=>{
    tick(time);
    return [position.array.slice(),normal.array.slice()];
  });
  const calls=[];
  globalThis.__aacPose=(points,poses,stride,out)=>{
    assert.ok(points instanceof Float64Array);
    assert.ok(poses instanceof Float64Array);
    assert.equal(stride,19);
    assert.equal(poses.length,stride*7);
    assert.equal(points.length*3*7,position.count*4*3);
    assert.equal(out,position.array);
    const i=calls.length;
    calls.push(poses.slice());
    if(i%2){
      out.fill(NaN);
      return false;
    }
    out.set(expected[i][0]);
    return true;
  };
  await import('../../ios-app/Renderer/shadows.js?articulation');
  for(const [i,time] of clocks.entries()){
    const version=position.version;
    tick(time);
    assert.equal(calls.length,i+1);
    assert.equal(position.version,version+1);
    assert.deepEqual(position.array,expected[i][0]);
    assert.deepEqual(normal.array,expected[i][1]);
  }
  assert.deepEqual(calls.at(-1),calls[0]);
  assert.notDeepEqual(calls[2],calls[1]);
});
