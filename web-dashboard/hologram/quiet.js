const restTime = 4500;

export const controlsFade = () => window.aacNativeHinge?.assistive !== true;

export function quietControls({ dialog, ui }, allowed, restacked, signal) {
  const contacts = new Set();
  const interrupted = () => {};
  let timer, permitted = false, alone = false;

  function stack(sceneAlone) {
    if (alone === sceneAlone) return;
    alone = sceneAlone;
    if (alone) ui.notice.hidden = true;
    restacked();
  }

  function show(quiet) {
    if (quiet) ui.wake.hidden = false;
    else if (!contacts.size) ui.wake.hidden = true;
    dialog.dataset.quiet = String(quiet);
    if (!quiet) return stack(false);
    const fades = [...dialog.querySelectorAll('.hx-ui, .hx-grid')].flatMap(layer => layer.getAnimations());
    Promise.all(fades.map(fade => fade.finished)).then(() => stack(dialog.dataset.quiet === 'true'), interrupted);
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
    get alone() { return alone; },
    update,
    check() { if (allowed() !== permitted) update(); },
    release() { contacts.clear(); update(); },
  };
}
