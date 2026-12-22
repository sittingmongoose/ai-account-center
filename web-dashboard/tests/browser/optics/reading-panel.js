import { panel } from '../../../hologram/panel.js';

export async function readingPanel(kind,mode) {
  const { dialog, choose, ui, amount } = panel('analytics');
  Object.assign(dialog.dataset,{ kind,mode,motion:'settled',aligned:'true' });
  document.body.append(dialog);
  dialog.showModal();
  await document.fonts.load('700 24px "Instrument Sans"');
  await document.fonts.ready;
  choose(ui.item,'only',[['only','claude · claude-opus-4-7']]);
  choose(ui.exhibit,'chart',[['chart','Recent sessions']]);
  ui.count.textContent='1 / 14';
  ui.more.querySelector('span').textContent='24m ago · claude-opus-4-7 · 26,683,421 tokens';
  const dock=dialog.querySelector('.hx-dock');
  return text => {
    amount(text);
    const box=ui.value.getBoundingClientRect();
    const range=document.createRange();
    range.selectNodeContents(ui.value);
    const ink=range.getBoundingClientRect();
    return {
      text:ui.value.textContent, title:ui.value.title,
      cut:ink.right>box.right+1 || ink.bottom>box.bottom+1.5 || ui.value.scrollWidth>ui.value.clientWidth+1 || ui.value.scrollHeight>ui.value.clientHeight+2,
      size:parseFloat(getComputedStyle(ui.value).fontSize),
      picker:ui.item.closest('.hx-choice').getBoundingClientRect().width,
      dock:dock.getBoundingClientRect().height, width:box.width, ink:ink.width,
    };
  };
}
