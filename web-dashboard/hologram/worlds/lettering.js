import { Vector3 } from 'three';

const breaks = / · | |(?=@)|(?<=[._-])(?=\p{L})/gu;
const tooLong = 1e4, anotherRow = 1e2;
function parting(mark, before, after) {
  if (mark === ' · ') return 0;
  if (mark) return /\d$/u.test(before) || /^\d/u.test(after) ? anotherRow / 5 : .3;
  return /\d[._-]$/u.test(before) ? anotherRow * 1.5 : .3;
}

export function wrapped(words, room) {
  if (words.length <= room) return words;
  const stops = [...words.matchAll(breaks)].map(({ index, 0: mark }) => ({ end: index, next: index + mark.length, price: parting(mark, words.slice(0, index), words.slice(index + mark.length)) }));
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
const advances = [[/[MW]/u, 1.01], [/[mw@]/u, .9], [/[\p{Lu}%]/u, .72], [/[iljtfr]/u, .36], [/[\s.,:;·'|]/u, .28]];
const advance = letter => advances.find(([kind]) => kind.test(letter))?.[1] ?? .6;
const inkWidth = row => Array.from(row).reduce((sum, letter) => sum + advance(letter), 0);
const widestRow = words => Math.max(advance(''), ...words.split('\n').map(inkWidth));
const margins = { bare: 4 / 144, shadow: 12 / 144 };
export function lettersOf(words, width, height, size, look = 'bare') {
  const row = height / rowsOf(words);
  return Math.min(size * row, (width - margins[look] * row) / widestRow(words));
}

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
