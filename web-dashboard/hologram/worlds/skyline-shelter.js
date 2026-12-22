import { junctionX, junctionZ, avenueCenter, laneSpan } from './traffic-routes.js';
import { wardFalloff, wardStart } from './city-depth.js';
import { shaderFloat } from './motion-phase.js';
import { passage, vault, arch, edge } from './passage.js';
import * as THREE from 'three';
import { imprint } from './scenery.js';
import { artwork } from './artwork.js';

const scale=3;
const city={left:-56,back:-12,depth:82,offset:0};
const rail={left:-80,back:-26,depth:48,offset:city.depth};
const width=92*scale,height=(city.depth+rail.depth)*scale;
const elevation=16;
const stride=4*width;

function roofReach({left,back,depth},x,z) {
  return x*left+z*back+Math.max(0,x)*width/scale+Math.max(0,z)*depth;
}

export function streetReach(x,z) {
  const along=junctionZ*z+Math.abs(x)*laneSpan(1)*.5+Math.abs(z)*edge;
  const across=junctionX*x+avenueCenter*z+Math.abs(z)*laneSpan(0)*.5+Math.abs(x)*edge;
  return Math.max(along,across,roofReach(rail,x,z),roofReach(city,x,z));
}

const breeze=.18,gust=.063,drift=.085;
export const slant=[breeze+gust*.5,drift];

export const wind=`
  vec2 rainSlope(float t,float row,float seed){
    return vec2(${breeze}+.044*sin(t*1.4+row*.17)+seed*${gust},${drift});
  }
`;

function shelter(atlas,geometry){
  const {position,finish}=geometry.attributes;
  const {rigid,lamp,setback,streetside}=artwork.station;
  const blocks=atlas.subarray(0,rail.offset*scale*stride);
  const platform=atlas.subarray(blocks.length);
  let pixels,rows;
  const {array}=geometry.index;
  const corners=[new THREE.Vector3(),new THREE.Vector3(),new THREE.Vector3()];
  function project(dx,dz,channel){
    const [a,b,c]=corners;
    const x=a.x+a.y*dx,z=a.z+a.y*dz;
    const u=b.x+b.y*dx-x,v=b.z+b.y*dz-z;
    const r=c.x+c.y*dx-x,s=c.z+c.y*dz-z;
    const det=u*s-r*v;
    if(Math.abs(det)<1e-6)return;
    const endX=Math.min(width-1,Math.floor(x+Math.max(0,u,r)));
    const endZ=Math.min(rows-1,Math.floor(z+Math.max(0,v,s)));
    const startX=Math.max(0,Math.ceil(x+Math.min(0,u,r)));
    for(let j=Math.max(0,Math.ceil(z+Math.min(0,v,s)));j<=endZ;j++)for(let i=startX;i<=endX;i++){
      const m=((i-x)*s-(j-z)*r)/det,n=((j-z)*u-(i-x)*v)/det;
      if(m<0||n<0||m+n>1)continue;
      const at=j*stride+i*4+channel;
      const y=a.y+(b.y-a.y)*m+(c.y-a.y)*n;
      pixels[at]=channel?255:Math.max(pixels[at],Math.round(y*elevation));
    }
  }
  function trace(a,b,reach,channel){
    const u=b.x-a.x,v=b.z-a.z,d2=u*u+v*v;
    if(d2<1e-8)return;
    const x0=Math.max(0,Math.ceil(Math.min(a.x,b.x)-reach));
    const x1=Math.min(width-1,Math.floor(Math.max(a.x,b.x)+reach));
    const z1=Math.min(rows-1,Math.floor(Math.max(a.z,b.z)+reach));
    for(let j=Math.max(0,Math.ceil(Math.min(a.z,b.z)-reach));j<=z1;j++)for(let i=x0;i<=x1;i++){
      const x=i-a.x,z=j-a.z;
      const f=Math.min(1,Math.max(0,(u*x+v*z)/d2));
      const dx=x-f*u,dz=z-f*v;
      const weight=Math.max(0,1-(dx*dx+dz*dz)/(reach*reach));
      const at=j*stride+i*4+channel;
      pixels[at]=Math.max(pixels[at],Math.round(255*weight*weight));
    }
  }
  const start=new THREE.Vector3(),stop=new THREE.Vector3();
  for(let i=0;i<array.length;i+=3){
    const tag=finish.getW(array[i]);
    if(!rigid(tag))continue;
    const area=streetside(tag)||streetside(finish.getW(array[i+1]))||streetside(finish.getW(array[i+2]))?city:rail;
    const {left,back}=area;
    pixels=area===city?blocks:platform;
    rows=area.depth*scale;
    for(let k=0;k<3;k++){
      const p=corners[k].fromBufferAttribute(position,array[i+k]);
      p.x=(p.x-left)*scale-.5;
      p.z=(p.z-back)*scale-.5;
    }
    project(-slant[0]*scale,-slant[1]*scale,0);
    project(.38*scale,-.24*scale,1);
    for(let k=0;k<3;k++){
      const n=(k+1)%3;
      const a=corners[k],b=corners[n];
      if(a.y<.01&&b.y<.01)trace(a,b,.76*scale,2);
      if(tag===lamp&&finish.getX(array[i+k])===finish.getX(array[i+n])){
        const border=setback/Math.abs(finish.getY(array[i+k])-finish.getY(array[i+n]));
        start.lerpVectors(a,b,border);
        stop.lerpVectors(b,a,border);
        trace(start,stop,2.35*scale,3);
      }
    }
  }
}

function soften(pixels,step){
  const kernel=new Uint8Array(width*height);
  for(let i=0;i<kernel.length;i++)kernel[i]=pixels[i*4+1];
  for(let i=step;i<kernel.length-step;i++){
    pixels[i*4+1]=(kernel[i-step]+kernel[i]*2+kernel[i+step]+2)>>2;
  }
}

export function cover(kit,{line,fixed}){
  const {pixels,ready}=imprint('skyline/shelter',stride,height);
  if(!ready){
    for(const mesh of fixed)shelter(pixels,mesh.geometry);
    soften(pixels,1);
    soften(pixels,width);
  }
  const field=new THREE.DataTexture(pixels,width,height);
  field.minFilter=field.magFilter=THREE.LinearFilter;
  field.needsUpdate=true;
  kit.release?.(()=>field.dispose());
  return {shelter:{value:field},rise:{value:line.scale}};
}

function lookup({left,back,depth,offset}){
  return `
    vec2 span=vec2(${width/scale}.,${depth}.);
    vec2 uv=p-vec2(${left}.,${back}.);
    if(any(lessThan(uv,vec2(0.)))||any(greaterThan(uv,span)))return vec4(0.);
    uv.y+=${offset}.;
    return textureLod(shelter,uv*vec2(${scale/width},${scale/height}),0.);
  `;
}

export const protection=`
  uniform sampler2D shelter;
  uniform vec3 rise;
  ${passage}
  float streetScale(float back){
    float virtualDepth=max(.0,back-${wardStart}.);
    return max(.22,1.-${shaderFloat(wardFalloff)}*virtualDepth);
  }
  vec2 blocksAt(vec2 p,vec2 axis,float flatten){
    return ${wardStart}.*axis+(p-${wardStart}.*axis)/flatten;
  }
  vec4 arcadeCover(vec2 p){${lookup(city)}}
  vec4 railwayCover(vec2 p){${lookup(rail)}}
  vec4 shelterAt(vec2 site,vec2 blocks,float flatten){
    vec4 district=arcadeCover(blocks);
    district.r*=flatten;
    vec4 shade = max(district,railwayCover(site));
    float depth=coverDistance(site).y;
    float crown=1.-min(abs(site.x-${shaderFloat(junctionX)}),abs(site.y-${shaderFloat(junctionZ)}))/${edge};
    float runTop=${vault}+${arch}*max(crown,0.);
    shade.rg=max(shade.rg,vec2(runTop*${elevation/255}*smoothstep(-.07,.09,depth),smoothstep(-.82,.32,depth)));
    return shade*rise.y;
  }
  float ceiling(vec4 shade){return shade.r*${255/elevation};}
`;
