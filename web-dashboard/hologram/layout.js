const bright = ['#469aff', '#29dfc2', '#a194ff', '#ffae62', '#fa739b', '#66ddfa', '#c0e080', '#d88aff'];
const deep = ['#2865ed', '#03a692', '#8058e9', '#ee8e2c', '#e7477e', '#179fd6', '#71ac31', '#ae43cb'];

const glacier = ['#ffd678', '#40f5cf', '#ee91ff', '#a3e7ff', '#e6fa91', '#ff9eb9'];

export function pigment(item, index, dark, kind) {
  if (item.state === 'unavailable') return dark ? '#697d8e' : '#8092a5';
  if (item.state === 'over') return dark ? '#fb6a7b' : '#df365a';
  if (item.color && /^#[0-9a-f]{6}$/i.test(item.color)) return item.color;
  if (kind === 'ribbon') return glacier[index % glacier.length];
  const inks = dark ? bright : deep;
  return inks[index % inks.length];
}

export function layoutBounds(canvas, controlsFade = false) {
  const { width, height, top: y } = canvas.getBoundingClientRect();
  if (width < 1 || height < 1) {
    return null;
  }
  if (controlsFade) return { width, height };
  const dialog = canvas.parentElement;
  const after = name => (dialog.querySelector(name)?.getBoundingClientRect().bottom ?? y) - y;
  const panoramic = dialog.dataset.kind==='heat' && width>=790 && height>480;
  const top = Math.max(0, after(panoramic ? '.hx-top' : '.hx-title'), after('[data-ui="notice"]'), after('[data-ui="audioStatus"]'));
  const bottom=Math.min(height,...[...dialog.querySelectorAll('.hx-week, .hx-keys, .hx-heat, .hx-dock')]
    .map(node=>node.getBoundingClientRect()).filter(rect=>rect.height>0).map(rect=>rect.top-y));
  return { width, height, top, bottom };
}
