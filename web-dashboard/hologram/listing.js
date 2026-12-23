import { renew } from './assist.js';
import { hourInterval, hourRange, readingState, weekdays } from './guides.js';
import { inkCount } from './layout.js';

const join = (...parts) => parts.filter(Boolean).join(' · ');
const without = (text, lead) => text.startsWith(lead + ' · ') ? text.slice(lead.length + 3) : text;

const beyond = { projected: 'Projected', over: 'Over limit' };

export const condition = item => item ? join(item.lapse ?? readingState(item), beyond[item.state]) : '';

export function readingTitle(chart, item) {
  if (!item) return chart?.label || '';
  if (chart.kind === 'heat') return hourInterval(item);
  if (chart.id === 'donut') return join(item.label, item.share);
  return chart.id === 'daily' || chart.kind === 'ribbon' ? join(item.series, item.label) : item.label;
}

function ruled(chart) {
  const { items, kind, label } = chart;
  const every = pick => items.every(item => pick(item) != null && pick(item) !== '');
  const kinds = pick => new Set(items.map(pick)).size;
  if (kind === 'heat') return {
    facet: true, head: i => weekdays[i.row], name: hourRange, match: i => i.col, sort: (a, b) => a.row - b.row || a.col - b.col,
  };
  if (every(i => i.series) && every(i => i.at)) return {
    facet: true, head: i => i.series, name: i => i.label, match: i => i.at, sort: (a, b) => b.at - a.at,
  };
  if (every(i => i.provider && i.series)) {
    const titled = i => label.includes(i.series);
    if (items.some(titled)) return { head: i => i.provider, name: i => i.owner, detail: i => !titled(i) && i.series };
    if (kinds(i => i.provider) > 1) {
      return { head: i => join(i.provider, i.owner !== i.provider && i.owner), name: i => i.series, jump: i => i.provider };
    }
    if (kinds(i => i.series) > 1) return { facet: true, head: i => i.series, name: i => i.owner, match: i => i.owner };
  }
  const lead = item => item.label.split(' · ')[0];
  if (items.length > 3 && kinds(lead) > 1 && kinds(lead) < items.length && items.every(i => i.label !== lead(i))) {
    return { head: lead, name: i => without(i.label, lead(i)) };
  }
  return { head: () => '', name: i => i.label };
}

export function plate(chart, item) {
  const { owner, provider, series, accountId } = item ?? {};
  if (owner && provider) return { name: owner, about: join(provider !== owner && provider, series) };
  const name = readingTitle(chart, item);
  const lead = accountId && name.includes(' · ') && name.split(' · ')[0];
  return lead ? { name: without(name, lead), about: lead } : { name, about: '' };
}

export function listing(chart) {
  if (!chart?.items.length) return { groups: [], facet: false, places: [] };
  const { facet = false, head, name, detail, match, sort, jump = head } = ruled(chart);
  const groups = new Map();
  for (const item of sort ? [...chart.items].sort(sort) : chart.items) {
    const key = head(item);
    if (!groups.has(key)) groups.set(key, { title: key, rows: [] });
    groups.get(key).rows.push({ item, name: name(item) || item.label, detail: join(detail?.(item), item.share && item.text, condition(item)) });
  }
  const list = [...groups.values()];
  for (const group of list) group.place = jump(group.rows[0].item);
  const places = [...new Set(list.map(group => group.place))];
  const long = !facet && places.length > 2 && chart.items.length > 10;
  return { facet: facet && list.length > 1, groups: list, match, places: long ? places : [] };
}

export function inked(chart) {
  if (['heat', 'ribbon'].includes(chart.kind) || chart.id === 'daily') return chart;
  const { facet, groups } = listing(chart);
  const listed = groups.map(group => group.rows.map(row => row.item));
  const orders = [chart.items, ...facet ? listed : [listed.flat()]].map(order => [order, new Map(order.map((item, at) => [item, at]))]);
  const inks = new Map();
  chart.items.forEach((item, index) => {
    const nearest = new Array(inkCount).fill(inkCount);
    for (const [order, places] of orders) {
      const at = places.get(item);
      if (at == null) continue;
      for (let step = inkCount - 1; step > 0; step--) {
        for (const other of [order[at - step], order[at + step]]) {
          if (inks.has(other)) nearest[inks.get(other)] = Math.min(nearest[inks.get(other)], step);
        }
      }
    }
    let ink = index % inkCount;
    for (let turn = 1; turn < inkCount; turn++) {
      const next = (index + turn) % inkCount;
      if (nearest[next] > nearest[ink]) ink = next;
    }
    inks.set(item, ink);
  });
  return { ...chart, items: chart.items.map(item => ({ ...item, ink: inks.get(item) })) };
}

export function counterpart({ groups, match }, group, item) {
  const rows = groups.find(g => g.title === group)?.rows ?? [];
  return (rows.find(row => item && match(row.item) === match(item)) ?? rows[0])?.item;
}

function element(tag, text, className) {
  const el = document.createElement(tag);
  if (text != null) el.textContent = text;
  if (className) el.className = className;
  return el;
}

export const lettered = name => name.split(/(?=@)/).flatMap((part, i) => i ? [element('wbr'), part] : [part]);

function row(id, name, detail, value, pick) {
  const button = element('button', null, 'hx-row');
  button.value = id;
  const label = element('span');
  label.append(...lettered(name));
  if (detail) label.append(element('small', detail));
  button.append(element('i'), label, element('b', value));
  button.onclick = pick;
  return button;
}

function choices(box, options, chosen, pick) {
  if (box.children.length !== options.length || options.some((option, i) => box.children[i].value !== option)) {
    renew(box, options.map(option => {
      const button = element('button', option);
      button.value = option;
      return button;
    }), chosen);
  }
  options.forEach((_, i) => { box.children[i].onclick = () => pick(i); });
  mark(box, option => option === chosen);
}

function mark(box, chosen) {
  for (const button of box.children) {
    const here = String(chosen(button.textContent));
    if (button.getAttribute('aria-pressed') === here) continue;
    button.setAttribute('aria-pressed', here);
    if (here === 'true') centre(button);
  }
}

function centre(child) {
  const box = child.parentElement;
  box.scrollTop = child.offsetTop - (box.clientHeight - child.offsetHeight) / 2;
  box.scrollLeft = child.offsetLeft - (box.clientWidth - child.offsetWidth) / 2;
}

export function chartList({ chartList: box, looks, look }, select) {
  let shown, sources = [], current, buttons;
  const looksOf = source => sources.find(entry => entry.source === source);
  function show(exhibits, chart) {
    current = chart;
    sources = [];
    for (const e of exhibits) {
      const source = e.sourceId || e.id;
      if (looksOf(source)) looksOf(source).scenes.push(e);
      else sources.push({ source, scenes: [e] });
    }
    const key = JSON.stringify(sources.map(({ scenes }) => scenes.map(e => [e.id, e.label, e.items.length])));
    if (key !== shown) {
      shown = key;
      const worded = ({ scenes }) => scenes[0].kind === 'deck';
      const split = sources.some(worded) && !sources.every(worded);
      buttons = new Map();
      renew(box, [['Charts', sources.filter(s => !worded(s))], ['Other numbers', sources.filter(worded)]].flatMap(([title, list]) => [
        ...split && list.length ? [element('h3', title)] : [],
        ...list.map(({ source, scenes }) => {
          const count = scenes[0].items.length;
          const button = row(source, scenes.find(e => !e.sourceId)?.label ?? scenes[0].label, '', count + (count === 1 ? ' reading' : ' readings'), () => {
            const { scenes: now } = looksOf(source);
            select((now.find(e => e === current) ?? now.find(e => e.kind === current?.kind) ?? now[0]).id);
          });
          buttons.set(source, button);
          return button;
        }),
      ]), chart?.sourceId || chart?.id);
    }
    for (const { source, scenes } of sources) buttons.get(source).setAttribute('aria-current', String(scenes.includes(chart)));
    const { scenes = [] } = looksOf(chart?.sourceId || chart?.id) ?? {};
    looks.hidden = scenes.length < 2;
    choices(look, scenes.map(e => e.look), chart?.look, i => select(scenes[i].id));
  }
  return {
    show,
    open() {
      const button = buttons.get(current?.sourceId || current?.id);
      if (button) centre(button);
    },
  };
}

export function readingList({ list, facets, about }, { tint, select }) {
  let shown, listed, rows = new Map(), heads = [], places = [], current, rested = 0;
  const settle = top => {
    list.scrollTop = top;
    rested = list.scrollTop;
  };
  const begin = ({ title }) => title.nextElementSibling.offsetTop - title.offsetHeight;
  const goTo = (head, top = begin(head)) => {
    settle(top);
    mark(facets, place => place === head.place);
  };
  list.onscroll = () => {
    if (!places.length || list.scrollTop === rested) return;
    const passed = heads.findLast(({ title }) => title.offsetTop <= list.scrollTop + 1) ?? heads[0];
    mark(facets, place => place === passed.place);
  };

  function show(chart, item) {
    const model = listing(chart);
    const { facet, groups } = model;
    const chosen = groups.find(group => group.rows.some(entry => entry.item === item)) ?? groups[0];
    places = model.places;
    facets.hidden = !facet && !places.length;
    facets.setAttribute('aria-label', facet ? 'Show' : 'Go to');
    if (facet) {
      choices(facets, groups.map(group => group.title), chosen.title, i => select(counterpart(model, groups[i].title, item).id));
    } else {
      choices(facets, places, facets.querySelector('[aria-pressed=true]')?.textContent, i => goTo(heads.find(({ place }) => place === places[i])));
    }
    const visible = facet ? [chosen] : groups;
    const key = JSON.stringify([chart?.id, visible.map(group => [group.title, group.rows.map(({ item: i, name, detail }) => [i.id, name, detail, i.text, i.share, i.state, tint(i)])])]);
    const renewed = key !== shown, turned = chart?.id !== listed, top = list.scrollTop;
    listed = chart?.id;
    if (renewed) {
      shown = key;
      rows = new Map();
      heads = [];
      renew(list, visible.flatMap(group => {
        const head = !facet && groups.length > 1 && group.title && { title: element('h3', group.title), place: group.place };
        if (head) heads.push(head);
        return [...head ? [head.title] : [], ...group.rows.flatMap(({ item: i, name, detail }) => {
          const button = row(i.id, name, detail, i.share || i.text, () => select(i.id));
          button.dataset.state = i.state ?? 'measured';
          button.style.setProperty('--mark', tint(i));
          rows.set(i.id, { button, head });
          return i === item ? [button, about] : [button];
        })];
      }), item?.id);
    }
    for (const [id, { button }] of rows) button.setAttribute('aria-current', String(id === item?.id));
    current = rows.get(item?.id);
    if (!current) return;
    const { button } = current;
    const stood = button.offsetTop, resting = list.scrollTop === rested;
    if (button.nextElementSibling !== about) button.after(about);
    if (turned) return open();
    list.scrollTop = renewed ? top : list.scrollTop + button.offsetTop - stood;
    if (resting) rested = list.scrollTop;
  }

  function open() {
    const chip = facets.querySelector('[aria-pressed=true]');
    if (chip) centre(chip);
    if (!current) return;
    const { button, head } = current;
    const end = about.offsetTop + about.offsetHeight;
    const middle = button.offsetTop - (list.clientHeight - button.offsetHeight) / 2;
    if (!head) settle(end > list.clientHeight ? middle : 0);
    else goTo(head, end - begin(head) > list.clientHeight ? middle : begin(head));
  }
  return { show, open };
}
