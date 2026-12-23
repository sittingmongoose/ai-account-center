import { clockShift, hourSpan } from './catalog.js';

const days = ['Monday','Tuesday','Wednesday','Thursday','Friday','Saturday','Sunday'];
export const weekdays = days.map(day => day.slice(0, 3));
const windows = [['five', '5-hour usage', '5-hour'], ['weekly', 'Weekly usage', 'Weekly']];
const span = item => item.series?.split(' · ').at(-1);

const dayMinutes = 24 * 60;
const wall = minute => ((minute % dayMinutes) + dayMinutes) % dayMinutes;
const period = minute => wall(minute) < dayMinutes / 2 ? 'AM' : 'PM';
const clock = minute => {
  const hour = Math.floor(wall(minute) / 60) % 12 || 12;
  return wall(minute) % 60 ? hour + ':' + String(wall(minute) % 60).padStart(2, '0') : String(hour);
};

const length = minutes => {
  const hours = Math.floor(Math.abs(minutes) / 60);
  const rest = Math.abs(minutes) % 60;
  const unit = (n, word) => n + ' ' + word + (n === 1 ? '' : 's');
  return [hours && unit(hours, 'hour'), rest && unit(rest, 'minute')].filter(Boolean).join(' ');
};
const change = span => {
  const shift = clockShift(span);
  return shift ? ' (clocks went ' + (shift > 0 ? 'forward ' : 'back ') + length(shift) + ')' : '';
};
const moves = spans => [...new Set(spans.map(clockShift).filter(Boolean).map(Math.sign))];
const unique = list => [...new Set(list)];

export function readingState(...items) {
  if (items.some(item => item.state === 'partial')) return 'Partial';
  return items.some(item => item.cached || item.state === 'cached') ? 'Cached' : '';
}

export function readingText(amount, ...items) {
  const state = readingState(...items);
  const text = String(amount ?? '');
  return text.split(' · ').includes(state) ? text : [state, text].filter(Boolean).join(' ');
}

export function hourSpans(item) {
  const hour = item.col;
  if (!Number.isInteger(hour) || hour < 0 || hour > 23) return [];
  const spans = Array.isArray(item.spans) ? item.spans.filter(span => hourSpan(span, hour)) : [];
  return spans.length ? spans : [[hour*60, hour*60+60]];
}

export function hourStart(item) {
  return unique(hourSpans(item).map(([from]) => String(Math.floor(from/60)).padStart(2, '0') + ':'
    + String(from % 60).padStart(2, '0'))).join(' / ');
}

export function hourMark(item) {
  const spans = hourSpans(item);
  const shifts = moves(spans).map(sign => sign > 0 ? 'clocks went forward' : 'clocks went back');
  return unique(spans.map(([from]) => clock(from) + ' ' + period(from))).join(' / ')
    + (shifts.length ? ' (' + shifts.join(', ') + ')' : '');
}

export function hourTick(items, col) {
  const starts = new Set();
  for (const item of items) if (item.col === col) {
    for (const [start] of hourSpans(item)) starts.add(start);
  }
  if (!starts.size) return hourMark({col});
  return [...starts].sort((a,b) => a-b).map(start => clock(start) + ' ' + period(start)).join('\n');
}

export function hourRange(item) {
  const spans = hourSpans(item);
  if (!days[item.row] || !spans.length) return item.label;
  const next = days[(item.row+1) % 7];
  const previous = days[(item.row+6) % 7];
  return spans.map(([from, to]) => {
    const boundary = period(from) === period(to) && to <= dayMinutes && to >= 0 ? '' : ' '+period(from);
    const day = to > dayMinutes ? ' ' + next : to < 0 ? ' ' + previous : '';
    return clock(from) + boundary + '–' + clock(to) + ' ' + period(to) + day + change([from, to]);
  }).join(' and ');
}

export function hourInterval(item) {
  return days[item.row] && hourSpans(item).length ? days[item.row] + 's, ' + hourRange(item) : item.label;
}

export function compareWindows(sources) {
  const comparisons = [];
  for (const [key, label, name] of windows) {
    const byProvider = new Map();
    for (const source of sources) {
      if (source.kind !== 'columns') continue;
      for (const item of source.items) {
        if (!item.provider || span(item) !== name) continue;
        if (!byProvider.has(item.provider)) byProvider.set(item.provider,[]);
        byProvider.get(item.provider).push(item);
      }
    }
    if (byProvider.size < 2) continue;
    const entries = [];
    for (const list of byProvider.values()) {
      list.forEach((item,i) => {
        entries[i] ??= [];
        entries[i].push({...item, label:item.label === item.provider || item.label.startsWith(item.provider+' · ')
          ? item.label : item.provider+' · '+item.label});
      });
    }
    const items = entries.flat();
    comparisons.push({ id: 'compare-'+key, kind: 'columns', unit:'%', label, items,
      note: 'Each reading uses the selected account’s own allowance and reset time.',
      max: items.reduce((m,item) => Math.max(m,item.value ?? 0),100) });
  }
  return [...comparisons,...sources];
}

export function acceptedShares(source, usage) {
  const slices = usage?.donut?.segs;
  if (source.id !== 'donut' || !Array.isArray(slices) || source.items.length !== slices.length) return source;
  if (!slices.every((s,i) => s && s.name === source.items[i].label && s.value === source.items[i].text
    && typeof s.share === 'string' && s.share.length>0 && s.share.length<16)) return source;
  return { ...source, items:source.items.map((item,i) => ({
    ...item, share:slices[i].share+'%',
    exact:typeof slices[i].valueTip === 'string' && slices[i].valueTip || item.text,
  })) };
}
