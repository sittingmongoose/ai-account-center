import { CatmullRomCurve3, MathUtils, Matrix4, Object3D, Quaternion, Vector3, Vector4 } from 'three';
import { defaultEye, displayWindow } from '../eye.js';
import { marginInset, windowOpening } from '../projection.js';

const { atan2, cos, floor, min, sin } = Math;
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

export function frameFlight(kit, loops) {
  const glass = glassFrame(kit), spot = new Vector3();
  const birds = loops.map(loop => ({ loop, route: [-stride, 0, stride].map(() => new Vector4()) }));
  function place({ at: [side, height], swing, sweep, lead, depth, pace, start, size }, seconds, out) {
    const turn = start + pace * seconds, round = sin(turn);
    glass.seen(side + swing * cos(turn), height - sweep * round + .025 * sin(1.7 * turn + start), lead + depth * round, spot);
    out.set(spot.x, spot.y, spot.z, size * glass.wingspan);
  }
  kit.prepareView?.(() => {
    if (!glass.settle()) return;
    const seconds = kit.phase.time.value;
    for (const { loop, route } of birds) route.forEach((out, i) => place(loop, seconds + (i - 1) * stride, out));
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

export function visitor(kit, build, { path, period, start = 0, share = 1, pace = part => part, size, steer, attend, sun, lamp, crest = 0 }) {
  const { phase, root } = kit, glass = glassFrame(kit), glow = lamp && { node: new Object3D(), color: lamp.color, level: 0 };
  const point = new Vector3(), ahead = new Vector3(), way = new Vector3(), inward = new Quaternion(), depths = [];
  let node;
  const along = path.along ?? ((part, out) => {
    path.getPointAt(path.closed ? part - floor(part) : MathUtils.clamp(part, 0, 1), point);
    return glass.seen(point.x, point.y / tall, point.z, out);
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
    if (!node && displayWindow(phase.config)) join();
    if (!node) return;
    const seconds = phase.time.value, round = seconds / period + start, part = (round - floor(round)) / share;
    node.visible = displayWindow(phase.config) && phase.enabled && !phase.expanded && part <= 1 && glass.settle();
    if (glow) glow.level = 0;
    if (!node.visible) return;
    const forward = crest && crest / (crest - eye.y);
    for (const recede of depths) recede.value = (phase.depthShift ?? 0) + forward;
    path.settle?.(glass);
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
