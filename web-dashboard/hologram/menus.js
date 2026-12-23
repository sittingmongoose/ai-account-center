import { hold, write } from './assist.js';

const titles = {
  readings: 'Readings', charts: 'Charts', more: 'More', style: 'Style', detail: 'Details', filters: 'Filters',
  settings: 'Settings', audio: 'Sound', picture: 'Picture', tuning: 'Fine tuning',
};

export function createMenus({ dialog, ui, pages }, { title, changed, signal }) {
  let trail = [], opener;
  const heading = page => title(page) || titles[page] || '';

  function show() {
    const page = trail.at(-1);
    for (const [name, element] of Object.entries(pages)) element.hidden = name !== page;
    ui.back.hidden = trail.length < 2;
    ui.heading.textContent = heading(page);
    ui.sheet.hidden = ui.curtain.hidden = !page;
    ui.fresh.hidden = page !== 'readings';
    dialog.dataset.sheet = page ?? '';
    dialog.querySelector('.hx-ui').inert = !!page;
    changed(page);
    if (page) ui.heading.focus({ preventScroll: true });
  }

  function open(page) {
    if (!trail.length) opener = document.activeElement;
    trail.push(page);
    show();
  }

  function back() {
    trail.pop();
    show();
  }

  function close() {
    if (!trail.length) return;
    trail = [];
    show();
    hold(opener);
    opener = null;
  }

  dialog.addEventListener('click', ({ target }) => {
    const page = target.closest('[data-open]')?.dataset.open;
    if (page) open(page);
  }, { signal });
  const typed = keys => () => { dialog.dataset.keys = String(keys); };
  dialog.addEventListener('keydown', typed(true), { signal, capture: true });
  dialog.addEventListener('pointerdown', typed(false), { signal, capture: true });
  ui.back.onclick = back;
  ui.done.onclick = ui.curtain.onclick = close;
  return {
    open, back, close,
    get page() { return trail.at(-1); },
    refresh() { write(ui.heading, heading(trail.at(-1))); },
  };
}
