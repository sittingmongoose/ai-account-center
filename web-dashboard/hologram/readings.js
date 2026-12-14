import { catalogue, historyId } from './catalog.js';
import { pigment } from './layout.js';
import { hourInterval, compareWindows, acceptedShares } from './guides.js';

const join = (...parts) => parts.filter(Boolean).join(' · ');
const decode = raw => raw ? JSON.parse(raw) : {};
const caption = {
  measured: '', partial: 'Partial', projected: 'Projected', cached: 'Cached',
  over: 'Over limit', unavailable: 'Unavailable',
};

export function readingTitle(chart, item) {
  if (!item) return chart?.label || '';
  if (chart.kind === 'heat') return hourInterval(item);
  if (chart.id === 'donut') return join(item.label,item.share);
  return chart.id === 'daily' || chart.kind === 'ribbon' ? join(item.series, item.label) : item.label;
}

function tintIndex(chart, item, index) {
  if (chart.id === 'daily') return item.row;
  if (chart.kind === 'heat') return 0;
  if (chart.kind === 'ribbon') return [...new Set(chart.items.map(i => i.series))].indexOf(item.series);
  return index;
}

export function heatPeak(chart) {
  if (chart?.kind !== 'heat') return;
  return chart.items.reduce((best, item) => Number.isFinite(item.value) && item.state !== 'unavailable'
    && (!best || best.value < item.value) ? item : best, undefined);
}

export function chooseItem(chart, id) {
  return chart?.items.find(item => id && item.id === id)
    ?? heatPeak(chart)
    ?? chart?.items.find(item => item.value > 0)
    ?? chart?.items.find(item => item.state !== 'unavailable')
    ?? chart?.items[0];
}

function historyAccount(chart, exhibits) {
  if (chart?.id.startsWith('info-focus-')) return chart.id.slice('info-focus-'.length);
  if (!chart?.id.startsWith('focus-')) return;
  return exhibits.find(e => e.id === 'quota')?.items.find(i =>
    chart.id.replace(/-\d+$/, '-0') === historyId(i))?.accountId;
}

function forAccount(exhibits, account) {
  if (!account) return;
  const meter = exhibits.find(e => e.id === 'quota')?.items.find(i => i.accountId === account);
  const id = meter ? historyId(meter) : 'info-focus-' + account;
  return exhibits.find(e => e.id === id && e.items.length);
}

export function createReadings(page, panel, { render, action, inspect, detail, dark, prepare, signal }) {
  const { ui, choose } = panel;
  const analytics = page === 'analytics';
  let exhibits = [], view = {}, chart, item, fresh, load, head, scope;
  let pendingFocus, revision=0;
  const selected = new Map();
  let first = true;

  function status() {
    const title = head?.date || view.usage?.head?.date;
    const range = join(title, view.usage?.picker?.label);
    const state = load?.error || fresh?.note || (load?.loading && 'Updating') || head?.updateNote
      || (view.usage?.cached && 'Cached') || view.usage?.statusNote;
    ui.fresh.textContent = analytics ? join(range, state) : load || join(fresh?.statusLead, fresh?.statusStrong, fresh?.statusMore);
    ui.fresh.classList.toggle('hx-warn', Boolean(analytics ? load?.error || fresh?.stale || fresh?.failed : load));
  }

  function filters() {
    const state = view.state || {};
    choose(ui.range, state.range || '7d');
    choose(ui.provider, state.prov || 'all', (view.usage?.picker?.items || []).map(p => [p.value, p.label]));
    ui.provider.parentElement.hidden = !ui.provider.options.length;
    const id = chart?.id;
    ui.measure.parentElement.hidden = !['heat', 'donut', 'models'].includes(id);
    ui.measure.setAttribute('aria-label',id === 'models' ? 'Sort by' : 'Chart measure');
    if (ui.measure.parentElement.dataset) ui.measure.parentElement.dataset.sort = String(id === 'models');
    choose(ui.measure, id === 'models' ? state.cbmSort : state[id]);
    ui.split.hidden = ui.cache.hidden = id !== 'trend';
    ui.split.setAttribute('aria-pressed', String(!!state.split));
    ui.cache.setAttribute('aria-pressed', String(!!state.cache));
    const account = item?.accountId || historyAccount(chart, exhibits);
    const row = account && view.quota?.groups?.flatMap(g => g.rows ?? []).find(r => r.id === account);
    const focus = row && view.quota?.focus?.find(f => f.id === row.id);
    ui.focus.hidden = !row;
    ui.focus.textContent = row?.open ? 'Close history' : 'Focus account';
    ui.compare.hidden = !focus?.comparable;
    ui.compare.textContent = focus?.compare ? 'Stop comparison' : 'Compare';
  }

  function refresh(reason, direction = 1) {
    if (item) selected.set(chart.sourceId || chart.id, item.id);
    const items = chart?.items || [];
    const index = items.indexOf(item);
    ui.exhibit.disabled = !exhibits.length;
    ui.before.disabled = ui.after.disabled = exhibits.length < 2;
    ui.position.hidden = exhibits.length < 2;
    const position = Math.max(0, exhibits.indexOf(chart));
    ui.position.style.setProperty('--charts', Math.max(1, exhibits.length));
    ui.position.style.setProperty('--current', position);
    ui.exhibit.setAttribute('aria-label', exhibits.length ? 'Chart ' + (position + 1) + ' of ' + exhibits.length : 'Exhibit');
    ui.item.disabled = !items.length;
    ui.prev.disabled = ui.next.disabled = items.length < 2;
    ui.replay.disabled = !item;
    ui.empty.hidden = Boolean(item);
    ui.empty.textContent = item ? '' : !view.version ? 'Waiting for a reading' : 'No readings in this view';
    ui.count.textContent = item ? (index + 1) + ' / ' + items.length : '';
    ui.state.textContent = join(item?.cached && 'Cached', caption[item?.state], chart?.unit === 'USD' ? 'Estimated cost' : chart?.unit === 'tokens' && 'Tokens');
    ui.dot.style.backgroundColor = item ? pigment(item, tintIndex(chart, item, index), dark(), chart.kind) : 'transparent';
    ui.value.textContent = item?.text || '';
    ui.value.title = item?.text || '';
    choose(ui.exhibit, chart?.id, exhibits.map(e => [e.id, e.label]));
    choose(ui.item, item?.id, items.map(i => [i.id, readingTitle(chart, i)]));
    ui.fullLabel.textContent = readingTitle(chart, item);
    ui.fullValue.textContent = item?.exact || item?.text || '';
    ui.fullNote.textContent = join(ui.state.textContent, item?.note);
    ui.exhibitNote.textContent = chart?.note || '';
    ui.more.querySelector('span').textContent = item?.note || chart?.note || (analytics ? 'Reading details & filters' : 'Reading details');
    ui.account.hidden = analytics || !item?.accountId;
    if (analytics) filters();
    status();
    render(item ? chart : null, item?.id, reason, direction);
  }

  function exhibit(next, reason, direction) {
    chart = next;
    item = chooseItem(chart, selected.get(chart?.sourceId || chart?.id));
    refresh(reason, direction);
  }

  function select(id, direction = 1) {
    const chosen = chart?.items.find(i => i.id === id);
    if (!chosen || item === chosen) return;
    item = chosen;
    refresh('selection', direction);
  }

  function step(dir) {
    if (!item) return;
    const items = chart.items;
    select(items[(items.indexOf(item) + items.length + dir) % items.length].id, dir);
  }

  function travel(dir) {
    if (exhibits.length < 2) return;
    pendingFocus = undefined;
    const index = (exhibits.indexOf(chart) + dir + exhibits.length) % exhibits.length;
    exhibit(exhibits[index], 'exhibit', dir);
  }
  ui.before.onclick = () => travel(-1);
  ui.after.onclick = () => travel(1);
  ui.exhibit.onchange = () => {
    pendingFocus = undefined;
    const next = exhibits.find(e => e.id === ui.exhibit.value);
    if (next !== chart) exhibit(next, 'exhibit', exhibits.indexOf(next) > exhibits.indexOf(chart) ? 1 : -1);
  };
  ui.item.onchange = () => select(ui.item.value);
  ui.prev.onclick = () => step(-1);
  ui.next.onclick = () => step(1);
  ui.more.onclick = detail;
  ui.account.onclick = () => inspect(item?.accountId);
  ui.fullPage.onclick = () => inspect();
  ui.inspect.onclick = analytics ? detail : () => inspect();
  function changeFilter(key, value) {
    pendingFocus = undefined;
    filters();
    action('analytics-' + key, value);
  }
  ui.range.onchange = () => {
    if (ui.range.value === 'custom') {
      choose(ui.range, view.state?.range || '7d');
      inspect();
    } else changeFilter('range', ui.range.value);
  };
  ui.provider.onchange = () => changeFilter('provider', ui.provider.value);
  ui.measure.onchange = () => changeFilter(chart.id === 'models' ? 'cbm-sort' : chart.id, ui.measure.value);
  for (const toggle of ['split', 'cache']) {
    ui[toggle].onclick = () => action('analytics-' + toggle, String(!view.state?.[toggle]));
  }
  for (const key of ['compare', 'focus']) {
    ui[key].onclick = () => {
      const account = item?.accountId || historyAccount(chart, exhibits);
      if (!account) return;
      const focus = view.quota?.focus?.find(f => f.id === account);
      pendingFocus = key === 'focus' && focus ? undefined : {
        account, compare: key === 'compare' ? !focus?.compare : undefined,
      };
      action('analytics-' + key, account);
    };
  }
  return {
    select, step, travel, refresh,
    neighbors() {
      const n = exhibits.length, i = exhibits.indexOf(chart);
      return i < 0 || n < 2 ? [] : [exhibits[(i+1)%n], exhibits[(i+n-1)%n]];
    },
    update(raw) {
      const version = ++revision;
      const next = decode(raw);
      const originals = catalogue(page, next);
      const upcoming = (analytics ? originals : compareWindows(originals)).flatMap(source => {
        if (source.id === 'donut') return [acceptedShares(source,next.usage)];
        if (source.kind !== 'columns' || source.unit !== '%' || !source.items.length) return [source];
        const skyline = {
          ...source, kind: 'skyline', sourceId: source.id, id: source.id + '-skyline', label: source.label + ' · Skyline',
          note: join('The lights reach the usage level. Red floors mark usage over the limit.', source.note),
        };
        return analytics ? [source, skyline] : [skyline, source];
      });
      const filter = JSON.stringify([next.state, next.usage?.head?.custom && next.usage.head.date]);
      const reason = first ? 'entry' : filter !== scope ? 'filter' : 'refresh';
      if (prepare && reason === 'refresh' && !pendingFocus && item) {
        const candidate = upcoming.find(e => e.id === chart.id && e.kind === chart.kind);
        if (candidate?.items.some(i => i.id === item.id)) {
          const ready = prepare(candidate, item.id);
          if (ready) {
            ready.then(apply, apply);
            return;
          }
        }
      }
      apply();
      function apply() {
        if (version !== revision || signal?.aborted) return;
        const history = historyAccount(chart, exhibits);
        const account = history || item?.accountId;
        view = next;
        exhibits = upcoming;
        scope = filter;
        const accepted = pendingFocus && view.quota?.focus?.find(f => f.id === pendingFocus.account);
        const focus = accepted && (pendingFocus.compare == null || accepted.compare === pendingFocus.compare)
          && forAccount(exhibits, accepted.id);
        const retained = exhibits.find(e => e.id === chart?.id);
        const quota = account && analytics && (exhibits.find(e => e.id === 'quota' && e.items.some(i => i.accountId === account))
          || exhibits.find(e => e.id === 'info-quota'));
        const target = focus || (retained ?? forAccount(exhibits, history) ?? (quota || undefined)
          ?? exhibits.find(e => e.items.some(i => i.value > 0)) ?? exhibits.find(e => e.items.length) ?? exhibits[0]);
        if (analytics && target && account) {
          const matching = target.items.find(i => i.accountId === account);
          if (matching) selected.set(target.sourceId || target.id, matching.id);
        }
        if (target?.items.length) first = false;
        if (focus) pendingFocus = undefined;
        exhibit(target, focus && reason === 'refresh' ? 'exhibit' : reason);
      }
    },
    health(freshJson, loadJson, headJson) {
      fresh = decode(freshJson);
      load = analytics ? decode(loadJson) : loadJson;
      head = decode(headJson);
      if (load?.error) pendingFocus = undefined;
      status();
    },
  };
}
