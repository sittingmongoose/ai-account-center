import { k5Enabled } from '../k5.js';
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

export const funnelPath = {
  height: 82, x0: 24, z0: -32, swayX: 6, swayFreq: 5, tiltX: -10,
  bendAmpX: 2.2, bendAmpZ: 3, bendRate: .24, bendTwist: 4, bendPhaseZ: .7, zFreq: 6,
};

export function glslFloat(n) {
  const s = String(n);
  return /[.eE]/.test(s) ? s : `${s}.`;
}

export function profileBoundsFor(p = funnelPath) {
  let loX = Infinity, hiX = -Infinity;
  for (let i = 0; i < 128; i++) {
    const h = i / 127;
    const cx = p.x0 + p.swayX * Math.sin(h * p.swayFreq) + p.tiltX * h;
    if (cx < loX) loX = cx;
    if (cx > hiX) hiX = cx;
  }
  const ax = Math.abs(p.bendAmpX), az = Math.abs(p.bendAmpZ);
  const minX = loX - ax, maxX = hiX + ax;
  const minZ = p.z0 - az, maxZ = p.z0 + az;
  const padX = Math.max(1, (maxX - minX) * .08);
  const padZ = Math.max(1, (maxZ - minZ) * .08);
  const xMin = Math.floor(minX - padX), xMax = Math.ceil(maxX + padX);
  const zMin = Math.floor(minZ - padZ), zMax = Math.ceil(maxZ + padZ);
  return { xMin, xSpan: Math.max(1, xMax - xMin), zMin, zSpan: Math.max(1, zMax - zMin), height: p.height };
}

export const funnelProfileBounds = profileBoundsFor(funnelPath);

export const funnelTouchdownRadius = Math.hypot(funnelPath.bendAmpX, funnelPath.bendAmpZ) + 8;

export function inFunnelScour(x, z) {
  return Math.hypot(x - funnelPath.x0, z - funnelPath.z0) < funnelTouchdownRadius;
}

function centerX(h) {
  return funnelPath.x0 + funnelPath.swayX * Math.sin(h * funnelPath.swayFreq) + funnelPath.tiltX * h;
}

function sampleAxis(y, turn, table, k, axis) {
  let x, bend, phase;
  if (table) {
    x = table[k];
    bend = turn - table[k+1];
    phase = table[k+2];
  } else {
    const h = Math.min(1, Math.max(0, y / funnelPath.height));
    x = centerX(h);
    bend = turn - h * funnelPath.bendTwist;
    phase = h * funnelPath.zFreq;
  }
  const center = x + funnelPath.bendAmpX * Math.sin(bend);
  const depth = funnelPath.z0 + funnelPath.bendAmpZ * Math.sin(bend * funnelPath.bendPhaseZ + phase);
  if (!axis) return [center, depth];
  axis[0] = center;
  axis[1] = depth;
  return axis;
}

export function funnelAxisAt(y, seconds) {
  return sampleAxis(y, seconds * funnelPath.bendRate);
}

export function funnelWidthAt(y) {
  const h = y / funnelPath.height, growth = 3.75 + h * (7.3 + 4.3 * h), { smoothstep } = THREE.MathUtils;
  if (h < .3) return growth + 1.1 * (1 - smoothstep(h, 0, .14)) ** 2 - 1.38 * smoothstep(h, .11, .26);
  return growth + 21.5 * smoothstep(h, .36, .91) ** 2 - 1.38 * (1 - smoothstep(h, .34, .63));
}

export const funnelTop = { wide: 48, close: 32, fades: 33 };

export function funnelFadeAt(y, closeup) {
  const { wide, close, fades } = funnelTop, from = wide + (close - wide) * closeup;
  return 1 - THREE.MathUtils.smoothstep(y, from, from + fades);
}

export function decodeProfileAxis(profile, y) {
  const { data, width } = profile.image;
  const u = Math.max(0, Math.min(1, y / funnelProfileBounds.height)) * (width - 1);
  const i0 = Math.floor(u), i1 = Math.min(width - 1, i0 + 1), f = u - i0;
  return [
    funnelProfileBounds.xMin + (data[i0 * 4] * (1 - f) + data[i1 * 4] * f) * funnelProfileBounds.xSpan / 255,
    funnelProfileBounds.zMin + (data[i0 * 4 + 1] * (1 - f) + data[i1 * 4 + 1] * f) * funnelProfileBounds.zSpan / 255,
  ];
}

export function buildFunnelAxisGlsl(p = funnelPath) {
  const f = glslFloat;
  return `vec2 funnelAxis(float y,float t){float h=clamp(y*(1./${f(p.height)}),0.,1.),bend=t*${f(p.bendRate)}-h*${f(p.bendTwist)};return vec2(${f(p.x0)}+(${f(p.swayX)})*sin(h*${f(p.swayFreq)})+(${f(p.tiltX)})*h+(${f(p.bendAmpX)})*sin(bend),${f(p.z0)}+(${f(p.bendAmpZ)})*sin(bend*${f(p.bendPhaseZ)}+h*${f(p.zFreq)}));}`;
}

export const funnelAxisGlsl = buildFunnelAxisGlsl(funnelPath);

function twistOffset(y) {
  const twist = Math.min(1,Math.max(0,(y-12)/10))*Math.min(1,Math.max(0,(52-y)/12));
  return .0248*(32-y)*twist*twist*(3-2*twist);
}

function profileColumns() {
  const data = new Float64Array(levels * 6);
  let built;
  return () => {
    const { height, x0, swayX, swayFreq, tiltX, bendTwist, zFreq } = funnelPath;
    if (!built || built.height !== height || built.x0 !== x0 || built.swayX !== swayX ||
        built.swayFreq !== swayFreq || built.tiltX !== tiltX || built.bendTwist !== bendTwist || built.zFreq !== zFreq) {
      for (let i = 0, k = 0; i < levels; i++, k += 6) {
        const y = height * (i / (levels - 1));
        const h = Math.min(1, Math.max(0, y / height));
        data[k] = centerX(h);
        data[k+1] = h * bendTwist;
        data[k+2] = h * zFreq;
        data[k+3] = .048*y;
        data[k+4] = .16*y;
        data[k+5] = twistOffset(y);
      }
      built = { height, x0, swayX, swayFreq, tiltX, bendTwist, zFreq };
    }
    return data;
  };
}

export function squallField() {
  const field=turbulenceField();
  const shadow=shadowField();
  const flow = new Uint8ClampedArray(levels * 4);
  const profile = new THREE.DataTexture(new Uint8Array(flow.buffer),levels,1);
  profile.magFilter = profile.minFilter = THREE.LinearFilter;
  const columns = k5Enabled('STORMCOLUMNS') ? profileColumns() : null;
  const pair = columns && [0, 0];
  let last;
  function update(seconds) {
    if (last === seconds) return;
    last = seconds;
    const table = columns?.();
    const turn = seconds*funnelPath.bendRate, drift = .62*seconds, wave = .34*seconds;
    for (let i = 0, k = 0; i < levels; i++, k += 6) {
      const y = table ? 0 : funnelPath.height*(i/(levels-1));
      const axis = sampleAxis(y, turn, table, k, pair);
      const angle = table ? table[k+3]-drift+.37*Math.sin(table[k+4]-wave)+table[k+5]
        : .048*y-drift+.37*Math.sin(.16*y-wave)+twistOffset(y);
      const x = axis[0], z = axis[1];
      flow[i*4] = (x-funnelProfileBounds.xMin)*255/funnelProfileBounds.xSpan;
      flow[i*4+1] = (z-funnelProfileBounds.zMin)*255/funnelProfileBounds.zSpan;
      flow[i*4+2] = (1+Math.cos(angle))*127.5;
      flow[i*4+3] = (1+Math.sin(angle))*127.5;
    }
    profile.needsUpdate = true;
  }
  update(0);
  return { field, shadow, profile, update, seed: fieldAsset('final')[0] };
}
