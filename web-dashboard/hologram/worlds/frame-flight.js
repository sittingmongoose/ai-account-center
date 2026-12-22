import { Box3, CatmullRomCurve3, MathUtils, Matrix4, Object3D, Quaternion, Vector3, Vector4 } from 'three';
import { defaultEye, displayWindow } from '../eye.js';
import { marginInset, windowOpening } from '../projection.js';
import { heightOf, highestBy, rooftops } from './rooftops.js';

const { PI, abs, atan2, ceil, cos, floor, max, min, sin } = Math;
export const stride = .12;
const sideways = new Vector3(1, 0, 0), upward = new Vector3(0, 1, 0);
const tall = .64;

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
  const seated = new Vector3(), normal = new Vector3(), upright = new Quaternion(), turned = new Quaternion();
  let across = 0, range = 0, wingspan = 0;
  return {
    upright,
    get across() { return across; },
    get wingspan() { return wingspan; },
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
      across = centre.setFromMatrixColumn(frame, 0).length();
      wingspan = across * growth;
      normal.setFromMatrixColumn(frame, 2).normalize();
      range = centre.setFromMatrixPosition(frame).sub(seated).negate().dot(normal);
      upright.setFromAxisAngle(upward, 2 * atan2(quaternion.y, quaternion.w)).premultiply(root.getWorldQuaternion(turned).invert());
      return true;
    },
    seen(side, height, lead, out) {
      return out.set(side, height, 0).applyMatrix4(frame).lerp(seated, lead * across / range);
    },
    lead(point) {
      return (range - centre.subVectors(seated, point).dot(normal)) / across;
    },
    toward(point, out) {
      return out.subVectors(seated, point).normalize();
    },
  };
}

const lap = ({ at: [side, height], swing, sweep, lead, depth }) => ({ closed: true, getPointAt(part, out) {
  const round = sin(2 * PI * part);
  return out.set(side + swing * cos(2 * PI * part), (height - sweep * round) * tall, lead + depth * round);
} });

export function frameFlight(kit, loops, halfSpan = 1) {
  const glass = glassFrame(kit), spot = new Vector3();
  const birds = loops.map(loop => {
    const path = lap(loop);
    return { loop, path, clear: clearOfRoofs(kit, path, [[0, .3 * halfSpan, halfSpan]], loop.size), route: [-stride, 0, stride].map(() => new Vector4()) };
  });
  function place({ loop: { pace, start, size }, path, clear }, windowed, seconds, out) {
    const turn = start + pace * seconds, part = turn / (2 * PI) - floor(turn / (2 * PI));
    const { x: side, y: height, z: lead } = path.getPointAt(part, spot);
    (windowed ? clear : glass).seen(side, height / tall + .025 * sin(1.7 * turn + start), lead, spot, part);
    out.set(spot.x, spot.y, spot.z, size * glass.wingspan);
  }
  kit.prepareView?.(() => {
    if (!glass.settle()) return;
    const seconds = kit.phase.time.value, windowed = displayWindow(kit.phase.config);
    for (const bird of birds) {
      if (windowed) bird.clear.settle(glass);
      bird.route.forEach((out, i) => place(bird, windowed, seconds + (i - 1) * stride, out));
    }
  });
  return birds;
}

export function flightPath(points, closed = true) {
  const path = new CatmullRomCurve3(points.map(([side, height, lead]) => new Vector3(side, height * tall, lead)), closed, 'centripetal');
  path.arcLengthDivisions = 60 * points.length;
  return path;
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
  return { at, getPointAt: (part, out) => out.set(at(part, 0), at(part, 1) * tall, at(part, 2)) };
}

export const glassAcross = 139.1, glassUp = 88.3;
export const seenAt = (side, height, lead, millimetres, ...pose) => ({ side, height, lead, millimetres, pose });

export function stagedRoute(phase, { wide, close, home, natural = 1 }) {
  const rows = wide.map((_, i) => ({ stops: [wide[i], close[i]], spot: new Vector3(), size: 1, pose: wide[i].pose.map(() => 0) }));
  const weights = new Vector4(), near = new Vector3();
  let glass;
  const place = (stop, i, out) => stop.millimetres ?
    glass.seen(stop.side / glassAcross, stop.height / glassUp, stop.lead / glassAcross, out) : home(stop, i, out);
  const size = ({ millimetres }) => millimetres ? millimetres / glassAcross * glass.wingspan : natural;
  return {
    settle(frame) {
      glass = frame;
      const zoom = phase.closeup ?? 0;
      rows.forEach((row, i) => {
        const [far, close] = row.stops;
        place(far, i, row.spot).lerp(place(close, i, near), zoom);
        row.size = MathUtils.lerp(size(far), size(close), zoom);
        far.pose.forEach((value, k) => { row.pose[k] = MathUtils.lerp(value, close.pose[k], zoom); });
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

const stops = 64, nearest = 1.6, stretch = .03, leap = 8, midway = (leap - 1) / 2 * stretch, climb = .04, calm = 5, gap = .036, ease = .07, brink = .36, steep = 8;

function clearOfRoofs(kit, path, hull, size) {
  const last = path.closed ? stops : stops - 1;
  const stop = (_, i) => {
    const { x: side, y, z: lead } = path.getPointAt(i / last, new Vector3());
    return { side, height: y / tall, lead, spot: new Vector3(), toward: new Vector3(), way: new Vector3() };
  };
  const [ahead, above] = [0, 1].map(() => ({ need: new Float32Array(stops), held: new Float32Array(stops), kept: new Float32Array(stops) }));
  const probe = new Vector3(), weights = new Vector4(), sweep = new Box3();
  const view = [[0, 0, 0], [1, 0, 0], [0, 1, 0], [0, 0, 1]].map(at => ({ at, was: new Vector3(NaN) }));
  const wrap = i => path.closed ? (i + stops) % stops : MathUtils.clamp(i, 0, stops - 1);
  const moved = () => view.filter(({ at, was }) => {
    const still = glass.seen(...at, probe).distanceToSquared(was) < 1e-10;
    was.copy(probe);
    return !still;
  }).length > 0;
  let route, near = [];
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
  function upward(row, lead, balls) {
    const share = MathUtils.smoothstep(lead, nearest - brink, nearest);
    let deepest = 0;
    if (share > 0) for (let back = 0; back < brink; back += stretch) deepest = max(deepest, -spare(row, lead - back, balls));
    return share * deepest;
  }
  function calmed({ need, held, kept }) {
    if (need.every(extra => extra === 0)) return kept.fill(0);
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
  let glass;
  return {
    settle(frame) {
      glass = frame;
      if (!moved()) return;
      const { across } = glass, unit = size * across, margin = gap * across, roofs = kit.phase.rooftops ??= rooftops(kit);
      const balls = hull.map(([along, up, radius]) => {
        const reach = radius * unit + margin;
        return { along: along * unit, foot: (up - radius) * unit - margin, reach, high: roofs.within(ceil(reach)) };
      });
      let span = 0, rise = 0;
      route ??= Array.from({ length: stops }, stop);
      sweep.makeEmpty();
      for (const { side, height, lead, spot, toward } of route) {
        glass.seen(side, height, 0, spot);
        glass.seen(side, height, 1, toward).sub(spot);
        span = max(span, midway * abs(toward.x), midway * abs(toward.z));
        rise = max(rise, midway * abs(toward.y));
        sweep.expandByPoint(probe.copy(spot).addScaledVector(toward, lead)).expandByPoint(probe.copy(spot).addScaledVector(toward, nearest));
      }
      const stretches = balls.map(({ along, foot, reach }) => ({ along, foot: foot - rise, reach: reach + span, high: roofs.within(4 * ceil((reach + span + 3) / 4)) }));
      sweep.expandByScalar(max(...balls.map(({ along, reach }) => abs(along) + reach)));
      near = roofs.blocks.filter(({ box, lot }) => lot.visible && box.intersectsBox(sweep));
      route.forEach((row, i) => {
        const from = route[wrap(i - 1)], to = route[wrap(i + 1)];
        row.way.copy(to.spot).addScaledVector(to.toward, to.lead).sub(from.spot).addScaledVector(from.toward, -from.lead).setY(0).normalize();
        ahead.need[i] = forward(row, balls, stretches, ease * across);
        above.need[i] = upward(row, row.lead + ahead.need[i], balls) / across;
      });
      calmed(ahead);
      calmed(above);
    },
    seen(side, height, lead, out, part) {
      glass.seen(side, height, lead + at(ahead, part), out).y += at(above, part) * glass.across;
      return out;
    },
  };
}

export function visitor(kit, build, { path, period, start = 0, share = 1, pace = part => part, size, hull, steer, attend, sun, lamp, crest = 0 }) {
  const { phase, root } = kit, glass = glassFrame(kit), glow = lamp && { node: new Object3D(), color: lamp.color, level: 0 };
  const point = new Vector3(), ahead = new Vector3(), way = new Vector3(), inward = new Quaternion(), depths = [];
  const clear = hull && clearOfRoofs(kit, path, hull, size);
  let node;
  const along = path.along ?? ((part, out) => {
    const within = path.closed ? part - floor(part) : MathUtils.clamp(part, 0, 1);
    path.getPointAt(within, point);
    return (clear ?? glass).seen(point.x, point.y / tall, point.z, out, within);
  });
  function join() {
    node = build();
    node.traverse(part => {
      Object.assign(part.userData, { light: true, crosses: true, roams: true });
      part.frustumCulled = false;
      part.raycast = () => {};
      if (part.material?.uniforms?.recede) depths.push(part.material.uniforms.recede);
    });
    node.visible = false;
    root.add(node);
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
      clear?.settle(glass);
    }
    if (!node) return;
    const seconds = phase.time.value, round = seconds / period + start, part = (round - floor(round)) / share;
    node.visible = windowed && phase.enabled && !phase.expanded && part <= 1;
    if (glow) glow.level = 0;
    if (!node.visible) return;
    const forward = crest && crest / (crest - eye.y);
    for (const recede of depths) recede.value = (phase.depthShift ?? 0) + forward;
    path.settle?.(glass);
    clear?.settle(glass);
    const reached = pace(part);
    along(reached, node.position);
    way.subVectors(along(reached + .004, ahead), along(reached - .004, way)).applyQuaternion(inward.copy(glass.upright).invert()).normalize();
    node.scale.setScalar(size * glass.across);
    steer(node, { part, way, seconds, round: floor(round), upright: glass.upright });
    node.quaternion.premultiply(glass.upright);
    inward.copy(node.quaternion).invert();
    const { uniforms } = node.material;
    if (sun) uniforms.sun.value.copy(sun).applyQuaternion(inward);
    uniforms.zenith?.value.copy(upward).applyQuaternion(inward);
    node.updateMatrixWorld(true);
    attend?.(node, { part, seconds, upright: glass.upright, along: (at, out) => along(pace(at), out), toward: glass.toward });
    if (glow) glow.level = lamp.level(seconds, part);
  });
}
