import { Vector3 } from 'three';
import { openPage } from './locations.js';
import { desktopConfig, desktopTrajectory } from './parallax.js';
import { reel } from './samples.js';

const spacing = .0005;
const eastRidge = { bearing: .375, elevation: .024, columns: 190, rows: 41 };

function sampleRidge(gl, camera, uniforms) {
  const w = gl.drawingBufferWidth, h = gl.drawingBufferHeight;
  const rgba = new Uint8Array(4 * w * h);
  gl.readPixels(0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, rgba);
  const ray = new Vector3();
  const outward = uniforms.horizonRays.value.clone().invert();
  const { bearing, elevation, columns, rows } = eastRidge;
  const samples = [];
  for (let j = 0; j < rows; j++) {
    const altitude = elevation + j * spacing - uniforms.horizon.value;
    for (let i = 0; i < columns; i++) {
      const yaw = bearing + i * spacing - uniforms.capeTurn.value;
      ray.set(Math.sin(yaw), Math.tan(altitude), -Math.cos(yaw)).applyMatrix3(outward).add(camera.position).project(camera);
      const x = Math.floor(w * (1 + ray.x) / 2), y = Math.floor(h * (1 + ray.y) / 2);
      if (x < 0 || x >= w || y < 0 || y >= h) throw Error('East ridge outside the view');
      const k = 4 * (x + w * y);
      samples.push(rgba.subarray(k, k + 3));
    }
  }
  return samples;
}

const difference = (a, b) => Math.max(Math.abs(a[0] - b[0]), Math.abs(a[1] - b[1]), Math.abs(a[2] - b[2]));
const percentile = (values, p) => values.sort((a, b) => a - b)[Math.floor(p * values.length)];
const compare = (a, b, p) => percentile(a.map((pixel, i) => difference(pixel, b[i])), p);

function relief(samples) {
  const fine = [], broad = [];
  const { columns } = eastRidge;
  const span = Math.round(.006 / spacing);
  for (const [i, pixel] of samples.entries()) {
    if (i % columns) fine.push(difference(pixel, samples[i - 1]));
    if (i >= columns) fine.push(difference(pixel, samples[i - columns]));
    if (i % columns >= span) broad.push(difference(pixel, samples[i - span]));
  }
  return { fineP99: percentile(fine, .99), broadP95: percentile(broad, .95), broadMedian: percentile(broad, .5) };
}

export async function headlandSamples() {
  let sky, camera;
  const page = openPage('heat', 'display:block;width:960px;height:624px', (scene, passes) => {
    sky = scene.children.find(node => node.isMesh && node.material.uniforms?.capeTurn);
    camera = passes[0].camera;
  });
  delete globalThis.aacNativeHinge;
  const { stage, gl, readings } = page;
  const { poses } = desktopTrajectory();
  const { clock } = reel.scenes.find(s => s.kind === 'heat');
  function draw(pose, inspect, delta) {
    if (!stage.frame(desktopConfig, poses[pose].eye, 1, clock, true, delta, { angle: 0, inspect })) throw Error('Atlantic frame rejected');
  }
  function capture(pose) {
    draw(pose, true, 500);
    draw(pose, true, 0);
    const samples = sampleRidge(gl, camera, sky.material.uniforms);
    if (page.failed || gl.getError() || gl.isContextLost()) throw Error('Atlantic render failed');
    return samples;
  }
  try {
    await page.ready(() => draw('neutral', false, 0));
    const frames = [];
    for (const hour of [0, 6, 12, 17, 18, 0]) {
      stage.inspected = false;
      const item = readings.items.find(item => item.row === readings.items.at(-1).row && item.col === hour);
      stage.set(readings, item.id, 'cinematic', true, 'selection');
      draw('neutral', false, 500);
      const near = capture('near'), neutral = capture('neutral');
      frames.push({ hour, near, neutral });
    }
    const [midnight, dawn, , sunset] = frames;
    return {
      views: frames.map(({ hour, near, neutral }) => ({
        hour, near: relief(near), neutral: relief(neutral), leanP99: compare(near, neutral, .99),
      })),
      reversedLightMedian: compare(dawn.near, sunset.near, .5),
      exactReturn: midnight.near.every((pixel, i) => !difference(pixel, frames.at(-1).near[i])),
    };
  } finally {
    page.close();
  }
}
