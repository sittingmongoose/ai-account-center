import { scenerySet } from './scenery.js';
import * as THREE from 'three';

export const volumeJitter = `uvec2 pixel=uvec2(gl_FragCoord.xy);
    uint pair=(pixel.x>>1u)*1597334677u+(pixel.y>>1u)*3812015801u;
    pair ^= pair>>16u;
    pair *= 2246822519u;
    pair ^= pair>>13u;
    uint rank=((pixel.x^pixel.y)&1u)*2u+(pixel.y&1u);
    float jitter=float((pair^(rank<<30u))>>8u)*(1./16777216.);`;

const size = 64;
const levels = 128;

function refine(coarse, edge, noise, weight) {
  const n = edge*2;
  const fine = new Float32Array(n**3);
  for (let z = 0; z < edge; z++) {
    for (let y = 0; y < edge; y++) {
      let i = (z*edge+y)*edge;
      let j = (z*n+y)*2*n;
      for (let x = 0; x < edge; x++, i++, j+=2) {
        fine[j] = coarse[i];
        fine[j+1] = (coarse[i]+coarse[x+1===edge ? i-x : i+1])*.5;
      }
    }
    for (let y = 0; y < n; y+=2) {
      const row = (2*z*n+y)*n, next = (2*z*n+(y+2)%n)*n;
      for (let x = 0; x < n; x++) fine[row+n+x] = (fine[row+x]+fine[next+x])*.5;
    }
  }
  const plane = n*n;
  for (let z = 0; z < n; z+=2) {
    const start = z*plane, next = (z+2)%n*plane;
    for (let j = 0; j < plane; j++) fine[start+plane+j] = (fine[start+j]+fine[next+j])*.5;
  }
  if (weight) {
    for (let i = 0; i < fine.length; i++) fine[i] += noise[i]*weight;
  }
  return fine;
}

const fieldAsset = scenerySet('squall',turbulence);

function turbulence() {
  let seed = 7135;
  const noise = new Uint8Array(size ** 3);
  for (let i = 0; i < noise.length; i++) {
    seed = (Math.imul(seed,1664525)+1013904223) >>> 0;
    noise[i] = seed >>> 24;
  }
  const broad = Float32Array.from(noise.subarray(0,8**3),value => value*.52);
  const rolls = refine(broad,8,noise,.31);
  const curls = refine(rolls,16,noise,.17);
  const billows = refine(curls,32,noise,0);
  const pixels = new Uint8Array(noise.length * 2);
  for (let i = 0; i < noise.length; i++) {
    pixels[i*2] = billows[i];
    pixels[i*2+1] = noise[i];
  }
  const n = size/2;
  const shadow = new Uint8Array(n**3);
  for (let z=0; z<n; z++) {
    for (let y=0; y<n; y++) {
      const row=(z*size+y)*size*4;
      for (let x=0; x<n; x++) shadow[(z*n+y)*n+x]=pixels[row+4*x];
    }
  }
  return { pixels, shadow, final: Uint32Array.of(seed) };
}

export function turbulenceField(single=false) {
  const pixels = fieldAsset('pixels');
  const data = single ? new Uint8Array(size ** 3) : pixels;
  if (single) for (let i=0;i<data.length;i++) data[i]=pixels[2*i];
  const field = new THREE.Data3DTexture(data,size,size,size);
  field.format = single ? THREE.RedFormat : THREE.RGFormat;
  field.wrapS = field.wrapT = field.wrapR = THREE.RepeatWrapping;
  field.magFilter = field.minFilter = THREE.LinearFilter;
  field.needsUpdate = true;
  return field;
}

function shadowField() {
  const n = size/2;
  const texture = new THREE.Data3DTexture(fieldAsset('shadow'),n,n,n);
  texture.format = THREE.RedFormat;
  texture.wrapS = texture.wrapT = texture.wrapR = THREE.RepeatWrapping;
  texture.magFilter = texture.minFilter = THREE.LinearFilter;
  texture.needsUpdate = true;
  return texture;
}

export function squallField() {
  const field=turbulenceField();
  const shadow=shadowField();
  const flow = new Uint8ClampedArray(levels * 4);
  const profile = new THREE.DataTexture(new Uint8Array(flow.buffer),levels,1);
  profile.magFilter = profile.minFilter = THREE.LinearFilter;
  let last;
  function update(seconds) {
    if (last === seconds) return;
    last = seconds;
    for (let i = 0; i < levels; i++) {
      const h = i / (levels-1), y = 82*h;
      const bend = seconds*.24-h*4;
      const x = 24+6*Math.sin(h*5)-10*h+2.2*Math.sin(bend);
      const z = -32+3*Math.sin(bend*.7+h*6);
      const twist = Math.min(1,Math.max(0,(y-12)/10))*Math.min(1,Math.max(0,(52-y)/12));
      const angle = .12*y-.62*seconds+.37*Math.sin(.16*y-.34*seconds)
        +.062*(32-y)*twist*twist*(3-2*twist);
      flow[i*4] = (x-4)*255/28;
      flow[i*4+1] = (z+36)*255/8;
      flow[i*4+2] = (1+Math.cos(angle))*127.5;
      flow[i*4+3] = (1+Math.sin(angle))*127.5;
    }
    profile.needsUpdate = true;
  }
  update(0);
  return { field, shadow, profile, update, seed: fieldAsset('final')[0] };
}
