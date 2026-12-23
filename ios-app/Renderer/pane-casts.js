import * as THREE from 'three';
import { paneContact, paneShadow, paneShadowsOn, panePlane } from '../../web-dashboard/hologram/pane-shadows.js';
import { keyLight, paneKeyPosition } from '../../web-dashboard/hologram/studio.js';

const vertexShader = `
  void main() {
    vec4 local = vec4(position, 1.);
#ifdef USE_INSTANCING
    local = instanceMatrix * local;
#endif
    gl_Position = projectionMatrix * modelViewMatrix * local;
  }
`;

const fragmentShader = `
  void main() {
    gl_FragColor = vec4(0.);
  }
`;

const shadowSide = { [THREE.FrontSide]: THREE.BackSide, [THREE.BackSide]: THREE.FrontSide, [THREE.DoubleSide]: THREE.DoubleSide };
export const paneShadowWords = 24;

export function paneShadowKey() {
  const key = keyLight();
  key.position.copy(paneKeyPosition(key));
  key.updateMatrixWorld();
  key.target.updateMatrixWorld();
  key.shadow.updateMatrices(key);
  key.shadow.camera.layers.set(paneShadow.layer);
  return key;
}

const scratch = {
  plane: new THREE.Vector4(), normal: new THREE.Vector3(), eye: new THREE.Vector3(), point: new THREE.Vector3(),
  pixels: new THREE.Matrix4(), lift: new THREE.Matrix4(), rows: new THREE.Matrix4(), receiver: new THREE.Matrix4(),
};

function depthAt(camera, point) {
  return point.applyMatrix4(camera.matrixWorldInverse).applyMatrix4(camera.projectionMatrix).z * .5 + .5;
}

export function paneReceivers(out, offset, pass, bufferHeight, shadow) {
  const { camera, width, height, y } = pass;
  const { plane, normal, eye, point, pixels, lift, rows, receiver } = scratch;
  const top = bufferHeight - y - height;
  panePlane(camera, plane);
  normal.set(plane.x, plane.y, plane.z);
  eye.setFromMatrixPosition(camera.matrixWorld);
  const above = normal.dot(eye) + plane.w;
  pixels.set(
    2 / width, 0, 0, -1,
    0, -2 / height, 0, 1 + 2 * top / height,
    0, 0, 2, -1,
    0, 0, 0, 1,
  );
  lift.makeTranslation(normal.x * shadow.normalBias, normal.y * shadow.normalBias, normal.z * shadow.normalBias);
  rows.set(
    1, 0, 0, 0,
    0, -1, 0, 1,
    0, 0, 1, 0,
    0, 0, 0, 1,
  );
  receiver.copy(camera.projectionMatrix).invert().premultiply(camera.matrixWorld).multiply(pixels);
  rows.multiply(shadow.matrix).multiply(lift).multiply(receiver);
  rows.toArray(out, offset);
  const contact = paneContact(shadow);
  out[offset + 16] = contact.glass;
  out[offset + 17] = depthAt(camera, point.copy(eye).addScaledVector(normal, -above));
  out[offset + 18] = paneShadow.strength;
  out[offset + 19] = shadow.bias;
  out[offset + 20] = contact.hold;
  out[offset + 21] = contact.fall;
  out[offset + 22] = contact.sharp;
  out[offset + 23] = contact.soft;
  return out;
}

export function paneCasts() {
  const key = paneShadowKey();
  const { camera } = key.shadow;
  const size = key.shadow.mapSize.x;
  const surfaces = {};
  for (const side of [THREE.FrontSide, THREE.BackSide, THREE.DoubleSide]) {
    surfaces[side] = new THREE.ShaderMaterial({ vertexShader, fragmentShader, side });
  }
  const group = new THREE.Group();
  group.name = 'Pane shadows';
  const casts = new Map();
  const receivers = new Float32Array(2 * paneShadowWords);
  let frame = 0, shown = false;

  function proxy(caster) {
    const material = caster.material;
    const shape = surfaces[material.shadowSide ?? shadowSide[material.side]];
    const cast = caster.isInstancedMesh ? new THREE.InstancedMesh(caster.geometry, shape, 0) : new THREE.Mesh(caster.geometry, shape);
    if (caster.isInstancedMesh) cast.instanceMatrix = caster.instanceMatrix;
    cast.name = 'Pane shadow';
    cast.layers.set(paneShadow.layer);
    cast.matrixAutoUpdate = false;
    cast.matrixWorldAutoUpdate = false;
    cast.frustumCulled = false;
    cast.raycast = () => {};
    return cast;
  }

  function follow(node, visible) {
    if (node === group) return;
    visible &&= node.visible;
    if (node.isMesh && (node.castShadow || node.userData.paneCaster) && node.layers.isEnabled(0)) {
      let cast = casts.get(node);
      if (!cast) {
        cast = proxy(node);
        casts.set(node, cast);
        group.add(cast);
      }
      cast.userData.frame = frame;
      cast.visible = visible;
      cast.matrixWorld.copy(node.matrixWorld);
      if (node.isInstancedMesh) cast.count = node.count;
    }
    for (const child of node.children) follow(child, visible);
  }

  function clear() {
    group.removeFromParent();
    group.clear();
    casts.clear();
    shown = false;
  }

  return {
    group, proxy, camera, size,
    get receivers() { return shown ? receivers : null; },
    update(scene, passes, config, bufferHeight) {
      if (!paneShadowsOn(config) || passes.length !== 2) {
        if (group.parent) clear();
        return false;
      }
      if (group.parent !== scene) scene.add(group);
      frame++;
      follow(scene, true);
      for (const [caster, cast] of casts) {
        if (cast.userData.frame === frame) continue;
        group.remove(cast);
        casts.delete(caster);
      }
      paneReceivers(receivers, 0, passes[0], bufferHeight, key.shadow);
      paneReceivers(receivers, paneShadowWords, passes[1], bufferHeight, key.shadow);
      shown = true;
      return true;
    },
    dispose() {
      clear();
      for (const surface of Object.values(surfaces)) surface.dispose();
    },
  };
}
