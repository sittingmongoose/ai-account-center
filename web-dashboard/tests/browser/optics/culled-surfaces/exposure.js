export function changed(a, b, offset) {
  return a[offset] !== b[offset] || a[offset + 1] !== b[offset + 1] || a[offset + 2] !== b[offset + 2] || a[offset + 3] !== b[offset + 3];
}

export function exposure({ before, after, closed, open, uncut }) {
  const mask = new Uint8Array(before.width * before.height), spots = [];
  let exposed = 0, authoredCutout = 0;
  for (let i = 0; i < before.bits.length; i += 4) {
    const newlyCovered = changed(closed.bits, open.bits, i);
    if (!newlyCovered || !changed(before.bits, after.bits, i)) continue;
    if (uncut && !changed(uncut.bits, open.bits, i)) {
      authoredCutout++;
      continue;
    }
    exposed++;
    mask[i / 4] = 255;
    if (spots.length < 4) spots.push([i / 4 % before.width, Math.floor(i / 4 / before.width)]);
  }
  return { exposed, authoredCutout, spots, mask };
}
