import * as THREE from 'three';
import { cabinX, cabinZ } from './snow-clearing.js';

const larch = [145,77,44,6], heartwood = [92,47,29,6], cut = [185,112,69,6];
const footing = [83,91,109,7], copper = [163,81,39,1], iron = [54,55,64,1];
const glass = [255,165,73,5], snow = [239,247,255,9];

export function chaletTerrace() {
  const positions=[], paints=[], finishes=[], layers=[], indices=[];
  function beam(x,y,z,width,height,length,coat,tilt=0,peak=1,pack=0) {
    const [red,green,blue,kind]=coat;
    const ring=[];
    for(const upper of [0,1]) {
      const scale=upper ? peak : 1;
      for(const [u,v] of [[-1,-1],[1,-1],[1,1],[-1,1]]) {
        const dz=v*length*.5*scale;
        ring.push([cabinX+x+u*width*.5*scale,y+(upper-.5)*height+tilt*dz,cabinZ+z+dz]);
      }
    }
    function face(a,b,c,d) {
      const start=positions.length/3;
      for(const i of [a,b,c,d]) {
        positions.push(...ring[i]);
        paints.push(red,green,blue);
        const ao=i>=4 ? 248 : kind===5 ? 219 : 116;
        finishes.push(kind,kind===9 ? 192 : 0,ao);
        layers.push(i>=4 ? pack : 0,1);
      }
      indices.push(start,start+1,start+2,start,start+2,start+3);
    }
    face(0,1,2,3);
    face(4,7,6,5);
    for(let j=0;j<4;j++) face(j,j+4,4+(j+1)%4,(j+1)%4);
  }
  const rear=-1.5, front=3.52, outer=5.08;
  for(let j=0;j<7;j++) {
    const granite=j%2 ? footing : [98,103,124,7];
    beam(2.93,.057,-2.52+.84*j,.39,.47,.853,granite,0,.93);
  }
  for(const x of [3.44,outer]) {
    for(const z of [rear,1.01,front]) {
      beam(x,-.05,z,.43,.73,.43,footing,0,.81);
      beam(x,.42,z,.21,.34,.21,heartwood);
    }
    beam(x,.489,1.01,.17,.178,5.31,heartwood);
  }
  for(let j=0;j<18;j++) {
    const timber=j%5===1 ? cut : larch;
    beam(4.135,.63,rear-.016+.298*j,2.31,.106,.282,timber);
  }
  for(let j=0;j<3;j++) {
    const z=front+.307*(j+1);
    beam(4.2,.446-.1*j,z,1.64,.286-.097*j,.294,larch);
    beam(4.2,.6-.149*j,z+.107,1.67,.034,.1,snow,0,.84,.048);
  }
  for(const x of [3.45,4.95]) beam(x,.25,front+.518,.14,.53,1.19,heartwood,-.43);
  for(let j=0;j<=4;j++) {
    const z=rear+j*1.255;
    beam(outer,1.078,z,.122,.816,.122,heartwood);
    beam(outer,.76,z,.162,.126,.162,iron);
    if(j<4) {
      for(const s of [-1,1]) beam(outer+.037*s,1.073,z+.6275,.07,.079,1.212,cut,.48*s);
    }
    if(j===0 || j===4) {
      beam(outer,1.54,z,.36,.12,.36,copper,0,.77);
      beam(outer,1.777,z,.222,.366,.222,glass,0,1.21);
      beam(outer,2.015,z,.456,.146,.456,iron,0,.38);
      beam(outer,2.108,z,.286,.059,.286,snow,0,.65,.08);
    }
  }
  beam(outer,1.439,1.01,.16,.113,5.34,larch);
  beam(outer,1.518,1.01,.182,.066,4.69,snow,0,.88,.093);
  for(const y of [.94,1.439]) beam(4.075,y,rear,2.0,.095,.118,heartwood);
  beam(4.075,1.52,rear,1.97,.071,.14,snow,0,.89,.082);
  for(const z of [-.94,.59]) beam(3.51,.863,z,.33,.39,.11,heartwood);
  for(const x of [3.32,3.52,3.72]) beam(x,1.089,-.18,.18,.084,1.89,cut);
  for(const y of [1.333,1.51]) beam(3.25,y,-.18,.099,.147,1.89,larch);
  for(const z of [-.98,.61]) beam(3.19,1.325,z,.088,.59,.092,heartwood);
  const g=new THREE.BufferGeometry();
  g.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
  g.setAttribute('paint',new THREE.Uint8BufferAttribute(paints,3,true));
  g.setAttribute('finish',new THREE.Uint8BufferAttribute(finishes,3));
  g.setAttribute('layerData',new THREE.Float32BufferAttribute(layers,2));
  g.setIndex(indices);
  g.computeVertexNormals();
  return g;
}
