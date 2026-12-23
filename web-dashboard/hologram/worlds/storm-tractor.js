import * as THREE from 'three';
import { assemble, craft, loft, unlit } from './craft.js';
import { layers } from './crossing.js';
import { stormFlash } from './farm-clock.js';
import { farmMesh, glass, metal, plank, tire } from './farm-mesh.js';
import { tractorPose } from './farm-ground.js';
import { farmBench, groundHeight } from './farm-relief.js';
import { axles, tractor, tractorBody, tractorWheel } from './farm-tractor.js';
import { glassAcross, glassUp, seenAt, sincePicture, timedPath, visitor } from './frame-flight.js';
import { catwalkLamp } from './granary.js';
import { scenery } from './scenery.js';
import { funnelAxisAt, funnelFadeAt, funnelPath, funnelWidthAt } from './squall-field.js';

const {PI,atan2,cos,exp,floor,hypot,log,max,min,sin,sqrt}=Math;
const {degToRad,lerp,radToDeg,smoothstep}=THREE.MathUtils;
const middle=1.1,beat=1.2,standing=radToDeg(tractorPose.yaw);
const daylight=new THREE.Vector3(-.787766,.512522,-.341681);
const light={sun:daylight.toArray(),key:[2.63,1.63,.74],sky:[.594,.703,.874],ground:[.503,.401,.36],axis:[0,0,1]};
const home=[tractorPose.x,farmBench+middle,tractorPose.z];
const parked=(turns=0,pitch=0)=>({at:home,size:1,pose:[standing+360*turns,pitch,0,0]});
const onTheWay=(x,y,z,size,...turns)=>({at:[x,y,z],size,pose:[...turns,1]});
const aloft=(side,height,lead,millimetres,...turns)=>seenAt(side,height,lead,millimetres,...turns,1);
const wide=[
  parked(1),parked(1),parked(1,-5),onTheWay(27.06,7.96,6.01,1.01,380,-14,4),onTheWay(25.94,14.74,-6.09,.83,358,-14,10),
  onTheWay(27.53,14.48,-18.51,.87,328,-8,12),aloft(81,53,0,3,293,0,10),aloft(66,60,-20,3.4,255,8,4),aloft(47,58,-15,3.8,222,8,-6),aloft(35,59,8,4.8,192,2,-12),
  aloft(30,56,36,5.7,161,-10,-10),aloft(31,80,58,6.5,129,-8,-8),aloft(34,69,65,8.4,96,-6,9),aloft(40,75,57,8.1,86,-7,4),aloft(48,70,66,9.1,107,-10,2),
  aloft(59,71,76,8.6,93,-6,2),aloft(74,66,65,6.7,74,0,6),aloft(89,42,73,5,55,2,7),onTheWay(29.34,14.49,-1.22,1.25,43,2,4),onTheWay(29.59,8.86,4.44,1.04,34,-4,0),
  parked(0,-3),parked(),parked(),parked(),parked(),parked(),parked(),parked(),parked(),parked(),parked()];
const close=[
  parked(1),parked(1),parked(1,-5),onTheWay(28.33,8.94,5.02,.81,380,-14,4),onTheWay(26.35,13.08,-3.81,.81,358,-18,10),
  onTheWay(22.39,13.96,-16.78,.84,328,-12,12),aloft(87,36,0,3.2,293,0,10),aloft(102,48,-30,3.6,255,8,4),aloft(97,60,-34,4,222,8,-6),aloft(77,60,-14,5,192,2,-12),
  aloft(59,62,30,6.2,171,2,-6),aloft(47,76,60,7,159,4,-4),aloft(43,73,58,8.4,136,-2,-11),aloft(43,69,66,9.2,106,13,12),aloft(46,73,55,7.8,92,6,2),
  aloft(55,76,63,7.8,88,-2,-2),aloft(70,57,72,6,74,0,2),aloft(78,18,80,4.5,65,2,7),onTheWay(26.04,13.64,-1.42,1.01,48,2,4),onTheWay(27,9.05,4.17,.84,34,-4,0),
  parked(0,-3),parked(),parked(),parked(),parked(),parked(),parked(),parked(),parked(),parked(),parked()];
const beats=wide.length-1,period=beat*beats;
const summit=catwalkLamp.base+catwalkLamp.height,spare=2,tallness=1.7,straight=cos(.01);
const joining=[[6,5,.35],[7,5,.8],[16,18,.8],[17,18,.35]];

function stormFlight(phase) {
  const flight=wide.map(()=>[...home,1,0,0,0,0]),path=timedPath(flight),since=sincePicture(phase),spot=new THREE.Vector3(),sight=new THREE.Vector3();
  let laidFor,left=false;
  function lay(glass) {
    const zoom=phase.closeup ?? 0,turned=cos(laidFor)<straight,facing=-radToDeg(atan2(sin(laidFor),cos(laidFor))),between=name=>(far,near)=>lerp(far[name],near[name],zoom);
    const [side,height,lead,millimetres,size]=['side','height','lead','millimetres','size'].map(between);
    flight.forEach((row,i)=>{
      const far=wide[i],near=close[i],onItsWay=far.at;
      row[3]=onItsWay ? size(far,near) : millimetres(far,near)/glassAcross*glass.wingspan;
      far.pose.forEach((value,k)=>{ row[4+k]=lerp(value,near.pose[k],zoom); });
      row[4]+=facing*row[7];
      const above=turned ? summit+spare+tallness*row[3] : -Infinity;
      if (onItsWay) {
        spot.set(...far.at.map((value,k)=>lerp(value,near.at[k],zoom)));
        spot.y+=smoothstep(i,2,5)*(1-smoothstep(i,19,20))*max(0,above-spot.y);
      } else {
        glass.seen(side(far,near)/glassAcross,height(far,near)/glassUp,lead(far,near)/glassAcross,spot);
        glass.toward(spot,sight);
        spot.addScaledVector(sight,max(0,above-spot.y)/sight.y);
        row[3]*=lerp(1,(glass.reach-glass.lead(spot))/(glass.reach-lead(far,near)/glassAcross),.5);
      }
      spot.toArray(row);
    });
    if (turned) for (const [i,leg,share] of joining) for (let k=0;k<3;k++) flight[i][k]=lerp(flight[leg][k],flight[i][k],share);
  }
  return {ofScene:true,at:path.at,along:path.getPointAt,settle(glass,seconds,part) {
    const {going}=since(seconds),time=part*beats,swing=phase.swing ?? 0;
    if (!going || time<1 || time>21) [laidFor,left]=[swing,false];
    left ||= swing!==laidFor;
    if (!left) lay(glass);
  }};
}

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

const girth=1.7,faint=.01,flattest=.15,shortest=.25,storey=4,stride=.35,fine=20,widest=2.2;
const billows=[-.3,-.15,0,.15,.3],profile=Array.from({length:fine*widest+2},(_,i)=>[
  billows.reduce((sum,billow)=>sum+1-smoothstep(i/fine-billow,.35,1.03),0)/billows.length,
  billows.reduce((sum,billow)=>sum+smoothstep(billow,0,.36)*(1-smoothstep(i/fine-1.3*billow,.8,1.62)),0)/billows.length]);

function smokeAt(out,height,closeup) {
  if (out>=widest) return 0;
  const flare=smoothstep(height/funnelPath.height,.35,.84),i=floor(fine*out),[core,skirt]=[0,1].map(k=>lerp(profile[i][k],profile[i+1][k],fine*out-i));
  return 3.76*funnelFadeAt(height,closeup)*((1.12-.3*flare)*core+(.25+.28*flare)*skirt);
}

function smokeInFront({phase,root}) {
  const own=new THREE.Matrix4(),[sight,spot,aside,toward,across,away]=Array.from({length:6},()=>new THREE.Vector3());
  const besideAxis=seconds=>{
    const [x,z]=funnelAxisAt(spot.y,seconds);
    return aside.set(spot.x-x,0,spot.z-z).length();
  };
  const alongSight=(start,shift,distance,seconds,closeup,reach=0)=>{
    let veil=0,here=0,near=0,place=0,width=funnelWidthAt(max(0,start.y+shift*toward.y));
    for (let walked=0,step;walked<distance;walked+=step) {
      step=stride*width;
      spot.copy(start).addScaledVector(toward,shift).addScaledVector(sight,walked+step/2);
      if (spot.y>funnelPath.height) break;
      const height=max(0,spot.y),out=besideAxis(seconds);
      width=funnelWidthAt(height);
      const dense=smokeAt(out/width,height,closeup)/width,close=reach && step*smokeAt(max(0,out-reach)/width,height,closeup)/width;
      if (!walked) here=dense;
      veil+=step*dense;
      near+=close;
      place+=close*(walked+step/2);
    }
    return {veil,here,near,place};
  };
  return ({matrix,position,scale,material:{uniforms:{smoke,viewer,stem,rising}}},seconds)=>{
    const closeup=phase.closeup ?? 0,reach=girth*scale.x,distance=sight.subVectors(root.worldToLocal(viewer.value.setFromMatrixPosition(phase.passes[0].camera.matrixWorld)),position).length();
    sight.divideScalar(distance);
    viewer.value.applyMatrix4(own.copy(matrix).invert());
    const centre=alongSight(position,0,distance,seconds,closeup,reach);
    if (!centre.near) return smoke.value.setZ(0);
    spot.copy(position).addScaledVector(sight,centre.place/centre.near);
    const out=besideAxis(seconds),width=funnelWidthAt(spot.y),[x,z]=funnelAxisAt(spot.y+storey,seconds),lean=[x-spot.x,z-spot.z].map((shift,k)=>(shift+(k ? aside.z : aside.x))/storey);
    toward.set(-aside.x,out*out*(funnelWidthAt(spot.y+storey)/width-1)/storey+aside.x*lean[0]+aside.z*lean[1],-aside.z);
    toward.addScaledVector(sight,-toward.dot(sight)).normalize();
    const lines=[centre,...[1,-1].map(side=>alongSight(position,side*reach,distance,seconds,closeup))],[middle,thick,thin]=lines.map(({veil})=>log(max(faint,veil)));
    const curve=min(-flattest,(thick-2*middle+thin)/2),slope=thick-middle-curve,level=max(faint,hypot(toward.x,toward.z));
    const steep=lines.reduce((sum,{here})=>sum+here,0)/lines.reduce((sum,{veil})=>sum+veil,faint),sharp=max(2.5/funnelWidthAt(max(0,position.y)),steep/.9),front=max(1e-4,steep/sharp);
    across.set(toward.x/level,0,toward.z/level);
    away.set(-across.z,0,across.x);
    away.multiplyScalar(away.dot(sight)>0 ? -1 : 1);
    const flat=-away.dot(sight),tilt=sight.y/max(shortest,flat),stretch=flat+tilt*sight.y,broad=reach/level/sqrt(-curve);
    smoke.value.set(broad/scale.x,0,exp(middle-slope*slope/(4*curve))/(1-front),sharp*broad/stretch);
    stem.value.copy(position).addScaledVector(across,-slope/(2*curve)*reach/level).addScaledVector(away,-stretch*log((1-front)/front)/sharp).applyMatrix4(own);
    rising.value.copy(across).multiplyScalar(-toward.y/level).addScaledVector(away,tilt).setY(1);
    const slant=rising.value.length();
    rising.value.transformDirection(own).multiplyScalar(slant);
  };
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
  const {phase}=kit,route=stormFlight(phase),angles=new THREE.Euler(0,0,0,'YZX'),turned=new THREE.Quaternion();
  const coverBySmoke=smokeInFront(kit);
  let farm,whole,yard,machine,shade;
  function build() {
    farm=kit.root.getObjectByName('Wind damage');
    whole=farm.geometry;
    yard=emptied(whole);
    kit.release?.(()=>{ whole.dispose(); yard.dispose(); });
    shade=groundShade();
    kit.root.add(shade.mesh);
    machine=craft('Tractor in the storm',scenery('prairie/tractor',solid),light,{clear:true,depthWrite:true,inSmoke:true});
    machine.renderOrder=layers.roaming;
    machine.add(craft('Tractor lights',scenery('prairie/headlights',headlights),light,{clear:true,inSmoke:true,uniforms:machine.material.uniforms}));
    return machine;
  }
  const away=part=>smoothstep(part*beats,1.6,3)*(1-smoothstep(part*beats,19,20.5));
  visitor(kit,build,{path:route,period,size:[1,1],sun:daylight,
    lamp:{at:[-2.6,.45,0],color:[1,.72,.36],level:(seconds,part)=>1.5*away(part)},
    steer(node,{part,seconds,round,upright}) {
      const {uniforms}=node.material,rise=farm.material.uniforms.rise.value,flash=stormFlash(seconds);
      const [size,yaw,pitch,roll,free]=[3,4,5,6,7].map(column=>route.at(part,column)),lift=away(part);
      node.scale.setScalar(size);
      node.scale.y*=lerp(rise,1,free);
      node.position.y-=middle*(1-rise)*(1-free);
      angles.set(degToRad(roll)+.03*free*sin(1.1*seconds),degToRad(yaw)+free*2*atan2(upright.y,upright.w),degToRad(pitch)+.04*free*sin(.8*seconds)+.012*sin(9*seconds)*lift*(1-free));
      node.quaternion.copy(upright).invert().multiply(turned.setFromEuler(angles));
      uniforms.turn.value=6*PI*(round+smoothstep(part*beats,1.6,20.5));
      uniforms.glow.value=lift*(1+.12*sin(23*seconds)*sin(7*seconds));
      uniforms.spray.value.set(lift>.02 ? seconds/1.5 : 9,1,3.4,lift>.02 ? 1 : -9);
      uniforms.sky.value.set(...light.sky).addScaledVector(bolt,flash);
    },
    attend:(node,{seconds})=>coverBySmoke(node,seconds)});
  kit.prepareView?.(()=>{
    if (!machine) return;
    const seconds=phase.time.value,time=seconds/beat%beats;
    farm.geometry=machine.visible ? yard : whole;
    shade.mesh.visible=machine.visible && time>1 && time<21;
    if (shade.mesh.visible) shade.follow(machine.position,angles.y);
  });
}

const bolt=new THREE.Vector3(.32,.53,.91);
