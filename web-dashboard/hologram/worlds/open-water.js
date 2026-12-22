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

function inRings(goesOn, attempt) {
  for (let ring = 0; goesOn(ring); ring++) for (let k = -ring; k <= ring; k++) {
    attempt(k, -ring);
    attempt(k, ring);
    attempt(-ring, k);
    attempt(ring, k);
  }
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
  function sail(from, to, visit) {
    for (const lane of lanes) lane(from, to, visit);
  }
  return {
    follow, highestWay, room, sail,
    shore: (x, z) => heightOf(far, x, z) - edge,
    highest: (x, z, radius) => highestBy(roofs.within(ceil(radius)), x, z),
    expect(from, to) {
      count = 0;
      sail(from, to, take);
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
      inRings(ring => ring < size && ring + least < best, attempt);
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

const beat = .025, coarse = 2, farthest = 1.2, inland = .95, clearOfFrame = .3, tallest = 1.4, drifted = .05, still = 1e-3;

export function leapingPath(kit, path, { level = 0, span, size: scale, gap, bodies, pace, pose, sink, low: [from, to] }) {
  const spot = new Vector3(), turned = new Vector3(), found = new Vector3(), shift = new Vector3(), crest = new Vector3(), before = new Vector3(), surveyed = new Vector3(), was = new Vector3(), now = new Vector3();
  const trails = ['x', 'y', 'z'].map(axis => ({ axis, left: 0, rate: 0 }));
  const moments = Array.from({ length: ceil((to - from) / beat) + 1 }, (_, i) => {
    const at = min(to, from + i * beat), pitch = pose(at);
    return { at, reached: pace(at), height: 0, near: [], count: 0, balls: bodies.flat().map(([x, y, z, radius]) => ({ offset: new Vector3(x, y, z).applyEuler(pitch).multiplyScalar(scale), reach: radius * scale + gap, x: 0, y: 0, z: 0, radius: 0 })) };
  });
  let water, glass, then, last, high, lift = 1, open = false;
  function onWay(reached, out) {
    onGlass(glass, path, MathUtils.clamp(reached, 0, 1), out);
    if (reached > .5 && out.y < level) out.y = level + sink * (out.y - level);
    return out;
  }
  function along(reached, out) {
    onWay(reached, out).add(shift);
    out.y *= out.y > 0 ? lift : 1;
    for (const { axis, left } of trails) out[axis] += left;
    return out;
  }
  function liftAt(u, v) {
    const seen = up => glass.cast(spot.set(crest.x + u, up * crest.y, crest.z + v)).y, now = seen(1);
    return now >= high ? 1 : 1 + .1 * (high - now) / (seen(1.1) - now);
  }
  function survey(moment, when) {
    const { reached, near, balls } = moment;
    const wanted = farthest * glass.across;
    let wide = 0, count = 0;
    moment.height = onWay(reached, spot).y;
    for (const ball of balls) {
      turned.copy(ball.offset).multiplyScalar(glass.across).applyQuaternion(glass.upright);
      ball.x = spot.x + turned.x;
      ball.y = turned.y;
      ball.z = spot.z + turned.z;
      ball.radius = ball.reach * glass.across;
      wide = max(wide, wanted + hypot(turned.x, turned.z) + ball.radius);
    }
    water.sail(when, when, (x, z, radius, top) => {
      if (hypot(x - spot.x, z - spot.z) < wide + radius) near[count++] = { x, z, radius, top };
    });
    moment.count = count;
  }
  function blocked({ height, near, count, balls }, u, v, lift) {
    const base = height > 0 ? lift * height : height;
    for (const { x, y: up, z, radius } of balls) if (base + up + radius > level) {
      const p = x + u, q = z + v, y = base + up, foot = y - radius;
      const girth = radius / glass.across - gap;
      glass.cast(spot.set(p, y, q));
      if (max(abs(spot.x), spot.y) + girth > 1 && spot.z - girth < clearOfFrame) return true;
      if (foot < level) {
        glass.cast(spot.set(p, level, q));
        if (abs(spot.x) > inland || spot.y < -inland) return true;
      }
      if (water.shore(p, q) < radius && water.highest(p, q, radius) > foot) return true;
      for (let i = 0; i < count; i++) if (near[i].top > foot && hypot(p - near[i].x, q - near[i].z) < near[i].radius + radius) return true;
    }
    return false;
  }
  function choose(part, seconds, since) {
    const ahead = moments.filter(({ at }) => at > since), most = farthest * glass.across;
    let best = Infinity, tightest = 0;
    if (!ahead.length) return open;
    function free(u, v) {
      const lift = liftAt(u, v);
      if (lift > tallest || blocked(ahead[tightest], u, v, lift)) return false;
      const k = ahead.findIndex(moment => blocked(moment, u, v, lift));
      if (k >= 0) tightest = k;
      return k < 0;
    }
    high = glass.cast(spot.copy(onWay(.5, crest))).y;
    for (const moment of ahead) survey(moment, seconds + (moment.at - part) * span);
    if (open && free(shift.x, shift.z)) return true;
    inRings(ring => coarse * ring < min(best, most), (i, k) => {
      const u = coarse * i, v = coarse * k, away = hypot(u, v);
      if (away >= best || away > most || !free(u, v)) return;
      best = away;
      found.set(u, 0, v);
    });
    if (best === Infinity) return false;
    shift.copy(found);
    return true;
  }
  return {
    closed: path.closed,
    along,
    get open() { return open; },
    prepare() { water = openWater(kit, level); },
    settle(frame, seconds, part, reached) {
      glass = frame;
      const passed = seconds - then, going = passed >= 0 && passed < together && part >= last, under = part < from;
      then = seconds;
      last = part;
      onGlass(glass, path, .5, spot);
      const moving = spot.distanceTo(before) / glass.across > still, astray = spot.distanceTo(surveyed) / glass.across > (moving ? drifted : still);
      before.copy(spot);
      if (!going) {
        shift.set(0, 0, 0);
        open = false;
      }
      if (!going || astray) {
        surveyed.copy(spot);
        along(reached, was);
        const clear = choose(part, seconds, going ? part - beat : 0);
        lift = liftAt(shift.x, shift.z);
        along(reached, now);
        for (const trail of trails) trail.left += was[trail.axis] - now[trail.axis];
        if (!going || under) open = clear;
      }
      for (const trail of trails) {
        if (!going || under) trail.left = trail.rate = 0;
        else fade(trail, passed, gently);
      }
    },
  };
}
