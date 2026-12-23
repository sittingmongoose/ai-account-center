import * as THREE from 'three';
import { calibrationModel } from '../../../../ios-app/Renderer/instrument.js';
import { defaults, defaultEye } from '../../../hologram/eye.js';
import { craft } from '../../../hologram/worlds/craft.js';
import { finishMaterial } from '../../../hologram/worlds/sculpture.js';
import { openPage } from './locations.js';

const settled = 500;
const seat = defaultEye();
const folded = { mode: 'duo', auto: true, tabletop: true, seat, angle: 125, bendRadius: 3.1 * 360 / (55 * Math.PI) };
const close = { control: { inspect: true } };
const views = [
  ...[.5, 6.7, 15.4, 23.9, 47.5, 88.8].map(clock => ({ name: 'wide', clock })),
  ...[{ x: -45 }, { x: 45 }, { y: 190 }, { y: 370 }].map((eye, i) => ({ name: 'wide, leaning', clock: 13.3 + i, eye })),
  ...[{ angle: -.5 }, { angle: .5 }, { lift: 1 }, { spread: 1 }].map((control, i) => ({ name: 'wide, turned', clock: 41.3 + i, control })),
  ...[52.4, 58.2, 71.3].map(clock => ({ name: 'close', clock, ...close })),
  ...[6.2, 39.1].map(clock => ({ name: 'folded', clock, config: folded })),
  ...[33.3, 44.1].map(clock => ({ name: 'folded, close', clock, config: folded, ...close })),
];

function withoutNumber(gl, width, height) {
  const light = new Float32Array(4 * width * height), found = [];
  gl.readPixels(0, 0, width, height, gl.RGBA, gl.FLOAT, light);
  for (let i = 0; i < light.length; i += 4) {
    if (!Number.isFinite(light[i] + light[i + 1] + light[i + 2] + light[i + 3])) found.push([i / 4 % width, Math.floor(i / 4 / width)]);
  }
  return found;
}

export async function worldLight(kind) {
  let pictures, found;
  const page = openPage(kind, 'display:block;width:960px;height:600px', scene => {
    scene.onAfterRender = renderer => {
      const target = renderer.getRenderTarget();
      if (target?.texture.type !== THREE.HalfFloatType) return;
      pictures++;
      found.push(...withoutNumber(gl, target.width, target.height));
    };
  });
  const { stage, gl } = page;
  function draw({ clock, config, eye, control }) {
    pictures = 0;
    found = [];
    if (!stage.frame({ ...defaults, ...config }, { ...seat, ...eye }, 1, clock, true, settled, { angle: 0, lift: 0, spread: 0, ...control })) throw Error('No picture');
  }
  try {
    await page.ready(clock => draw({ clock }));
    const rows = views.map(({ name, ...view }) => {
      draw(view);
      return { name, clock: view.clock, close: stage.inspected, pictures, pixels: found.length, first: found[0] };
    });
    if (page.failed || gl.getError() || gl.isContextLost()) throw Error('The scene failed');
    return rows;
  } finally {
    page.close();
  }
}

function shellAround(center, tilt, attributes) {
  const shell = new THREE.IcosahedronGeometry(10, 12).scale(-1, 1, 1), { position, normal } = shell.attributes;
  const inward = new THREE.Vector3(), aside = new THREE.Vector3();
  for (let i = 0; i < position.count; i++) {
    inward.fromBufferAttribute(position, i).normalize().negate();
    aside.set(inward.z, 0, -inward.x).addScalar(1e-3).cross(inward).normalize();
    normal.setXYZ(i, ...inward.multiplyScalar(Math.cos(tilt)).addScaledVector(aside, Math.sin(tilt)));
  }
  for (const [name, values] of Object.entries(attributes)) {
    const filled = Float32Array.from({ length: position.count * values.length }, (_, i) => values[i % values.length]);
    shell.setAttribute(name, new THREE.BufferAttribute(filled, values.length));
  }
  return shell.translate(...center);
}

export function paintLight(tilt) {
  const renderer = new THREE.WebGLRenderer(), gl = renderer.getContext(), size = 512;
  const target = new THREE.WebGLRenderTarget(size, size, { type: THREE.HalfFloatType });
  const even = new THREE.DataTexture(new Float32Array([.5, .5, .5, 1]), 1, 1, THREE.RGBAFormat, THREE.FloatType);
  even.needsUpdate = true;
  const kit = { textures: { acquire: () => even } };
  const white = [1, 1, 1], center = [0, 50, 0];
  const hull = { paint: [.5, .5, .5], finish: [4, 0, 255] };
  const calibration = calibrationModel();
  const paints = {
    craft: [craft('Craft', undefined, { sun: [0, 1, 0], key: white, sky: white, ground: white }).material,
      { tint: [.5, .5, .5, -1], veil: [1, 1, 0], axle: [0, 0, 0, 0] }],
    ship: [finishMaterial(kit, 'PORT', { hullPose: { value: new THREE.Matrix4() }, radar: { value: new THREE.Vector2(1, 0) } }), hull],
    chalet: [finishMaterial(kit, 'SNOW'), hull],
    instrument: [calibration.scene.children.at(-1).material, { finish: [3.2], station: [0] }],
  };
  const camera = new THREE.PerspectiveCamera(100, 1, 1, 100), scene = new THREE.Scene();
  camera.position.set(...center);
  renderer.setRenderTarget(target);
  try {
    return Object.entries(paints).map(([name, [material, attributes]]) => {
      const shell = new THREE.Mesh(shellAround(center, tilt, attributes), material);
      shell.frustumCulled = false;
      scene.add(shell);
      renderer.setClearColor(0, 0);
      renderer.clear();
      renderer.render(scene, camera);
      const light = new Float32Array(4 * size * size);
      gl.readPixels(0, 0, size, size, gl.RGBA, gl.FLOAT, light);
      scene.remove(shell);
      shell.geometry.dispose();
      return { name, painted: light.filter((value, i) => i % 4 === 3 && value !== 0).length, pixels: withoutNumber(gl, size, size).length, error: gl.getError() };
    });
  } finally {
    calibration.dispose();
    renderer.dispose();
    renderer.forceContextLoss();
  }
}
