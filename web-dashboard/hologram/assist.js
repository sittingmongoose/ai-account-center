const takes = el => {
  el.focus({ preventScroll: true });
  return el === document.activeElement;
};

const gone = el => el.disabled || !el.getClientRects().length || getComputedStyle(el).visibility === 'hidden';

export function hold(el) {
  for (let near = el; near && near !== document.body; near = near.parentElement) {
    if (takes(near) || [...near.querySelectorAll('button, select, input')].some(takes)) return;
  }
}

export function keepKeyboard(dialog) {
  dialog.addEventListener('focusout', ({ target }) => queueMicrotask(() => {
    if (document.activeElement === document.body && gone(target)) hold(target.parentElement);
  }));
}

export function renew(box, entries, chosen) {
  const held = box.contains(document.activeElement) && document.activeElement;
  box.replaceChildren(...entries);
  if (!held) return;
  const named = name => entries.find(({ value }) => value === name);
  hold(box.contains(held) ? held : named(held.value) ?? named(chosen) ?? box);
}

export function write(el, text) {
  if (el.textContent !== text) el.textContent = text;
}
