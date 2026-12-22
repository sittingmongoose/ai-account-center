export const headerSize = 8, finishSize = 5, vertexSize = 11, indexSize = 2;

export function sculptureHeader(data) {
  const vertices = data.getUint16(0, true);
  const finishes = data.getUint16(2, true);
  const reduced = data.getUint32(4, true);
  const records = headerSize + finishes * finishSize;
  return { vertices, reduced, records, indices: records + vertices * vertexSize };
}

export function sculptureColumns(source, indices, restore) {
  const result = new Uint8Array(source.length);
  function transpose(start, end, size) {
    const base64Stride = size * 4;
    let cursor = start;
    for (let column = 0; column < base64Stride; column++) {
      for (let i = start + column; i < end; i += base64Stride) {
        if (restore) result[i] = source.charCodeAt(cursor++);
        else result[cursor++] = source.charCodeAt(i);
      }
    }
  }
  const boundary = Math.floor(indices * 4 / 3);
  transpose(0, boundary, vertexSize);
  transpose(boundary, source.length, indexSize);
  return new TextDecoder().decode(result);
}
