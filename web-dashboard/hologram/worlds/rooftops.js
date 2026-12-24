import { Matrix4 } from 'three';

const { abs, ceil, floor, hypot, max, min } = Math;
export const half = 96, size = 2 * half;
const nowhere = -1e3, longest = 1.5, steepest = .5, finest = 14, shrunkest = 1.3;

function standing(root) {
  root.updateMatrixWorld(true);
  const home = root.matrixWorld.clone().invert(), site = new Matrix4(), solids = [], blocks = [];
  root.traverseVisible(node => {
    const { geometry, material, userData } = node;
    if (!node.isMesh || geometry.isInstancedBufferGeometry || material.visible === false || userData.overlay || userData.text !== undefined) return;
    if (!userData.track && (userData.roams || material.transparent && !material.depthWrite)) return;
    if (userData.blocks) return blocks.push(...userData.blocks());
    const matrix = new Matrix4().multiplyMatrices(home, node.matrixWorld);
    if (userData.track) solids.push({ geometry: userData.track(), matrix });
    if (!node.isInstancedMesh) return solids.push({ geometry, matrix });
    for (let i = 0; i < node.count; i++) {
      node.getMatrixAt(i, site);
      solids.push({ geometry, matrix: matrix.clone().multiply(site) });
    }
  });
  return { solids, blocks };
}

function placed({ array, count }, { elements: [ax, ay, az, , bx, by, bz, , cx, cy, cz, , dx, dy, dz] }) {
  const points = new Float32Array(3 * count);
  for (let i = 0; i < points.length; i += 3) {
    const x = array[i], y = array[i + 1], z = array[i + 2];
    points[i] = ax * x + bx * y + cx * z + dx;
    points[i + 1] = ay * x + by * y + cy * z + dy;
    points[i + 2] = az * x + bz * y + cz * z + dz;
  }
  return points;
}

function tops(solids) {
  const high = new Float32Array(size * size).fill(nowhere);
  function halve(ax, ay, az, bx, by, bz, cx, cy, cz, splits) {
    const ab = (ax - bx) ** 2 + (az - bz) ** 2, bc = (bx - cx) ** 2 + (bz - cz) ** 2, ca = (cx - ax) ** 2 + (cz - az) ** 2;
    if (bc > ab && bc >= ca) return halve(bx, by, bz, cx, cy, cz, ax, ay, az, splits);
    if (ca > ab) return halve(cx, cy, cz, ax, ay, az, bx, by, bz, splits);
    const x = (ax + bx) / 2, y = (ay + by) / 2, z = (az + bz) / 2;
    raise(ax, ay, az, x, y, z, cx, cy, cz, splits - 1);
    raise(x, y, z, bx, by, bz, cx, cy, cz, splits - 1);
  }
  function raise(ax, ay, az, bx, by, bz, cx, cy, cz, splits) {
    let west = ax, east = ax, north = az, south = az, low = ay, top = ay;
    if (bx < west) west = bx; else if (bx > east) east = bx;
    if (cx < west) west = cx; else if (cx > east) east = cx;
    if (bz < north) north = bz; else if (bz > south) south = bz;
    if (cz < north) north = cz; else if (cz > south) south = cz;
    if (by < low) low = by; else if (by > top) top = by;
    if (cy < low) low = cy; else if (cy > top) top = cy;
    west += half; east += half; north += half; south += half;
    if (east < 0 || west >= size || south < 0 || north >= size) return;
    if (splits && top - low > steepest && (east - west > longest || south - north > longest)) return halve(ax, ay, az, bx, by, bz, cx, cy, cz, splits);
    const left = west > 0 ? west | 0 : 0, right = east < size ? east | 0 : size - 1, bottom = south < size ? south | 0 : size - 1;
    for (let j = north > 0 ? north | 0 : 0; j <= bottom; j++) for (let o = j * size + left, last = j * size + right; o <= last; o++) if (high[o] < top) high[o] = top;
  }
  for (const { geometry: { index, attributes: { position } }, matrix } of solids) {
    const points = placed(position, matrix), corners = index?.array, { count } = index ?? position;
    for (let i = 0; i < count; i += 3) {
      const a = 3 * (corners ? corners[i] : i), b = 3 * (corners ? corners[i + 1] : i + 1), c = 3 * (corners ? corners[i + 2] : i + 2);
      raise(points[a], points[a + 1], points[a + 2], points[b], points[b + 1], points[b + 2], points[c], points[c + 1], points[c + 2], finest);
    }
  }
  return high;
}

function widened(high, by) {
  const rows = new Float32Array(high.length), out = new Float32Array(high.length), end = size - 1;
  for (let j = 0, o = 0; j < size; j++) for (let i = 0; i < size; i++, o++) {
    const west = high[i > by ? o - by : o - i], east = high[i + by < end ? o + by : o - i + end];
    let top = high[o];
    if (west > top) top = west;
    if (east > top) top = east;
    rows[o] = top;
  }
  for (let j = 0, o = 0; j < size; j++) {
    const up = (j > by ? -by : -j) * size, down = (j + by < end ? by : end - j) * size;
    for (let i = 0; i < size; i++, o++) {
      const north = rows[o + up], south = rows[o + down];
      let top = rows[o];
      if (north > top) top = north;
      if (south > top) top = south;
      out[o] = top;
    }
  }
  return out;
}

export function heightOf(high, x, z) {
  const u = x + half - .5, v = z + half - .5;
  if (!(u >= 0 && v >= 0 && u < size - 1 && v < size - 1)) return nowhere;
  const i = floor(u), j = floor(v), p = u - i, q = v - j, o = j * size + i;
  return (high[o] * (1 - p) + high[o + 1] * p) * (1 - q) + (high[o + size] * (1 - p) + high[o + size + 1] * p) * q;
}

export function highestBy(high, x, z) {
  const i = floor(x + half), j = floor(z + half);
  return high[min(size - 1, max(0, j)) * size + min(size - 1, max(0, i))];
}

const tile = 3, small = 5, grades = 8, discs = [];
export const discOf = reach => discs[ceil(grades * reach)] ??= cellsWithin(ceil(grades * reach) / grades);
function cellsWithin(reach) {
  const by = reach < small ? 1 : tile, around = ceil(reach / by), steps = [];
  for (let j = -around; j <= around; j++) for (let i = -around; i <= around; i++) {
    if (hypot(max(0, by * abs(i) - by / 2), max(0, by * abs(j) - by / 2)) <= max(0, reach - .5)) steps.push(by * (j * size + i));
  }
  return { by, border: by * around, steps };
}

export function highestUnder(high, x, z, { border, steps }) {
  const i = floor(x + half), j = floor(z + half), at = j * size + i;
  if (min(i, j) < border || max(i, j) >= size - border) return nowhere;
  let top = nowhere;
  for (const step of steps) if (high[at + step] > top) top = high[at + step];
  return top;
}

export function rooftops({ root, fullGrown }) {
  const { solids, blocks } = fullGrown(() => standing(root)), reaches = [tops(solids)];
  function within(reach) {
    let known = reach;
    while (!reaches[known]) known--;
    while (known < reach) {
      const by = min(reach - known, 2 * known + 1);
      reaches[known + by] = widened(reaches[known], by);
      known += by;
    }
    return reaches[reach];
  }
  return {
    blocks, within,
    prepare(reach, step = 1) { for (let width = step; width < shrunkest * reach + step; width += step) within(width); },
  };
}
