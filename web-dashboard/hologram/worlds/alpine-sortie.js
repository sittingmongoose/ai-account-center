import { MathUtils, Object3D, Quaternion, Vector3 } from 'three';
import { displayWindow } from '../eye.js';
import { hullScale } from './alpine-air.js';
import { flightPeriod, rotorApproach } from './rescue-clock.js';
import { glassAcross, glassFrame, seenAt, shineOnFrame, stagedRoute } from './frame-flight.js';
import { rotorFlurry } from './rotor-flurry.js';

const { clamp, degToRad, lerp, smoothstep } = MathUtils;
const { abs, exp, floor, tanh } = Math;
const opening = 21, first = 6, beat = 2, reaction = .7;
const forward = new Vector3(1, 0, 0), upward = new Vector3(0, 1, 0), starboard = new Vector3(0, 0, 1);
const tailLight = [-7.59, 1.7, 0];
const leaves = [12, 15], returns = [46, 49.5];
const onCircuit = heading => ({ pose: [heading] });
const behindChalet = seenAt(-50, -14, -40, 5, 430);

const wide = [
  onCircuit(124), onCircuit(124), onCircuit(126), onCircuit(130), seenAt(83.5, -32, 116.5, 2.8, 138), seenAt(97, -4, 102.5, 2.3, 150),
  seenAt(109, 32, 79, 2.3, 176), seenAt(104.8, 62, 33.5, 2.5, 214), seenAt(78, 62, -10.6, 2.6, 266), seenAt(67, 56, -21, 3.05, 332),
  seenAt(77.4, 54.9, -8.8, 3.6, 387), seenAt(92.8, 59.8, 22.5, 4.2, 406), seenAt(101.3, 63.5, 45.9, 4.6, 404), seenAt(101.8, 65, 47.9, 4.6, 385),
  seenAt(101.8, 64.1, 47, 4.3, 360), seenAt(108, 61, 52.5, 3.8, 336), seenAt(112, 46, 66, 2.6, 315), seenAt(108.5, 24, 85, 2.3, 294),
  seenAt(94, 3, 100, 2.4, 265), seenAt(76.3, -18.6, 117.3, 2.6, 226), seenAt(64, -56, 140, 2.85, 160),
];
const close = [
  seenAt(-10, 40, -42, 5, 140), seenAt(-18, 14, -50, 5, 140), behindChalet, behindChalet, behindChalet, behindChalet, behindChalet,
  seenAt(-50, -8, -36, 5, 420), seenAt(-45, 13, -28, 5, 408), seenAt(-33, 32, -24, 5.2, 402), seenAt(-9, 44, -14, 5.4, 405),
  seenAt(23, 46.3, 18.9, 5.4, 408), seenAt(46, 54.8, 66.2, 6.7, 380), seenAt(54, 50.9, 77.9, 7.9, 364), seenAt(50.2, 47.1, 69.8, 8, 344),
  seenAt(39.5, 52, 73.8, 7.8, 318), seenAt(22.2, 55.9, 97.7, 5, 291), seenAt(-14.2, 61.5, 94.5, 4.6, 265), seenAt(-43, 66.4, 81.8, 5.2, 230),
  seenAt(-48.6, 63.6, 40, 5.1, 184), seenAt(-32, 56.5, -6, 4.9, 152),
];

export function rescueSortie(kit, flight, reveal) {
  const { phase } = kit, { plane } = flight, glass = glassFrame(kit);
  const clock = { value: 0 }, powder = { value: 0 };
  const homes = wide.map((_, i) => {
    const home = new Vector3();
    flight.circuit.pose(first + beat * i, home);
    return home;
  });
  const route = stagedRoute(phase, { wide, close, natural: hullScale, home: (_, i, out) => out.copy(homes[i]).setZ(homes[i].z + (phase.heroStep ?? 0)) });
  const natural = new Vector3(), near = new Vector3(), now = { spot: new Vector3(), size: 1, pose: [0] };
  const before = new Vector3(), after = new Vector3(), pace = new Vector3(), push = new Vector3(), axis = new Vector3(), side = new Vector3();
  const turn = new Quaternion(), lean = new Quaternion(), inward = new Quaternion();
  const glow = { node: new Object3D(), color: [1, .1, .055], level: 0 };
  let flurry;

  const share = time => lerp(smoothstep(time, ...leaves) * (1 - smoothstep(time, ...returns)), 1, phase.closeup ?? 0);
  function sample(time) {
    const amount = share(time);
    route.sample((time - first) / beat, now);
    if (amount < 1) {
      flight.circuit.pose(time, natural);
      now.spot.lerpVectors(natural, now.spot, amount);
      now.size = lerp(hullScale, now.size, amount);
    }
    return now.spot;
  }
  function attitude(time) {
    before.copy(sample(time - reaction));
    after.copy(sample(time + reaction));
    sample(time);
    pace.subVectors(after, before).divideScalar(2 * reaction * now.size);
    push.addVectors(after, before).addScaledVector(now.spot, -2).divideScalar(reaction * reaction * now.size);
    turn.setFromAxisAngle(upward, degToRad(now.pose[0] - 90)).premultiply(glass.upright);
    side.crossVectors(axis.copy(forward).applyQuaternion(turn), upward);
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

  kit.prepareView?.(() => {
    if (!flurry && displayWindow(phase.config)) join();
    powder.value = reveal.value;
    phase.soundLevels = undefined;
    glow.level = 0;
    if (flurry) flurry.mesh.visible = false;
    if (!displayWindow(phase.config) || !phase.enabled) return;
    const time = clock.value - flightPeriod * floor((clock.value - first - beat) / flightPeriod), strength = share(time);
    powder.value *= 1 - strength;
    phase.soundLevels = [rotorApproach(clock.value)];
    if (!strength || !glass.settle()) return;
    route.settle(glass);
    plane.quaternion.slerp(attitude(time), strength);
    plane.position.copy(now.spot);
    plane.scale.setScalar(now.size);
    flight.relay();
    stir(strength);
    phase.soundLevels[0] = lerp(phase.soundLevels[0], smoothstep(glass.lead(now.spot), -.3, .55), strength);
  });

  return {
    clock, powder,
    tick(seconds) {
      clock.value = seconds + (displayWindow(phase.config) && phase.enabled ? opening : 0);
      flight.tick(clock.value);
    },
  };
}
