function surfaces(points, indices, start) {
  const triangles = [];
  for (let i = 0; i < indices.length; i += 3) {
    const keys = [];
    for (let j = i; j < i + 3; j++) {
      const offset = start + 4 * indices[j];
      keys.push(points.subarray(offset, offset + 4).join(','));
    }
    const [a,b,c] = keys;
    triangles.push([a+';'+b+';'+c, b+';'+c+';'+a, c+';'+a+';'+b].sort()[0]);
  }
  return triangles.sort();
}

export function sameIndexedFaces(a, b, indices, verticesPerInstance) {
  if (!a.length || a.length !== b.length || !indices.length || indices.length % 3 ||
      !Number.isInteger(verticesPerInstance) || verticesPerInstance < 1 || a.length % (verticesPerInstance * 4) ||
      !a.every(Number.isFinite) || !b.every(Number.isFinite) ||
      !indices.every(i => i >= 0 && i < verticesPerInstance && Number.isInteger(i))) return false;
  if (a.every((value,i) => value === b[i])) return true;
  for (let start = 0; start < a.length; start += verticesPerInstance * 4) {
    const left = surfaces(a, indices, start);
    const right = surfaces(b, indices, start);
    if (left.some((triangle,i) => triangle !== right[i])) return false;
  }
  return true;
}
