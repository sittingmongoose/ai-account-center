import { openScene } from './menus.js';

export { bend, dress, painted, unreadable } from './menus.js';

const part = key => document.querySelector(`.hx[open] [data-ui=${key}]`);

export async function paintedShare(picture, area) {
  const image = await createImageBitmap(await (await fetch('data:image/png;base64,' + picture)).blob());
  const context = new OffscreenCanvas(image.width, image.height).getContext('2d'), scale = image.width / innerWidth;
  context.drawImage(image, 0, 0);
  const [left, top, right, bottom] = [Math.floor(Math.max(0, area.left)), Math.floor(Math.max(0, area.top)), Math.ceil(area.right), Math.ceil(area.bottom)].map(edge => edge * scale);
  const { data } = context.getImageData(left, top, right - left, bottom - top);
  let count = 0;
  for (let i = 3; i < data.length; i += 4) count += data[i] > 0;
  return count / (data.length / 4);
}

export function misplaced([top, right, bottom, left]) {
  const found = [], bar = part('depth');
  for (const el of [bar, ...bar.querySelectorAll('button, input, p')]) if (el.checkVisibility({ visibilityProperty: true })) {
    const box = el.getBoundingClientRect(), name = el.dataset.ui;
    if (box.left < left || box.top < top || box.right > innerWidth - right || box.bottom > innerHeight - bottom) found.push(name + ' leaves the safe area');
    if (el.tagName !== 'P' && Math.min(box.width, box.height) < 44) found.push(name + ' is smaller than 44');
    if (el.scrollWidth > el.clientWidth + 1) found.push(name + ' is cut');
    if (el.tagName === 'BUTTON' && !(el.getAttribute('aria-label') || el.textContent.trim())) found.push(name + ' has no name');
  }
  return found;
}

export async function openRings(options) {
  const scene = await openScene(options);
  part('settingsOpen').click();
  part('depthCheck').click();
  return { ...scene, layout: () => JSON.parse(scene.plan().layout).config };
}
