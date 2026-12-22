import { Matrix4, Vector3 } from 'three';

const { floor, max, min } = Math;
const half = 96, size = 2 * half, nowhere = -1e3, longest = 1.5, steepest = .5, finest = 14;

function standing(root) {
  root.updateMatrixWorld(true);
  const home = root.matrixWorld.clone().invert(), site = new Matrix4(), solids = [], blocks = [];
  root.traverseVisible(node => {
    const { geometry, material, userData } = node;
    if (!node.isMesh || geometry.isInstancedBufferGeometry || material.transparent || material.visible === false) return;
    if (userData.overlay || userData.roams || userData.text !== undefined) return;
    if (userData.blocks) return blocks.push(...userData.blocks());
    const matrix = new Matrix4().multiplyMatrices(home, node.matrixWorld);
    if (!node.isInstancedMesh) return solids.push({ geometry, matrix });
    for (let i = 0; i < node.count; i++) {
      node.getMatrixAt(i, site);
      solids.push({ geometry, matrix: matrix.clone().multiply(site) });
    }
  });
  return { solids, blocks };
}

function tops(solids) {
  const high = new Float32Array(size * size).fill(nowhere), corner = new Vector3();
  function raise(ax, ay, az, bx, by, bz, cx, cy, cz, splits) {
    const west = min(ax, bx, cx) + half, east = max(ax, bx, cx) + half, north = min(az, bz, cz) + half, south = max(az, bz, cz) + half;
    if (east < 0 || west >= size || south < 0 || north >= size) return;
    const top = max(ay, by, cy);
    if (splits && top - min(ay, by, cy) > steepest && max(east - west, south - north) > longest) {
      const ab = (ax - bx) ** 2 + (az - bz) ** 2, bc = (bx - cx) ** 2 + (bz - cz) ** 2, ca = (cx - ax) ** 2 + (cz - az) ** 2;
      if (bc > ab && bc >= ca) return raise(bx, by, bz, cx, cy, cz, ax, ay, az, splits);
      if (ca > ab) return raise(cx, cy, cz, ax, ay, az, bx, by, bz, splits);
      const x = (ax + bx) / 2, y = (ay + by) / 2, z = (az + bz) / 2;
      raise(ax, ay, az, x, y, z, cx, cy, cz, splits - 1);
      return raise(x, y, z, bx, by, bz, cx, cy, cz, splits - 1);
    }
    const right = min(size - 1, floor(east)), bottom = min(size - 1, floor(south));
    for (let j = max(0, floor(north)); j <= bottom; j++) for (let i = max(0, floor(west)); i <= right; i++) if (high[j * size + i] < top) high[j * size + i] = top;
  }
  for (const { geometry: { index, attributes: { position } }, matrix } of solids) {
    const points = new Float32Array(3 * position.count), { count } = index ?? position;
    for (let i = 0; i < position.count; i++) corner.fromBufferAttribute(position, i).applyMatrix4(matrix).toArray(points, 3 * i);
    const at = i => 3 * (index ? index.getX(i) : i);
    for (let i = 0; i < count; i += 3) {
      const a = at(i), b = at(i + 1), c = at(i + 2);
      raise(points[a], points[a + 1], points[a + 2], points[b], points[b + 1], points[b + 2], points[c], points[c + 1], points[c + 2], finest);
    }
  }
  return high;
}

function widened(high) {
  const rows = new Float32Array(high.length), out = new Float32Array(high.length);
  for (let j = 0; j < size; j++) for (let i = 0; i < size; i++) {
    const o = j * size + i;
    rows[o] = max(high[o], i ? high[o - 1] : nowhere, i < size - 1 ? high[o + 1] : nowhere);
  }
  for (let o = 0; o < out.length; o++) out[o] = max(rows[o], o >= size ? rows[o - size] : nowhere, o < out.length - size ? rows[o + size] : nowhere);
  return out;
}

export function heightOf(high, x, z) {
  const u = x + half - .5, v = z + half - .5;
  if (!(u >= 0 && v >= 0 && u < size - 1 && v < size - 1)) return nowhere;
  const i = floor(u), j = floor(v), p = u - i, q = v - j, o = j * size + i;
  return (high[o] * (1 - p) + high[o + 1] * p) * (1 - q) + (high[o + size] * (1 - p) + high[o + size + 1] * p) * q;
}

export function rooftops({ root, fullGrown }) {
  const { solids, blocks } = fullGrown(() => standing(root)), reaches = [tops(solids)];
  return {
    blocks,
    within(reach) {
      while (reaches.length <= reach) reaches.push(widened(reaches.at(-1)));
      return reaches[reach];
    },
  };
}
