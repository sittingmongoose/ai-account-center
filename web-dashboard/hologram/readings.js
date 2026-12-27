import { write } from './assist.js';
import { aged, catalogue, followsFilters, historyId, inTurn, joinsHome } from './catalog.js';
import { pigment } from './layout.js';
import { compareWindows, acceptedShares, readingText } from './guides.js';
import { chartList, condition, inked, lettered, plate, readingList, readingTitle } from './listing.js';

const join = (...parts) => parts.filter(Boolean).join(' · ');
const decode = raw => raw ? JSON.parse(raw) : {};

function tintIndex(chart, item) {
  if (chart.id === 'daily') return item.row;
  if (chart.kind === 'heat') return 0;
  if (chart.kind === 'ribbon') return [...new Set(chart.items.map(i => i.series))].indexOf(item.series);
  return chart.items.indexOf(item);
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

export function createReadings(page, panel, { render, action, inspect, dark, prepare, signal }) {
  const { ui, choose, amount, word } = panel;
  const sources = Object.fromEntries((page === 'home' ? ['home', 'analytics'] : [page])
    .map(name => [name, { view: {}, latest: {}, kept: false }]));
  const usage = () => (chart?.page ?? page) === 'analytics';
  const filtered = () => usage() && (page === 'analytics' || followsFilters(chart));
  const joined = new Set();
  let exhibits = [], listed = [], chart, item, scope, opener;
  let pendingFocus, revision=0;
  const selected = new Map();
  const tint = i => pigment(i, tintIndex(chart, i), dark(), chart.kind);
  const lists = { charts: chartList(ui, turnTo), readings: readingList(ui, { tint, select }) };

  function status() {
    const analytics = usage();
    const { view, fresh, load, head } = sources[chart?.page ?? page];
    const title = head?.date || view.usage?.head?.date;
    const range = join(title, view.usage?.picker?.label);
    const state = load?.error || fresh?.note || (load?.loading && 'Updating') || head?.updateNote
      || (view.usage?.cached && 'Cached') || view.usage?.statusNote;
    const { statusLead: lead, statusStrong: age } = fresh ?? {};
    const trouble = analytics ? load?.error || (fresh?.stale || fresh?.failed) && (fresh.note || 'Not up to date')
      : load || lead && (lead === 'Updated' ? aged(age) : lead !== 'Refreshing') && join(lead, age);
    const overdue = chart?.items.filter(i => i !== item && i.overdue).length;
    write(ui.fresh, analytics ? join(filtered() && range, state) : load || join([lead, age].filter(Boolean).join(' '), fresh?.statusMore));
    ui.stale.textContent = trouble || (overdue ? overdue + (overdue === 1 ? ' reading is' : ' readings are') + ' not up to date' : '');
    ui.fresh.classList.toggle('hx-warn', Boolean(trouble));
  }

  function outdated(source) {
    const { fresh: { statusLead: lead, stale }, kept } = sources[source];
    if (source === 'analytics') return Boolean(stale);
    return lead === 'Refreshing' ? kept : lead === 'Offline';
  }

  function filters() {
    const { view } = sources.analytics;
    const state = view.state || {};
    choose(ui.range, state.range || '7d');
    choose(ui.provider, state.prov || 'all', (view.usage?.picker?.items || []).map(p => [p.value, p.label]));
    ui.provider.parentElement.hidden = !ui.provider.options.length;
    const id = chart?.id;
    ui.measure.parentElement.hidden = !['heat', 'donut', 'models'].includes(id);
    ui.measure.setAttribute('aria-label', id === 'models' ? 'Sort by' : 'Measure');
    if (id === 'models') word(ui.measure.parentElement, 'Sort by', 'Which models come first');
    else word(ui.measure.parentElement, 'Measure', 'What this chart counts');
    choose(ui.measure, id === 'models' ? state.cbmSort : state[id]);
    ui.split.hidden = ui.cache.hidden = id !== 'trend';
    ui.split.setAttribute('aria-pressed', String(!!state.split));
    ui.cache.setAttribute('aria-pressed', String(!!state.cache));
    const account = item?.accountId || historyAccount(chart, exhibits);
    const row = account && view.quota?.groups?.flatMap(g => g.rows ?? []).find(r => r.id === account);
    const focus = row && view.quota?.focus?.find(f => f.id === row.id);
    ui.focus.hidden = !row;
    if (row?.open) word(ui.focus, 'Close history', 'Back to all accounts');
    else word(ui.focus, 'Account history', 'Opens the past usage of this account');
    ui.compare.hidden = !focus?.comparable;
    if (focus?.compare) word(ui.compare, 'Stop comparing', 'Back to this account alone');
    else word(ui.compare, 'Compare', 'Adds the other accounts of this provider');
  }

  function refresh(reason, direction = 1) {
    if (item) selected.set(chart.sourceId || chart.id, item.id);
    ui.chartOpen.disabled = !exhibits.length;
    ui.before.disabled = ui.after.disabled = exhibits.length < 2;
    ui.chartName.textContent = chart?.label || '';
    ui.chartCount.textContent = exhibits.length > 1 ? exhibits.indexOf(chart) + 1 + ' of ' + exhibits.length : '';
    ui.readingOpen.hidden = !item;
    ui.replay.disabled = !item;
    ui.empty.hidden = Boolean(item);
    ui.empty.textContent = item ? '' : !sources[page].view.version ? 'Waiting for a reading' : 'No readings in this view';
    const { name, about } = plate(chart, item);
    ui.name.replaceChildren(...lettered(name));
    ui.fullLabel.textContent = readingTitle(chart, item);
    ui.origin.textContent = about;
    ui.state.textContent = condition(item);
    ui.state.dataset.state = item?.state ?? '';
    ui.dot.style.backgroundColor = item ? tint(item) : 'transparent';
    amount(item?.text || '');
    write(ui.spokenChart, chart?.label || '');
    write(ui.spokenReading, item ? readingTitle(chart, item) + ', ' + readingText(item.text, item) : '');
    ui.fullValue.textContent = item?.exact || item?.text || '';
    ui.fullNote.textContent = join(condition(item), chart?.unit === 'USD' ? 'Estimated cost' : chart?.unit === 'tokens' && 'Tokens', item?.note);
    ui.exhibitNote.textContent = chart?.note || '';
    ui.note.textContent = join(item?.brief ?? item?.note, item?.lapse);
    lists.charts.show(listed, chart);
    lists.readings.show(chart, item);
    ui.account.hidden = usage() || !item?.accountId;
    ui.filtersOpen.hidden = !filtered();
    if (usage()) filters();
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

  function turnTo(id) {
    pendingFocus = undefined;
    const next = exhibits.find(e => e.id === id);
    if (next && next !== chart) exhibit(next, 'exhibit', exhibits.indexOf(next) > exhibits.indexOf(chart) ? 1 : -1);
  }
  ui.before.onclick = () => travel(-1);
  ui.after.onclick = () => travel(1);
  const fullPage = () => inspect('inspect', chart?.page ?? page);
  ui.account.onclick = () => inspect('details', item.accountId);
  ui.inspect.onclick = fullPage;
  function changeFilter(key, value) {
    pendingFocus = undefined;
    filters();
    action('analytics-' + key, value);
  }
  ui.range.onchange = () => {
    if (ui.range.value === 'custom') {
      choose(ui.range, sources.analytics.view.state?.range || '7d');
      fullPage();
    } else changeFilter('range', ui.range.value);
  };
  ui.provider.onchange = () => changeFilter('provider', ui.provider.value);
  ui.measure.onchange = () => changeFilter(chart.id === 'models' ? 'cbm-sort' : chart.id, ui.measure.value);
  for (const toggle of ['split', 'cache']) {
    ui[toggle].onclick = () => action('analytics-' + toggle, String(!sources.analytics.view.state?.[toggle]));
  }
  for (const key of ['compare', 'focus']) {
    ui[key].onclick = () => {
      const account = item?.accountId || historyAccount(chart, exhibits);
      if (!account) return;
      const focus = sources.analytics.view.quota?.focus?.find(f => f.id === account);
      pendingFocus = key === 'focus' && focus ? undefined : {
        account, compare: key === 'compare' ? !focus?.compare : undefined,
      };
      action('analytics-' + key, account);
    };
  }
  function looks(source) {
    if (source.kind !== 'columns' || source.unit !== '%' || !source.items.length) return [source];
    const skyline = {
      ...source, kind: 'skyline', look: 'Skyline', sourceId: source.id, id: source.id + '-skyline', label: source.label + ' · Skyline',
      note: join('The lights reach the usage level. Red floors mark usage over the limit.', source.note),
    };
    const storm = { ...source, look: 'Storm' };
    return source.page === 'analytics' ? [storm, skyline] : [skyline, storm];
  }

  function joins(chart) {
    if (joinsHome(chart) && chart.items.length) joined.add(chart.id);
    return joined.has(chart.id);
  }

  function charts(source) {
    const { latest, kept } = sources[source];
    const found = catalogue(source, latest, kept);
    const shown = source === 'home' ? compareWindows(found) : source === page ? found : found.filter(joins);
    return shown.map(inked).flatMap(e => looks({
      ...e.id === 'donut' ? acceptedShares(e, latest.usage) : e, page: source,
    }));
  }

  function accept() {
    const version = ++revision;
    const next = Object.entries(sources).map(([name, { latest }]) => [name, latest]);
    const upcoming = Object.keys(sources).flatMap(charts);
    const { state, usage: used } = sources.analytics?.latest ?? {};
    const filter = JSON.stringify([state, used?.head?.custom && used.head.date]);
    const reason = !opener ? 'entry' : usage() && filter !== scope ? 'filter' : 'refresh';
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
      for (const [name, view] of next) sources[name].view = view;
      listed = upcoming;
      scope = filter;
      const accepted = pendingFocus && sources.analytics?.view.quota?.focus?.find(f => f.id === pendingFocus.account);
      const focus = accepted && (pendingFocus.compare == null || accepted.compare === pendingFocus.compare)
        && forAccount(listed, accepted.id);
      const retained = listed.find(e => e.id === chart?.id);
      const quota = account && usage() && (listed.find(e => e.id === 'quota' && e.items.some(i => i.accountId === account))
        || listed.find(e => e.id === 'info-quota'));
      const target = focus || (retained ?? forAccount(listed, history) ?? (quota || undefined)
        ?? listed.find(e => e.items.some(i => i.value > 0)) ?? listed.find(e => e.items.length) ?? listed[0]);
      if (usage() && target && account) {
        const matching = target.items.find(i => i.accountId === account);
        if (matching) selected.set(target.sourceId || target.id, matching.id);
      }
      if (target?.items.length) opener ??= target.id;
      exhibits = inTurn(listed, opener);
      if (focus) pendingFocus = undefined;
      exhibit(target, focus && reason === 'refresh' ? 'exhibit' : reason);
    }
  }
  return {
    select, step, travel, turnTo, refresh,
    reveal(page) { lists[page]?.open(); },
    neighbors() {
      const n = exhibits.length, i = exhibits.indexOf(chart);
      return i < 0 || n < 2 ? [] : [exhibits[(i+1)%n], exhibits[(i+n-1)%n]];
    },
    update(raw, source = page) {
      sources[source].latest = decode(raw);
      accept();
    },
    health(freshJson, loadJson, headJson, source = page) {
      const at = sources[source];
      at.fresh = decode(freshJson);
      at.load = source === 'analytics' ? decode(loadJson) : loadJson;
      at.head = decode(headJson);
      if (at.load?.error) pendingFocus = undefined;
      status();
      if (outdated(source) === at.kept) return;
      at.kept = !at.kept;
      if (exhibits.length) accept();
    },
  };
}
