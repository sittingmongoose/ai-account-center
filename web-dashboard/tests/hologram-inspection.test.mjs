import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { defaultEye, defaults } from '../hologram/projection.js';
import { createWorld, assembly } from '../hologram/stage.js';
import { anchoredSea, inspection, locationView, seaRate } from '../hologram/inspection.js';
import { glassLanding, subjectBody, subjectCentre } from '../hologram/subject.js';
import { exhibit, reel } from './browser/optics/samples.js';
import { cabinX, cabinZ } from '../hologram/worlds/snow-clearing.js';
import { surface } from '../hologram/worlds/port-light.js';
import { hornPeriod } from '../hologram/worlds/tug-clock.js';
import { afloat } from './fixtures/hologram-cutters.mjs';
import { terminal } from './fixtures/harbor-terminal.mjs';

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
  function frame(angle,time,x=0,on=true,dt=500,eye=seat) {
    assert.ok(stage.frame(config,{...eye,x},1,time,true,dt,{angle,inspect:on}));
    assert.equal(passes.length,2);
    return passes.map(pass=>pass.camera);
  }
  return {scene,frame,config,size};
}

function near(a,b) {
  assert.ok(Math.abs(a-b)<1e-6,`${a} expected ${b}`);
}

for(const [kind,name,minimum,down,back] of [['beams','Harbor tug',.42,0,0],['ribbon','Chalet',.51,60,130]]) {
  test(`${name} close-up keeps the seated eye, curved hinge and scale together as both panels incline`,t=>{
    const {scene,frame,config}=inspect(t,kind);
    const item=scene.getObjectByName(name);
    const eye=config.seat;
    const far={y:eye.y-down,z:eye.z+back};
    const pitch=minimum+Math.atan2(eye.y,eye.z)-Math.atan2(far.y,far.z);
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
      const [upper,lower]=frame(0,2,x,true,16,far);
      near(Math.atan2(lower.position.y,lower.position.z),minimum);
      near(lower.position.x,x);
      near(upper.position.distanceTo(lower.position),0);
      near(upper.rotation.x-lower.rotation.x,gap);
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
  const yard=terminal(scene);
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

function openingWorld(chart,size) {
  let passes,visible,uniforms,box={...size};
  const stage=createWorld({
    textures:{acquire:()=>null,dispose(){}},
    label:(_,w,h)=>new THREE.Mesh(new THREE.PlaneGeometry(w,h)),
    init(){},measure:()=>box,begin(_,panels){passes=panels;},
    reflect(){},draw(){},present(){},dispose(){},
    remember(_pick,panels,_rows,rig,skyUniforms){passes=panels;visible=rig;uniforms=skyUniforms;},
  });
  stage.resize();
  if(chart) stage.set(chart,(chart.items[3] ?? chart.items[0]).id,'cinematic',true,'entry',1);
  return {
    stage,
    state:()=>({passes,visible,uniforms}),
    resizeTo(next) { box={...next}; stage.resize(); },
    dispose() { stage.dispose(); },
  };
}

function withWorld(chart,size,fn) {
  const world=openingWorld(chart,size);
  try { return fn(world); } finally { world.dispose(); }
}

function stationShot(world,config,turn,eye=config.seat,inspect=true,delta=500) {
  world.stage.frame(config,eye,1,11.2,true,delta,{angle:THREE.MathUtils.degToRad(turn),lift:0,spread:0,inspect});
  const {visible,passes}=world.state();
  const folded=passes.length===2;
  const station=visible.root.getObjectByName(folded?'West Hall platforms':'West Hall glazing');
  const aim=new THREE.Vector3();
  if(folded) {
    subjectCentre(visible.root,[station],28,11,config.widthMm/(2*5.6),aim);
    visible.root.localToWorld(aim);
  } else {
    new THREE.Box3().setFromObject(station).getCenter(aim);
  }
  const camera=passes[0].camera;
  const ray=new THREE.Raycaster(camera.position,aim.clone().sub(camera.position).normalize(),0,camera.position.distanceTo(aim));
  const towers=[...visible.targets.keys()].filter(node=>node.userData.roofY);
  assert.ok(towers.length);
  const blocked=ray.intersectObjects(towers,true).length>0;
  const pitch=THREE.MathUtils.radToDeg(camera.rotation.x);
  const onPanel=passes.some(({camera})=>{
    const p=aim.clone().project(camera);
    return Math.max(Math.abs(p.x),Math.abs(p.y),Math.abs(p.z))<=1;
  });
  return {blocked,pitch,onPanel,pose:station.matrixWorld.clone()};
}

const stationSeats=[
  {name:'Duo lower seat',angle:127.71,y:247,z:182,turn:115},
  {name:'Duo upper seat',angle:111.13,y:400,z:450,turn:119},
  {name:'Air',angle:180,y:0,z:550,turn:-83},
];

for(const {name,angle,y,z,turn} of stationSeats) {
  const flat=angle===180;
  const size=flat ? {width:1710,height:1112,top:38,bottom:1030,bufferWidth:2560,bufferHeight:1664}
    : {width:626,height:890,top:104,bottom:748,bufferWidth:1878,bufferHeight:2670};
  const seat={x:0,y,z};
  const config={...defaults,auto:true,tabletop:true,seat,angle,...(flat
    ? {window:true,widthMm:290.53,heightMm:188.93,eyeY:y,eyeZ:z}
    : {mode:'duo',bendRadius:3.1/THREE.MathUtils.degToRad((180-angle)/2)})};
  test(name+' station has an open view on approach',()=>{
    withWorld(exhibit('skyline'),size,w=>{
      const opening=stationShot(w,config,0);
      assert.equal(opening.blocked,false);
      const back=stationShot(w,config,360);
      near(back.pitch,opening.pitch);
    });
  });
  test(name+' station remains visible as a tower crosses the close-up',()=>{
    withWorld(exhibit('skyline'),size,w=>{
      const shot=stationShot(w,config,turn);
      assert.equal(shot.blocked,false,'tower between the eye and the station');
      const lean=1-(flat?100:70)/Math.hypot(y,z);
      for(const x of [-45,0,45]) {
        const shifted=stationShot(w,config,turn,{x,y:y*lean,z:z*lean});
        assert.equal(shifted.blocked,false,'tower between the moving eye and the station');
        near(shifted.pitch,shot.pitch);
        assert.ok(shifted.pose.equals(shot.pose));
      }
    });
  });
}

for (const [name,x,y,z] of [
  ['a lower left view',-75,155,139],
  ['a lower right view',75,155,139],
  ['a backward lean',0,150,224],
]) {
  test('near station keeps the entrance visible through a turn from '+name,()=>{
    const size={width:626,height:890,top:104,bottom:748,bufferWidth:1878,bufferHeight:2670};
    const seat={x:0,y:190,z:139},angle=123;
    const config={...defaults,mode:'duo',tabletop:true,auto:true,seat,angle,bendRadius:3.1/THREE.MathUtils.degToRad((180-angle)/2)};
    withWorld(exhibit('skyline'),size,w=>{
      const blocked=[];
      for(let turn=-180;turn<180;turn++) {
        const rest=stationShot(w,config,turn);
        const moved=stationShot(w,config,turn,{x,y,z});
        assert.ok(rest.onPanel && moved.onPanel,'entrance off screen at '+turn);
        assert.ok(rest.pose.equals(moved.pose),'station followed the eye at '+turn);
        near(rest.pitch,moved.pitch);
        if (rest.blocked || moved.blocked) blocked.push(turn);
      }
      assert.deepEqual(blocked,[],'tower hides the entrance at '+blocked.join(', '));
    });
  });
}

const flatScreens=[['a phone',402,874],['a browser window',1280,720]].map(([name,width,height])=>(
  {name,size:{width,height,top:64,bottom:height-90,bufferWidth:2*width,bufferHeight:2*height}}));
const flatConfig={...defaults,mode:'flat',auto:true};
const flatSeat=defaultEye(flatConfig);

function nearestSolid({passes,visible}) {
  let scene=visible.root;
  while(scene.parent) scene=scene.parent;
  scene.updateMatrixWorld(true);
  const ray=new THREE.Raycaster(), hits=[];
  ray.layers.enableAll();
  for(let row=-3;row<=3;row++) for(let column=-2;column<=2;column++) {
    ray.setFromCamera(new THREE.Vector2(column*.35,row*.23),passes[0].camera);
    scene.traverseVisible(node=>{
      const {material,geometry,userData}=node;
      if(!node.isMesh || geometry.isInstancedBufferGeometry || userData.overlay || userData.text!==undefined) return;
      if(!material.depthWrite || material.transparent) return;
      (node.isInstancedMesh ? THREE.InstancedMesh : THREE.Mesh).prototype.raycast.call(node,ray,hits);
    });
  }
  assert.ok(hits.length>30,'solids in view '+hits.length);
  return hits.reduce((a,b)=>a.distance<b.distance ? a : b);
}

for(const {name,size} of flatScreens) {
  for(const {kind,clock} of reel.scenes) {
    test(kind+' close-up on '+name+' keeps every solid at a distance from the lens',()=>{
      withWorld(exhibit(kind),size,world=>{
        for(let i=0;i<3;i++) world.stage.frame(flatConfig,flatSeat,1,clock,true,500,{angle:0,inspect:true});
        const {distance,object}=nearestSolid(world.state());
        assert.ok(distance>40,`${object.name || 'a solid'} stands ${distance.toFixed(1)} before the lens`);
      });
    });
  }
  test('the station stays in sight on '+name+' through a full turn',()=>{
    withWorld(exhibit('skyline'),size,w=>{
      const hidden=[];
      for(let turn=-180;turn<180;turn++) {
        const {blocked,onPanel}=stationShot(w,flatConfig,turn,flatSeat);
        if(blocked || !onPanel) hidden.push(turn);
      }
      assert.deepEqual(hidden,[],'station hidden at '+hidden.join(', '));
    });
  });
}

const tableSeat={x:0,y:400,z:450}, tableAngle=111.13;
const tableConfig={...defaults,mode:'duo',tabletop:true,auto:true,seat:tableSeat,angle:tableAngle,
  bendRadius:3.1/THREE.MathUtils.degToRad((180-tableAngle)/2)};
const tableSize={width:626,height:890,top:104,bottom:748,bufferWidth:1878,bufferHeight:2670};

for (const {view,count,config,seat,size,turn,fastest} of [
  ...[1,2,3].map(count=>({view:'',count,config:tableConfig,seat:tableSeat,size:tableSize,turn:115,fastest:1})),
  {view:' on a phone',count:3,config:flatConfig,seat:flatSeat,size:flatScreens[0].size,turn:-45,fastest:1.2},
]) {
  test('station sightline eases through entry and exit with '+count+(count===1?' tower':' towers')+view,()=>{
    const chart=exhibit('skyline');
    chart.items.length=count;
    withWorld(chart,size,w=>{
      const home=stationShot(w,config,turn,seat,false);
      let last=home.pitch, step=0, peak=0, acceleration=0;
      for(const on of [true,false]) {
        for(let i=0;i<(on?175:120);i++) {
          const {pitch}=stationShot(w,config,turn,seat,on,1000/120);
          const delta=pitch-last;
          peak=Math.max(peak,Math.abs(delta));
          acceleration=Math.max(acceleration,Math.abs(delta-step));
          last=pitch;
          step=delta;
        }
        if(on) assert.ok(Math.abs(last-home.pitch)>5);
      }
      near(last,home.pitch);
      assert.ok(acceleration<.05,'change in pitch step '+acceleration+' degrees at 120 Hz');
      assert.ok(peak<fastest,'pitch step '+peak+' degrees at 120 Hz');
    });
  });
}

function horizonScreenY(camera,uniforms) {
  const r=uniforms.horizonRays.value.elements;
  const dir=new THREE.Vector3(0,-r[7],r[4]).normalize();
  if(dir.z>0) dir.negate();
  const projected=dir.add(camera.position).project(camera);
  return .5*(1-projected.y);
}

function cutterScreenY(camera,rig) {
  const boats=rig.root.getObjectByName('Island cutters');
  return .5*(1-afloat(boats,0)(new THREE.Vector3()).project(camera).y);
}

test('Anchored-sea direct close-up opening holds horizon across modes, seats, static entry, reading change and settle hand-over',()=>{
  const seats=[
    {name:'phone',y:400,z:450,angle:124.722375,widthMm:71.5,heightMm:151.4,size:{width:430,height:932,bufferWidth:1290,bufferHeight:2796,top:0,bottom:932}},
    {name:'duo-phone',y:400,z:450,angle:124.722375,widthMm:110.93,heightMm:157.72,size:{width:626,height:890,bufferWidth:1878,bufferHeight:2670,top:104,bottom:765}},
    {name:'default',y:314,z:223,angle:134.06,widthMm:110.93,heightMm:157.72,size:{width:626,height:890,bufferWidth:1878,bufferHeight:2670,top:104,bottom:765}},
    {name:'steep',y:600,z:120,angle:90,widthMm:110.93,heightMm:157.72,size:{width:626,height:890,bufferWidth:1878,bufferHeight:2670,top:104,bottom:765}},
  ];
  for(const mode of ['dial','day','map','city']) {
    const chart={...exhibit('heat'),heatView:mode};
    withWorld(chart,seats[0].size,run=>{
      for(const seat of seats) {
        const cfg={
          ...defaults,mode:'duo',tabletop:true,auto:true,
          widthMm:seat.widthMm,heightMm:seat.heightMm,angle:seat.angle,stripMm:0,
          bendRadius:seat.angle<180 ? 3.1/THREE.MathUtils.degToRad((180-seat.angle)/2) : 0,
          seat:{x:0,y:seat.y,z:seat.z},eyeX:0,eyeY:seat.y,eyeZ:seat.z,
        };
        run.resizeTo(seat.size);
        run.stage.restart();
        run.stage.frame(cfg,cfg.seat,1,0,true,500,{inspect:true,angle:0,lift:0,spread:0});
        run.stage.frame(cfg,cfg.seat,1,0,true,16.6667,{inspect:true,angle:0,lift:0,spread:0});
        const settled=run.state();
        const settledLevel=settled.uniforms.waterLevel.value;
        const settledHor=horizonScreenY(settled.passes[0].camera,settled.uniforms);
        const settledCutterY=cutterScreenY(settled.passes[0].camera,settled.visible);
        const settledCamY=settled.passes[0].camera.position.y;
        const settledRootPos=settled.visible.root.position.clone();
        const settledScale=settled.visible.root.scale.x;
        const settledRot=settled.visible.root.rotation.y;

        run.stage.restart();
        let firstCutterY,firstTowerY,firstRootScale;
        for(let f=0;f<=135;f++) {
          const progress=Math.min(1,f/129);
          run.stage.frame(cfg,cfg.seat,progress,0,true,f===0 ? 0 : 16.6667,{inspect:true,angle:0,lift:0,spread:0});
          const cur=run.state();
          const wl=cur.uniforms.waterLevel.value;
          const hy=horizonScreenY(cur.passes[0].camera,cur.uniforms);
          assert.ok(Math.abs(wl-settledLevel)<1e-4,`${mode} ${seat.name} f=${f} waterLevel ${wl} != ${settledLevel}`);
          assert.ok(Math.abs(hy-settledHor)<1e-4,`${mode} ${seat.name} f=${f} horizon ${hy} != ${settledHor}`);
          if(seat.name==='duo-phone' && f===0) {
            assert.ok(cur.visible.root.parent.position.z< -5,`${mode} f=0 worldZ not restored: ${cur.visible.root.parent.position.z}`);
          }
          if(seat.name==='duo-phone' && f===90) {
            assert.equal(run.stage.changing,false,`${mode} f=90 opening reported changing`);
          }
          if(seat.name==='phone' || seat.name==='duo-phone' || seat.name==='default') {
            const cy=cutterScreenY(cur.passes[0].camera,cur.visible);
            if(f===0) firstCutterY=cy;
            assert.ok(cy>hy,`${mode} ${seat.name} f=${f} cutter rose above horizon ${cy} <= ${hy}`);
            assert.ok(cy<=firstCutterY+1e-3,`${mode} ${seat.name} f=${f} cutter dropped ${firstCutterY} -> ${cy}`);
            assert.ok(cy>=settledCutterY-1e-3,`${mode} ${seat.name} f=${f} cutter overshot settled ${cy} < ${settledCutterY}`);
          }
          const tower=cur.visible.root.getObjectByName('Lighthouse');
          if(f===0) {
            firstTowerY=tower.position.y;
            firstRootScale=cur.visible.root.scale.x;
          }
          if(f===135) {
            assert.ok(firstTowerY<1 && tower.position.y>9,`${mode} ${seat.name} tower did not rise`);
            assert.ok(firstRootScale<1.2 && Math.abs(cur.visible.root.scale.x-settledScale)<1e-6,`${mode} ${seat.name} zoom did not progress`);
            assert.ok(Math.abs(cur.passes[0].camera.position.y-settledCamY)<1e-6);
            assert.ok(cur.visible.root.position.distanceTo(settledRootPos)<1e-6);
            assert.ok(Math.abs(cur.visible.root.rotation.y-settledRot)<1e-6);
          }
        }
      }
    });
  }
  const duo=seats[1];
  const cfg={
    ...defaults,mode:'duo',tabletop:true,auto:true,
    widthMm:duo.widthMm,heightMm:duo.heightMm,angle:duo.angle,stripMm:0,
    bendRadius:3.1/THREE.MathUtils.degToRad((180-duo.angle)/2),
    seat:{x:0,y:duo.y,z:duo.z},eyeX:0,eyeY:duo.y,eyeZ:duo.z,
  };
  const heat={...exhibit('heat'),heatView:'dial'};
  let settledTurnHor,settledZeroHor;
  withWorld(heat,duo.size,w=>{
    w.stage.frame(cfg,cfg.seat,1,0,true,500,{inspect:true,angle:.35,lift:.4,spread:0});
    settledTurnHor=horizonScreenY(w.state().passes[0].camera,w.state().uniforms);

    w.stage.restart();
    w.stage.frame(cfg,cfg.seat,1,0,true,500,{inspect:true,angle:0,lift:0,spread:0});
    settledZeroHor=horizonScreenY(w.state().passes[0].camera,w.state().uniforms);

    w.stage.restart();
    for(let f=0;f<=135;f++) {
      w.stage.frame(cfg,cfg.seat,1,0,true,f===0 ? 0 : 16.6667,{inspect:true,angle:0,lift:0,spread:0});
      const cur=w.state();
      const hy=horizonScreenY(cur.passes[0].camera,cur.uniforms);
      assert.ok(Math.abs(hy-settledZeroHor)<1e-4,`static f=${f} horizon ${hy} != ${settledZeroHor}`);
    }

    w.stage.restart();
    w.stage.frame(cfg,cfg.seat,1,0,true,500,{inspect:true,angle:.59,lift:0,spread:0});
    const settledYawWl=w.state().uniforms.waterLevel.value;
    w.stage.restart();
    w.stage.frame(cfg,cfg.seat,0,0,true,0,{inspect:true,angle:.59,lift:0,spread:0});
    assert.ok(Math.abs(w.state().uniforms.waterLevel.value-settledYawWl)<1e-4,
      `yaw f=0 waterLevel ${w.state().uniforms.waterLevel.value} != ${settledYawWl}`);

    w.stage.restart();
    for(let f=0;f<=245;f++) {
      w.stage.frame(cfg,cfg.seat,Math.min(1,f/240),0,true,f===0 ? 0 : 1000/60,{inspect:true,angle:0,lift:0,spread:0});
      const cur=w.state();
      const hy=horizonScreenY(cur.passes[0].camera,cur.uniforms);
      assert.ok(Math.abs(hy-settledZeroHor)<1e-4,`slow open f=${f} horizon ${hy} != ${settledZeroHor}`);
    }

    w.stage.restart();
    for(let f=0;f<=245;f++) {
      w.stage.frame(cfg,cfg.seat,Math.min(1,f/240),0,true,f===0 ? 0 : 1000/60,{inspect:f<5 || f>=10,angle:0,lift:0,spread:0});
      if(f>=30) {
        const cur=w.state();
        const hy=horizonScreenY(cur.passes[0].camera,cur.uniforms);
        assert.ok(Math.abs(hy-settledZeroHor)<1e-4,`slow re-enable f=${f} horizon ${hy} != ${settledZeroHor}`);
      }
    }

    w.stage.restart();
    for(let f=0;f<=26;f++) {
      w.stage.frame(cfg,cfg.seat,Math.min(1,f/129),f/60,true,f===0 ? 0 : 1000/60,{inspect:true,angle:0,lift:0,spread:0});
    }
    const cur=w.state(), root=cur.visible.root, world=root.parent, cam=cur.passes[0].camera;
    const amount=w.stage.inspected;
    const alpha=Math.atan2(cfg.seat.y,cfg.seat.z)-Math.atan2(cam.position.y,cam.position.z);
    const subject=subjectCentre(root,subjectBody(cur.visible),-5,-9,cfg.widthMm/2/1.72,new THREE.Vector3());
    const yaw=root.rotation.y, lever=root.scale.x*amount;
    const prePos=new THREE.Vector3(-lever*(Math.cos(yaw)*-5+Math.sin(yaw)*-9),0,26-lever*(Math.cos(yaw)*-9-Math.sin(yaw)*-5));
    const preMat=new THREE.Matrix4().compose(prePos,new THREE.Quaternion().setFromEuler(root.rotation),root.scale);
    const across=new THREE.Vector3(1,0,0);
    const pt=subject.clone().applyMatrix4(preMat).applyMatrix4(world.matrix).applyAxisAngle(across,-alpha);
    const shift=glassLanding(pt,new THREE.Vector3(0,cfg.seat.y,cfg.seat.z),cfg.angle,new THREE.Vector3()).applyAxisAngle(across,alpha);
    const expectedZ=prePos.z+shift.z*amount/world.scale.x;
    assert.ok(Math.abs(root.position.z-expectedZ)<1e-3,`land tiltAmount mismatch z=${root.position.z} expected=${expectedZ}`);

    w.stage.entryPose={cut:.22,direction:1,current:0,blendPending:false,sea:0};
    w.stage.restart();
    w.stage.frame(cfg,cfg.seat,0,0,true,0,{inspect:true,angle:0,lift:0,spread:0});
    assert.ok(Math.abs(horizonScreenY(w.state().passes[0].camera,w.state().uniforms)-settledZeroHor)<1e-4,'restart leaked pendingSea');
  });

  withWorld(exhibit('skyline'),duo.size,nav=>{
    nav.stage.frame(cfg,cfg.seat,1,0,true,500,{inspect:true,angle:.35,lift:.4,spread:0});
    nav.stage.set(heat,heat.items[3].id,'cinematic',true,'exhibit',1);
    for(let f=0;f<=185;f++) {
      nav.stage.frame(cfg,cfg.seat,Math.min(1,f/180),0,true,f===0 ? 0 : 16.6667,{inspect:true,angle:.35,lift:.4,spread:0});
      const cur=nav.state();
      if(anchoredSea(cur.visible)) {
        const hy=horizonScreenY(cur.passes[0].camera,cur.uniforms);
        assert.ok(Math.abs(hy-settledTurnHor)<1e-4,`exhibit slow-open f=${f} horizon ${hy} != ${settledTurnHor}`);
      }
    }
  });

  withWorld(heat,duo.size,selectRun=>{
    for(let f=0;f<=240;f++) {
      if(f===150) selectRun.stage.set(heat,heat.items[5].id,'cinematic',true,'selection',1);
      selectRun.stage.frame(cfg,cfg.seat,Math.min(1,f/129),0,true,f===0 ? 0 : 16.6667,{inspect:true,angle:0,lift:0,spread:0});
      const cur=selectRun.state();
      const hy=horizonScreenY(cur.passes[0].camera,cur.uniforms);
      assert.ok(Math.abs(hy-settledZeroHor)<1e-4,`selection f=${f} horizon ${hy} != ${settledZeroHor}`);
    }
  });

  withWorld(null,duo.size,refreshRun=>{
    for(const at of [10,30,60,150]) {
      refreshRun.stage.entryPose={cut:.22,direction:1,current:0,blendPending:false,sea:0};
      refreshRun.stage.set(heat,heat.items[3].id,'cinematic',true,'entry',1);
      for(let f=0;f<=at+40;f++) {
        if(f===at) refreshRun.stage.set({...exhibit('heat'),heatView:'dial'},heat.items[3].id,'cinematic',true,'refresh',1);
        refreshRun.stage.frame(cfg,cfg.seat,Math.min(1,f/129),f/60,true,f===0 ? 0 : 1000/60,{inspect:true,angle:0,lift:0,spread:0});
        const cur=refreshRun.state();
        const hy=horizonScreenY(cur.passes[0].camera,cur.uniforms);
        assert.ok(Math.abs(hy-settledZeroHor)<1e-4,`refresh at=${at} f=${f} horizon ${hy} != ${settledZeroHor}`);
      }
    }
    refreshRun.stage.restart();
    refreshRun.stage.frame(cfg,cfg.seat,1,0,true,500,{inspect:false,angle:0,lift:0,spread:0});
    let prevHy=horizonScreenY(refreshRun.state().passes[0].camera,refreshRun.state().uniforms)*duo.size.height;
    for(let f=0;f<30;f++) {
      if(f===20) refreshRun.stage.set({...exhibit('heat'),heatView:'dial'},heat.items[3].id,'cinematic',true,'refresh',1);
      refreshRun.stage.frame(cfg,cfg.seat,1,(f+1)/60,true,1000/60,{inspect:true,angle:0,lift:0,spread:0});
      const hy=horizonScreenY(refreshRun.state().passes[0].camera,refreshRun.state().uniforms)*duo.size.height;
      assert.ok(Math.abs(hy-prevHy)<=4.5,`refresh during toggle f=${f} step ${Math.abs(hy-prevHy)}`);
      prevHy=hy;
    }
    refreshRun.stage.restart();
    prevHy=null;
    for(let f=0;f<45;f++) {
      if(f===30) refreshRun.stage.set({...exhibit('heat'),heatView:'dial'},heat.items[3].id,'cinematic',true,'refresh',1);
      refreshRun.stage.frame(cfg,cfg.seat,Math.min(1,f/129),f/60,true,f===0 ? 0 : 1000/60,{inspect:f<20,angle:0,lift:0,spread:0});
      const hy=horizonScreenY(refreshRun.state().passes[0].camera,refreshRun.state().uniforms)*duo.size.height;
      if(prevHy!==null) assert.ok(Math.abs(hy-prevHy)<=6,`refresh during cancel f=${f} step ${Math.abs(hy-prevHy)}`);
      prevHy=hy;
    }
  });
});

test('Anchored-sea openings preserve smooth departures, Lighthouse-to-Lighthouse cuts, cancels, full toggle and non-anchored scenes',()=>{
  const size={width:626,height:890,bufferWidth:1878,bufferHeight:2670,top:104,bottom:765};
  const cfg={
    ...defaults,mode:'duo',tabletop:true,auto:true,
    widthMm:110.93,heightMm:157.72,angle:124.722375,stripMm:0,
    bendRadius:3.1/THREE.MathUtils.degToRad((180-124.722375)/2),
    seat:{x:0,y:400,z:450},eyeX:0,eyeY:400,eyeZ:450,
  };
  const heat={...exhibit('heat'),heatView:'dial'};
  const heatDay={...exhibit('heat'),heatView:'day'};
  const skyline=exhibit('skyline');
  const beams=exhibit('beams');
  const hzOf=w=>horizonScreenY(w.state().passes[0].camera,w.state().uniforms)*size.height;
  const settle=(w,on=true)=>{
    w.stage.frame(cfg,cfg.seat,1,0,true,500,{inspect:on,angle:0,lift:0,spread:0});
    w.stage.frame(cfg,cfg.seat,1,1/60,true,1000/60,{inspect:on,angle:0,lift:0,spread:0});
    return hzOf(w);
  };

  withWorld(null,size,leave=>{
    for(const at of [10,30,60,100]) {
      leave.stage.restart();
      leave.stage.set(heat,heat.items[3].id,'cinematic',true,'entry',1);
      const away=at===30 ? skyline : beams;
      let prevHz=null;
      for(let f=0;f<at+40;f++) {
        if(f===at) leave.stage.set(away,away.items[0].id,'cinematic',true,'exhibit',1);
        const progress=f<at ? Math.min(1,f/129) : Math.min(1,(f-at)/108);
        leave.stage.frame(cfg,cfg.seat,progress,f/60,true,f===0 ? 0 : 1000/60,{inspect:true,angle:0,lift:0,spread:0});
        const cur=leave.state();
        if(anchoredSea(cur.visible)) {
          const hz=hzOf(leave);
          if(prevHz!==null) assert.ok(Math.abs(hz-prevHz)<=.15,`navaway at=${at} f=${f} step ${Math.abs(hz-prevHz)}`);
          prevHz=hz;
        }
      }
    }
  });

  withWorld(heat,size,navSettled=>{
    let settledPrevHz=null, settledPeak=0, navSettledFirstStep=null, navSettledEndHz=null;
    for(let f=0;f<200;f++) {
      if(f===150) navSettled.stage.set(skyline,skyline.items[0].id,'cinematic',true,'exhibit',1);
      const progress=f<150 ? Math.min(1,f/129) : Math.min(1,(f-150)/108);
      navSettled.stage.frame(cfg,cfg.seat,progress,f/60,true,f===0 ? 0 : 1000/60,{inspect:true,angle:0,lift:0,spread:0});
      const cur=navSettled.state();
      if(anchoredSea(cur.visible)) {
        const hz=hzOf(navSettled);
        if(settledPrevHz!==null && f>=150) {
          const step=Math.abs(hz-settledPrevHz);
          if(f===150) navSettledFirstStep=step;
          settledPeak=Math.max(settledPeak,step);
          navSettledEndHz=hz;
        }
        settledPrevHz=hz;
      }
    }
    assert.ok(navSettledFirstStep<1e-3,`navsettled snapped at f=150: ${navSettledFirstStep}`);
    assert.ok(settledPeak<=15 && navSettledEndHz<565,`navsettled unwind ${settledPeak} end ${navSettledEndHz}`);
  });

  withWorld(heat,size,w=>{
    let curHeat=heat;
    const flipHeat=()=>curHeat=curHeat===heat ? heatDay : heat;

    {
      let prevHz=null;
      const target=flipHeat();
      for(let f=0;f<110;f++) {
        if(f===30) w.stage.set(target,target.items[3].id,'cinematic',true,'exhibit',1);
        const progress=f<30 ? Math.min(1,f/129) : Math.min(1,(f-30)/108);
        w.stage.frame(cfg,cfg.seat,progress,f/60,true,f===0 ? 0 : 1000/60,{inspect:true,angle:0,lift:0,spread:0});
        const hz=hzOf(w);
        if(prevHz!==null) assert.ok(Math.abs(hz-prevHz)<1e-2,`heat->heat at=30 f=${f} step ${Math.abs(hz-prevHz)}`);
        prevHz=hz;
      }
    }

    {
      w.stage.restart();
      let prevHz=settle(w);
      const target=flipHeat();
      w.stage.set(target,target.items[3].id,'cinematic',true,'exhibit',1);
      for(let f=0;f<80;f++) {
        w.stage.frame(cfg,cfg.seat,Math.min(1,f/108),(150+f)/60,true,1000/60,{inspect:true,angle:0,lift:0,spread:0});
        const hz=hzOf(w);
        assert.ok(Math.abs(hz-prevHz)<1e-2,`heat->heat at=150 f=${f} step ${Math.abs(hz-prevHz)}`);
        prevHz=hz;
      }
    }

    {
      w.stage.restart();
      let prevHz=settle(w), peak=0, firstStep=null, endHz=null;
      const target=flipHeat();
      w.stage.set(target,target.items[3].id,'cinematic',true,'exhibit',1);
      for(let f=0;f<60;f++) {
        w.stage.frame(cfg,cfg.seat,Math.min(1,f/108),(150+f)/60,true,1000/60,{inspect:false,angle:0,lift:0,spread:0});
        const hz=hzOf(w);
        const step=Math.abs(hz-prevHz);
        if(f===0) firstStep=step;
        peak=Math.max(peak,step);
        endHz=hz;
        prevHz=hz;
      }
      assert.ok(firstStep<1e-3,`web heat->heat inspect=false snapped at f=0: ${firstStep}`);
      assert.ok(peak<=15 && endHz<565,`web heat->heat inspect=false peak=${peak} end=${endHz}`);
    }

    for(const revAt of [6,15]) {
      w.stage.restart();
      let prevHz=settle(w), swapStep=null;
      w.stage.set(beams,beams.items[0].id,'cinematic',true,'exhibit',1);
      for(let f=0;f<revAt+35;f++) {
        if(f===revAt) w.stage.set(curHeat,curHeat.items[3].id,'cinematic',true,'exhibit',-1);
        const p=f<revAt ? Math.min(1,f/108) : Math.min(1,(f-revAt)/108);
        w.stage.frame(cfg,cfg.seat,p,(150+f)/60,true,1000/60,{inspect:true,angle:0,lift:0,spread:0});
        const hz=hzOf(w);
        const step=Math.abs(hz-prevHz);
        if(f===revAt) assert.ok(step<=.1,`reversal deferred=false revAt=${revAt} jumped at reversal: ${step}`);
        if(f===revAt+24) swapStep=step;
        assert.ok(step<=15,`reversal deferred=false revAt=${revAt} f=${f} step ${step}`);
        if(f>revAt+24) assert.ok(step<=4.5,`reversal deferred=false revAt=${revAt} post-swap f=${f} step ${step}`);
        prevHz=hz;
      }
      assert.ok(swapStep!==null && swapStep<=.1,`reversal deferred=false revAt=${revAt} swapStep ${swapStep}`);
    }

    {
      w.stage.restart();
      let prevHz=null;
      for(let f=0;f<30;f++) {
        w.stage.frame(cfg,cfg.seat,Math.min(1,f/129),f/60,true,f===0 ? 0 : 1000/60,{inspect:true,angle:0,lift:0,spread:0});
        prevHz=hzOf(w);
      }
      w.stage.set(beams,beams.items[0].id,'cinematic',true,'exhibit',1);
      for(let f=0;f<45;f++) {
        if(f===6) w.stage.set(curHeat,curHeat.items[3].id,'cinematic',true,'exhibit',-1);
        const p=f<6 ? Math.min(1,f/108) : Math.min(1,(f-6)/108);
        w.stage.frame(cfg,cfg.seat,p,(30+f)/60,true,1000/60,{inspect:true,angle:0,lift:0,spread:0});
        const hz=hzOf(w);
        assert.ok(Math.abs(hz-prevHz)<1e-2,`rev30 deferred=false f=${f} step ${Math.abs(hz-prevHz)}`);
        prevHz=hz;
      }
    }

    for(const at of [20,40]) {
      w.stage.restart();
      let prevHz=settle(w,false);
      for(let f=0;f<at;f++) {
        w.stage.frame(cfg,cfg.seat,1,(2+f)/60,true,1000/60,{inspect:true,angle:0,lift:0,spread:0});
        prevHz=hzOf(w);
      }
      const target=flipHeat();
      w.stage.set(target,target.items[3].id,'cinematic',true,'exhibit',1);
      for(let f=0;f<60;f++) {
        w.stage.frame(cfg,cfg.seat,Math.min(1,f/108),(2+at+f)/60,true,1000/60,{inspect:true,angle:0,lift:0,spread:0});
        const hz=hzOf(w);
        const step=Math.abs(hz-prevHz);
        if(f===24) assert.ok(step<=.1,`midToggle at=${at} swap snapped: ${step}`);
        assert.ok(step<=6.5,`midToggle at=${at} f=${f} step ${step}`);
        prevHz=hz;
      }
    }

    {
      w.stage.restart();
      let prevHz=null, endHz=null;
      for(let f=0;f<40;f++) {
        w.stage.frame(cfg,cfg.seat,Math.min(1,f/129),f/60,true,f===0 ? 0 : 1000/60,{inspect:f<20,angle:0,lift:0,spread:0});
        prevHz=hzOf(w);
      }
      const cutHz=prevHz;
      const target=flipHeat();
      w.stage.set(target,target.items[3].id,'cinematic',true,'exhibit',1);
      for(let f=0;f<80;f++) {
        w.stage.frame(cfg,cfg.seat,Math.min(1,f/108),(40+f)/60,true,1000/60,{inspect:true,angle:0,lift:0,spread:0});
        const hz=hzOf(w);
        const step=Math.abs(hz-prevHz);
        if(f===10) assert.ok(hz>cutHz+20,`midCancelHeatCut stalled during exit: ${cutHz} -> ${hz}`);
        assert.ok(step<=5,`midCancelHeatCut f=${f} step ${step}`);
        prevHz=hz;
        endHz=hz;
      }
      assert.ok(endHz>723,`midCancelHeatCut failed to recover: ${endHz}`);
    }

    {
      w.stage.restart();
      let prevHz=settle(w,false);
      const target=flipHeat();
      w.stage.set(target,target.items[3].id,'cinematic',true,'exhibit',1);
      for(let f=0;f<60;f++) {
        w.stage.frame(cfg,cfg.seat,Math.min(1,f/108),(2+f)/60,true,1000/60,{inspect:true,angle:0,lift:0,spread:0});
        const hz=hzOf(w);
        const step=Math.abs(hz-prevHz);
        if(f===23) assert.ok(hz<565,`overviewHeatCutInspectOn climbed during exit: ${hz}`);
        if(f===24) assert.ok(step<=.1,`overviewHeatCutInspectOn swap snapped: ${step}`);
        assert.ok(step<=4.5,`overviewHeatCutInspectOn f=${f} step ${step}`);
        prevHz=hz;
      }
    }

    {
      w.stage.restart();
      let prevHz=settle(w), endHz=null;
      const target=flipHeat();
      w.stage.set(target,target.items[3].id,'cinematic',true,'exhibit',1);
      for(let f=0;f<80;f++) {
        w.stage.frame(cfg,cfg.seat,Math.min(1,f/108),(150+f)/60,true,1000/60,{inspect:f<6,angle:0,lift:0,spread:0});
        const hz=hzOf(w);
        assert.ok(Math.abs(hz-prevHz)<=6,`heatCutCancelMidExit deferred=false f=${f} step ${Math.abs(hz-prevHz)}`);
        prevHz=hz;
        endHz=hz;
      }
      assert.ok(endHz<565,`heatCutCancelMidExit deferred=false did not unwind: ${endHz}`);
    }

    {
      w.stage.restart();
      let prevHz=settle(w);
      const target=flipHeat();
      w.stage.set(target,target.items[3].id,'cinematic',true,'exhibit',1);
      for(let f=0;f<60;f++) {
        w.stage.frame(cfg,cfg.seat,Math.min(1,f/108),(150+f)/60,true,1000/60,{inspect:f>=6,angle:0,lift:0,spread:0});
        const hz=hzOf(w);
        const step=Math.abs(hz-prevHz);
        if(f===24) assert.ok(step<=.1,`webHeatCutInspectOnMidExit swap snapped: ${step}`);
        assert.ok(step<=15,`webHeatCutInspectOnMidExit f=${f} step ${step}`);
        if(f>24) assert.ok(step<=4.5,`webHeatCutInspectOnMidExit post-swap f=${f} step ${step}`);
        prevHz=hz;
      }
    }

    {
      w.stage.restart();
      let prevHz=settle(w), endHz=null;
      const target=flipHeat();
      w.stage.set(target,target.items[3].id,'cinematic',true,'exhibit',1);
      for(let f=0;f<45;f++) {
        w.stage.frame(cfg,cfg.seat,Math.min(1,f/108),(150+f)/60,true,1000/60,{inspect:true,angle:0,lift:0,spread:.5});
        const hz=hzOf(w);
        const step=Math.abs(hz-prevHz);
        if(f===24) assert.ok(step<=.1,`spreadHeatCut swap snapped: ${step}`);
        assert.ok(step<=15,`spreadHeatCut f=${f} step ${step}`);
        prevHz=hz;
        endHz=hz;
      }
      assert.ok(endHz<565,`spreadHeatCut failed to unwind: ${endHz}`);
    }

    for(const [label,style,reason,at] of [
      ['exhibit-30','cinematic','exhibit',30],
      ['style-30','mechanical','style',30],
      ['exhibit-100','cinematic','exhibit',100],
    ]) {
      w.stage.restart();
      let prevHz=null, endHz=null;
      const target=reason==='style' ? curHeat : flipHeat();
      for(let f=0;f<at+80;f++) {
        if(f===at) w.stage.set(target,target.items[3].id,style,true,reason,1);
        const p=f<at ? Math.min(1,f/129) : Math.min(1,(f-at)/108);
        w.stage.frame(cfg,cfg.seat,p,f/60,true,f===0 ? 0 : 1000/60,{inspect:f<at,angle:0,lift:0,spread:0});
        const hz=hzOf(w);
        if(prevHz!==null && f>=at) assert.ok(Math.abs(hz-prevHz)<=6,`openInspectOff ${label} f=${f} step ${Math.abs(hz-prevHz)}`);
        prevHz=hz;
        endHz=hz;
      }
      assert.ok(endHz<565,`openInspectOff ${label} did not unwind: ${endHz}`);
    }

    {
      w.stage.restart();
      let prevHz=null, settledHz=null, f50Hz=null;
      for(let f=0;f<150;f++) {
        w.stage.frame(cfg,cfg.seat,Math.min(1,f/129),f/60,true,f===0 ? 0 : 1000/60,{inspect:f<20 || f>=35,angle:0,lift:0,spread:0});
        const hz=hzOf(w);
        if(f===0) settledHz=hz;
        if(f===50) f50Hz=hz;
        if(prevHz!==null) assert.ok(Math.abs(hz-prevHz)<=3.5,`cancel20_35 f=${f} step ${Math.abs(hz-prevHz)}`);
        prevHz=hz;
      }
      assert.ok(Math.abs(f50Hz-settledHz)<1.5,`cancel20_35 did not recover by f=50: ${f50Hz} vs ${settledHz}`);
    }

    for(const [label,staticT,off,lift] of [['ramp',false,20,0],['static',true,10,0],['late',false,75,0],['lift',false,20,.5]]) {
      w.stage.restart();
      let prevHz=null;
      for(let f=0;f<off+100;f++) {
        const progress=staticT ? 1 : Math.min(1,f/129);
        w.stage.frame(cfg,cfg.seat,progress,f/60,true,f===0 ? 0 : 1000/60,{inspect:f<off,angle:0,lift,spread:0});
        const hz=hzOf(w);
        if(prevHz!==null) assert.ok(Math.abs(hz-prevHz)<=6,`cancel ${label} f=${f} step ${Math.abs(hz-prevHz)}`);
        if(f>off && f<off+35) assert.equal(w.stage.changing,true,`cancel ${label} settled early at f=${f}`);
        prevHz=hz;
      }
      near(w.state().passes[0].camera.position.y,400);
      if(lift===0) {
        near(w.state().uniforms.waterLevel.value,0);
        near(w.state().visible.root.position.y,0);
      } else {
        assert.ok(w.state().visible.root.position.y>1,`cancel ${label} lost lift`);
        assert.ok(w.state().uniforms.waterLevel.value>1,`cancel ${label} lost lifted waterLevel`);
      }
      assert.equal(w.stage.changing,false);
    }

    {
      w.stage.restart();
      let prevHz=null;
      for(let f=0;f<240;f++) {
        w.stage.frame(cfg,cfg.seat,Math.min(1,f/129),f/60,true,f===0 ? 0 : 1000/60,{inspect:f>=140,angle:0,lift:0,spread:0});
        const cur=w.state();
        const hz=hzOf(w);
        if(f<140) {
          near(cur.uniforms.waterLevel.value,0);
          near(cur.passes[0].camera.position.y,400);
        } else {
          const step=hz-prevHz;
          assert.ok(step>=-1e-4 && step<=4.5,`toggle f=${f} step ${step}`);
          if(f===140) assert.ok(Math.abs(cur.passes[0].camera.position.y-400)<.5,'Overview->Detail toggle snapped on first step');
          if(f>=222) assert.ok(Math.abs(step)<1e-4,`toggle settle step at f=${f}: ${step}`);
        }
        prevHz=hz;
      }
    }

    {
      w.stage.restart();
      w.stage.entryPose={cut:0,direction:1,current:1,blendPending:false,sea:1};
      w.stage.frame(cfg,cfg.seat,0,0,true,0,{inspect:true,angle:0,lift:0,spread:0});
      assert.equal(w.stage.inspected,0);
      assert.ok(w.state().passes[0].camera.position.y<310);
      w.stage.inspected=0;
      near(w.state().visible.root.position.y,0);
      w.stage.frame(cfg,cfg.seat,0,0,true,0,{inspect:false,angle:0,lift:0,spread:0});
      near(w.state().passes[0].camera.position.y,400);
      near(w.state().uniforms.waterLevel.value,0);
      assert.equal(w.stage.changing,false);
    }

    const flatCfg={...cfg,mode:'flat',tabletop:false};
    w.stage.restart();
    w.stage.frame(flatCfg,flatCfg.seat,0,0,true,0,{inspect:true,angle:0,lift:0,spread:0});
    near(w.state().visible.root.position.y,0);

    w.stage.restart();
    for(let f=0;f<80;f++) {
      w.stage.frame(flatCfg,flatCfg.seat,Math.min(1,f/129),f/60,true,f===0 ? 0 : 1000/60,{inspect:f<20,angle:0,lift:0,spread:0});
      if(f>=36) assert.equal(w.stage.changing,false,`flat cancel stuck changing at f=${f}`);
    }

    const unfoldedCfg={...cfg,mode:'duo',tabletop:false};
    w.stage.restart();
    for(let f=0;f<80;f++) {
      w.stage.frame(unfoldedCfg,unfoldedCfg.seat,Math.min(1,f/129),f/60,true,f===0 ? 0 : 1000/60,{inspect:f<20,angle:0,lift:.5,spread:0});
      if(f===0) assert.ok(w.state().visible.root.position.y>1,'unfolded duo applied tabletop sea hold');
      if(f>=36) assert.equal(w.stage.changing,false,`unfolded cancel stuck changing at f=${f}`);
    }

    {
      w.stage.restart();
      let prevHz=settle(w);
      w.stage.set(heatDay,heatDay.items[3].id,'cinematic',true,'exhibit',1);
      for(let f=0;f<35;f++) {
        if(f===6) w.stage.set(beams,beams.items[0].id,'cinematic',true,'exhibit',1);
        const p=f<6 ? Math.min(1,f/108) : Math.min(1,(f-6)/108);
        w.stage.frame(cfg,cfg.seat,p,(150+f)/60,true,1000/60,{inspect:true,angle:0,lift:0,spread:0});
        if(anchoredSea(w.state().visible)) {
          const hz=hzOf(w);
          assert.ok(Math.abs(hz-prevHz)<=.1,`revcut150 f=${f} step ${Math.abs(hz-prevHz)}`);
          prevHz=hz;
        }
      }
    }

    {
      w.stage.restart();
      w.stage.set(heat,heat.items[3].id,'cinematic',true,'entry',1);
      let prevHz=settle(w), hz3=null, hz9=null, frozenSteps=0;
      w.stage.set(heatDay,heatDay.items[3].id,'cinematic',true,'exhibit',1);
      for(let f=0;f<25;f++) {
        if(f===10) w.stage.set(beams,beams.items[0].id,'cinematic',true,'exhibit',1);
        const p=f<10 ? Math.min(1,f/108) : Math.min(1,(f-10)/108);
        w.stage.frame(cfg,cfg.seat,p,(150+f)/60,true,1000/60,{inspect:f<4,angle:0,lift:0,spread:0});
        if(anchoredSea(w.state().visible)) {
          const hz=hzOf(w);
          if(f===3) hz3=hz;
          if(f===9) hz9=hz;
          if(f>=11) {
            assert.ok(Math.abs(hz-prevHz)<=.15,`heatCutCancelToSkyline deferred=false f=${f} step ${Math.abs(hz-prevHz)}`);
            frozenSteps++;
          }
          prevHz=hz;
        }
      }
      assert.ok(hz3-hz9>2 && frozenSteps>=10,`heatCutCancelToSkyline deferred=false decay=${hz3-hz9} frozen=${frozenSteps}`);
    }

    {
      w.stage.restart();
      w.stage.set(heat,heat.items[3].id,'cinematic',true,'entry',1);
      let prevHz=settle(w), minHz=Infinity;
      w.stage.set(beams,beams.items[0].id,'cinematic',true,'exhibit',1);
      for(let f=0;f<45;f++) {
        if(f===6) w.stage.set(heat,heat.items[3].id,'cinematic',true,'exhibit',-1);
        if(f===18) w.stage.set(beams,beams.items[0].id,'cinematic',true,'exhibit',1);
        const base=f<6 ? 0 : f<18 ? 6 : 18;
        w.stage.frame(cfg,cfg.seat,Math.min(1,(f-base)/108),(150+f)/60,true,1000/60,{inspect:true,angle:0,lift:0,spread:0});
        if(anchoredSea(w.state().visible)) {
          const hz=hzOf(w);
          assert.ok(Math.abs(hz-prevHz)<=15,`doubleReversal f=${f} step ${Math.abs(hz-prevHz)}`);
          minHz=Math.min(minHz,hz);
          prevHz=hz;
        }
      }
      assert.ok(minHz<565,`doubleReversal failed to unwind: ${minHz}`);
    }
  });

  let curDefer=openingWorld(heat,size);
  try {
    const stepDefer=(targetChart,targetStyle,reason,preWarmOn,runFn)=>{
      curDefer.stage.restart();
      const next=openingWorld(null,size);
      try {
        runFn(curDefer,next,targetChart,targetStyle,reason,preWarmOn);
      } catch(e) {
        next.dispose();
        throw e;
      }
      curDefer.dispose();
      curDefer=next;
    };

    for(const [label,targetChart,targetStyle,reason] of [['defer-exhibit',heatDay,'cinematic','exhibit'],['defer-style',heat,'mechanical','style']]) {
      stepDefer(targetChart,targetStyle,reason,true,(depart,next)=>{
        let prevHz=settle(depart);
        depart.stage.set(targetChart,targetChart.items[3].id,targetStyle,true,reason,1,true);
        const exitPose=depart.stage.exitPose;
        assert.ok(exitPose && exitPose.cut>0,`${label} missing exitPose`);
        next.stage.set(targetChart,targetChart.items[3].id,targetStyle,true,reason,1);
        next.stage.inspected=depart.stage.inspected;
        next.stage.entryPose=exitPose;
        next.stage.frame(cfg,cfg.seat,1,2.5,true,500,{inspect:true,angle:0,lift:0,spread:0});
        let active=depart, swapped=false;
        for(let f=0;f<120;f++) {
          const p=Math.min(1,f/108);
          if(!swapped && p>=exitPose.cut) {
            next.stage.inspected=active.stage.inspected;
            next.stage.entryPose=active.stage.exitPose;
            active=next;
            swapped=true;
          }
          active.stage.frame(cfg,cfg.seat,p,(150+f)/60,true,1000/60,{inspect:true,angle:0,lift:0,spread:0});
          const hz=hzOf(active);
          assert.ok(Math.abs(hz-prevHz)<1e-2,`${label} f=${f} swapped=${swapped} step ${Math.abs(hz-prevHz)}`);
          prevHz=hz;
        }
      });
    }

    for(const revAt of [6,15]) {
      stepDefer(heat,'cinematic','exhibit',true,(depart,next)=>{
        let prevHz=settle(depart), swapped=false, swapStep=null, armed=false;
        depart.stage.set(beams,beams.items[0].id,'cinematic',true,'exhibit',1,true);
        const exitCut=depart.stage.exitPose.cut;
        let active=depart;
        for(let f=0;f<revAt+35;f++) {
          if(f===revAt) {
            depart.stage.set(heat,heat.items[3].id,'cinematic',true,'exhibit',-1,true);
            next.stage.set(heat,heat.items[3].id,'cinematic',true,'exhibit',-1);
            next.stage.inspected=depart.stage.inspected;
            next.stage.entryPose=depart.stage.exitPose;
            next.stage.frame(cfg,cfg.seat,1,2.5,true,500,{inspect:true,angle:0,lift:0,spread:0});
            armed=true;
          }
          const p=f<revAt ? Math.min(1,f/108) : Math.min(1,(f-revAt)/108);
          const justSwapped=armed && !swapped && p>=exitCut;
          if(justSwapped) {
            next.stage.inspected=depart.stage.inspected;
            next.stage.entryPose=depart.stage.exitPose;
            active=next;
            swapped=true;
          }
          active.stage.frame(cfg,cfg.seat,p,(150+f)/60,true,1000/60,{inspect:true,angle:0,lift:0,spread:0});
          const hz=hzOf(active);
          const step=Math.abs(hz-prevHz);
          if(f===revAt) assert.ok(step<=.1,`reversal deferred=true revAt=${revAt} jumped at reversal: ${step}`);
          if(justSwapped) swapStep=step;
          assert.ok(step<=15,`reversal deferred=true revAt=${revAt} f=${f} step ${step}`);
          if(f>revAt+24) assert.ok(step<=4.5,`reversal deferred=true revAt=${revAt} post-swap f=${f} step ${step}`);
          prevHz=hz;
        }
        assert.ok(swapStep!==null && swapStep<=.1,`reversal deferred=true revAt=${revAt} swapStep ${swapStep}`);
      });
    }

    stepDefer(heat,'cinematic','exhibit',true,(depart,next)=>{
      let prevHz=null, swapped=false, armed=false;
      for(let f=0;f<30;f++) {
        depart.stage.frame(cfg,cfg.seat,Math.min(1,f/129),f/60,true,f===0 ? 0 : 1000/60,{inspect:true,angle:0,lift:0,spread:0});
        prevHz=hzOf(depart);
      }
      depart.stage.set(beams,beams.items[0].id,'cinematic',true,'exhibit',1,true);
      const exitCut=depart.stage.exitPose.cut;
      let active=depart;
      for(let f=0;f<45;f++) {
        if(f===6) {
          depart.stage.set(heat,heat.items[3].id,'cinematic',true,'exhibit',-1,true);
          next.stage.set(heat,heat.items[3].id,'cinematic',true,'exhibit',-1);
          next.stage.inspected=depart.stage.inspected;
          next.stage.entryPose=depart.stage.exitPose;
          next.stage.frame(cfg,cfg.seat,1,1,true,500,{inspect:true,angle:0,lift:0,spread:0});
          armed=true;
        }
        const p=f<6 ? Math.min(1,f/108) : Math.min(1,(f-6)/108);
        if(armed && !swapped && p>=exitCut) {
          next.stage.inspected=depart.stage.inspected;
          next.stage.entryPose=depart.stage.exitPose;
          active=next;
          swapped=true;
        }
        active.stage.frame(cfg,cfg.seat,p,(30+f)/60,true,1000/60,{inspect:true,angle:0,lift:0,spread:0});
        const hz=hzOf(active);
        assert.ok(Math.abs(hz-prevHz)<1e-2,`rev30 deferred=true f=${f} step ${Math.abs(hz-prevHz)}`);
        prevHz=hz;
      }
    });

    stepDefer(heatDay,'cinematic','exhibit',false,(depart,next)=>{
      let prevHz=settle(depart,false);
      for(let f=0;f<20;f++) {
        depart.stage.frame(cfg,cfg.seat,1,(2+f)/60,true,1000/60,{inspect:true,angle:0,lift:0,spread:0});
        prevHz=hzOf(depart);
      }
      depart.stage.set(heatDay,heatDay.items[3].id,'cinematic',true,'exhibit',1,true);
      const exitPose=depart.stage.exitPose;
      next.stage.set(heatDay,heatDay.items[3].id,'cinematic',true,'exhibit',1);
      next.stage.inspected=depart.stage.inspected;
      next.stage.entryPose=exitPose;
      next.stage.frame(cfg,cfg.seat,1,2,true,500,{inspect:false,angle:0,lift:0,spread:0});
      let active=depart, swapped=false;
      for(let f=0;f<60;f++) {
        const p=Math.min(1,f/108);
        const justSwapped=!swapped && p>=exitPose.cut;
        if(justSwapped) {
          next.stage.inspected=active.stage.inspected;
          next.stage.entryPose=active.stage.exitPose;
          active=next;
          swapped=true;
        }
        active.stage.frame(cfg,cfg.seat,p,(22+f)/60,true,1000/60,{inspect:true,angle:0,lift:0,spread:0});
        const hz=hzOf(active);
        const step=Math.abs(hz-prevHz);
        if(justSwapped) assert.ok(step<=.1,`midToggleDefer swap snapped: ${step}`);
        assert.ok(step<=4.5,`midToggleDefer f=${f} step ${step}`);
        prevHz=hz;
      }
    });

    stepDefer(heat,'cinematic','exhibit',false,(depart,next)=>{
      let prevHz=settle(depart), endHz=null, swapped=false;
      depart.stage.set(heat,heat.items[3].id,'cinematic',true,'exhibit',1,true);
      const exitPose=depart.stage.exitPose;
      next.stage.set(heat,heat.items[3].id,'cinematic',true,'exhibit',1);
      next.stage.inspected=depart.stage.inspected;
      next.stage.entryPose=exitPose;
      next.stage.frame(cfg,cfg.seat,1,2.5,true,500,{inspect:false,angle:0,lift:0,spread:0});
      let active=depart;
      for(let f=0;f<80;f++) {
        const p=Math.min(1,f/108);
        if(!swapped && p>=exitPose.cut) {
          next.stage.inspected=active.stage.inspected;
          next.stage.entryPose=active.stage.exitPose;
          active=next;
          swapped=true;
        }
        active.stage.frame(cfg,cfg.seat,p,(150+f)/60,true,1000/60,{inspect:f<6,angle:0,lift:0,spread:0});
        const hz=hzOf(active);
        assert.ok(Math.abs(hz-prevHz)<=6,`heatCutCancelMidExit deferred=true f=${f} step ${Math.abs(hz-prevHz)}`);
        prevHz=hz;
        endHz=hz;
      }
      assert.ok(endHz<565,`heatCutCancelMidExit deferred=true did not unwind: ${endHz}`);
    });

    curDefer.stage.restart();
    {
      let prevHz=settle(curDefer), peak=0, endHz=null;
      curDefer.stage.set(skyline,skyline.items[0].id,'cinematic',true,'exhibit',1,true);
      const cut=curDefer.stage.exitPose.cut;
      for(let f=0;f<30;f++) {
        const p=Math.min(1,f/108);
        if(p>=cut) break;
        curDefer.stage.frame(cfg,cfg.seat,p,(150+f)/60,true,1000/60,{inspect:true,angle:0,lift:0,spread:0});
        const hz=hzOf(curDefer);
        peak=Math.max(peak,Math.abs(hz-prevHz));
        endHz=hz;
        prevHz=hz;
      }
      assert.ok(peak<=15 && endHz<565,`defer skyline unwind peak=${peak} end=${endHz}`);
    }
  } finally {
    curDefer.dispose();
  }

  withWorld(heat,size,w=>{
    let prevHz=settle(w), hz3=null, hz9=null, frozenSteps=0;
    w.stage.set(heatDay,heatDay.items[3].id,'cinematic',true,'exhibit',1,true);
    for(let f=0;f<25;f++) {
      if(f===10) w.stage.set(beams,beams.items[0].id,'cinematic',true,'exhibit',1,true);
      const p=f<10 ? Math.min(1,f/108) : Math.min(1,(f-10)/108);
      if(w.stage.exitPose && p>=w.stage.exitPose.cut) break;
      w.stage.frame(cfg,cfg.seat,p,(150+f)/60,true,1000/60,{inspect:f<4,angle:0,lift:0,spread:0});
      if(anchoredSea(w.state().visible)) {
        const hz=hzOf(w);
        if(f===3) hz3=hz;
        if(f===9) hz9=hz;
        if(f>=11) {
          assert.ok(Math.abs(hz-prevHz)<=.15,`heatCutCancelToSkyline deferred=true f=${f} step ${Math.abs(hz-prevHz)}`);
          frozenSteps++;
        }
        prevHz=hz;
      }
    }
    assert.ok(hz3-hz9>2 && frozenSteps>=10,`heatCutCancelToSkyline deferred=true decay=${hz3-hz9} frozen=${frozenSteps}`);
  });

  const label=(_,w,h)=>new THREE.Mesh(new THREE.PlaneGeometry(w,h));
  const textures={acquire:()=>null,dispose(){}};
  {
    const rig=assembly(heat,heat.items[3].id,'cinematic',true,label,textures);
    try {
      rig.phase.config=cfg;
      rig.phase.folded=true;
      rig.stance={width:1,turn:0};
      const tower=rig.root.getObjectByName('Lighthouse');
      tower.position.y=.5;
      tower.updateMatrix();
      tower.quaternion.setFromAxisAngle(new THREE.Vector3(1,0,0),.25);
      const qBefore=tower.quaternion.clone();
      const view=locationView(rig);
      view.place(0,true,1);
      assert.ok(tower.quaternion.angleTo(qBefore)<1e-6,'place(0) leaked settled quaternion');
      near(tower.matrix.elements[13],.5);

      const resetRoot=()=>{
        rig.root.position.set(0,0,26);
        rig.root.scale.setScalar(1);
        rig.root.rotation.y=0;
      };
      resetRoot();
      view.place(.5,true,0);
      const y0=rig.root.position.y, z0=rig.root.position.z;
      resetRoot();
      view.place(.5,true,1e-4);
      assert.ok(Math.abs(rig.root.position.y-y0)<.01,`place discontinuous in hold at 0+: ${y0} vs ${rig.root.position.y}`);
      assert.ok(Math.abs(rig.root.position.z-z0)<.01,`place z discontinuous in hold at 0+: ${z0} vs ${rig.root.position.z}`);
      resetRoot();
      view.place(0,true,.5);
      const yHalf=rig.root.position.y;
      resetRoot();
      view.place(0,true,1);
      assert.ok(Math.abs(yHalf-.5*rig.root.position.y)<1e-4,`place(0,true,0.5) not linear: ${yHalf} vs ${.5*rig.root.position.y}`);
      near(seaRate(true,100),70/1360);
      near(seaRate(false,100),70/940);

      rig.root.rotation.y=1.2;
      rig.phase.closeup=0;
      rig.phase.poseSubject();
      const tiltAxis=new THREE.Vector3(0,1,0).applyQuaternion(tower.quaternion);
      assert.ok(Math.abs(tiltAxis.x)>0.02,`poseSubject ignored live root yaw (${tiltAxis.x})`);
    } finally {
      rig.dispose();
    }
  }
  for(const kind of ['skyline','columns','ribbon','ring','stack','beams','deck']) {
    const chart=exhibit(kind);
    withWorld(chart,size,other=>{
      other.stage.frame(cfg,cfg.seat,0,0,true,0,{inspect:true,angle:0,lift:0,spread:0});
      const rig=other.state().visible;
      if(!anchoredSea(rig)) {
        assert.equal(rig.phase.settledSubject,undefined);
        const ins=inspection();
        ins.advance(rig,true,0);
        assert.equal(ins.sea,0);
        near(other.state().passes[0].camera.position.y,400);
      }
    });
  }
});
