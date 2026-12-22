import * as THREE from 'three';
import { assemble, craft, loft, unlit } from './craft.js';
import { layers } from './crossing.js';
import { farmMesh, glass, metal, plank, tire } from './farm-mesh.js';
import { tractorPose } from './farm-ground.js';
import { farmBench, groundHeight } from './farm-relief.js';
import { axles, tractor, tractorBody, tractorWheel } from './farm-tractor.js';
import { glassAcross, glassUp, seenAt, stagedRoute, visitor } from './frame-flight.js';
import { scenery } from './scenery.js';
import { funnelAxisAt, funnelPath } from './squall-field.js';
import { stormFlash } from './wheat.js';

const {PI,atan2,cos,max,sin}=Math;
const {degToRad,lerp,smoothstep}=THREE.MathUtils;
const middle=1.1,beat=1.2,standing=THREE.MathUtils.radToDeg(tractorPose.yaw);
const daylight=new THREE.Vector3(-.787766,.512522,-.341681);
const light={sun:daylight.toArray(),key:[2.63,1.63,.74],sky:[.594,.703,.874],ground:[.503,.401,.36],axis:[0,0,1]};
const parked=(turns=0,pitch=0,roll=0)=>({pose:[standing+360*turns,pitch,roll,0]});
const aloft=(side,height,lead,millimetres,...turns)=>seenAt(side,height,lead,millimetres,...turns,1);
const wide=[
  parked(1),parked(1),parked(1,-5),aloft(92,-22,84,2.9,380,-14,4),aloft(80,15,66,2.4,358,-14,10),
  aloft(82,38,34,2.5,328,-8,12),aloft(81,52,-10,3,293,0,10),aloft(66,60,-30,3.4,255,8,4),aloft(47,58,-22,3.8,222,8,-6),aloft(35,59,8,4.8,192,2,-12),
  aloft(30,56,36,5.7,161,-10,-10),aloft(31,80,58,6.5,129,-8,-8),aloft(34,69,65,8.4,96,-6,9),aloft(40,75,57,8.1,86,-7,4),aloft(48,70,66,9.1,107,-10,2),
  aloft(59,71,76,8.6,93,-6,2),aloft(74,66,65,6.7,74,0,6),aloft(89,42,73,5,55,2,7),aloft(98,11,80,3.6,43,2,4),aloft(100,-16,82,3,34,-4,0),
  parked(0,-3),parked(),parked(),parked(),parked(),parked(),parked(),parked(),parked(),parked()];
const close=[
  parked(1),parked(1),parked(1,-5),aloft(62,-52,108,2.9,380,-14,4),aloft(65,-21,88,2.9,358,-18,10),
  aloft(72,8,50,3,328,-12,12),aloft(87,32,0,3.2,293,0,10),aloft(102,48,-30,3.6,255,8,4),aloft(97,60,-34,4,222,8,-6),aloft(77,60,-14,5,192,2,-12),
  aloft(59,62,30,6.2,171,2,-6),aloft(47,76,60,7,159,4,-4),aloft(43,73,58,8.4,136,-2,-11),aloft(43,69,66,9.2,106,13,12),aloft(46,73,55,7.8,92,6,2),
  aloft(55,76,63,7.8,88,-2,-2),aloft(67,57,72,6,74,0,2),aloft(74,18,80,4.5,65,2,7),aloft(69,-18,96,3.6,48,2,4),aloft(62,-48,104,3,34,-4,0),
  parked(0,-3),parked(),parked(),parked(),parked(),parked(),parked(),parked(),parked(),parked()];
const period=beat*wide.length;

function generator(seed) {
  return ()=>(seed=seed*16807%2147483647)/2147483647;
}

function roundTreads({position,normal,surface,tint},[x,y]) {
  const outward=new THREE.Vector3(),flat=new THREE.Vector3();
  for (let i=0;i<position.count;i++) {
    flat.fromBufferAttribute(normal,i);
    if (surface.getW(i)!==tire.relief || Math.abs(flat.z)>.6) continue;
    outward.set(position.getX(i)-x,position.getY(i)-y,0).normalize();
    const facing=outward.dot(flat);
    if (Math.abs(facing)>.9) continue;
    normal.setXYZ(i,...outward.addScaledVector(flat,facing<0 ? -.4 : .4).normalize());
    tint.setXYZ(i,.4*tint.getX(i),.4*tint.getY(i),.4*tint.getZ(i));
  }
}

function painted(random,build,{hub,...extra}={}) {
  const mesh=farmMesh(random);
  build(mesh);
  const shape=mesh.geometry().toNonIndexed(),{tint,finish,surface}=shape.attributes;
  shape.computeVertexNormals();
  if (hub) roundTreads(shape.attributes,hub);
  const sheen=i=>finish.getX(i)===glass ? 1.9 : finish.getX(i)!==metal ? 0 : surface.getW(i)===tire.relief ? -.05 : -.16;
  const mud=[.19,.105,.055];
  return {shape,at:[0,-middle,0],paint(x,y,z,i) {
    const caked=finish.getX(i)===metal ? .5*(1-smoothstep(y,.1,1.5)) : 0;
    return [...[tint.getX(i),tint.getY(i),tint.getZ(i)].map((value,k)=>lerp(value*(finish.getX(i)===metal ? .6 : 1),mud[k],caked)),sheen(i)];
  },...extra};
}

function fittings({box,random}) {
  const iron=0x504439,cream=0xe7c994,brass=0xffb754,dark=0x2b1712,rust=0x944321,straw=[0xd59f3e,0xe8bb5a,0xb68a38];
  const part=(x,y,z,w,h,d,color,tilt=0,finish=metal)=>box(x,y,z,w,h,d,color,tilt,0,finish);
  for (const x of [-1.42,-.52]) part(x,1.912,0,.022,.014,.4,dark);
  part(-1.72,1.95,0,.13,.09,.13,iron);
  part(-.18,1.93,0,.17,.05,.17,brass);
  part(-2.075,1.815,0,.02,.075,.36,brass);
  part(.16,1.93,0,.05,.27,.52,iron,-.5);
  part(2.02,.42,0,.95,.07,.17,iron);
  part(1.8,1.13,0,.8,.055,.055,iron,.32);
  part(2.42,.57,0,.075,.075,.82,iron);
  part(1.43,.76,0,.11,.27,.33,rust);
  part(-.32,.85,-.63,.52,.21,.2,rust);
  part(-.32,.965,-.63,.54,.025,.22,cream);
  for (const side of [-1,1]) {
    part(.19,1.965,side*.13,.03,.12,.12,cream,-.5);
    part(1.92,.63,side*.3,1.02,.075,.085,iron,-.13);
    part(1.75,.93,side*.34,.05,.62,.05,iron,.2);
    part(1.79,1.77,side*.92,.05,.13,.2,0xff2a16,.5,glass);
    part(1.76,1.77,side*.92,.05,.17,.24,iron,.5);
    part(.6,1.93,side*.17,.032,.52,.032,iron,-.22+.1*side);
    part(.66+.02*side,2.2,side*.17,.085,.085,.085,dark);
    for (const x of [-1.42,-.52]) part(x,1.5,side*.531,.022,.34,.012,dark);
  }
  for (let i=0;i<34;i++) part(-2.2+.3*random(),.86+.26*random(),1.3*(random()-.5),.35+.5*random(),.02,.022,straw[i%3],2.4*(random()-.5),plank);
}

function solid() {
  const random=generator(4127),wheels=[];
  for (const side of [-1,1]) for (const [i,axle] of axles.entries())
    wheels.push(painted(random,mesh=>tractorWheel(mesh,side,axle,[30,22][i]),{hub:[axle.x,axle.radius*1.034],spin:[axle.x,axle.radius*1.034-middle,0,axles[0].radius/axle.radius]}));
  const soil=Array.from({length:44},(_,i)=>{
    const axle=axles[i%3 ? 0 : 1],side=i%2 ? 1 : -1,a=PI*(1.1+.8*random()),grain=.07+.1*random()**2;
    return {shape:new THREE.OctahedronGeometry(grain,0).scale(1.2,.8,1),grain,color:['#4e3625','#5f422c','#6b4a2c','#7c5432'][i%4],
      at:[axle.x+axle.radius*cos(a),axle.radius*(1.034+sin(a))-middle,side*(.889+axle.width*(random()-.5))],fly:[.9*(random()-.2),.2*random(),.8*(random()-.5),random()]};
  });
  return assemble([painted(random,tractorBody),painted(random,fittings),...wheels,...soil]);
}

const lens=[-1.96,1.564-middle,.592],throwOf=3.6;

function headlights() {
  const reach=[0,.12,.3,.5,.7,.85,1],cone=side=>loft(reach.map(t=>Array.from({length:14},(_,i)=>{
    const a=2*PI*i/14,r=.08+.62*t;
    return [lens[0]-throwOf*t,lens[1]-.5*t+r*sin(a),side*(lens[2]+.2*t)+r*cos(a)];
  })));
  const fading=x=>[-2.2,.55*max(0,1+(x-lens[0])/throwOf)**1.7];
  return assemble([-1,1].flatMap(side=>[
    {shape:cone(side),color:'#ffd79a',glow:.5,cover:fading},
    {shape:new THREE.SphereGeometry(.3,12,8),at:[lens[0]-.02,lens[1],side*lens[2]],color:'#ffca7a',glow:.7,cover:[-5,1]},
  ]));
}

function emptied(farm) {
  const model=farmMesh(()=>.5);
  tractor(model);
  const own=model.geometry().attributes.position,all=farm.attributes.position,near=(i,j)=>['getX','getY','getZ'].every(axis=>Math.abs(all[axis](i)-own[axis](j))<1e-4);
  let start=0;
  while (start+own.count<all.count && !(near(start,0) && near(start+own.count-1,own.count-1))) start++;
  const yard=new THREE.BufferGeometry();
  for (const [name,values] of Object.entries(farm.attributes)) yard.setAttribute(name,values);
  yard.setIndex(new THREE.BufferAttribute(farm.index.array.filter(i=>i<start || i>=start+own.count),1));
  return yard;
}

const storeys=14,around=14,storey=4,maskUp=75,maskAcross=126;

function sightThroughGlass({phase,root}) {
  const corners=[[-1,1],[1,1],[1,-1],[-1,-1]].map(([side,up])=>({side,up,at:new THREE.Vector3()}));
  const eye=new THREE.Vector3(),heart=new THREE.Vector3(),across=new THREE.Vector3(),lid=new THREE.Plane(),walls=[new THREE.Plane(),new THREE.Plane()];
  const through=(plane,from,to)=>{
    plane.setFromCoplanarPoints(eye,corners[from].at,corners[to].at);
    if (plane.distanceToPoint(heart)>0) plane.negate();
  };
  return {lid,walls,across,
    settle(glass) {
      for (const {side,up,at} of corners) glass.seen(side*maskAcross/glassAcross,up*maskUp/glassUp,0,at);
      glass.seen(0,0,0,heart);
      across.subVectors(corners[1].at,corners[0].at).normalize();
    },
    look() {
      root.worldToLocal(eye.setFromMatrixPosition(phase.passes[0].camera.matrixWorld));
      through(lid,0,1);
      through(walls[0],3,0);
      through(walls[1],1,2);
    }};
}

function funnelCore() {
  const ring=Array.from({length:around},(_,i)=>[cos(2*PI*i/around),0,sin(2*PI*i/around)]);
  const core=craft('Funnel core',assemble([{shape:loft(Array.from({length:storeys},(_,i)=>ring.map(([x,,z])=>[x,i*storey,z]))),cover:[1,0]}]),unlit,{clear:true,depthWrite:true});
  core.renderOrder=layers.roaming-.005;
  core.frustumCulled=false;
  core.raycast=()=>{};
  core.userData.light=true;
  const {position}=core.geometry.attributes,unit=position.array.slice();
  const rings=Array.from({length:storeys},()=>({x:0,y:0,z:0,radius:0})),above=new THREE.Vector3(),below=new THREE.Vector3();
  const at=(i,{x,y,z,radius},out)=>out.set(x+radius*unit[i],y,z+radius*unit[i+2]);
  return {core,follow(seconds,bank,swell,{lid,walls,across}) {
    rings.forEach((ring,k)=>{
      const y=k*storey,h=y/funnelPath.height,[x,z]=funnelAxisAt(y,seconds);
      ring.x=x+bank.x*y;
      ring.y=y*(1+bank.y);
      ring.z=z+bank.z*y;
      ring.radius=.8*swell*(3.9+h*(7.8+12.5*h*h));
    });
    for (let i=0;i<unit.length;i+=3) {
      let k=unit[i+1]/storey;
      at(i,rings[k],above);
      for (let over=lid.distanceToPoint(above);over>0 && k>0;) {
        const under=lid.distanceToPoint(at(i,rings[--k],below));
        above.lerp(below,under>0 ? 1 : over/(over-under));
        over=under;
      }
      for (const wall of walls) {
        const past=wall.distanceToPoint(above);
        if (past>0) above.addScaledVector(across,-past/wall.normal.dot(across));
      }
      above.toArray(position.array,i);
    }
    position.needsUpdate=true;
  }};
}

function groundShade() {
  const reach=[0,.35,.6,.8,1],strength=[1,.92,.62,.25,0];
  const disc=loft(reach.map(r=>Array.from({length:18},(_,i)=>[1.9*r*cos(PI*i/9),0,1.25*r*sin(PI*i/9)])));
  const mesh=craft('Tractor shade',assemble([{shape:disc,color:'#000000',cover:(x,y,z)=>[1,.62*strength[reach.findIndex(r=>Math.hypot(x/1.9,z/1.25)<r+.01)]]}]),unlit,{clear:true});
  mesh.renderOrder=layers.growth;
  mesh.frustumCulled=false;
  mesh.raycast=()=>{};
  mesh.userData.light=true;
  const {position,veil}=mesh.geometry.attributes,flat=position.array.slice(),dense=veil.array.slice();
  return {mesh,follow({x,y,z},yaw) {
    const height=max(0,y-middle-farmBench),fade=1-smoothstep(height,1,8),spread=1+.09*height,c=cos(yaw),s=sin(yaw);
    const east=x+height*daylight.x/-daylight.y,south=z+height*daylight.z/-daylight.y;
    mesh.visible=fade>0;
    for (let i=0;i<flat.length;i+=3) {
      const u=spread*flat[i],v=spread*flat[i+2],px=east+c*u+s*v,pz=south-s*u+c*v;
      position.array[i]=px;
      position.array[i+1]=groundHeight(px,pz)+.07;
      position.array[i+2]=pz;
      veil.array[i+1]=dense[i+1]*fade;
    }
    position.needsUpdate=veil.needsUpdate=true;
  }};
}

export function stormTractor(kit) {
  const route=stagedRoute(kit.phase,{wide,close,home:(_,i,out)=>out.set(tractorPose.x,farmBench+middle,tractorPose.z)});
  const now={spot:new THREE.Vector3(),size:1,pose:[0,0,0,0]},angles=new THREE.Euler(0,0,0,'YZX'),turned=new THREE.Quaternion();
  const sight=sightThroughGlass(kit);
  const path={settle(glass) {
    route.settle(glass);
    sight.settle(glass);
  },along:(part,out)=>out.copy(route.sample(part*wide.length,now))};
  let farm,whole,yard,machine,funnel,shade;
  function build() {
    farm=kit.root.getObjectByName('Wind damage');
    whole=farm.geometry;
    yard=emptied(whole);
    kit.release?.(()=>yard.dispose());
    funnel=funnelCore();
    shade=groundShade();
    kit.root.add(funnel.core,shade.mesh);
    machine=craft('Tractor in the storm',scenery('prairie/tractor',solid),light);
    machine.add(craft('Tractor lights',scenery('prairie/headlights',headlights),light,{clear:true,uniforms:machine.material.uniforms}));
    return machine;
  }
  const away=part=>smoothstep(part*wide.length,1.6,3)*(1-smoothstep(part*wide.length,19,20.5));
  visitor(kit,build,{path,period,size:1,sun:daylight,
    lamp:{at:[-2.6,.45,0],color:[1,.72,.36],level:(seconds,part)=>1.5*away(part)},
    steer(node,{part,seconds,round,upright}) {
      const {uniforms}=node.material,rise=farm.material.uniforms.rise.value,flash=stormFlash(seconds);
      route.sample(part*wide.length,now);
      const [yaw,pitch,roll,free]=now.pose,lift=away(part);
      node.scale.setScalar(now.size);
      node.scale.y*=lerp(rise,1,free);
      node.position.y-=middle*(1-rise)*(1-free);
      angles.set(degToRad(roll)+.03*free*sin(1.1*seconds),degToRad(yaw)+free*2*atan2(upright.y,upright.w),degToRad(pitch)+.04*free*sin(.8*seconds)+.012*sin(9*seconds)*lift*(1-free));
      node.quaternion.copy(upright).invert().multiply(turned.setFromEuler(angles));
      uniforms.turn.value=6*PI*(round+smoothstep(part*wide.length,1.6,20.5));
      uniforms.glow.value=lift*(1+.12*sin(23*seconds)*sin(7*seconds));
      uniforms.spray.value.set(lift>.02 ? seconds/1.5 : 9,1,3.4,lift>.02 ? 1 : -9);
      uniforms.sky.value.set(...light.sky).addScaledVector(bolt,flash);
    }});
  kit.prepareView?.(()=>{
    if (!machine) return;
    const seconds=kit.phase.time.value,beats=seconds/beat%wide.length;
    farm.geometry=machine.visible ? yard : whole;
    const swell=smoothstep(beats,4,5)*(1-smoothstep(beats,10,11));
    funnel.core.visible=machine.visible && swell>0;
    if (funnel.core.visible) {
      sight.look();
      funnel.follow(seconds,kit.phase.stormBank,swell,sight);
    }
    shade.mesh.visible=machine.visible && beats>1 && beats<21;
    if (shade.mesh.visible) shade.follow(machine.position,angles.y);
  });
}

const bolt=new THREE.Vector3(.32,.53,.91);
