import * as THREE from 'three';
import { installGlacierSurface } from '../../web-dashboard/hologram/worlds/alpine-ice.js';

function surface({ z,back,width },columns,strips,steps,rear) {
  const input = new Float64Array(6+3*columns.length+2*strips.length);
  input.set([steps,rear,z,back,width,columns.length]);
  let i = 6;
  for (const { x,height,state } of columns) {
    input[i++] = x;
    input[i++] = height;
    input[i++] = state;
  }
  for (const { a,b } of strips) {
    input[i++] = a;
    input[i++] = b;
  }
  const mesh = globalThis.__aacGlacier(input);
  if (!mesh) return;
  const [rest,geology,index,normal,owners] = mesh;
  return {
    rest,geology,normal,indices:new THREE.BufferAttribute(index,1),
    pick:hit=>strips[owners[hit.faceIndex]]?.item,
  };
}

if (typeof globalThis.__aacGlacier === 'function') installGlacierSurface(surface);
