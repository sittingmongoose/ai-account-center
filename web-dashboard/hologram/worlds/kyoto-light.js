import { imprint } from './scenery.js';
import * as THREE from 'three';

const width=384,height=512;
const project=([x,y,z])=>[(x+.52*y+64)*3,(z-.49*y+141)*3,y*4];

const samples=`    vec2 t=(floor(uv-.5)+.5)/size;
    vec2 d=1./size;
    vec4 h=vec4(texture2D(shadowHeights,t).r,texture2D(shadowHeights,t+vec2(d.x,0.)).r,
                texture2D(shadowHeights,t+vec2(0.,d.y)).r,texture2D(shadowHeights,t+d).r)*63.75;`;

const illumination=heights=>`
  uniform sampler2D relief,shadowHeights;
  vec4 fleck(vec2 p){
    return texture2D(relief,p/128.);
  }
  float exposure(vec3 p){
    vec2 uv=(p.xz+vec2(.52,-.49)*p.y+vec2(64.,141.))*3.;
    vec2 size=vec2(${width}.,${height}.);
${heights}
    vec4 occlusion=smoothstep(vec4(p.y+.55),vec4(p.y+2.4),h);
    vec2 f=fract(uv-.5);
    vec2 edge=min(uv,size-uv);
    return 1.-smoothstep(0.,4.,min(edge.x,edge.y))*mix(mix(occlusion.x,occlusion.y,f.x),mix(occlusion.z,occlusion.w,f.x),f.y);
  }
`;

export const lighting=illumination(samples);
export const pavingLight=illumination(`
    #ifdef AAC_METAL
    vec4 h=textureGather(shadowHeights,(floor(uv-.5)+1.)/size).wzxy*63.75;
    #else
${samples}
    #endif`);

export function streetLight(uniforms){
  let seed=7133;
  const {pixels:field,ready:lit}=imprint('kyoto-relief',128*4,128);
  if(!lit) for(let i=0;i<field.length;i++) field[i]=(seed=seed*16807%2147483647)>>>23;
  const relief=new THREE.DataTexture(field,128,128);
  relief.wrapS=relief.wrapT=THREE.RepeatWrapping;
  relief.magFilter=THREE.LinearFilter;
  relief.minFilter=THREE.LinearMipmapLinearFilter;
  relief.generateMipmaps=true;
  relief.needsUpdate=true;
  const {pixels,ready}=imprint('kyoto-light',width,height);
  const shadowHeights=new THREE.DataTexture(pixels,width,height,THREE.RedFormat);
  shadowHeights.needsUpdate=true;
  uniforms.relief={value:relief};
  uniforms.shadowHeights={value:shadowHeights};

  function cast(a,b,c,mask){
    const ux=b[0]-a[0],uy=b[1]-a[1],vx=c[0]-a[0],vy=c[1]-a[1];
    const det=ux*vy-uy*vx;
    if(Math.abs(det)<.001) return;
    const x4=mask ? a[0]+ux+vx : a[0],y4=mask ? a[1]+uy+vy : a[1];
    const left=Math.max(0,Math.floor(Math.min(a[0],b[0],c[0],x4)));
    const right=Math.min(width,Math.ceil(Math.max(a[0],b[0],c[0],x4)));
    const bottom=Math.max(0,Math.floor(Math.min(a[1],b[1],c[1],y4)));
    const top=Math.min(height,Math.ceil(Math.max(a[1],b[1],c[1],y4)));
    for(let y=bottom;y<top;y++) for(let x=left;x<right;x++){
      const dx=x+.5-a[0],dy=y+.5-a[1];
      const u=(dx*vy-dy*vx)/det,v=(dy*ux-dx*uy)/det;
      if(u<0||v<0||u>=1||v>=1) continue;
      if(mask){
        const index=Math.floor(u*mask.width)+mask.width*Math.floor(v*mask.height);
        if(!mask.data[4*index+3]) continue;
      }else if(u+v>1) continue;
      const i=x+width*y;
      pixels[i]=Math.max(pixels[i],Math.min(255,a[2]+(b[2]-a[2])*u+(c[2]-a[2])*v));
    }
  }
  return {
    solid(points){
      if (ready) return;
      const [a,b,c,d]=points.map(project);
      cast(a,b,c);
      if(d) cast(a,c,d);
    },
    spray(matrix,mask){
      if (ready) return;
      const m=matrix.elements;
      const corner=(u,v)=>project([m[12]+u*m[0]+v*m[4],m[13]+u*m[1]+v*m[5],m[14]+u*m[2]+v*m[6]]);
      cast(corner(-.5,-.5),corner(.5,-.5),corner(-.5,.5),mask);
    },
    dispose(){
      relief.dispose();
      shadowHeights.dispose();
    },
  };
}
