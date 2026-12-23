import { lettered } from '../../../hologram/listing.js';
import { panel } from '../../../hologram/panel.js';

const edge = 1;
const outside = (ink, frame) => ink.left < frame.left - edge || ink.right > frame.right + edge || ink.top < frame.top - edge || ink.bottom > frame.bottom + edge;
const meets = (a, b) => a.left < b.right - edge && a.right > b.left + edge && a.top < b.bottom - edge && a.bottom > b.top + edge;

function lettering(el) {
  const range = document.createRange();
  range.selectNodeContents(el);
  const { fontSize, lineHeight } = getComputedStyle(el), leading = Math.max(0, range.getClientRects()[0].height - parseFloat(lineHeight)) / 2;
  const { left, right, top, bottom, width } = range.getBoundingClientRect();
  return { left, right, top: top + leading, bottom: bottom - leading, width, size: parseFloat(fontSize) };
}

function brokenWords(el) {
  const range = document.createRange();
  return [...el.childNodes].filter(node => node.data).flatMap(text => [...text.data.matchAll(/[^\s-]+/g)].filter(({ 0: word, index }) => {
    range.setStart(text, index);
    range.setEnd(text, index + word.length);
    return range.getClientRects().length > 1;
  }).map(([word]) => word));
}

function lines(el) {
  const range = document.createRange();
  range.selectNodeContents(el);
  return new Set([...range.getClientRects()].filter(({ width }) => width > 0).map(({ top }) => Math.round(top))).size;
}

export async function readingPanel(kind, mode, name) {
  const { dialog, ui, amount, offer } = panel('analytics');
  offer(true);
  Object.assign(dialog.dataset, { kind, mode, motion: 'settled', aligned: 'true' });
  document.body.append(dialog);
  dialog.showModal();
  await document.fonts.load('700 24px "Instrument Sans"');
  await document.fonts.ready;
  ui.chartName.textContent = 'Recent sessions';
  ui.chartCount.textContent = '1 of 14';
  ui.name.replaceChildren(...lettered(name));
  ui.origin.textContent = '24m ago';
  const dock = dialog.querySelector('.hx-dock');
  return text => {
    amount(text);
    const ink = lettering(ui.value);
    const clips = [];
    for (let el = ui.value; el !== dialog; el = el.parentElement) if (el === dock || getComputedStyle(el).overflow !== 'visible') clips.push(el.getBoundingClientRect());
    const near = [lettering(ui.name), lettering(ui.origin), ui.readingOpen.querySelector('svg').getBoundingClientRect()];
    return {
      text: ui.value.textContent, title: ui.value.title,
      cut: ui.value.scrollWidth > ui.value.clientWidth + edge || clips.some(frame => outside(ink, frame)) || near.some(box => meets(ink, box)),
      size: ink.size, ink: ink.width, broken: brokenWords(ui.name), nameLines: lines(ui.name), dock: dock.getBoundingClientRect().height,
    };
  };
}
