import * as THREE from 'three';

export function drawnRanges(node) {
  const { geometry, material } = node;
  const available = geometry.index?.count ?? geometry.attributes.position.count;
  const range = geometry.drawRange;
  const groups = Array.isArray(material) ? geometry.groups : [{ start: 0, count: available, materialIndex: 0 }];
  return groups.flatMap(group => {
    const surface = Array.isArray(material) ? material[group.materialIndex] : material;
    const first = Math.max(0, range.start, group.start);
    const end = Math.min(available, range.start + range.count, group.start + group.count);
    const count = Math.floor((end - first) / 3) * 3;
    return surface?.visible && count > 0 ? [{ first, count, material: surface }] : [];
  });
}

export function coverageKind(node, material) {
  if (node.isSkinnedMesh || node.morphTargetInfluences?.length || node.geometry.isInstancedBufferGeometry)
    return 'animated vertex positions';
  if (material.alphaTest || material.alphaHash || material.alphaMap || material.clippingPlanes?.length || material.wireframe
    || material.onBeforeCompile !== THREE.Material.prototype.onBeforeCompile)
    return 'custom coverage';
  if (material.displacementMap || material.isRawShaderMaterial) return 'custom vertex positions';
  if (!material.isShaderMaterial) return null;
  const assignments = material.vertexShader.replace(/\/\/[^\n]*|\/\*[\s\S]*?\*\//g, '').match(/\bgl_Position\b[^;]*;/g) ?? [];
  const standard = node.isInstancedMesh
    ? 'gl_Position=projectionMatrix*modelViewMatrix*instanceMatrix*vec4(position,1.);'
    : 'gl_Position=projectionMatrix*modelViewMatrix*vec4(position,1.);';
  if (assignments.length !== 1 || assignments[0].replace(/\s/g, '') !== standard || /#include/.test(material.vertexShader))
    return 'custom vertex positions';
  if (/\b(?:discard|gl_FragDepth)\b/.test(material.fragmentShader)) return 'custom coverage';
  return null;
}

export function opaqueDepthSurface(material) {
  const unblended = material.blending === THREE.NoBlending ||
    (material.blending === THREE.NormalBlending && !material.transparent);
  return unblended && material.opacity === 1 && material.depthTest && material.depthWrite && material.colorWrite;
}

export function activeSurface(geometry, ranges, height = 0) {
  const positions = geometry.attributes.position;
  const layer = geometry.attributes.layerData;
  const index = geometry.index;
  const points = Array.from({ length: positions.count }, (_, i) => {
    const p = new THREE.Vector3().fromBufferAttribute(positions, i);
    if (height && layer) p.y += height * layer.getX(i);
    return p;
  });
  const ids = new Map();
  const welded = points.map(p => {
    const key = p.toArray().map(x => Math.round(x * 4096)).join(',');
    if (!ids.has(key)) ids.set(key, ids.size);
    return ids.get(key);
  });
  const edges = new Map();
  const faces = new Set();
  const triangles = [];
  let volume = 0;
  for (const { first, count, material } of ranges) {
    for (let offset = first; offset + 2 < first + count; offset += 3) {
      const vertex = index ? [index.getX(offset), index.getX(offset + 1), index.getX(offset + 2)] : [offset, offset + 1, offset + 2];
      const [a, b, c] = vertex.map(i => points[i]);
      const [u, v, w] = vertex.map(i => welded[i]);
      const normal = new THREE.Vector3().subVectors(b, a).cross(new THREE.Vector3().subVectors(c, a));
      if (!normal.lengthSq()) continue;
      faces.add([u, v, w].sort((a, b) => a - b).join(','));
      triangles.push({ a, b, c, normal, material, offset });
      volume += a.dot(new THREE.Vector3().crossVectors(b, c)) / 6;
      for (const [from, to] of [[u, v], [v, w], [w, u]]) {
        if (from === to) continue;
        const key = Math.min(from, to) * ids.size + Math.max(from, to);
        const edge = edges.get(key) ?? [0, 0];
        edge[0]++;
        edge[1] += from < to ? 1 : -1;
        edges.set(key, edge);
      }
    }
  }
  let boundary = 0, sameDir = 0, nonManifold = 0;
  for (const [count, winding] of edges.values()) {
    if (count === 1) boundary++;
    else {
      if (count > 2) nonManifold++;
      if (winding !== 0) sameDir++;
    }
  }
  return { triangles, boundary, sameDir, nonManifold, duplicates: triangles.length - faces.size, volume, tree: null };
}

function triangleTree(triangles) {
  const bounds = new THREE.Box3();
  for (const t of triangles) bounds.expandByPoint(t.a).expandByPoint(t.b).expandByPoint(t.c);
  if (triangles.length <= 8) return { bounds, triangles };
  const { x, y, z } = bounds.getSize(new THREE.Vector3());
  const axis = x >= Math.max(y, z) ? 'x' : y >= z ? 'y' : 'z';
  const mid = triangles.length >> 1;
  triangles.sort((p, q) => p.a[axis] + p.b[axis] + p.c[axis] - q.a[axis] - q.b[axis] - q.c[axis]);
  return { bounds, left: triangleTree(triangles.slice(0, mid)), right: triangleTree(triangles.slice(mid)) };
}

const at = (triangle, u, v) => triangle.a.clone().multiplyScalar(1 - u - v)
  .addScaledVector(triangle.b, u).addScaledVector(triangle.c, v);

export function exposedBackFaces(surface, matrix, camera, frontSign, limit = Infinity) {
  if (!surface.triangles.length) return { backCount: 0, unoccluded: 0 };
  const clip = new THREE.Matrix4().multiplyMatrices(camera.projectionMatrix, camera.matrixWorldInverse).multiply(matrix);
  const inverse = clip.clone().invert();
  const frustum = new THREE.Frustum().setFromProjectionMatrix(clip);
  const ray = new THREE.Ray();
  const hit = new THREE.Vector3();
  const allowed = (t, dot) => t.material.side === THREE.DoubleSide
    || (dot * frontSign < 0 ? t.material.side === THREE.FrontSide : t.material.side === THREE.BackSide);
  surface.tree ??= triangleTree(surface.triangles.slice());
  if (!frustum.intersectsBox(surface.tree.bounds)) return { backCount: 0, unoccluded: 0 };

  function covered(branch, point, distance, subject) {
    if (!ray.intersectBox(branch.bounds, hit) || hit.distanceToSquared(ray.origin) > distance && !branch.bounds.containsPoint(ray.origin))
      return false;
    if (!branch.triangles) return covered(branch.left, point, distance, subject) || covered(branch.right, point, distance, subject);
    return branch.triangles.some(t => t !== subject
      && allowed(t, t.normal.dot(ray.direction))
      && ray.intersectTriangle(t.a, t.b, t.c, false, hit)
      && hit.distanceToSquared(ray.origin) < distance - 1e-9
      && hit.distanceToSquared(point) > 1e-12);
  }

  let backCount = 0, unoccluded = 0;
  for (const t of surface.triangles) {
    if (t.material.side === THREE.DoubleSide) continue;
    let rejected = false;
    for (const [u, v] of [[1/3, 1/3], [1/6, 1/6], [2/3, 1/6], [1/6, 2/3]]) {
      const point = at(t, u, v);
      const ndc = new THREE.Vector4(point.x, point.y, point.z, 1).applyMatrix4(clip);
      if (ndc.w <= 0 || Math.max(Math.abs(ndc.x), Math.abs(ndc.y), Math.abs(ndc.z)) > ndc.w) continue;
      ray.origin.set(ndc.x / ndc.w, ndc.y / ndc.w, -1).applyMatrix4(inverse);
      ray.direction.subVectors(point, ray.origin).normalize();
      const facing = t.normal.dot(ray.direction);
      if (Math.abs(facing) <= 1e-10 || allowed(t, facing)) continue;
      rejected = true;
      if (!covered(surface.tree, point, ray.origin.distanceToSquared(point), t)) {
        unoccluded++;
        break;
      }
    }
    if (rejected) backCount++;
    if (unoccluded >= limit) break;
  }
  return { backCount, unoccluded };
}

function matches(attribute, snapshot) {
  if (!attribute || !snapshot) return !attribute && !snapshot;
  if (attribute !== snapshot.attribute || attribute.array.length !== snapshot.data.length) return false;
  for (let i = 0; i < snapshot.data.length; i++) {
    if (attribute.array[i] !== snapshot.data[i]) return false;
  }
  return true;
}

function snapshot(attribute) {
  return attribute && { attribute, data: attribute.array.slice() };
}

export function cachedSurface(geometry, ranges, cache, summarize) {
  const descriptor = ranges.map(({ first, count, material }) => [first, count, material.id, material.side]);
  const { index, attributes: { position } } = geometry;
  const layout = attribute => attribute && [attribute.version, attribute.count, attribute.itemSize,
    attribute.normalized, attribute.offset, attribute.data?.stride];
  const key = JSON.stringify([layout(index), layout(position), descriptor]);
  const cached = cache.get(geometry);
  if (cached?.key === key && cached.summarize === summarize && matches(index, cached.index)
      && matches(position, cached.position)) return cached.value;
  const surface = activeSurface(geometry, ranges);
  const value = summarize ? summarize(surface) : surface;
  cache.set(geometry, { key, summarize, value, index: snapshot(index), position: snapshot(position) });
  return value;
}

export function auditDraws(scene, camera, cache = new WeakMap()) {
  const reports = [];
  scene.traverseVisible(node => {
    if (!node.isMesh || !node.layers.test(camera.layers)) return;
    const ranges = drawnRanges(node);
    if (!ranges.some(range => opaqueDepthSurface(range.material))) return;
    const active = ranges.filter(range => opaqueDepthSurface(range.material));
    const surface = cachedSurface(node.geometry, active, cache);
    const { boundary, sameDir, nonManifold, volume } = surface;
    const reason = active.map(range => coverageKind(node, range.material)).find(Boolean);
    const culls = active.some(range => range.material.side !== THREE.DoubleSide);
    const result = { node, boundary, sameDir, nonManifold, volume, triangles: surface.triangles.length, culls, cpuUnverifiable: reason ?? null, instances: [] };
    reports.push(result);
    if (reason || !culls) return;
    const matrix = new THREE.Matrix4();
    const local = new THREE.Matrix4();
    for (let i = 0, count = node.isInstancedMesh ? node.count : 1; i < count; i++) {
      matrix.copy(node.matrixWorld);
      if (node.isInstancedMesh) {
        node.getMatrixAt(i, local);
        matrix.multiply(local);
      }
      const sign = Math.sign(matrix.determinant()) * Math.sign(node.matrixWorld.determinant());
      if (!sign) continue;
      const { unoccluded } = exposedBackFaces(surface, matrix, camera, sign, 1);
      if (unoccluded) result.instances.push(i);
    }
  });
  return reports;
}
