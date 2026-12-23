import { hoistPose, hoistPhase } from './hoist-clock.js';
import * as THREE from 'three';
import { artwork } from './artwork.js';
import { landing, quay } from './port-quay.js';
import { apronHeight, portDepth, surface, terminalFaces } from './port-light.js';
import { freighter } from './port-feeder.js';
import { fleet, slipways, voyage } from './port-current.js';
import { transferMotion } from './port-channel.js';
import { markChanged } from './changed-range.js';
import { instanceRange, ownMaterial, sharedRange } from './crossing.js';

export const quayLights = { pitch:6, pairs:6, z:-26.91 };
const red = 0xec471e, cable = 0x192b37, ivory = 0xffe4b8, gold = 0xf8a121;
const sodium = new THREE.Color(5.1,2.5,.77);
const signal = new THREE.Color(5,.13,.035);
const paints = [0x9d3821,0xb3693e,0x215764,0x284157,0xc28322,0x396b61,0x98251b,0x426c87,0xaeafa0];

const apronThickness=.96,containerHeight=1.4,wheelHeight=.58;

function stacks(box,x,z,columns,rows,salt,base=apronHeight) {
  for(let i=0;i<columns;i++) for(let j=0;j<rows;j++) {
    const key = (salt+i*231+j*79+i*j*431)%103;
    if(key%11===0) continue;
    for(let k=0;k<=key%3;k++) {
      const paint = new THREE.Color(paints[(key+k*7)%paints.length]).multiplyScalar(.64+.12*k);
      box(x+i*4.21,base+(k+.5)*containerHeight,z+j*1.96,3.98,containerHeight,1.82,paint,0,0,0,surface.cargo);
    }
  }
}

function lightTower(box,x,z) {
  const plinth=.65;
  box(x,apronHeight+plinth/2,z,1.23,plinth,1.23,0x45423e);
  box(x,6.37,z,.24,10.34,.24,cable);
  box(x,11.48,z,2.25,.32,.42,0x544638);
  for(const side of [-1,1]) {
    box(x+side*.69,11.82,z,.98,.71,.61,cable,0,0,.55);
    box(x+side*.69,11.62,z+.22,.86,.53,.17,sodium,0,0,.55);
  }
}

function hauler(box,x,z,yaw,transfer=0) {
  const truck = (offset,y,side,w,h,d,tint,kind) => box(x+offset*Math.cos(yaw)+side*Math.sin(yaw),
    y,z-offset*Math.sin(yaw)+side*Math.cos(yaw),w,h,d,tint,0,yaw,0,(kind??surface.steel)+transfer);
  truck(0,1.01,0,5.46,.25,1.39,0x152538);
  truck(-.79,1.79,0,3.76,1.31,1.47,0xb94b24,surface.cargo);
  truck(2.06,1.57,0,1.16,1.06,1.47,ivory);
  truck(2.13,1.83,0,1.26,.51,1.49,0x123446);
  truck(2.07,2.17,0,1.33,.17,1.61,ivory);
  for(const side of [-1,1]) {
    for(const i of [-2.23,-1.59,.89,2.14]) truck(i,apronHeight+wheelHeight/2,.68*side,.53,wheelHeight,.31,cable);
    truck(2.68,1.23,.49*side,.12,.19,.24,sodium);
    truck(-2.77,1.03,.57*side,.13,.15,.22,0xd3331c);
  }
}

export const banks = [[-36,-76,-114],[-21,-114,-128],[26,-85,-117],[1,-117,-128]];

function waterfront(box,beam) {
  for(const [edge,front,back] of banks) {
    const side = Math.sign(edge), end = side*64;
    const bays = front<-100 ? 6 : 12;
    for(let i=0;i<bays;i++) {
      const u = (i+.5)/bays;
      const x = edge+side*(.43+2.3*i+1.15);
      const landing = .52+1.45*Math.sin(u*Math.PI)**2;
      const z = front+landing;
      box(x,.12,front+landing*.5,2.31,.72,landing+.1,0xb09073);
      box(x,.5,z-.15,2.32,.12,.49,0xe7cca6);
      box(x,.09,z+.12,.32,.99,.38,0x303633);
      box(x,.61,z+.12,.36,.12,.4,0xb78c52);
      if(i%2===0) {
        box(x,.98,z-.44,.095,1.08,.095,cable);
        box(x,1.59,z-.44,.24,.31,.24,sodium);
        box(x,1.78,z-.44,.34,.09,.34,cable);
      }
    }
    for(let j=0;j<7;j++) {
      const z=front-1.55-(front-back-3.1)*j/6;
      box(edge-.38*side,.13,z,.91,.79,1.86,0x937d6d);
      box(edge-.8*side,.21,z,.41,1.11,.52,0x313330);
      if(j%2===0) box(edge-.8*side,.78,z,.35,.16,.38,sodium);
    }
    box((edge+end)/2,.08,(front+back)/2,Math.abs(end-edge),.96,front-back,0x51544e,0,0,0,surface.bank);
  }
  artwork.hotel.marina(box,beam);
  artwork.waterfront.terraces(box,beam);
  artwork.waterfront.portCity(box,beam);
}

function refinery(box,beam) {
  for (const [x,z,w,h,kind] of [
    [-52,-51,15,8.3,0],[-38,-52,11,5.1,2],[-25,-50,14,6.4,1],[-12,-50,9,3.8,2],
    [9,-52,13,4.9,1],[23,-50,12,5.84,2],[37,-51,14.5,5.7,0],[51,-52,11,8.4,1],
  ]) {
    const top=apronHeight+h, front=z+5;
    const metal=kind===2?0x516371:kind?0xbe7653:0xbdab87;
    box(x,apronHeight+h/2,z,w,h,10,metal,0,0,0,surface.shed);
    for(const s of [-1,1]){
      const door=x+s*w*.244;
      const height=Math.min(3.82,h*.72);
      box(door,.58+.5*height,front+.08,w*.395,height,.2,0x25343a,0,0,0,30);
      box(door,.72+height,front+.51,w*.433,.12,1.18,metal,.0,0,.096);
      box(door,.6+height,front+.73,1.18,.12,.17,sodium);
    }
    if(kind===2) {
      box(x,top+.14,z,w+.37,.28,10.36,0x6c7677,0,0,0,29);
      box(x,top+.83,z-1.23,w*.63,1.16,4.12,0x52585c,0,0,0,28);
      box(x,top+1.52,z-1.19,w*.68,.16,4.45,0xb8afa2);
      for(const s of [-1,1]) box(x+w*.29*s,top+.62,z+2.85,1.05,.83,1.08,0x4e5656);
    } else {
      const angle=kind?.174:.295;
      for(const s of [-1,1]) {
        box(x+s*w*.25,top+w*.25*Math.tan(angle),z,(w*.5+.25)/Math.cos(angle),.24,10.63,
          kind?0x475b67:0x864f40,-s*angle,0,0,29);
        beam([x,top+w*.5*Math.tan(angle),front+.32],[x+s*w*.5,top,front+.32],.23,.21,ivory);
      }
      box(x,top+.25*w*Math.tan(angle),z,w,.5*w*Math.tan(angle),10,metal,0,0,0,31);
      box(x,top+.5*w*Math.tan(angle),z,.47,.38,10.8,0x61574c);
    }
    box(x+w*.12,top+.58,z-.31,.87,1.3,1.66,0xa1927a);
  }
  for(const x of [-48,-44,-38,48,52]) {
    const h = 13+(x*x)%7;
    box(x,h*.5,-57,1.38,h,1.38,0x8b6750);
    for(let j=0;j<5;j++) box(x,h-1.3*j,-57,1.46,1.32,1.46,j%2?ivory:red);
    box(x,h+.71,-57,1.37,.14,1.37,cable);
    box(x,h+.91,-56.56,.29,.26,.26,signal);
  }
  for(let i=-10;i<10;i++) box(i*5,3.43,-40,.26,5.73,1.46,cable);
  for(const z of [-39.4,-40.6]) {
    for(const y of [4.9,6.3]) box(0,y,z,101,.2,.19,0x614d34);
    for(let i=-10;i<10;i++) {
      const x = 5*i;
      beam([x,4.91,z],[x+2.5,6.3,z],.14,.13,0x984426);
      beam([x+2.5,6.3,z],[x+5,4.91,z],.14,.13,0x984426);
    }
  }
  for(let i=0;i<3;i++) box(0,5.47,-39.57-i*.43,100,.44,.39,i===0?ivory:0x964826);
}

function piece(whole,from,to) {
  const {drawRange}=whole.geometry;
  const shape=sharedRange(whole.geometry,drawRange.start,drawRange.count);
  for(const [name,attribute] of Object.entries(shape.attributes))
    if(attribute.isInstancedBufferAttribute) shape.setAttribute(name,instanceRange(attribute,from,to));
  const mesh=new THREE.InstancedMesh(shape,ownMaterial(whole.material),0);
  mesh.instanceMatrix=instanceRange(whole.instanceMatrix,from,to);
  mesh.instanceColor=instanceRange(whole.instanceColor,from,to);
  mesh.count=to-from;
  Object.assign(mesh.userData,whole.userData);
  mesh.raycast=whole.raycast;
  mesh.frustumCulled=false;
  mesh.computeBoundingSphere();
  return mesh;
}

export function shipyard(kit,batch,tug,trail=[]) {
  let anchored=false;
  const parts=batch(null,null,(kind,left,part)=>terminalFaces(kind,left,part,anchored));
  const { mount,transforms,fixed } = parts;
  const boundaries = [];
  fixed('yard',(box,beam)=>{
    for(const side of [-1,1]) {
      box(side*65.65,apronHeight-apronThickness/2,19,56.7,apronThickness,92,0x323942,0,0,0,surface.asphalt);
      box(side*37.43,.29,19,.42,.69,92,0x655f50);
      for(let j=-9;j<22;j++) {
        box(side*37.24,.18,j*3,.51,.92,.86,0x18222b);
        box(side*37.43,.69,j*3,.46,.16,.74,gold);
      }
      for(let j=0;j<4;j++) {
        const z = -24+j*16.25;
        const rise=[3.68,5.93,7.76,6.91][j];
        const center=side*50.445;
        box(center,apronHeight+rise*.5,z+4.9,16.63,rise,11.68,0x21525a,0,0,0,quay.garage);
        const roof=.4+rise,thickness=.34;
        box(center,roof,z+4.9,17.19,thickness,11.98,0xe48a31,0,0,0,quay.nosing);
        for(const sign of [-1,1]) {
          const gate=z+4.9+sign*2.83;
          box(side*41.79,.49+rise,gate,.84,.11,4.72,cable);
          box(side*41.6,.3+rise,gate,.26,.25,1.32,sodium);
          box(side*41.98,.54+rise*.5,z+4.9+sign*5.55,.35,rise,.33,ivory);
        }
        stacks(box,side>0?44.13:-56.76,z,4,6,j*7+side+5,roof+thickness/2);
        stacks(box,side>0?62.73:-71.15,z,3,6,j*13+side+18);
        lightTower(box,side*42.23,z+11.6);
        hauler(box,side*39.82,z+3+j*1.8,side*Math.PI/2);
      }
      for(let j=0;j<5;j++) {
        const z = -17+j*15;
        box(side*83,4.3,z,17,7.51,14.8,0x716761,0,0,0,surface.shed);
      }
      stacks(box,side>0?43.9:-60.74,44,5,6,71+side);
      const light=side>0 ? signal : new THREE.Color(.036,3.94,1.3);
      const tip=side*39.71;
      box(side*53.3,.42,64.9,32.58,1.32,.72,0x624331);
      box(side*53.3,1.14,64.9,32.58,.21,.86,ivory);
      box(tip,.92,62.4,4.8,.71,4.72,cable);
      box(tip,2.88,62.4,2.07,3.34,2.05,ivory,0,0,0,55);
      box(tip,4.64,62.4,3.54,.42,3.66,side>0?red:0x185456);
      box(tip,5.32,62.4,1.9,1.12,1.91,light);
      box(tip,6.01,62.4,2.44,.35,2.45,cable);
      box(tip,6.38,62.4,1.47,.49,1.47,side>0?red:0x138e65);
      box(tip,6.89,62.4,.13,.68,.13,ivory);
      boundaries.push(transforms.length);
    }
    box(0,apronHeight-apronThickness/2,-43.5,188,apronThickness,33,0x323942,0,0,0,surface.asphalt);
    box(0,.31,-27,74.55,.69,.44,0x64574a);
    for(let i=-2*quayLights.pairs;i<=2*quayLights.pairs;i++) {
      const x=i*quayLights.pitch*.5;
      box(x,.21,-26.78,.88,.95,.53,0x111a20);
      box(x,.73,-26.99,.61,.14,.44,gold);
      if(i%2===0) box(x,.89,quayLights.z,.21,.22,.23,sodium);
    }
    for(let i=0;i<6;i++) stacks(box,-58+i*20.8,-37.01,5,3,17+i);
    for(const x of [-37,-14,11,36]) lightTower(box,x,-32.17);
    refinery(box,beam);
    waterfront(box,beam);
    boundaries.push(transforms.length);
    artwork.waterfront.channel(box,beam,sodium,signal);
    boundaries.push(transforms.length);
    for(const x of [-24.7,24.7]) {
      box(x,.28,-28.39,9.88,.55,5.13,0x403934);
      box(x,.34,-25.82,9.88,.57,.21,0x63432e);
      for(let i=-4;i<=4;i++) box(x+i,.45,-25.67,.48,.31,.14,i%2?gold:cable,.21);
    }
    for(const [i,{tanker}] of fleet.entries()) freighter(box,...slipways[i],0,1,tanker);
    boundaries.push(transforms.length);
    hauler(box,0,-28.89,0,transferMotion);
    hauler(box,0,-30.99,Math.PI,transferMotion);
  },boundaries);
  anchored=true;
  const quayside=transforms.length;
  const adjustLanding=landing(parts,tug,trail,batch.material.uniforms);
  const whole = mount('Pasir Panjang terminal');
  const live=whole.instanceMatrix.array;
  const yard=piece(whole,0,quayside/16),pier=piece(whole,quayside/16,live.length/16);
  yard.name=whole.name;
  pier.name='Harbor landing';
  pier.userData.crosses=true;
  kit.phase.ground=0;
  kit.root.remove(whole);
  kit.root.add(yard,pier);
  batch.shadow.project(yard,transforms,boundaries.at(-1));
  const baseRadius = yard.boundingSphere.radius;
  const pieces=[{mesh:yard,first:0},{mesh:pier,first:quayside}];
  let lastWidth=0;
  const reference = new THREE.Vector3();
  const sail = voyage(), {fleet:poses,trails} = batch.material.uniforms;
  function slide(outward,back) {
    yard.position.z = pier.position.z = -back;
    if(lastWidth===outward) return false;
    lastWidth=outward;
    for(let i=0;i<boundaries[3];i+=16) {
      if(i===boundaries[1]) i=boundaries[2];
      const x=transforms[i+12];
      live[i+12]=x+Math.sign(x)*lastWidth;
    }
    yard.boundingSphere.radius=baseRadius+lastWidth;
    return true;
  }
  const land=back=>adjustLanding(live,back,batch.hoist.fraction,kit.phase.time.value);
  kit.atRest?.(()=>{
    const {x,y}=batch.setback;
    slide(0,0);
    land(0);
    return ()=>{ slide(x,y); land(y); };
  });
  kit.prepareView(viewer=>{
    const tabletop=kit.phase.folded && kit.phase.config?.tabletop;
    const seat = kit.phase.passes?.[0]?.seat;
    const eye = seat ? kit.root.worldToLocal(reference.copy(seat)) : viewer;
    const slope = 1/Math.max(1,eye.y);
    if(tabletop) batch.setback.set(8*(kit.phase.closeup||0),12);
    else batch.setback.set(Math.max(0,12.7*((Math.abs(eye.x)-36)*slope)-5),Math.max(0,18*((-eye.z-21)*slope)-6));
    let start=slide(batch.setback.x,batch.setback.y) ? 0 : live.length;
    for(const [i,ship] of fleet.entries()) sail(poses.value[i],trails.value[i],ship,kit.phase.time.value,portDepth(kit)-batch.setback.y);
    start=Math.min(start,land(batch.setback.y));
    for(const {mesh:{instanceMatrix},first} of pieces) {
      const from=Math.max(0,start-first),end=instanceMatrix.array.length;
      if(from<end) markChanged(instanceMatrix,from,end-from);
    }
  });
}

function lattice(box,beam,height) {
  const top = [-1.7,height];
  for(const s of [-1,1]) {
    const rail = s*1.13;
    for(const foot of [-1,1]) {
      const root = [foot*3.31,.69,s*1.96], knee = [foot*1.29,9.67,rail];
      box(root[0],.35,root[2],2.35,.72,1.12,cable);
      box(root[0],.95,root[2],2.01,.54,1.04,gold);
      for(const axle of [-.67,.67]) {
        box(root[0]+axle,.28,root[2]+s*.51,.67,.55,.22,0x0c1921);
        box(root[0]+axle,.31,root[2]+s*.64,.32,.28,.08,0x928570);
      }
      box(root[0],1.25,root[2],1.23,.19,1.17,0x85361c);
      beam(root,knee,.76,.72,red);
      beam([root[0],2.23,root[2]],[0,7.47,rail],.29,.31,0xb82e15);
      if(s>0) beam([root[0],2.23,root[2]],[root[0],2.23,-root[2]],.37,.43,red);
      if(s>0) beam([foot*1.73,9.73,rail],[foot*1.73,9.73,-rail],.42,.64,cable);
    }
    box(0,6.77,s*1.42,4.51,.32,.39,red);
    box(1.75,9.89,rail,23.5,.49,.47,red);
    box(1.75,11.56,rail,23.5,.24,.32,ivory);
    box(1.75,11.97,rail,23.6,.074,.094,gold);
    for(let j=0;j<20;j++) {
      const a = -10+j*1.175;
      beam([a,j%2?11.56:9.89,rail],[a+1.175,j%2?9.89:11.56,rail],.19,.22,red);
      if(j%2===0) {
        box(a,10.95,rail,.126,2.1,.125,ivory);
        if(s>0) box(a,9.89,0,.25,.29,2.28,cable);
      }
    }
    beam([-4.62,11.46,rail],[...top,rail],.45,.39,red);
    beam([.28,11.46,rail],[...top,rail],.45,.39,red);
    beam([...top,rail],[-9.54,13.47,rail],.134,.125,cable);
    for(const boom of [5.53,9.39,13.41]) beam([...top,rail],[boom,11.56,rail],.117,.119,cable);
    box(-1.7,height+.02,rail,.86,.49,.38,0x711e11);
    box(13.32,11.44,rail,.56,.46,.46,cable);
    box(1.75,9.71,rail,23.57,.13,.56,0x881c11);
    box(1.75,11.71,rail*1.23,23.56,.11,.57,0x624336);
    box(1.75,12.29,rail*1.44,23.53,.067,.062,gold);
    for(let j=0;j<=10;j++) box(-10+j*2.35,12.,rail*1.44,.061,.63,.062,gold);
    box(-8.03,8.98,rail*.76,3.54,.43,.81,0x454548);
    box(-8.08,8.63,rail*.76,3.44,.24,.79,0x736b60);
    box(-7.91,12.59,rail*1.26,3.42,.48,.031,0x12303c);
    for(let j=0;j<4;j++) {
      box(-1.73-j*.11,12.32+j*(height-12.32)*.248,rail,4.11-j*.83,.136,.15,ivory);
    }
    box(-1.7,height+.37,rail,.27,.32,.28,signal);
    box(13.44,11.97,rail,.28,.21,.25,signal);
    for(let j=0;j<6;j++) box(-9.15+j*.53,12.31,rail*1.26,.24,1.15,.12,cable);
    box(-7.91,9.46,rail,3.9,.54,.47,cable);
    for(const x of [1.59,11.68]) box(x,9.47,rail,1.26,.26,.31,sodium);
  }
  box(-1.7,height,0,.57,.38,2.64,red);
  box(-7.91,12.26,0,4,1.92,2.83,ivory);
  box(-7.91,13.31,0,4.23,.24,2.98,red);
  box(-7.91,13.63,0,1.9,.46,1.65,cable);
  box(1.75,9.97,0,23.39,.17,2.12,0x592915);
  const access = 2.19;
  for(const rail of [-.31,.31]) beam([-4.09,1.38,access+rail],[-1.85,9.86,1.48+rail],.083,.074,gold);
  for(let j=0;j<15;j++) {
    const step = j/15;
    box(-4.09+2.24*step,1.38+8.48*step,access-.71*step,.138,.074,.68,ivory);
  }
  box(-1.92,9.65,1.39,1.65,.15,1.52,0x57372b);
}

export function derrick(kit,batch,hoist,slot) {
  const { x,z,side,rest } = hoist;
  const { box,mount,transforms,fixed } = batch();
  fixed(side>0?'lattice':'outerLattice',(box,beam)=>lattice(box,beam,side>0?17.1:15.28));
  const trolley = transforms.length;
  box(0,9.42,0,3.71,.56,2.53,cable);
  box(-1.38,8.57,1.46,1.74,1.29,1.36,ivory);
  box(-1.38,8.51,1.46,1.81,.76,1.41,0x0c3643);
  box(-1.38,9.29,1.46,1.98,.23,1.59,gold);
  for(const s of [-1,1]) {
    box(-1.38,8.53,1.46+s*.71,.09,.79,.071,ivory);
    box(-1.38,7.97,1.46+s*.61,1.87,.18,.21,cable);
    box(0,9.09,s*.69,2.85,.23,.28,0xb33e17);
    for(const end of [-1,1]) {
      box(end*1.49,9.56,s*1.24,.57,.47,.31,0x555450);
      box(end*1.49,9.56,s*1.42,.29,.23,.09,gold);
    }
  }
  const cables = transforms.length;
  for(const a of [-1,1]) for(const b of [-1,1]) {
    for(const gap of [-.073,.073]) box(a*1.56+gap,0,b*.71,.051,1,.053,cable);
  }
  const load = transforms.length;
  box(0,0,0,4.07,.36,1.85,0xffbe1e,0,0,0,surface.guard);
  box(0,.26,0,.17,.15,.17,sodium);
  for(const a of [-1,1]) for(const b of [-1,1]) {
    box(a*1.56,.23,b*.71,.43,.21,.38,0x8c3412);
    box(a*1.89,-.12,b*.88,.39,.28,.21,cable);
  }
  box(0,-.94,0,3.94,1.46,1.82,side>0?0x176076:0xd86517,0,0,0,surface.cargo);
  const crane = mount('Lattice crane',null,3);
  crane.position.set(x,apronHeight,z);
  crane.rotation.y = rest;
  batch.shadow.cast(crane,transforms,trolley,.24,slot);
  const stand=back=>{ crane.position.z=z-back; };
  kit.atRest?.(()=>{
    stand(0);
    return ()=>stand(batch.setback.y);
  });
  kit.prepareView(()=>{
    const fold=kit.phase.config?.tabletop && kit.phase.folded;
    const factor=fold ? batch.hoist.value/16.9 : 0;
    stand(batch.setback.y);
    crane.scale.y=1+factor*.24;
    batch.shadow.raise(crane.scale.y,slot);
  });
  const pose = {};
  kit.prepareView(()=>{
    hoistPose(hoistPhase(kit.phase.time.value,hoist),hoist,pose);
    const yaw = crane.rotation.y, { along,height } = pose;
    batch.hoists[slot].set(crane.position.x+along*Math.cos(yaw),crane.position.z-along*Math.sin(yaw),
      crane.position.y+(height-.94)*crane.scale.y,yaw);
    kit.soundAt?.(2+slot,crane,along,height-.94,0);
  });
  const {instanceMatrix} = crane;
  const live = instanceMatrix.array;
  kit.tick(t=>{
    hoistPose(hoistPhase(t,hoist),hoist,pose);
    const { reach,height,drift } = pose;
    const drop = 9.41-height;
    const span = Math.hypot(drop,drift);
    crane.rotation.y = pose.yaw;
    for(let i=trolley;i<transforms.length;i+=16) {
      let x = transforms[i+12]+reach;
      if(i>=load) {
        x += drift;
        live[i+13] = transforms[i+13]+height;
      } else if(i>=cables) {
        const width = transforms[i];
        live[i] = width*drop/span;
        live[i+1] = width*drift/span;
        live[i+4] = -drift;
        live[i+5] = drop;
        x += drift*.5;
        live[i+13] = (9.41+height)*.5;
      }
      live[i+12] = x;
    }
    markChanged(instanceMatrix,trolley,transforms.length-trolley);
  });
}
