import { MathUtils, Object3D, Quaternion, Vector3 } from 'three';
import { displayWindow } from '../eye.js';
import { hullScale } from './alpine-air.js';
import { flightPeriod, rotorApproach } from './rescue-clock.js';
import { glassAcross, glassFrame, placedAt, shineOnFrame, stagedRoute } from './frame-flight.js';
import { rotorFlurry } from './rotor-flurry.js';

const { clamp, degToRad, lerp, smoothstep } = MathUtils;
const { abs, exp, floor, max, tanh } = Math;
const opening = 21, first = 6, beat = 2, reaction = .7;
const craft = { rotor: 4.92, crown: 1.92, tail: 8.12 };
const forward = new Vector3(1, 0, 0), upward = new Vector3(0, 1, 0), starboard = new Vector3(0, 0, 1);
const tailLight = [-7.59, 1.7, 0];
const leaves = [12, 15], returns = [46, 49.5];
const onCircuit = heading => ({ pose: [heading] });

const wide = [
  onCircuit(124), onCircuit(124), onCircuit(126), onCircuit(130), placedAt(26.84, 12.52, 30.04, 1.282, 138),
  placedAt(35.47, 16.08, 20.5, 1.053, 150), placedAt(46.13, 19.88, 5.41, 1.053, 176), placedAt(54.57, 17.25, -18.25, 1.144, 214),
  placedAt(46, 17.63, -20.36, 1.19, 266), placedAt(43, 15.4, -20.06, 1.396, 332), placedAt(45.5, 15.3, -18.46, 1.648, 387),
  placedAt(48.83, 17.42, -17.71, 1.923, 406), placedAt(49.9, 21.3, -14.67, 2.106, 404), placedAt(49.8, 22.2, -14.31, 2.106, 385),
  placedAt(49.9, 21.9, -14.39, 1.968, 360), placedAt(51.6, 22.3, -11.02, 1.74, 336), placedAt(50.53, 20.62, -2.14, 1.19, 315),
  placedAt(44.38, 19.16, 9.29, 1.053, 294), placedAt(35.21, 17.34, 17.8, 1.099, 265), placedAt(24.97, 16.46, 26.64, 1.19, 226),
  placedAt(15.57, 13.67, 40.68, 1.305, 160),
];
const close = [
  placedAt(14.24, 4.28, 10.08, .55, 362), placedAt(14.03, 4.2, 9.83, .55, 370), placedAt(13.85, 4.3, 9.84, .55, 380),
  placedAt(13.8, 4.3, 9.92, .55, 392), placedAt(13.72, 4.25, 9.87, .55, 405), placedAt(13.72, 4.25, 9.87, .55, 420),
  placedAt(13.8, 4.3, 9.92, .55, 435), placedAt(13.9, 4.21, 9.86, .55, 450), placedAt(14, 4.21, 9.69, .55, 465),
  placedAt(14.23, 4.17, 9.6, .55, 480), placedAt(14.78, 4.14, 9.47, .572, 482), placedAt(15.8, 4.9, 10.2, .616, 440),
  placedAt(16.82, 5.3, 10.78, .737, 392), placedAt(18.32, 5.53, 10.91, .869, 366), placedAt(17.65, 5.1, 10.84, .88, 344),
  placedAt(18.11, 5.9, 12.3, .858, 318), placedAt(17.68, 5.1, 12.2, .55, 291), placedAt(15.4, 5.3, 12.9, .506, 270),
  placedAt(14.4, 5.1, 12.6, .55, 290), placedAt(13.79, 4.5, 11.4, .55, 325), placedAt(14.63, 4.7, 10.91, .55, 352),
];

export function rescueSortie(kit, flight, reveal) {
  const { phase } = kit, { plane } = flight, glass = glassFrame(kit);
  const clock = { value: 0 }, powder = { value: 0 };
  const homes = wide.map((_, i) => {
    const home = new Vector3();
    flight.circuit.pose(first + beat * i, home);
    return home;
  });
  const route = stagedRoute(phase, { wide, close, natural: hullScale, before: 18, home: (_, i, out) => out.copy(homes[i]).setZ(homes[i].z + (phase.heroStep ?? 0)) });
  const natural = new Vector3(), near = new Vector3(), now = { spot: new Vector3(), size: 1, pose: [0] };
  const before = new Vector3(), after = new Vector3(), pace = new Vector3(), push = new Vector3(), axis = new Vector3(), side = new Vector3();
  const turn = new Quaternion(), lean = new Quaternion(), inward = new Quaternion();
  const glow = { node: new Object3D(), color: [1, .1, .055], level: 0 };
  let flurry;

  const settled = zoom => max(1 - smoothstep(zoom, 0, .2), smoothstep(zoom, .7, 1));
  const share = time => lerp(smoothstep(time, ...leaves) * (1 - smoothstep(time, ...returns)), 1, smoothstep(phase.closeup ?? 0, 0, .15));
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
    turn.setFromAxisAngle(upward, degToRad(now.pose[0] - 90)).premultiply(glass.untouched);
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
    glass.keepUnderEdge(now.spot, turn, craft, now.size, settled(phase.closeup ?? 0));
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
