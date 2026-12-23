import { Vector3 } from 'three';

const breaks = / · | |(?=@)|(?<=[._-])(?=\p{L})/gu;
const tooLong = 1e4, anotherRow = 1e2;

export function wrapped(words, room) {
  if (words.length <= room) return words;
  const stops = [...words.matchAll(breaks)].map(({ index, 0: mark }) => ({ end: index, next: index + mark.length, price: mark === ' · ' ? 0 : .3 }));
  const best = [{ price: 0, next: 0, rows: [] }];
  for (const { end, next, price } of [...stops, { end: words.length, next: words.length, price: 0 }]) {
    best.push(best.reduce((least, before) => {
      const row = words.slice(before.next, end), spare = (room - row.length) / room;
      const sum = before.price + price + anotherRow + (spare < 0 ? tooLong * -spare : spare * spare);
      return !least || sum < least.price ? { price: sum, next, rows: [...before.rows, row] } : least;
    }, undefined));
  }
  return best.at(-1).rows.join('\n');
}

export const rowsOf = words => words.split('\n').length;
export const letterWidth = .56;
export const lettersOf = (words, width, height, size) =>
  Math.min(size * height / rowsOf(words), ...words.split('\n').map(row => width / (letterWidth * row.length)));

const smallest = { wide: 9, closeup: 11 }, farEdge = 1.01;
const spot = new Vector3(), size = new Vector3();

export function legible({ root, phase }, position, letters) {
  const [pass] = phase.passes ?? [];
  if (!pass || !phase.pointsPerPixel) return 1;
  const { camera, height } = pass;
  const depth = -spot.copy(position).applyMatrix4(root.matrixWorld).applyMatrix4(camera.matrixWorldInverse).z;
  const points = letters * root.getWorldScale(size).y * camera.projectionMatrix.elements[5] * height * phase.pointsPerPixel / (2 * depth);
  const least = smallest.wide + (smallest.closeup - smallest.wide) * (phase.closeup || 0);
  return depth > 0 ? Math.max(1, farEdge * least / points) : 1;
}
