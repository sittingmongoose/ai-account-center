import * as THREE from 'three';
import { bakedScenery } from './worlds/scenery.js';

const bodies = {
  beams: 'Harbor tug', ribbon: 'Chalet', heat: 'Lighthouse',
  skyline: 'West Hall platforms', stack: 'Navajo sandstone', columns: 'Galvanized bin',
};
const box = new THREE.Box3();
const part = new THREE.Box3();
const whole = new THREE.Box3();
const footprint = new THREE.Box3();
const chain = new THREE.Matrix4();

function current(node) {
  if (node.matrixAutoUpdate) node.updateMatrix();
  return node.matrix;
}

function relative(node, ancestor, target) {
  target.identity();
  for (let n = node; n && n !== ancestor; n = n.parent) target.premultiply(current(n));
  return target;
}

const local = new THREE.Matrix4();

function solid(node) {
  return node.geometry && !node.userData.overlay && !node.isLine && node.userData.text === undefined;
}

const verticesPerColumn = 24;
const columnLimit = 256;
const finiteReach = 1e300;
const scanned = 0xffffffff;
const plain = THREE.BufferAttribute.prototype;
const geometries = THREE.BufferGeometry.prototype;
const records = new WeakMap();
const seen = new THREE.Box3();
const corner = new THREE.Vector3();
const extremes = new Uint32Array(6);
let queued = new Uint32Array(0);
let clipped = new Float64Array(0);

function indexable(position) {
  return !position.normalized && position.getX === plain.getX && position.getY === plain.getY && position.getZ === plain.getZ;
}

function fresh(record, position) {
  return record.array === position.array && record.version === position.version
    && record.count === position.count && record.itemSize === position.itemSize;
}

function extentOf(array, count, itemSize) {
  let n = 0;
  let x0 = Infinity, y0 = Infinity, z0 = Infinity, x1 = -Infinity, y1 = -Infinity, z1 = -Infinity;
  for (let j = 0; n < count; n++, j += itemSize) {
    const x = array[j], y = array[j + 1], z = array[j + 2];
    if (!(x - x === 0 && y - y === 0 && z - z === 0)) return null;
    if (x <= x0) x0 = x < x0 || x !== 0 ? x : Math.min(x0, x);
    if (x >= x1) x1 = x > x1 || x !== 0 ? x : Math.max(x1, x);
    if (y <= y0) y0 = y < y0 || y !== 0 ? y : Math.min(y0, y);
    if (y >= y1) y1 = y > y1 || y !== 0 ? y : Math.max(y1, y);
    if (z <= z0) z0 = z < z0 || z !== 0 ? z : Math.min(z0, z);
    if (z >= z1) z1 = z > z1 || z !== 0 ? z : Math.max(z1, z);
  }
  if (!n) return null;
  const extent = new Float64Array(6);
  extent[0] = x0;
  extent[1] = y0;
  extent[2] = z0;
  extent[3] = x1;
  extent[4] = y1;
  extent[5] = z1;
  return extent;
}

function arrange(array, count, itemSize, extent) {
  const x0 = extent[0], z0 = extent[2], dx = extent[3] - x0, dz = extent[5] - z0;
  const vertices = Math.ceil(count), wanted = Math.max(1, Math.round(vertices / verticesPerColumn));
  let nx = 1, nz = 1;
  if (dx > 0 && dz > 0) {
    const edge = Math.sqrt(dx * dz / wanted);
    nx = Math.min(columnLimit, Math.max(1, Math.ceil(dx / edge)));
    nz = Math.min(columnLimit, Math.max(1, Math.ceil(dz / edge)));
  } else if (dx > 0) nx = Math.min(columnLimit, wanted);
  else if (dz > 0) nz = Math.min(columnLimit, wanted);
  const sx = dx > 0 ? nx / dx : 0, sz = dz > 0 ? nz / dz : 0, area = nx * nz;
  const Links = vertices < 0xffff ? Uint16Array : Uint32Array, end = Links === Uint16Array ? 0xffff : scanned;
  const first = new Int32Array(area).fill(-1), raw = new Float64Array(area * 6), next = new Links(vertices);
  let cells = 0;
  for (let i = 0, j = 0; i < count; i++, j += itemSize) {
    const x = array[j], y = array[j + 1], z = array[j + 2];
    let cx = (x - x0) * sx | 0, cz = (z - z0) * sz | 0;
    if (cx >= nx) cx = nx - 1;
    if (cz >= nz) cz = nz - 1;
    const c = cz * nx + cx, k = c * 6, head = first[c];
    first[c] = i;
    if (head < 0) {
      cells++;
      next[i] = end;
      raw[k] = raw[k + 3] = x;
      raw[k + 1] = raw[k + 4] = y;
      raw[k + 2] = raw[k + 5] = z;
      continue;
    }
    next[i] = head;
    if (x < raw[k]) raw[k] = x;
    else if (x > raw[k + 3]) raw[k + 3] = x;
    if (y < raw[k + 1]) raw[k + 1] = y;
    else if (y > raw[k + 4]) raw[k + 4] = y;
    if (z < raw[k + 2]) raw[k + 2] = z;
    else if (z > raw[k + 5]) raw[k + 5] = z;
  }
  const bounds = new Float64Array(cells * 6), heads = new Links(cells);
  for (let c = 0, k = 0; c < area; c++) {
    if (first[c] < 0) continue;
    heads[k] = first[c];
    for (let a = 0, from = c * 6, to = k * 6; a < 6; a++) bounds[to + a] = raw[from + a];
    k++;
  }
  return { cells, bounds, heads, next, end };
}

function linked(bounds, links) {
  const cells = bounds.length / 6;
  return {
    cells, bounds: new Float64Array(bounds), heads: links.subarray(0, cells), next: links.subarray(cells),
    end: links instanceof Uint16Array ? 0xffff : scanned,
  };
}

function sealed(array) {
  if (!(array instanceof Float32Array)) return null;
  const extent = extentOf(array, array.length / 3, 3);
  return extent && arrange(array, array.length / 3, 3, extent);
}

function sealedExtent(array) {
  const extent = array instanceof Float32Array && extentOf(array, array.length / 3, 3);
  return extent ? new Float32Array(extent) : null;
}

function sealedBounds(array) {
  const cells = sealed(array);
  return cells ? new Float32Array(cells.bounds) : null;
}

function sealedLinks(array) {
  const cells = sealed(array);
  if (!cells) return null;
  const links = new cells.next.constructor(cells.cells + cells.next.length);
  links.set(cells.heads);
  links.set(cells.next, cells.cells);
  return links;
}

function sealable(position) {
  return position.version === 0 && position.itemSize === 3 && position.count === position.array.length / 3;
}

function known(position) {
  const record = records.get(position);
  if (record && fresh(record, position)) return record;
  const { array, version, count, itemSize } = position;
  const whole = sealable(position);
  const baked = whole && bakedScenery(array, '#subject-extent', sealedExtent);
  const extent = baked ? new Float64Array(baked) : extentOf(array, count, itemSize);
  let reach = 0;
  if (extent) for (let k = 0; k < 6; k++) reach = Math.max(reach, Math.abs(extent[k]));
  const made = { array, version, count, itemSize, whole, extent, reach, cells: null, view: null };
  records.set(position, made);
  return made;
}

function cellsOf(record) {
  if (record.cells) return record.cells;
  const { array, count, itemSize, extent, whole } = record;
  const bounds = whole && bakedScenery(array, '#subject-bounds', sealedBounds);
  const links = bounds && bakedScenery(array, '#subject-links', sealedLinks);
  record.cells = links ? linked(bounds, links) : arrange(array, count, itemSize, extent);
  return record.cells;
}

export function measureBounds(geometry) {
  const position = geometry.attributes.position;
  const extent = position && indexable(position) && !geometry.morphAttributes.position?.length
    && geometry.computeBoundingBox === geometries.computeBoundingBox ? known(position).extent : null;
  if (!extent) {
    geometry.computeBoundingBox();
    return;
  }
  const bounds = geometry.boundingBox ??= new THREE.Box3();
  bounds.min.set(extent[0], extent[1], extent[2]);
  bounds.max.set(extent[3], extent[4], extent[5]);
}

function shape(node) {
  box.makeEmpty();
  node.traverse(child => {
    if (!solid(child)) return;
    child.geometry.boundingBox ?? measureBounds(child.geometry);
    box.union(part.copy(child.geometry.boundingBox).applyMatrix4(relative(child, node, local)));
  });
  return box.isEmpty() ? null : box;
}

function negativeZero(value) {
  return value === 0 && 1 / value < 0;
}

function affine(e, reach) {
  if (e[3] !== 0 || e[7] !== 0 || e[11] !== 0 || e[15] !== 1) return false;
  if (negativeZero(e[12]) || negativeZero(e[13]) || negativeZero(e[14])) return false;
  const linear = Math.abs(e[0]) + Math.abs(e[1]) + Math.abs(e[2]) + Math.abs(e[4]) + Math.abs(e[5]) + Math.abs(e[6])
    + Math.abs(e[8]) + Math.abs(e[9]) + Math.abs(e[10]);
  return linear * reach + Math.abs(e[12]) + Math.abs(e[13]) + Math.abs(e[14]) < finiteReach;
}

function single(a, b, c) {
  return (a === 0) + (b === 0) + (c === 0) >= 2;
}

function repeated(view, e, fx0, fz0, fx1, fz1) {
  for (let k = 0; k < 16; k++) if (!Object.is(view[k], e[k])) return false;
  return Object.is(view[16], fx0) && Object.is(view[17], fz0) && Object.is(view[18], fx1) && Object.is(view[19], fz1);
}

function remember(record, e, fx0, fz0, fx1, fz1, lx, ly, lz, hx, hy, hz) {
  const view = record.view ??= new Float64Array(26);
  for (let k = 0; k < 16; k++) view[k] = e[k];
  view[16] = fx0;
  view[17] = fz0;
  view[18] = fx1;
  view[19] = fz1;
  view[20] = lx;
  view[21] = ly;
  view[22] = lz;
  view[23] = hx;
  view[24] = hy;
  view[25] = hz;
}

function include(into, lx, ly, lz, hx, hy, hz) {
  into.min.set(Math.min(into.min.x, lx), Math.min(into.min.y, ly), Math.min(into.min.z, lz));
  into.max.set(Math.max(into.max.x, hx), Math.max(into.max.y, hy), Math.max(into.max.z, hz));
}

function sight(position, matrix, into) {
  const record = indexable(position) ? known(position) : null;
  const e = matrix.elements;
  if (!record?.extent || !affine(e, record.reach)) {
    for (let i = 0; i < position.count; i++) {
      corner.fromBufferAttribute(position, i).applyMatrix4(matrix);
      if (footprint.containsPoint(corner)) into.expandByPoint(corner);
    }
    return;
  }
  const e0 = e[0], e1 = e[1], e2 = e[2], e4 = e[4], e5 = e[5], e6 = e[6], e8 = e[8], e9 = e[9], e10 = e[10];
  const e12 = e[12], e13 = e[13], e14 = e[14];
  const fx0 = footprint.min.x, fz0 = footprint.min.z, fx1 = footprint.max.x, fz1 = footprint.max.z;
  const view = record.view;
  if (view && repeated(view, e, fx0, fz0, fx1, fz1)) {
    include(into, view[20], view[21], view[22], view[23], view[24], view[25]);
    return;
  }
  const xa = e0 < 0 ? 3 : 0, xb = e4 < 0 ? 4 : 1, xc = e8 < 0 ? 5 : 2, xA = 3 - xa, xB = 5 - xb, xC = 7 - xc;
  const ya = e1 < 0 ? 3 : 0, yb = e5 < 0 ? 4 : 1, yc = e9 < 0 ? 5 : 2, yA = 3 - ya, yB = 5 - yb, yC = 7 - yc;
  const za = e2 < 0 ? 3 : 0, zb = e6 < 0 ? 4 : 1, zc = e10 < 0 ? 5 : 2, zA = 3 - za, zB = 5 - zb, zC = 7 - zc;
  const g = record.extent;
  if (e0 * g[xa] + e4 * g[xb] + e8 * g[xc] + e12 > fx1 || e0 * g[xA] + e4 * g[xB] + e8 * g[xC] + e12 < fx0
    || e2 * g[za] + e6 * g[zb] + e10 * g[zc] + e14 > fz1 || e2 * g[zA] + e6 * g[zB] + e10 * g[zC] + e14 < fz0) return;
  const exactX = single(e0, e4, e8), exactY = single(e1, e5, e9), exactZ = single(e2, e6, e10);
  const exact = exactX && exactY && exactZ;
  const { cells, bounds: b, heads, next, end } = cellsOf(record);
  const { array, itemSize } = record;
  if (queued.length < cells) {
    queued = new Uint32Array(cells);
    clipped = new Float64Array(cells * 6);
  }
  let lx = Infinity, ly = Infinity, lz = Infinity, hx = -Infinity, hy = -Infinity, hz = -Infinity;
  let waiting = 0;
  extremes.fill(0);
  let sx0 = Infinity, sy0 = Infinity, sz0 = Infinity, sx1 = -Infinity, sy1 = -Infinity, sz1 = -Infinity;
  for (let c = 0, k = 0; c < cells; c++, k += 6) {
    const qx0 = e0 * b[k + xa] + e4 * b[k + xb] + e8 * b[k + xc] + e12;
    if (qx0 > fx1) continue;
    const qx1 = e0 * b[k + xA] + e4 * b[k + xB] + e8 * b[k + xC] + e12;
    if (qx1 < fx0) continue;
    const qz0 = e2 * b[k + za] + e6 * b[k + zb] + e10 * b[k + zc] + e14;
    if (qz0 > fz1) continue;
    const qz1 = e2 * b[k + zA] + e6 * b[k + zB] + e10 * b[k + zC] + e14;
    if (qz1 < fz0) continue;
    const qy0 = e1 * b[k + ya] + e5 * b[k + yb] + e9 * b[k + yc] + e13;
    const qy1 = e1 * b[k + yA] + e5 * b[k + yB] + e9 * b[k + yC] + e13;
    if (qx0 >= fx0 && qx1 <= fx1 && qz0 >= fz0 && qz1 <= fz1) {
      if (exactX) {
        if (qx0 < lx) lx = qx0;
        if (qx1 > hx) hx = qx1;
      }
      if (exactY) {
        if (qy0 < ly) ly = qy0;
        if (qy1 > hy) hy = qy1;
      }
      if (exactZ) {
        if (qz0 < lz) lz = qz0;
        if (qz1 > hz) hz = qz1;
      }
      if (exact) continue;
    }
    const p = waiting * 6;
    const cx0 = qx0 > fx0 ? qx0 : fx0, cx1 = qx1 < fx1 ? qx1 : fx1;
    const cz0 = qz0 > fz0 ? qz0 : fz0, cz1 = qz1 < fz1 ? qz1 : fz1;
    clipped[p] = cx0;
    clipped[p + 1] = qy0;
    clipped[p + 2] = cz0;
    clipped[p + 3] = cx1;
    clipped[p + 4] = qy1;
    clipped[p + 5] = cz1;
    if (cx0 < sx0) { sx0 = cx0; extremes[0] = waiting; }
    if (qy0 < sy0) { sy0 = qy0; extremes[1] = waiting; }
    if (cz0 < sz0) { sz0 = cz0; extremes[2] = waiting; }
    if (cx1 > sx1) { sx1 = cx1; extremes[3] = waiting; }
    if (qy1 > sy1) { sy1 = qy1; extremes[4] = waiting; }
    if (cz1 > sz1) { sz1 = cz1; extremes[5] = waiting; }
    queued[waiting++] = c;
  }
  for (let s = waiting ? -6 : 0; s < waiting; s++) {
    const p = s < 0 ? extremes[s + 6] : s;
    const c = queued[p];
    if (c === scanned) continue;
    if (s >= 0) {
      const k = p * 6;
      if (clipped[k] >= lx && clipped[k + 3] <= hx && clipped[k + 1] >= ly && clipped[k + 4] <= hy
        && clipped[k + 2] >= lz && clipped[k + 5] <= hz) continue;
    }
    queued[p] = scanned;
    for (let i = heads[c]; i !== end; i = next[i]) {
      const j = i * itemSize;
      const x = array[j], y = array[j + 1], z = array[j + 2];
      const px = e0 * x + e4 * y + e8 * z + e12;
      if (!(px >= fx0 && px <= fx1)) continue;
      const pz = e2 * x + e6 * y + e10 * z + e14;
      if (!(pz >= fz0 && pz <= fz1)) continue;
      const py = e1 * x + e5 * y + e9 * z + e13;
      if (px < lx) lx = px;
      if (px > hx) hx = px;
      if (py < ly) ly = py;
      if (py > hy) hy = py;
      if (pz < lz) lz = pz;
      if (pz > hz) hz = pz;
    }
  }
  remember(record, e, fx0, fz0, fx1, fz1, lx, ly, lz, hx, hy, hz);
  include(into, lx, ly, lz, hx, hy, hz);
}

function inView(body, root) {
  seen.makeEmpty();
  body.traverse(child => {
    if (solid(child)) sight(child.geometry.attributes.position, relative(child, root, local), seen);
  });
  return seen;
}

export function subjectBody(rig) {
  const name = bodies[rig.kind], found = [];
  if (name) rig.root.traverse(node => { if (node.name === name) found.push(node); });
  return found;
}

export function subjectScenery(rig) {
  for (const body of subjectBody(rig)) body.traverse(node => {
    const position = solid(node) && node.geometry.attributes.position;
    if (!position || !sealable(position)) return;
    bakedScenery(position.array, '#subject-extent', sealedExtent);
    bakedScenery(position.array, '#subject-bounds', sealedBounds);
    bakedScenery(position.array, '#subject-links', sealedLinks);
  });
}

export function subjectCentre(root, found, focusX, focusZ, reach, target, bounds) {
  footprint.min.set(focusX - reach, -Infinity, focusZ - reach);
  footprint.max.set(focusX + reach, Infinity, focusZ + reach);
  whole.makeEmpty();
  for (const body of found) {
    const span = shape(body);
    if (!span) continue;
    span.applyMatrix4(relative(body, root, chain));
    whole.union(footprint.containsBox(span) ? span : inView(body, root));
  }
  bounds?.copy(whole);
  return whole.isEmpty() ? target.set(focusX, 0, focusZ) : whole.getCenter(target);
}

const glass = new THREE.Vector3();
const ray = new THREE.Vector3();

export function glassLanding(point, eye, hinge, target, normal) {
  ray.subVectors(point, eye);
  const wall = (90 - hinge) * Math.PI / 180;
  let best = Infinity;
  for (const rotation of [-Math.PI / 2, wall]) {
    const ny = -Math.sin(rotation), nz = Math.cos(rotation);
    const facing = ny * ray.y + nz * ray.z;
    if (Math.abs(facing) < 1e-9) continue;
    const t = -(ny * eye.y + nz * eye.z) / facing;
    if (!(t > 0) || t >= best) continue;
    glass.copy(ray).multiplyScalar(t).add(eye);
    const along = glass.y * nz - glass.z * ny;
    if (rotation === wall ? along < 0 : glass.z < 0) continue;
    best = t;
    target.copy(glass);
    normal?.set(0, ny, nz);
  }
  return best < Infinity ? target.sub(point) : target.set(0, 0, 0);
}

export const standingRelief = { least: 12, most: 25 };
const paneFacing = new THREE.Vector3();
const sightline = new THREE.Vector3();

export function baseLanding(point, corners, eye, hinge, target) {
  paneFacing.set(0, 0, 0);
  glassLanding(point, eye, hinge, target, paneFacing);
  if (!paneFacing.lengthSq()) return target;
  const middle = paneFacing.dot(point);
  let front = -Infinity, back = Infinity;
  for (const corner of corners) {
    const depth = paneFacing.dot(corner) - middle;
    front = Math.max(front, depth);
    back = Math.min(back, depth);
  }
  const relief = THREE.MathUtils.clamp(front - back, standingRelief.least, standingRelief.most);
  sightline.subVectors(eye, point).sub(target).normalize();
  const toward = paneFacing.dot(sightline);
  if (toward > 0.05) target.addScaledVector(sightline, (relief - front) / toward);
  return target;
}
