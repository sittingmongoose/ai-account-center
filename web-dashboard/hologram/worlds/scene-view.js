import { Matrix4, Object3D, Quaternion, Vector3 } from 'three';
import { displayWindow, viewerTravel, windowLean } from '../eye.js';

export function windowPass(phase) {
  return displayWindow(phase?.config) ? phase.passes?.[0] : undefined;
}

export function windowSeat(phase) {
  return windowPass(phase)?.seat;
}

const leanedIn = windowLean.gain * windowLean.reach;
const inward = new Quaternion(), offset = new Vector3(), band = { left: 0, right: 0, low: 0, high: 0 };

export function windowBand(phase, point) {
  const { camera, seat, seatDepth, travelZ, unitsPerMm, opening } = windowPass(phase) ?? {};
  if (!opening) return null;
  const { x, y, z } = offset.copy(point).sub(seat).applyQuaternion(inward.copy(camera.quaternion).invert());
  const depth = -z - seatDepth;
  const within = (edge, travel) => {
    const drift = edge * depth - travel * Math.abs(depth);
    const seated = edge + drift / (drift < 0 ? seatDepth : seatDepth + travelZ);
    return unitsPerMm * Math.min(seated, edge * (1 + Math.min(0, depth) / (seatDepth - unitsPerMm * leanedIn)));
  };
  const side = within(opening.halfWidth, viewerTravel.x);
  band.left = -side - x;
  band.right = side - x;
  band.low = -within(-opening.sill, viewerTravel.y) - y;
  band.high = within(opening.ceiling, viewerTravel.y) - y;
  return band;
}

const sight = new Matrix4();

export function glassTop(phase, node, plane) {
  const camera = phase?.passes?.[0]?.camera;
  if (!camera) return plane;
  node.updateWorldMatrix(true, false);
  const { elements: e } = sight.multiplyMatrices(camera.projectionMatrix, camera.matrixWorldInverse).multiply(node.matrixWorld);
  plane.set(e[3] - e[1], e[7] - e[5], e[11] - e[9], e[15] - e[13]);
  return plane.divideScalar(Math.hypot(plane.x, plane.y, plane.z));
}

const { updateMatrix, updateWorldMatrix, worldToLocal, localToWorld } = Object3D.prototype;

function canShare(root) {
  if (root.worldToLocal !== worldToLocal || root.localToWorld !== localToWorld) return false;
  for (let node = root; node; node = node.parent) {
    if (node.updateMatrix !== updateMatrix || node.updateWorldMatrix !== updateWorldMatrix) return false;
  }
  return true;
}

export function viewSpace() {
  const viewer = new Vector3();
  const inverse = new Matrix4();
  let prepared;
  return {
    prepare(root, eye, sightlines) {
      viewer.copy(eye);
      if (canShare(root)) {
        root.updateWorldMatrix(true, false);
        inverse.copy(root.matrixWorld).invert();
        viewer.applyMatrix4(inverse);
        prepared = root;
      } else root.worldToLocal(viewer);
      try {
        for (const fn of sightlines) fn(viewer);
      } finally {
        prepared = undefined;
      }
    },
    toLocal(root, point) {
      return root === prepared ? point.applyMatrix4(inverse) : root.worldToLocal(point);
    },
    toWorld(node, point) {
      if (!prepared || (node !== prepared && node.parent !== prepared) || node.localToWorld !== localToWorld ||
          node.updateWorldMatrix !== updateWorldMatrix || node.updateMatrix !== updateMatrix) {
        return node.localToWorld(point);
      }
      if (node !== prepared) node.updateWorldMatrix(false, false);
      return point.applyMatrix4(node.matrixWorld);
    },
  };
}

export function viewLocal({ space, root }, point) {
  return space ? space.toLocal(root, point) : root.worldToLocal(point);
}

export function prepareLayout(kit, place) {
  const local = new Vector3();
  kit.prepareView?.(viewer => {
    const seat = windowSeat(kit.phase);
    place(seat ? viewLocal(kit, local.copy(seat)) : viewer, viewer);
  });
}

export function faceWindow(kit, label) {
  const camera = windowPass(kit.phase)?.camera;
  if (!camera) return false;
  kit.root.getWorldQuaternion(label.quaternion).invert().multiply(camera.quaternion);
  return true;
}

const middle = new Vector3(), spot = new Vector3(), nudge = new Vector3();

export function keepInWindow(kit, label, { width, height }, centre = middle, share) {
  const { root, phase } = kit;
  root.updateWorldMatrix(true, false);
  const size = root.getWorldScale(nudge).x;
  const { left, right } = windowBand(phase, spot.copy(label.position).applyMatrix4(root.matrixWorld)) ?? {};
  if (left === undefined) return false;
  faceWindow(kit, label);
  if (share) label.scale.setScalar((right - left) * share / width / size);
  const reach = label.scale.x * size / 2;
  spot.copy(centre).multiply(label.scale).applyQuaternion(label.quaternion).add(label.position);
  const free = windowBand(phase, spot.applyMatrix4(root.matrixWorld));
  const x = Math.min(Math.max(0, free.left + width * reach), free.right - width * reach);
  const y = Math.min(Math.max(0, free.low + height * reach), free.high - height * reach);
  label.position.add(nudge.set(x, y, 0).divideScalar(size).applyQuaternion(label.quaternion));
  return true;
}
