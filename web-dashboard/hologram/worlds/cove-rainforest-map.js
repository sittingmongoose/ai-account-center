import { scenery } from './scenery.js';
import * as THREE from 'three';

const side=256, {cos,sin,abs,min,max,floor,ceil,PI}=Math;
let pixels;

function rainforest() {
  if (pixels) return pixels;
  let seed=5142;
  const rnd=()=>(seed=seed*16807%2147483647)/2147483647;
  pixels=new Uint8Array(side*side*16);
  function st(tile,x,y,dx,dy,r,stem=0,sh=.75,bb=0) {
    const len=Math.hypot(dx,dy);
    if (len<.5) return;
    const c=dx/len, s=dy/len, bend=stem ? bb : bb+rnd()*.64-.32, tilt=rnd()-.5, pad=r*(1.6+abs(bend));
    for (let j=max(1,floor(min(y,y+dy)-pad));j<=min(254,ceil(max(y,y+dy)+pad));j++)
      for (let i=max(2,floor(min(x,x+dx)-pad));i<=min(253,ceil(max(x,x+dx)+pad));i++) {
        const u=((i-x)*c+(j-y)*s)/len;
        if (u<0||u>1) continue;
        const v=((j-y)*c-(i-x)*s)/r-bend*4*u*(1-u);
        const w=(stem ? 1-.72*u : (4*u*(1-u))**.62*(1.12-.44*u)*(tile===2 ? .94+.07*sin(42*u) : 1))-abs(v);
        if (w<=0) continue;
        const ln=cos(6.28*(u*11-abs(v)*1.7)), sl=Math.sign(v)*(.26+.3*abs(v))+.07*ln;
        const a=min(255,w*r*340), k=4*(i+(tile%2)*side+512*(j+(tile>>1)*side));
        const na=a/255, q=pixels[k+3]/255*(1-na), wt=na+q;
        if (wt<1e-4) continue;
        pixels[k]=min(255,(min(255,255*sh*(stem ? .42+.24*u : .68+.3*u+(abs(v)<.09 ? .24 : .07*ln)))*na+pixels[k]*q)/wt+.5);
        pixels[k+1]=min(255,((128+88*(tilt*c-sl*s))*na+pixels[k+1]*q)/wt+.5);
        pixels[k+2]=min(255,((128+88*(tilt*s+sl*c))*na+pixels[k+2]*q)/wt+.5);
        pixels[k+3]=max(pixels[k+3],a);
      }
  }
  st(0,128,2,0,240,3.1,1,.56);
  for (let p=0;p<2;p++) {
    const sh=()=>p ? .66+.34*rnd() : .34+.21*rnd();
    for (const s of [-1,1]) for (let i=0;i<42;i++) {
      const t=(i+.35*p)/42, y0=6+206*t+rnd()*3;
      st(0,128,y0,s*(108+18*rnd())*(.24+.76*sin(PI*(t*.95+.05))**.74)*(1-.52*t),
        min(240-y0,16+34*t*(1-.42*t)+10*rnd()),2.5+1.3*rnd()*(1-.3*t),0,sh(),s*(.3+.24*t));
    }
    for (const [ag,rc,cv] of [[-.44,194,-.18],[.03,230,.04],[.46,190,.18]]) {
      const sx=128+ag*16, dx=sin(ag)*rc, dy=cos(ag)*rc;
      if (!p) st(2,sx,6,dx,dy,2.3,1,.48,cv);
      for (const s of [-1,1]) for (let i=0;i<18;i++) {
        const t=.12+.84*(i+.3*p)/18, sp=(48+14*rnd())*sin(PI*(t*.92+.06))**.72*(1-.35*t), a=ag+s*(1.06-.34*t)+(rnd()-.5)*.14;
        st(2,sx+dx*t+cv*26*t*(1-t),6+dy*t,sin(a)*sp,cos(a)*sp,3.8+2.4*(1-.35*t),0,sh(),s*.2);
      }
    }
    for (let i=0;i<6;i++) {
      let x=128+((i+.5)/6-.5)*156+(rnd()-.5)*14, y=2;
      const sg=5+floor(rnd()*5)+(i===2||i===3), bs=p ? .56 : .3;
      for (let j=0;j<sg;j++) {
        const dx=sin(j*.85+i*1.9+p*2.1)*12+(rnd()-.5)*8, dy=22+rnd()*5, tp=1-.34*j/sg;
        if (y+dy>246) break;
        st(3,x,y,dx,dy,2.2-.08*j,1,bs+.12,.12*sin(j+i));
        for (const s of [-1,1]) for (let q=0;q<2;q++) {
          const f=.25+.5*q+rnd()*.15, a=s*(.68+rnd()*.72), l=(13+rnd()*11)*tp;
          st(3,x+dx*f,y+dy*f,sin(a)*l,cos(a)*l,(4.5+rnd()*2.8)*tp,0,bs+.38*rnd());
        }
        x+=dx; y+=dy;
      }
    }
  }
  for (let p=0;p<4;p++) {
    seed=5142+p*7919;
    for (const [b,[ag,rc]] of [[-.56,184],[-.26,216],[.02,226],[.3,212],[.58,180]].entries()) {
      const sx=128+ag*18, sy=10+abs(ag)*14, dx=sin(ag)*rc, dy=cos(ag)*rc;
      if (!p) { st(1,sx,sy,dx,dy,2.4-.3*abs(ag),1,.42,(b%2?1:-1)*.18); continue; }
      const n=p===2 ? 12 : 10, bd=p===3 ? 4 : 5;
      for (let k=0;k<n;k++) {
        const t=.08+(k+.4*rnd())/n*.92, cx=sx+dx*t+(rnd()-.5)*24, cy=sy+dy*t+(rnd()-.5)*20;
        for (let m=0;m<bd;m++) {
          const a=ag+(m-bd*.45)*.82+(rnd()-.5)*.48, l=(25-3*p+(13-p)*rnd())*(1-.15*t);
          st(1,cx,cy,sin(a)*l,cos(a)*l,l*(.26+.07*rnd()),0,.04+.24*p+(.15+.03*p)*rnd());
        }
      }
    }
  }
  const cp=new Uint8Array(pixels.length);
  for (let p=0;p<2;p++) {
    cp.set(pixels);
    for (let q=0;q<4;q++) for (let y=1;y<255;y++) for (let x=1;x<255;x++) {
      const k=4*((q&1)*side+x+512*((q>>1)*side+y));
      if (cp[k+3]) continue;
      let r=0,g=0,b=0,n=0;
      for (const d of [-4,4,-2048,2048]) if (cp[k+d+3]>24||cp[k+d]) { r+=cp[k+d]; g+=cp[k+d+1]; b+=cp[k+d+2]; n++; }
      if (n) { pixels[k]=r/n; pixels[k+1]=g/n; pixels[k+2]=b/n; }
    }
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
      const index=floor(width/2+density*(p.getX(i)-.51/.74*z))+width*floor(height/2+density*(p.getY(i)+.43/.74*z));
      light.setX(i,index);
      depth[index]=min(depth[index],z);
    }
    surface.setAttribute('sunlight',light);
  }
  for (const surface of surfaces) {
    const {position,sunlight}=surface.attributes;
    for (let i=0;i<position.count;i++) {
      const cell=sunlight.getX(i), z=position.getZ(i)-.57;
      let shadow=0;
      for (let j=-1;j<=1;j++) for (let k=-1;k<=1;k++)
        shadow+=(2-abs(j))*(2-abs(k))*min(1,max(0,(z-depth[cell+width*j+k])*.6));
      sunlight.setX(i,1-shadow/16);
    }
  }
}
