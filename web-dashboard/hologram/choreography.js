import * as THREE from 'three';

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

export const surveyTurn = yaw => 1 - ease(Math.abs(Math.cos(yaw)), .425, .89);

const firstTurn = Math.sin(THREE.MathUtils.degToRad(9));
export const setOff = rise => rise < firstTurn ? rise * rise * (2 - rise / firstTurn) / firstTurn : rise;

export function manipulate(model, angle, lift, spread, folded) {
  const { root, kind, stance } = model;
  const yaw = angle * (1 - spread) + stance.turn;
  const sin = Math.abs(Math.sin(yaw));
  const cos = Math.abs(Math.cos(yaw));
  const [width, rear, front] = footprint[model.heatView ?? kind] ?? [40,22,22];
  let reach = width * sin + (Math.cos(yaw) < 0 ? front : rear) * cos;
  let forward = width * sin + (Math.cos(yaw) < 0 ? rear : front) * cos;
  if (model.orbit) {
    const pivot = folded ? 12.8 * Math.min(1, 2.25 * Math.abs(Math.sin(angle * .5))) * (1 - spread) : 0;
    model.orbit.position.z = -pivot;
    const span = Math.max(32 * sin + 3.3, 27.8 * sin + 11.6 * cos, 17.3 * cos + 4.1);
    const center = (12.8 - pivot) * Math.cos(yaw);
    reach = span - center;
    forward = span + center;
  }
  let clearance = kind === 'ring' || angle === 0 ? 1 : folded
    ? Math.min(1, 25.4 / (reach * stance.width), Math.max(front,kind === 'beams' || kind === 'columns' ? 20 : 24) / (forward * stance.width))
    : 1 / (1 + 0.28 * setOff(sin));
  if (folded && model.phase.floorExtent && (kind==='stack' || kind==='skyline' || kind==='beams' || kind==='ribbon')) {
    const length = model.phase.floorExtent;
    const margin=kind==='beams'?2:kind==='skyline' ? Math.min(8,.145*length) : Math.min(4,.07*length);
    const frontLimit = (length - 26 - margin) / Math.max(1,forward*stance.width);
    clearance = Math.max(clearance,Math.min(1,frontLimit));
  }
  if (kind==='deck' && folded && model.phase.floorExtent) clearance=1;
  if (model.orbit && folded && model.phase.floorExtent) {
    clearance=Math.max(clearance,Math.min(1,(model.phase.floorExtent-23)/(forward*stance.width)));
  }
  if (kind==='stack') {
    const bypass=folded && model.phase.floorExtent ? surveyTurn(yaw) : 0;
    root.position.z=26-14*bypass;
    if (bypass) {
      const span=forward+(80-forward)*bypass;
      clearance=Math.min(clearance,(model.phase.floorExtent-root.position.z-1.2)/Math.max(1,span*stance.width));
    }
  }
  const scale = Math.min(clearance, 1 - lift * .24) * (1 - spread * .16);
  root.rotation.y = yaw;
  root.scale.setScalar(stance.width * scale);
  root.position.y = lift * 10.2 * (1 - spread);
  model.phase.fitHours?.(folded,sin,Math.cos(yaw));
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
