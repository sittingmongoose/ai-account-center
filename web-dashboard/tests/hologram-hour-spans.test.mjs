import assert from 'node:assert/strict';
import test from 'node:test';
import { caption } from '../hologram/inscription.js';
import { captionKey } from '../../ios-app/Renderer/labels.js';
import { validSpatial } from '../hologram/catalog.js';
import { hourInterval, hourMark, hourStart, hourTick } from '../hologram/guides.js';
import { readingTitle } from '../hologram/readings.js';
import { dialLabel } from '../hologram/worlds/mariner.js';

const hour = (row, col, spans) => ({
  id: `heat-${row}-${col}`, label: 'Reading', text: '$1.00', value: 1, state: 'measured', row, col,
  ...(spans && { spans }),
});
const heat = (...items) => ({
  version: 1, snapshot: 'ae'.repeat(32),
  exhibits: [{ id: 'heat', label: 'Estimated cost by local hour', kind: 'heat', unit: 'USD', max: 1, items }],
});

test('whole hours and old cells without spans keep their standard wording', () => {
  for (const [row, col, title, start] of [
    [3, 17, 'Thursdays, 5–6 PM', '17:00'], [0, 0, 'Mondays, 12–1 AM', '00:00'],
    [0, 11, 'Mondays, 11 AM–12 PM', '11:00'], [6, 23, 'Sundays, 11 PM–12 AM', '23:00'],
  ]) {
    assert.equal(hourInterval(hour(row, col)), title);
    assert.equal(hourInterval(hour(row, col, [[col * 60, col * 60 + 60]])), title);
    assert.equal(hourStart(hour(row, col)), start);
    assert.equal(readingTitle({ kind: 'heat' }, hour(row, col)), title);
  }
});

test('half and quarter hour offsets name the interval the readings cover', () => {
  const kolkata = hour(3, 17, [[1050, 1110]]);
  assert.equal(hourInterval(kolkata), 'Thursdays, 5:30–6:30 PM');
  assert.equal(hourStart(kolkata), '17:30');
  assert.equal(dialLabel({}, kolkata)[0], 'Thu 5:30 PM  ·  $1.00');
  assert.equal(readingTitle({ kind: 'heat' }, kolkata), 'Thursdays, 5:30–6:30 PM');
  const kathmandu = hour(3, 17, [[1065, 1125]]);
  assert.equal(hourInterval(kathmandu), 'Thursdays, 5:45–6:45 PM');
  assert.equal(hourStart(kathmandu), '17:45');
  assert.equal(dialLabel({}, kathmandu)[0], 'Thu 5:45 PM  ·  $1.00');
  assert.equal(hourInterval(hour(3, 11, [[690, 750]])), 'Thursdays, 11:30 AM–12:30 PM');
  assert.equal(validSpatial(heat(kolkata, hour(3, 16, [[1005, 1065]]))), true);
});

test('an hour crossing local midnight names the next day and a changing offset keeps both starts', () => {
  assert.equal(hourInterval(hour(3, 23, [[1410, 1470]])), 'Thursdays, 11:30 PM–12:30 AM Friday');
  assert.equal(hourInterval(hour(6, 23, [[1425, 1485]])), 'Sundays, 11:45 PM–12:45 AM Monday');
  const mixed = hour(0, 2, [[120, 180], [150, 210]]);
  assert.equal(hourInterval(mixed), 'Mondays, 2–3 AM and 2:30–3:30 AM');
  assert.equal(hourStart(mixed), '02:00 / 02:30');
  assert.equal(hourTick([mixed, hour(6, 2), hour(2, 2, [[150, 210]])], 2), '2 AM\n2:30 AM');
  assert.equal(hourTick([hour(6, 2, [[150, 210]]), hour(1, 3)], 2), '2:30 AM');
  assert.equal(dialLabel({}, mixed)[0], 'Mon 2 AM / 2:30 AM  ·  $1.00');
  assert.equal(validSpatial(heat(mixed, hour(6, 23, [[1410, 1470]]))), true);
});

test('spans must sit inside their own hour, last one hour and stay ordered', () => {
  assert.equal(validSpatial(heat(hour(3, 17))), true);
  for (const spans of [
    [], [[1080, 1140]], [[1019, 1079]], [[1050, 1100]], [[1050, 1110], [1050, 1110]],
    [[1065, 1125], [1050, 1110]], [1050, 1110], [[1050.5, 1110.5]], 'spans', null,
    [[1050, 1305]], [[1050, 855]], [[1050, 1170], [1050, 1110]], [[1050, 1170], [1050, 1170]],
    [[1050, 1110.5]], [[1050, '1110']], [[1050, 1110, 60]], [[1050]], [[1050, null]],
  ]) assert.equal(validSpatial(heat({ ...hour(3, 17), spans })), false, JSON.stringify(spans));
  assert.equal(validSpatial(heat({ ...hour(3, 17), spans: Array.from({ length: 121 }, (_, i) => [1020 + i % 60, 1080 + i]) })), false);
});

test('an hour across a clock change names its real local end and the change', () => {
  const forward = hour(6, 1, [[90, 210]]);
  assert.equal(hourInterval(forward), 'Sundays, 1:30–3:30 AM (clocks went forward 1 hour)');
  assert.equal(readingTitle({ kind: 'heat' }, forward), 'Sundays, 1:30–3:30 AM (clocks went forward 1 hour)');
  assert.equal(hourStart(forward), '01:30');
  assert.equal(dialLabel({}, forward)[0], 'Sun 1:30 AM (clocks went forward)  ·  $1.00');
  assert.equal(hourInterval(hour(6, 1, [[90, 180]])), 'Sundays, 1:30–3 AM (clocks went forward 30 minutes)');
  const back = hour(6, 2, [[150, 150], [150, 210]]);
  assert.equal(hourInterval(back), 'Sundays, 2:30–2:30 AM (clocks went back 1 hour) and 2:30–3:30 AM');
  assert.equal(hourStart(back), '02:30');
  assert.equal(dialLabel({}, back)[0], 'Sun 2:30 AM (clocks went back)  ·  $1.00');
  const mixed = hour(6, 1, [[90, 150], [90, 210]]);
  assert.equal(hourInterval(mixed), 'Sundays, 1:30–2:30 AM and 1:30–3:30 AM (clocks went forward 1 hour)');
  assert.equal(hourStart(mixed), '01:30');
  assert.equal(hourTick([mixed, hour(5, 1, [[90, 150]])], 1), '1:30 AM');
  assert.equal(hourInterval(hour(6, 23, [[1410, 1530]])), 'Sundays, 11:30 PM–1:30 AM Monday (clocks went forward 1 hour)');
  assert.equal(hourInterval(hour(0, 0, [[30, -30]])), 'Mondays, 12:30 AM–11:30 PM Sunday (clocks went back 2 hours)');
  assert.equal(hourInterval(hour(6, 2, [[120, 360]])), 'Sundays, 2–6 AM (clocks went forward 3 hours)');
  assert.equal(hourInterval(hour(6, 2, [[120, 150]])), 'Sundays, 2–2:30 AM (clocks went back 30 minutes)');
  assert.equal(validSpatial(heat(forward, back, hour(5, 1, [[90, 150]]), hour(0, 0, [[30, -30]]),
    hour(4, 2, [[120, 360]]), hour(3, 2, [[120, 0]]), hour(2, 2, [[135, 210]]))), true);
  assert.equal(validSpatial(heat(mixed)), true);
  assert.equal(hourInterval(hour(6, 1, [[90, 220]])), 'Sundays, 1–2 AM');
  assert.equal(hourInterval(hour(6, 1, [[90, 150], [90, 140]])), 'Sundays, 1:30–2:30 AM');
});

test('whole hour zones keep whole hours when clocks change on the hour', () => {
  assert.equal(hourInterval(hour(6, 1)), 'Sundays, 1–2 AM');
  assert.equal(hourMark(hour(6, 1)), '1 AM');
  assert.equal(dialLabel({}, hour(6, 1))[0], 'Sun 1 AM  ·  $1.00');
});

test('Web labels and Metal keep each clock start and period on its own line', t => {
  const fills = [];
  const strokes = [];
  const ctx = {
    beginPath() {}, roundRect() {}, fill() {},
    measureText(word) { return { width: [...word].length * .63 * Number(this.font.match(/(\d+)px/)[1]) }; },
    strokeText(word, x, y) { strokes.push([word, y]); },
    fillText(word, x, y) { fills.push([word, y]); },
  };
  const previous = globalThis.document;
  t.after(() => {
    if (previous === undefined) delete globalThis.document;
    else globalThis.document = previous;
  });
  globalThis.document = { createElement: () => ({ getContext: () => ctx }) };
  for (const text of ['12:30 AM', '6:45 PM', '12 AM\n12:30 AM', '6 PM\r\n6:45 PM']) {
    const lines = text.split(/\r?\n/u);
    const options = { size: .84, background: 'black', fit: true, shadow: true, readout: true };
    if (lines.length === 2) options.secondary = '$1.00';
    const native = JSON.parse(captionKey(text, 2.4, lines.length, options));
    const mesh = caption(text, 2.4, lines.length, options);
    const canvas = mesh.material.map.image;
    assert.deepEqual([canvas.width, canvas.height], [native.width, native.height]);
    assert.deepEqual(native.lines, lines);
    assert.deepEqual(fills.map(([word]) => word), options.secondary ? [...lines, options.secondary] : lines);
    assert.deepEqual([...new Set(strokes.map(([word]) => word))], lines);
    assert.ok(fills.every(([, y], i) => y > (fills[i - 1]?.[1] || 0) && y < canvas.height));
    mesh.material.map.dispose();
    mesh.material.dispose();
    mesh.geometry.dispose();
    fills.length = strokes.length = 0;
  }
  caption('Very long ordinary caption', 2.4, 1);
  assert.match(fills[0][0], /…$/u);
});
