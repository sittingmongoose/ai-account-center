import * as THREE from 'three';
import { createStage } from '../../../../hologram/stage.js';
import { defaults, limitOffset } from '../../../../hologram/eye.js';
import { reflections } from '../../../../hologram/worlds/mirror.js';
import { exhibit } from '../samples.js';
import { cachedSurface, coverageKind, drawnRanges, opaqueDepthSurface } from '../../../geometry/culled-surfaces.mjs';

const width = 626, height = 890;
const viewport = new THREE.Vector4();
let stage, canvas, renderer, scope, calls, images, frameOutput, meshKeys, wantedCull, controlBox;
const marked = new Map();
const gates = new Map();
let drawIds = new Map();
let topologyCache = new WeakMap();
let reverseControlWinding = false;

export function seatGrid() {
  const axes = Object.keys({ x: 0, y: 0, z: 0 }).map(axis => {
    const middle = defaults['eye' + axis.toUpperCase()];
    const low = middle + limitOffset(defaults, axis, -Infinity);
    const high = middle + limitOffset(defaults, axis, Infinity);
    return [low, (low + high) / 2, high];
  });
  return [{ x: defaults.eyeX, y: defaults.eyeY, z: defaults.eyeZ },
    ...axes[0].flatMap(x => axes[1].flatMap(y => axes[2].map(z => ({ x, y, z }))))];
}

function keyFor(node) {
  let key = meshKeys.get(node);
  if (key !== undefined) return key;
  key = meshKeys.size;
  meshKeys.set(node, key);
  return key;
}

function taggedMaterial(original, instances, includeDiscarded) {
  const variants = marked.get(original) ?? new Map();
  const key = original.side + ':' + (instances ? 'instanced' : 'single') + (includeDiscarded ? ':uncut' : ':trimmed');
  if (variants.has(key)) return variants.get(key);
  marked.set(original, variants);
  const tagged = original.clone();
  const annotate = shader => {
    const value = instances ? 'float(gl_InstanceID)' : '0.';
    const declaration = 'flat varying float aacCoverageInstance;\n';
    const begin = /void\s+main\s*\(\s*\)\s*\{/;
    const end = /}(\s*)$/;
    if (!begin.test(shader.vertexShader) || !end.test(shader.fragmentShader)) throw Error('The GPU coverage tag cannot locate shader entry points');
    shader.vertexShader = declaration + shader.vertexShader.replace(begin, entry => entry + 'aacCoverageInstance=' + value + ';');
    if (includeDiscarded) shader.fragmentShader = shader.fragmentShader.replace(/\bdiscard\s*;/g, '{}');
    shader.fragmentShader = declaration + shader.fragmentShader.replace(end,
      'gl_FragColor=vec4(gl_FrontFacing?23.:29.,mod(aacCoverageInstance,256.),floor(aacCoverageInstance/256.),1.);}$1');
  };
  if (original.isShaderMaterial) {
    tagged.uniforms = original.uniforms;
    annotate(tagged);
  } else {
    tagged.onBeforeCompile = (shader, current) => {
      original.onBeforeCompile(shader, current);
      annotate(shader);
    };
    tagged.customProgramCacheKey = () => original.customProgramCacheKey() + ':coverage:' + key;
  }
  variants.set(key, tagged);
  return tagged;
}

function gatedMaterial(original, gate, side) {
  const key = original.id + ':' + side;
  let material = gates.get(key);
  if (!material) {
    material = original.clone();
    const uniforms = { aacGate: { value: null }, aacGateOrigin: { value: new THREE.Vector2() } };
    const definition = 'uniform sampler2D aacGate;\nuniform vec2 aacGateOrigin;\n';
    const facing = '!gl_FrontFacing';
    const predicate = 'if (' + facing + ' && texelFetch(aacGate,ivec2(gl_FragCoord.xy-aacGateOrigin),0).r<.5) discard;';
    const inject = source => {
      const end = /}(\s*)$/;
      if (!end.test(source)) throw Error('The coverage filter cannot locate the end of the shader entry point');
      return definition + source.replace(end, predicate + '}$1');
    };
    if (original.isShaderMaterial) {
      material.uniforms = { ...original.uniforms, ...uniforms };
      material.fragmentShader = inject(original.fragmentShader);
    } else {
      material.onBeforeCompile = (shader, current) => {
        original.onBeforeCompile(shader, current);
        Object.assign(shader.uniforms, uniforms);
        shader.fragmentShader = inject(shader.fragmentShader);
      };
      material.customProgramCacheKey = () => original.customProgramCacheKey() + ':visible-coverage:' + side;
    }
    gates.set(key, { material, uniforms });
  }
  const { material: current, uniforms } = gates.get(key);
  uniforms.aacGate.value = gate.texture;
  uniforms.aacGateOrigin.value.set(gate.x, gate.y);
  current.uniformsNeedUpdate = true;
  return current;
}

function topology({ boundary, sameDir, nonManifold, duplicates, volume }) {
  return { boundary, sameDir, nonManifold, duplicates, volume };
}

export function topologyOf(node) {
  const ranges = drawnRanges(node).filter(range => opaqueDepthSurface(range.material));
  return cachedSurface(node.geometry, ranges, topologyCache, topology);
}

function observe(current, scene, camera) {
  if (camera.isOrthographicCamera || !camera.isPerspectiveCamera) return;
  if (!renderer) {
    renderer = current;
    renderer.debug.onShaderError = (gl, program, vertex, fragment) => {
      throw Error('Coverage shader failed: ' + [gl.getProgramInfoLog(program), gl.getShaderInfoLog(vertex), gl.getShaderInfoLog(fragment)].filter(Boolean).join(' | '));
    };
    const gl = renderer.getContext();
    for (const method of ['drawArrays', 'drawElements', 'drawArraysInstanced', 'drawElementsInstanced']) {
      const draw = gl[method];
      gl[method] = function (...args) {
        if (wantedCull === null && !reverseControlWinding) return draw.apply(gl, args);
        const winding = reverseControlWinding ? gl.getParameter(gl.FRONT_FACE) : null;
        const disable = wantedCull === false && gl.isEnabled(gl.CULL_FACE);
        if (winding !== null) gl.frontFace(winding === gl.CW ? gl.CCW : gl.CW);
        if (disable) gl.disable(gl.CULL_FACE);
        try {
          return draw.apply(gl, args);
        } finally {
          if (disable) gl.enable(gl.CULL_FACE);
          if (winding !== null) gl.frontFace(winding);
        }
      };
    }
    const base = renderer.renderBufferDirect;
    renderer.renderBufferDirect = (camera, scene, geometry, material, node, group) => {
      if (scope?.camera !== camera) return base.call(renderer, camera, scene, geometry, material, node, group);
      const eligible = node.isMesh && opaqueDepthSurface(material);
      const key = eligible ? keyFor(node) : -1;
      const id = eligible ? key + ':' + (group?.start ?? '-') : '';
      if (eligible) drawIds.set(id, node);
      if (scope.inspect && eligible) {
        const index = geometry.index ?? geometry.attributes.position;
        const range = geometry.drawRange;
        const first = Math.max(0, range.start, group?.start ?? 0);
        const end = Math.min(index.count, range.start + range.count, (group?.start ?? 0) + (group?.count ?? Infinity));
        if (end - first >= 3) {
          calls.push({
            key, id, name: node.name, pass: scope.pass, first, count: end - first,
            instances: node.isInstancedMesh ? node.count : geometry.isInstancedBufferGeometry ? geometry.instanceCount : 1,
            side: material.side, cpuUnverifiable: coverageKind(node, material), topology: topologyOf(node),
          });
        }
      }
      if ((scope.hidden?.includes(id)) && (!scope.onlyPass || scope.onlyPass === scope.pass)) return;
      const enableBoth = scope.open === id && scope.onlyPass === scope.pass;
      if (enableBoth && scope.gate) material = gatedMaterial(material, scope.gate, material.side);
      if (scope.tag === id && scope.onlyPass === scope.pass) {
        const hasInstances = !!(node.isInstancedMesh || geometry.isInstancedBufferGeometry);
        const tagged = taggedMaterial(material, hasInstances, !!scope.includeDiscarded);
        tagged.uniformsNeedUpdate = material.uniformsNeedUpdate;
        material = tagged;
      }
      wantedCull = enableBoth ? false : null;
      reverseControlWinding = !!scope.reverseControl && node === controlBox;
      try {
        return base.call(renderer, camera, scene, geometry, material, node, group);
      } finally {
        wantedCull = null;
        reverseControlWinding = false;
      }
    };
  }
  if (current !== renderer || !frameOutput) return;
  scope = { ...frameOutput, camera, pass: camera.layers.isEnabled(reflections) ? 'mirror' : 'pane-' + frameOutput.panes++ };
  if (scope.control && scope.pass === 'mirror' && !controlBox) {
    const distance = Math.max(3, camera.near * 4);
    const edge = .45 * distance * Math.tan(THREE.MathUtils.degToRad(camera.fov) / 2);
    const materials = [0x487ea4, 0xa42f18, 0x3d9a2e, 0xac8421, 0x702694, 0x26aca2]
      .map(color => new THREE.MeshBasicMaterial({ color }));
    controlBox = new THREE.Mesh(new THREE.BoxGeometry(edge, edge, edge), materials);
    controlBox.position.copy(camera.localToWorld(new THREE.Vector3(0, 0, -distance)));
    controlBox.layers.set(reflections);
    controlBox.updateMatrixWorld();
    scene.add(controlBox);
  }
}

function readPixels(gl, x, y, width, height) {
  const format = gl.getParameter(gl.IMPLEMENTATION_COLOR_READ_FORMAT);
  const type = gl.getParameter(gl.IMPLEMENTATION_COLOR_READ_TYPE);
  if (format !== gl.RGBA) throw Error('Unsupported RGBA readback format ' + format);
  const ArrayType = type === gl.HALF_FLOAT ? Uint16Array : type === gl.FLOAT ? Float32Array : Uint8Array;
  const rgba = new ArrayType(width * height * 4);
  gl.readPixels(x, y, width, height, format, type, rgba);
  const error = gl.getError();
  if (error) throw Error('Pixel readback failed ' + error);
  const bits = rgba instanceof Float32Array ? new Uint32Array(rgba.buffer) : rgba;
  return { data: rgba, bits };
}

function after(current, scene, camera) {
  if (scope?.camera !== camera || current !== renderer) return;
  if (scope.capture && (!scope.onlyPass || scope.onlyPass === scope.pass)) {
    current.getCurrentViewport(viewport);
    const gl = current.getContext();
    const { x, y, z, w } = viewport;
    const pixels = readPixels(gl, x, y, z, w);
    images.set(scope.pass, { x, y, width: z, height: w, determinant: camera.matrixWorld.determinant(), ...pixels });
  }
  scope = null;
}

export async function setup(kind) {
  const proto = THREE.Object3D.prototype;
  const before = proto.onBeforeRender, priorAfter = proto.onAfterRender;
  proto.onBeforeRender = function (...args) {
    before.apply(this, args);
    if (this.isScene) observe(...args);
  };
  proto.onAfterRender = function (...args) {
    if (this.isScene) after(...args);
    priorAfter.apply(this, args);
  };
  globalThis.aacNativeHinge = { nativeScale: 1.5 };
  const original = globalThis.Image;
  const pending = [];
  globalThis.Image = class extends original {
    set src(value) { super.src = value; pending.push(this.decode()); }
    get src() { return super.src; }
  };
  try {
    canvas = document.createElement('canvas');
    canvas.style.cssText = 'display:block;width:' + width + 'px;height:' + height + 'px';
    document.body.append(canvas);
    stage = createStage(canvas, () => {}, () => { throw Error('Could not load stage graphics'); });
    const chart = exhibit(kind);
    stage.set(chart, chart.items[0].id, 'cinematic', true, 'entry');
    stage.resize();
    await Promise.all(pending);
  } finally {
    globalThis.Image = original;
  }
  meshKeys = new Map();
  wantedCull = null;
  drawIds = new Map();
  topologyCache = new WeakMap();
  controlBox = null;
  return () => {
    stage.dispose();
    canvas.remove();
    for (const variants of marked.values()) for (const material of variants.values()) material.dispose();
    marked.clear();
    for (const { material } of gates.values()) material.dispose();
    gates.clear();
    controlBox?.geometry.dispose();
    for (const material of controlBox?.material ?? []) material.dispose();
    controlBox = null;
    proto.onBeforeRender = before;
    proto.onAfterRender = priorAfter;
    renderer = null;
  };
}

function draw(witness, output, frames = 1) {
  const { seat, clock, angle, turn, inspect } = witness;
  frameOutput = output ? { ...output, panes: 0 } : null;
  const options = { ...defaults, mode: 'duo', tabletop: true, angle, seat };
  for (let i = 0; i < frames; i++) {
    if (frameOutput) frameOutput.panes = 0;
    stage.frame(options, seat, 1, clock, true, 60, { angle: turn, inspect });
  }
  frameOutput = null;
}

function recorded(witness, overrides) {
  images = new Map();
  draw(witness, { ...overrides, capture: true });
  if (overrides.finish) {
    const gl = renderer.getContext();
    const { drawingBufferWidth: width, drawingBufferHeight: height } = gl;
    images.finished = { width, height, ...readPixels(gl, 0, 0, width, height) };
  }
  return images;
}

function changed(a, b, offset) {
  return a[offset] !== b[offset] || a[offset + 1] !== b[offset + 1] || a[offset + 2] !== b[offset + 2] || a[offset + 3] !== b[offset + 3];
}

function compare(before, after, hidden) {
  if (!before || !after || !hidden || before.width !== after.width || before.height !== after.height
    || before.width !== hidden.width || before.height !== hidden.height)
    throw Error('The same render target region was not captured in all three frames');
  let affected = 0, background = 0, original = 0, otherColor = 0;
  for (let i = 0; i < before.data.length; i += 4) {
    const fromBackground = !changed(before.bits, hidden.bits, i);
    if (!fromBackground) original++;
    if (!changed(before.bits, after.bits, i)) continue;
    affected++;
    if (fromBackground) background++;
    else otherColor++;
  }
  return { affected, background, original, otherColor };
}

function tagValue(target, offset) {
  const value = target[offset];
  if (!(target instanceof Uint16Array) || value === 0) return value;
  const exponent = (value >> 10) & 31;
  return (1 + (value & 1023) / 1024) * 2 ** (exponent - 15);
}

function confirmed(before, after, hidden, tagged, uncut) {
  const instances = new Set();
  const backgroundMask = new Uint8Array(before.width * before.height);
  let taggedBackground = 0, unclassifiedBackground = 0, taggedOverdraw = 0, authoredCutout = 0;
  const front = tagged.data instanceof Uint16Array ? 0x4dc0 : 23;
  const back = tagged.data instanceof Uint16Array ? 0x4f40 : 29;
  const added = back;
  const retained = front;
  for (let i = 0; i < before.data.length; i += 4) {
    if (!changed(before.bits, after.bits, i)) continue;
    const background = !changed(before.bits, hidden.bits, i);
    const marker = tagged.data[i] === added;
    if (background && marker && uncut?.data[i] === retained) authoredCutout++;
    else if (background && marker) {
      taggedBackground++;
      backgroundMask[i / 4] = 255;
    }
    else if (background) unclassifiedBackground++;
    else if (marker) taggedOverdraw++;
    if (marker) instances.add(tagValue(tagged.data, i + 1) + 256 * tagValue(tagged.data, i + 2));
  }
  return { taggedBackground, taggedOverdraw, unclassifiedBackground, authoredCutout,
    affectedInstances: [...instances].sort((a, b) => a - b), backgroundMask };
}

function gatedCoverage(witness, id, pass, before, finished, mask) {
  const texture = new THREE.DataTexture(mask, before.width, before.height, THREE.RedFormat);
  texture.needsUpdate = true;
  let filtered;
  try {
    filtered = recorded(witness, { open: id, onlyPass: pass, finish: true, gate: { texture, x: before.x, y: before.y } });
  } finally {
    texture.dispose();
  }
  const raw = filtered.get(pass);
  let rawInside = 0, rawOutside = 0;
  for (let i = 0; i < mask.length; i++) {
    if (!changed(before.bits, raw.bits, i * 4)) continue;
    if (mask[i]) rawInside++;
    else rawOutside++;
  }
  return {
    pixels: compare(finished, filtered.finished, finished).affected,
    rawInside, rawOutside,
  };
}

export function audit(witness, mirrorControl = false) {
  draw(witness, null, 31);
  calls = [];
  const reference = recorded(witness, { inspect: true, control: mirrorControl, finish: true });
  const repeated = recorded(witness, { finish: true });
  if (compare(reference.finished, repeated.finished, reference.finished).affected) throw Error('Repeated finished renders differ');
  const eyes = calls;
  const candidates = new Map();
  for (const draw of eyes) {
    if (draw.side !== THREE.DoubleSide && (!mirrorControl || draw.key === meshKeys.get(controlBox))) {
      candidates.set(draw.id + ':' + draw.pass, draw);
    }
  }
  const repeats = [...reference].map(([pass, captured]) => ({
    pass, changed: compare(captured, repeated.get(pass), captured).affected, determinant: captured.determinant,
  }));
  if (repeats.some(row => row.changed)) throw Error('Repeated target renders differ: ' + JSON.stringify(repeats));
  const issues = [];
  const controls = [];
  for (const call of candidates.values()) {
    const { key, id, pass } = call;
    const before = reference.get(pass);
    const after = recorded(witness, { open: id, onlyPass: pass }).get(pass);
    const hidden = recorded(witness, { hidden: [id], onlyPass: pass }).get(pass);
    const measured = compare(before, after, hidden);
    if (controlBox && key === meshKeys.get(controlBox)) controls.push({ ...call, ...measured });
    else if (measured.affected) {
      const tagged = recorded(witness, { open: id, onlyPass: pass, tag: id }).get(pass);
      const node = drawIds.get(id);
      const materials = Array.isArray(node.material) ? node.material : [node.material];
      const discards = materials.some(material => /\bdiscard\b/.test(material.fragmentShader ?? ''));
      const uncut = discards && measured.background
        ? recorded(witness, { tag: id, onlyPass: pass, includeDiscarded: true }).get(pass) : null;
      const { backgroundMask, ...classification } = confirmed(before, after, hidden, tagged, uncut);
      const display = classification.taggedBackground
        ? gatedCoverage(witness, id, pass, before, reference.finished, backgroundMask) : null;
      issues.push({ ...call, ...measured, ...classification, display });
    }
  }
  let reversedWindingPixels = null;
  if (mirrorControl && controlBox) {
    const normal = reference.get('mirror');
    const reversed = recorded(witness, { reverseControl: true, onlyPass: 'mirror' }).get('mirror');
    reversedWindingPixels = compare(normal, reversed, normal).affected;
    controlBox.removeFromParent();
    controlBox.geometry.dispose();
    for (const material of controlBox.material) material.dispose();
    meshKeys.delete(controlBox);
    controlBox = null;
  }
  return { draws: eyes, audited: candidates.size, repeats, controls, reversedWindingPixels, issues };
}
