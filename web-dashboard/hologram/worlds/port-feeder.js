import * as THREE from 'three';
import { surface } from './port-light.js';
import { beam as waterBeam, ribs, outbound } from './port-current.js';
export { anchorage } from './port-current.js';

const bone = 0xf9e4c1, blue = 0x123349, boot = 0xbc3519, deck = 0x4b6962, black = 0x14212a;
const sodium = new THREE.Color(4.8,2.42,.88);
const boxes = [0x15455a,0xaf3622,0xc88d32,0x939388,0x213b52,0x207571,0xd4522b,0x21455e];
const stations = [
  [-15,.61],[-14.65,.88],[-13.4,.99],[-12,1],[-9,1],[-5,1],
  [0,1],[5,1],[9,.99],[11,.92],[12.8,.78],[14,.56],[15.1,.26],[15.5,.012],
];

export function freighter(box,x,z,yaw,scale,tanker) {
  const c = Math.cos(yaw)*scale, s = Math.sin(yaw)*scale;
  const place = ([a,y,b])=>[x+a*c+b*s,y*scale,z-a*s+b*c];
  function part(a,y,b,w,h,d,tint,roll=0,angle=0,pitch=0,kind=surface.steel,left=1,right=1) {
    box(...place([a,y,b]),w*scale,h*scale,d*scale,tint,roll,yaw+angle,pitch,surface.horizon,kind===surface.hull?left:-(kind+1),right);
  }
  function rail(a,b,w,h,color) {
    const u=b[0]-a[0],v=b[1]-a[1],d=b[2]-a[2];
    part((a[0]+b[0])/2,(a[1]+b[1])/2,(a[2]+b[2])/2,
      Math.hypot(u,v,d),w,h,color,Math.atan2(v,Math.hypot(u,d)),Math.atan2(-d,u));
  }
  const enamel = tanker?0x0e605e:blue;
  for(let i=1;i<ribs.length;i++) {
    const [a,left]=ribs[i-1], [b,right]=ribs[i], mid=(a+b)*.5;
    const section = (y,h,d,tint)=>part(mid,y,0,b-a,h,d,tint,0,0,0,surface.hull,left,right);
    section(-.186,.84,waterBeam,boot);
    section(1.02,1.6,6.24,enamel);
    section(1.76,.085,6.32,bone);
    section(1.84,.085,6.18,deck);
    for(const side of [-3,3]) {
      rail([a,2.21,left*side],[b,2.21,right*side],.068,.086,bone);
      part(a,2.04,left*side,.073,.4,.091,bone);
    }
  }
  for(const side of [-1,1]) {
    for(let i=-13;i<13;i+=2) {
      part(i,1.31,3.066*side,.49,.17,.08,black);
      part(i,2.03,2.97*side,.064,.42,.07,bone);
    }
    part(-.63,.42,3.076*side,26.76,.06,.054,0xcb5535);
    part(12.13,1.22,3.073*side,.44,.61,.106,black);
    part(13.26,2.08,side,1.22,.34,.84,black);
    rail([11.4,1.84,side*2],[13.91,4.31,0],.073,.073,bone);
  }
  part(13.91,3.42,0,.15,3.2,.15,black);
  part(13.91,4.33,0,.185,.17,1.95,bone);
  part(13.91,5.09,0,.26,.24,.26,sodium);
  bridge(part,rail);
  if(tanker) {
    part(1.41,1.97,0,20.63,.25,5.47,0x774132);
    for(const side of [-1,1]) {
      for(let j=0;j<6;j++) {
        const a=-6.6+j*3.17;
        part(a,2.26,1.52*side,2.67,.39,1.53,0x395d60);
        part(a,2.48,1.52*side,1.35,.14,1.35,bone,0,.71);
        part(a,2.77,0,.19,.21,3.96,0x95554a);
      }
      for(let j=0;j<3;j++) part(1.24,2.86,.19*side*(1+1.21*j),21.29,.156,.148,j===1?boot:bone);
      for(const a of [-4.3,5.21]) {
        part(a,3.47,side*1.85,.35,2.96,.38,0xe79928);
        rail([a,4.71,side*1.85],[a+2.44,3.98,side*2.01],.26,.31,bone);
        rail([a,5.01,side*1.85],[a+2.44,3.98,side*2.01],.061,.069,black);
      }
    }
  } else hold(part,3);
}

function hull(box,beam) {
  for(let i=1;i<stations.length;i++) {
    const [a,left] = stations[i-1], [b,right] = stations[i];
    const x = (a+b)*.5;
    const strake = (y,h,d,ink) => box(x,y,0,b-a,h,d,ink,0,0,0,surface.hull,left,right);
    strake(.08,1.1,6.07,boot);
    strake(1.17,1.08,6.24,blue);
    strake(1.68,.12,6.31,bone);
    strake(1.79,.12,6.18,deck);
    for(const side of [-1,1]) {
      beam([a,2.09,side*3*left],[b,2.09,side*3*right],.078,.081,bone);
      box(a,1.96,side*3*left,.073,.34,.079,0xb2834a);
    }
  }
  for(const side of [-1,1]) {
    box(-1.54,.61,side*3.116,20.62,.094,.062,0x643326);
    box(11.36,1.17,side*2.84,.71,.57,.17,black,0,side*.226);
    beam([11.34,1.49,side*2.96],[11.43,.61,side*2.97],.105,.104,0x7e7464);
    beam([10.96,.91,side*3.01],[11.43,.68,side*2.98],.107,.13,0x706456);
    beam([11.43,.68,side*2.98],[11.83,.91,side*2.83],.107,.13,0x706456);
    for(let i=-13;i<12;i+=2) {
      const k = stations.findIndex(([x])=>x>=i);
      const [a,left] = stations[k-1], [b,right] = stations[k];
      const fraction = THREE.MathUtils.lerp(left,right,(i-a)/(b-a));
      box(i,1.96,side*3*fraction,.09,.3,.086,bone);
      box(i,1.46,side*3.12*fraction,.41,.18,.066,black);
    }
    for(let i=-7;i<=9;i+=4) box(i,2.07,side*2.84,.28,.15,.18,sodium);
    for(const x of [-13.71,11.69]) {
      box(x,1.98,side*1.59,.88,.26,.46,black);
      for(const offset of [-.21,.21]) box(x+offset,2.17,side*1.59,.22,.33,.26,0xafa088);
    }
  }
}

function bridge(box,beam) {
  box(-10.45,2.71,0,3.38,1.79,4.79,bone,0,0,0,surface.house);
  for(let i=0;i<3;i++) {
    const y = 3.6+i*.78;
    const width = i===2?5.68:4.65;
    box(-10.45,y,0,3.49,.114,width+.39,bone);
    box(-10.45,y+.39,0,3.17,.74,width,i===2?0x142933:bone,0,0,0,i===2?surface.bridge:surface.house);
    for(const side of [-1,1]) {
      if(i<2) {
        for(let j=0;j<4;j++) box(-11.56+j*.74,y+.36,side*width*.504,.39,.31,.09,black);
        box(-10.45,y+.26,side*(width*.5+.14),3.39,.063,.065,bone);
      } else {
        for(let j=0;j<6;j++) box(-11.99+j*.62,y+.39,side*(width*.5+.02),.079,.78,.066,bone);
        for(let j=0;j<9;j++) box(-8.83,y+.39,-2.53+j*.63,.073,.78,.075,bone);
        box(-9.11,y+.59,side*2.91,.28,.23,.23,side>0?new THREE.Color(0,3,.5):new THREE.Color(5,.01,0));
        box(-10.39,y+.41,side*2.85,.52,.53,.08,sodium);
      }
    }
  }
  box(-10.45,6,0,3.53,.18,6.14,bone,0,0,0,surface.roof);
  box(-10.67,6.22,-.48,1.09,.26,1.32,0xb9ab94);
  box(-9.81,7.31,.11,.18,2.55,.17,bone);
  box(-9.81,7.81,.11,.13,.14,2.16,black,0,0,0,surface.radar);
  box(-9.81,8.61,.11,.21,.21,.19,sodium);
  for(const s of [-1,1]) {
    beam([-11.44,6.07,s*1.56],[-9.81,7.76,.11],.083,.093,black);
    box(-11.35,6.39,s*1.94,.21,.67,.21,black);
    box(-11.35,6.83,s*1.94,.48,.38,.48,bone);
    box(-12.98,3.58,s*1.22,1.14,3.67,1.12,boot,.093,0,0,surface.funnel);
    box(-13.13,5.12,s*1.22,1.18,.81,1.14,black,.093,0,0,surface.stack);
    box(-13.21,5.71,s*1.22,.76,.46,.81,0x17191c,.093);
    box(-13.21,5.94,s*1.22,.61,.047,.67,0x090f14,.093);
    box(-11.26,3.21,s*2.62,1.72,.65,.67,0xff6816,0,0,0,surface.tender);
    for(const x of [-11.98,-10.47]) {
      beam([x,2.44,s*2.24],[x,3.76,s*2.98],.082,.084,0x695c51);
      box(x,3.74,s*2.71,.12,.11,.65,bone);
    }
    box(-11.26,3.54,s*2.61,1.19,.16,.53,0xe5ceb1);
    box(-11.24,3.19,s*2.96,1.31,.086,.04,black);
    box(-10.45,6.19,s*2.94,3.51,.067,.061,bone);
    for(const x of [-12.14,-10.47,-8.77]) box(x,6.13,s*2.94,.048,.19,.061,bone);
  }
}

function hold(box,phase) {
  for(let i=0;i<5;i++) {
    const x = -6.36+3.71*i;
    box(x,1.91,0,3.61,.18,5.51,black);
    for(let j=0;j<4;j++) {
      const count = (phase?[3,2,3,2,1]:[2,1,2,2,1])[i]+(j===1&&i===1?1:0);
      for(let k=0;k<count;k++) {
        box(x,2.58+1.19*k,(j-1.5)*1.34,3.54,1.15,1.26,boxes[(i*5+j*3+k*7+phase)%boxes.length],0,0,0,surface.cargo);
      }
    }
  }
}

function vessel(box,beam) {
  hull(box,beam);
  bridge(box,beam);
  hold(box,0);
  for(const side of [-1,1]) {
    box(12.02,2.06,side*.57,1.66,.47,.82,0x635343);
    box(12.01,2.49,side*.57,.78,.47,.56,black);
    beam([13.48,1.86,side*.98],[13.48,3.71,0],.088,.093,bone);
    beam([10.58,1.86,side*1.94],[13.48,4.06,0],.063,.062,black);
  }
  box(13.48,3.19,0,.153,2.73,.153,bone);
  box(13.48,4.62,0,.21,.2,.22,sodium);
  box(13.48,3.91,0,.18,.16,1.81,bone);
  freighter(box,...outbound,false);
}

export function feeder(batch) {
  const {mount,fixed} = batch();
  fixed('feeder',vessel);
  const ship = mount('Strait feeder');
  ship.position.set(11.5,0,31.21);
  ship.rotation.y = .153;
  return ship;
}
