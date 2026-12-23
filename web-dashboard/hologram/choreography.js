import * as THREE from 'three';
import { ampler, coastTurn, easement, firstTurn, larger, setOff } from './steady-turn.js';

const ease = THREE.MathUtils.smootherstep;
export function poseModel(model, time, direction, departing) {
  const { root, phase, kind } = model;
  const p = THREE.MathUtils.clamp(time, 0, 1);
  const circular = kind === 'ring';
  const turn = direction * (circular ? .75 : .21) * (1 - ease(p, 0, circular ? .82 : .64)) * (departing ? -1 : 1);
  const width = circular ? .69 + .31 * ease(p, 0, .59)
    : 22 / (22 * Math.cos(turn) + 40 * Math.abs(Math.sin(turn)));
  root.scale.setScalar(width);
  root.position.y = 0;
  root.rotation.y = turn;
  model.stance = { width, turn };
  phase.sweep.value = ease(p,.1,.98);
  model.frame(p);
}

const footprint = {
  columns:[30.2,7.6,7.6], skyline:[37.3,12,12], deck:[35.9,9.2,9.2],
  beams:[36.3,21,21], stack:[40.7,10,14], ribbon:[40.6,16.6,11.5],
  day:[34.7,1,24.6], dial:[35.1,3.6,40], map:[35.7,1,28], city:[35.7,1,28],
};

export const lanternYaw = (angle, config) => config?.stripMm>0 ? 0 : .21*Math.sin(angle);
export const rackTurn = (angle, config, closeup = 0) => lanternYaw(angle, config)*(1-closeup) - angle;

export const surveyTurn = yaw => 1 - ease(Math.abs(Math.cos(yaw)), .425, .89);

function floorRoom({ kind, orbit }, length) {
  if (orbit) return length - 23;
  if (kind === 'beams') return length - 28;
  if (kind === 'skyline') return length - 26 - Math.min(8, .145 * length);
  if (kind === 'stack' || kind === 'ribbon') return length - 26 - Math.min(4, .07 * length);
}

export function manipulate(model, angle, lift, spread, folded) {
  const { root, kind, stance } = model;
  const yaw = angle * (1 - spread) + stance.turn;
  const sin = Math.abs(Math.sin(yaw)), cos = Math.cos(yaw);
  const [width, rear, front] = footprint[model.heatView ?? kind] ?? [40,22,22];
  const extent = (near, far) => width * sin + Math.max(near * cos, -far * cos) + (near + far) / 2 * easement(cos, firstTurn);
  let reach = extent(rear, front), forward = extent(front, rear);
  if (model.orbit) {
    const pivot = folded ? 12.8 * coastTurn(angle) * (1 - spread) : 0;
    model.orbit.position.z = -pivot;
    const span = Math.max(32 * sin + 3.3, 27.8 * sin + 11.6 * Math.abs(cos), 17.3 * Math.abs(cos) + 4.1);
    const center = (12.8 - pivot) * cos;
    reach = span - center;
    forward = span + center;
  }
  const floor = folded ? model.phase.floorExtent : 0, turned = kind !== 'ring' && angle !== 0;
  let need = 0;
  if (folded && turned && !(kind === 'deck' && floor)) {
    need = Math.max(reach / 25.4, forward / Math.max(front, kind === 'beams' || kind === 'columns' ? 20 : 24)) * stance.width;
    const ground = floor && floorRoom(model, floor);
    if (ground > 0) need = Math.min(need, Math.max(1, forward * stance.width) / ground);
  }
  if (kind==='stack') {
    const bypass=floor ? surveyTurn(yaw) : 0;
    root.position.z=26-14*bypass;
    if (bypass) {
      const span=forward+(80-forward)*bypass;
      need=larger(need,Math.max(1,span*stance.width)/(floor-root.position.z-1.2));
    }
  }
  const room = !folded && turned ? 1 + 0.28 * setOff(sin) : ampler(1, need);
  const scale = Math.min(1 / room, 1 - lift * .24) * (1 - spread * .16);
  root.rotation.y = yaw;
  root.scale.setScalar(stance.width * scale);
  root.position.y = lift * 10.2 * (1 - spread);
  model.phase.fitHours?.(folded,sin,cos);
}

function parts(root) {
  const items = new Map();
  root.traverse(node => {
    if (node.userData.motionId) items.set(node.userData.motionId, node);
  });
  return items;
}

export function poseSnapshot(model) {
  const snapshots = new Map();
  for (const [key,node] of parts(model.root)) {
    snapshots.set(key, {
      position:node.position.clone(), quaternion:node.quaternion.clone(), scale:node.scale.clone(),
    });
  }
  return {kind:model.kind,snapshots};
}

export function focusTransition(previous, next) {
  const slide = interpolateParts(previous, next);
  if (!slide) return null;
  function step(delta) {
    const moving = slide(delta);
    next.placed?.();
    return moving;
  }
  step(0);
  return step;
}

function interpolateParts(previous, next) {
  if (!previous || !next || previous.kind !== next.kind) return null;
  const source = previous.snapshots ?? parts(previous.root);
  const target = parts(next.root);
  const tracks = [];
  const capture = node => ({
    position: node.position.clone(),
    rotation: node.quaternion.clone(),
    scale: node.scale.clone(),
  });
  for (const [key, node] of target) {
    const start = source.get(key);
    if (!start) continue;
    const from = capture(start);
    const to = capture(node);
    if (from.position.equals(to.position) && from.scale.equals(to.scale) && from.rotation.equals(to.rotation)) continue;
    tracks.push({ node, from, to, key });
  }
  if (!tracks.length) return null;
  let elapsed = 0;
  const duration = 345;
  return delta => {
    elapsed = Math.min(duration, elapsed + delta);
    const k = ease(elapsed / duration, 0, 1);
    const arc = 4 * k * (1 - k);
    for (const { node, from, to, key } of tracks) {
      node.position.lerpVectors(from.position, to.position, k);
      node.quaternion.slerpQuaternions(from.rotation, to.rotation, k);
      node.scale.lerpVectors(from.scale, to.scale, k);
      if (key === 'cursor') node.position.y += 3.2 * arc;
    }
    return elapsed < duration;
  };
}
