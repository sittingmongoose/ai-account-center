import { MathUtils, Vector3 } from 'three';
import { fade, onGlass, tall, together } from './frame-flight.js';
import { half, heightOf, highestBy, rooftops, size } from './rooftops.js';

const { SQRT2, abs, ceil, floor, hypot, max, min } = Math;
const dry = .12, edge = .6, pace = .3, hurry = 3, slack = .25;
const surface = .2, aside = .45, crested = .99, highest = .94, swift = .15, sudden = 40, gently = 8, dearer = 4, strayed = .3, moved = .15;

function shoreDistance(high, level, berths) {
  const far = Float32Array.from(high, top => top > level + dry ? 0 : size);
  for (const [x, z, radius] of berths) {
    const u = x + half, v = z + half;
    for (let j = floor(v - radius); j <= v + radius; j++) for (let i = floor(u - radius); i <= u + radius; i++) {
      if (i >= 0 && j >= 0 && i < size && j < size && hypot(i + .5 - u, j + .5 - v) < radius) far[j * size + i] = 0;
    }
  }
  function sweep(from, to, by) {
    for (let o = from; o !== to; o += by) far[o] = min(far[o], far[o - by] + 1, far[o - by * size] + 1, far[o - by * (size + 1)] + SQRT2, far[o - by * (size - 1)] + SQRT2);
  }
  sweep(size + 1, size * size, 1);
  sweep(size * (size - 1) - 2, -1, -1);
  return far;
}

function openWater(kit, level) {
  const { phase } = kit, { movers = [] } = phase, roofs = phase.rooftops ??= rooftops(kit);
  const far = shoreDistance(roofs.within(0), level, movers.flatMap(({ berth = [] }) => berth));
  const lanes = movers.flatMap(({ lane }) => lane ?? []), afloat = movers.filter(({ tops }) => tops), taken = [];
  const spot = new Vector3();
  let count = 0;
  function take(x, z, radius) {
    const disc = taken[count++] ??= new Vector3();
    disc.set(x, radius, z);
  }
  function room(x, z) {
    let least = heightOf(far, x, z) - edge;
    for (let i = 0; i < count; i++) least = min(least, hypot(x - taken[i].x, z - taken[i].z) - taken[i].y);
    return least;
  }
  function follow(place, wanted, reach, far) {
    for (let left = far; left > 0; left -= pace) {
      const { x, z } = place, u = wanted.x - x, v = wanted.z - z, share = min(1, min(pace, left) / (hypot(u, v) || 1));
      place.x += share * u;
      place.z += share * v;
      for (let i = 0; i < 4; i++) {
        const lack = reach - room(place.x, place.z);
        if (lack <= 0) break;
        const p = room(place.x + pace, place.z) - room(place.x - pace, place.z), q = room(place.x, place.z + pace) - room(place.x, place.z - pace), out = min(lack, pace) / (hypot(p, q) || 1);
        place.x += out * p;
        place.z += out * q;
      }
      if (room(place.x, place.z) < min(reach - slack, room(x, z))) return place.set(x, place.y, z);
    }
    return place;
  }
  const boats = afloat.map(({ node, tops }) => ({ node, tops: tops.map(([along, radius, height]) => ({ along, radius, height, x: 0, z: 0 })), reach: max(...tops.map(([along, radius]) => abs(along) + radius)) }));
  function highestWay(from, to, side, { long, wide }) {
    const u = to.x - from.x, v = to.z - from.z, far = hypot(u, v), steps = ceil(far) || 1, high = roofs.within(ceil(wide)), near = [];
    for (const { node: { visible, position: { x, z }, matrix: { elements } }, tops, reach } of boats) if (visible && hypot(from.x + u / 2 - x, from.z + v / 2 - z) < far / 2 + long + wide + reach) for (const top of tops) {
      const turned = top.along / hypot(elements[0], elements[2]);
      top.x = x + turned * elements[0];
      top.z = z + turned * elements[2];
      near.push(top);
    }
    let highest = -Infinity;
    for (let i = 0; i <= steps; i++) for (let k = -1; k <= 1; k++) {
      const x = from.x + i / steps * u + k * long * side.x, z = from.z + i / steps * v + k * long * side.z;
      highest = max(highest, highestBy(high, x, z));
      for (const top of near) if (top.height > highest && hypot(x - top.x, z - top.z) < top.radius + wide) highest = top.height;
    }
    return highest;
  }
  return {
    follow, highestWay, room,
    expect(from, to) {
      count = 0;
      for (const lane of lanes) lane(from, to, take);
    },
    nearest(place, wanted, to, reach, climb) {
      let best = Infinity;
      function attempt(u, v) {
        const away = hypot(u, v);
        spot.set(wanted.x + u, level, wanted.z + v);
        if (away >= best || room(spot.x, spot.z) < reach) return;
        const cost = away + dearer * climb(spot);
        if (cost >= best) return;
        best = cost;
        place.copy(spot);
      }
      const least = dearer * climb(to);
      for (let ring = 0; ring < size && ring + least < best; ring++) for (let k = -ring; k <= ring; k++) {
        attempt(k, -ring);
        attempt(k, ring);
        attempt(-ring, k);
        attempt(ring, k);
      }
      if (best < Infinity) follow(place, wanted, reach, SQRT2);
      return best < Infinity;
    },
  };
}

export function surfacingPath(kit, path, { level = 0, span, low, load, top = .5 }) {
  const usual = new Vector3(), place = new Vector3(), summit = new Vector3(), side = new Vector3(), chosen = new Vector3(), was = new Vector3(), now = new Vector3(), turn = (low[0][1] + low[1][0]) / 2;
  const trails = ['x', 'y', 'z'].map(axis => ({ axis, left: 0, rate: 0, aim: NaN, speed: NaN }));
  let foot = 0, share = 0, open = false, falling = false, gate = 0, lift = 1, size, water, glass, then;
  while (path.getPointAt(foot, usual).y < surface * tall) foot += top / 256;
  const wayFrom = spot => water.highestWay(spot, summit, side, size) + size.hang, climb = spot => max(0, wayFrom(spot) - highest * summit.y);
  function along(part, out) {
    onGlass(glass, path, MathUtils.clamp(part, 0, 1), out);
    out.y *= out.y > 0 ? lift : 1;
    share = MathUtils.smoothstep(out.y, max(aside * summit.y, gate), crested * summit.y * lift);
    out.x = MathUtils.lerp(place.x, out.x, share);
    out.z = MathUtils.lerp(place.z, out.z, share);
    for (const { axis, left } of trails) out[axis] += left * glass.across;
    return out;
  }
  return {
    closed: path.closed,
    along,
    get open() { return open; },
    prepare() { water = openWater(kit, level); },
    settle(frame, seconds, part, reached) {
      glass = frame;
      const passed = seconds - then, going = passed >= 0 && passed < together, late = part > turn;
      const [from, to] = low[+late].map(at => seconds + max(0, at - part) * span);
      then = seconds;
      size = load(glass.across);
      side.copy(glass.seen(1, 0, 0, now)).sub(glass.seen(0, 0, 0, was)).setY(0).normalize();
      water.expect(from, to);
      onGlass(glass, path, top, summit);
      onGlass(glass, path, foot, usual);
      if (going) along(reached, was);
      const apart = spot => hypot(spot.x - usual.x, spot.z - usual.z) / glass.across;
      const astray = share > 0 && apart(chosen) > moved && (share > .5 && apart(place) > strayed || water.room(place.x, place.z) < size.reach - slack);
      if (going && late === falling && !astray) water.follow(place, usual, size.reach, hurry * passed);
      else {
        open = water.nearest(place, usual, summit, size.reach, climb);
        chosen.copy(usual);
      }
      falling = late;
      gate = wayFrom(place);
      lift = 1 + max(0, gate - highest * summit.y) / (highest * summit.y);
      if (going) along(reached, now);
      for (const trail of trails) {
        if (!going) {
          Object.assign(trail, { left: 0, rate: 0, aim: NaN, speed: NaN });
          continue;
        }
        const { axis, left } = trail, change = (was[axis] - now[axis]) / glass.across, aim = now[axis] - left * glass.across;
        const step = change - MathUtils.clamp(change, -swift * passed, swift * passed), speed = ((aim - trail.aim) / glass.across + step) / passed, kick = speed - trail.speed || 0;
        trail.left += step;
        trail.rate -= kick - MathUtils.clamp(kick, -sudden * passed, sudden * passed);
        trail.speed = speed;
        trail.aim = aim;
        fade(trail, passed, gently);
      }
    },
  };
}
