import assert from 'node:assert/strict';
import * as THREE from 'three';
import { foldedWorld } from './hologram-fold.mjs';
import { controlsHidden, laptop, phone } from './hologram-flights.mjs';
import { caption } from '../../hologram/inscription.js';
import { defaults } from '../../hologram/projection.js';

const advance = ch => /[MW]/u.test(ch) ? .99 : /[mw@]/u.test(ch) ? .88 : /[\p{Lu}%]/u.test(ch) ? .7 : /[iljtfr]/u.test(ch) ? .34 : /[.,:·' ]/u.test(ch) ? .26 : .59;

export function proportionalInk(t) {
  const previous = Object.getOwnPropertyDescriptor(globalThis, 'document');
  t.after(() => {
    if (previous) Object.defineProperty(globalThis, 'document', previous);
    else delete globalThis.document;
  });
  const drawn = [];
  Object.defineProperty(globalThis, 'document', { configurable: true, value: { createElement() {
    const lines = [];
    const ctx = {
      font: '', shadowBlur: 0, beginPath() {}, roundRect() {}, fill() {}, strokeText() {},
      measureText(text) {
        const px = Number(/ ([\d.]+)px /.exec(this.font)[1]);
        return { width: Array.from(text).reduce((sum, ch) => sum + advance(ch), 0) * px };
      },
      fillText(text, x, y, room) {
        const line = { text, x, y, room, align: this.textAlign, width: this.measureText(text).width, pixels: Number(/ ([\d.]+)px /.exec(this.font)[1]) };
        lines.push(line);
        drawn.push(line);
      },
      drawImage(source, x, y) { lines.push(...source.lines.map(line => ({ ...line, x: line.x + x, y: line.y + y }))); },
      getImageData: (x, y, width, height) => ({ data: new Uint8ClampedArray(4 * width * height).fill(255) }),
    };
    return { width: 0, height: 0, lines, getContext: () => ctx };
  } } });
  return drawn;
}

const flat = { ...defaults, mode: 'flat' }, viewer = { x: 0, y: 260, z: 350 };
const glass = (width, height) => ({ width, height, top: 64, bottom: height - 90, bufferWidth: 3 * width, bufferHeight: 3 * height });
export const phonePositions = {
  'half folded Duo': [phone, glass(669, 951)],
  'closed Duo': [flat, glass(466, 678)],
  'closed Duo on its side': [flat, glass(678, 466)],
  'open Duo': [flat, glass(669, 951)],
  'open Duo on its side': [flat, glass(951, 669)],
  iPhone: [flat, glass(402, 874)],
};
export const windows = { 'Mac window': [laptop, controlsHidden], 'measured browser window': [{ ...laptop, tabletop: false }, controlsHidden] };

const apart = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1]);
const seen = node => !node || node.visible && seen(node.parent);
const span = (points, axis) => [Math.min(...points.map(p => p[axis])), Math.max(...points.map(p => p[axis]))];
const sides = corners => corners.map((from, i) => {
  const to = corners[(i + 1) % corners.length], length = apart(from, to) || 1;
  return [(to[1] - from[1]) / length, (from[0] - to[0]) / length];
});
const shadow = (corners, [x, y]) => {
  const along = corners.map(corner => corner[0] * x + corner[1] * y);
  return [Math.min(...along), Math.max(...along)];
};
const cover = (one, other, slack) => [...sides(one), ...sides(other)].every(axis => {
  const [a, b] = shadow(one, axis), [c, d] = shadow(other, axis);
  return Math.min(b, d) - Math.max(a, c) > slack;
});

export function posed(t, chart, [config, pane], chosen = 0) {
  const { stage, scene, display, size, passes } = foldedWorld(t, chart, chosen, 'cinematic', {}, undefined, caption);
  Object.assign(size, pane);
  stage.resize();
  return { scene, display, size, passes, show({ turn = 0, closeup = 0, clock = 46 }) {
    const draw = () => stage.frame(config, config.seat ?? viewer, 1, clock, true, 0, { inspect: closeup > 0, angle: THREE.MathUtils.degToRad(turn) });
    draw();
    stage.entryPose = { ...stage.entryPose, inspection: { progress: closeup, target: closeup > 0 ? 1 : 0, sea: 0, opening: false } };
    draw();
    scene.updateMatrixWorld(true);
  } };
}

export function printed(t, chart, glass, chosen = 0) {
  const { scene, display, size, passes, show } = posed(t, chart, glass, chosen);
  const ray = new THREE.Raycaster(), way = new THREE.Vector3();
  const hides = (scenery, { position }) => place => {
    ray.set(position, way.copy(place).sub(position).normalize());
    ray.far = position.distanceTo(place);
    return scenery.some(mesh => {
      const hits = [];
      THREE.Mesh.prototype.raycast.call(mesh, ray, hits);
      return hits.length > 0;
    });
  };
  return ({ behind, ...pose } = {}) => {
    show(pose);
    const scenery = behind ? scene.getObjectsByProperty('name', behind) : [];
    assert.ok(!behind || scenery.length > 0, `${behind} is not in the scene`);
    const signs = [], hidden = hides(scenery, passes()[0].camera);
    scene.traverse(node => {
      const image = node.isMesh && node.material.map?.image;
      if (!image?.lines?.length || node.material.opacity < .3 || !seen(node)) return;
      const { width, height } = node.geometry.parameters;
      const place = (x, y) => node.localToWorld(new THREE.Vector3((x / image.width - .5) * width, (.5 - y / image.height) * height, 0));
      const spot = (...at) => {
        const [u, v] = display(place(...at));
        return [u * size.width, v * size.height];
      };
      const lines = image.lines.map(({ text, x, y, width: wide, pixels, align }) => {
        const left = align === 'left' ? x : align === 'right' ? x - wide : x - wide / 2, middle = left + wide / 2;
        const ends = [[left, -.36], [left + wide, -.36], [left + wide, .36], [left, .36]].map(([at, share]) => [at, y + share * pixels]);
        const corners = ends.map(end => spot(...end));
        return { text, points: apart(spot(middle, y - pixels / 2), spot(middle, y + pixels / 2)), corners, across: span(corners, 0), down: span(corners, 1), hidden: ends.some(end => hidden(place(...end))) };
      });
      signs.push({ sign: node.parent, lines });
    });
    return signs;
  };
}

export function assertReadable(signs, { least, where, size, top = 0, bottom = size.height, whole = () => true }) {
  assert.ok(signs.length > 0, `${where}: no sign is shown`);
  const lines = signs.flatMap(({ sign, lines }) => lines.map(line => ({ sign, ...line })));
  for (const { sign, text, points, across, down } of lines) {
    assert.ok(points >= least - .05, `${where}: "${text}" is ${points.toFixed(1)} points high`);
    assert.ok(!text.endsWith('…'), `${where}: "${text}" is cut off`);
    assert.ok(!whole(sign) || across[0] >= 0 && across[1] <= size.width && down[0] >= top && down[1] <= bottom, `${where}: "${text}" leaves the glass`);
  }
  lines.forEach((line, i) => lines.slice(i + 1).forEach(other => {
    assert.ok(!cover(line.corners, other.corners, .5), `${where}: "${line.text}" lies on "${other.text}"`);
  }));
}
