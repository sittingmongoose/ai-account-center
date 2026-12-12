import * as THREE from 'three';

const ease = THREE.MathUtils.smootherstep;
export function poseModel(model, time, direction, departing) {
  const { root, phase, kind } = model;
  const p = THREE.MathUtils.clamp(time, 0, 1);
  const circular = kind === 'ring';
  const turn = direction * (circular ? .75 : .21) * (1 - ease(p, 0, circular ? .82 : .64)) * (departing ? -1 : 1);
  const scale = .69 + .31 * (1 - Math.pow(1 - Math.min(1, p * 1.7), 4));
  const width = circular ? scale : Math.min(scale, 22 / (22 * Math.cos(turn) + 40 * Math.abs(Math.sin(turn))));
  root.scale.setScalar(width);
  root.position.y = 0;
  root.rotation.y = turn;
  model.stance = { width, turn };
  phase.sweep.value = ease(p,.1,.98);
  model.frame(p);
}

export function manipulate(model, angle, lift, spread, folded) {
  const { root, kind, stance } = model;
  const yaw = angle * (1 - spread) + stance.turn;
  const sin = Math.abs(Math.sin(yaw));
  const cos = Math.abs(Math.cos(yaw));
  const depth = model.heatView === 'dial' && Math.cos(yaw) < 0 ? 34 : 22;
  const clearance = kind === 'ring' || angle === 0 ? 1 : folded
    ? Math.min(1, 22 / ((depth * cos + 40 * sin) * stance.width))
    : 1 / (1 + 0.28 * sin);
  const scale = Math.min(clearance, 1 - lift * .24) * (1 - spread * .78);
  root.rotation.y = yaw;
  root.scale.setScalar(stance.width * scale);
  root.position.y = lift * 10.2 * (1 - spread);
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
