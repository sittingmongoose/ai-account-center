import assert from 'node:assert/strict';
import test from 'node:test';
import { Mesh, Raycaster, Triangle, Vector3, Vector4 } from 'three';
import { exhibit } from './browser/optics/samples.js';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { tractorPose, turnout } from '../hologram/worlds/farm-ground.js';
import { farmOccluderBoxes } from '../hologram/worlds/farm-buildings.js';
import { groundHeight, farmBench, farmBenchBounds, farmBenchSolid, terrainGeometry, wagonRoad } from '../hologram/worlds/farm-relief.js';
import { tire } from '../hologram/worlds/farm-mesh.js';
import { pumpLag, pumpX, pumpZ, wheatForce } from '../hologram/worlds/farm-wind.js';
import { pumpMotion } from '../hologram/worlds/farm-windpump.js';

const seat={x:17.143,y:228.392,z:138.96};
const opening=130.851;
const smooth=(x,a,b)=>{
  const k=Math.min(1,Math.max(0,(x-a)/(b-a)));
  return k*k*(3-2*k);
};

function mounted(t,mode='duo',style='cinematic',count=5){
  const chart=exhibit('columns');
  chart.items=chart.items.slice(0,count);
  const stage=foldedWorld(t,chart,0,style,{mode});
  stage.frame(seat,0,opening);
  const get=name=>stage.scene.getObjectByName(name);
  return {...stage,land:get('Prairie and wagon road'),crop:get('Winter wheat'),harvest:get('Harvest and twin ruts'),farm:get('Wind damage')};
}

test('every terrain triangle faces up and the sampler hits the same piecewise planar surface',t=>{
  const {land,crop}=mounted(t);
  const {attributes:{position},index}=land.geometry;
  const triangle=new Triangle(), normal=new Vector3(), point=new Vector3();
  assert.equal(index.count/3,3200);
  for(let i=0;i<index.count;i+=3){
    triangle.setFromAttributeAndIndices(position,index.getX(i),index.getX(i+1),index.getX(i+2));
    assert.ok(triangle.getNormal(normal).y>0);
    triangle.getMidpoint(point);
    assert.ok(Math.abs(point.y-groundHeight(point.x,point.z))<.00001);
  }
  const {rootSeed,furrow}=crop.geometry.attributes;
  assert.equal(furrow.count,rootSeed.count);
  let worst=-Infinity;
  for(let i=0;i<rootSeed.count;i++){
    const x=rootSeed.getX(i), z=rootSeed.getZ(i), s=rootSeed.getW(i);
    const y=rootSeed.getY(i), width=.64*(.557+.257*(s*77%1)+.167*smooth(z,12,39));
    assert.ok(Math.abs(y+.072-groundHeight(x,z))<.00005);
    for(let j=0;j<48;j++){
      const a=j*Math.PI/24, skew=.83*Math.sin(s*79);
      const u=width*(Math.cos(a)-skew*Math.sin(a)), v=width*(Math.sin(a)+skew*Math.cos(a));
      const base=y+u*furrow.getX(i)+v*furrow.getY(i)-furrow.getW(i);
      worst=Math.max(worst,base-groundHeight(x+u,z+v));
    }
  }
  t.diagnostic(rootSeed.count+' clumps, highest root edge above soil '+worst.toFixed(4));
  assert.ok(worst<=0);
});

test('the bank from the silo pad to the farm supports planted slopes around the tractor turnout',t=>{
  const ground=terrainGeometry(), {position}=ground.attributes;
  const tri=new Triangle(), up=new Vector3(), center=new Vector3();
  let faces=0, grade=0;
  for(let i=0;i<ground.index.count;i+=3){
    tri.setFromAttributeAndIndices(position,...ground.index.array.subarray(i,i+3));
    tri.getMidpoint(center);
    if(center.x<18 || center.x>36 || center.z< -17 || center.z>22)continue;
    const normal=tri.getNormal(up);
    grade=Math.max(grade,Math.hypot(normal.x,normal.z)/normal.y);
    faces++;
  }
  ground.dispose();
  t.diagnostic(faces+' farm faces, steepest grade '+grade.toFixed(4));
  assert.ok(faces>0);
  assert.ok(grade<=1.24,'uncultivable farm slope '+grade);
});

test('wheat takes root along both sides of the farm approach without crossing the turnout',t=>{
  const {crop}=mounted(t);
  const {rootSeed,furrow}=crop.geometry.attributes;
  const c=Math.cos(tractorPose.yaw), s=Math.sin(tractorPose.yaw);
  let back=0, front=0, low=Infinity, high=-Infinity;
  for(let i=0;i<rootSeed.count;i++){
    const x=rootSeed.getX(i), z=rootSeed.getZ(i);
    const u=x-tractorPose.x, v=z-tractorPose.z;
    const reach=Math.max(0,Math.abs(c*u-s*v)-turnout.halfLength);
    assert.ok(Math.hypot(reach,s*u+c*v)>turnout.radius);
    const grade=Math.hypot(furrow.getX(i),furrow.getY(i));
    if(x<22.42 || x>=farmBenchBounds.cornerX || z< -5.92 || z>farmBenchBounds.maxZ || grade<.64)continue;
    const y=groundHeight(x,z);
    low=Math.min(low,y);
    high=Math.max(high,y);
    if(z>3)front++;
    else back++;
  }
  t.diagnostic(back+' roadside and '+front+' turnout clumps on the bank');
  assert.ok(back>0 && front>0 && low<farmBench*.2 && high>farmBench*.8);
});

test('storm occlusion reaches the loft and house ridge but leaves the air beyond the gable open',()=>{
  const boxes=farmOccluderBoxes();
  const inside=(x,y,z)=>boxes.some(b=>x>=b.minX && x<=b.maxX && y>=b.minY && y<=b.maxY && z>=b.minZ && z<=b.maxZ);
  assert.ok(inside(31,5.6,-10));
  assert.ok(inside(37.35,5,-10.71));
  assert.ok(!inside(28,5.6,-10));
  assert.ok(!inside(31,6.3,-10));
  const {back,side}=farmBenchSolid();
  assert.ok(boxes.length<=3 && back.length+side.length<=5);
});

test('both tractor tracks descend the wagon road without crossing the cliff by the yard',()=>{
  let slope=0;
  for(let i=1;i<=132;i++){
    const z=i*.25,x=wagonRoad(z),last=wagonRoad(z-.25);
    const left=groundHeight(x-1.29,z), right=groundHeight(x+1.29,z);
    assert.ok(Math.abs(left-right)<.32);
    if(z<=11)assert.ok(Math.abs(left-farmBench)+Math.abs(right-farmBench)<.001);
    for(const offset of [-1.29,0,1.29]){
      const rise=groundHeight(x+offset,z)-groundHeight(last+offset,z-.25);
      slope=Math.max(slope,Math.abs(rise)/Math.hypot(x-last,.25));
    }
  }
  assert.ok(slope<.5);
});

test('the raised twin ruts taper below the soil at both ends and all the way along their edges',t=>{
  const {harvest}=mounted(t);
  const {position,sheaf}=harvest.geometry.attributes;
  const track=[];
  for(let i=0;i<position.count;i++)if(sheaf.getW(i)===3)track.push(new Vector3().fromBufferAttribute(position,i));
  const side=11;
  assert.equal(track.length,side*48);
  const sample=new Vector3();
  function buried(a,b){
    for(let j=0;j<=32;j++){
      sample.lerpVectors(track[a],track[b],j/32);
      assert.ok(sample.y<groundHeight(sample.x,sample.z));
    }
  }
  for(let i=0;i<track.length;i+=side){
    if(i===0||i===track.length-side){
      for(let k=1;k<side;k++)buried(i+k-1,i+k);
    }
    if(i>0)for(const k of [0,side-1])buried(i+k-side,i+k);
    if(i<5*side||i>41*side)continue;
    for(const k of [1,5,9]){
      const {x,y,z}=track[i+k];
      assert.ok(y>groundHeight(x,z)+.12);
    }
    for(const k of [3,7]){
      const {x,y,z}=track[i+k];
      assert.ok(y<groundHeight(x,z));
    }
  }
});

test('tractor tires, barn, posts and rigid hay rolls meet solid earth under the storm budget',t=>{
  const {land,harvest,farm}=mounted(t,'duo','mechanical');
  const {position,motion,surface}=farm.geometry.attributes;
  const tires=new Set();
  let contacts=0;
  for(let i=0;i<position.count;i++){
    const x=position.getX(i),y=position.getY(i),z=position.getZ(i);
    if(y>.05||motion.getW(i)>0)continue;
    assert.ok(Math.abs(groundHeight(x,z)-farmBench)<.0001);
    if(surface.getW(i)===tire.relief)tires.add(Math.sign(x-28.96)+'/'+Math.sign(z-7.27));
    contacts++;
  }
  assert.equal(tires.size,4);
  assert.ok(contacts>100);
  const {position:straw,sheaf}=harvest.geometry.attributes;
  const first=new Vector3(),last=new Vector3();
  let rolls=0,feet=0,low=Infinity;
  for(let i=0;i<straw.count;i++){
    const kind=sheaf.getW(i);
    const x=straw.getX(i),y=straw.getY(i),z=straw.getZ(i);
    if(kind===5 && sheaf.getX(i)===0){
      const burial=groundHeight(x,z)-y;
      assert.ok(burial>.05 && burial<.3);
      feet++;
    }
    if(kind===1)low=Math.min(low,y-groundHeight(x,z));
    if(kind!==2||sheaf.getY(i)||sheaf.getZ(i))continue;
    const center=new Vector3(x,y,z);
    if(sheaf.getX(i)<0)first.copy(center);
    else{
      last.copy(center);
      assert.ok(low>=-.12 && low<=0,'bale bottom '+low);
      const radius=last.distanceTo(first)/2.18;
      const arc=new Vector3();
      for(let j=i+1;j<=i+13;j++){
        arc.fromBufferAttribute(straw,j);
        assert.ok(Math.abs(center.distanceTo(arc)-.88*radius)<.00001);
      }
      low=Infinity;
      rolls++;
    }
  }
  assert.equal(rolls,8);
  assert.equal(feet,8*4);
  const triangle=new Triangle();
  const index=harvest.geometry.index;
  for(let i=0;i<index.count;i+=3){
    triangle.setFromAttributeAndIndices(straw,index.getX(i),index.getX(i+1),index.getX(i+2));
    assert.ok(triangle.getArea()>0);
  }
  let triangles=0,draws=0;
  land.parent.traverse(node=>{
    if(!node.isMesh)return;
    const g=node.geometry;
    triangles+=(g.index?.count??g.attributes.position.count)/3*(g.instanceCount??1);
    draws++;
  });
  t.diagnostic(contacts+' static contacts, '+draws+' meshes, '+triangles+' triangles');
  assert.ok(draws<=30 && triangles<80000);
});

test('the terrain and harvest clear the lowest gauge marks and signs on both displays',t=>{
  const ray=new Raycaster(),start=new Vector3(),eye=new Vector3();
  let checks=0;
  for(const count of [1,2,3,4,5])for(const mode of ['duo','flat']){
    const {scene,frame,land,harvest}=mounted(t,mode,'cinematic',count);
    const obstacles=[land,harvest].map(mesh=>new Mesh(mesh.geometry,mesh.material));
    const bins=scene.getObjectsByProperty('name','Galvanized bin');
    assert.equal(bins.length,count);
    for(const bin of bins)for(let i=0;i<96;i++){
      const a=i*Math.PI/48;
      const x=bin.parent.position.x+4.62*Math.cos(a);
      const z=bin.parent.position.z+4.62*Math.sin(a);
      assert.ok(Math.abs(groundHeight(x,z)-bin.parent.position.y)<.0001);
    }
    for(const eyePose of [seat,{x:0,y:260,z:350},{x:0,y:150,z:680},{x:-115,y:150,z:680},{x:115,y:150,z:680}]){
      for(const yaw of [-28,0,28]){
        frame(eyePose,yaw,opening);
        for(const bin of bins){
          const part=bin.parent;
          const hint=[count,mode,eyePose.x,eyePose.z,yaw,part.position.x].join('/');
          eye.copy(bin.material.uniforms.eye.value).multiply(bin.scale).add(part.position);
          for(const mark of [1,21.8])for(const x of [-1.1,0,1.1]){
            start.set(x,mark*bin.scale.y,Math.sqrt(4.3**2-x*x)).add(part.position);
            ray.set(start,eye.clone().sub(start).normalize());
            ray.far=eye.distanceTo(start);
            const hit=ray.intersectObjects(obstacles,false)[0];
            assert.ok(!hit,hint+' at '+mark+' behind '+hit?.point.toArray());
            checks++;
          }
          const sign=part.getObjectByName('Enamel nameplate');
          start.copy(sign.getWorldPosition(new Vector3()));
          land.parent.worldToLocal(start);
          ray.set(start,eye.clone().sub(start).normalize());
          ray.far=eye.distanceTo(start);
          assert.equal(ray.intersectObjects(obstacles,false).length,0,hint);
          checks++;
        }
      }
    }
  }
  assert.equal(checks,3150);
  t.diagnostic(checks+' lines of sight');
});

test('the actual local wheat force drives the damped wheel at the pump',()=>{
  const step=.00025;
  let maxError=0;
  for(let i=1;i<=1792;i++){
    const t=i/8, omega=pumpMotion(t).omega;
    const acceleration=(pumpMotion(t+step).omega-pumpMotion(t-step).omega)/(2*step);
    const drive=omega+pumpLag*acceleration;
    const error=Math.abs(wheatForce(t,pumpX,pumpZ)-(.58+.205*(drive-2)));
    maxError=Math.max(maxError,error);
  }
  assert.ok(maxError<1e-6,'maximum forcing error '+maxError);
});

test('rolling gusts move from the near grain to the barn and lift dust behind the wheel response',t=>{
  const {scene,frame}=mounted(t);
  const storm=scene.getObjectByName('Supercell').material.uniforms;
  for(const time of [0,1.5,3.3,5.15,6.5,9.7,14,25]){
    frame(seat,0,opening,0,seat,time,true);
    const gust=wheatForce(storm.seconds.value-.22,25,-30);
    assert.ok(Math.abs(storm.dustLift.value-(.78+.54*smooth(gust,.26,1.17)))<.00001);
  }
  assert.ok(wheatForce(1.5,7,13)>wheatForce(1.5,32,-10)+.5);
  assert.ok(wheatForce(3.5,32,-10)>wheatForce(3.5,7,13)+.4);
  assert.ok(pumpMotion(6.5).omega>pumpMotion(3.5).omega+.7);
  assert.ok(wheatForce(6.5,25,-30)>wheatForce(3.5,25,-30)+.35);
  frame(seat,0,opening,0,seat,46,false);
  assert.equal(storm.seconds.value,0);
  for(const name of ['Winter wheat','Harvest and twin ruts','Farm windpump','Windpump shadow','Wind damage'])
    assert.equal(scene.getObjectByName(name).material.uniforms.seconds.value,0);
});

test('the gust spectrum keeps moving without a shared fast cycle across five-second windows',t=>{
  const {crop}=mounted(t);
  const roots=crop.geometry.attributes.rootSeed;
  const n=648, waves=Array.from({length:7},(_,j)=>Array.from({length:n},(_,i)=>{
    const phase=2*Math.PI*i*(j+3)/n;
    return [Math.cos(phase),Math.sin(phase)];
  }));
  for(const start of [0,7,13.6]){
    const peaks=waves.map(()=>0);
    let sites=0,deviation=0;
    for(let i=0;i<roots.count;i+=11){
      const sample=Array.from({length:n},(_,k)=>wheatForce(start+k/120,roots.getX(i),roots.getZ(i)));
      const mean=sample.reduce((sum,value)=>sum+value,0)/n;
      const power=sample.reduce((sum,value)=>sum+(value-mean)**2,0);
      deviation+=Math.sqrt(power/n);
      for(const [j,wave] of waves.entries()){
        let re=0,im=0;
        for(let k=0;k<n;k++){
          re+=sample[k]*wave[k][0];
          im+=sample[k]*wave[k][1];
        }
        if(2*(re*re+im*im)>.35*n*power)peaks[j]++;
      }
      sites++;
    }
    t.diagnostic(start+'s, '+sites+' roots, 0.556 Hz dominated '+peaks[0]+', mean deviation '+(deviation/sites).toFixed(3));
    assert.ok(deviation/sites>.15);
    assert.ok(Math.max(...peaks)<.08*sites);
    assert.ok(peaks[0]<.025*sites);
  }
});

const bend=(180-opening)*Math.PI/360;
const panelStart=8+3.1*(Math.tan(bend)/bend-1);
function paneCoverage(scene,upper,withBins) {
  const a=(opening-90)*Math.PI/180;
  const normal = upper ? new Vector3(0,Math.sin(a),Math.cos(a)) : new Vector3(0,1,0);
  const tangent = upper ? new Vector3(0,Math.cos(a),-Math.sin(a)) : new Vector3(0,0,1);
  const eyeDistance = normal.dot(seat), base = tangent.dot(seat);
  const columns=135, rows=105, depth=new Float64Array(rows*columns);
  const field = scene.getObjectByName('Prairie and wagon road');
  const {ridgePlane,recession} = field.material.uniforms;
  function sample(mesh){
    const {attributes:{position,surface},index}=mesh.geometry;
    const points=Array.from({length:position.count},(_,i)=>{
      const p=new Vector4(position.getX(i),position.getY(i),position.getZ(i),1);
      if(mesh===field) {
        const {x,y,z}=ridgePlane.value;
        p.addScaledVector(recession.value,Math.max(0,x*p.x+y*p.z+z));
      }
      p.applyMatrix4(mesh.matrixWorld).divideScalar(p.w);
      const ratio=eyeDistance/(eyeDistance-normal.dot(p));
      return [(seat.x+(p.x-seat.x)*ratio+34)*columns/68-.5,(base+(tangent.dot(p)-base)*ratio-panelStart)*rows/52-.5,ratio];
    });
    for(let i=0;i<index.count;i+=3){
      if(surface?.getX(index.getX(i))===6) continue;
      const [x,y,r]=points[index.getX(i)], [bx,by,b]=points[index.getX(i+1)], [cx,cy,c]=points[index.getX(i+2)];
      const den=(bx-x)*(cy-y)-(by-y)*(cx-x);
      if(Math.abs(den)<1e-8) continue;
      for(let j=Math.max(0,Math.ceil(Math.min(y,by,cy)));j<=Math.min(rows-1,Math.max(y,by,cy));j++) {
        for(let k=Math.max(0,Math.ceil(Math.min(x,bx,cx)));k<=Math.min(columns-1,Math.max(x,bx,cx));k++) {
          const u=((k-x)*(cy-y)-(j-y)*(cx-x))/den, v=((j-y)*(bx-x)-(k-x)*(by-y))/den;
          if(u<0||v<0||u+v>1) continue;
          const d=j*columns+k;
          depth[d]=Math.max(depth[d],r+(b-r)*u+(c-r)*v);
        }
      }
    }
  }
  sample(field);
  if(withBins) for(const bin of scene.getObjectsByProperty('name','Galvanized bin')) sample(bin);
  const regions=Array.from({length:9},()=>[]);
  for(let i=0;i<depth.length;i++)if(depth[i])regions[Math.floor(i/columns/(rows/3))*3+Math.floor(i%columns/(columns/3))].push(eyeDistance*(1-1/depth[i]));
  const values=regions.flat().sort((a,b)=>a-b);
  const above=(points,mm)=>points.filter(h=>h>mm).length/points.length;
  return {
    hits:values.length, median:values[Math.floor(values.length/2)],
    raised:above(values,2), high:above(values,5), peaks:above(values,8),
    regions:regions.map(cell=>above(cell,5)),
  };
}

test('mounted soil and steel project above the lower pane while the far soil stays behind the upper pane',t=>{
  const {scene,frame}=mounted(t);
  for(const yaw of [0,28]){
    frame(seat,yaw,opening);
    const soil=paneCoverage(scene,false,false);
    const field=paneCoverage(scene,false,true);
    const wall=paneCoverage(scene,true,true);
    const percent=ratio=>(100*ratio).toFixed(1);
    t.diagnostic(yaw+' degrees, lower median '+field.median.toFixed(2)+' mm, above 2/5/8 mm '+
      [field.raised,field.high,field.peaks].map(percent).join('/')+'%, cells '+field.regions.map(percent).join('/')+
      '%, soil alone above 5 mm '+percent(soil.high)+'%, upper '+wall.hits+' hits, median '+wall.median.toFixed(2)+' mm');
    assert.equal(soil.hits,135*105);
    assert.ok(soil.raised>.65 && soil.high>.36);
    assert.ok(field.raised>.76 && field.high>.46 && field.peaks>.09);
    assert.ok(field.regions.filter(f=>f>=.25).length>=6);
    assert.ok(field.regions.slice(6).every(f=>f>.38));
    assert.ok(wall.hits>3000 && wall.median< -9 && wall.high===0);
  }
});

test('the uncut western hills keep their crop cover from the exposed crest to the silo pad',t=>{
  const {land}=mounted(t);
  const {attributes:{position},index}=land.geometry;
  const face=new Triangle(), center=new Vector3(), up=new Vector3();
  let sloped=0, steepest=1, ridge=0, count=0;
  for(let i=0;i<index.count;i+=3){
    face.setFromAttributeAndIndices(position,index.getX(i),index.getX(i+1),index.getX(i+2));
    face.getMidpoint(center);
    if(center.x>=0)continue;
    const cosine=face.getNormal(up).y;
    if(cosine<.87)sloped++;
    steepest=Math.min(cosine,steepest);
    if(center.x>=-60 && center.z>=-24 && center.z<=11)ridge=Math.max(ridge,center.y);
    count++;
  }
  t.diagnostic(count+' plots on the west side, steepest up component '+steepest.toFixed(4)+', crest '+ridge.toFixed(3));
  assert.ok(ridge>9);
  assert.equal(sloped,0,sloped+' faces light up as exposed clay instead of standing wheat');
});
