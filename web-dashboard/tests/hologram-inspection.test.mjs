import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { defaults } from '../hologram/projection.js';
import { createWorld } from '../hologram/stage.js';
import { exhibit } from './browser/optics/samples.js';
import { cabinX, cabinZ } from '../hologram/worlds/snow-clearing.js';
import { surface } from '../hologram/worlds/port-light.js';
import { hornPeriod } from '../hologram/worlds/tug-clock.js';

function inspect(t,kind,mode,chart=exhibit(kind)) {
  const size={width:626,height:890,bufferWidth:1878,bufferHeight:2670,top:0,bottom:890};
  let scene,passes;
  const stage=createWorld({
    textures:{acquire:()=>null,dispose(){}},
    label:(_,w,h)=>new THREE.Mesh(new THREE.PlaneGeometry(w,h)),
    init(root){scene=root;},measure:()=>size,begin(_,panels){passes=panels;},
    reflect(){},draw(){},present(){},dispose(){},
  });
  t.after(()=>stage.dispose());
  if(mode) {
    chart.heatView=mode;
    size.top=104;
    size.bottom=765;
  }
  stage.resize();
  stage.set(chart,chart.items[3].id,'cinematic',true,'entry');
  const seat={x:0,y:314,z:223};
  const config={...defaults,mode:'duo',tabletop:true,auto:true,seat,angle:134.06,bendRadius:3.1/THREE.MathUtils.degToRad((180-134.06)/2)};
  function frame(angle,time,x=0,on=true,dt=500) {
    assert.ok(stage.frame(config,{...seat,x},1,time,true,dt,{angle,inspect:on}));
    assert.equal(passes.length,2);
    return passes.map(pass=>pass.camera);
  }
  return {scene,frame,config,size};
}

function near(a,b) {
  assert.ok(Math.abs(a-b)<1e-6,`${a} expected ${b}`);
}

for(const [kind,name,pitch] of [['beams','Harbor tug',.42],['ribbon','Chalet',.51]]) {
  test(`${name} close-up keeps the seated eye, curved hinge and scale together as both panels incline`,t=>{
    const {scene,frame,config}=inspect(t,kind);
    const item=scene.getObjectByName(name);
    const eye=config.seat;
    const [start,floor]=frame(0,2,0,false);
    const gap=start.rotation.x-floor.rotation.x;
    const perspective=[start.projectionMatrix.clone(),floor.projectionMatrix.clone()];
    const initial=item.matrixWorld.clone();
    let last=Math.atan2(eye.y,eye.z);
    for(let i=0;i<90;i++) {
      const cameras=frame(0,2,0,true,16);
      for(const [j,camera] of cameras.entries()) {
        near(camera.position.distanceTo(cameras[0].position),0);
        near(camera.position.length(),Math.hypot(eye.y,eye.z));
        assert.ok(camera.projectionMatrix.equals(perspective[j]));
      }
      const [a,b]=cameras;
      near(a.rotation.x-b.rotation.x,gap);
      const elevation=Math.atan2(b.position.y,b.position.z);
      assert.ok(elevation<=last+1e-8 && last-elevation<.02);
      last=elevation;
    }
    near(last,pitch);
    const center=item.matrixWorld.clone();
    const scale=item.getWorldScale(new THREE.Vector3()).x;
    for(const x of [-90,90]) {
      const [a,b]=frame(0,2,x);
      near(a.position.x,x);
      near(b.position.x,x);
      near(Math.atan2(b.position.y,b.position.z),pitch);
      assert.ok(item.matrixWorld.equals(center));
    }
    for(let yaw=0;yaw<360;yaw+=15) {
      frame(yaw*Math.PI/180,2);
      near(item.getWorldScale(new THREE.Vector3()).x,scale);
    }
    const [,restored]=frame(0,2,0,false);
    near(restored.position.y,eye.y);
    near(restored.position.z,eye.z);
    for(const [i,v] of item.matrixWorld.elements.entries()) near(v,initial.elements[i]);
    config.tabletop=false;
    const [legacy]=frame(0,2);
    near(legacy.position.y,eye.y);
    near(legacy.position.z,eye.z);
  });
}

test('Harbor close-up holds the tug and the entire wake in front of the horizon through a complete voyage',t=>{
  const {scene,frame}=inspect(t,'beams');
  const tug=scene.getObjectByName('Harbor tug');
  const {portAxis,trail}=scene.getObjectByName('Singapore Strait').material.uniforms;
  for(const time of [35,...Array.from({length:24},(_,i)=>hornPeriod*i/24)]) {
    for(let yaw=0;yaw<360;yaw+=10) {
      const [upper,lower]=frame(yaw*Math.PI/180,time,yaw%30*9-90);
      const axis=portAxis.value;
      const distance=tug.position.x*axis.x+tug.position.z*axis.y;
      const compression=.365*axis.z;
      assert.ok(distance+3.7<compression);
      for(const point of trail.value) assert.ok(distance+point.x*axis.x+point.y*axis.y+1.9<compression);
      const cabin=tug.localToWorld(new THREE.Vector3(0,1.7,0));
      const p=cabin.clone().project(upper);
      if(p.y< -1) p.copy(cabin).project(lower);
      assert.ok(Math.abs(p.x)<.34 && Math.abs(p.y)<=1);
    }
  }
});

test('Harbor keeps the working cargo above the tug through the seated approach',t=>{
  const chart=exhibit('beams');
  const values=[62.63,40.52,27.63,22.11,14.73,8.11,3.87,2.76,1.1];
  chart.max=values[0];
  for(const [i,item] of chart.items.entries()) Object.assign(item,{value:values[i],text:'$'+values[i]});
  const {scene,frame}=inspect(t,'beams',undefined,chart);
  const tug=scene.getObjectByName('Harbor tug');
  const rows=scene.getObjectsByProperty('name','Mooring berth');
  const local=new THREE.Matrix4();
  const point=new THREE.Vector3();
  function composition(time,yaw,x) {
    const [top,deck]=frame(yaw,time,x);
    const cabin=tug.localToWorld(new THREE.Vector3(0,1.25,0)).project(deck);
    let visible=0;
    for(const row of rows) for(let j=0;j<row.count;j++) {
      if(row.geometry.attributes.section.getX(j)!==surface.cargo) continue;
      row.getMatrixAt(j,local);
      point.setFromMatrixPosition(local).applyMatrix4(row.matrixWorld).project(top);
      if(Math.abs(point.x)<.96 && Math.abs(point.y)<.95) visible++;
    }
    return [visible,cabin.x,cabin.y];
  }
  const front=Array.from({length:59},(_,i)=>composition(hornPeriod*i/59,0,0));
  const turn=Array.from({length:61},(_,i)=>{
    const time=4.6+i/12;
    const arc=Math.PI*time/12;
    return composition(27.1+time,.26*Math.sin(arc)*Math.sin(2*arc),62*Math.sin(3*arc));
  });
  for(const [visible,x,y] of [...front,...turn]) {
    assert.ok(visible>=20,'The top pane lost the cargo stacks');
    assert.ok(Math.abs(x)<.15 && y>.62 && y<.91,'The tug should lead the lower pane');
  }
});

test('Turning behind the chalet brings the view over the ice with the cabin in sight from either side',t=>{
  const {scene,frame,config}=inspect(t,'ribbon');
  const lodge=scene.getObjectByName('Chalet');
  const lift=scene.getObjectByName('Glacier lift');
  const {component}=lift.geometry.attributes;
  const fixed=Array.from(lift.geometry.index.array).filter(i=>component.getW(i)<1.5||component.getW(i)>3.5);
  assert.ok(fixed.length>0 && fixed.length<lift.geometry.index.count && fixed.length%3===0);
  const station=new THREE.Mesh(lift.geometry.clone().setIndex(fixed),new THREE.MeshBasicMaterial({side:THREE.DoubleSide}));
  const ridges=scene.getObjectsByProperty('name','Alpine ridge');
  assert.equal(ridges.length,3);
  const ray=new THREE.Raycaster();
  for(const [y,z] of [[314,223],[240,340],[150,120]]) {
    Object.assign(config.seat,{y,z});
    for(let yaw=0;yaw<360;yaw+=5) for(const x of [-115,0,115]) {
      const [upper,lower]=frame(yaw*Math.PI/180,12,x);
      station.matrixWorld.copy(lift.matrixWorld);
      const hearth=lodge.localToWorld(new THREE.Vector3(cabinX,3.2,cabinZ));
      ray.set(upper.position,hearth.clone().sub(upper.position).normalize());
      ray.far=hearth.distanceTo(upper.position);
      assert.equal(ray.intersectObjects([station,...ridges],false).length,0,`Blocked chalet at ${x} ${y} ${z} yaw ${yaw}`);
      const center=lodge.localToWorld(new THREE.Vector3(11.87,4,19.4));
      const p=center.clone().project(upper);
      if(p.y< -1) p.copy(center).project(lower);
      assert.ok(Math.abs(p.x)<.7 && Math.abs(p.y)<=1);
      ray.set(upper.position,center.clone().sub(upper.position).normalize());
      ray.far=center.distanceTo(upper.position);
      assert.equal(ray.intersectObjects(ridges,false).length,0,`${x} ${y} ${z} yaw ${yaw}`);
    }
  }
});

test('The chimney snowmelt collar stays under the flue and the overhang reaches past the rafters',t=>{
  const {scene,frame}=inspect(t,'ribbon');
  frame(0,8);
  const lodge=scene.getObjectByName('Chalet');
  const {position,finish}=lodge.geometry.attributes;
  const flue=new THREE.Box3(),roof=new THREE.Box3(),point=new THREE.Vector3();
  for(let i=0;i<position.count;i++) {
    point.fromBufferAttribute(position,i);
    if(finish.getX(i)===7 && point.y>4.2 && point.y<5.3 && point.x>17) flue.expandByPoint(point);
    if(finish.getX(i)===9 && finish.getY(i)===255) roof.expandByPoint(point);
  }
  const [,x,z]=lodge.material.fragmentShader.match(/cd=loc\.xz-vec2\(([\d.]+),([\d.]+)\)/);
  assert.ok(!flue.isEmpty() && !roof.isEmpty());
  const center=flue.getCenter(point);
  assert.ok(Math.hypot(center.x-Number(x),center.z-Number(z))<.02);
  assert.ok(roof.max.x-cabinX>3.7 && cabinX-roof.min.x>3.7);
  assert.ok(roof.max.z>23.4 && roof.min.z<16.2);
});

test('Quayside containers, navigation lights and lamp posts leave the pilot boat visible on the home turn',t=>{
  const {scene,frame,config}=inspect(t,'beams');
  const tug=scene.getObjectByName('Harbor tug');
  const yard=scene.getObjectByName('Pasir Panjang terminal');
  const cube=new THREE.Box3(new THREE.Vector3(-.5,-.5,-.5),new THREE.Vector3(.5,.5,.5));
  const hit=new THREE.Vector3(),ray=new THREE.Ray();
  const m=new THREE.Matrix4(),obstacles=[];
  frame(0,0,0,false);
  const initial=yard.instanceMatrix.array.slice();
  frame(0,0);
  for(let i=0;i<yard.count;i++){
    yard.getMatrixAt(i,m);
    const box=cube.clone().applyMatrix4(m);
    if(box.max.x< -27 && box.min.x> -80 && box.min.z>25 && box.max.y>1.05) obstacles.push(m.clone().invert());
  }
  assert.ok(obstacles.length>60);
  const start=new THREE.Vector3(),end=new THREE.Vector3();
  for(const [y,z] of [[150,120],[240,340],[314,223]]) {
    Object.assign(config.seat,{y,z});
    for(const yaw of [0,10,40,50,60,75,90,105]) for(const x of [-115,-90,90,115]) {
      for(const time of [18.76,20.1,21.44,22.78,23.45,24.12,24.79,25.46,26.8]) {
        const [upper]=frame(yaw*Math.PI/180,time,x);
        const eye=yard.worldToLocal(upper.position.clone());
        for(const [u,v] of [[0,1.7],[0,.65],[1.42,.35],[-1.5,.35]]) {
          const point=yard.worldToLocal(tug.localToWorld(new THREE.Vector3(u,v,0)));
          for(const inverse of obstacles) {
            start.copy(eye).applyMatrix4(inverse);
            end.copy(point).applyMatrix4(inverse);
            ray.origin.copy(start);
            ray.direction.subVectors(end,start).normalize();
            if(ray.intersectBox(cube,hit)) assert.ok(start.distanceToSquared(hit)>start.distanceToSquared(end),
              `view ${x},${y},${z} yaw ${yaw} time ${time} height ${v}`);
          }
        }
      }
    }
  }
  frame(0,0,0,false);
  assert.deepEqual(yard.instanceMatrix.array,initial);
});

function freighterHulls(mesh) {
  const hulls=[];
  const part=new THREE.Matrix4();
  for(let i=0;i<mesh.count;i++){
    mesh.getMatrixAt(i,part);
    if(Math.abs(part.elements[14])>7) continue;
    hulls.push(new THREE.Box3(new THREE.Vector3(-.5,-.5,-.5),new THREE.Vector3(.5,.5,.5)).applyMatrix4(part));
  }
  return hulls;
}

test('The freighter bridge leaves the pilot boat in sight as it rounds the end of the lane',t=>{
  const {scene,frame,config}=inspect(t,'beams');
  const tug=scene.getObjectByName('Harbor tug');
  const ship=scene.getObjectByName('Strait feeder');
  const hulls=freighterHulls(ship);
  assert.ok(hulls.length>200);
  const hit=new THREE.Vector3();
  for(const [y,z] of [[150,120],[314,223]]) {
    Object.assign(config.seat,{y,z});
    for(let yaw=190;yaw<=320;yaw+=10) for(const x of [-115,0,115]) {
      for(const time of [6.7,8.04,8.71,9.25,10,10.72,11.34,12.1,14.5]) {
        const [upper]=frame(yaw*Math.PI/180,time,x);
        const eye=ship.worldToLocal(upper.position.clone());
        for(const [along,height] of [[0,1.7],[0,.65],[1.42,.35],[-1.5,.35]]) {
          const point=ship.worldToLocal(tug.localToWorld(new THREE.Vector3(along,height,0)));
          const ray=new THREE.Ray(eye,point.clone().sub(eye).normalize());
          const length=eye.distanceToSquared(point);
          assert.ok(!hulls.some(box=>ray.intersectBox(box,hit) && hit.distanceToSquared(eye)<length),
            `eye ${x},${y},${z} yaw ${yaw} time ${time} height ${height}`);
        }
      }
    }
  }
});
for(const mode of ['dial','day','map','city']) {
  test(`The ${mode} close-up keeps the lantern and gallery framed while the light sweeps`,t=>{
    const {scene,frame,config,size}=inspect(t,'heat',mode);
    const tower=scene.getObjectByName('Lighthouse');
    const beam=scene.getObjectByName('Fresnel beam');
    const material=tower.material;
    const arrival=new THREE.Vector3();
    const sight=new THREE.Vector3();
    const extent=1-4*size.top/size.height;
    assert.equal(material.side,THREE.FrontSide);
    const seats=[[314,223,134.06],[240,340,111.13],[150,120,150],[600,120,90]];
    for(const [y,z,angle] of seats) {
      Object.assign(config.seat,{y,z});
      config.angle=angle;
      config.bendRadius=3.1/THREE.MathUtils.degToRad((180-angle)/2);
      let scale;
      for(const deg of [0,60,90,180,270,330]) for(const x of [-115,115]) {
        const yaw=deg*Math.PI/180;
        frame(yaw,10,x,false);
        for(let i=1;i<=25;i++) {
          const [wall]=frame(yaw,10+i/18,x,true,55);
          const rise=material.uniforms.extensionHeight.value;
          const lens=tower.localToWorld(arrival.set(0,5.79+rise,0));
          near(beam.getWorldPosition(sight).distanceTo(lens),0);
          for(const [h,r] of [[6.95,0],[6.3,.825],[5.37,1.07],[4.83,1.1]]) {
            for(let k=0;k<(r?8:1);k++) {
              const a=k*Math.PI/4;
              tower.localToWorld(sight.set(r*Math.sin(a),h+rise,r*Math.cos(a))).project(wall);
              if(sight.y>=-1) {
                assert.ok(sight.y<extent && Math.abs(sight.x)<1,
                  `angle ${angle} yaw ${deg} lean ${x} step ${i}, ${sight.x} ${sight.y}`);
              }
            }
          }
          if(i===25) {
            assert.ok(rise>1.7);
            const height=tower.getWorldScale(sight).y;
            scale??=height;
            near(height,scale);
            if(y===314) near(Math.atan2(wall.position.y,wall.position.z),.52);
          }
        }
      }
    }
  });
}
