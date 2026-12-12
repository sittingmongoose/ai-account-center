import * as THREE from 'three';
import { surface } from './port-light.js';

const bone = 0xf9e4c1, blue = 0x123349, boot = 0xbc3519, deck = 0x4b6962, black = 0x14212a;
const sodium = new THREE.Color(4.8,2.42,.88);
const boxes = [0x15455a,0xaf3622,0xc88d32,0x939388,0x213b52,0x207571,0xd4522b,0x21455e];
export const anchorage = [[18,-113,-.09,.9,true],[-22,-117,.14,.8,false]];
export const outbound = [-23,53,-.45,.82];
const stations = [
  [-15,.61],[-14.65,.88],[-13.4,.99],[-12,1],[-9,1],[-5,1],
  [0,1],[5,1],[9,.99],[11,.92],[12.8,.78],[14,.56],[15.1,.26],[15.5,.012],
];

export function freighter(box,x,z,yaw,scale,tanker) {
  const c = Math.cos(yaw)*scale, s = Math.sin(yaw)*scale;
  function part(a,y,w,h,d,tint,left=1,right=1) {
    box(x+a*c,y*scale,z-a*s,w*scale,h*scale,d*scale,tint,0,yaw,0,surface.horizon,left,right);
  }
  part(-2,-.026,28,.81,6.23,boot);
  part(-2,1.3,28,1.84,6.23,blue);
  part(-2,2.24,28,.11,6.29,0xa7a58a);
  part(14,.025,4.03,.91,6.23,boot,1,.15);
  part(14,1.46,4,2.04,6.23,blue,1,.15);
  part(13.86,2.54,4.34,.15,6.3,bone,1,.16);
  part(-11.88,5.17,4.32,.17,6.3,bone);
  part(-11.4,6.34,2.36,.46,1.48,0x82817c);
  part(-12.05,3.71,3.41,3.29,4.69,0xa99d86);
  part(-11.98,5.56,3.97,.76,6.06,black);
  part(-12.01,6.03,4.28,.24,6.22,bone);
  part(-14.56,4.28,1.11,4.36,1.28,boot);
  part(-14.56,6.65,1.27,.57,1.36,black);
  part(-11.42,7.1,.18,2.19,.19,black);
  part(-11.42,7.72,.19,.15,2.69,black);
  part(-11.42,8.24,.34,.31,.34,sodium);
  part(13.78,3.44,.16,2.97,.18,black);
  part(13.78,5.04,.34,.31,.34,sodium);
  if(tanker) {
    part(.74,2.49,21.66,.34,1.12,0x776459);
    part(.74,2.47,21.66,.26,.25,bone);
    for(let j=0;j<4;j++) {
      const a = -7.61+j*5.48;
      part(a,3.96,.34,3.19,.37,black);
      part(a+.97,5.46,2.39,.28,.42,black);
    }
  } else {
    for(let j=0;j<6;j++) {
      const h = [3.21,4.11,3.12,3.08,3.8,1.83][j];
      part(-8.17+3.56*j,2.11+h*.5,3.47,h,5.67,boxes[j]);
    }
  }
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
  box(-10.45,2.71,0,3.38,1.79,4.79,bone);
  for(let i=0;i<3;i++) {
    const y = 3.6+i*.78;
    const width = i===2?5.68:4.65;
    box(-10.45,y,0,3.49,.114,width+.39,bone);
    box(-10.45,y+.39,0,3.17,.74,width,i===2?0x142933:bone);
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
  box(-10.45,6,0,3.53,.18,6.14,bone);
  box(-10.67,6.22,-.48,1.09,.26,1.32,0xb9ab94);
  box(-9.81,7.31,.11,.18,2.55,.17,bone);
  box(-9.81,7.81,.11,.13,.14,2.16,black);
  box(-9.81,8.61,.11,.21,.21,.19,sodium);
  for(const s of [-1,1]) {
    beam([-11.44,6.07,s*1.56],[-9.81,7.76,.11],.083,.093,black);
    box(-11.35,6.39,s*1.94,.21,.67,.21,black);
    box(-11.35,6.83,s*1.94,.48,.38,.48,bone);
    box(-12.98,3.58,s*1.22,1.14,3.67,1.12,boot,.093);
    box(-13.13,5.12,s*1.22,1.18,.81,1.14,black,.093);
    box(-13.21,5.71,s*1.22,.76,.46,.81,0x17191c,.093);
    box(-13.21,5.94,s*1.22,.61,.047,.67,0x090f14,.093);
    box(-11.26,3.21,s*2.62,1.72,.65,.67,0xff6816);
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

function vessel(box,beam) {
  hull(box,beam);
  bridge(box,beam);
  for(let i=0;i<5;i++) {
    const x = -6.36+3.71*i;
    box(x,1.91,0,3.61,.18,5.51,black);
    for(let j=0;j<4;j++) {
      const count = [2,1,2,2,1][i]+(j===1&&i===1?1:0);
      for(let k=0;k<count;k++) {
        box(x,2.58+1.19*k,(j-1.5)*1.34,3.54,1.15,1.26,boxes[(i*5+j*3+k*7)%boxes.length],0,0,0,surface.cargo);
      }
    }
  }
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
