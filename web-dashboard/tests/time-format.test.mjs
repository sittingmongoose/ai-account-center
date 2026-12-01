// Every displayed time follows the display zone: validation, formatting, and DST-safe calendar math.
import test from 'node:test';
import assert from 'node:assert/strict';
import {
  DEFAULT_DISPLAY_TIME_ZONE,
  displayFormat,
  displayZoneName,
  getDisplayTimeZone,
  homeFormatProbe,
  homeZoneFacts,
  isDisplayTimeZone,
  lazyFormat,
  setDisplayTimeZone,
  zonedAddDays,
  zonedDayStart,
  zonedHour,
  zonedHourStart,
  zonedMonthStart,
  zonedParts,
  zonedWeekday,
} from '../public/time-format.mjs';

test('the display zone defaults to America/New_York and only takes zones Intl accepts', () => {
  assert.equal(getDisplayTimeZone(), DEFAULT_DISPLAY_TIME_ZONE);
  assert.equal(DEFAULT_DISPLAY_TIME_ZONE, 'America/New_York');
  assert.equal(isDisplayTimeZone('America/New_York'), true);
  assert.equal(isDisplayTimeZone('UTC'), true);
  assert.equal(isDisplayTimeZone('Mars/Olympus'), false);
  assert.equal(isDisplayTimeZone(''), false);
  assert.equal(isDisplayTimeZone(5), false);
  assert.equal(setDisplayTimeZone('Mars/Olympus'), false);
  assert.equal(getDisplayTimeZone(), 'America/New_York');
  assert.equal(setDisplayTimeZone('UTC'), true);
  assert.equal(getDisplayTimeZone(), 'UTC');
  assert.equal(setDisplayTimeZone('America/New_York'), true);
});

test('formatters render in the display zone, whatever the machine zone', () => {
  setDisplayTimeZone('America/New_York');
  // 2026-10-01T00:30Z is still Sep 30 in New York (EDT)
  const t = Date.parse('2026-10-01T00:30:00Z');
  assert.equal(displayFormat({ month: 'short', day: 'numeric' }).format(new Date(t)), 'Sep 30');
  assert.equal(lazyFormat({ hour: 'numeric', minute: '2-digit' }).format(new Date(t)), '8:30 PM');
  setDisplayTimeZone('UTC');
  assert.equal(displayFormat({ month: 'short', day: 'numeric' }).format(new Date(t)), 'Oct 1');
  assert.equal(displayZoneName(t), 'UTC');
  setDisplayTimeZone('America/New_York');
  assert.equal(displayZoneName(t), 'EDT');
  assert.equal(displayZoneName(Date.parse('2026-01-15T12:00:00Z')), 'EST');
});

test('the zoned calendar matches wall arithmetic, across a DST change', () => {
  setDisplayTimeZone('America/New_York');
  // a plain day: midnight, hour truncation, weekday (Mon 0 .. Sun 6)
  const noon = Date.parse('2026-10-01T16:00:00Z'); // Thu 12:00 EDT
  assert.equal(zonedDayStart(noon), Date.parse('2026-10-01T04:00:00Z'));
  assert.equal(zonedHour(noon), 12);
  assert.equal(zonedWeekday(noon), 3);
  assert.equal(zonedHourStart(noon), Date.parse('2026-10-01T16:00:00Z'));
  assert.equal(zonedMonthStart(noon), Date.parse('2026-10-01T04:00:00Z'));
  assert.deepEqual(zonedParts(noon), { year: 2026, month: 10, day: 1, hour: 12, minute: 0, second: 0, weekdaySun0: 4 });
  // over the Nov 1 fall-back (25-hour Sunday): each midnight is exact
  const sat = Date.parse('2026-10-31T15:00:00Z'); // Sat 11:00 EDT
  assert.equal(zonedAddDays(sat, 1), Date.parse('2026-11-01T04:00:00Z')); // Sun 00:00 EDT
  assert.equal(zonedAddDays(sat, 2), Date.parse('2026-11-02T05:00:00Z')); // Mon 00:00 EST
  assert.equal(zonedDayStart(Date.parse('2026-11-01T20:00:00Z')), Date.parse('2026-11-01T04:00:00Z'));
  // and over the Mar 8 spring-forward (23-hour Sunday)
  const fri = Date.parse('2026-03-06T15:00:00Z'); // Fri 10:00 EST
  assert.equal(zonedAddDays(fri, 2), Date.parse('2026-03-08T05:00:00Z')); // Sun 00:00 EST
  assert.equal(zonedAddDays(fri, 3), Date.parse('2026-03-09T04:00:00Z')); // Mon 00:00 EDT
  // month starts land on the 1st in-zone
  assert.equal(zonedMonthStart(Date.parse('2026-10-20T12:00:00Z')), Date.parse('2026-10-01T04:00:00Z'));
  setDisplayTimeZone('UTC');
  assert.equal(zonedDayStart(noon), Date.parse('2026-10-01T00:00:00Z'));
  setDisplayTimeZone('America/New_York');
});

// The probe is the contract with aac-num: the served views write en-US words only, so the Analytics frame asks for
// 'en-US' whatever the browser's locale is (a de-DE browser's own words are a retryable 503).
test('the format probe writes the locale it is asked for', () => {
  assert.deepEqual(homeFormatProbe('en-US'), [
    '-1,234.57', '1.23M', '-$1,234.50', 'Jan 5, 12:07 AM', '1:07 PM', 'Mon, Jan 5, 1:07 PM', 'Jan 5', '_abB',
  ]);
  assert.equal(homeFormatProbe('de-DE')[0], '-1.234,57');
  assert.equal(homeFormatProbe('fr-FR')[0].replace(/[\u202f\u00a0]/g, ' '), '-1 234,57');
});

// The zone facts are this engine's own offsets around today: the server declines a zone whose rules they contradict.
test('the zone facts cover the window and name each offset change once', () => {
  const now = Date.parse('2026-10-01T15:16:00Z');
  const facts = homeZoneFacts('America/New_York', now);
  assert.equal(facts.from, Date.parse('2026-06-03T00:00:00Z'));
  assert.equal(facts.to, Date.parse('2027-11-05T00:00:00Z'));
  // 2026-10-01 is EDT (-240), the Nov 1 fall-back is the first change in the window, then EST (-300)
  assert.deepEqual(facts.offsets, [
    [facts.from, -240],
    [Date.parse('2026-11-01T06:00:00Z'), -300],
    [Date.parse('2027-03-14T07:00:00Z'), -240],
  ]);
  assert.deepEqual(homeZoneFacts('America/New_York', now), facts);
  assert.notDeepEqual(homeZoneFacts('UTC', now).offsets, facts.offsets);
});
