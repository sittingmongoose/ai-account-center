import * as THREE from 'three';
import { applyMotion, defaultEye, defaults } from '../../../hologram/eye.js';
import { createStage } from '../../../hologram/stage.js';
import { exhibit } from './samples.js';

const parameters = { ...defaults, mode: 'duo', auto: true, tabletop: true, angle: 134.06 };
const edgeSeats = [-1, 1].flatMap(x => [-1, 1].flatMap(y => [-1, 1].map(z =>
  applyMotion(parameters, { x: x * 1000, y: y * 1000, z: z * 1000 }, true))));
const seats = [defaultEye(parameters), ...edgeSeats];
const phases = [[1, 0], [1, 6], [1, 12], [1, 24], [1, 38], [.4, 6], [.8, 12]];

function sharedEdges(geometry) {
  const { index, attributes: { position }, drawRange } = geometry;
  const end = Math.min(index?.count ?? position.count, drawRange.start + drawRange.count);
  const keys = new Map();
  const edges = new Map();
  function corner(id) {
    if (!keys.has(id)) keys.set(id, [position.getX(id), position.getY(id), position.getZ(id)].join(','));
    return keys.get(id);
  }
  for (let i = drawRange.start; i + 2 < end; i += 3) {
    const triangle = index ? [index.getX(i), index.getX(i + 1), index.getX(i + 2)] : [i, i + 1, i + 2];
    const points = triangle.map(corner);
    if (new Set(points).size !== 3) continue;
    for (let j = 0; j < 3; j++) {
      const k = (j + 1) % 3;
      const forward = points[j] < points[k];
      const pair = forward ? [triangle[j], triangle[k]] : [triangle[k], triangle[j]];
      const key = forward ? points[j] + '|' + points[k] : points[k] + '|' + points[j];
      if (!edges.has(key)) edges.set(key, { forward: [], reverse: [] });
      edges.get(key)[forward ? 'forward' : 'reverse'].push(pair);
    }
  }
  const pairs = new Map();
  let boundary = 0, ambiguous = 0;
  for (const { forward, reverse } of edges.values()) {
    if (forward.length !== reverse.length) boundary++;
    if (forward.length + reverse.length > 2) ambiguous++;
    if (forward.length !== 1 || reverse.length !== 1) continue;
    for (let k = 0; k < 2; k++) {
      const [a, b] = [forward[0][k], reverse[0][k]].sort((x, y) => x - y);
      pairs.set(a + ':' + b, [a, b]);
    }
  }
  return { ...sampledEnds([...pairs.values()]), closed: edges.size > 0 && boundary === 0, ambiguous, corners: keys.size };
}

function sampledEnds(pairs) {
  const rows = new Map();
  const row = id => {
    if (!rows.has(id)) rows.set(id, rows.size);
    return rows.get(id);
  };
  const ends = Uint32Array.from(pairs.flat(), row);
  const vertices = [...rows.keys()];
  while (vertices.length % 3) vertices.push(vertices.at(-1));
  return { ends, vertices, separate: pairs.filter(([a, b]) => a !== b).length };
}

function probeGeometry(source, vertices) {
  const geometry = new THREE.BufferGeometry();
  for (const [name, attribute] of Object.entries(source.attributes)) {
    if (attribute.isInstancedBufferAttribute) {
      geometry.setAttribute(name, attribute);
      continue;
    }
    const array = attribute.isInterleavedBufferAttribute ? attribute.data.array : attribute.array;
    const stride = attribute.isInterleavedBufferAttribute ? attribute.data.stride : attribute.itemSize;
    const offset = attribute.isInterleavedBufferAttribute ? attribute.offset : 0;
    const sampled = new array.constructor(vertices.length * attribute.itemSize);
    vertices.forEach((id, row) => {
      for (let axis = 0; axis < attribute.itemSize; axis++)
        sampled[row * attribute.itemSize + axis] = array[id * stride + offset + axis];
    });
    geometry.setAttribute(name, new THREE.BufferAttribute(sampled, attribute.itemSize, attribute.normalized));
  }
  return geometry;
}

const uploads = geometry => Object.entries(geometry.attributes).map(([name, attribute]) => [name, attribute, (attribute.data ?? attribute).version]);

function sameEnds(clip, left, right) {
  for (let k = 0; k < 4; k++) if (!Number.isFinite(clip[left + k]) || clip[left + k] !== clip[right + k]) return false;
  return true;
}

function projections() {
  const renderer = new THREE.WebGLRenderer({ antialias: false, powerPreference: 'high-performance' });
  renderer.setSize(1, 1, false);
  renderer.debug.onShaderError = (gl, program, vertex, fragment) => {
    throw Error([gl.getProgramInfoLog(program), gl.getShaderInfoLog(vertex), gl.getShaderInfoLog(fragment)].filter(Boolean).join(' '));
  };
  const gl = renderer.getContext();
  const scene = new THREE.Scene();
  const linked = new WeakSet();
  const programLink = gl.linkProgram.bind(gl);
  gl.linkProgram = program => {
    const vertex = gl.getAttachedShaders(program).find(shader => gl.getShaderParameter(shader, gl.SHADER_TYPE) === gl.VERTEX_SHADER);
    if (vertex && gl.getShaderSource(vertex).includes('testWarpClip')) {
      gl.transformFeedbackVaryings(program, ['testWarpClip'], gl.INTERLEAVED_ATTRIBS);
      linked.add(program);
    }
    programLink(program);
  };
  const feedback = gl.createTransformFeedback();
  const buffer = gl.createBuffer();
  let clips = new Float32Array(), slot = null;
  function reserve(floats) {
    if (floats <= clips.length) return;
    clips = new Float32Array(floats);
    gl.bindBuffer(gl.TRANSFORM_FEEDBACK_BUFFER, buffer);
    gl.bufferData(gl.TRANSFORM_FEEDBACK_BUFFER, clips.byteLength, gl.STREAM_READ);
    gl.bindBuffer(gl.TRANSFORM_FEEDBACK_BUFFER, null);
  }
  function readClips(floats) {
    if (floats) {
      gl.bindBuffer(gl.TRANSFORM_FEEDBACK_BUFFER, buffer);
      gl.getBufferSubData(gl.TRANSFORM_FEEDBACK_BUFFER, 0, clips, 0, floats);
      gl.bindBuffer(gl.TRANSFORM_FEEDBACK_BUFFER, null);
    }
    const error = gl.getError();
    if (error) throw Error('Warp vertex capture returned WebGL error ' + error);
  }
  for (const method of ['drawArrays', 'drawArraysInstanced']) {
    const original = gl[method].bind(gl);
    gl[method] = (mode, start, count, instances = 1) => {
      if (!linked.has(gl.getParameter(gl.CURRENT_PROGRAM))) throw Error('Warp probe did not link transform feedback');
      if (slot.drawn || count * instances * 4 !== slot.floats) throw Error('Missing warp vertices for ' + slot.name);
      slot.drawn = true;
      gl.bindTransformFeedback(gl.TRANSFORM_FEEDBACK, feedback);
      gl.bindBufferRange(gl.TRANSFORM_FEEDBACK_BUFFER, 0, buffer, slot.start * 4, slot.floats * 4);
      gl.enable(gl.RASTERIZER_DISCARD);
      gl.beginTransformFeedback(mode);
      original(mode, start, count, ...(method === 'drawArraysInstanced' ? [instances] : []));
      gl.endTransformFeedback();
      gl.disable(gl.RASTERIZER_DISCARD);
      gl.bindBufferBase(gl.TRANSFORM_FEEDBACK_BUFFER, 0, null);
      gl.bindTransformFeedback(gl.TRANSFORM_FEEDBACK, null);
    };
  }
  const materials = new Map();
  function getMaterial(material) {
    const key = JSON.stringify([material.vertexShader, material.glslVersion, material.defines]);
    if (!materials.has(key)) {
      const source = material.vertexShader.replace(/\/\*[\s\S]*?\*\/|\/\/[^\n]*/g, ' ');
      const entry = [...source.matchAll(/\bvoid\s+main\s*\(\s*(?:void\s*)?\)\s*\{/g)].at(-1);
      if (!entry) throw Error('Warp probe did not find the vertex entry point');
      const probe = material.clone();
      probe.vertexShader = source.slice(0, entry.index) + 'void testWarpMain() {' + source.slice(entry.index + entry[0].length) +
        '\nout highp vec4 testWarpClip; void main() { testWarpMain(); testWarpClip = gl_Position; }';
      probe.fragmentShader = material.glslVersion ? 'out vec4 testColor; void main() { testColor = vec4(1.); }' : 'void main() { gl_FragColor = vec4(1.); }';
      probe.depthTest = probe.depthWrite = false;
      materials.set(key, probe);
    }
    const sample = materials.get(key);
    sample.uniforms = material.uniforms;
    sample.uniformsNeedUpdate = true;
    return sample;
  }
  const samples = new Map();
  function getGeometry(source, vertices) {
    const uploaded = uploads(source), kept = samples.get(source);
    if (kept?.vertices === vertices && kept.uploaded.length === uploaded.length
      && kept.uploaded.every((entry, i) => entry.every((value, k) => value === uploaded[i][k]))) return kept.geometry;
    kept?.geometry.dispose();
    const geometry = probeGeometry(source, vertices);
    samples.set(source, { vertices, uploaded, geometry });
    return geometry;
  }
  function capture(node, camera, vertices) {
    const geometry = getGeometry(node.geometry, vertices);
    const material = getMaterial(node.material);
    const mesh = node.isInstancedMesh ? new THREE.InstancedMesh(geometry, material, 0) : new THREE.Mesh(geometry, material);
    if (node.isInstancedMesh) {
      mesh.count = node.count;
      mesh.instanceMatrix = node.instanceMatrix;
      mesh.instanceColor = node.instanceColor;
    }
    mesh.matrixWorldAutoUpdate = false;
    mesh.matrixWorld.copy(node.matrixWorld);
    mesh.frustumCulled = false;
    mesh.layers.mask = node.layers.mask;
    scene.add(mesh);
    try {
      renderer.render(scene, camera);
      if (!slot.drawn) throw Error('Missing warp vertices for ' + node.name);
    } finally {
      scene.remove(mesh);
    }
  }
  function compared({ ends, vertices }, { start, count }) {
    let splits = 0, first = null;
    for (let instance = 0; instance < count; instance++) {
      const base = start / 4 + instance * vertices.length;
      for (let i = 0; i < ends.length; i += 2) {
        const left = (base + ends[i]) * 4, right = (base + ends[i + 1]) * 4;
        if (sameEnds(clips, left, right)) continue;
        splits++;
        first ??= { instance, a: vertices[ends[i]], b: vertices[ends[i + 1]], left: [...clips.subarray(left, left + 4)], right: [...clips.subarray(right, right + 4)] };
      }
    }
    return { comparisons: ends.length / 2 * count, splits, first };
  }
  function inspect(parts, camera) {
    let floats = 0;
    const slots = parts.map(({ node, edges: { vertices } }) => {
      const count = node.isInstancedMesh ? node.count : 1;
      const own = { name: node.name, start: floats, count, floats: vertices.length * count * 4, drawn: false };
      floats += own.floats;
      return own;
    });
    reserve(floats);
    for (const [i, { node, edges }] of parts.entries()) if (slots[i].floats) {
      slot = slots[i];
      capture(node, camera, edges.vertices);
    }
    readClips(floats);
    return parts.map(({ edges }, i) => compared(edges, slots[i]));
  }
  function dispose() {
    for (const material of materials.values()) material.dispose();
    for (const { geometry } of samples.values()) geometry.dispose();
    gl.deleteTransformFeedback(feedback);
    gl.deleteBuffer(buffer);
    renderer.dispose();
    renderer.forceContextLoss();
  }
  return { inspect, dispose };
}

export function witness() {
  const probe = projections();
  const geometry = new THREE.BoxGeometry();
  const node = new THREE.Mesh(geometry, new THREE.ShaderMaterial({
    uniforms: { amplitude: { value: 0 } },
    vertexShader: 'uniform float amplitude; void main() { vec3 p = position; p.x += amplitude * normal.y; gl_Position = projectionMatrix * modelViewMatrix * vec4(p,1.); }',
  }));
  const camera = new THREE.PerspectiveCamera(45, 1, .1, 100);
  camera.position.z = 5;
  camera.updateMatrixWorld();
  const edges = sharedEdges(geometry);
  try {
    const [valid] = probe.inspect([{ node, edges }], camera);
    node.material.uniforms.amplitude.value = .125;
    const [cracked] = probe.inspect([{ node, edges }], camera);
    return { closed: edges.closed, valid, cracked };
  } finally {
    probe.dispose();
    geometry.dispose();
    node.material.dispose();
  }
}

export async function sweep(kind) {
  const canvas = document.createElement('canvas');
  canvas.style.cssText = 'display:block;width:626px;height:890px';
  document.body.append(canvas);
  const priorHinge = globalThis.aacNativeHinge;
  globalThis.aacNativeHinge = { nativeScale: 1.5 };
  const loaded = [];
  const BrowserImage = window.Image;
  window.Image = class extends BrowserImage {
    set src(value) { super.src = value; loaded.push(this.decode()); }
    get src() { return super.src; }
  };
  const prototype = THREE.Object3D.prototype;
  const before = prototype.onBeforeRender;
  const passes = new Map();
  prototype.onBeforeRender = function (renderer, scene, camera, ...args) {
    if (this.isScene && renderer.domElement === canvas && camera.isPerspectiveCamera && (camera.layers.mask === 1 || camera.layers.mask === 3))
      passes.set(camera.layers.mask, { scene, camera });
    return before.call(this, renderer, scene, camera, ...args);
  };
  const stage = createStage(canvas, () => {}, () => { throw Error('Warp stage texture failed'); });
  const probe = projections();
  const chart = exhibit(kind);
  const topology = new WeakMap();
  const rows = new Map();
  try {
    stage.resize();
    stage.set(chart, chart.items[0].id, 'cinematic', true, 'entry');
    await Promise.all(loaded);
    for (const [progress, clock] of phases) {
      for (const seat of seats) {
        passes.clear();
        stage.frame({ ...parameters, seat }, seat, progress, clock, true, 60, { angle: 0, inspect: false });
        if (passes.size !== 2) throw Error('Expected both folded pane views');
        for (const { scene, camera } of passes.values()) {
          const parts = [];
          scene.traverseVisible(node => {
            const material = node.material;
            if (!node.isMesh || !material?.isShaderMaterial || !material.depthTest || !material.depthWrite || material.transparent ||
              material.side === THREE.BackSide || !node.layers.test(camera.layers) || !node.geometry.attributes.position) return;
            const geometry = node.geometry;
            const stamp = [geometry.drawRange.start, geometry.drawRange.count, geometry.index?.version, geometry.attributes.position.version].join(':');
            let stored = topology.get(geometry);
            if (stored?.stamp !== stamp) {
              stored = { stamp, value: sharedEdges(geometry) };
              topology.set(geometry, stored);
            }
            parts.push({ node, edges: stored.value });
          });
          for (const [i, verdict] of probe.inspect(parts, camera).entries()) {
            const { node, edges } = parts[i];
            if (!rows.has(node)) rows.set(node, { name: node.name, closedCases: 0, openCases: 0, corners: 0, compared: 0, splitCandidates: 0, ambiguousEdges: 0, splits: 0, closedSplits: 0, first: null });
            const row = rows.get(node);
            row.corners = Math.max(edges.corners, row.corners);
            row.compared += verdict.comparisons;
            row.splitCandidates += edges.separate * (node.isInstancedMesh ? node.count : 1);
            row.ambiguousEdges = Math.max(row.ambiguousEdges, edges.ambiguous);
            row[edges.closed ? 'closedCases' : 'openCases']++;
            row.splits += verdict.splits;
            if (edges.closed) {
              row.closedSplits += verdict.splits;
              if (verdict.first && !row.first) row.first = { ...verdict.first, progress, clock, seat, layers: camera.layers.mask };
            }
          }
        }
      }
    }
    return { seats, phases, rows: [...rows.values()] };
  } finally {
    probe.dispose();
    stage.dispose();
    prototype.onBeforeRender = before;
    window.Image = BrowserImage;
    globalThis.aacNativeHinge = priorHinge;
    canvas.remove();
  }
}
