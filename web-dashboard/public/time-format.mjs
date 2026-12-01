// Every displayed time follows the display time zone from Settings (America/New_York until one is
// saved). bridge.js sets it once from GET /api/accounts/preferences and after every save; formatters
// come from here so tests set the zone explicitly instead of depending on the machine's zone.
export const DEFAULT_DISPLAY_TIME_ZONE = 'America/New_York';

let displayTimeZone = DEFAULT_DISPLAY_TIME_ZONE;
const cache = new Map();

/** True for a zone Intl accepts (the server applies the same rule, plus its name shape). */
export function isDisplayTimeZone(value) {
  if (typeof value !== 'string' || !value || value.length > 64) return false;
  try {
    new Intl.DateTimeFormat('en-US', { timeZone: value }).format(0);
    return true;
  } catch {
    return false;
  }
}

export function setDisplayTimeZone(value) {
  if (!isDisplayTimeZone(value)) return false;
  if (value !== displayTimeZone) {
    displayTimeZone = value;
    cache.clear();
    zoneNameFormats.clear();
  }
  return true;
}

export function getDisplayTimeZone() {
  return displayTimeZone;
}

/** A cached formatter in the display zone. `options` must be a stable key shape per call site. */
export function displayFormat(options) {
  const key = `${displayTimeZone}|${JSON.stringify(options)}`;
  let formatter = cache.get(key);
  if (!formatter) {
    formatter = new Intl.DateTimeFormat(undefined, { ...options, timeZone: displayTimeZone });
    if (cache.size > 32) cache.clear();
    cache.set(key, formatter);
  }
  return formatter;
}

/**
 * A module-level formatter that follows the display zone: call sites keep calling `.format` (or
 * `.formatToParts`), and the zone underneath is whatever `setDisplayTimeZone` last saved.
 */
export function lazyFormat(options) {
  return {
    format: (value) => displayFormat(options).format(value),
    formatToParts: (value) => displayFormat(options).formatToParts(value),
  };
}

const WEEKDAY = { Sun: 0, Mon: 1, Tue: 2, Wed: 3, Thu: 4, Fri: 5, Sat: 6 };

/** The wall clock in the display zone: { year, month, day, hour, minute, second, weekdaySun0 }. */
export function zonedParts(epoch) {
  const parts = displayFormat({
    weekday: 'short',
    year: 'numeric',
    month: 'numeric',
    day: 'numeric',
    hour: 'numeric',
    minute: 'numeric',
    second: 'numeric',
    hour12: false,
  }).formatToParts(new Date(epoch));
  const get = (type) => parts.find((part) => part.type === type)?.value;
  return {
    year: Number(get('year')),
    month: Number(get('month')),
    day: Number(get('day')),
    hour: Number(get('hour')) % 24,
    minute: Number(get('minute')),
    second: Number(get('second') ?? 0),
    weekdaySun0: WEEKDAY[get('weekday')] ?? 0,
  };
}

/** Monday-based weekday (0..6) and hour (0..23) in the display zone. */
export function zonedWeekday(epoch) {
  return (zonedParts(epoch).weekdaySun0 + 6) % 7;
}
export function zonedHour(epoch) {
  return zonedParts(epoch).hour;
}

/** Midnight starting the display-zone day holding `epoch`, including midnight transitions. */
export function zonedDayStart(epoch) {
  const want = zonedParts(epoch);
  const date = p => Date.UTC(p.year, p.month - 1, p.day);
  const guess = date(want);
  const offset = t => {
    const p = zonedParts(t);
    return date(p) + (p.hour * 3600 + p.minute * 60 + p.second) * 1000 - t;
  };
  let start = guess - offset(guess);
  start = guess - offset(start);
  const step = 15 * 60_000;
  for (let i = 0; i < 8 && date(zonedParts(start - step)) === guess; i++) start -= step;
  for (let i = 0; i < 8 && date(zonedParts(start)) < guess; i++) start += step;
  return start;
}

/**
 * `zonedDayStart` shifted by whole display-zone days: each step lands inside the next day (+25h
 * forward clears a 25-hour Sunday; -1h back lands inside the day before) and re-truncates.
 */
export function zonedAddDays(epoch, n) {
  let start = zonedDayStart(epoch);
  if (n > 0) for (let i = 0; i < n; i++) start = zonedDayStart(start + 90_000_000);
  if (n < 0) for (let i = 0; i < -n; i++) start = zonedDayStart(start - 3_600_000);
  return start;
}

/** Midnight starting the display-zone month holding `epoch`. */
export function zonedMonthStart(epoch) {
  return zonedAddDays(zonedDayStart(epoch), 1 - zonedParts(epoch).day);
}

/** The display-zone hour holding `epoch`, truncated. */
export function zonedHourStart(epoch) {
  const p = zonedParts(epoch);
  return epoch - (p.minute * 60 + p.second) * 1000 - (epoch % 1000);
}

// ---------------------------------------------------------------- the served views' proof of this browser
// Home and the served Analytics view are built in Rust (aac-views) with en-US words. The two facts below are what the
// server proves before it builds one: the browser's own formatters write the expected punctuation (`homeFormatProbe`),
// and its own time zone data gives the offsets the words are written with (`homeZoneFacts`). Both are the browser's
// `Intl`, so they live beside the display zone and not in any page module.
/** The option sets the probe asks for; `view-model.mjs` draws its own words with the same three. */
export const DATE_TIME = { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' };
export const CLOCK_TIME = { hour: 'numeric', minute: '2-digit' };
export const DAY_CLOCK = { weekday: 'short', month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' };
const probeFormats = new Map();
/** The probe's formatters for one locale ('' = the browser default), built once per locale. */
function probeFormatsFor(locale) {
  const key = locale ?? '';
  let formats = probeFormats.get(key);
  if (!formats) {
    const utc = (options) => new Intl.DateTimeFormat(locale, { ...options, timeZone: 'UTC' });
    formats = {
      number: new Intl.NumberFormat(locale, { maximumFractionDigits: 2 }),
      compact: new Intl.NumberFormat(locale, { notation: 'compact', maximumFractionDigits: 2 }),
      money: new Intl.NumberFormat(locale, { style: 'currency', currency: 'USD', maximumFractionDigits: 2 }),
      dateTime: utc(DATE_TIME),
      clockTime: utc(CLOCK_TIME),
      dayClock: utc(DAY_CLOCK),
      day: utc({ month: 'short', day: 'numeric' }),
    };
    probeFormats.set(key, formats);
  }
  return formats;
}
const probeWords = new Map();
/**
 * What the formatters of `locale` (the browser's when omitted) write for fixed values (UTC instants), in order: two
 * decimals, compact, money, the date and time, the clock, the day and clock, the day (claude-signins.mjs), and the
 * collation of four letters. The server builds Home (aac-views::home) only when its en-US formatters write exactly
 * these, and its served Analytics view (aac-views::analytics_usage_view) writes en-US words only, so
 * frame-analytics asks for `'en-US'` whatever the browser's locale is. Cached per locale.
 */
export function homeFormatProbe(locale) {
  const key = locale ?? '';
  const known = probeWords.get(key);
  if (known) return known;
  const formats = probeFormatsFor(locale);
  const first = Date.UTC(2026, 0, 5, 0, 7);
  const second = Date.UTC(2026, 0, 5, 13, 7);
  const words = [
    formats.number.format(-1234.567),
    formats.compact.format(1234567),
    formats.money.format(-1234.5),
    formats.dateTime.format(first),
    formats.clockTime.format(second),
    formats.dayClock.format(second),
    formats.day.format(first),
    ['b', 'a', 'B', '_'].sort((a, b) => a.localeCompare(b, locale)).join(''),
  ];
  probeWords.set(key, words);
  return words;
}
const ZONE_DAY = 86_400_000;
const ZONE_STEP = 6 * 3_600_000;
/** The window the zone facts cover, in days around today (UTC): older or later instants make the server decline. */
export const HOME_ZONE_DAYS = { past: 120, future: 400 };
/**
 * Analytics' window: its calendar can reach the oldest stored day (ten years back) and its words can name any day
 * the answer covers, so the zone facts must cover every instant the view writes.
 */
export const ANALYTICS_ZONE_DAYS = { past: 3700, future: 400 };
const zoneFacts = new Map();
/**
 * This engine's UTC offsets (minutes) for `timeZone` over a window of whole UTC days around `now`, as
 * `{from, to, offsets: [[start, minutes], ...]}`: each segment starts at the first second its offset holds (found by
 * the same `Intl` the page formats with). The server builds Home only when every clock and day word it would write is
 * the one these offsets give (aac-views `Zone`): the probe proves the punctuation, this proves the zone's rules,
 * which another engine's time zone data can set differently (Africa/Casablanca from 2026-09-20). Cached per zone and day.
 */
export function homeZoneFacts(timeZone, now) {
  return zoneFactsOver(timeZone, now, HOME_ZONE_DAYS);
}

/** Analytics' zone facts: Home's offsets over the window its view can write (`ANALYTICS_ZONE_DAYS`). */
export function analyticsZoneFacts(timeZone, now = Date.now()) {
  return zoneFactsOver(timeZone, now, ANALYTICS_ZONE_DAYS);
}

function zoneFactsOver(timeZone, now, days) {
  const day = Math.floor(now / ZONE_DAY) * ZONE_DAY;
  const key = `${timeZone}|${day}|${days.past}|${days.future}`;
  const known = zoneFacts.get(key);
  if (known) return known;
  const parts = new Intl.DateTimeFormat('en-US', {
    timeZone, hourCycle: 'h23', year: 'numeric', month: 'numeric', day: 'numeric', hour: 'numeric', minute: 'numeric', second: 'numeric',
  });
  const offset = (ms) => {
    const p = Object.fromEntries(parts.formatToParts(ms).map(({ type, value }) => [type, value]));
    const local = Date.UTC(Number(p.year), Number(p.month) - 1, Number(p.day), Number(p.hour) % 24, Number(p.minute), Number(p.second));
    return Math.round((local - Math.floor(ms / 1000) * 1000) / 60_000);
  };
  const from = day - days.past * ZONE_DAY;
  const to = day + days.future * ZONE_DAY;
  const offsets = [[from, offset(from)]];
  for (let t = from; t < to; ) {
    const current = offsets[offsets.length - 1][1];
    const next = Math.min(t + ZONE_STEP, to);
    if (offset(next) === current) {
      t = next;
      continue;
    }
    // The first second in (t, next] whose offset is not the current one.
    let lo = t / 1000;
    let hi = next / 1000;
    while (hi - lo > 1) {
      const mid = Math.floor((lo + hi) / 2);
      if (offset(mid * 1000) === current) lo = mid;
      else hi = mid;
    }
    offsets.push([hi * 1000, offset(hi * 1000)]);
    t = hi * 1000;
  }
  const facts = { from, to, offsets };
  zoneFacts.set(key, facts);
  return facts;
}

/**
 * The short zone name shown beside times ("EDT", "EST"); '' when it cannot be read. Always en-US: it labels the
 * served views' en-US words (Analytics sends it to the composer), so a browser locale must not change it.
 */
const zoneNameFormats = new Map();
export function displayZoneName(now = Date.now()) {
  try {
    let formatter = zoneNameFormats.get(displayTimeZone);
    if (!formatter) {
      formatter = new Intl.DateTimeFormat('en-US', { timeZone: displayTimeZone, timeZoneName: 'short' });
      zoneNameFormats.set(displayTimeZone, formatter);
    }
    return (
      formatter
        .formatToParts(new Date(now))
        .find((part) => part.type === 'timeZoneName')?.value || ''
    );
  } catch {
    return '';
  }
}
