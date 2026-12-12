import * as THREE from 'three';
import { surface } from './port-light.js';
import { anchorage, freighter } from './port-feeder.js';

const red = 0xec471e, cable = 0x192b37, ivory = 0xffe4b8, gold = 0xf8a121;
const sodium = new THREE.Color(5.1,2.5,.77);
const signal = new THREE.Color(5,.13,.035);
const paints = [0x9d3821,0xb3693e,0x215764,0x284157,0xc28322,0x396b61,0x98251b,0x426c87,0xaeafa0];

function stacks(box,x,z,columns,rows,salt) {
  for(let i=0;i<columns;i++) for(let j=0;j<rows;j++) {
    const key = (salt+i*231+j*79+i*j*431)%103;
    if(key%11===0) continue;
    for(let k=0;k<=key%3;k++) {
      const paint = new THREE.Color(paints[(key+k*7)%paints.length]).multiplyScalar(.64+.12*k);
      box(x+i*4.21,1.27+k*1.43,z+j*1.96,3.98,1.4,1.82,paint,0,0,0,surface.cargo);
    }
  }
}

function lightTower(box,x,z) {
  box(x,.89,z,1.23,.65,1.23,0x45423e);
  box(x,6.37,z,.24,10.34,.24,cable);
  box(x,11.48,z,2.25,.32,.42,0x544638);
  for(const side of [-1,1]) {
    box(x+side*.69,11.82,z,.98,.71,.61,cable,0,0,.55);
    box(x+side*.69,11.62,z+.22,.86,.53,.17,sodium,0,0,.55);
  }
}

function hauler(box,x,z,yaw) {
  const truck = (offset,y,side,w,h,d,tint,kind) => box(x+offset*Math.cos(yaw)+side*Math.sin(yaw),
    y,z-offset*Math.sin(yaw)+side*Math.cos(yaw),w,h,d,tint,0,yaw,0,kind);
  truck(0,1.01,0,5.46,.25,1.39,0x152538);
  truck(-.79,1.79,0,3.76,1.31,1.47,0xb94b24,surface.cargo);
  truck(2.06,1.57,0,1.16,1.06,1.47,ivory);
  truck(2.13,1.83,0,1.26,.51,1.49,0x123446);
  truck(2.07,2.17,0,1.33,.17,1.61,ivory);
  for(const side of [-1,1]) {
    for(const i of [-2.23,-1.59,.89,2.14]) truck(i,.87,.68*side,.53,.58,.31,cable);
    truck(2.68,1.23,.49*side,.12,.19,.24,sodium);
    truck(-2.77,1.03,.57*side,.13,.15,.22,0xd3331c);
  }
}

function refinery(box,beam) {
  for(let i=0;i<11;i++) {
    const x = (i-5)*11.74, height = 4+(i*17)%6;
    box(x,.55+height/2,-52,11.4,height,13,0x4b5358,0,0,0,surface.shed);
    for(const side of [-1,1]) {
      box(x+2.86*side,1.11+height,-52,5.96,.34,13.54,0x756760,-side*.21);
      box(x+side*2.76,2.56,-45.45,4.36,3.94,.21,0x1c2931);
      box(x+side*2.76,4.62,-45.16,4.54,.12,.75,0x9d7352);
      box(x+side*2.76,4.42,-45.25,1.17,.15,.26,sodium);
    }
    box(x,height+1.24,-55,1.71,.73,3.65,0x786d5d);
  }
  for(const x of [-15,-7,1]) {
    box(x,10,-61,5.72,19.2,3.61,0x557485,0,0,0,surface.glass);
    for(const side of [-1,1]) {
      box(x+side*2.91,10,-61,.32,19.24,3.83,ivory);
      beam([x+side*2.91,.56,-55.9],[x+side*2.91,19.52,-60.34],.49,.52,ivory);
    }
  }
  box(-7.82,20.06,-61,27.62,.92,4.62,ivory);
  box(-7.82,20.84,-61,26.26,.64,4.06,0x315343);
  box(-6.01,21.18,-59.82,17.1,.08,1.47,0x4eaeac);
  box(-22.62,20.41,-61,2.41,.72,4.12,ivory,-.24);
  for(const [x,z,w,h] of [
    [-56,-71,9,16],[-48,-75,6,22],[-42,-68,5,30],[-35,-73,8,11],[-25,-69,9,7],
    [-16,-75,6,13],[-7,-70,10,6],[2,-74,6,12],[8,-68,5,16],[16,-72,9,9],
    [25,-69,7,5],[33,-75,7,13],[41,-69,5,23],[47,-74,6,34],[56,-71,10,17],
  ]) {
    box(x,.56+h*.5,z,w,h,8,h>18?0x314d61:0x645b55,0,0,0,surface.glass);
    const crown = h>18?4:1;
    box(x,h+.56+crown*.5,z,w*.76,crown,6,0x656e76,0,0,0,surface.glass);
    if(h>18) {
      box(x,h+5,z,w*.51,1,4,0x89837a);
      box(x,h+7,z,.18,4,.19,cable);
      box(x,h+9,z,.27,.32,.28,signal);
    }
  }
  for(const x of [-33,-29,23,27,31]) {
    const h = 18+(x*x)%7;
    box(x,h*.5,-57,1.38,h,1.38,0x8b6750);
    for(let j=0;j<5;j++) box(x,h-1.3*j,-57,1.46,1.32,1.46,j%2?ivory:red);
    box(x,h+.71,-57,1.37,.14,1.37,cable);
    box(x,h+.91,-56.56,.29,.26,.26,signal);
  }
  for(const z of [-39.4,-40.6]) {
    for(const y of [4.9,6.3]) box(0,y,z,101,.2,.19,0x614d34);
    for(let i=-10;i<10;i++) {
      const x = 5*i;
      box(x,3.43,z,.26,5.73,.26,cable);
      beam([x,4.91,z],[x+2.5,6.3,z],.14,.13,0x984426);
      beam([x+2.5,6.3,z],[x+5,4.91,z],.14,.13,0x984426);
    }
  }
  for(let i=0;i<3;i++) box(0,5.47,-39.57-i*.43,100,.44,.39,i===0?ivory:0x964826);
}

export function shipyard(kit,batch) {
  const { mount,transforms,fixed } = batch();
  const boundaries = [];
  fixed('yard',(box,beam)=>{
    for(const side of [-1,1]) {
      box(side*83.65,.08,50,92.7,.96,154,0x323942,0,0,0,surface.asphalt);
      box(side*37.43,.29,31,.42,.69,116,0x655f50);
      for(let j=-9;j<22;j++) {
        box(side*37.24,.18,j*3,.51,.92,.86,0x18222b);
        box(side*37.43,.69,j*3,.46,.16,.74,gold);
      }
      for(let j=0;j<4;j++) {
        const z = -24+j*16.25;
        stacks(box,side>0?44.13:-56.76,z,4,6,j*7+side+5);
        stacks(box,side>0?62.73:-71.15,z,3,6,j*13+side+18);
        lightTower(box,side*42.23,z+11.6);
        hauler(box,side*39.82,z+3+j*1.8,side*Math.PI/2);
      }
      for(let j=0;j<5;j++) {
        const z = -17+j*15;
        box(side*83,4.3,z,17,7.51,14.8,0x716761,0,0,0,surface.shed);
        box(side*85,8.39,z+1.4,2.4,.89,4.51,0x7a756c);
      }
      stacks(box,side>0?43.9:-60.74,44,5,6,71+side);
      boundaries.push(transforms.length);
    }
    box(0,.08,-54.5,260,.96,55,0x323942,0,0,0,surface.asphalt);
    box(0,.31,-27,74.55,.69,.44,0x64574a);
    for(let i=-12;i<=12;i++) {
      box(i*3,.21,-26.78,.88,.95,.53,0x111a20);
      box(i*3,.73,-26.99,.61,.14,.44,gold);
      if(i%2===0) box(i*3,.89,-26.91,.21,.22,.23,sodium);
    }
    for(let i=0;i<6;i++) stacks(box,-58+i*20.8,-37.01,5,3,17+i);
    for(const x of [-37,-14,11,36]) lightTower(box,x,-32.17);
    hauler(box,-6,-29.53,0);
    hauler(box,8,-30.86,Math.PI);
    refinery(box,beam);
    for(const x of [-24.7,24.7]) {
      box(x,.28,-28.39,9.88,.55,5.13,0x403934);
      box(x,.34,-25.82,9.88,.57,.21,0x63432e);
      for(let i=-4;i<=4;i++) box(x+i,.45,-25.67,.48,.31,.14,i%2?gold:cable,.21);
    }
    for(const ship of anchorage) freighter(box,...ship);
  },boundaries);
  const yard = mount('Pasir Panjang terminal');
  yard.frustumCulled = false;
  batch.shadow.project(yard,transforms);
  let lastWidth = 0;
  kit.prepareView(eye=>{
    const slope = 1/Math.max(1,eye.y);
    batch.setback.set(Math.max(0,12.7*((Math.abs(eye.x)-36)*slope)-5),Math.max(0,18*((-eye.z-21)*slope)-6));
    yard.position.z = -batch.setback.y;
    if(lastWidth===batch.setback.x) return;
    lastWidth = batch.setback.x;
    for(let i=0;i<boundaries[1];i+=16) {
      yard.instanceMatrix.array[i+12] = transforms[i+12]+(i<boundaries[0]?-lastWidth:lastWidth);
    }
    yard.instanceMatrix.needsUpdate = true;
    yard.boundingSphere = null;
  });
}

function lattice(box,beam) {
  const top = [-1.7,17.1];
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
    box(-1.7,17.12,rail,.86,.49,.38,0x711e11);
    box(13.32,11.44,rail,.56,.46,.46,cable);
    box(1.75,9.71,rail,23.57,.13,.56,0x881c11);
    box(1.75,11.71,rail*1.23,23.56,.11,.57,0x624336);
    box(1.75,12.29,rail*1.44,23.53,.067,.062,gold);
    for(let j=0;j<=10;j++) box(-10+j*2.35,12.,rail*1.44,.061,.63,.062,gold);
    box(-8.03,8.98,rail*.76,3.54,.43,.81,0x454548);
    box(-8.08,8.63,rail*.76,3.44,.24,.79,0x736b60);
    box(-7.91,12.59,rail*1.26,3.42,.48,.031,0x12303c);
    for(let j=0;j<4;j++) {
      box(-1.73-j*.11,12.38+j*1.14,rail,4.11-j*.83,.136,.15,ivory);
    }
    box(-1.7,17.47,rail,.27,.32,.28,signal);
    box(13.44,11.97,rail,.28,.21,.25,signal);
    for(let j=0;j<6;j++) box(-9.15+j*.53,12.31,rail*1.26,.24,1.15,.12,cable);
    box(-7.91,9.46,rail,3.9,.54,.47,cable);
    for(const x of [1.59,11.68]) box(x,9.47,rail,1.26,.26,.31,sodium);
  }
  box(-1.7,17.1,0,.57,.38,2.64,red);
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

export function derrick(kit,batch,x,z,side) {
  const { box,mount,transforms,fixed } = batch();
  fixed('lattice',lattice);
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
  box(0,0,0,4.07,.36,1.85,gold);
  for(const a of [-1,1]) for(const b of [-1,1]) {
    box(a*1.56,.23,b*.71,.43,.21,.38,0x8c3412);
    box(a*1.89,-.12,b*.88,.39,.28,.21,cable);
  }
  box(0,-.94,0,3.94,1.46,1.82,side>0?0x176076:0xd86517,0,0,0,surface.cargo);
  const crane = mount('Lattice crane');
  crane.position.set(x,.56,z);
  const rest = (side<0?Math.PI:0)-side*.47;
  crane.rotation.y = rest;
  batch.shadow.project(crane,transforms,trolley);
  kit.prepareView(()=>{ crane.position.z = z-batch.setback.y; });
  const {instanceMatrix} = crane;
  const live = instanceMatrix.array;
  kit.tick(t=>{
    const phase = t*.41+side*1.31;
    const reach = 8.08+3.35*Math.sin(phase);
    const height = 5.78+1.6*Math.cos(phase*2.)-.4*Math.sin(phase);
    const drop = 9.41-height;
    const drift = .061*drop*Math.sin(phase-.32);
    const span = Math.hypot(drop,drift);
    crane.rotation.y = rest+.005*Math.sin(phase);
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
    instanceMatrix.clearUpdateRanges();
    instanceMatrix.addUpdateRange(trolley,transforms.length-trolley);
    instanceMatrix.needsUpdate = true;
  });
}
