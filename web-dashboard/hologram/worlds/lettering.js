import { Quaternion, Vector3 } from 'three';
import { measuredSide, viewerTravel } from '../eye.js';

const breaks = / · | |(?=@)|(?<=[._-])(?=\p{L})/gu;
const tooLong = 1e4, anotherRow = 1e2, worthARow = .9, tooSmall = 1.2;
function parting(mark, before, after) {
  if (mark === ' · ') return 0;
  if (mark) return /\d$/u.test(before) || /^\d/u.test(after) ? anotherRow / 5 : .3;
  return /(\d[._-]|@\S+)$/u.test(before) ? anotherRow * 1.5 : .3;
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

const between = ' · ', domain = /(?<=\S)@[\w-]+(\.[\w-]+)+/gu;
const bare = words => words.replace(domain, '');
const opens = (words, start) => words.toLowerCase().startsWith(start.toLowerCase());

function sharing(entries) {
  const groups = new Map();
  for (const [key, member] of entries) {
    const group = groups.get(key) ?? new Map();
    if (!group.has(member)) group.set(member, group.size + 1);
    groups.set(key, group);
  }
  return groups;
}
const shared = (groups, key) => groups.get(key).size > 1;
const numbered = (groups, key, member) => shared(groups, key) ? groups.get(key).get(member) + between : '';

function spoken({ label = '', provider, owner, series, accountId }) {
  const words = String(label), [service = '', holder = '', ...rest] = accountId ? words.split(between) : [];
  return { words, accountId, service: provider || service, owner: owner || holder, limits: (series || (accountId ? rest.join(between) : words)).split(between) };
}

export function signNames({ items, whole = items, label = '' }) {
  const unsaid = words => words && !opens(label, words);
  const readings = whole.map(spoken), account = ({ service, owner }) => service + between + owner;
  const spellings = sharing(readings.flatMap(({ words, owner }) => [words, owner].join(between).toLowerCase().split(between).map(name => [bare(name), name])));
  const short = words => words.split(between).map(name => shared(spellings, bare(name).toLowerCase()) ? name : bare(name)).join(between);
  const holders = sharing(readings.map(reading => [account(reading), reading.accountId]));
  const signs = readings.map(reading => {
    const { words, service, owner, limits, accountId } = reading, number = numbered(holders, account(reading), accountId);
    if (!owner) return { title: number + short(words), name: number + (unsaid(service) && !opens(words, service) ? service + between : '') + short(words), window: '' };
    return { title: number + short(words), name: number + short(owner), window: [service !== owner && service, ...limits].filter(unsaid).join(between) };
  });
  const text = ({ name, window }) => name + '\n' + window, alike = sharing(signs.map((sign, i) => [text(sign), i]));
  const chosen = new Map(whole.map((item, i) => {
    const sign = signs[i], number = numbered(alike, text(sign), i);
    return [item, sign.window ? { ...sign, window: number + sign.window } : { ...sign, name: number + sign.name }];
  }));
  return items.map(item => chosen.get(item));
}

export const rowsOf = words => words.split('\n').length;
export const letterWidth = .56;
const advances = [[/[MW]/u, 1.01], [/[mw@]/u, .9], [/[\p{Lu}%]/u, .72], [/[iljtfr]/u, .36], [/[\s.,:;·'|]/u, .28]];
const advance = letter => advances.find(([kind]) => kind.test(letter))?.[1] ?? .6;
const inkWidth = row => Array.from(row).reduce((sum, letter) => sum + advance(letter), 0);
const widestRow = words => Math.max(advance(''), ...words.split('\n').map(inkWidth));
const margins = { bare: 4 / 144, shadow: 12 / 144, readout: 22 / 144, plate: .44 }, underline = .85;
export function lettersOf(words, width, height, size, look = 'bare', secondary = '') {
  const row = height / (rowsOf(words) + (secondary ? 1 : 0)), fits = line => (width - margins[look] * row) / widestRow(line);
  return Math.min(size * row, fits(words), secondary ? Math.min(underline * row, fits(secondary)) : Infinity);
}

export const widthOf = (words, height, size, look = 'bare') => (widestRow(words) * size + margins[look]) * height / rowsOf(words);

export function shareOut(parts, width, height) {
  const splits = parts.map(({ words, most }) => {
    const widest = Math.min(64, words.length), rooms = Array.from({ length: Math.max(0, widest - 3) }, (_, i) => wrapped(words, widest - i));
    return [...new Set(rooms.length ? rooms : [words])].map(text => ({ text, rows: rowsOf(text), letters: Math.min(most, width / widestRow(text)) }));
  });
  const settle = split => {
    let room = height, open = split.map((one, i) => ({ ...one, perRow: one.rows / parts[i].size }));
    for (;;) {
      const level = room / open.reduce((sum, one) => sum + one.perRow, 0), full = open.filter(one => one.letters <= level);
      if (!full.length) return split.map(one => ({ ...one, letters: Math.min(one.letters, level) }));
      room -= full.reduce((sum, one) => sum + one.perRow * one.letters, 0);
      open = open.filter(one => one.letters > level);
      if (!open.length) return split;
    }
  };
  const worth = split => {
    const letters = Math.min(...split.map(part => part.letters)), rows = split.reduce((sum, part) => sum + part.rows, 0);
    return letters < tooSmall ? letters - tooSmall : letters * worthARow ** rows;
  };
  const every = splits.reduce((made, choices) => made.flatMap(before => choices.map(choice => [...before, choice])), [[]]);
  return every.map(settle).reduce((best, split) => worth(split) - worth(best) > .001 ? split : best)
    .map((part, i) => ({ ...part, height: part.rows * part.letters / parts[i].size }));
}

const smallest = { wide: 9, closeup: 11 }, farEdge = 1.01;
const spot = new Vector3(), size = new Vector3(), rise = new Vector3(), viewer = new Vector3(), inward = new Quaternion();
const sway = (depth, side, middle = 0) => (away, edge) => Math.abs(away / depth - 1) * (side - edge * middle * Math.sign(away - depth));

function foldedPane({ config, passes, pointsPerPixel }, pass) {
  const { x, y, z } = viewer.set(config.seat.x ?? 0, config.seat.y, config.seat.z).applyQuaternion(inward);
  const [upper] = passes, half = config.widthMm / 2, [ceiling, sill] = pass === upper ? [pass.farMm, 0] : [0, -pass.farMm];
  const sharp = z * (upper.y + upper.height) * pointsPerPixel / config.heightMm;
  return { across: sharp, up: sharp, left: (half + x) / z, right: (half - x) / z, ceiling: (ceiling - y) / z, sill: (sill - y) / z, sway: sway(z, measuredSide, x) };
}

function openPane({ pointsPerPixel }, { camera, seat, seatDepth, travelZ, width, height }) {
  const { elements: e } = camera.projectionMatrix, { x, y, z } = viewer.copy(camera.position).applyQuaternion(inward);
  const across = e[0] * width * pointsPerPixel / 2, up = e[5] * height * pointsPerPixel / 2;
  const left = (1 - e[8]) / e[0], right = (1 + e[8]) / e[0], ceiling = (1 + e[9]) / e[5], sill = (e[9] - 1) / e[5];
  if (!seatDepth) return { across, up, left, right, ceiling, sill, sway: () => 0 };
  viewer.copy(seat).applyQuaternion(inward);
  const near = seatDepth + z - viewer.z, aside = x - viewer.x, over = y - viewer.y, closer = seatDepth / near;
  return {
    across: across * closer, up: up * closer, left: (left * near - aside) / seatDepth, right: (right * near + aside) / seatDepth,
    ceiling: (ceiling * near + over) / seatDepth, sill: (sill * near + over) / seatDepth, sway: sway(seatDepth, travelZ * viewerTravel.x / viewerTravel.z),
  };
}

export function glassAt({ root, phase }, position, upright, crown = 0) {
  if (!phase.pointsPerPixel) return null;
  const scale = root.getWorldScale(size).y, settled = phase.folded && phase.config?.tabletop && phase.config.seat;
  let seen = null;
  for (const pass of phase.passes ?? []) {
    inward.copy(pass.camera.quaternion).invert();
    const { across, up, left, right, ceiling, sill, sway } = (settled ? foldedPane : openPane)(phase, pass);
    const { x, y, z } = spot.copy(position).applyMatrix4(root.matrixWorld).applyQuaternion(inward).sub(viewer);
    if (z >= 0) return seen;
    if (upright) rise.copy(upright).transformDirection(root.matrixWorld).applyQuaternion(inward);
    else rise.set(0, 1, 0);
    const points = Math.fround(scale * Math.hypot(across * (rise.x - x * rise.z / z), up * (rise.y - y * rise.z / z)) / -z);
    const header = (phase.reservedTop || 0) / phase.config.heightMm * (pass.y + pass.height) * phase.pointsPerPixel;
    seen = {
      points,
      least: farEdge * (smallest.wide + (smallest.closeup - smallest.wide) * (phase.closeup || 0)),
      left: (x - z * left - sway(-z, -1)) / scale,
      right: (-z * right - x - sway(-z, 1)) / scale,
      above: (-z * ceiling - y) / scale - header / points,
    };
    const head = crown * scale;
    if ((y + head * rise.y) / -(z + head * rise.z) >= sill) break;
  }
  return seen;
}

export function neededScale(kit, position, letters, upright) {
  const glass = glassAt(kit, position, upright);
  return glass ? glass.least / (glass.points * letters) : 0;
}

export const legible = (kit, position, letters, upright) => Math.max(1, neededScale(kit, position, letters, upright));
