import { Box3, CatmullRomCurve3, MathUtils, Matrix4, Object3D, Quaternion, Vector3, Vector4 } from 'three';
import { defaultEye, displayWindow } from '../eye.js';
import { marginInset, windowOpening } from '../projection.js';
import { discOf, heightOf, highestBy, highestUnder, rooftops } from './rooftops.js';

const { PI, abs, atan2, ceil, cos, exp, floor, max, min, sin } = Math;
export const stride = .12;
const sideways = new Vector3(1, 0, 0), upward = new Vector3(0, 1, 0);
export const tall = .64;
const bend = .012;
export const past = (over, soft = bend) => over <= -soft ? 0 : over >= soft ? over : (over + soft) ** 2 / (4 * soft);

function halfBorder(config) {
  return displayWindow(config) ? config.widthMm / 4 - windowOpening(config).halfWidth / 2 : marginInset / 2 * config.widthMm;
}

function neutralSeat({ config }, { camera, seat }, out) {
  if (seat) return out.copy(seat);
  return out.copy(config.seat ?? defaultEye()).applyAxisAngle(sideways, MathUtils.degToRad(config.angle - 90)).applyQuaternion(camera.quaternion);
}

export function shineOnFrame(phase, ...lamps) {
  phase.lamps = [...phase.lamps ?? [], ...lamps];
}

export function glassFrame({ phase, root }) {
  const frame = new Matrix4(), inward = new Matrix4(), centre = new Vector3(), extent = new Vector3();
  const seated = new Vector3(), normal = new Vector3(), upright = new Quaternion(), untouched = new Quaternion(), turned = new Quaternion();
  const middle = new Vector3(), rise = new Vector3(), aside = new Vector3(), spot = new Vector3(), mast = new Vector3(), blade = new Vector3(), end = new Vector3(), reach = new Box3();
  const last = { frame: new Matrix4(), seated: new Vector3(NaN) };
  let across = 0, range = 0, wingspan = 0, span = 0, edge = 0, side = 0, version = 0;
  const nearness = point => (range - centre.subVectors(seated, point).dot(normal)) / range;
  function cast(point) {
    const near = nearness(point);
    point.addScaledVector(seated, -near).divideScalar(1 - near).sub(middle);
    return point.set(point.dot(aside) / across, point.dot(rise) / span, near * range / across);
  }
  const seen = (side, height, lead, out) => out.set(side, height, 0).applyMatrix4(frame).lerp(seated, lead * across / range);
  return {
    upright, untouched, cast,
    get across() { return across; },
    get rim() { return 2 - edge; },
    get wingspan() { return wingspan; },
    get reach() { return range / across; },
    get version() { return version; },
    settle() {
      const pass = phase.passes?.[0];
      if (!pass?.halfWidthMm) return false;
      const { camera: { quaternion }, halfWidthMm, nearMm, farMm, seat, seatDepth, unitsPerMm, growth = 1 } = pass;
      const border = halfBorder(phase.config);
      extent.set(halfWidthMm - border, (farMm - nearMm) / 2 - border, 1).multiplyScalar(unitsPerMm);
      centre.set(0, (nearMm + farMm) / 2 * unitsPerMm, seat ? -seatDepth : 0).applyQuaternion(quaternion);
      if (seat) centre.add(seat);
      inward.copy(root.matrixWorld).invert();
      frame.compose(centre, quaternion, extent).premultiply(inward);
      neutralSeat(phase, pass, seated).applyMatrix4(inward);
      if (!frame.equals(last.frame) || !seated.equals(last.seated)) version++;
      last.frame.copy(frame);
      last.seated.copy(seated);
      across = aside.setFromMatrixColumn(frame, 0).length();
      aside.divideScalar(across);
      span = rise.setFromMatrixColumn(frame, 1).length();
      rise.divideScalar(span);
      edge = 1 + border * unitsPerMm / extent.y;
      side = 1 + border * unitsPerMm / extent.x;
      wingspan = across * growth;
      normal.setFromMatrixColumn(frame, 2).normalize();
      range = centre.copy(middle.setFromMatrixPosition(frame)).sub(seated).negate().dot(normal);
      upright.setFromAxisAngle(upward, 2 * atan2(quaternion.y, quaternion.w)).premultiply(root.getWorldQuaternion(turned).invert());
      untouched.setFromAxisAngle(upward, phase.swing ?? 0).multiply(upright);
      return true;
    },
    opening(out) {
      const { halfWidthMm, nearMm, farMm } = phase.passes[0], border = 2 * halfBorder(phase.config);
      return out.set(1 - border / halfWidthMm, 1 - 2 * border / (farMm - nearMm));
    },
    seen,
    lead(point) {
      return nearness(point) * range / across;
    },
    toward(point, out) {
      return out.subVectors(seated, point).normalize();
    },
    keepInside(place, pose, size, { ends, rotor }, soft) {
      const { x, y } = place;
      seen(x, y, place.z, spot);
      reach.makeEmpty();
      for (const at of ends) reach.expandByPoint(cast(end.set(...at).multiplyScalar(size).applyQuaternion(pose).add(spot)));
      mast.copy(upward).applyQuaternion(pose);
      for (const way of [aside, rise]) {
        blade.copy(way).addScaledVector(mast, -way.dot(mast)).setLength(rotor.radius * size);
        for (const turned of [-1, 1]) reach.expandByPoint(cast(end.copy(mast).multiplyScalar(rotor.height * size).addScaledVector(blade, turned).add(spot)));
      }
      place.x += past(-side - reach.min.x, soft) - past(reach.max.x - side, soft);
      place.y += past(-edge - reach.min.y, soft) - past(reach.max.y - edge, soft);
      return place.x !== x || place.y !== y;
    },
  };
}

const lap = ({ at: [side, height], swing, sweep, lead, depth }) => ({ closed: true, getPointAt(part, out) {
  const round = sin(2 * PI * part);
  return out.set(side + swing * cos(2 * PI * part), (height - sweep * round) * tall, lead + depth * round);
} });

const wide = 2.2, slant = 1.6, spare = .3, swift = .5;
const together = .25, settling = 10;

export function sincePicture(phase) {
  let clock, watched;
  return seconds => {
    const ran = seconds - clock, passed = ran === 0 ? phase.watched - watched : ran;
    clock = seconds;
    watched = phase.watched;
    return { passed, going: passed >= 0 && passed < together };
  };
}

const unseen = 1e-4;

export function fade(trail, seconds, speed = settling) {
  const { left, rate } = trail, pull = rate + speed * left, share = exp(-speed * seconds);
  trail.left = (left + pull * seconds) * share;
  trail.rate = (rate - speed * pull * seconds) * share;
  if (max(abs(trail.left), abs(trail.rate)) < unseen) trail.left = trail.rate = 0;
}

export const lingers = ({ left, rate }) => left !== 0 || rate !== 0;

export function inTheWay({ phase }, node, ...bodies) {
  const ball = (at, radius) => ({ at, radius, spot: new Vector3(), reach: 0 });
  const shapes = bodies.map(body => body.map(([x, y, z, radius]) => ball(new Vector3(x, y, z), radius))), parts = shapes.flat();
  const centre = new Box3().setFromPoints(parts.map(({ at }) => at)).getCenter(new Vector3());
  const around = ball(centre, max(...parts.map(({ at, radius }) => at.distanceTo(centre) + wide * radius)));
  const mover = { node, bodies: shapes, around, balls: [around, ...parts] };
  (phase.movers ??= []).push(mover);
  return mover;
}

function roundMovers({ phase }) {
  const run = new Vector3(), way = new Vector3(), hidden = [];
  let forth, left;
  function meet(ahead, aside, full, clear) {
    if (aside >= wide * full) return;
    left = min(left, -clear - ahead);
    forth = max(forth, (1 - MathUtils.smoothstep(aside, full, wide * full)) * (clear - ahead));
  }
  function meetEnd({ spot, reach }, point, toward, span) {
    const ahead = way.subVectors(point, spot).dot(toward);
    meet(ahead, way.addScaledVector(toward, -ahead).length(), reach + span, reach + span);
  }
  function meetBetween(from, to, point, toward, span) {
    run.subVectors(to.spot, from.spot);
    way.subVectors(point, from.spot);
    const slope = run.dot(toward), rise = way.dot(toward), length = run.length();
    run.addScaledVector(toward, -slope);
    const seen = max(run.length(), length / slant), along = MathUtils.clamp(way.dot(run) / (seen * seen), 0, 1), full = MathUtils.lerp(from.reach, to.reach, along) + span;
    meet(rise - along * slope, way.addScaledVector(toward, -rise).addScaledVector(run, -along).length(), full, full * length / seen);
  }
  return {
    settle() {
      for (const { node, balls } of phase.movers ?? []) if (node.visible) for (const ball of balls) {
        ball.spot.copy(ball.at).multiply(node.scale).applyQuaternion(node.quaternion).add(node.position);
        ball.reach = ball.radius * node.scale.x;
      }
    },
    keepApart(point, toward, span, met, flown, across) {
      let push = 0;
      hidden.length = 0;
      phase.movers?.forEach(({ node, bodies, around }, k) => {
        if (!node.visible) return;
        const ahead = way.subVectors(point, around.spot).dot(toward);
        if (way.lengthSq() - ahead * ahead >= (around.reach + wide * span) ** 2) return;
        forth = 0;
        left = Infinity;
        for (const body of bodies) for (let i = 0; i < body.length; i++) {
          meetEnd(body[i], point, toward, span);
          if (i) meetBetween(body[i - 1], body[i], point, toward, span);
        }
        if (left === Infinity) return;
        const meeting = met[k] ??= { last: -Infinity };
        meeting.behind = left >= across || (flown - meeting.last < together ? meeting.behind && left >= 0 : left >= spare * across);
        Object.assign(meeting, { last: flown, forth, left });
        if (meeting.behind) hidden.push(meeting);
        else push = max(push, forth);
      });
      const drawnOut = ({ left }) => left < push;
      while (hidden.some(drawnOut)) {
        const [meeting] = hidden.splice(hidden.findIndex(drawnOut), 1);
        meeting.behind = false;
        push = max(push, meeting.forth);
      }
      point.addScaledVector(toward, push);
      return push;
    },
  };
}

export function frameFlight(kit, loops, halfSpan = 1, wingbeat = .45) {
  const { phase } = kit, glass = glassFrame(kit), movers = roundMovers(kit), spot = new Vector3(), toward = new Vector3(), lately = sincePicture(phase);
  let flown = 0;
  const birds = loops.map(loop => {
    const path = lap(loop);
    return { loop, path, met: [], trail: { left: 0, rate: 0 }, pushed: 0, clear: clearOfRoofs(kit, path, [[0, .3 * halfSpan, halfSpan]], loop.size, eager), route: [-stride, 0, stride].map(() => new Vector4()) };
  });
  const roundOf = ({ pace, start }, seconds) => (start + pace * seconds) / (2 * PI) - floor((start + pace * seconds) / (2 * PI));
  function place({ loop, path, clear, met }, windowed, seconds, out) {
    const { pace, start, size } = loop, turn = start + pace * seconds, part = roundOf(loop, seconds);
    const { x: side, y: height, z: lead } = path.getPointAt(part, spot);
    (windowed ? clear : glass).seen(side, height / tall + .025 * sin(1.7 * turn + start), lead, spot, part);
    const pushed = windowed ? movers.keepApart(spot, glass.toward(spot, toward), ((halfSpan + wingbeat) * size + gap) * glass.across, met, flown, glass.across) : 0;
    out.set(spot.x, spot.y, spot.z, size * glass.wingspan);
    return pushed / glass.across;
  }
  kit.prepareView?.(() => {
    if (!glass.settle()) return;
    const seconds = phase.time.value, windowed = displayWindow(phase.config), { passed, going } = lately(seconds);
    flown += going ? passed : together;
    if (windowed) movers.settle();
    for (const bird of birds) {
      const { trail, route } = bird;
      if (windowed) bird.clear.settle(glass, roundOf(bird.loop, seconds), seconds);
      const [, pushed] = route.map((out, i) => place(bird, windowed, seconds + (i - 1) * stride, out)), change = bird.pushed - pushed;
      bird.pushed = pushed;
      if (!going) Object.assign(trail, { left: 0, rate: 0 });
      else {
        trail.left += change - MathUtils.clamp(change, -swift * passed, swift * passed);
        fade(trail, passed);
        phase.unsettled ||= lingers(trail);
      }
      if (trail.left) for (const out of route) {
        const { x, y, z } = spot.copy(out).addScaledVector(glass.toward(spot, toward), trail.left * glass.across);
        out.set(x, y, z, out.w);
      }
    }
  });
  return birds;
}

export function flightPath(points, closed = true) {
  const path = new CatmullRomCurve3(points.map(([side, height, lead]) => new Vector3(side, height * tall, lead)), closed, 'centripetal');
  path.arcLengthDivisions = 60 * points.length;
  return path;
}

const onPath = new Vector3();
export function onGlass(glass, path, part, out) {
  const { x: side, y, z: lead } = path.getPointAt(part, onPath);
  return glass.seen(side, y / tall, lead, out, part);
}

export function glide(u, out) {
  const s = 1 - u;
  return out.set(s * s * s, 3 * u * u * u - 6 * u * u + 4, 3 * s * s * s - 6 * s * s + 4, u * u * u).divideScalar(6);
}

export function timedPath(stops) {
  const last = stops.length - 1, weights = new Vector4();
  function at(part, column) {
    const time = part * last, first = min(last - 1, floor(time));
    glide(time - first, weights);
    let sum = 0;
    for (let k = 0; k < 4; k++) sum += stops[MathUtils.clamp(first - 1 + k, 0, last)][column] * weights.getComponent(k);
    return sum;
  }
  return { at, getPointAt: (part, out) => out.set(at(part, 0), at(part, 1), at(part, 2)) };
}

const aloft = zoom => MathUtils.smoothstep(zoom, 0, .3) * (1 - MathUtils.smoothstep(zoom, .66, 1));
export function sceneRoute(phase, wide, close, detour) {
  const near = new Vector3();
  return { ofScene: true, along(part, out) {
    const within = MathUtils.clamp(part, 0, 1), zoom = phase.closeup ?? 0;
    wide.getPointAt(within, out).lerp(close.getPointAt(within, near), zoom);
    return out.addScaledVector(detour.getPointAt(within, near), aloft(zoom));
  } };
}

export const glassAcross = 139.1, glassUp = 88.3;
export const seenAt = (side, height, lead, millimetres, ...pose) => ({ side, height, lead, millimetres, pose });

export const rimAt = (...at) => ({ ...seenAt(...at), atRim: true });

export function stagedRoute(phase, { wide, close, drawn, centres = [[0, 0, 0], [0, 0, 0]], origin, turned = () => 0, fit }) {
  const rows = wide.map((_, i) => ({ stops: [wide[i], close[i]], spot: new Vector3(), size: 1, pose: wide[i].pose.map(() => 0) }));
  const weights = new Vector4(), near = new Vector3(), drift = new Vector3();
  let glass, version, settledAt, grown = 1, swing = 0;
  const onGlass = (side, height, lead, out) => out.set(side / glassAcross, height / glassUp, lead / glassAcross);
  const middles = centres.map(at => onGlass(...at, new Vector3()));
  function place({ side, height, lead, atRim }, middle, out, growth = grown) {
    onGlass(side, height, lead, out).sub(middle).multiplyScalar(growth).add(middle);
    return atRim ? out.setY(height / glassUp) : out;
  }
  const withWorld = (spot, angle) => glass.cast(glass.seen(spot.x, spot.y, spot.z, spot).applyAxisAngle(upward, angle));
  const sized = ({ millimetres }) => grown * millimetres / glassAcross * glass.wingspan;
  return {
    settle(frame) {
      glass = frame;
      const zoom = phase.closeup ?? 0;
      if (version === frame.version && settledAt === zoom) return;
      version = frame.version;
      settledAt = zoom;
      grown = drawn ? glassAcross / glass.across / drawn(zoom) : 1;
      const turn = phase.swing ?? 0, beside = zoom > 0 && zoom < 1 ? swing : 0;
      swing = turn + 2 * PI * Math.round((beside - turn) / (2 * PI));
      if (origin) glass.cast(drift.set(0, 0, 0)).sub(place(origin(zoom), middles[0], near)).multiplyScalar((1 - zoom) ** 2);
      rows.forEach(row => {
        const [far, close] = row.stops, angle = origin ? (1 - zoom) * swing : 0;
        place(far, middles[0], row.spot);
        if (origin) withWorld(row.spot.add(drift), angle);
        row.spot.lerp(place(close, middles[1], near, MathUtils.lerp(grown, 1, turned())), zoom);
        row.size = MathUtils.lerp(sized(far), sized(close), zoom);
        far.pose.forEach((value, k) => { row.pose[k] = MathUtils.lerp(value, close.pose[k], zoom); });
        if (angle) row.pose[0] += MathUtils.radToDeg(angle);
        fit?.(row);
      });
    },
    sample(beats, out) {
      const first = floor(beats);
      glide(beats - first, weights);
      out.spot.set(0, 0, 0);
      out.size = 0;
      out.pose.fill(0);
      for (let k = 0; k < 4; k++) {
        const weight = weights.getComponent(k), row = rows[(first - 1 + k + rows.length) % rows.length];
        out.spot.addScaledVector(row.spot, weight);
        out.size += weight * row.size;
        row.pose.forEach((value, i) => { out.pose[i] += weight * value; });
      }
      return out.spot;
    },
  };
}

const stops = 64, closest = 1.6, stretch = .03, leap = 8, midway = (leap - 1) / 2 * stretch, climb = .04, calm = 5, gap = .036, ease = .07, touch = .015, brink = .36, steep = 8, rounds = 6;
const quickest = 3, surge = 18, pull = 10;
const eager = zoom => .35 * MathUtils.smoothstep(zoom, 0, .15) * (1 - MathUtils.smoothstep(zoom, .6, 1));

export function clearOfRoofs(kit, path, hull, size, forth = () => 0) {
  const last = path.closed ? stops : stops - 1, nearest = path.nearest ?? closest, shares = path.shares ?? 1;
  const stop = (_, i) => ({ part: i / last, side: 0, height: 0, lead: 0, size, spot: new Vector3(), toward: new Vector3(), way: new Vector3() });
  const fixed = row => {
    const { x: side, y, z: lead } = path.getPointAt(row.part, probe);
    Object.assign(row, { side, height: y / tall, lead });
  };
  const [ahead, above] = [0, 1].map(() => ({ own: new Float32Array(stops), need: new Float32Array(stops), held: new Float32Array(stops), kept: new Float32Array(stops) }));
  const probe = new Vector3(), weights = new Vector4(), sweep = new Box3();
  const view = [[0, 0, 0], [1, 0, 0], [0, 1, 0], [0, 0, 1]].map(at => ({ at, was: new Vector3(NaN) }));
  const wrap = i => path.closed ? (i + stops) % stops : MathUtils.clamp(i, 0, stops - 1);
  const moved = () => view.filter(({ at, was }) => {
    const still = glass.seen(...at, probe).distanceToSquared(was) < 1e-10;
    was.copy(probe);
    return !still;
  }).length > 0;
  const trails = [ahead, above].map(course => ({ course, left: 0, rate: 0 })), lately = sincePicture(kit.phase);
  let route, near = [], due = 0, turn = 0, first = 0, step = 1;
  const each = visit => { for (let i = first; i < stops; i += step) visit(route[i], i); };
  function roof(top, reach, x, z) {
    for (const { box } of near) top = max(top, box.max.y - steep * max(0, box.min.x - x - reach, x - box.max.x - reach, box.min.z - z - reach, z - box.max.z - reach));
    return top;
  }
  function spare({ spot, toward, way }, lead, balls, heightIn = heightOf) {
    const x = spot.x + lead * toward.x, y = spot.y + lead * toward.y, z = spot.z + lead * toward.z;
    let least = Infinity;
    for (const { along, foot, reach, high } of balls) {
      const u = x + along * way.x, v = z + along * way.z;
      least = min(least, y + foot - roof(heightIn(high, u, v), reach, u, v));
    }
    return least;
  }
  function forward(row, balls, stretches, soft) {
    let most = 0;
    for (let from = nearest; from - row.lead > most; from -= leap * stretch) {
      if (spare(row, from - midway, stretches, highestBy) >= soft) continue;
      for (let i = 0; i < leap; i++) {
        const lead = from - i * stretch, extra = lead - row.lead;
        if (extra <= most) return most;
        const free = spare(row, lead, balls);
        if (free <= 0) return max(most, extra + (lead < nearest ? stretch * free / (free - spare(row, lead + stretch, balls)) : 0));
        most = max(most, extra * (1 - MathUtils.smoothstep(free, 0, soft)));
      }
    }
    return most;
  }
  function room({ spot, toward, way }, lead, feet) {
    const x = spot.x + lead * toward.x, y = spot.y + lead * toward.y, z = spot.z + lead * toward.z;
    let least = Infinity;
    for (const { along, foot, disc, high } of feet) least = min(least, y + foot - highestUnder(high, x + along * way.x, z + along * way.z, disc));
    return least;
  }
  function beyond(row, from, balls) {
    const roofs = kit.phase.rooftops, feet = balls.map(({ along, foot, reach }) => {
      const disc = discOf(reach);
      return { along, foot, disc, high: roofs.within((disc.by - 1) / 2) };
    });
    let most = 0, was = 0;
    for (let lead = from; lead < nearest; lead += stretch) {
      const free = room(row, lead, feet), extra = lead - from;
      if (free >= touch * glass.across) break;
      most = free <= 0 ? extra : max(most, extra * (1 - MathUtils.smoothstep(free, 0, touch * glass.across)), was < 0 ? extra - stretch * free / (free - was) : 0);
      was = free;
    }
    return most;
  }
  function upward(row, lead, balls) {
    const share = MathUtils.smoothstep(lead, nearest - brink, nearest);
    let deepest = 0;
    if (share > 0) for (let back = 0; back < brink; back += stretch) deepest = max(deepest, -spare(row, lead - back, balls));
    return share * deepest;
  }
  function carryOn() {
    calmed(ahead);
    for (let round = 0; round < rounds; round++) {
      let blocked = false;
      each((row, i) => {
        const extra = beyond(row, row.lead + ahead.kept[i], row.balls);
        if (extra <= 0) return;
        blocked = true;
        ahead.own[i] = ahead.kept[i] + extra;
        above.own[i] = max(above.own[i], upward(row, row.lead + ahead.own[i], row.balls) / glass.across);
      });
      if (!blocked) return;
      calmed(ahead);
    }
  }
  function calmed({ own, need, held, kept }) {
    if (own.every(extra => extra === 0)) return kept.fill(0);
    need.set(own);
    for (let i = 0; i < 2 * stops; i++) need[i % stops] = max(need[i % stops], need[wrap(i % stops - 1)] - climb);
    for (let i = 2 * stops - 1; i >= 0; i--) need[i % stops] = max(need[i % stops], need[wrap(i % stops + 1)] - climb);
    for (let i = 0; i < stops; i++) {
      held[i] = 0;
      for (let k = -calm; k <= calm; k++) held[i] = max(held[i], need[wrap(i + k)]);
    }
    for (let i = 0; i < stops; i++) {
      kept[i] = 0;
      for (let k = -calm; k <= calm; k++) kept[i] += held[wrap(i + k)] * (calm - abs(k)) / calm ** 2;
    }
  }
  function at({ kept }, part) {
    const first = floor(part * last);
    glide(part * last - first, weights);
    let sum = 0;
    for (let k = 0; k < 4; k++) sum += kept[wrap(first - 1 + k)] * weights.getComponent(k);
    return sum;
  }
  let glass, early = 0;
  const goal = (course, part) => course === ahead ? max(at(ahead, part), early) : at(above, part);
  function survey() {
    const { across } = glass, margin = gap * across, roofs = kit.phase.rooftops ??= rooftops(kit);
    const fitted = unit => hull.map(([along, up, radius, below = radius]) => {
      const reach = radius * unit + margin;
      return { along: along * unit, foot: (up - below) * unit - margin, reach, high: roofs.within(ceil(reach)) };
    });
    const begun = !route;
    let span = 0, rise = 0, widest = 0;
    if (!route || path.follow) {
      route ??= Array.from({ length: stops }, stop);
      each(path.follow ?? fixed);
    }
    const shared = path.follow ? undefined : fitted(size * across);
    sweep.makeEmpty();
    each(row => {
      const { side, height, lead, spot, toward } = row;
      row.balls = shared ?? fitted(row.size * across);
      widest = max(widest, ...row.balls.map(({ along, reach }) => abs(along) + reach));
      glass.seen(side, height, 0, spot);
      glass.seen(side, height, 1, toward).sub(spot);
      span = max(span, midway * abs(toward.x), midway * abs(toward.z));
      rise = max(rise, midway * abs(toward.y));
      sweep.expandByPoint(probe.copy(spot).addScaledVector(toward, lead)).expandByPoint(probe.copy(spot).addScaledVector(toward, nearest));
    });
    if (begun) {
      const reach = max(...route.flatMap(({ balls }) => balls.map(({ reach }) => reach)));
      roofs.prepare(reach);
      roofs.prepare(reach + span + 3, 4);
    }
    const coarse = balls => balls.map(({ along, foot, reach }) => ({ along, foot: foot - rise, reach: reach + span, high: roofs.within(4 * ceil((reach + span + 3) / 4)) }));
    const stretches = shared && coarse(shared), open = path.open?.() ?? 1, soft = ease * across;
    sweep.expandByScalar(widest);
    near = roofs.blocks.filter(({ box, lot }) => lot.visible && box.intersectsBox(sweep));
    each((row, i) => {
      const from = route[wrap(i - 1)], to = route[wrap(i + 1)], { balls } = row;
      if (!path.follow) row.way.copy(to.spot).addScaledVector(to.toward, to.lead).sub(from.spot).addScaledVector(from.toward, -from.lead).setY(0).normalize();
      ahead.own[i] = open > 0 ? open * forward(row, balls, stretches ?? coarse(balls), soft) : 0;
      if (open < 1) ahead.own[i] += beyond(row, row.lead + ahead.own[i], balls);
      above.own[i] = upward(row, row.lead + ahead.own[i], balls) / across;
    });
    if (open < 1) carryOn();
    else calmed(ahead);
    calmed(above);
  }
  return {
    settle(frame, part, seconds) {
      glass = frame;
      const { passed, going } = lately(seconds), was = trails.map(({ course }) => goal(course, part)), changed = moved();
      early = forth(kit.phase.closeup ?? 0);
      if (changed) due = 2 * shares - 1;
      if (due && (changed || passed)) {
        [first, step] = going ? [turn = (turn + 1) % shares, shares] : [0, 1];
        due = going ? due - 1 : 0;
        survey();
      }
      trails.forEach((trail, i) => {
        if (!going) return Object.assign(trail, { left: 0, rate: 0 });
        const grown = goal(trail.course, part) - was[i];
        if (passed) {
          const wanted = MathUtils.clamp((max(grown, 0) - trail.left * (1 - exp(-pull * passed))) / passed, -quickest, quickest);
          trail.rate += MathUtils.clamp(wanted - trail.rate, -surge * passed, surge * passed);
        }
        trail.left += trail.rate * passed - grown;
        if (max(abs(trail.left), abs(trail.rate)) < unseen) trail.left = trail.rate = 0;
      });
      kit.phase.unsettled ||= due > 0 || trails.some(lingers);
    },
    seen(side, height, lead, out, part) {
      glass.seen(side, height, lead + goal(ahead, part) + trails[0].left, out).y += (goal(above, part) + trails[1].left) * glass.across;
      return out;
    },
  };
}

export function visitor(kit, build, { path, period, start = 0, share = 1, pace = part => part, size, hull, bodies = hull ? [hull.map(([along, up, radius]) => [along, up, 0, radius])] : [], steer, attend, sun, lamp, crest = 0 }) {
  const { phase, root } = kit, glass = glassFrame(kit), glow = lamp && { node: new Object3D(), color: lamp.color, level: 0 };
  const ahead = new Vector3(), way = new Vector3(), inward = new Quaternion(), depths = [];
  const clear = hull && clearOfRoofs(kit, path, hull, size);
  let node;
  const facing = path.ofScene ? glass.untouched : glass.upright;
  const within = part => path.closed ? part - floor(part) : MathUtils.clamp(part, 0, 1);
  const along = path.along ?? ((part, out) => onGlass(clear ?? glass, path, within(part), out));
  function join() {
    node = build();
    node.traverse(part => {
      Object.assign(part.userData, { light: true, crosses: true, roams: 'air' });
      part.frustumCulled = false;
      part.raycast = () => {};
      if (part.material?.uniforms?.recede) depths.push(part.material.uniforms.recede);
    });
    node.visible = false;
    root.add(node);
    inTheWay(kit, node, ...bodies);
    path.prepare?.(glass);
    if (!glow) return;
    glow.node.position.set(...lamp.at);
    node.add(glow.node);
    shineOnFrame(phase, glow);
  }
  (phase.guests ??= []).push(join);
  kit.prepareView?.(eye => {
    const windowed = displayWindow(phase.config) && glass.settle();
    if (!node && windowed) {
      join();
      clear?.settle(glass, 0, phase.time.value);
    }
    if (!node) return;
    const seconds = phase.time.value, round = seconds / period + start, part = (round - floor(round)) / share, due = part - 1 / share, here = windowed && phase.enabled && !phase.expanded;
    node.visible = here && part <= 1;
    if (glow) glow.level = 0;
    if (!node.visible) {
      if (here && due > -path.early) path.settle(glass, seconds, due, 0);
      return;
    }
    const forward = crest && crest / (crest - eye.y);
    for (const recede of depths) recede.value = (phase.depthShift ?? 0) + forward;
    const reached = pace(part);
    path.settle?.(glass, seconds, part, reached);
    node.visible = path.open ?? true;
    if (!node.visible) return;
    clear?.settle(glass, within(reached), seconds);
    along(reached, node.position);
    way.subVectors(along(reached + .004, ahead), along(reached - .004, way)).applyQuaternion(inward.copy(facing).invert()).normalize();
    node.scale.setScalar(path.scale ?? (path.ofScene ? MathUtils.lerp(...size, phase.closeup ?? 0) : size * glass.across));
    steer(node, { part, way, seconds, round: floor(round), upright: facing });
    node.quaternion.premultiply(facing);
    inward.copy(node.quaternion).invert();
    const { uniforms } = node.material;
    if (sun) uniforms.sun.value.copy(sun).applyQuaternion(inward);
    uniforms.zenith?.value.copy(upward).applyQuaternion(inward);
    node.updateMatrixWorld(true);
    attend?.(node, { part, seconds, upright: facing, along: (at, out) => along(pace(at), out), toward: glass.toward });
    if (glow) glow.level = lamp.level(seconds, part);
  });
}
