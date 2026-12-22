import { MathUtils, Object3D, Quaternion, Vector3 } from 'three';
import { displayWindow } from '../eye.js';
import { clearOfRoofs, glassAcross, glassFrame, glassUp, past, rimAt, seenAt, shineOnFrame, stagedRoute } from './frame-flight.js';
import { rooftops } from './rooftops.js';
import { rotorFlurry } from './rotor-flurry.js';

const { clamp, degToRad, lerp, smoothstep } = MathUtils;
const { abs, cbrt, cos, exp, floor, max, min, tanh } = Math;
const opening = 21, first = 6, beat = 2, reaction = .7;
const hull = [[0, 1.7, 5.3, .7], [1.9, -.2, 1.5, 1.4], [-.9, -.2, 1.6, 1.4], [-4.6, .5, .9, .8], [-7.4, .6, 1, 1]];
const fin = 1.7, pitched = .7, outline = { ends: [[-8.2, fin + pitched, 0], [3.4, -.6, 0]], rotor: { height: 1.7, radius: 5.6 } };
const aside = { side: 118.5, height: 80, millimetres: 3.5 }, midway = { side: 90, height: 20, share: .6, rounding: .25 };
const climbing = { millimetres: 56, within: [-.05, .58] };
const centres = [[5, 0, 83], [-37, 17, 84]];
const origin = zoom => seenAt(-9.3 - 68 * zoom, -19.3 + 40 * zoom, 57.8 - 38 * zoom, 1);
const farUnit = 2.51, closeUnit = 11.17, drawn = zoom => farUnit * (closeUnit / farUnit) ** smoothstep(zoom ** 1.36, 0, 1);
const forward = new Vector3(1, 0, 0), upward = new Vector3(0, 1, 0), starboard = new Vector3(0, 0, 1);
const tailLight = [-7.59, 1.7, 0];

const wide = [
  seenAt(47.1, -33.3, 134.8, 2.98, 124), seenAt(55.2, -36.1, 141.3, 3.01, 124), seenAt(56.5, -36.6, 137.6, 3, 126),
  seenAt(66.7, -24.4, 126, 2.99, 130), seenAt(95.8, -29.3, 129.5, 3.22, 138), seenAt(112.7, -7.1, 106.4, 2.64, 150),
  seenAt(124, 37.9, 59.8, 2.64, 176), seenAt(117, 67, 43, 2.8, 214), seenAt(120.5, 71, 46, 3, 266),
  seenAt(121, 74, 46, 3.5, 332), seenAt(121.5, 79, 42, 3.8, 382), rimAt(121.8, 80, 37.5, 3.95, 404),
  rimAt(122, 80.5, 39, 4, 402), rimAt(122, 79.5, 37.4, 4, 385), rimAt(122, 77, 33.3, 4, 360),
  rimAt(120.5, 72, 46.9, 3.85, 336), seenAt(125.5, 51.7, 56, 2.67, 315), seenAt(122.2, 27.4, 75, 2.32, 294),
  seenAt(108.8, 2.8, 109.3, 2.56, 265), seenAt(88.7, -21.3, 149, 2.93, 226), seenAt(76, -67.1, 176.4, 3.21, 160),
];
const close = [
  rimAt(52.2, 64.2, 44.3, 5.99, 362), rimAt(53.1, 64.5, 42.9, 5.96, 370), rimAt(51.9, 65.5, 42, 5.96, 380),
  rimAt(50.7, 64.8, 41, 5.98, 392), seenAt(50.7, 62.7, 37.8, 6, 405), seenAt(50.7, 64.1, 32.8, 6.06, 420),
  seenAt(50.7, 66.2, 30, 6.1, 435), seenAt(51.9, 65, 29, 6.14, 450), seenAt(54.3, 64.9, 30, 6.14, 465),
  seenAt(56.7, 64, 32.2, 6.14, 480), seenAt(61.7, 60.8, 39, 6.39, 482), seenAt(62.3, 66.1, 52.3, 6.88, 440),
  seenAt(59.2, 48, 86, 7.9, 392), seenAt(60, 37.8, 120, 8.3, 366), seenAt(56, 36, 118, 8.3, 344),
  seenAt(54, 46.5, 111, 8, 318), seenAt(55.7, 52.6, 82.7, 6.14, 291), seenAt(32, 62.8, 60.4, 5.65, 270),
  rimAt(28.5, 65.8, 52.5, 6.1, 290), rimAt(36.3, 66, 45.2, 6.02, 325), rimAt(46.9, 64, 51, 6.02, 352),
];

export function rescueSortie(kit, flight, reveal) {
  const { phase } = kit, { plane } = flight, glass = glassFrame(kit);
  const clock = { value: 0 }, powder = { value: 0 };
  const natural = new Vector3(), near = new Vector3(), now = { spot: new Vector3(), size: 1, pose: [0] };
  const before = new Vector3(), after = new Vector3(), pace = new Vector3(), push = new Vector3(), axis = new Vector3(), side = new Vector3();
  const turn = new Quaternion(), lean = new Quaternion(), inward = new Quaternion();
  const glow = { node: new Object3D(), color: [1, .1, .055], level: 0 };
  let flurry;

  const heading = ({ pose: [degrees] }) => turn.setFromAxisAngle(upward, degToRad(degrees - 90)).premultiply(glass.upright);
  const straight = swing => smoothstep(cos(swing), .9, .99);
  const arrived = zoom => smoothstep(zoom, .95, 1);
  function passBy(row, zoom) {
    const { spot } = row, from = spot.z, [begun, left] = [zoom, 1 - zoom].map(part => cbrt(part / 10)), beside = straight(phase.swing ?? 0) * (1 - smoothstep(from * glassAcross, 58, 90));
    const share = beside * smoothstep(begun, .02, .16) * (1 - smoothstep(zoom, .22, .6));
    spot.x = lerp(spot.x, aside.side / glassAcross, share);
    spot.y = lerp(spot.y, aside.height / glassUp, share);
    spot.z += lerp(.6 * smoothstep(zoom, .02, .4), .85 * smoothstep(begun, 0, .3), beside) * smoothstep(left, 0, .3);
    row.size = lerp(row.size, min(row.size, aside.millimetres / glassAcross * glass.wingspan), share) * (glass.reach - spot.z) / (glass.reach - from);
  }
  function climbOver({ spot }, zoom) {
    const share = (1 - zoom) * smoothstep(-cos(phase.swing ?? 0), ...climbing.within);
    if (!share) return;
    glass.seen(spot.x, spot.y, spot.z, spot).y += share * climbing.millimetres / glassAcross * glass.across;
    glass.cast(spot);
  }
  function keepUp({ spot }, zoom) {
    const share = midway.share * smoothstep(zoom, .2, .5) * (1 - smoothstep(zoom, .5, .9));
    spot.x += share * past(midway.side / glassAcross - spot.x, midway.rounding);
    spot.y += share * past(midway.height / glassUp - spot.y, midway.rounding);
  }
  const route = stagedRoute(phase, { wide, close, drawn, centres, origin, turned: () => 1 - straight(phase.swing ?? 0), fit(row) {
    const zoom = phase.closeup ?? 0, soft = lerp(.07, lerp(.035, .012, straight(phase.swing ?? 0)), max(1 - smoothstep(zoom, 0, .05), arrived(zoom)));
    passBy(row, zoom);
    keepUp(row, zoom);
    climbOver(row, zoom);
    if (glass.keepInside(row.spot, heading(row), row.size, outline, soft)) glass.keepInside(row.spot, turn, row.size, outline);
  } });
  const clear = clearOfRoofs(kit, {
    closed: true,
    nearest: 2,
    shares: 6,
    haste: .4,
    widest: 20,
    follow(row) {
      const { x: side, y: height, z: lead } = route.sample(row.part * wide.length, now);
      Object.assign(row, { side, height, lead, size: now.size / glass.across });
      row.way.copy(forward).applyQuaternion(heading(now));
    },
    open() {
      const zoom = phase.closeup ?? 0;
      return smoothstep(zoom, .15, .4) * (1 - straight(phase.swing ?? 0) * arrived(zoom));
    },
  }, hull);
  const partAt = time => {
    const laps = (time - first) / (beat * wide.length);
    return laps - floor(laps);
  };
  function sample(time) {
    const part = partAt(time), { x: side, y: height, z: lead } = route.sample(part * wide.length, now);
    clear.seen(side, height, lead, now.spot, part);
    now.size *= (glass.reach - glass.lead(now.spot)) / (glass.reach - lead);
    glass.keepInside(glass.cast(now.spot), heading(now), now.size, outline, .012);
    return glass.seen(now.spot.x, now.spot.y, now.spot.z, now.spot);
  }
  function attitude(time) {
    before.copy(sample(time - reaction));
    after.copy(sample(time + reaction));
    sample(time);
    pace.subVectors(after, before).divideScalar(2 * reaction * now.size);
    push.addVectors(after, before).addScaledVector(now.spot, -2).divideScalar(reaction * reaction * now.size);
    side.crossVectors(axis.copy(forward).applyQuaternion(heading(now)), upward);
    turn.multiply(lean.setFromAxisAngle(forward, .46 * tanh(.17 * push.dot(side))));
    axis.copy(forward).applyQuaternion(turn);
    return turn.multiply(lean.setFromAxisAngle(starboard, -.26 * tanh(.14 * push.dot(axis)) - .035 * clamp(pace.dot(axis), -4, 6)));
  }
  function join() {
    flurry = rotorFlurry();
    flurry.mesh.add(glow.node);
    kit.root.add(flurry.mesh);
    shineOnFrame(phase, glow);
  }
  (phase.guests ??= []).push(join);
  function stir(strength) {
    const { mesh, uniforms } = flurry, seconds = phase.time.value, blink = abs(seconds * .831 - floor(seconds * .831) - .24);
    const flare = exp(-755 * blink * blink) + .77 * exp(-1184 * (blink - .147) ** 2);
    inward.copy(glass.upright).invert();
    glow.level = strength * (.25 + 2.4 * flare);
    glow.node.position.set(...tailLight).applyQuaternion(turn).applyQuaternion(inward);
    mesh.position.copy(now.spot);
    mesh.quaternion.copy(glass.upright);
    mesh.scale.setScalar(now.size);
    glass.seen(0, .98, .03, near).sub(now.spot).applyQuaternion(inward).divideScalar(now.size).setX(glow.node.position.x);
    uniforms.ledge.value.set(near.x, near.y, near.z, 1 - smoothstep(near.distanceTo(glow.node.position), 5, 9));
    uniforms.time.value = seconds;
    uniforms.beacon.value = flare;
    uniforms.strength.value = strength * (1 - smoothstep(pace.length(), 2, 6.5));
    uniforms.grain.value = glass.across / glassAcross / now.size;
    mesh.visible = uniforms.strength.value > .02;
    mesh.updateMatrixWorld(true);
  }

  kit.detail?.(() => {
    if (flurry || !displayWindow(phase.config)) return;
    join();
    phase.rooftops ??= rooftops(kit);
  });
  kit.prepareView?.(() => {
    powder.value = reveal.value;
    phase.soundLevels = undefined;
    glow.level = 0;
    if (flurry) flurry.mesh.visible = false;
    if (!displayWindow(phase.config) || !phase.enabled || !glass.settle()) return;
    route.settle(glass);
    clear.settle(glass, partAt(clock.value), phase.time.value);
    plane.quaternion.copy(attitude(clock.value));
    plane.position.copy(now.spot);
    plane.scale.setScalar(now.size);
    flight.relay();
    const away = smoothstep(natural.distanceTo(now.spot), 2, 7);
    powder.value *= 1 - away;
    stir(away);
    phase.soundLevels = [smoothstep(glass.lead(now.spot), -.3, .55)];
  });

  return {
    clock, powder,
    tick(seconds) {
      clock.value = seconds + (displayWindow(phase.config) && phase.enabled ? opening : 0);
      flight.tick(clock.value);
      natural.copy(plane.position);
    },
  };
}
