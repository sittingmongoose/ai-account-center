import { MathUtils, Vector3 } from 'three';
import { fade, lingers, onGlass, sincePicture, tall } from './frame-flight.js';
import { half, heightOf, highestBy, rooftops, size } from './rooftops.js';

const { SQRT2, abs, ceil, floor, hypot, max, min } = Math;
const dry = .12, edge = .6, pace = .3, hurry = 3, rush = 400, slack = .25;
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

function openWater(kit, level, widest) {
  const { phase } = kit, { movers = [] } = phase, roofs = phase.rooftops ??= rooftops(kit);
  const far = shoreDistance(roofs.within(0), level, movers.flatMap(({ berth = [] }) => berth));
  const lanes = movers.flatMap(({ lane }) => lane ?? []), afloat = movers.filter(({ tops }) => tops), taken = [];
  const spot = new Vector3();
  let count = 0;
  roofs.prepare(widest);
  function take(x, z, radius) {
    const disc = taken[count++] ??= new Vector3();
    disc.set(x, radius, z);
  }
  function room(x, z) {
    let least = heightOf(far, x, z) - edge;
    for (let i = 0; i < count; i++) least = min(least, hypot(x - taken[i].x, z - taken[i].z) - taken[i].y);
    return least;
  }
  function fits(x, z, reach) {
    if (heightOf(far, x, z) - edge < reach) return false;
    for (let i = 0; i < count; i++) if (hypot(x - taken[i].x, z - taken[i].z) - taken[i].y < reach) return false;
    return true;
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
        if (away >= best || !fits(spot.x, spot.z, reach)) return;
        const cost = away + dearer * climb(spot);
        if (cost >= best) return;
        best = cost;
        place.copy(spot);
      }
      const least = dearer * climb(to);
      attempt(0, 0);
      for (let ring = 1; ring < size && ring + least < best; ring++) for (let k = -ring; k <= ring; k++) {
        attempt(k, -ring);
        attempt(k, ring);
        if (abs(k) === ring) continue;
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
  const trails = ['x', 'y', 'z'].map(axis => ({ axis, left: 0, rate: 0, aim: NaN, speed: NaN })), lately = sincePicture(kit.phase);
  let foot = 0, share = 0, open = false, falling = false, gate = 0, lift = 1, size, water, glass;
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
    prepare({ across }) { water = openWater(kit, level, load(across).wide); },
    settle(frame, seconds, part, reached) {
      glass = frame;
      const { passed, going } = lately(seconds), late = part > turn;
      const [from, to] = low[+late].map(at => seconds + max(0, at - part) * span);
      size = load(glass.across);
      side.copy(glass.seen(1, 0, 0, now)).sub(glass.seen(0, 0, 0, was)).setY(0).normalize();
      water.expect(from, to);
      onGlass(glass, path, top, summit);
      onGlass(glass, path, foot, usual);
      if (going) along(reached, was);
      const apart = spot => hypot(spot.x - usual.x, spot.z - usual.z) / glass.across;
      const astray = share > 0 && apart(chosen) > moved && (share > .5 && apart(place) > strayed || water.room(place.x, place.z) < size.reach - slack);
      if (going && late === falling && !astray) water.follow(place, usual, size.reach, (kit.phase.held ? rush : hurry) * passed);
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
        const step = change - MathUtils.clamp(change, -swift * passed, swift * passed), gone = (aim - trail.aim) / glass.across + step;
        trail.left += step;
        trail.aim = aim;
        if (passed === 0) {
          trail.left -= gone || 0;
          continue;
        }
        const speed = gone / passed, kick = speed - trail.speed || 0;
        trail.rate -= kick - MathUtils.clamp(kick, -sudden * passed, sudden * passed);
        trail.speed = speed;
        fade(trail, passed, gently);
      }
      kit.phase.unsettled ||= trails.some(lingers);
    },
  };
}

const beat = .025, fine = .025, coarse = .05, around = .15, farthest = 1.2, briskly = 1300, inland = .95, clearOfFrame = .3, tallest = 1.4, drifted = .05, still = 1e-3;

function nearestFirst() {
  const cells = [];
  for (const [step, from, to] of [[fine, 0, around], [coarse, around, farthest]]) for (let side = -to; side <= to; side += step) for (let near = -to; near <= to; near += step) {
    const away = hypot(side, near);
    if (away >= from && away < to) cells.push({ side, near, away });
  }
  return cells.sort((a, b) => a.away - b.away);
}

export function leapingPath(kit, courses, { level = 0, span, size: scale, gap, bodies, pace, pose, sink, early, preferred, low: [from, to] }) {
  const spot = new Vector3(), shift = new Vector3(), crest = new Vector3(), aside = new Vector3(), before = new Vector3(), surveyed = new Vector3(), was = new Vector3(), now = new Vector3();
  const trails = ['x', 'y', 'z'].map(axis => ({ axis, left: 0, rate: 0 })), cells = nearestFirst();
  const flights = courses.map((path, course) => ({ path, moments: Array.from({ length: ceil((to - from) / beat) + 1 }, (_, i) => {
    const at = min(to, from + i * beat), turned = pose(at, course);
    return { at, reached: pace(at), height: 0, near: [], count: 0, balls: bodies.flat().map(([x, y, z, radius]) => ({ offset: new Vector3(x, y, z).applyQuaternion(turned).multiplyScalar(scale), girth: radius * scale, x: 0, y: 0, z: 0 })) };
  }) }));
  const trial = { u: 0, v: 0, lift: 1, course: 0 }, lately = sincePicture(kit.phase);
  let water, glass, last, begun, high, since, others, ahead, next, step, lift = 1, course = 0, open = false;
  function onWay(reached, out, { path } = flights[course]) {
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
  function enter(tried) {
    const { moments } = flights[trial.course = tried];
    onWay(.5, crest, flights[tried]);
    ahead = moments.filter(({ at }) => at > since);
    for (const moment of ahead) moment.count = -1;
    step = 0;
  }
  function begin(started, first, [tried, ...rest]) {
    aside.set(1, 0, 0).applyQuaternion(glass.upright);
    high = glass.cast(onWay(.5, spot, flights[0])).y;
    since = started;
    others = rest;
    enter(tried);
    next = ahead.length ? first : Infinity;
  }
  function turnOver() {
    if (next !== cells.length || !others.length) return false;
    enter(others.shift());
    next = 0;
    return true;
  }
  function survey(moment) {
    const { at, reached, near, balls } = moment, { x: middle, y, z: deep } = onWay(reached, spot, flights[trial.course]), { across } = glass, u = across * aside.x, v = across * aside.z, when = begun + at * span;
    let wide = 0;
    moment.height = y;
    moment.count = 0;
    for (const ball of balls) {
      const { offset, girth } = ball;
      ball.x = middle + offset.x * u - offset.z * v;
      ball.y = offset.y * across;
      ball.z = deep + offset.x * v + offset.z * u;
      wide = max(wide, hypot(offset.x, offset.z) + girth + gap);
    }
    wide = (wide + farthest) * across;
    water.sail(when, when, (x, z, radius, top) => {
      if (hypot(x - middle, z - deep) < wide + radius) near[moment.count++] = { x, z, radius, top };
    });
  }
  function blocked({ height, near, count, balls }, { u, v, lift }) {
    const base = height > 0 ? lift * height : height;
    for (const { x, y: up, z, girth } of balls) {
      const radius = (girth + gap) * glass.across, y = base + up, foot = y - radius, p = x + u, q = z + v;
      if (y + radius <= level) continue;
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
  function aim() {
    if (next < 0) {
      trial.u = shift.x;
      trial.v = shift.z;
    } else {
      const { side, near } = cells[next];
      trial.u = (side * aside.x - near * aside.z) * glass.across;
      trial.v = (side * aside.z + near * aside.x) * glass.across;
    }
    trial.lift = min(tallest, liftAt(trial.u, trial.v));
  }
  function take(reached) {
    along(reached, was);
    shift.set(trial.u, 0, trial.v);
    lift = trial.lift;
    course = trial.course;
    along(reached, now);
    for (const trail of trails) trail.left += was[trail.axis] - now[trail.axis];
    next = Infinity;
    open = true;
  }
  function look(checks, reached) {
    for (; checks > 0 && (next < cells.length || turnOver()); checks--) {
      if (step === 0) aim();
      const moment = ahead[step];
      if (moment.count < 0) {
        survey(moment);
        checks -= 2;
      }
      if (blocked(moment, trial)) {
        if (step) ahead.unshift(...ahead.splice(step, 1));
        step = 0;
        next++;
      } else if (++step === ahead.length) take(reached);
    }
  }
  return {
    closed: courses[0].closed,
    along, early,
    get open() { return open; },
    get course() { return course; },
    prepare({ across }) { water = openWater(kit, level, across * max(...flights[0].moments[0].balls.map(({ girth }) => girth + gap))); },
    settle(frame, seconds, part, reached) {
      glass = frame;
      const { passed, going: continued } = lately(seconds), going = continued && part >= last, under = part < from;
      last = part;
      onWay(.5, spot, flights[0]);
      const moving = spot.distanceTo(before) / glass.across > still, astray = spot.distanceTo(surveyed) / glass.across > (moving ? drifted : still);
      before.copy(spot);
      begun = seconds - part * span;
      if (!going) {
        shift.set(0, 0, 0);
        open = false;
      }
      if (!going || astray) {
        surveyed.copy(spot);
        begin(going ? part - beat : 0, open ? -1 : 0, open ? [course] : [preferred(), 1 - preferred()]);
      }
      look(going ? briskly * passed : part < 0 ? 1 : Infinity, reached);
      if (under && next === cells.length && !others.length) open = false;
      for (const trail of trails) {
        if (!going || under) trail.left = trail.rate = 0;
        else fade(trail, passed, gently);
      }
      kit.phase.unsettled ||= next < cells.length || next === cells.length && others.length > 0 || trails.some(lingers);
    },
  };
}
