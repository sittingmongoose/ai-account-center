export function steelParts(geometry) {
  const { position, surface } = geometry.attributes;
  const root = Array.from({ length: position.count }, (_, i) => i);
  const find = i => { while (root[i] !== i) i = root[i] = root[root[i]]; return i; };
  const join = (i, j) => { const a = find(i), b = find(j); if (a !== b) root[Math.max(a, b)] = Math.min(a, b); };
  const index = geometry.index.array;
  for (let t = 0; t < index.length; t += 3) for (const k of [1, 2]) join(index[t], index[t+k]);
  const corners = new Map();
  for (let i = 0; i < position.count; i++) {
    const key = [position.getX(i), position.getY(i), position.getZ(i), surface.getX(i)].map(v => Math.round(v*1e5)).join();
    if (corners.has(key)) join(corners.get(key), i); else corners.set(key, i);
  }
  const parts = new Map();
  for (let i = 0; i < position.count; i++) {
    const r = find(i);
    if (!parts.has(r)) parts.set(r, { surface: surface.getX(i), count: 0, x: [Infinity, -Infinity], y: [Infinity, -Infinity], z: [Infinity, -Infinity] });
    const part = parts.get(r);
    if (part.surface !== surface.getX(i)) throw new Error('a connected part mixes surfaces');
    part.count++;
    for (const [k, v] of [['x', position.getX(i)], ['y', position.getY(i)], ['z', position.getZ(i)]]) {
      part[k][0] = Math.min(part[k][0], v);
      part[k][1] = Math.max(part[k][1], v);
    }
  }
  return [...parts.values()];
}

export const overlap = (a, b, gap = 0) => ['x', 'y', 'z'].every(k => a[k][0] < b[k][1]+gap && b[k][0] < a[k][1]+gap);

export const shifted = (part, dx) => ({ ...part, x: [part.x[0]+dx, part.x[1]+dx] });

export const contact = 1e-4;

export function lampChain(parts) {
  const lamps = parts.filter(p => p.surface === 5);
  if (lamps.length !== 1) throw new Error(`expected one lamp head, found ${lamps.length}`);
  const deck = parts.filter(p => p.surface === 2 && p.x[1]-p.x[0] > 10);
  const chain = [lamps[0]], seen = new Set(chain);
  for (let grounded = false; !grounded;) {
    const tip = chain.at(-1);
    grounded = deck.some(d => overlap(tip, d, contact));
    if (grounded) break;
    const next = parts.filter(p => p.surface === 2 && !seen.has(p) && overlap(tip, p, contact));
    if (next.length !== 1) throw new Error(`lamp support chain breaks after ${chain.length} parts (${next.length} candidates)`);
    seen.add(next[0]);
    chain.push(next[0]);
  }
  return { lamp: lamps[0], chain, deck };
}
