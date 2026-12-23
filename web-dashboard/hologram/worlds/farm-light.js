import { imprint } from './scenery.js';
import * as THREE from 'three';

let grain;

export function farmGrain(kit) {
  if (!grain) {
    let seed = 135493;
    grain = new Uint8Array(256*256);
    for (let i=0; i<grain.length; i++) {
      seed = (Math.imul(seed,1664525)+1013904223) >>> 0;
      grain[i] = seed >>> 24;
    }
  }
  const map = new THREE.DataTexture(grain,256,256,THREE.RedFormat);
  map.wrapS = map.wrapT = THREE.RepeatWrapping;
  map.magFilter = THREE.LinearFilter;
  map.minFilter = THREE.LinearMipmapLinearFilter;
  map.generateMipmaps = true;
  map.needsUpdate = true;
  kit.release?.(() => map.dispose());
  return { value: map };
}

export const fieldLight = `
  float sunbreak(vec2 p,float time) {
    float lane=dot(p,vec2(-.493,1.))+.56*time;
    float fold=.63*sin(lane*.317-.074*time)+.37*sin(lane*.721+.17*time);
    float shaft=smoothstep(.01,.84,fold+.48*sin(lane*.108+.07*time));
    return (.82+.48*shaft)*mix(1.12,.56,smoothstep(-28.,46.,p.x));
  }
`;

export const fieldNoise = `
  uniform sampler2D grainMap;
  float noise(vec2 p) {
    return texture2D(grainMap,(p+.5)/256.).r;
  }
`;

const shadowSize = 768;
const shadowWidth = 480;
const castX = 2.02, castZ = 1.01;

export function farmShade(kit,ground) {
  const {pixels,ready} = imprint('windbreak',shadowSize,shadowSize);
  const map = new THREE.DataTexture(pixels,shadowSize,shadowSize,THREE.RedFormat);
  map.magFilter = map.minFilter = THREE.LinearFilter;
  map.needsUpdate = true;
  kit.release?.(() => map.dispose());
  const scale = shadowSize/shadowWidth;
  function ellipse(x,z,length,width,strength) {
    const u=(x+shadowWidth*.5)*scale-.5, v=(z+shadowWidth*.5)*scale-.5;
    const reach=Math.ceil(scale*Math.max(length,width));
    const along=1/(Math.sqrt(5)*scale*length), across=1/(Math.sqrt(5)*scale*width);
    const left=Math.max(0,Math.ceil(u-reach)), right=Math.min(shadowSize-1,u+reach);
    const top=Math.max(0,Math.ceil(v-reach)), bottom=Math.min(shadowSize-1,v+reach);
    for (let j=top; j<=bottom; j++) {
      for (let i=left; i<=right; i++) {
        const a=(2*(i-u)+j-v)*along, b=(2*(j-v)-i+u)*across;
        const d=Math.max(0,Math.min(1,(1-a*a-b*b)*1.33));
        const index=j*shadowSize+i;
        pixels[index]=Math.max(pixels[index],255*strength*d*d*(3-2*d));
      }
    }
  }
  function cast(x,y,z,radius,height) {
    if (ready) return;
    ellipse(x,z,1.21*radius+.65,radius+.56,.76);
    let h=height;
    for (let i=0; i<2; i++) {
      h=Math.max(0,height+y-ground(x+castX*h,z+castZ*h));
    }
    ellipse(x+castX*h*.52,z+castZ*h*.52,1.25*h+.85,.57+.22*radius,.49);
    ellipse(x+castX*h,z+castZ*h,radius+.89*height+.41,radius+.52,.67);
  }
  return { map,cast };
}

export const fieldPerspective = `
  uniform vec3 ridgePlane;
  uniform vec4 recession;
  vec4 distanceShift(vec2 plot) {
    return recession*max(0.,dot(ridgePlane,vec3(plot,1.)));
  }
`;

export const fieldDepth = `
  uniform sampler2D groveShade;
  vec2 shadeUV(vec2 p){
    return .5+p/${shadowWidth}.;
  }
  vec3 haze(vec3 rgb,vec2 p){
    float d=smoothstep(51.,235.,length(p));
    vec3 sky=mix(vec3(.967,.416,.139),vec3(.094,.139,.199),smoothstep(-154.,68.,p.x));
    return mix(rgb,sky,d*.624);
  }
`;
