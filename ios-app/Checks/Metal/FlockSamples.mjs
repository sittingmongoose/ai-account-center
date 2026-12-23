import * as THREE from 'three';
import { flock } from '../../../web-dashboard/hologram/worlds/canyon-swifts.js';

const root = new THREE.Group();
let pose;
flock(THREE, { root, tick(update) { pose = update; } });
const geometry = root.getObjectByName('Soaring swifts').geometry;
const indices = Array.from(geometry.index.array);
const frames = [0, 1/120, 2.55, 7.083, 7.4, 8.7, 18.9, 34.2, 66, 90, 241.5, 1200].map(time => {
  pose(time);
  const {position, normal} = geometry.attributes;
  return [Array.from(position.array), Array.from(new Uint32Array(normal.array.buffer))];
});

function check(indices, frames) {
  let words = 0;
  for (const Index of [Uint16Array, Uint32Array]) {
    const faces = Index.of(65535, ...indices, 65535).subarray(1, -1);
    for (const [points, expected] of frames) {
      const position = Float32Array.of(37, ...points, 37).subarray(1, -1);
      const output = new Float32Array(expected.length + 2).fill(37);
      if (!__aacNormals(position, faces, output.subarray(1, -1))) throw Error('Flight mesh rejected');
      if (output[0] !== 37 || output[output.length - 1] !== 37) throw Error('Invalid view write');
      const bits = new Uint32Array(output.buffer, 4, expected.length);
      for (let i = 0; i < bits.length; i++) {
        if (bits[i] !== expected[i]) throw Error('Flight normal mismatch at '+[words, i]);
      }
      words += bits.length;
    }
    const triangle = Float32Array.of(0,0,0, 1,0,0, 0,1,0);
    const expected = Float32Array.of(0,0,1, 0,0,1, 0,0,1);
    for (const overlap of ['indices', 'positions']) {
      const storage = new Float32Array(12).fill(37);
      const result = storage.subarray(2, 11);
      const vertices = overlap === 'positions' ? storage.subarray(1, 10) : triangle.slice();
      const order = overlap === 'indices' ? new Index(storage.buffer, 8 + Index.BYTES_PER_ELEMENT, 3) : new Index(3);
      vertices.set(triangle);
      order.set([0, 1, 2]);
      const before = storage.slice();
      if (!__aacNormals(vertices, order, result)) throw Error('Rejected overlapping '+overlap);
      if (result.some((v, i) => v !== expected[i])) throw Error('Overwrote '+overlap+' before computing normals');
      if ([0, 1, 11].some(i => storage[i] !== before[i])) throw Error('Wrote outside overlapping output');
      words += result.length;
    }
  }
  const points = Float32Array.of(1,2,3,4,5,6,7,8,9);
  const faces = Uint16Array.of(0,1,2);
  const out = new Float32Array(9).fill(17);
  for (const args of [
    [points, Uint16Array.of(0,1,3), out], [points, faces.subarray(1), out],
    [points.subarray(1), faces, out], [points, faces, out.subarray(1)],
    [points, faces, new Uint32Array(9)], [points, new Uint8Array(3), out],
    [points.map(()=>NaN), faces, out], [points.map(()=>Infinity), faces, out], [null, faces, out],
  ]) {
    if (__aacNormals(...args) || out.some(f=>f!==17)) throw Error('Invalid mesh modified the output');
  }
  if (!__aacNormals(points, faces, out) || out.some(f=>f!==0)) throw Error('Degenerate triangle');
  return words;
}

process.stdout.write('('+check.toString()+')('+JSON.stringify(indices)+','+JSON.stringify(frames)+');');
