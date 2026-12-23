import { cases } from '../../../../tests/spec/views/analytics/cases.json';
import { readingText } from '../../../hologram/guides.js';
import { open, prepare } from '../../../hologram/index.js';
import { crowd, homeOf, quotaOf, twice } from '../../fixtures/account-crowd.mjs';

const hour = 3600000, start = Date.UTC(2026, 10, 17);
const days = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
const measured = (id, label, value, text, more) => ({ id, label, value, text, state: 'measured', ...more });
const many = (length, make) => Array.from({ length }, (_, i) => make(i));
const chart = (id, label, kind, unit, items, max = Math.max(...items.map(item => item.value))) => ({ id, label, kind, unit, max, items });

function analytics(accounts) {
  const view = structuredClone(cases.find(({ name }) => name === '7d-default').views.view);
  const shown = accounts.filter(account => account.meters.length);
  view.quota.focus = [];
  view.quota.groups = [...new Set(shown.map(account => account.provider))].map(label => ({
    label, rows: shown.filter(account => account.provider === label).map(({ id, owner, plan, meters: [{ label: win, used }] }) => ({
      id, label: owner, plan, win, hasValue: true, valueText: String(used), next: 'resets Tue 9:00 AM' })),
  }));
  view.spatial = { version: 1, snapshot: 'ae'.repeat(32), exhibits: [
    quotaOf(accounts),
    chart('trend', 'Tokens over time', 'ribbon', 'tokens', ['All', 'Claude', 'Codex'].flatMap((series, row) => many(28, i => measured(`trend-${row}-${i}`,
      `Nov ${17 + Math.floor(i / 4)} ${i % 4 * 6}:00`, 90 - row * 9 - i, `${90 - row * 9 - i}M`, { series, at: start + i * 6 * hour, end: start + (i + 1) * 6 * hour })))),
    chart('daily', 'Cost by day', 'stack', 'USD', many(7, col => ['Claude', 'Codex', 'Other'].map((series, row) => measured(`daily-${row}-${col}`, days[col],
      30 - row * 9, `$${30 - row * 9}`, { series, row, col, at: start + col * 24 * hour, end: start + (col + 1) * 24 * hour }))).flat(), 90),
    chart('models', 'Cost by model', 'stack', 'USD', many(26, i => measured('model-' + i, `model-number-${i + 1}-preview-2026`, 60 - i, `$${60 - i}`))),
    chart('heat', 'Activity by hour', 'heat', 'tokens', many(168, i => measured('heat-' + i, `${days[Math.floor(i / 24)]} ${i % 24}:00`, 1 + i, `${1 + i}M`, { row: Math.floor(i / 24), col: i % 24 }))),
  ] };
  return view;
}

const hinge = angleDegrees => ({
  metal: 1, maximumFramesPerSecond: 120, nativeScale: 3, angleDegrees,
  ...angleDegrees != null && innerWidth < innerHeight && { aspect: innerWidth / innerHeight, heightFraction: 1, crease: 0.5,
    ...angleDegrees > 0 && angleDegrees < 180 && { sensorDegrees: angleDegrees + 1.4, halfBendMm: 3.1 } },
});

export function bend(angleDegrees) {
  window.aacNativeHinge = hinge(angleDegrees);
  window.dispatchEvent(new CustomEvent('aac-native-hinge', { detail: window.aacNativeHinge }));
}

export async function openScene({ page = 'home', crowds = 1, safe = [0, 0, 0, 0], fold = null, app = true, rail = false, lying = 'portrait-primary' }) {
  const root = document.documentElement;
  const sent = [], heard = [], idle = () => {};
  ['top', 'right', 'bottom', 'left'].forEach((side, i) => root.style.setProperty('--safe-' + side, safe[i] + 'px'));
  Object.defineProperty(screen.orientation, 'type', { get: () => lying, configurable: true });
  if (rail) {
    root.dataset.chrome = 'rail';
    root.style.setProperty('--rail-w', safe[1] + 'px');
    root.style.setProperty('--rail-reserve', '252px');
  }
  if (app) {
    window.aacNativeHinge = hinge(fold);
    window.webkit = { messageHandlers: { aacHologram: { postMessage: message => sent.push(message) } } };
  }
  const stage = { frame: () => true, set: idle, resize: idle, restart: idle, resolution: idle, resetTiming: idle, dispose: idle, changing: false };
  await prepare(async () => ({ soundscape: () => ({
    cue: idle, cancelGestures: idle, stop: idle, pause: idle, place: idle, focus: idle, frame: (clock, playing) => heard.push(playing),
  }) }), async () => ({ bindScenery: () => () => stage }), async () => ({}));
  const people = crowds > 1 ? twice(crowd) : crowd;
  const scene = open(page, idle);
  const send = accounts => scene.update(JSON.stringify(page === 'home' ? homeOf(accounts) : analytics(accounts)));
  send(people);
  const health = fresh => scene.health(JSON.stringify(fresh), page === 'home' ? '' : '{}', '{}');
  const online = () => health(page === 'home' ? { statusLead: 'Updated', statusStrong: 'just now', statusMore: 'cached readings' } : {});
  online();
  await document.fonts.ready;
  scene.show();
  const last = name => JSON.parse(sent.findLast(({ operation, payload }) => operation === name && payload)?.payload ?? 'null');
  const plan = () => last('plan');
  const answer = detail => {
    const { generation } = sent.findLast(message => message.operation === 'open'), { version, epoch, replay } = plan();
    window.dispatchEvent(new CustomEvent('aac-metal', { detail: { generation, version, epoch, replay, ...detail } }));
  };
  const report = detail => {
    const { generation, revision } = sent.findLast(({ action }) => action === 'start' || action === 'recenter');
    window.dispatchEvent(new CustomEvent('aac-native-pose', { detail: { generation, revision, ...detail } }));
  };
  let seen;
  function pose(valid, x) {
    cancelAnimationFrame(seen);
    report({ valid, x, y: 0, z: 0, ageMs: 0, sentAt: Date.now() });
    seen = requestAnimationFrame(() => pose(valid, x));
  }
  if (app) {
    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    answer({ presented: true });
  }
  return {
    plan, heard, online, close: scene.dispose, empty: () => scene.update(''),
    offline: () => health(page === 'home' ? { statusLead: 'Offline', statusStrong: '1m ago', statusMore: 'cached readings' }
      : { shown: true, stale: true, updating: false, note: 'Offline · data from 1m ago' }),
    ask: () => health(page === 'home' ? { statusLead: 'Refreshing', statusStrong: '27 accounts' }
      : { shown: true, stale: true, updating: true, note: 'Updating · data from 1m ago' }),
    sign() {
      const { chart, selected } = last('set'), item = chart.items.find(({ id }) => id === selected);
      return readingText(item.text, item);
    },
    view: () => ({ angle: last('control')?.angle ?? 0, side: JSON.parse(plan().layout).config.eyeX }),
    renew({ more = 0, without = [] } = {}) {
      send(people.filter(({ provider }) => !without.includes(provider)).map(account => ({
        ...account, meters: account.meters.map(meter => ({ ...meter, used: meter.used + more })),
      })));
    },
    drawn: clock => answer({ audioClock: clock, playing: plan().live }),
    camera: () => sent.findLast(({ action }) => action === 'start' || action === 'stop').action,
    face: x => pose(true, x),
    lose: () => pose(false, 0),
    fail(error) {
      cancelAnimationFrame(seen);
      report({ error });
    },
  };
}

export function listen() {
  const said = [], dialog = document.querySelector('.hx[open]');
  new MutationObserver(changes => {
    for (const el of new Set(changes.map(({ target }) => target.nodeType === Node.TEXT_NODE ? target.parentElement : target))) {
      const region = el?.closest('[aria-live], [role=status]');
      if (region && el.textContent.trim() && !region.closest('[inert]') && shown(region)) said.push(el.textContent.trim());
    }
  }).observe(dialog, { subtree: true, childList: true, characterData: true });
  return said;
}

export function keyboard() {
  const el = document.activeElement;
  if (!document.querySelector('.hx[open]').contains(el) || !shown(el)) return 'nowhere';
  return el.dataset.ui || el.dataset.open || el.getAttribute('aria-label') || (el.querySelector('span') ?? el).textContent.trim();
}

const shown = el => {
  const { width, height } = el.getBoundingClientRect(), { visibility, display } = getComputedStyle(el);
  return width > 0 && height > 0 && visibility !== 'hidden' && display !== 'none';
};

const visible = color => !/^(transparent|rgba\(.*, 0\))$/.test(color);

function paints(el) {
  const style = getComputedStyle(el);
  return el.matches('input, svg') || visible(style.backgroundColor) || parseFloat(style.borderTopWidth) > 0 && visible(style.borderTopColor)
    || [...el.childNodes].some(({ nodeType, data }) => nodeType === Node.TEXT_NODE && data.trim());
}

function uncut(el) {
  let { left, right, top, bottom } = el.getBoundingClientRect();
  for (let at = el.parentElement; at; at = at.parentElement) if (getComputedStyle(at).overflowY !== 'visible') {
    const frame = at.getBoundingClientRect();
    [left, right, top, bottom] = [Math.max(left, frame.left), Math.min(right, frame.right), Math.max(top, frame.top), Math.min(bottom, frame.bottom)];
  }
  return { left, right, top, bottom };
}

export function painted() {
  return [...document.querySelectorAll('.hx[open] *')].filter(el => shown(el) && paints(el)).map(el => ({
    name: el.dataset.ui || el.getAttribute('class') || `${el.tagName.toLowerCase()} in ${el.parentElement.dataset.ui || el.parentElement.className}`, ...uncut(el),
  })).filter(({ left, right, top, bottom }) => left < right && top < bottom);
}

const brush = Object.assign(document.createElement('canvas'), { width: 1, height: 1 }).getContext('2d', { willReadFrequently: true });
function mixed(colors) {
  brush.clearRect(0, 0, 1, 1);
  for (const color of colors) {
    brush.fillStyle = color;
    brush.fillRect(0, 0, 1, 1);
  }
  const [r, g, b, alpha] = brush.getImageData(0, 0, 1, 1).data;
  const [red, green, blue] = [r, g, b].map(c => c / 255 <= 0.04045 ? c / 255 / 12.92 : ((c / 255 + 0.055) / 1.055) ** 2.4);
  return { alpha, light: 0.2126 * red + 0.7152 * green + 0.0722 * blue };
}

export function unreadable() {
  const dialog = document.querySelector('.hx[open]'), found = [], words = document.createTreeWalker(dialog, NodeFilter.SHOW_TEXT);
  while (words.nextNode()) {
    const el = words.currentNode.parentElement, text = words.currentNode.data.trim();
    if (!text || !shown(el) || el.closest('option, :disabled')) continue;
    const ground = [];
    for (let at = el; at && at !== dialog; at = at.parentElement) ground.unshift(getComputedStyle(at).backgroundColor);
    const behind = mixed(ground), ink = mixed([...ground, getComputedStyle(el).color]);
    if (behind.alpha < 255) continue;
    const contrast = (Math.max(ink.light, behind.light) + 0.05) / (Math.min(ink.light, behind.light) + 0.05);
    if (contrast < 4.5) found.push(`${dialog.dataset.sheet || 'awake'}: "${text.slice(0, 28)}" ${contrast.toFixed(1)}`);
  }
  return found;
}

export function dress(theme, style) {
  document.documentElement.dataset.theme = theme;
  const choice = document.querySelector(`.hx[open] [data-ui=style] [value=${style}]`);
  if (!choice.checked) choice.click();
}

export function faults(safe) {
  const dialog = document.querySelector('.hx[open]'), sheet = dialog.querySelector('.hx-sheet'), page = dialog.dataset.sheet, found = [];
  const [top, right, bottom, left] = safe;
  const named = el => `${page || 'awake'}: ${el.dataset.ui || el.dataset.open || el.className || el.tagName} "${el.textContent.trim().slice(0, 24)}"`;
  const report = (fault, el) => found.push(fault + ' ' + named(el));
  for (const el of page ? [sheet] : dialog.querySelectorAll('.hx-top button, .hx-dock')) {
    const box = el.getBoundingClientRect();
    if (box.left < left - 0.5 || box.top < top - 0.5 || box.right > innerWidth - right + 0.5 || box.bottom > innerHeight - bottom + 0.5) report('outside the safe area', el);
  }
  if (page && dialog.dataset.mode === 'duo' && sheet.getBoundingClientRect().top < dialog.querySelector('.hx-hinge').getBoundingClientRect().bottom) report('over the crease', sheet);
  const current = page && dialog.querySelector(`[data-page=${page}]`);
  if (current && page !== 'tuning' && current.scrollHeight - current.clientHeight > 1) report(`scrolls by ${current.scrollHeight - current.clientHeight} px`, current);
  const inside = page ? sheet : dialog.querySelector('.hx-ui');
  for (const el of inside.querySelectorAll('button, .hx-line, .hx-segments > *, summary')) if (shown(el)) {
    const { width, height } = el.getBoundingClientRect();
    if (Math.min(width, height) < 43.5) report('smaller than 44', el);
    if (el.tagName === 'BUTTON' && !(el.getAttribute('aria-label') || el.textContent.trim())) report('without a name', el);
    if (el.scrollWidth > el.clientWidth + 1) report('cut sideways', el);
  }
  for (const el of inside.querySelectorAll('.hx-segments span, .hx-tiles b')) if (shown(el) && !/\s/.test(el.textContent.trim()) && el.getClientRects().length > 1) report('word broken', el);
  const list = current && [...current.querySelectorAll('.hx-list')].find(shown);
  if (list) {
    const frame = list.getBoundingClientRect(), chosen = list.querySelector('[aria-current=true]')?.getBoundingClientRect(), rows = [...list.querySelectorAll('.hx-row')];
    if (!chosen || chosen.top < frame.top - 1 || chosen.bottom > frame.bottom + 1) report('opens away from the chosen row', list);
    for (const row of rows) {
      const value = row.querySelector('b').getBoundingClientRect();
      if (value.right > frame.right + 1 || row.querySelector('span').getBoundingClientRect().right > value.left + 1) report('value pushed out', row);
    }
    const stood = list.scrollTop;
    list.scrollTop = list.scrollHeight;
    if (rows.at(-1).getBoundingClientRect().bottom > frame.bottom + 1) report('last row out of reach', list);
    list.scrollTop = stood;
  }
  return found;
}
