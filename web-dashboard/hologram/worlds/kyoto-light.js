import { courtyard } from './kyoto-contact.js';
import { imprint } from './scenery.js';
import * as THREE from 'three';

const width=384,height=512;
const project=([x,y,z])=>[(x+.52*y+64)*3,(z-.49*y+141)*3,y*4];

export const lighting=`
  uniform sampler2D relief,shadowHeights;
  vec4 fleck(vec2 p){
    return texture2D(relief,p/128.);
  }
  float exposure(vec3 p){
    vec2 uv=(p.xz+vec2(.52,-.49)*p.y+vec2(64.,141.))*3.;
    vec2 size=vec2(${width}.,${height}.);
    vec2 edge=min(uv,size-uv);
    float border=min(edge.x,edge.y);
    if(border<=0.) return 1.;
    #ifdef AAC_METAL
    vec4 h=textureGather(shadowHeights,(floor(uv-.5)+1.)/size).wzxy*63.75;
    #else
    vec2 t=(floor(uv-.5)+.5)/size;
    vec2 d=1./size;
    vec4 h=vec4(textureLod(shadowHeights,t,0.).r,textureLod(shadowHeights,t+vec2(d.x,0.),0.).r,
                textureLod(shadowHeights,t+vec2(0.,d.y),0.).r,textureLod(shadowHeights,t+d,0.).r)*63.75;
    #endif
    vec4 occlusion=smoothstep(vec4(p.y+.55),vec4(p.y+2.4),h);
    vec2 f=fract(uv-.5);
    return 1.-smoothstep(0.,4.,border)*mix(mix(occlusion.x,occlusion.y,f.x),mix(occlusion.z,occlusion.w,f.x),f.y);
  }
`;

export { lighting as pavingLight };

function raster(pixels,width,height,channels=1){
  function cast(a,b,c,mask,channel=0){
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
      const i=channels*(x+width*y)+channel;
      pixels[i]=Math.max(pixels[i],Math.min(255,a[2]+(b[2]-a[2])*u+(c[2]-a[2])*v));
    }
  }
  return cast;
}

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

  const cast=raster(pixels,width,height);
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

const {left,back}=courtyard;
const across=courtyard.width*2,along=courtyard.depth*2;
const sampling=`
  uniform sampler2D court;
  vec2 courtUV(vec2 p){
    return (p+vec2(${-left}.,${-back}.))*vec2(2./${across}.,2./${along}.);
  }
`;
export const courtLight=sampling+`
  float courtSky(vec3 p,float sky){
    float obstruction=texture2D(court,courtUV(p.xz+vec2(.52,-.49)*p.y)).g*15.9375;
    return min(sky,1.-smoothstep(p.y+.35,p.y+1.25,obstruction));
  }
`;
export const coveredLight=`
  float coveredSky(vec3 p,float cover){
    if(cover>0.) cover=min(exposure(p),cover);
    return cover;
  }
`;

export function gardenLight(){
  const {pixels,ready}=imprint('kyoto/garden-light',across*4,along);
  const map=new THREE.DataTexture(pixels,across,along);
  map.minFilter=map.magFilter=THREE.LinearFilter;
  map.needsUpdate=true;
  const cast=raster(pixels,across,along,4);
  const top=([x,y,z])=>[(x-left)*2,(z-back)*2,y*16];
  const shade=([x,y,z])=>top([x+.52*y,y,z-.49*y]);
  function stamp(points,projection,channel){
    const [a,b,c,d]=points.map(projection);
    cast(a,b,c,null,channel);
    if(d)cast(a,c,d,null,channel);
  }
  function pool(x0,x1,z0,z1,radius,channel){
    if(ready)return;
    const r=radius*2;
    const a=(x0-left)*2,b=(x1-left)*2,c=(z0-back)*2,d=(z1-back)*2;
    const start=Math.max(0,Math.floor(a-r)),right=Math.min(across,b+r);
    const rear=Math.max(0,Math.floor(c-r)),front=Math.min(along,d+r);
    for(let z=rear;z<front;z++)for(let x=start;x<right;x++){
      const xx=Math.max(a-x-.5,x+.5-b,0),zz=Math.max(c-z-.5,z+.5-d,0);
      const t=(xx*xx+zz*zz)/(r*r);
      const i=(x+across*z)*4+channel;
      if(t<1)pixels[i]=Math.max(pixels[i],255*(1-t)**2/(1+6*t));
    }
  }
  return {
    map,
    solid(points){
      if(ready)return;
      stamp(points,top,0);
      stamp(points,shade,1);
    },
    contact(x0,x1,z0,z1){pool(x0,x1,z0,z1,1.5,2);},
    paper(x0,x1,z0,z1){pool(x0,x1,z0,z1,10,3);},
  };
}
