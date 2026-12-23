import * as THREE from 'three';
import { part } from './tower-structure.js';

const point = (x,y,z) => new THREE.Vector3(x,y,z);

export function garden(mesh,site,floor,y) {
  const {ring,storey,variant} = site;
  const outside = ring(y,floor,.99);
  const edge = ring(y+storey*.23,floor,.99);
  mesh.wrap(outside,edge,part.rail);
  mesh.wrap(edge,ring(y+storey*.25,floor,.99),part.coping);
  const bed = ring(y,floor,.855);
  const trees = variant === 1 ? [0,5,9,15,20,25,29,35] : [1,3,5,7,9,11,13,15];
  const size = Math.min(storey*.24,bed[0].distanceTo(bed[Math.floor(bed.length/2)])*.049);
  for (const [i,index] of trees.entries()) {
    const trunk = bed[Math.floor(index*bed.length/(variant === 1 ? 40 : 16))];
    const {x,z} = trunk;
    const r = size*(.73+.24*Math.sin(i*5.1+floor));
    const h = Math.min(storey*.73,size*2.45)*(1+.18*Math.cos(i*8.1));
    mesh.box(x,y,z,size*1.4,size*.59,size*1.4,part.basalt,part.bronze);
    mesh.box(x,y+size*.59,z,r*.23,h*.48,r*.23,part.bronze);
    for (let layer=0; layer<2; layer++) {
      const a = layer*2.6+i*3.3;
      const dx = Math.cos(a)*r*.5, dz = Math.sin(a)*r*.5;
      const foliage = (v,s) => Array.from({length:5},(_,k) => {
        const angle = a-k*Math.PI*.4;
        return point(x+dx+r*s*Math.cos(angle),y+h*v,z+dz+r*s*Math.sin(angle));
      });
      mesh.wrap(foliage(.38+.11*layer,.41),foliage(.67+.11*layer,1),part.leaves);
      mesh.wrap(foliage(.67+.11*layer,1),foliage(.89+.11*layer,.54),part.leaves);
      mesh.cap(foliage(.89+.11*layer,.54),part.leaves);
    }
  }
}

export function doorOffset(variant,width) {
  return variant===2 ? -.052*width : 0;
}

export function entrance(mesh,site) {
  const {baseY,storey,width,depth,variant} = site;
  const x = doorOffset(variant,width);
  const span = [.43,.51,.52,.39][variant]*width;
  const front = depth*[.327,.351,.337,.286][variant];
  const h = storey*1.18;
  const edge = depth*.478;
  const run = edge-front;
  const overlap=depth*.014;
  const tread=depth*.018;
  for (let i=0; i<5; i++) {
    const d = run*(1-i*.16)+tread;
    mesh.box(x,i*baseY/5,front+d*.5-overlap,span*(1-i*.056),baseY/5,d,part.basalt,part.coping);
  }
  const doorWidth=span*.59;
  mesh.box(x,baseY,front+.06-depth*.052,doorWidth,h,depth*.104,part.door,part.basalt);
  mesh.box(x,baseY+h,front+run*.25,span,.11,run*1.55,part.bronze,part.coping,part.soffit);
  for (const sign of [-1,1]) {
    mesh.box(x+span*.43*sign,0,edge-.16,.14,baseY+h,.16,part.pier);
    mesh.box(x+span*.293*sign,baseY,front+.065,.13,h,.21,part.bronze);
    mesh.box(x+span*.184*sign,baseY+h*.979,front+run*.52,span*.205,h*.019,.098,part.lantern);
    mesh.box(x+span*.048*sign,baseY+h*.24,front+.078,.034,h*.32,.051,part.bronze);
  }
  return {x,edge:edge+tread-overlap,span,mullion:doorWidth*.25};
}

export function crown(mesh,site,height) {
  const {ring,variant,floors,roofY,width,depth} = site;
  const h = height-roofY;
  const roof = ring(roofY,floors,1.024);
  const core = point(0,0,0);
  for (const p of roof) core.add(p);
  core.divideScalar(roof.length);
  const {x,z} = core;
  const w = width*[.215,.244,.327,.233][variant];
  const d = depth*[.175,.243,.272,.22][variant];
  mesh.volume(roof,ring(roofY+h*.088,floors,1.024),part.coping,part.basalt);
  const deck = roofY+h*.088;
  mesh.box(x,deck,z,w,h*.41,d,part.louver,part.skylight);
  if (variant === 0) {
    const crest = roof.map(p=>point(p.x,deck+h*(.45+.34*(p.x-x)/w),p.z));
    for (const [i,p] of crest.entries()) {
      mesh.beam(roof[i],p,.104,.104,part.bronze);
      mesh.beam(p,crest[(i+1)%crest.length],.14,.09,part.pier);
    }
  } else if (variant === 1) {
    for (const sign of [-1,1]) {
      for (let i=-2; i<=2; i++) {
        mesh.box(x+i*w*.23,deck,z+sign*d*.505,w*.12,h*(.73-.145*Math.abs(i)),d*.17,part.bronze);
      }
    }
    mesh.box(x,deck+h*.41,z,w*.49,h*.24,d*.51,part.louver,part.coping);
  } else if (variant === 2) {
    for (const sign of [-1,1]) {
      mesh.box(x+w*.49*sign,deck,z,.1,h*.59,d*1.3,part.pier);
    }
    for (let i=-4; i<=4; i++) {
      for (const sign of [-1,1]) {
        const p = point(x,deck+h*.8,z+i*d*.147);
        mesh.beam(p,point(x+w*.635*sign,deck+h*.52,p.z),d*.072,.087,part.bronze);
      }
    }
  } else {
    const bottom = ring(deck,floors,.89);
    const rim = ring(roofY+h*.81,floors,.51);
    for (let i=0; i<rim.length; i+=2) {
      mesh.beam(bottom[i],rim[(i+2)%rim.length],.092,.092,part.bronze);
    }
    mesh.wrap(rim,ring(roofY+h*.864,floors,.51),part.coping);
  }
  for (const sign of [-1,1]) {
    for (let i=-1; i<=1; i++) {
      mesh.box(x+w*.286*i,deck,z+sign*d*.71,d*.237,h*.214,d*.237,part.louver,part.fan);
    }
  }
  const mast = x+[.39,0,-.41,0][variant]*w;
  mesh.box(mast,deck,z,.083,h*.82,.083,part.pier);
  mesh.box(mast,roofY+h*.908,z,.13,h*.092,.13,part.beacon);
}
