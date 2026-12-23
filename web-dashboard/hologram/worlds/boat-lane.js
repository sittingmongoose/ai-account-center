import { MathUtils, Vector2, Vector3, Vector4 } from 'three';
import { displayWindow } from '../eye.js';
import { glassFrame, glide } from './frame-flight.js';
import { highestBy, rooftops } from './rooftops.js';

const { PI, abs, asin, atan2, cos, exp, floor, hypot, max, min, sin, sqrt } = Math;
const rays = 72, ray = 2 * PI / rays, farthest = 95, dry = .12, girth = 5, hull = .35, veering = 1.2, rounding = 3, blend = 3;
const turning = 11, mean = 50, lap = 112, start = .797, beside = .95, beam = 5.2, abreast = 6, nearest = 2, widest = 12, landing = 2, ahead = 1.5, midwake = 8, depths = [25, 75], fading = .05;

const wrapped = i => (i % rays + rays) % rays;
const easing = away => away < hull ? cos(away) : cos(hull) * exp(hull - away);
const outOf = ({ water, middle }, aside) => middle * cos(aside) + sqrt(water * water - (middle * sin(aside)) ** 2);

function coastline(kit) {
  const high = (kit.phase.rooftops ??= rooftops(kit)).within(girth), all = [...Array(rays).keys()];
  const shore = all.map(i => {
    const x = sin(i * ray), z = -cos(i * ray);
    let out = farthest;
    while (out > 0 && highestBy(high, out * x, out * z) <= dry) out--;
    return out + 1;
  });
  let line = all.map(i => max(...shore.map((out, k) => out * easing(min(wrapped(k - i), wrapped(i - k)) * ray))));
  for (let pass = 0; pass < rounding; pass++) line = line.map((out, i) => (line[wrapped(i - 1)] + 2 * out + line[wrapped(i + 1)]) / 4);
  return line;
}

export function boatLane(kit, boats) {
  const { phase } = kit, glass = glassFrame(kit), opening = new Vector2(1, 1), spot = new Vector3(), weights = new Vector4(), here = {}, there = {};
  const bend = turning / mean, end = PI * turning, seen = [];
  let coast, clearings = [], turn = 0, left = 0, right = 0, straight = 0;
  function away(angle) {
    const at = angle / ray, first = floor(at);
    glide(at - first, weights);
    let shore = 0;
    for (let k = 0; k < 4; k++) shore += coast[wrapped(first - 1 + k)] * weights.getComponent(k);
    for (const ring of clearings) {
      const round = (angle - ring.toward) / (2 * PI), aside = 2 * PI * abs(round - floor(round + .5));
      const off = outOf(ring, min(aside, ring.brink)) * exp(veering * min(0, ring.brink - aside));
      shore += ring.share * (off - shore + hypot(shore - off, blend)) / 2;
    }
    return shore;
  }
  function place(way, out) {
    const round = 2 * (straight + end);
    let at = way - floor(way / round) * round, angle = right - bend, off = 1;
    const back = at >= round / 2;
    if (back) at -= round / 2;
    if (at < straight) angle = left + bend + at / mean;
    else {
      const swung = (at - straight) / turning;
      angle += bend * sin(swung);
      off = cos(swung);
    }
    if (back) {
      angle = left + right - angle;
      off = -off;
    }
    angle += turn;
    const far = away(angle) + turning * (1 + off);
    out.x = far * sin(angle);
    out.z = -far * cos(angle);
    return out;
  }
  const wayOf = (berth, seconds) => (seconds / lap + berth / boats + start) * 2 * (straight + end);
  const across = (x, depth) => glass.cast(spot.set(x * cos(turn) + depth * sin(turn), 0, x * sin(turn) - depth * cos(turn))).x;
  function seaEnd(side, near, far) {
    const lean = (far - near) / (depths[1] - depths[0]), room = near - depths[0] * lean - beam;
    let end = widest + landing, most = 0, before = 0;
    for (let k = nearest; k <= end; k++) {
      most = max(most, away(turn + side * k * ray) + 2 * turning);
      const out = most * (sin(k * ray) - lean * cos(k * ray));
      if (out >= room) end = k - (k > nearest ? (out - room) / (out - before) : 0);
      before = out;
    }
    return (min(end, widest) - max(0, landing - abs(end - widest)) ** 2 / (4 * landing)) * ray;
  }
  function clearing({ x, z, radius, share }) {
    const water = radius + abreast, middle = hypot(x, z), steepest = veering / hypot(1, veering) * water / middle;
    return { share, water, middle, toward: atan2(x, -z), brink: steepest < 1 ? asin(steepest) : PI };
  }
  return {
    opening,
    settle(turned) {
      if (!displayWindow(phase.config) || !glass.settle()) return false;
      coast ??= coastline(kit);
      glass.opening(opening);
      turn = turned;
      const leaps = phase.leaping?.(glass) ?? [];
      const sides = depths.flatMap(depth => {
        const middle = across(0, depth), step = across(1, depth) - middle;
        return [(beside - middle) / step, (beside + middle) / step];
      });
      const view = [turn, ...leaps.flatMap(({ x, z, radius, share }) => [x, z, radius, share]), ...sides];
      if (view.every((value, i) => abs(value - seen[i]) < 1e-4)) return true;
      seen.splice(0, seen.length, ...view);
      clearings = leaps.filter(({ share }) => share > 0).map(clearing);
      right = seaEnd(1, sides[0], sides[2]);
      left = -seaEnd(-1, sides[1], sides[3]);
      straight = max(0, right - left - 2 * bend) * mean;
      return true;
    },
    sail(berth, seconds, out) {
      const way = wayOf(berth, seconds);
      place(way - ahead, here);
      place(way + ahead, there);
      out.course = atan2(there.z - here.z, there.x - here.x);
      return place(way, out);
    },
    wakeBend(berth, seconds, size, { x, z, course }) {
      place(wayOf(berth, seconds) - midwake * size, there);
      const u = there.x - x, v = there.z - z, c = cos(course), s = sin(course), aft = u * c + v * s, tightest = size / (turning * (1 + cos(midwake * size / turning)));
      return MathUtils.clamp(size * (v * c - u * s) / max(aft * aft, size * size), -tightest, tightest);
    },
    overFrame(foot, head) {
      const low = glass.cast(foot), high = glass.cast(head), part = MathUtils.clamp((glass.rim - low.y) / (high.y - low.y), 0, 1);
      return MathUtils.smoothstep(MathUtils.lerp(low.z, high.z, part), 0, fading);
    },
  };
}
