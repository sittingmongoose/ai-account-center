import { scenery } from './scenery.js';
import * as THREE from 'three';

const side=256;
let pixels;

function rainforest() {
  if (pixels) return pixels;
  let seed=5142;
  const random=()=> (seed=seed*16807%2147483647)/2147483647;
  pixels=new Uint8Array(side*side*16);
  function stroke(tile,x,y,dx,dy,r,stem=false) {
    const length=Math.hypot(dx,dy), c=dx/length, s=dy/length;
    const bend=stem ? 0 : random()*.81-.41;
    const tilt=random()-.5, pigment=stem ? .83 : .45+random()*.5;
    const left=Math.max(2,Math.floor(Math.min(x,x+dx)-1.5*r));
    const right=Math.min(253,Math.ceil(Math.max(x,x+dx)+1.5*r));
    const bottom=Math.max(0,Math.floor(Math.min(y,y+dy)-1.5*r));
    const top=Math.min(254,Math.ceil(Math.max(y,y+dy)+1.5*r));
    for (let j=bottom;j<=top;j++) {
      for (let i=left;i<=right;i++) {
        const u=((i-x)*c+(j-y)*s)/length;
        if (u<0 || u>1) continue;
        const v=((j-y)*c-(i-x)*s)/r-bend*4*u*(1-u);
        const lobe=tile===2 ? .95+.06*Math.sin(57*u)+.022*Math.cos(124*u) : 1;
        const width=stem ? 1-.65*u : (4*u*(1-u))**.64*(1.16-.39*u)*lobe;
        if (Math.abs(v)>width) continue;
        const midrib=Math.abs(v)<.07;
        const line=Math.cos(6.28*(u*13-Math.abs(v)*1.8));
        const ridge=midrib ? .31 : .093*line;
        const slope=Math.sign(v)*(.26+.31*Math.abs(v))+.09*line;
        const k=4*(i+(tile%2)*side+2*side*(j+(tile>>1)*side));
        pixels[k]=Math.min(255,255*pigment*(.73+.23*u+ridge));
        pixels[k+1]=128+94*(tilt*c-slope*s);
        pixels[k+2]=128+94*(tilt*s+slope*c);
        pixels[k+3]=255;
      }
    }
  }
  for (const sign of [-1,1]) {
    for (let i=0;i<31;i++) {
      const t=i/31;
      const d=(.29+.71*Math.sin(Math.PI*(t+.04))**.71)*(1-.36*t);
      stroke(0,128,8+208*t+random()*5,sign*(113+random()*23)*d,21+random()*32,5+2*random());
    }
    for (let i=0;i<7;i++) {
      const y=6+28*i+random()*13, dx=sign*(87-i*5+10*random()), dy=27+23*random();
      stroke(1,128,y,dx,dy,2.8,true);
      for (let k=1;k<=8;k++) {
        const a=k*.114, angle=(k%2 ? 1.11 : -.63)+random()*.51;
        const length=24+random()*24;
        stroke(1,128+a*dx,y+a*dy,sign*length*Math.cos(angle),length*Math.sin(angle),8+random()*7);
      }
    }
    for (let i=0;i<10;i++) {
      const y=34+17*i+random()*7, extent=110*Math.sin(.21+.26*i)**.74;
      stroke(2,128-sign*11,y,sign*(12+extent),23+random()*41,12+random()*7);
    }
    for (let i=0;i<4;i++) {
      let x=128+sign*(3+i*11), y=0;
      const length=3+(3-i)*2;
      for (let j=0;j<length;j++) {
        const dx=sign*(random()*33-11), dy=22+random()*6;
        stroke(3,x,y,dx,dy,4.4-j*.25,true);
        if (random()>.17) stroke(3,x,y,sign*(13+random()*27),23,7+random()*7);
        x+=dx;
        y+=dy;
      }
    }
  }
  for (let i=0;i<4;i++) {
    stroke(i,128,188,0,65,[9,22,30,8][i]);
    stroke(i,128,0,0,245,4.3,true);
  }
  return pixels;
}

export function foliageMap(kit,uniforms) {
  if (!uniforms.foliage) {
    const map=new THREE.DataTexture(scenery('rainforest',rainforest),side*2,side*2);
    map.magFilter=THREE.LinearFilter;
    map.minFilter=THREE.LinearMipmapLinearFilter;
    map.generateMipmaps=true;
    map.needsUpdate=true;
    uniforms.foliage={value:map};
    kit.release?.(()=>map.dispose());
  }
  return uniforms.foliage;
}

export function sunlight(...surfaces) {
  const width=384, height=160, density=1.87;
  const depth=new Float32Array(width*height).fill(Infinity);
  for (const surface of surfaces) {
    const p=surface.attributes.position;
    const light=new THREE.BufferAttribute(new Float32Array(p.count),1);
    for (let i=0;i<p.count;i++) {
      const z=p.getZ(i);
      const u=Math.floor(width/2+density*(p.getX(i)-.51/.74*z));
      const v=Math.floor(height/2+density*(p.getY(i)+.43/.74*z));
      const index=u+width*v;
      light.setX(i,index);
      depth[index]=Math.min(depth[index],z);
    }
    surface.setAttribute('sunlight',light);
  }
  for (const surface of surfaces) {
    const {position,sunlight}=surface.attributes;
    for (let i=0;i<position.count;i++) {
      const cell=sunlight.getX(i);
      const z=position.getZ(i)-.57;
      let shadow=0;
      for (let j=-1;j<=1;j++) {
        for (let k=-1;k<=1;k++) {
          const occluder=depth[cell+width*j+k];
          shadow+=(2-Math.abs(j))*(2-Math.abs(k))*Math.min(1,Math.max(0,(z-occluder)*.6));
        }
      }
      sunlight.setX(i,1-shadow/16);
    }
  }
}
