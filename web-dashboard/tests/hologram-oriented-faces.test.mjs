import assert from 'node:assert/strict';
import test from 'node:test';
import { sameIndexedFaces } from './browser/optics/oriented-faces.js';

const corner = (x,y,z) => [x,y,z,1];
const [a,b,c,d,e,f] = [corner(0,0,0),corner(1,0,0),corner(0,1,0),corner(1,0,1),corner(0,0,1),corner(0,1,1)];
const corners = (...points) => Float32Array.from(points.flat());
const faces = Uint16Array.of(0,1,2,3,4,5);
const first = corners(a,b,c,d,e,f);

test('counterpart faces may trade vertex slots and rotate their starting corner', () => {
  assert.ok(sameIndexedFaces(first, corners(e,f,d,c,a,b), faces, 6));
  assert.ok(sameIndexedFaces(first, first, faces, 6));
});

test('the same vertices with different winding, topology, depth or multiplicity are distinct', () => {
  for (const changed of [corners(a,c,b,d,e,f),corners(a,b,d,c,e,f),corners(a,b,c,d,e,corner(0,1,1.001)),
                         corners(a,b,c,a,b,c),corners(a,b,c,d,e,corner(NaN,1,1))]) {
    assert.equal(sameIndexedFaces(first, changed, faces, 6), false);
  }
});

test('face equality stays local to each instance and requires complete triangle data', () => {
  const second = corners(a,b,c,d,e,corner(0,1,2));
  const both = Float32Array.of(...first, ...second);
  assert.ok(sameIndexedFaces(both, both, faces, 6));
  assert.equal(sameIndexedFaces(both, Float32Array.of(...second,...first), faces, 6), false);
  assert.equal(sameIndexedFaces(first, first, faces.slice(1), 6), false);
  assert.equal(sameIndexedFaces(first, first, Uint16Array.of(1,2,6), 6), false);
  assert.equal(sameIndexedFaces(first, first, faces, 5), false);
});
