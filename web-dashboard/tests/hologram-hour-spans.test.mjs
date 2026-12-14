import assert from 'node:assert/strict';
import test from 'node:test';
import { validSpatial } from '../hologram/catalog.js';
import { hourInterval, hourStart, hourTick } from '../hologram/guides.js';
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
  ]) assert.equal(validSpatial(heat({ ...hour(3, 17), spans })), false, JSON.stringify(spans));
});
