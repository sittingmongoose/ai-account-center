const restTime = 4500;

export function quietControls({ dialog, ui }, allowed, signal) {
  const contacts = new Set();
  let timer, permitted = false;

  function show(quiet) {
    if (quiet) ui.wake.hidden = false;
    else if (!contacts.size) ui.wake.hidden = true;
    dialog.dataset.quiet = String(quiet);
  }

  function update() {
    clearTimeout(timer);
    if (signal.aborted) return;
    show(false);
    permitted = allowed();
    if (permitted && !contacts.size && !dialog.querySelector('select:focus')) timer = setTimeout(show, restTime, true);
  }

  function on(types, act) {
    for (const type of types) dialog.addEventListener(type, act, { capture: true, passive: true, signal });
  }
  on(['pointerdown'], e => { contacts.add(e.pointerId); update(); });
  on(['pointerup', 'pointercancel'], e => { if (contacts.delete(e.pointerId)) update(); });
  on(['pointermove'], e => { if (e.pointerType === 'mouse') update(); });
  on(['keydown', 'wheel', 'focusin', 'focusout'], update);
  ui.wake.addEventListener('touchend', e => e.preventDefault(), { passive: false, signal });
  signal.addEventListener('abort', () => clearTimeout(timer), { once: true });
  return {
    update,
    check() { if (allowed() !== permitted) update(); },
    release() { contacts.clear(); update(); },
  };
}
