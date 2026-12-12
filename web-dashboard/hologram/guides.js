import { pigment } from './layout.js';

const days = ['Monday','Tuesday','Wednesday','Thursday','Friday','Saturday','Sunday'];
const windows = [
  ['five', '5-hour usage', new Set(['five','5h','five_hour','cli-gemini-5h','cli-3p-5h'])],
  ['weekly', 'Weekly usage', new Set(['weekly','seven_day','cli-gemini-weekly','cli-3p-weekly'])],
];

export function hourInterval(item) {
  const hour = item.col;
  if (!days[item.row] || !Number.isInteger(hour) || hour < 0 || hour > 23) return item.label;
  const period = h => h % 24 < 12 ? 'AM' : 'PM';
  const boundary = period(hour) === period(hour+1) ? '' : ' '+period(hour);
  return days[item.row] + 's, ' + (hour%12 || 12) + boundary + '–' + ((hour+1)%12 || 12) + ' ' + period(hour+1);
}

export function compareWindows(sources) {
  const comparisons = [];
  for (const [key, label, allowed] of windows) {
    const byProvider = new Map();
    for (const source of sources) {
      if (source.kind !== 'columns') continue;
      for (const item of source.items) {
        if (!item.provider || !allowed.has(item.windowKey)) continue;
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

export function legend(ui, select) {
  let previous = null;
  return (chart, selected, dark) => {
    const visible = chart?.id === 'donut';
    ui.keyBar.hidden = ui.keyList.hidden = !visible;
    if (!visible) {
      previous = null;
      return;
    }
    let active;
    if (previous !== chart) {
      previous = chart;
      ui.keyBar.replaceChildren();
      ui.keyList.replaceChildren();
      for (const [index,item] of chart.items.entries()) {
        const color = pigment(item,index,dark);
        for (const box of [ui.keyBar,ui.keyList]) {
          const option = document.createElement('button');
          const label = document.createElement('span');
          label.textContent = item.label;
          const amount = document.createElement('b');
          amount.textContent = item.share || item.text;
          const exact = document.createElement('small');
          exact.textContent = box === ui.keyList ? item.exact || item.text : item.text;
          option.append(label,amount,exact);
          option.style.setProperty('--sector',color);
          option.id = (box === ui.keyList ? 'hx-key-' : 'hx-tab-')+index;
          option.title = [item.label,item.share,item.exact || item.text].filter(Boolean).join(' · ');
          option.setAttribute('aria-label',option.title);
          option.onclick = () => select(item.id);
          box.append(option);
        }
      }
    }
    for (const [index,item] of chart.items.entries()) {
      for (const box of [ui.keyBar,ui.keyList]) {
        const option = box.children[index];
        option.setAttribute('aria-pressed',String(item.id === selected));
        if (box === ui.keyBar && item.id === selected) active = option;
      }
    }
    if (active) {
      const row = ui.keyBar.getBoundingClientRect();
      const card = active.getBoundingClientRect();
      if (card.left < row.left || card.right > row.right) ui.keyBar.scrollLeft += card.left - row.left - (row.width-card.width)/2;
    }
  };
}
