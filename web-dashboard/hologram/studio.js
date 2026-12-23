import * as THREE from 'three';
import { supportsHdr } from './optics.js';
import { paneShadow } from './pane-shadows.js';

function lightBank(renderer) {
  const studio = new THREE.Scene();
  const center = new THREE.Vector3(0, 18, 26);
  studio.background = new THREE.Color(0x080f18);
  const practical = new THREE.DirectionalLight(0xf6e3c6, 3.2);
  practical.position.set(-66, 86, 59);
  studio.add(practical, new THREE.HemisphereLight(0xd3e7ff, 0x4a6e89, 0.9));
  const cards = new THREE.PlaneGeometry(1, 1);
  const lenses = [];
  function source(x, y, z, width, height, tilt, tint, intensity) {
    const light = new THREE.MeshBasicMaterial({
      color: new THREE.Color(tint).multiplyScalar(intensity),
      toneMapped: false,
    });
    lenses.push(light);
    const softbox = new THREE.Mesh(cards, light);
    softbox.scale.set(width, height, 1);
    softbox.position.set(x, y, z);
    softbox.lookAt(0, 0, 0);
    softbox.rotateZ(tilt);
    softbox.position.add(center);
    studio.add(softbox);
  }

  source(-7, 9, 3, 10, 4, -0.46, 0xffefda, 4.2);
  source(-7.7, 4.5, 2, 10, 0.32, -0.42, 0xfff2e9, 14);
  source(-8, -0.1, -1.8, 1.8, 11, 0.23, 0x628dba, 2.8);
  source(-8, 1, -3.7, 0.31, 11, 0.23, 0xbdeaff, 8);
  source(5, 10, -6, 8, 1.6, 0.32, 0x93c8ff, 7);
  source(9, 0.9, -2.8, 3, 12, -0.32, 0x6884cd, 1.12);
  source(9, 1.5, 2.5, 1.2, 12, -0.15, 0xffbd76, 4.1);
  source(8.7, 1.6, 4.1, 0.21, 13, -0.15, 0xfff6dc, 9);
  source(0, 6.8, 9, 12, 5.8, 0.3, 0xc0ddff, 0.32);
  source(-1.5, -4.2, 9.9, 11, 0.56, 0.04, 0xd7ecff, 1.7);
  source(-1, -3.2, -8.7, 14, 0.5, -0.09, 0x48b0ee, 1.4);
  source(0, -7.8, 0, 21, 21, 0, 0x5374af, 0.065);
  const generator = new THREE.PMREMGenerator(renderer);
  try {
    return generator.fromScene(studio, 0, 0.1, 320, { size: 256, position: center });
  } finally {
    cards.dispose();
    for (const lens of lenses) lens.dispose();
    generator.dispose();
  }
}

export function keyLight() {
  const key = new THREE.DirectionalLight(0xfff1db, 4.85);
  key.position.set(-82, 35, -24);
  key.target.position.set(0, 0, 23);
  key.castShadow = true;
  key.shadow.mapSize.set(1024, 1024);
  Object.assign(key.shadow.camera, { left: -55, right: 55, top: 59, bottom: -55, near: 8, far: 198 });
  key.shadow.camera.updateProjectionMatrix();
  key.shadow.normalBias = 0.042;
  key.shadow.bias = -0.00016;
  key.shadow.radius = 2.15;
  return key;
}

export function paneKeyPosition(key) {
  return key.target.position.clone().addScaledVector(paneShadow.light, paneShadow.reach);
}

export function shadowInputs(lights) {
  const previous = [];
  let index, changed, cacheable;
  function track(value) {
    if (previous[index] !== value) {
      previous[index] = value;
      changed = true;
    }
    index++;
  }
  function matrix(value) {
    for (let i = 0; i < 16; i++) track(value.elements[i]);
  }
  function buffer(attribute) {
    track(attribute?.id);
    track(attribute?.version);
  }
  function caster(node) {
    if (!node.castShadow || node === lights.key) return;
    const { geometry, material, instanceMatrix } = node;
    track(node.id);
    if (!node.isMesh || node.isSkinnedMesh || node.isBatchedMesh || node.morphTargetInfluences ||
        node.customDepthMaterial || node.onBeforeShadow !== THREE.Object3D.prototype.onBeforeShadow ||
        node.onAfterShadow !== THREE.Object3D.prototype.onAfterShadow || Array.isArray(material) ||
        material.displacementMap || material.alphaTest || material.alphaToCoverage || material.wireframe ||
        material.clipShadows || !geometry.attributes.position?.isBufferAttribute) {
      cacheable = false;
      return;
    }
    track(node.layers.mask);
    track(material.visible);
    track(material.shadowSide);
    track(material.side);
    matrix(node.matrixWorld);
    track(geometry.id);
    track(geometry.drawRange.start);
    track(geometry.drawRange.count);
    buffer(geometry.attributes.position);
    buffer(geometry.index);
    track(geometry.instanceCount);
    track(node.count);
    buffer(instanceMatrix);
    track(node.frustumCulled);
    const bounds = node.boundingSphere === undefined ? geometry.boundingSphere : node.boundingSphere;
    track(bounds?.center?.x);
    track(bounds?.center?.y);
    track(bounds?.center?.z);
    track(bounds?.radius);
  }
  return (scene, camera, dirty) => {
    const { key } = lights;
    index = 0;
    cacheable = true;
    changed = !key.shadow.map;
    matrix(key.matrixWorld);
    matrix(key.target.matrixWorld);
    matrix(key.shadow.camera.projectionMatrix);
    const up = key.shadow.camera.up;
    track(up.x);
    track(up.y);
    track(up.z);
    track(key.shadow.mapSize.x);
    track(key.shadow.mapSize.y);
    track(key.shadow.camera.layers.mask);
    const start = index;
    scene.traverseVisible(caster);
    if (index !== start) track(camera.layers.mask);
    if (!cacheable || index !== previous.length) changed = true;
    previous.length = cacheable ? index : 0;
    return changed || dirty && index !== start;
  };
}

export function lightScene(scene, renderer, lights) {
  const reflection = supportsHdr(renderer) ? lightBank(renderer) : null;
  scene.environment = reflection?.texture ?? null;
  scene.environmentIntensity = 0.84;
  const key = keyLight();
  const back = new THREE.DirectionalLight(0x77b8ff, 1.84);
  back.position.set(18, -15, 68);
  const fill = new THREE.HemisphereLight(0xe9f4ff, 0x1f68c5, reflection ? 0.18 : 1.38);
  if (!reflection) {
    const rim = new THREE.DirectionalLight(0x8ee4ff, 1.75);
    rim.position.set(-22, 6, -52);
    scene.add(rim);
  }
  scene.add(key, key.target, back, fill);
  if (lights) {
    const rest = key.position.clone();
    const facing = paneKeyPosition(key);
    lights.key = key;
    lights.aim = onPanes => {
      const wanted = onPanes ? facing : rest;
      if (key.position.equals(wanted)) return false;
      key.position.copy(wanted);
      key.updateMatrixWorld();
      return true;
    };
  }
  return reflection;
}
