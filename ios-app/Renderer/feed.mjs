import * as THREE from 'three';
import { mirrorCamera } from '../../web-dashboard/hologram/worlds/mirror.js';
import { programFor } from './programs.js';
import { stormResolver } from './volume.js';

export const SIZES = { record: 144, layout: 16, field: 24, slot: 8, chain: 16, pass: 328, patch: 136, override: 176, transform: 136 };
const STABLE_MAGIC = 0x31434141;
const FRAME_MAGIC = 0x32434141;
const VERSION = 2;
const INVALID_INDEX = 0xFFFFFFFF;
const TYPE_CODE = { float: 0, int: 1, vec2: 2, vec3: 3, vec4: 4, mat3: 5, mat4: 6 };
const SLOT_WORDS = { float: 1, int: 1, vec2: 2, vec3: 3, vec4: 4, mat3: 9, mat4: 16 };
const CONTEXT = {
  projectionMatrix: 1, viewMatrix: 2, modelMatrix: 3, modelViewMatrix: 4,
  normalMatrix: 5, cameraPosition: 6, aacProjectionOffset: 7, aacViewportHeight: 8, aacPaneSize: 11,
};
const RESOLVER_CONTEXT = {
  ...CONTEXT, atlasTransform: 9, atlasLimits: 10,
};
const defaultRender = THREE.Object3D.prototype.onBeforeRender;
const MIRROR_P10 = -3000.5 / 2999.5;
const MIRROR_P14 = -3000.0 / 2999.5;
const RAD_HALF = Math.PI / 360;
const DEG_2 = 360 / Math.PI;

const K_FLOAT = 0;
const K_OPACITY = 1;
const K_INT = 2;
const K_VEC2 = 3;
const K_VEC3 = 4;
const K_COLOR = 5;
const K_TINT = 6;
const K_VEC4 = 7;
const K_MAT4 = 8;
const K_MAT3 = 9;
const K_ARR_VEC2 = 10;
const K_ARR_VEC3 = 11;
const K_ARR_VEC4 = 12;
const K_ARR_COLOR = 13;
const K_GENERIC = 14;

function align8(v) { return (v + 7) & ~7; }

function byNodeMatType(a, b) {
  const at = a.node.type, bt = b.node.type;
  if (at !== bt) return at < bt ? -1 : 1;
  const am = a.material.type, bm = b.material.type;
  return am < bm ? -1 : am > bm ? 1 : 0;
}

function joinSections(headerWords, sections) {
  let total = 64;
  const offsets = [];
  for (let i = 0; i < sections.length; i++) {
    total = align8(total);
    offsets.push(total);
    total += sections[i].byteLength;
  }
  const blob = new Uint8Array(total);
  const head = new DataView(blob.buffer, 0, 64);
  for (let i = 0; i < headerWords.length; i++) head.setUint32(i * 4, headerWords[i] >>> 0, true);
  head.setUint32(40, total, true);
  for (let i = 0; i < sections.length; i++) blob.set(sections[i], offsets[i]);
  return blob;
}

function vectorComps(value) {
  if (value == null) return 0;
  if (value.isColor) return 3;
  if (value.isVector2) return 2;
  if (value.isVector3) return 3;
  if (value.isVector4) return 4;
  if (typeof value === 'object' && 'x' in value) return value.w !== undefined ? 4 : value.z !== undefined ? 3 : 2;
  return 0;
}

function writeVector(f32, offset, value) {
  if (value.isColor) {
    f32[offset] = value.r;
    f32[offset + 1] = value.g;
    f32[offset + 2] = value.b;
  } else {
    f32[offset] = value.x;
    f32[offset + 1] = value.y;
    if (value.z !== undefined) f32[offset + 2] = value.z;
    if (value.w !== undefined) f32[offset + 3] = value.w;
  }
}

function slotWordsFor(type, count) {
  return count > 1 ? count * 4 : SLOT_WORDS[type];
}

function packGenericValue(v, f32, u32, off, type, count, label) {
  if (v == null) throw Error('Missing uniform ' + label);
  if (count > 1) {
    u32.fill(0, off, off + count * 4);
    const stride = type === 'float' ? 1 : +type.at(-1);
    const list = typeof v[0] !== 'number';
    for (let i = 0; i < count; i++) {
      const base = off + i * 4;
      if (list && v[i]) writeVector(f32, base, v[i]);
      else for (let j = 0; j < stride; j++) f32[base + j] = v[i * stride + j] ?? 0;
    }
    return;
  }
  if (type === 'float') { f32[off] = v; return; }
  if (type === 'int') { u32[off] = v; return; }
  if (type === 'mat4') { f32.set(v.elements, off); return; }
  if (type === 'mat3') {
    const m = v.elements;
    f32[off] = m[0]; f32[off + 1] = m[1]; f32[off + 2] = m[2];
    f32[off + 3] = m[3]; f32[off + 4] = m[4]; f32[off + 5] = m[5];
    f32[off + 6] = m[6]; f32[off + 7] = m[7]; f32[off + 8] = m[8];
    return;
  }
  const comps = type === 'vec2' ? 2 : type === 'vec3' ? 3 : 4;
  if (Array.isArray(v) || ArrayBuffer.isView(v)) {
    for (let i = 0; i < comps; i++) f32[off + i] = v[i];
  } else {
    writeVector(f32, off, v);
  }
}

function packSlot(slot, f32, u32, off) {
  const kind = slot.kind;
  if (kind === K_FLOAT) {
    const v = slot.src.value;
    if (v == null) throw Error('Missing uniform ' + slot.label);
    f32[off] = v;
    return;
  }
  if (kind === K_OPACITY) {
    const v = slot.src.opacity;
    if (v == null) throw Error('Missing uniform ' + slot.label);
    f32[off] = v;
    return;
  }
  if (kind === K_TINT) {
    const c = slot.src.color;
    if (c == null) throw Error('Missing uniform ' + slot.label);
    f32[off] = c.r; f32[off + 1] = c.g; f32[off + 2] = c.b;
    return;
  }
  const v = slot.src.value;
  if (v == null) throw Error('Missing uniform ' + slot.label);
  if (kind === K_VEC4) {
    if (v.x !== undefined) { f32[off] = v.x; f32[off + 1] = v.y; f32[off + 2] = v.z; f32[off + 3] = v.w; return; }
  } else if (kind === K_VEC3) {
    if (v.x !== undefined) { f32[off] = v.x; f32[off + 1] = v.y; f32[off + 2] = v.z; return; }
  } else if (kind === K_COLOR) {
    if (v.isColor) { f32[off] = v.r; f32[off + 1] = v.g; f32[off + 2] = v.b; return; }
  } else if (kind === K_VEC2) {
    if (v.x !== undefined) { f32[off] = v.x; f32[off + 1] = v.y; return; }
  } else if (kind === K_MAT4) {
    f32.set(v.elements, off);
    return;
  } else if (kind === K_INT) {
    u32[off] = v;
    return;
  } else if (kind === K_MAT3) {
    const m = v.elements;
    f32[off] = m[0]; f32[off + 1] = m[1]; f32[off + 2] = m[2];
    f32[off + 3] = m[3]; f32[off + 4] = m[4]; f32[off + 5] = m[5];
    f32[off + 6] = m[6]; f32[off + 7] = m[7]; f32[off + 8] = m[8];
    return;
  } else if (kind === K_ARR_VEC3) {
    const n = slot.count;
    if (typeof v[0] !== 'number') {
      let o = off;
      for (let i = 0; i < n; i++) {
        const p = v[i];
        if (p) { f32[o] = p.x; f32[o + 1] = p.y; f32[o + 2] = p.z; f32[o + 3] = 0; }
        else { f32[o] = 0; f32[o + 1] = 0; f32[o + 2] = 0; f32[o + 3] = 0; }
        o += 4;
      }
      return;
    }
  } else if (kind === K_ARR_VEC2) {
    const n = slot.count;
    if (typeof v[0] !== 'number') {
      let o = off;
      for (let i = 0; i < n; i++) {
        const p = v[i];
        if (p) { f32[o] = p.x; f32[o + 1] = p.y; f32[o + 2] = 0; f32[o + 3] = 0; }
        else { f32[o] = 0; f32[o + 1] = 0; f32[o + 2] = 0; f32[o + 3] = 0; }
        o += 4;
      }
      return;
    }
  } else if (kind === K_ARR_VEC4) {
    const n = slot.count;
    if (typeof v[0] !== 'number') {
      let o = off;
      for (let i = 0; i < n; i++) {
        const p = v[i];
        if (p) { f32[o] = p.x; f32[o + 1] = p.y; f32[o + 2] = p.z; f32[o + 3] = p.w; }
        else { f32[o] = 0; f32[o + 1] = 0; f32[o + 2] = 0; f32[o + 3] = 0; }
        o += 4;
      }
      return;
    }
  } else if (kind === K_ARR_COLOR) {
    const n = slot.count;
    if (typeof v[0] !== 'number') {
      let o = off;
      for (let i = 0; i < n; i++) {
        const p = v[i];
        if (p) { f32[o] = p.r; f32[o + 1] = p.g; f32[o + 2] = p.b; f32[o + 3] = 0; }
        else { f32[o] = 0; f32[o + 1] = 0; f32[o + 2] = 0; f32[o + 3] = 0; }
        o += 4;
      }
      return;
    }
  }
  packGenericValue(v, f32, u32, off, slot.type, slot.count, slot.label);
}

function classifySlot(src, isBasic, basicName, type, count, label) {
  if (isBasic) return basicName === 'tint' ? K_TINT : K_OPACITY;
  const v = src.value;
  if (v == null) throw Error('Missing uniform ' + label);
  if (count > 1) {
    if (typeof v[0] !== 'number' && v[0]) {
      if (v[0].isColor) return K_ARR_COLOR;
      if (type === 'vec2' && v[0].x !== undefined) return K_ARR_VEC2;
      if (type === 'vec3' && v[0].x !== undefined) return K_ARR_VEC3;
      if (type === 'vec4' && v[0].x !== undefined) return K_ARR_VEC4;
    }
    return K_GENERIC;
  }
  if (type === 'float') return K_FLOAT;
  if (type === 'int') return K_INT;
  if (type === 'mat4') return K_MAT4;
  if (type === 'mat3') return K_MAT3;
  if (Array.isArray(v) || ArrayBuffer.isView(v)) return K_GENERIC;
  if (v.isColor) return K_COLOR;
  if (type === 'vec2') return K_VEC2;
  if (type === 'vec3') return K_VEC3;
  if (type === 'vec4') return K_VEC4;
  return K_GENERIC;
}

function writtenCompsFor(value, type, count, label) {
  if (value == null) throw Error('Missing uniform ' + label);
  if (count > 1) {
    const list = typeof value[0] !== 'number';
    if (!list) return type === 'float' ? 1 : +type.at(-1);
    return value[0] ? vectorComps(value[0]) : (type === 'float' ? 1 : +type.at(-1));
  }
  if (type === 'float' || type === 'int') return 1;
  if (type === 'mat4') return 16;
  if (type === 'mat3') return 9;
  if (Array.isArray(value) || ArrayBuffer.isView(value)) return +type.at(-1);
  const got = vectorComps(value);
  const want = +type.at(-1);
  if (got !== want) throw Error('Unsupported uniform shape ' + label + ' writes ' + got + ' components into ' + type);
  return got;
}

function snapshotSharedSlot(sl) {
  const k = sl.kind;
  if (k === K_FLOAT || k === K_INT) return sl.src.value;
  if (k === K_OPACITY) return sl.src.opacity;
  if (k === K_TINT) { const c = sl.src.color; return [c.r, c.g, c.b]; }
  const v = sl.src.value;
  if (v == null) return null;
  if (k === K_VEC2 && v.x !== undefined) return [v.x, v.y];
  if (k === K_VEC3 && v.x !== undefined) return [v.x, v.y, v.z];
  if (k === K_VEC4 && v.x !== undefined) return [v.x, v.y, v.z, v.w];
  if (k === K_COLOR && v.isColor) return [v.r, v.g, v.b];
  if ((k === K_MAT4 || k === K_MAT3) && v.elements) return v.elements.slice();
  if (Array.isArray(v) || ArrayBuffer.isView(v)) {
    if (typeof v[0] === 'number') return Array.from(v);
    return v.map(p => !p ? null : p.isColor ? [p.r, p.g, p.b] : p.w !== undefined ? [p.x, p.y, p.z, p.w] : p.z !== undefined ? [p.x, p.y, p.z] : [p.x, p.y]);
  }
  return v;
}

function restoreSharedSlot(sl, saved) {
  const k = sl.kind;
  if (k === K_FLOAT || k === K_INT) {
    if (sl.src.value !== saved) {
      const desc = Object.getOwnPropertyDescriptor(sl.src, 'value');
      if (!desc || desc.writable || desc.set) sl.src.value = saved;
    }
    return;
  }
  if (k === K_OPACITY) { if (sl.src.opacity !== saved) sl.src.opacity = saved; return; }
  if (k === K_TINT) { sl.src.color.setRGB(saved[0], saved[1], saved[2]); return; }
  const v = sl.src.value;
  if (v == null || saved == null) return;
  if (k === K_VEC2 && v.x !== undefined) { v.x = saved[0]; v.y = saved[1]; return; }
  if (k === K_VEC3 && v.x !== undefined) { v.x = saved[0]; v.y = saved[1]; v.z = saved[2]; return; }
  if (k === K_VEC4 && v.x !== undefined) { v.x = saved[0]; v.y = saved[1]; v.z = saved[2]; v.w = saved[3]; return; }
  if (k === K_COLOR && v.isColor) { v.r = saved[0]; v.g = saved[1]; v.b = saved[2]; return; }
  if ((k === K_MAT4 || k === K_MAT3) && v.elements) {
    for (let i = 0; i < saved.length; i++) v.elements[i] = saved[i];
    return;
  }
  if (Array.isArray(v) || ArrayBuffer.isView(v)) {
    if (typeof v[0] === 'number') { for (let i = 0; i < saved.length; i++) v[i] = saved[i]; return; }
    for (let i = 0; i < saved.length; i++) {
      const p = v[i], s = saved[i];
      if (!p || !s) continue;
      if (p.isColor) { p.r = s[0]; p.g = s[1]; p.b = s[2]; }
      else { p.x = s[0]; p.y = s[1]; if (p.z !== undefined) p.z = s[2]; if (p.w !== undefined) p.w = s[3]; }
    }
  }
}

let bindingRevision = 0;
let coldVersionRev = 0;
let coldPropRev = 0;
let coldUnifRev = 0;
let nextFeedId = 1;
const MULTI_FEED = -1;
const signals = new WeakMap();
const versionWatch = new WeakMap();
const propWatch = new WeakMap();

function listen(target, key) {
  if (!target) return false;
  const keys = signals.get(target);
  if (keys?.has(key)) return true;
  const desc = Object.getOwnPropertyDescriptor(target, key);
  if (!desc || !desc.writable || !desc.configurable || !Object.hasOwn(desc, 'value')) return false;
  let current = desc.value;
  Object.defineProperty(target, key, {
    get() { return current; },
    set(next) {
      if (next !== current) {
        current = next;
        bindingRevision++;
      }
    },
    configurable: true,
    enumerable: desc.enumerable,
  });
  if (keys) keys.add(key);
  else signals.set(target, new Set([key]));
  return true;
}

function watchProp(obj, key, feedId, revKind) {
  if (!obj) return null;
  let map = propWatch.get(obj);
  let meta = map?.get(key);
  if (meta) {
    if (meta.owner === 0) meta.owner = feedId;
    else if (meta.owner !== feedId) meta.owner = MULTI_FEED;
    return meta;
  }
  const desc = Object.getOwnPropertyDescriptor(obj, key);
  if (!desc || !desc.writable || !desc.configurable || !Object.hasOwn(desc, 'value')) return null;
  let current = desc.value;
  meta = { owner: feedId, hot: false, dirty: false, unwrapped: false, writes: 0, enumerable: desc.enumerable, obj, key };
  Object.defineProperty(obj, key, {
    get() { return current; },
    set(next) {
      if (!Object.is(next, current)) {
        current = next;
        meta.dirty = true;
        if (!meta.hot || meta.owner === MULTI_FEED) {
          if (revKind === 1) coldPropRev++;
          else coldUnifRev++;
        }
      } else if (!meta.hot && meta.owner > 0 && ++meta.writes === 3) {
        meta.dirty = true;
        if (revKind === 1) coldPropRev++;
        else coldUnifRev++;
      }
    },
    configurable: true,
    enumerable: desc.enumerable,
  });
  if (!map) { map = new Map(); propWatch.set(obj, map); }
  map.set(key, meta);
  return meta;
}

function unwrapProp(meta, feedId) {
  if (!meta || meta.unwrapped || meta.owner !== feedId) return false;
  const cur = meta.obj[meta.key];
  Object.defineProperty(meta.obj, meta.key, {
    value: cur,
    writable: true,
    configurable: true,
    enumerable: meta.enumerable,
  });
  meta.unwrapped = true;
  meta.hot = true;
  return true;
}

function watchAllProps(pairs, feedId, revKind, bag) {
  const metas = [];
  let canCold = true;
  for (let i = 0; i < pairs.length; i += 2) {
    const m = watchProp(pairs[i], pairs[i + 1], feedId, revKind);
    if (!m) { canCold = false; continue; }
    bag.push(m);
    metas.push(m);
    if (m.unwrapped || (m.hot && m.owner === feedId)) canCold = false;
  }
  return { canCold, metas };
}

function watchVersion(obj, feedId) {
  let meta = versionWatch.get(obj);
  if (meta) {
    if (meta.owner === 0) meta.owner = feedId;
    else if (meta.owner !== feedId) meta.owner = MULTI_FEED;
    return meta;
  }
  const desc = Object.getOwnPropertyDescriptor(obj, 'version');
  if (!desc || !desc.writable || !desc.configurable || !Object.hasOwn(desc, 'value')) return null;
  let current = desc.value;
  meta = { owner: feedId, hot: false, unwrapped: false, enumerable: desc.enumerable };
  Object.defineProperty(obj, 'version', {
    get() { return current; },
    set(next) {
      if (next !== current) {
        current = next;
        if (!meta.hot || meta.owner === MULTI_FEED) coldVersionRev++;
      }
    },
    configurable: true,
    enumerable: desc.enumerable,
  });
  versionWatch.set(obj, meta);
  return meta;
}

function unwrapHotVersion(obj, meta) {
  if (!meta || meta.unwrapped) return;
  const cur = obj.version;
  Object.defineProperty(obj, 'version', {
    value: cur,
    writable: true,
    configurable: true,
    enumerable: meta.enumerable,
  });
  meta.unwrapped = true;
  meta.hot = true;
}

function computeFastSphere(src) {
  if (src.isInstancedMesh) {
    const g = src.geometry;
    const im = src.instanceMatrix;
    const count = src.count;
    if (!g || !im || im.isInterleavedBufferAttribute || count <= 0) {
      src.computeBoundingSphere();
      return;
    }
    if (g.boundingSphere === null) computeFastSphere(g);
    const gbs = g.boundingSphere;
    if (!gbs || gbs.radius < 0) {
      src.computeBoundingSphere();
      return;
    }
    const gc = gbs.center;
    const gcx = gc.x, gcy = gc.y, gcz = gc.z, gr = gbs.radius, grSq = gr * gr;
    const zeroC = gcx === 0 && gcy === 0 && gcz === 0;
    const arr = im.array;
    let rx = 0, ry = 0, rz = 0, rr = -1, rrSq = -1;
    for (let i = 0, o = 0; i < count; i++, o += 16) {
      let sx, sy, sz;
      const m0 = arr[o], m1 = arr[o + 1], m2 = arr[o + 2];
      const m4 = arr[o + 4], m5 = arr[o + 5], m6 = arr[o + 6];
      const m8 = arr[o + 8], m9 = arr[o + 9], m10 = arr[o + 10];
      if (zeroC && arr[o + 15] === 1) {
        sx = arr[o + 12] + 0; sy = arr[o + 13] + 0; sz = arr[o + 14] + 0;
      } else {
        const w = 1 / (arr[o + 3] * gcx + arr[o + 7] * gcy + arr[o + 11] * gcz + arr[o + 15]);
        sx = (m0 * gcx + m4 * gcy + m8 * gcz + arr[o + 12]) * w;
        sy = (m1 * gcx + m5 * gcy + m9 * gcz + arr[o + 13]) * w;
        sz = (m2 * gcx + m6 * gcy + m10 * gcz + arr[o + 14]) * w;
      }
      const s0 = m0 * m0 + m1 * m1 + m2 * m2;
      const s1 = m4 * m4 + m5 * m5 + m6 * m6;
      const s2 = m8 * m8 + m9 * m9 + m10 * m10;
      const maxS = s0 >= s1 ? (s0 >= s2 ? s0 : s2) : (s1 >= s2 ? s1 : s2);
      if (rr < 0) {
        const sr = gr * Math.sqrt(maxS);
        if (sr < 0) continue;
        rx = sx; ry = sy; rz = sz; rr = sr; rrSq = rr * rr;
        continue;
      }
      const dx = sx - rx, dy = sy - ry, dz = sz - rz;
      const dSq = dx * dx + dy * dy + dz * dz;
      const srSq = grSq * maxS;
      const rem = rrSq - dSq - srSq;
      if (rem > 0 && 4 * dSq * srSq < rem * rem * 0.999998) continue;
      const sr = gr * Math.sqrt(maxS);
      if (sr < 0) continue;
      if (dSq === 0) {
        if (sr > rr) { rr = sr; rrSq = rr * rr; }
        continue;
      }
      const dLen = Math.sqrt(dSq);
      const k = sr / dLen;
      const vx = dx * k, vy = dy * k, vz = dz * k;
      const needP2 = sr >= (dLen + rr) * 0.999999;
      let px = sx + vx - rx, py = sy + vy - ry, pz = sz + vz - rz;
      let lsq = px * px + py * py + pz * pz;
      if (lsq > rrSq) {
        const len = Math.sqrt(lsq);
        const delta = (len - rr) * 0.5;
        const sc = delta / len;
        rx += px * sc; ry += py * sc; rz += pz * sc;
        rr += delta;
        rrSq = rr * rr;
      }
      if (needP2) {
        px = sx - vx - rx; py = sy - vy - ry; pz = sz - vz - rz;
        lsq = px * px + py * py + pz * pz;
        if (lsq > rrSq) {
          const len = Math.sqrt(lsq);
          const delta = (len - rr) * 0.5;
          const sc = delta / len;
          rx += px * sc; ry += py * sc; rz += pz * sc;
          rr += delta;
          rrSq = rr * rr;
        }
      }
    }
    src.boundingSphere = new THREE.Sphere(new THREE.Vector3(rx, ry, rz), rr);
    return;
  }
  if (src.isBufferGeometry) {
    const pos = src.attributes.position;
    if (pos && !pos.isGLBufferAttribute && !pos.isInterleavedBufferAttribute && !pos.normalized
        && pos.itemSize === 3 && !src.morphAttributes.position && pos.count > 0) {
      const arr = pos.array;
      const end = pos.count * 3;
      let minX = Infinity, minY = Infinity, minZ = Infinity;
      let maxX = -Infinity, maxY = -Infinity, maxZ = -Infinity;
      for (let i = 0; i < end; i += 3) {
        const x = arr[i], y = arr[i + 1], z = arr[i + 2];
        if (x < minX) minX = x;
        if (x > maxX) maxX = x;
        if (y < minY) minY = y;
        if (y > maxY) maxY = y;
        if (z < minZ) minZ = z;
        if (z > maxZ) maxZ = z;
      }
      const cx = (minX + maxX) * 0.5;
      const cy = (minY + maxY) * 0.5;
      const cz = (minZ + maxZ) * 0.5;
      let maxRSq = 0;
      for (let i = 0; i < end; i += 3) {
        const dx = arr[i] - cx, dy = arr[i + 1] - cy, dz = arr[i + 2] - cz;
        const dsq = dx * dx + dy * dy + dz * dz;
        if (dsq > maxRSq) maxRSq = dsq;
      }
      const radius = Math.sqrt(maxRSq);
      if (!Number.isNaN(radius)) {
        src.boundingSphere = new THREE.Sphere(new THREE.Vector3(cx, cy, cz), radius);
        return;
      }
    }
  }
  src.computeBoundingSphere();
}

function buildLiveWatch(B, storage, feedId, passMaskAll) {
  const attrs = [];
  const coldAttrs = [];
  const hotAttrs = [];
  const watchedMetas = [];
  const liveEntries = [];
  const liveDedup = new Set();
  const attrMap = new Map();
  const addEntry = entry => {
    if (!entry || liveDedup.has(entry)) return -1;
    liveDedup.add(entry);
    const idx = liveEntries.length;
    liveEntries.push(entry);
    return idx;
  };
  const addRef = (v, id, kind, allowPlanar, ri, ti) => {
    if (!v) return;
    let ref = attrMap.get(v);
    if (!ref) {
      const entry = storage.lookup(v);
      const liveIdx = addEntry(entry);
      const meta = watchVersion(v, feedId);
      if (meta) watchedMetas.push(meta);
      ref = { v, version: v.version, id, kind, entry, liveIdx, allowPlanar: !!allowPlanar, owners: [], meta };
      attrMap.set(v, ref);
      attrs.push(ref);
      if (!meta || meta.unwrapped || (meta.hot && meta.owner === feedId)) hotAttrs.push(ref);
      else coldAttrs.push(ref);
    }
    if (kind === 2) {
      if (allowPlanar) ref.allowPlanar = true;
      ref.owners.push(ri, ti);
    }
  };
  const drawnRecs = [];
  const undrawnRecs = [];
  const supercellRecs = [];
  const unwatchedMatVisRecs = [];
  const coldPropRecs = [];
  const hotPropRecs = [];
  const instCountRecs = [];
  const watchedProps = [];
  const pairBuf = [];
  for (let ri = 0; ri < B.records.length; ri++) {
    const r = B.records[ri];
    const n = r.node, m = n.material, g = n.geometry;
    if (!r.watched) {
      if (!r.companion) {
        for (const key of ['layers', 'renderOrder', 'frustumCulled', 'name', 'geometry', 'material']) listen(n, key);
      }
      for (const key of ['depthTest', 'depthWrite', 'depthFunc', 'transparent', 'blending', 'premultipliedAlpha', 'side', 'forceSinglePass', 'map']) listen(m, key);
      r.watchMatVis = listen(m, 'visible');
      listen(g, 'index');
      listen(g, 'attributes');
      listen(g, 'drawRange');
      for (let i = 0; i < r.attrCount; i++) {
        const k = r.attrKind[i];
        if (k === 0) listen(g.attributes, r.attrNames[i]);
        else listen(n, k === 1 ? 'instanceMatrix' : 'instanceColor');
      }
      if (r.isShader) {
        for (let i = 0; i < r.texCount; i++) listen(r.texEntries[i], 'value');
      }
      r.watched = true;
    }
    r.matVis = !!m.visible;
    if (!r.drawn) {
      if (!r.companion) undrawnRecs.push(r);
      continue;
    }
    if (!r.companion) {
      drawnRecs.push(r);
      if (!r.watchMatVis) unwatchedMatVisRecs.push(r);
      if (r.resolverRec !== INVALID_INDEX) supercellRecs.push(r);
      if (n.onBeforeRender !== defaultRender) {
        r.propMetas = null;
        hotPropRecs.push(r);
      } else {
        pairBuf.length = 0;
        const dr = r.drawRange;
        pairBuf.push(dr, 'start', dr, 'count');
        if (r.countSrc) pairBuf.push(r.countSrc, 'count');
        if (r.instMode === 2) pairBuf.push(g, 'instanceCount');
        const src = r.sphereSource, bs = r.bs;
        pairBuf.push(src, 'boundingSphere');
        if (bs) pairBuf.push(bs, 'radius', bs, 'center', bs.center, 'x', bs.center, 'y', bs.center, 'z');
        const wp = watchAllProps(pairBuf, feedId, 1, watchedProps);
        r.propMetas = wp.metas;
        if (wp.canCold && bs && r.watchMatVis) {
          coldPropRecs.push(r);
          if (r.instMode === 1) instCountRecs.push(r);
        } else hotPropRecs.push(r);
      }
    }
    addEntry(r.drawItem);
    addRef(g.index, r.drawItem.index, 4, false, ri, -1);
    for (let i = 0; i < r.attrCount; i++) addRef(r.attrObjs[i], r.drawItem.buffers[i], 1, false, ri, -1);
    for (let i = 0; i < r.texCount; i++) {
      const obj = r.texObjs[i];
      if (obj && obj.isRenderTargetTexture) continue;
      if (!obj) {
        addEntry(storage.lookup(null));
      } else {
        addRef(obj, r.texIds[i], 2, r.texNames[i] === 'planar', ri, i);
      }
    }
  }
  drawnRecs.sort(byNodeMatType);
  B.boundAttrs = attrs;
  B.coldAttrs = coldAttrs;
  B.hotAttrs = hotAttrs;
  B.watchedMetas = watchedMetas;
  B.watchedProps = watchedProps;
  B.coldPropRecs = coldPropRecs;
  B.hotPropRecs = hotPropRecs;
  B.instCountRecs = instCountRecs;
  B.unwatchedMatVisRecs = unwatchedMatVisRecs;
  B.coldPropEpoch = coldPropRev;
  B.liveEntries = liveEntries;
  B.drawnRecs = drawnRecs;
  B.undrawnRecs = undrawnRecs;
  B.supercellRecs = supercellRecs;
  B.passMaskAll = passMaskAll;
  B.coldVerEpoch = coldVersionRev;
  B.epoch = bindingRevision;
  B.addGen = storage.addGen;
  B.invalidGen = storage.invalidGen;
  B.coversAll = liveEntries.length === storage.liveCount;
}

export function createFeed({ layouts, storage, scene }) {
  const feedId = nextFeedId++;
  const reflectFallback = mirrorCamera();
  const frameStats = {
    stableBytes: 0, frameBytes: 0, transforms: 0, patches: 0, overrides: 0,
    uniformRuns: 1, uniformWords: 0, payloadWords: 0, records: 0, hazard: false, rebuilds: 0,
  };
  const frameOut = { stable: null, frame: null, frameBytes: 0, stats: frameStats };
  function releaseLiveOwners(B) {
    const metas = B?.watchedMetas;
    if (metas) {
      for (let i = 0; i < metas.length; i++) {
        const m = metas[i];
        if (m.owner === feedId) {
          m.owner = 0;
          if (!m.unwrapped) m.hot = false;
        }
      }
    }
    const props = B?.watchedProps;
    if (props) {
      for (let i = 0; i < props.length; i++) {
        const m = props[i];
        if (m.owner === feedId) {
          m.owner = 0;
          if (!m.unwrapped) m.hot = false;
        }
      }
    }
  }
  function releaseAllOwners(B) {
    releaseLiveOwners(B);
    const uprops = B?.watchedUnifProps;
    if (uprops) {
      for (let i = 0; i < uprops.length; i++) {
        const m = uprops[i];
        if (m.owner === feedId) {
          m.owner = 0;
          if (!m.unwrapped) m.hot = false;
        }
      }
    }
  }
  const fastCam = new THREE.PerspectiveCamera(44, 1.6, 0.5, 3000);
  fastCam.layers.set(2);
  {
    const pe = fastCam.projectionMatrix.elements;
    pe.fill(0);
    pe[10] = MIRROR_P10;
    pe[11] = -1;
    pe[14] = MIRROR_P14;
    fastCam.matrixWorldInverse.elements.fill(0);
  }
  const planar = new THREE.Texture();
  planar.isRenderTargetTexture = true;
  const viewport = new THREE.Vector4();
  const queried = { getCurrentViewport: target => target.copy(viewport) };
  const passPool = [];
  for (let i = 0; i < 8; i++) passPool.push({ camera: null, width: 0, height: 0, top: 0, mirror: 0, totalHeight: 0, jx: 0, jy: 0 });
  const tmpF = new Float32Array(4);
  const tmpU = new Uint32Array(tmpF.buffer);
  let built = null;
  let rebuilds = 0;

  function fastMirror(rig, viewer) {
    if (!rig?.root?.matrixWorld || !rig?.mirror?.planar || !rig?.mirror?.projector) {
      return reflectFallback(rig, viewer, planar);
    }
    const rm = rig.root.matrixWorld.elements;
    if (rm[3] !== 0 || rm[7] !== 0 || rm[11] !== 0 || rm[15] !== 1) {
      return reflectFallback(rig, viewer, planar);
    }
    const ax = rm[12];
    let ay = rm[13];
    const az = rm[14];
    const r0 = rm[0], r1 = rm[1], r2 = rm[2];
    const r4 = rm[4], r5 = rm[5], r6 = rm[6];
    const sx = Math.sqrt(r0 * r0 + r1 * r1 + r2 * r2);
    const sy = Math.sqrt(r4 * r4 + r5 * r5 + r6 * r6);
    const px = viewer.x;
    const py = 2 * ay - viewer.y;
    const pz = viewer.z;
    ay += 8 * sy;
    fastCam.position.x = px;
    fastCam.position.y = py;
    fastCam.position.z = pz;
    let zx = px - ax, zy = py - ay, zz = pz - az;
    const distSq = zx * zx + zy * zy + zz * zz;
    const dist = Math.sqrt(distSq);
    if (distSq === 0) {
      zz = 1;
    } else {
      const iz = 1 / dist;
      zx *= iz; zy *= iz; zz *= iz;
    }
    let xx = zz, xz = 0 - zx;
    let xLenSq = xx * xx + xz * xz;
    if (xLenSq === 0) {
      zz += 0.0001;
      const iz2 = 1 / Math.sqrt(zx * zx + zy * zy + zz * zz);
      zx *= iz2; zy *= iz2; zz *= iz2;
      xx = zz; xz = 0 - zx;
      xLenSq = xx * xx + xz * xz;
    }
    const ix = 1 / Math.sqrt(xLenSq);
    xx *= ix; xz *= ix;
    const yx = zy * xz - zz * 0;
    const yy = zz * xx - zx * xz;
    const yz = zx * 0 - zy * xx;
    const trace = xx + yy + zz;
    let qx, qy, qz, qw;
    if (trace > 0) {
      const s = 0.5 / Math.sqrt(trace + 1.0);
      qw = 0.25 / s; qx = (yz - zy) * s; qy = (zx - xz) * s; qz = (0 - yx) * s;
    } else if (xx > yy && xx > zz) {
      const s = 2.0 * Math.sqrt(1.0 + xx - yy - zz);
      qw = (yz - zy) / s; qx = 0.25 * s; qy = yx / s; qz = (zx + xz) / s;
    } else if (yy > zz) {
      const s = 2.0 * Math.sqrt(1.0 + yy - xx - zz);
      qw = (zx - xz) / s; qx = yx / s; qy = 0.25 * s; qz = (zy + yz) / s;
    } else {
      const s = 2.0 * Math.sqrt(1.0 + zz - xx - yy);
      qw = (0 - yx) / s; qx = (zx + xz) / s; qy = (zy + yz) / s; qz = 0.25 * s;
    }
    const x2 = qx + qx, y2 = qy + qy, z2 = qz + qz;
    const qxx = qx * x2, qxy = qx * y2, qxz = qx * z2;
    const qyy = qy * y2, qyz = qy * z2, qzz = qz * z2;
    const qwx = qw * x2, qwy = qw * y2, qwz = qw * z2;
    let n11 = 1 - (qyy + qzz), n21 = qxy + qwz, n31 = qxz - qwy;
    let n12 = qxy - qwz, n22 = 1 - (qxx + qzz), n32 = qyz + qwx;
    let n13 = qxz + qwy, n23 = qyz - qwx, n33 = 1 - (qxx + qyy);
    const csx = Math.sqrt(n11 * n11 + n21 * n21 + n31 * n31);
    const csy = Math.sqrt(n12 * n12 + n22 * n22 + n32 * n32);
    const csz = Math.sqrt(n13 * n13 + n23 * n23 + n33 * n33);
    if (csx !== 1 || csy !== 1 || csz !== 1) {
      const ix2 = 1 / csx, iy2 = 1 / csy, iz2 = 1 / csz;
      const m11 = n11 * ix2, m21 = n21 * ix2, m31 = n31 * ix2;
      const m12 = n12 * iy2, m22 = n22 * iy2, m32 = n32 * iy2;
      const m13 = n13 * iz2, m23 = n23 * iz2, m33 = n33 * iz2;
      const tr2 = m11 + m22 + m33;
      let rx, ry, rz, rw;
      if (tr2 > 0) {
        const s = 0.5 / Math.sqrt(tr2 + 1.0);
        rw = 0.25 / s; rx = (m32 - m23) * s; ry = (m13 - m31) * s; rz = (m21 - m12) * s;
      } else if (m11 > m22 && m11 > m33) {
        const s = 2.0 * Math.sqrt(1.0 + m11 - m22 - m33);
        rw = (m32 - m23) / s; rx = 0.25 * s; ry = (m12 + m21) / s; rz = (m13 + m31) / s;
      } else if (m22 > m33) {
        const s = 2.0 * Math.sqrt(1.0 + m22 - m11 - m33);
        rw = (m13 - m31) / s; rx = (m12 + m21) / s; ry = 0.25 * s; rz = (m23 + m32) / s;
      } else {
        const s = 2.0 * Math.sqrt(1.0 + m33 - m11 - m22);
        rw = (m21 - m12) / s; rx = (m13 + m31) / s; ry = (m23 + m32) / s; rz = 0.25 * s;
      }
      const rx2 = rx + rx, ry2 = ry + ry, rz2 = rz + rz;
      const rxx = rx * rx2, rxy = rx * ry2, rxz = rx * rz2;
      const ryy = ry * ry2, ryz = ry * rz2, rzz = rz * rz2;
      const rwx = rw * rx2, rwy = rw * ry2, rwz = rw * rz2;
      n11 = 1 - (ryy + rzz); n21 = rxy + rwz; n31 = rxz - rwy;
      n12 = rxy - rwz; n22 = 1 - (rxx + rzz); n32 = ryz + rwx;
      n13 = rxz + rwy; n23 = ryz - rwx; n33 = 1 - (rxx + ryy);
    }
    const t1 = n11 * n22 - n21 * n12;
    const t2 = n11 * n32 - n31 * n12;
    const t3 = n11 * 0 - 0 * n12;
    const t4 = n21 * n32 - n31 * n22;
    const t5 = n21 * 0 - 0 * n22;
    const t6 = n31 * 0 - 0 * n32;
    const t7 = n13 * py - n23 * px;
    const t8 = n13 * pz - n33 * px;
    const t10 = n23 * pz - n33 * py;
    const det = t1 * n33 - t2 * n23 + t4 * n13;
    if (det === 0) return reflectFallback(rig, viewer, planar);
    const detInv = 1 / det;
    const ve = fastCam.matrixWorldInverse.elements;
    const v0 = (n22 * n33 - n32 * n23 + 0 * t10) * detInv;
    const v1 = (n31 * n23 - n21 * n33 - 0 * t10) * detInv;
    const v2 = (py * t6 - pz * t5 + t4) * detInv;
    const v3 = (n33 * t5 - n23 * t6 - 0 * t4) * detInv;
    const v4 = (n32 * n13 - n12 * n33 - 0 * t8) * detInv;
    const v5 = (n11 * n33 - n31 * n13 + 0 * t8) * detInv;
    const v6 = (pz * t3 - px * t6 - t2) * detInv;
    const v7 = (n13 * t6 - n33 * t3 + 0 * t2) * detInv;
    const v8 = (n12 * n23 - n22 * n13 + 0 * t7) * detInv;
    const v9 = (n21 * n13 - n11 * n23 - 0 * t7) * detInv;
    const v10 = (px * t5 - py * t3 + t1) * detInv;
    const v11 = (n23 * t3 - n13 * t5 - 0 * t1) * detInv;
    const v12 = (n22 * t8 - n12 * t10 - n32 * t7) * detInv;
    const v13 = (n11 * t10 - n21 * t8 + n31 * t7) * detInv;
    const v14 = (py * t2 - px * t4 - pz * t1) * detInv;
    const v15 = (n13 * t4 - n23 * t2 + n33 * t1) * detInv;
    ve[0] = v0; ve[1] = v1; ve[2] = v2; ve[3] = v3;
    ve[4] = v4; ve[5] = v5; ve[6] = v6; ve[7] = v7;
    ve[8] = v8; ve[9] = v9; ve[10] = v10; ve[11] = v11;
    ve[12] = v12; ve[13] = v13; ve[14] = v14; ve[15] = v15;
    const fov = DEG_2 * Math.atan(44 * sx / dist);
    const top = 0.5 * Math.tan(RAD_HALF * fov);
    const h = 2 * top;
    const w = 1.6 * h;
    const p0 = 1 / w;
    const p5 = 1 / h;
    const pe = fastCam.projectionMatrix.elements;
    pe[0] = p0;
    pe[5] = p5;
    const mirror = rig.mirror;
    if (mirror.planar.value !== planar) mirror.planar.value = planar;
    const qe = mirror.projector.value.elements;
    qe[0] = p0 * v0 + 0; qe[1] = p5 * v1 + 0; qe[2] = 0 + MIRROR_P10 * v2 + MIRROR_P14 * v3; qe[3] = 0 - v2 + 0;
    qe[4] = p0 * v4 + 0; qe[5] = p5 * v5 + 0; qe[6] = 0 + MIRROR_P10 * v6 + MIRROR_P14 * v7; qe[7] = 0 - v6 + 0;
    qe[8] = p0 * v8 + 0; qe[9] = p5 * v9 + 0; qe[10] = 0 + MIRROR_P10 * v10 + MIRROR_P14 * v11; qe[11] = 0 - v10 + 0;
    qe[12] = p0 * v12 + 0; qe[13] = p5 * v13 + 0; qe[14] = 0 + MIRROR_P10 * v14 + MIRROR_P14 * v15; qe[15] = 0 - v14 + 0;
    return fastCam;
  }

  function flagsOf(node, companion = false) {
    const material = node.material;
    return (material.transparent ? 1 : 0) | (node.frustumCulled ? 2 : 0) | (material.visible ? 4 : 0)
      | (node.onBeforeRender !== defaultRender ? 8 : 0) | (node.name === 'Supercell' ? 16 : 0)
      | (companion ? 32 : 0);
  }

  function buildStable(nodes, parents) {
    rebuilds++;
    const layoutIndex = new Map();
    const layoutList = [];
    const slots = [];
    const entrySlots = new Map();

    function addSlot(src, isBasic, basicName, type, count, label) {
      const idx = slots.length;
      const words = slotWordsFor(type, count);
      const kind = classifySlot(src, isBasic, basicName, type, count, label);
      slots.push({ src, kind, type, count, words, off: 0, label, isShared: false, shF64Off: 0, shObjIdx: -1 });
      return idx;
    }

    function slotForBasic(material, name, type, count, label) {
      let per = entrySlots.get(material);
      if (!per) { per = new Map(); entrySlots.set(material, per); }
      const k = name + '|' + type + '|' + count;
      let idx = per.get(k);
      if (idx === undefined) {
        idx = addSlot(material, true, name, type, count, label);
        per.set(k, idx);
      }
      return idx;
    }

    function slotForEntry(entry, type, count, label) {
      let per = entrySlots.get(entry);
      if (!per) { per = new Map(); entrySlots.set(entry, per); }
      const k = type + '|' + count;
      let idx = per.get(k);
      if (idx === undefined) {
        idx = addSlot(entry, false, '', type, count, label);
        per.set(k, idx);
      }
      return idx;
    }

    const records = [];
    const chains = [];
    const fields = [];
    const textureIds = [];
    const pendingSupercells = [];

    function pushRecord(node, ni, companion, contextTable) {
      const material = node.material;
      const geometry = node.geometry;
      let layout;
      try {
        layout = layouts[programFor(node).key];
      } catch (err) {
        if (!material.visible) return -1;
        throw err;
      }
      if (!layout) {
        if (!material.visible) return -1;
        throw Error('Missing Metal shader for ' + node.name + ' ' + programFor(node).key);
      }
      let layoutIdx = layoutIndex.get(layout);
      if (layoutIdx === undefined) {
        layoutIdx = layoutList.length;
        layoutIndex.set(layout, layoutIdx);
        layoutList.push(layout);
      }
      const chain = [];
      if (!companion) {
        for (let p = node; p; p = p.parent) if (p.isGroup) chain.unshift([p.layers.mask, p.renderOrder]);
      }
      const chainOff = chains.length;
      for (let c = 0; c < chain.length; c++) chains.push(chain[c]);
      const recFields = [];
      const valSlots = [];
      const valSlotObjs = [];
      const fieldOff = fields.length;
      let stormSpanOff = INVALID_INDEX;
      let stormVhOff = INVALID_INDEX;
      for (let ui = 0; ui < layout.uniforms.length; ui++) {
        const f = layout.uniforms[ui];
        const uOff = f.offset >> 2;
        if (!companion && node.name === 'Supercell') {
          if (f.name === 'span') stormSpanOff = uOff;
          else if (f.name === 'aacViewportHeight') stormVhOff = uOff;
        }
        const label = f.name + ' on ' + node.name;
        const context = contextTable[f.name];
        if (context !== undefined) {
          const rf = { offset: uOff, type: f.type, count: f.count, source: context, slot: 0, flags: 0, written: slotWordsFor(f.type, f.count) };
          recFields.push(rf);
          fields.push(rf);
          continue;
        }
        if (material.isShaderMaterial) {
          const entry = material.uniforms[f.name];
          if (!entry || entry.value == null) throw Error('Missing uniform ' + label);
          const idx = slotForEntry(entry, f.type, f.count, label);
          const rf = { offset: uOff, type: f.type, count: f.count, source: 0, slot: idx, flags: 0, written: writtenCompsFor(entry.value, f.type, f.count, label) };
          recFields.push(rf);
          valSlots.push(idx);
          valSlotObjs.push(slots[idx]);
          fields.push(rf);
          continue;
        }
        const val = f.name === 'tint' ? material.color : material.opacity;
        const idx = slotForBasic(material, f.name, f.type, f.count, label);
        const rf = { offset: uOff, type: f.type, count: f.count, source: 0, slot: idx, flags: 0, written: writtenCompsFor(val, f.type, f.count, label) };
        recFields.push(rf);
        valSlots.push(idx);
        valSlotObjs.push(slots[idx]);
        fields.push(rf);
      }
      const texOff = textureIds.length;
      const texCount = layout.textures.length;
      const texObjs = new Array(texCount);
      const texVers = new Int32Array(texCount);
      const texIds = new Uint32Array(texCount);
      const texNames = new Array(texCount);
      const texEntries = new Array(texCount);
      const isShader = !!material.isShaderMaterial;
      for (let ti = 0; ti < texCount; ti++) {
        const tname = layout.textures[ti].name;
        const entry = isShader ? material.uniforms[tname] : null;
        texNames[ti] = tname;
        texEntries[ti] = entry;
        texObjs[ti] = null;
        texVers[ti] = -1;
        texIds[ti] = 0;
        textureIds.push(0);
      }
      const attrCount = layout.attributes.length;
      const attrNames = new Array(attrCount);
      const attrKind = new Uint8Array(attrCount);
      const attrObjs = new Array(attrCount);
      const attrVers = new Int32Array(attrCount);
      for (let a = 0; a < attrCount; a++) {
        const aname = layout.attributes[a].name;
        attrNames[a] = aname;
        let ak = 0, aobj;
        if (aname === 'instanceMatrix') { ak = 1; aobj = node.instanceMatrix; }
        else if (aname === 'instanceColor') { ak = 2; aobj = node.instanceColor; }
        else { ak = 0; aobj = geometry.attributes[aname]; }
        attrKind[a] = ak;
        attrObjs[a] = aobj;
        attrVers[a] = aobj ? aobj.version : -1;
      }
      const sphereSource = node.boundingSphere !== undefined ? node : geometry;
      const bs = sphereSource.boundingSphere || null;
      const bc = bs ? bs.center : null;
      const sx = bc ? bc.x : 0;
      const sy = bc ? bc.y : 0;
      const sz = bc ? bc.z : 0;
      const sr = bs ? bs.radius : 0;
      const drawRange = geometry.drawRange;
      const idxAttr = geometry.index;
      const posAttr = geometry.attributes.position || null;
      const countSrc = idxAttr || posAttr;
      const instMode = node.isInstancedMesh ? 1 : geometry.isInstancedBufferGeometry ? 2 : 0;
      const r0 = drawRange.start;
      const r1 = drawRange.count;
      const r2 = countSrc ? countSrc.count : r1;
      const r3 = instMode === 1 ? node.count : instMode === 2 ? geometry.instanceCount : 1;
      const recIndex = records.length;
      const rec = {
        ri: recIndex, node, nodeIdx: ni, drawId: 0, drawItem: null, layoutObj: layout, layoutIdx,
        fields: recFields, valSlots, valSlotObjs, dynOwnSlotObjs: [], dynOwnWords: 0,
        chainOff, chainCount: chain.length, fieldOff, fieldCount: recFields.length,
        texOff, texCount, texObjs, texVers, texIds, texNames, texEntries, isShader,
        sphereSource, bs, bc, sx, sy, sz, sr,
        drawRange, r0, r1, r2, r3, posAttr, countSrc, instMode,
        layersObj: node.layers, matElems: node.matrixWorld.elements,
        renderOrder: node.renderOrder, layers: node.layers.mask,
        flags: flagsOf(node, companion), side: material.side, force: material.forceSinglePass ? 1 : 0,
        culled: node.frustumCulled, obr: node.onBeforeRender, forceBool: material.forceSinglePass, name: node.name,
        material, geometry, companion,
        resolverRec: INVALID_INDEX, stormSpanOff, stormVhOff,
        indexObj: idxAttr, indexVer: idxAttr ? idxAttr.version : -1,
        attrCount, attrNames, attrKind, attrObjs, attrVers,
        drawn: false, watched: false,
      };
      records.push(rec);
      return recIndex;
    }

    for (let ni = 0; ni < nodes.length; ni++) {
      const node = nodes[ni];
      if (!node.geometry || !node.material) continue;
      const ri = pushRecord(node, ni, false, CONTEXT);
      if (ri >= 0 && node.name === 'Supercell') pendingSupercells.push(ri);
    }

    let hasSupercell = false;
    for (let i = 0; i < pendingSupercells.length; i++) {
      const sri = pendingSupercells[i];
      const sr = records[sri];
      const resolverMesh = stormResolver(sr.node);
      resolverMesh.material.uniforms.planar.value = planar;
      const rri = pushRecord(resolverMesh, sr.nodeIdx, true, RESOLVER_CONTEXT);
      if (rri >= 0) {
        sr.resolverRec = rri;
        hasSupercell = true;
      }
    }

    const dynRecords = [];
    const dynRecObjs = [];
    const dynSlots = new Set();
    const staticSlots = new Set();
    for (let i = 0; i < records.length; i++) {
      const r = records[i];
      if (r.companion) continue;
      const isDyn = r.node.onBeforeRender !== defaultRender;
      if (isDyn) { dynRecords.push(i); dynRecObjs.push(r); }
      const target = isDyn ? dynSlots : staticSlots;
      for (let k = 0; k < r.valSlots.length; k++) target.add(r.valSlots[k]);
    }
    const sharedDynSlotObjs = [];
    for (const s of dynSlots) {
      if (staticSlots.has(s)) {
        slots[s].isShared = true;
        sharedDynSlotObjs.push(slots[s]);
      }
    }
    for (let d = 0; d < dynRecords.length; d++) {
      const r = records[dynRecords[d]];
      const own = [];
      let ownW = 0;
      for (let k = 0; k < r.fields.length; k++) {
        const rf = r.fields[k];
        if (rf.source === 0 && !slots[rf.slot].isShared) {
          rf.flags = 1;
          const sl = slots[rf.slot];
          sl.isDynOwn = true;
          own.push(sl);
          ownW += sl.words;
        }
      }
      r.dynOwnSlotObjs = own;
      r.dynOwnWords = ownW;
    }

    const buckets = {
      f: [[], []], op: [[], []], t: [[], []], v2: [[], []], v3: [[], []],
      c: [[], []], v4: [[], []], m4: [[], []], av2: [[], []], av3: [[], []], av4: [[], []], other: [[], []],
    };
    for (let i = 0; i < slots.length; i++) {
      const s = slots[i];
      const sh = s.isShared ? 0 : 1;
      if (s.kind === K_FLOAT) buckets.f[sh].push(s);
      else if (s.kind === K_OPACITY) buckets.op[sh].push(s);
      else if (s.kind === K_TINT) buckets.t[sh].push(s);
      else if (s.kind === K_VEC2) buckets.v2[sh].push(s);
      else if (s.kind === K_VEC3) buckets.v3[sh].push(s);
      else if (s.kind === K_COLOR) buckets.c[sh].push(s);
      else if (s.kind === K_VEC4) buckets.v4[sh].push(s);
      else if (s.kind === K_MAT4) buckets.m4[sh].push(s);
      else if (s.kind === K_ARR_VEC2) buckets.av2[sh].push(s);
      else if (s.kind === K_ARR_VEC3) buckets.av3[sh].push(s);
      else if (s.kind === K_ARR_VEC4) buckets.av4[sh].push(s);
      else buckets.other[sh].push(s);
    }

    let payloadWords = 0;
    let sharedF64Len = 0;
    let sharedObjLen = 0;
    let maxGuard = 0;

    const watchedUnifProps = [];
    const coldF = [], hotF = [];
    const coldOp = [], hotOp = [];
    const coldT = [], hotT = [];
    const coldC = [], hotC = [];
    const upBuf = [];

    function placeColdCapable(stList, coldArr, hotArr, kind) {
      for (let i = 0; i < stList.length; i++) {
        const s = stList[i];
        s.off = payloadWords;
        payloadWords += s.words;
        if (s.isDynOwn) { hotArr.push(s); continue; }
        upBuf.length = 0;
        if (kind === K_FLOAT) {
          upBuf.push(s.src, 'value');
        } else if (kind === K_OPACITY) {
          upBuf.push(s.src, 'opacity');
        } else if (kind === K_TINT) {
          const c = s.src.color;
          upBuf.push(s.src, 'color', c, 'r', c, 'g', c, 'b');
        } else {
          const v = s.src.value;
          upBuf.push(s.src, 'value');
          if (v && v.isColor) upBuf.push(v, 'r', v, 'g', v, 'b');
          else { hotArr.push(s); continue; }
        }
        const wp = watchAllProps(upBuf, feedId, 2, watchedUnifProps);
        s.unifMetas = wp.metas;
        if (wp.canCold) coldArr.push(s);
        else hotArr.push(s);
      }
    }

    placeColdCapable(buckets.f[1], coldF, hotF, K_FLOAT);
    placeColdCapable(buckets.op[1], coldOp, hotOp, K_OPACITY);
    placeColdCapable(buckets.t[1], coldT, hotT, K_TINT);
    placeColdCapable(buckets.c[1], coldC, hotC, K_COLOR);
    const coldCacheWords = payloadWords;
    const uniformCache = new Float32Array(coldCacheWords);
    const uniformCacheU = new Uint32Array(uniformCache.buffer);
    for (let i = 0; i < buckets.f[1].length; i++) packSlot(buckets.f[1][i], uniformCache, uniformCacheU, buckets.f[1][i].off);
    for (let i = 0; i < buckets.op[1].length; i++) packSlot(buckets.op[1][i], uniformCache, uniformCacheU, buckets.op[1][i].off);
    for (let i = 0; i < buckets.t[1].length; i++) packSlot(buckets.t[1][i], uniformCache, uniformCacheU, buckets.t[1][i].off);
    for (let i = 0; i < buckets.c[1].length; i++) packSlot(buckets.c[1][i], uniformCache, uniformCacheU, buckets.c[1][i].off);

    function layoutSharedOnly(shList) {
      const base = payloadWords;
      const shF64Base = sharedF64Len;
      for (let i = 0; i < shList.length; i++) {
        const s = shList[i];
        s.off = payloadWords;
        payloadWords += s.words;
        s.shF64Off = sharedF64Len;
        sharedF64Len += s.words;
        s.shObjIdx = sharedObjLen++;
        if (s.words > maxGuard) maxGuard = s.words;
      }
      return { base, shF64Base, shCnt: shList.length, list: shList };
    }

    function layoutBucket(pair) {
      const base = payloadWords;
      const shF64Base = sharedF64Len;
      const shList = pair[0], stList = pair[1];
      const list = new Array(shList.length + stList.length);
      for (let i = 0; i < shList.length; i++) {
        const s = shList[i];
        s.off = payloadWords;
        payloadWords += s.words;
        s.shF64Off = sharedF64Len;
        sharedF64Len += s.words;
        s.shObjIdx = sharedObjLen++;
        if (s.words > maxGuard) maxGuard = s.words;
        list[i] = s;
      }
      for (let i = 0; i < stList.length; i++) {
        const s = stList[i];
        s.off = payloadWords;
        payloadWords += s.words;
        list[shList.length + i] = s;
      }
      return { base, shF64Base, shCnt: shList.length, list };
    }

    const bf = layoutSharedOnly(buckets.f[0]);
    const bop = layoutSharedOnly(buckets.op[0]);
    const bt = layoutSharedOnly(buckets.t[0]);
    const bc = layoutSharedOnly(buckets.c[0]);
    const bv2 = layoutBucket(buckets.v2);
    const bv3 = layoutBucket(buckets.v3);
    const bv4 = layoutBucket(buckets.v4);
    const bm4 = layoutBucket(buckets.m4);
    const bav2 = layoutBucket(buckets.av2);
    const bav3 = layoutBucket(buckets.av3);
    const bav4 = layoutBucket(buckets.av4);
    const bother = layoutBucket(buckets.other);

    const fShSrc = bf.list.map(s => s.src);
    const opShSrc = bop.list.map(s => s.src);
    const tShSrc = bt.list.map(s => s.src);
    const cShSrc = bc.list.map(s => s.src);
    const v2Src = bv2.list.map(s => s.src);
    const v3Src = bv3.list.map(s => s.src);
    const v4Src = bv4.list.map(s => s.src);
    const m4Src = bm4.list.map(s => s.src);
    const av2Src = bav2.list.map(s => s.src);
    const av2Cnt = new Uint32Array(bav2.list.map(s => s.count));
    const av2ShF64 = new Uint32Array(bav2.list.slice(0, bav2.shCnt).map(s => s.shF64Off));
    const av2ShObj = new Int32Array(bav2.list.slice(0, bav2.shCnt).map(s => s.shObjIdx));
    const av3Src = bav3.list.map(s => s.src);
    const av3Cnt = new Uint32Array(bav3.list.map(s => s.count));
    const av3ShF64 = new Uint32Array(bav3.list.slice(0, bav3.shCnt).map(s => s.shF64Off));
    const av3ShObj = new Int32Array(bav3.list.slice(0, bav3.shCnt).map(s => s.shObjIdx));
    const av4Src = bav4.list.map(s => s.src);
    const av4Cnt = new Uint32Array(bav4.list.map(s => s.count));
    const av4ShF64 = new Uint32Array(bav4.list.slice(0, bav4.shCnt).map(s => s.shF64Off));
    const av4ShObj = new Int32Array(bav4.list.slice(0, bav4.shCnt).map(s => s.shObjIdx));
    const otherSlots = bother.list;
    const otherShCnt = bother.shCnt;

    const parentSection = new Int32Array(parents);
    const recordSection = new Uint8Array(records.length * SIZES.record);
    {
      const v = new DataView(recordSection.buffer);
      for (let i = 0; i < records.length; i++) {
        const r = records[i];
        const o = i * SIZES.record;
        v.setUint32(o + 0, r.nodeIdx, true);
        v.setUint32(o + 4, r.node.id, true);
        v.setUint32(o + 8, r.drawId, true);
        v.setUint32(o + 12, r.layoutIdx, true);
        v.setUint32(o + 16, r.node.material.id, true);
        v.setUint32(o + 20, r.layers, true);
        v.setUint32(o + 24, r.flags, true);
        v.setUint32(o + 28, r.side, true);
        v.setUint32(o + 32, r.force, true);
        v.setUint32(o + 36, r.chainOff, true);
        v.setUint32(o + 40, r.chainCount, true);
        v.setUint32(o + 44, r.fieldOff, true);
        v.setUint32(o + 48, r.fieldCount, true);
        v.setUint32(o + 52, r.texOff, true);
        v.setUint32(o + 56, r.texCount, true);
        v.setUint32(o + 60, r.resolverRec, true);
        v.setUint32(o + 64, r.stormSpanOff, true);
        v.setUint32(o + 68, r.stormVhOff, true);
        v.setFloat64(o + 72, r.renderOrder, true);
        v.setFloat64(o + 80, r.sx, true);
        v.setFloat64(o + 88, r.sy, true);
        v.setFloat64(o + 96, r.sz, true);
        v.setFloat64(o + 104, r.sr, true);
        v.setFloat64(o + 112, r.r0, true);
        v.setFloat64(o + 120, r.r1, true);
        v.setFloat64(o + 128, r.r2, true);
        v.setFloat64(o + 136, r.r3, true);
      }
    }
    const layoutSection = new Uint8Array(layoutList.length * SIZES.layout);
    {
      const v = new DataView(layoutSection.buffer);
      for (let i = 0; i < layoutList.length; i++) {
        const l = layoutList[i];
        const o = i * SIZES.layout;
        let needsView = 0, needsNormal = 0;
        for (let k = 0; k < l.uniforms.length; k++) {
          const n = l.uniforms[k].name;
          if (n === 'modelViewMatrix') needsView = 1;
          else if (n === 'normalMatrix') { needsView = 1; needsNormal = 1; }
        }
        v.setUint32(o + 0, l.bytes, true);
        v.setUint32(o + 4, l.textures.length, true);
        v.setUint32(o + 8, needsView | (needsNormal << 1), true);
      }
    }
    const chainSection = new Uint8Array(chains.length * SIZES.chain);
    {
      const v = new DataView(chainSection.buffer);
      for (let i = 0; i < chains.length; i++) {
        v.setUint32(i * SIZES.chain + 0, chains[i][0], true);
        v.setFloat64(i * SIZES.chain + 8, chains[i][1], true);
      }
    }
    const fieldSection = new Uint8Array(fields.length * SIZES.field);
    {
      const v = new DataView(fieldSection.buffer);
      for (let i = 0; i < fields.length; i++) {
        const f = fields[i];
        const o = i * SIZES.field;
        v.setUint32(o + 0, f.offset, true);
        v.setUint32(o + 4, TYPE_CODE[f.type], true);
        v.setUint32(o + 8, f.count, true);
        v.setUint32(o + 12, f.source, true);
        v.setUint32(o + 16, f.slot, true);
        v.setUint32(o + 20, f.flags, true);
      }
    }
    const slotSection = new Uint8Array(slots.length * SIZES.slot);
    {
      const v = new DataView(slotSection.buffer);
      for (let i = 0; i < slots.length; i++) {
        v.setUint32(i * SIZES.slot + 0, slots[i].off, true);
        v.setUint32(i * SIZES.slot + 4, slots[i].words, true);
      }
    }
    const texSection = new Uint32Array(textureIds);
    const blob = joinSections(
      [STABLE_MAGIC, VERSION, nodes.length, records.length, layoutList.length, chains.length, fields.length, slots.length, payloadWords, textureIds.length, 0],
      [new Uint8Array(parentSection.buffer, parentSection.byteOffset, parentSection.byteLength),
       recordSection, layoutSection, chainSection, fieldSection, slotSection,
       new Uint8Array(texSection.buffer, texSection.byteOffset, texSection.byteLength)],
    );

    const leafNodes = [];
    const branchNodes = [];
    const branchKids = [];
    const groupNodes = [];
    const groupOrders = [];
    const groupMasks = [];
    for (let i = 0; i < nodes.length; i++) {
      const node = nodes[i];
      const kids = node.children;
      if (kids.length === 0) leafNodes.push(node);
      else { branchNodes.push(node); branchKids.push(kids.slice()); }
      if (node.isGroup) {
        groupNodes.push(node);
        groupOrders.push(node.renderOrder);
        groupMasks.push(node.layers.mask);
      }
    }

    const guardU = new Uint32Array(Math.max(64, maxGuard));
    const guardF = new Float32Array(guardU.buffer);
    const savedSharedF64 = new Float64Array(Math.max(1, sharedF64Len));
    const savedSharedObj = new Array(sharedObjLen);
    const savedRanges = new Float64Array(Math.max(1, dynRecords.length) * 2);
    const savedVis = new Uint8Array(Math.max(1, dynRecords.length));

    const visWordsCount = Math.ceil(nodes.length / 32);
    const maxBytes = align8(
      128 + 8 * SIZES.pass + align8(visWordsCount * 4) + align8(8 + payloadWords * 4)
      + records.length * SIZES.transform + records.length * SIZES.patch
      + 8 * Math.max(16, records.length) * SIZES.override + 16384
    );
    const block = new ArrayBuffer(maxBytes);
    const recCap = Math.max(1, records.length);

    built = {
      nodes, parents: new Int32Array(parents), records, layoutList, slots, payloadWords, blob,
      leafNodes, branchNodes, branchKids,
      groupNodes, groupOrders: new Float64Array(groupOrders), groupMasks: new Uint32Array(groupMasks),
      hasSupercell, lastReduceStorm: false,
      coldCacheWords, uniformCache, uniformCacheU, watchedUnifProps, coldUnifEpoch: coldUnifRev,
      coldF, hotF, coldOp, hotOp, coldT, hotT, coldC, hotC,
      fShSrc, fShBase: bf.base, fShCnt: bf.shCnt, fShF64: bf.shF64Base, fShSlots: buckets.f[0],
      opShSrc, opShBase: bop.base, opShCnt: bop.shCnt, opShF64: bop.shF64Base, opShSlots: buckets.op[0],
      tShSrc, tShBase: bt.base, tShCnt: bt.shCnt, tShF64: bt.shF64Base, tShSlots: buckets.t[0],
      cShSrc, cShBase: bc.base, cShCnt: bc.shCnt, cShF64: bc.shF64Base, cShSlots: buckets.c[0],
      v2Src, v2Base: bv2.base, v2ShCnt: bv2.shCnt, v2ShF64: bv2.shF64Base, v2ShSlots: buckets.v2[0],
      v3Src, v3Base: bv3.base, v3ShCnt: bv3.shCnt, v3ShF64: bv3.shF64Base, v3ShSlots: buckets.v3[0],
      v4Src, v4Base: bv4.base, v4ShCnt: bv4.shCnt, v4ShF64: bv4.shF64Base, v4ShSlots: buckets.v4[0],
      m4Src, m4Base: bm4.base, m4ShCnt: bm4.shCnt, m4ShF64: bm4.shF64Base, m4ShSlots: buckets.m4[0],
      av2Src, av2Base: bav2.base, av2Cnt, av2ShCnt: bav2.shCnt, av2ShF64, av2ShObj, av2ShSlots: buckets.av2[0],
      av3Src, av3Base: bav3.base, av3Cnt, av3ShCnt: bav3.shCnt, av3ShF64, av3ShObj, av3ShSlots: buckets.av3[0],
      av4Src, av4Base: bav4.base, av4Cnt, av4ShCnt: bav4.shCnt, av4ShF64, av4ShObj, av4ShSlots: buckets.av4[0],
      otherSlots, otherShCnt,
      visibility: new Uint8Array(nodes.length),
      visWordsCount,
      patchRecs: new Uint32Array(recCap),
      patchMasks: new Uint32Array(recCap),
      patchStamp: new Uint32Array(recCap),
      patchPos: new Uint32Array(recCap),
      patchSeq: 0,
      overrideWords: new Uint32Array(1024),
      overrideFloats: null,
      guardU, guardF, savedSharedF64, savedSharedObj, savedRanges, savedVis,
      dynRecords, dynRecObjs, sharedDynSlotObjs,
      boundAttrs: null, coldAttrs: null, hotAttrs: null, watchedMetas: null, watchedProps: null, coldVerEpoch: -1,
      coldPropRecs: null, hotPropRecs: null, instCountRecs: null, unwatchedMatVisRecs: null, coldPropEpoch: -1,
      liveEntries: null, drawnRecs: null, undrawnRecs: null, supercellRecs: null, passMaskAll: -1,
      bound: -1, epoch: -1, addGen: -1, invalidGen: -1, coversAll: false,
      block,
      data: new Uint8Array(block),
      unsigned: new Uint32Array(block),
      single: new Float32Array(block),
      precise: new Float64Array(block),
      frameIdx: 0,
    };
    built.overrideFloats = new Float32Array(built.overrideWords.buffer);
    return blob;
  }

  function collectNodes() {
    const nodes = [], parents = [];
    const index = new Map();
    scene.traverse(node => {
      index.set(node, nodes.length);
      parents.push(node.parent ? index.get(node.parent) : -1);
      nodes.push(node);
    });
    return [nodes, parents];
  }

  function ensureBlock(B, needed) {
    if (needed <= B.block.byteLength) return;
    const block = new ArrayBuffer(align8(Math.max(needed + 4096, B.block.byteLength * 2)));
    const data = new Uint8Array(block);
    data.set(B.data);
    B.block = block;
    B.data = data;
    B.unsigned = new Uint32Array(block);
    B.single = new Float32Array(block);
    B.precise = new Float64Array(block);
  }

  function refreshColdUniforms(B) {
    const cacheU = B.uniformCacheU;
    let anyUnwrapped = false;
    function scanList(cold, hot, kind) {
      for (let i = cold.length - 1; i >= 0; i--) {
        const s = cold[i], off = s.off, ms = s.unifMetas;
        let touched = false;
        for (let j = 0; j < ms.length; j++) if (ms[j].dirty || ms[j].unwrapped) { touched = true; break; }
        if (kind === K_FLOAT) {
          const v = s.src.value;
          if (v == null) throw Error('Missing uniform ' + s.label);
          tmpF[0] = v;
          if (tmpU[0] !== cacheU[off]) { cacheU[off] = tmpU[0]; touched = true; }
        } else if (kind === K_OPACITY) {
          const v = s.src.opacity;
          if (v == null) throw Error('Missing uniform ' + s.label);
          tmpF[0] = v;
          if (tmpU[0] !== cacheU[off]) { cacheU[off] = tmpU[0]; touched = true; }
        } else if (kind === K_TINT) {
          const c = s.src.color;
          if (c == null) throw Error('Missing uniform ' + s.label);
          tmpF[0] = c.r; tmpF[1] = c.g; tmpF[2] = c.b;
          if (tmpU[0] !== cacheU[off] || tmpU[1] !== cacheU[off + 1] || tmpU[2] !== cacheU[off + 2]) {
            cacheU[off] = tmpU[0]; cacheU[off + 1] = tmpU[1]; cacheU[off + 2] = tmpU[2]; touched = true;
          }
        } else {
          const v = s.src.value;
          if (v && v.isColor) { tmpF[0] = v.r; tmpF[1] = v.g; tmpF[2] = v.b; }
          else packGenericValue(v, tmpF, tmpU, 0, 'vec3', 1, s.label);
          if (tmpU[0] !== cacheU[off] || tmpU[1] !== cacheU[off + 1] || tmpU[2] !== cacheU[off + 2]) {
            cacheU[off] = tmpU[0]; cacheU[off + 1] = tmpU[1]; cacheU[off + 2] = tmpU[2]; touched = true;
          }
        }
        if (touched) {
          const last = cold.pop();
          if (i < cold.length) cold[i] = last;
          hot.push(s);
          for (let j = 0; j < ms.length; j++) if (unwrapProp(ms[j], feedId)) anyUnwrapped = true;
        }
      }
    }
    scanList(B.coldF, B.hotF, K_FLOAT);
    scanList(B.coldOp, B.hotOp, K_OPACITY);
    scanList(B.coldT, B.hotT, K_TINT);
    scanList(B.coldC, B.hotC, K_COLOR);
    if (anyUnwrapped) {
      const pairs = [[B.coldF, B.hotF], [B.coldOp, B.hotOp], [B.coldT, B.hotT], [B.coldC, B.hotC]];
      for (let p = 0; p < pairs.length; p++) {
        const cold = pairs[p][0], hot = pairs[p][1];
        for (let i = cold.length - 1; i >= 0; i--) {
          const ms = cold[i].unifMetas;
          let hit = false;
          for (let j = 0; j < ms.length; j++) if (ms[j].unwrapped) { hit = true; break; }
          if (hit) {
            const s = cold[i];
            const last = cold.pop();
            if (i < cold.length) cold[i] = last;
            hot.push(s);
          }
        }
      }
    }
    B.coldUnifEpoch = coldUnifRev;
  }

  function frame({ size, passes, light = null, reflect = null, jx = 0, jy = 0, changing = false, reduceStorm = false }) {
    let passCount = 0;
    let passMaskAll = 0;
    let mainPassEligibleStorm = false;
    if (light) {
      const lp = passPool[passCount++];
      lp.camera = light.camera; lp.width = light.side; lp.height = light.side; lp.top = 0;
      lp.mirror = 2; lp.totalHeight = light.side; lp.jx = 0; lp.jy = 0;
      passMaskAll |= light.camera.layers.mask;
    }
    if (reflect) {
      const camera = fastMirror(reflect.rig, reflect.viewer);
      const width = reflect.quality < .86 ? 384 : 640;
      const h = width * 5 / 8;
      const mp = passPool[passCount++];
      mp.camera = camera; mp.width = width; mp.height = h; mp.top = 0;
      mp.mirror = 1; mp.totalHeight = h; mp.jx = 0; mp.jy = 0;
      passMaskAll |= camera.layers.mask;
    }
    const bufH = size.bufferHeight;
    for (let i = 0, np = passes.length; i < np; i++) {
      const p = passes[i];
      const dst = passPool[passCount++];
      dst.camera = p.camera; dst.width = p.width; dst.height = p.height;
      dst.top = bufH - p.y - p.height; dst.mirror = 0; dst.totalHeight = bufH;
      dst.jx = jx; dst.jy = jy;
      passMaskAll |= p.camera.layers.mask;
      if (reduceStorm && p.width >= 64 && p.height >= 64) mainPassEligibleStorm = true;
    }

    let stable = null;
    let B = built;
    let structureOk = B !== null;
    if (structureOk) {
      check: {
        const lNodes = B.leafNodes;
        for (let i = 0, n = lNodes.length; i < n; i++) {
          if (lNodes[i].children.length !== 0) { structureOk = false; break check; }
        }
        const bNodes = B.branchNodes;
        const bKids = B.branchKids;
        for (let i = 0, nb = bNodes.length; i < nb; i++) {
          const kids = bNodes[i].children;
          const known = bKids[i];
          const nk = known.length;
          if (kids.length !== nk) { structureOk = false; break check; }
          for (let j = 0; j < nk; j++) {
            if (kids[j] !== known[j]) { structureOk = false; break check; }
          }
        }
        const gNodes = B.groupNodes;
        const gOrd = B.groupOrders;
        const gMsk = B.groupMasks;
        for (let i = 0, ng = gNodes.length; i < ng; i++) {
          const gn = gNodes[i];
          if (gn.renderOrder !== gOrd[i] || gn.layers.mask !== gMsk[i]) { structureOk = false; break check; }
        }
      }
    }
    if (!structureOk) {
      releaseAllOwners(B);
      stable = buildStable(...collectNodes());
      B = built;
    }

    const bendOn = passes.length === 2 && !!(passes[0].arc && passes[1].arc);
    const viewBase = bendOn ? 128 : 64;

    let ui, pf, fp;
    let visibleBase, uniformBase, payloadWordOff, transformBase;
    let tCount = 0, pCount = 0;
    let uniformBytes = 0;

    for (let attempt = 0; ; attempt++) {
      if (attempt > 1) throw Error('Landscape layout keeps changing within a frame');
      const nodes = B.nodes;
      const parents = B.parents;
      const effVisible = B.visibility;
      const visWordsCount = B.visWordsCount;
      const recs = B.records;
      const nRecs = recs.length;

      uniformBytes = 8 + B.payloadWords * 4;
      visibleBase = viewBase + passCount * SIZES.pass;
      uniformBase = align8(visibleBase + visWordsCount * 4);
      transformBase = align8(uniformBase + uniformBytes);
      const minNeeded = transformBase + nRecs * SIZES.transform + nRecs * SIZES.patch + passCount * nRecs * SIZES.override + 4096;
      if (minNeeded > B.block.byteLength) ensureBlock(B, minNeeded);
      ui = B.unsigned;
      pf = B.single;
      fp = B.precise;

      if (bendOn) {
        pf.set(passes[0].arc, 16);
        pf.set(passes[1].arc, 24);
      }
      for (let i = 0; i < passCount; i++) {
        const pass = passPool[i];
        const cam = pass.camera;
        const j = (viewBase + i * SIZES.pass) >> 3;
        const k = j * 2;
        fp.set(cam.projectionMatrix.elements, j);
        fp.set(cam.matrixWorldInverse.elements, j + 16);
        const cp = cam.position;
        fp[j + 32] = cp.x;
        fp[j + 33] = cp.y;
        fp[j + 34] = cp.z;
        fp[j + 35] = pass.totalHeight;
        fp[j + 36] = pass.jx;
        fp[j + 37] = pass.jy;
        ui[k + 76] = pass.mirror;
        ui[k + 77] = pass.width;
        ui[k + 78] = pass.height;
        ui[k + 79] = pass.top;
        ui[k + 80] = cam.layers.mask;
      }

      const visWordOff = visibleBase >> 2;
      const nn = nodes.length;
      if (nn > 0) {
        if (!nodes[0].visible) {
          effVisible.fill(0);
          for (let w = 0; w < visWordsCount; w++) ui[visWordOff + w] = 0;
        } else {
          effVisible[0] = 1;
          let wIdx = visWordOff, word = 1, bit = 2;
          for (let i = 1; i < nn; i++) {
            if (effVisible[parents[i]] && nodes[i].visible) {
              effVisible[i] = 1;
              word |= bit;
            } else {
              effVisible[i] = 0;
            }
            bit <<= 1;
            if (bit === 0) { ui[wIdx++] = word; word = 0; bit = 1; }
          }
          if (bit !== 1) ui[wIdx] = word;
        }
      }

      const uWord = uniformBase >> 2;
      ui[uWord] = 0;
      ui[uWord + 1] = B.payloadWords;
      payloadWordOff = uWord + 2;

      {
        if (B.coldUnifEpoch !== coldUnifRev) refreshColdUniforms(B);
        if (B.coldCacheWords > 0) pf.set(B.uniformCache, payloadWordOff);
        const sF64 = B.savedSharedF64;
        const sObj = B.savedSharedObj;

        const hotF = B.hotF;
        for (let i = 0, n = hotF.length; i < n; i++) {
          const s = hotF[i], v = s.src.value;
          if (v == null) throw Error('Missing uniform ' + s.label);
          pf[payloadWordOff + s.off] = v;
        }
        const hotOp = B.hotOp;
        for (let i = 0, n = hotOp.length; i < n; i++) {
          const s = hotOp[i], v = s.src.opacity;
          if (v == null) throw Error('Missing uniform ' + s.label);
          pf[payloadWordOff + s.off] = v;
        }
        const hotT = B.hotT;
        for (let i = 0, n = hotT.length; i < n; i++) {
          const s = hotT[i], c = s.src.color, o = payloadWordOff + s.off;
          if (c == null) throw Error('Missing uniform ' + s.label);
          pf[o] = c.r; pf[o + 1] = c.g; pf[o + 2] = c.b;
        }
        const hotC = B.hotC;
        for (let i = 0, n = hotC.length; i < n; i++) {
          const s = hotC[i], v = s.src.value, o = payloadWordOff + s.off;
          if (v && v.isColor) { pf[o] = v.r; pf[o + 1] = v.g; pf[o + 2] = v.b; }
          else packGenericValue(v, pf, ui, o, 'vec3', 1, s.label);
        }

        const fSh = B.fShCnt;
        if (fSh > 0) {
          const fSrc = B.fShSrc, fSls = B.fShSlots;
          for (let i = 0, sf = B.fShF64, o = payloadWordOff + B.fShBase; i < fSh; i++, sf++, o++) {
            const v = fSrc[i].value;
            if (v == null) throw Error('Missing uniform ' + fSls[i].label);
            sF64[sf] = v;
            pf[o] = v;
          }
        }
        const opSh = B.opShCnt;
        if (opSh > 0) {
          const opSrc = B.opShSrc, opSls = B.opShSlots;
          for (let i = 0, sf = B.opShF64, o = payloadWordOff + B.opShBase; i < opSh; i++, sf++, o++) {
            const v = opSrc[i].opacity;
            if (v == null) throw Error('Missing uniform ' + opSls[i].label);
            sF64[sf] = v;
            pf[o] = v;
          }
        }
        const tSh = B.tShCnt;
        if (tSh > 0) {
          const tSrc = B.tShSrc, tSls = B.tShSlots;
          for (let i = 0, sf = B.tShF64, o = payloadWordOff + B.tShBase; i < tSh; i++, sf += 3, o += 3) {
            const c = tSrc[i].color;
            if (c == null) throw Error('Missing uniform ' + tSls[i].label);
            sF64[sf] = c.r; sF64[sf + 1] = c.g; sF64[sf + 2] = c.b;
            pf[o] = c.r; pf[o + 1] = c.g; pf[o + 2] = c.b;
          }
        }
        const cSh = B.cShCnt;
        if (cSh > 0) {
          const cSrc = B.cShSrc, sls = B.cShSlots;
          for (let i = 0, sf = B.cShF64, o = payloadWordOff + B.cShBase; i < cSh; i++, sf += 3, o += 3) {
            const v = cSrc[i].value;
            if (v && v.isColor) {
              sF64[sf] = v.r; sF64[sf + 1] = v.g; sF64[sf + 2] = v.b;
              sObj[sls[i].shObjIdx] = null;
              pf[o] = v.r; pf[o + 1] = v.g; pf[o + 2] = v.b;
            } else {
              sObj[sls[i].shObjIdx] = snapshotSharedSlot(sls[i]);
              packGenericValue(v, pf, ui, o, 'vec3', 1, sls[i].label);
            }
          }
        }

        const v2Src = B.v2Src, nV2 = v2Src.length;
        if (nV2 > 0) {
          let o = payloadWordOff + B.v2Base;
          const v2Sh = B.v2ShCnt;
          if (v2Sh > 0) {
            const sls = B.v2ShSlots;
            for (let i = 0, sf = B.v2ShF64; i < v2Sh; i++, sf += 2) {
              const v = v2Src[i].value;
              if (v && v.x !== undefined) {
                sF64[sf] = v.x; sF64[sf + 1] = v.y;
                sObj[sls[i].shObjIdx] = null;
                pf[o] = v.x; pf[o + 1] = v.y;
              } else {
                sObj[sls[i].shObjIdx] = snapshotSharedSlot(sls[i]);
                packGenericValue(v, pf, ui, o, 'vec2', 1, 'vec2');
              }
              o += 2;
            }
          }
          for (let i = v2Sh; i < nV2; i++) {
            const v = v2Src[i].value;
            if (v && v.x !== undefined) { pf[o] = v.x; pf[o + 1] = v.y; }
            else packGenericValue(v, pf, ui, o, 'vec2', 1, 'vec2');
            o += 2;
          }
        }

        const v3Src = B.v3Src, nV3 = v3Src.length;
        if (nV3 > 0) {
          let o = payloadWordOff + B.v3Base;
          const v3Sh = B.v3ShCnt;
          if (v3Sh > 0) {
            const sls = B.v3ShSlots;
            for (let i = 0, sf = B.v3ShF64; i < v3Sh; i++, sf += 3) {
              const v = v3Src[i].value;
              if (v && v.x !== undefined) {
                sF64[sf] = v.x; sF64[sf + 1] = v.y; sF64[sf + 2] = v.z;
                sObj[sls[i].shObjIdx] = null;
                pf[o] = v.x; pf[o + 1] = v.y; pf[o + 2] = v.z;
              } else {
                sObj[sls[i].shObjIdx] = snapshotSharedSlot(sls[i]);
                packGenericValue(v, pf, ui, o, 'vec3', 1, 'vec3');
              }
              o += 3;
            }
          }
          for (let i = v3Sh; i < nV3; i++) {
            const v = v3Src[i].value;
            if (v && v.x !== undefined) { pf[o] = v.x; pf[o + 1] = v.y; pf[o + 2] = v.z; }
            else packGenericValue(v, pf, ui, o, 'vec3', 1, 'vec3');
            o += 3;
          }
        }

        const v4Src = B.v4Src, nV4 = v4Src.length;
        if (nV4 > 0) {
          let o = payloadWordOff + B.v4Base;
          const v4Sh = B.v4ShCnt;
          if (v4Sh > 0) {
            const sls = B.v4ShSlots;
            for (let i = 0, sf = B.v4ShF64; i < v4Sh; i++, sf += 4) {
              const v = v4Src[i].value;
              if (v && v.x !== undefined) {
                sF64[sf] = v.x; sF64[sf + 1] = v.y; sF64[sf + 2] = v.z; sF64[sf + 3] = v.w;
                sObj[sls[i].shObjIdx] = null;
                pf[o] = v.x; pf[o + 1] = v.y; pf[o + 2] = v.z; pf[o + 3] = v.w;
              } else {
                sObj[sls[i].shObjIdx] = snapshotSharedSlot(sls[i]);
                packGenericValue(v, pf, ui, o, 'vec4', 1, 'vec4');
              }
              o += 4;
            }
          }
          for (let i = v4Sh; i < nV4; i++) {
            const v = v4Src[i].value;
            if (v && v.x !== undefined) { pf[o] = v.x; pf[o + 1] = v.y; pf[o + 2] = v.z; pf[o + 3] = v.w; }
            else packGenericValue(v, pf, ui, o, 'vec4', 1, 'vec4');
            o += 4;
          }
        }

        const m4Src = B.m4Src, nM4 = m4Src.length;
        if (nM4 > 0) {
          let o = payloadWordOff + B.m4Base;
          const m4Sh = B.m4ShCnt;
          if (m4Sh > 0) {
            const sls = B.m4ShSlots;
            for (let i = 0, sf = B.m4ShF64; i < m4Sh; i++, sf += 16) {
              const v = m4Src[i].value;
              if (v == null) throw Error('Missing uniform');
              sF64.set(v.elements, sf);
              sObj[sls[i].shObjIdx] = null;
              pf.set(v.elements, o);
              o += 16;
            }
          }
          for (let i = m4Sh; i < nM4; i++) {
            const v = m4Src[i].value;
            if (v == null) throw Error('Missing uniform');
            pf.set(v.elements, o);
            o += 16;
          }
        }

        const av2Src = B.av2Src, nAv2 = av2Src.length;
        if (nAv2 > 0) {
          let o = payloadWordOff + B.av2Base;
          const av2Cnt = B.av2Cnt, av2Sh = B.av2ShCnt;
          if (av2Sh > 0) {
            const sls = B.av2ShSlots, shF64 = B.av2ShF64, shObj = B.av2ShObj;
            for (let i = 0; i < av2Sh; i++) {
              const arr = av2Src[i].value, cnt = av2Cnt[i];
              if (arr && typeof arr[0] !== 'number') {
                let dst = shF64[i], ok = true;
                for (let k = 0; k < cnt; k++) {
                  const p = arr[k];
                  if (p) {
                    sF64[dst] = p.x; sF64[dst + 1] = p.y;
                    pf[o] = p.x; pf[o + 1] = p.y; pf[o + 2] = 0; pf[o + 3] = 0;
                  } else {
                    ok = false;
                    pf[o] = 0; pf[o + 1] = 0; pf[o + 2] = 0; pf[o + 3] = 0;
                  }
                  dst += 4; o += 4;
                }
                sObj[shObj[i]] = ok ? null : snapshotSharedSlot(sls[i]);
              } else {
                sObj[shObj[i]] = snapshotSharedSlot(sls[i]);
                packGenericValue(arr, pf, ui, o, 'vec2', cnt, 'vec2[]');
                o += cnt * 4;
              }
            }
          }
          for (let i = av2Sh; i < nAv2; i++) {
            const arr = av2Src[i].value, cnt = av2Cnt[i];
            if (arr && typeof arr[0] !== 'number') {
              for (let k = 0; k < cnt; k++) {
                const p = arr[k];
                if (p) { pf[o] = p.x; pf[o + 1] = p.y; pf[o + 2] = 0; pf[o + 3] = 0; }
                else { pf[o] = 0; pf[o + 1] = 0; pf[o + 2] = 0; pf[o + 3] = 0; }
                o += 4;
              }
            } else {
              packGenericValue(arr, pf, ui, o, 'vec2', cnt, 'vec2[]');
              o += cnt * 4;
            }
          }
        }

        const av3Src = B.av3Src, nAv3 = av3Src.length;
        if (nAv3 > 0) {
          let o = payloadWordOff + B.av3Base;
          const av3Cnt = B.av3Cnt, av3Sh = B.av3ShCnt;
          if (av3Sh > 0) {
            const sls = B.av3ShSlots, shF64 = B.av3ShF64, shObj = B.av3ShObj;
            for (let i = 0; i < av3Sh; i++) {
              const arr = av3Src[i].value, cnt = av3Cnt[i];
              if (arr && typeof arr[0] !== 'number') {
                let dst = shF64[i], ok = true;
                for (let k = 0; k < cnt; k++) {
                  const p = arr[k];
                  if (p) {
                    sF64[dst] = p.x; sF64[dst + 1] = p.y; sF64[dst + 2] = p.z;
                    pf[o] = p.x; pf[o + 1] = p.y; pf[o + 2] = p.z; pf[o + 3] = 0;
                  } else {
                    ok = false;
                    pf[o] = 0; pf[o + 1] = 0; pf[o + 2] = 0; pf[o + 3] = 0;
                  }
                  dst += 4; o += 4;
                }
                sObj[shObj[i]] = ok ? null : snapshotSharedSlot(sls[i]);
              } else {
                sObj[shObj[i]] = snapshotSharedSlot(sls[i]);
                packGenericValue(arr, pf, ui, o, 'vec3', cnt, 'vec3[]');
                o += cnt * 4;
              }
            }
          }
          for (let i = av3Sh; i < nAv3; i++) {
            const arr = av3Src[i].value, cnt = av3Cnt[i];
            if (arr && typeof arr[0] !== 'number') {
              for (let k = 0; k < cnt; k++) {
                const p = arr[k];
                if (p) { pf[o] = p.x; pf[o + 1] = p.y; pf[o + 2] = p.z; pf[o + 3] = 0; }
                else { pf[o] = 0; pf[o + 1] = 0; pf[o + 2] = 0; pf[o + 3] = 0; }
                o += 4;
              }
            } else {
              packGenericValue(arr, pf, ui, o, 'vec3', cnt, 'vec3[]');
              o += cnt * 4;
            }
          }
        }

        const av4Src = B.av4Src, nAv4 = av4Src.length;
        if (nAv4 > 0) {
          let o = payloadWordOff + B.av4Base;
          const av4Cnt = B.av4Cnt, av4Sh = B.av4ShCnt;
          if (av4Sh > 0) {
            const sls = B.av4ShSlots, shF64 = B.av4ShF64, shObj = B.av4ShObj;
            for (let i = 0; i < av4Sh; i++) {
              const arr = av4Src[i].value, cnt = av4Cnt[i];
              if (arr && typeof arr[0] !== 'number') {
                let dst = shF64[i], ok = true;
                for (let k = 0; k < cnt; k++) {
                  const p = arr[k];
                  if (p) {
                    sF64[dst] = p.x; sF64[dst + 1] = p.y; sF64[dst + 2] = p.z; sF64[dst + 3] = p.w;
                    pf[o] = p.x; pf[o + 1] = p.y; pf[o + 2] = p.z; pf[o + 3] = p.w;
                  } else {
                    ok = false;
                    pf[o] = 0; pf[o + 1] = 0; pf[o + 2] = 0; pf[o + 3] = 0;
                  }
                  dst += 4; o += 4;
                }
                sObj[shObj[i]] = ok ? null : snapshotSharedSlot(sls[i]);
              } else {
                sObj[shObj[i]] = snapshotSharedSlot(sls[i]);
                packGenericValue(arr, pf, ui, o, 'vec4', cnt, 'vec4[]');
                o += cnt * 4;
              }
            }
          }
          for (let i = av4Sh; i < nAv4; i++) {
            const arr = av4Src[i].value, cnt = av4Cnt[i];
            if (arr && typeof arr[0] !== 'number') {
              for (let k = 0; k < cnt; k++) {
                const p = arr[k];
                if (p) { pf[o] = p.x; pf[o + 1] = p.y; pf[o + 2] = p.z; pf[o + 3] = p.w; }
                else { pf[o] = 0; pf[o + 1] = 0; pf[o + 2] = 0; pf[o + 3] = 0; }
                o += 4;
              }
            } else {
              packGenericValue(arr, pf, ui, o, 'vec4', cnt, 'vec4[]');
              o += cnt * 4;
            }
          }
        }

        const other = B.otherSlots, nOth = other.length;
        if (nOth > 0) {
          const othSh = B.otherShCnt;
          for (let i = 0; i < othSh; i++) {
            const s = other[i];
            if (s.kind === K_INT) sF64[s.shF64Off] = s.src.value;
            else if (s.kind === K_MAT3 && s.src.value?.elements) {
              sF64.set(s.src.value.elements, s.shF64Off);
              sObj[s.shObjIdx] = null;
            } else {
              sObj[s.shObjIdx] = snapshotSharedSlot(s);
            }
            packSlot(s, pf, ui, payloadWordOff + s.off);
          }
          for (let i = othSh; i < nOth; i++) {
            const s = other[i];
            packSlot(s, pf, ui, payloadWordOff + s.off);
          }
        }
      }

      tCount = 0;
      pCount = 0;
      const pSeq = ++B.patchSeq;
      const patchRecs = B.patchRecs;
      const patchMasks = B.patchMasks;
      const patchStamp = B.patchStamp;
      const patchPos = B.patchPos;

      let layoutChanged = false;
      const revision = storage.revision;
      const invSame = B.invalidGen === storage.invalidGen;
      let same = !stable && B.bound === revision - 1 && B.epoch === bindingRevision
        && (!B.hasSupercell || B.lastReduceStorm === mainPassEligibleStorm);

      const drawnRecs = B.drawnRecs;

      if (same) {
        const undrawn = B.undrawnRecs;
        for (let i = 0, nu = undrawn.length; i < nu; i++) {
          const r = undrawn[i];
          const lm = r.layersObj.mask;
          if (lm !== r.layers || r.node.onBeforeRender !== r.obr
              || (effVisible[r.nodeIdx] && (r.watchMatVis ? r.matVis : r.material.visible) && (lm & passMaskAll) !== 0)) {
            same = false;
            break;
          }
        }
        if (same && B.unwatchedMatVisRecs.length > 0) {
          const uw = B.unwatchedMatVisRecs;
          for (let i = 0, nuw = uw.length; i < nuw; i++) {
            if (!uw[i].material.visible) { same = false; break; }
          }
        }
        if (same && mainPassEligibleStorm && B.supercellRecs.length > 0) {
          const srs = B.supercellRecs;
          for (let i = 0, ns = srs.length; i < ns; i++) {
            const rr = recs[srs[i].resolverRec];
            if (!rr.drawn || !rr.drawItem || (!invSame && (rr.drawItem.seen < 0 || !rr.drawItem.current))) {
              same = false;
              break;
            }
          }
        }
      }

      if (same) {
        const nd = drawnRecs.length;
        let to = transformBase >> 3;
        for (let di = 0; di < nd; di++) {
          const r = drawnRecs[di];
          if (!effVisible[r.nodeIdx] || r.layersObj.mask !== r.layers || r.node.onBeforeRender !== r.obr) {
            same = false;
            break;
          }
          ui[to * 2] = r.ri;
          fp.set(r.matElems, to + 1);
          to += 17;
        }
        if (same && passMaskAll !== B.passMaskAll) {
          for (let di = 0; di < nd; di++) {
            if ((drawnRecs[di].layers & passMaskAll) === 0) { same = false; break; }
          }
        }
        if (same && !invSame) {
          for (let di = 0; di < nd; di++) {
            const it = drawnRecs[di].drawItem;
            if (!it || it.seen < 0 || !it.current) { same = false; break; }
          }
        }
      }

      if (same) {
        if (!invSame) {
          const refs = B.boundAttrs;
          for (let i = 0, n = refs.length; i < n; i++) {
            const ref = refs[i], v = ref.v;
            if (ref.entry && (ref.entry.seen < 0 || !ref.entry.current)) { same = false; break; }
            if (ref.version === v.version) continue;
            if (ref.kind === 2) {
              const id = storage.texture(v);
              if (id === 0 && !ref.allowPlanar) throw Error('Unexpected landscape render target');
              ref.version = v.version;
              ref.id = id;
              const entry = storage.lookup(v);
              ref.entry = entry;
              if (ref.liveIdx >= 0) B.liveEntries[ref.liveIdx] = entry;
              const owners = ref.owners;
              for (let k = 0; k < owners.length; k += 2) {
                const ri = owners[k], ti = owners[k + 1];
                recs[ri].texIds[ti] = id;
                if (patchStamp[ri] === pSeq) patchMasks[patchPos[ri]] |= 64;
                else { patchStamp[ri] = pSeq; patchPos[ri] = pCount; patchRecs[pCount] = ri; patchMasks[pCount++] = 64; }
              }
            } else {
              if ((ref.kind === 4 ? storage.index(v) : storage.attribute(v)) !== ref.id) { same = false; break; }
              ref.version = v.version;
            }
          }
        } else {
          const hot = B.hotAttrs;
          for (let i = 0, n = hot.length; i < n; i++) {
            const ref = hot[i], v = ref.v;
            if (ref.version === v.version) continue;
            if (ref.kind === 2) {
              const aBefore = storage.addGen, iBefore = storage.invalidGen;
              const id = storage.texture(v);
              if (id === 0 && !ref.allowPlanar) throw Error('Unexpected landscape render target');
              ref.version = v.version;
              ref.id = id;
              const entry = storage.lookup(v);
              ref.entry = entry;
              if (ref.liveIdx >= 0) B.liveEntries[ref.liveIdx] = entry;
              B.addGen += storage.addGen - aBefore;
              B.invalidGen += storage.invalidGen - iBefore;
              const owners = ref.owners;
              for (let k = 0; k < owners.length; k += 2) {
                const ri = owners[k], ti = owners[k + 1];
                recs[ri].texIds[ti] = id;
                if (patchStamp[ri] === pSeq) patchMasks[patchPos[ri]] |= 64;
                else { patchStamp[ri] = pSeq; patchPos[ri] = pCount; patchRecs[pCount] = ri; patchMasks[pCount++] = 64; }
              }
            } else {
              if ((ref.kind === 4 ? storage.index(v) : storage.attribute(v)) !== ref.id) { same = false; break; }
              ref.version = v.version;
            }
          }
          if (same && B.coldVerEpoch !== coldVersionRev) {
            const cold = B.coldAttrs;
            for (let i = cold.length - 1; i >= 0; i--) {
              const ref = cold[i], v = ref.v;
              if (ref.version === v.version) continue;
              if (ref.kind === 2) {
                const aBefore = storage.addGen, iBefore = storage.invalidGen;
                const id = storage.texture(v);
                if (id === 0 && !ref.allowPlanar) throw Error('Unexpected landscape render target');
                ref.version = v.version;
                ref.id = id;
                const entry = storage.lookup(v);
                ref.entry = entry;
                if (ref.liveIdx >= 0) B.liveEntries[ref.liveIdx] = entry;
                B.addGen += storage.addGen - aBefore;
                B.invalidGen += storage.invalidGen - iBefore;
                const owners = ref.owners;
                for (let k = 0; k < owners.length; k += 2) {
                  const ri = owners[k], ti = owners[k + 1];
                  recs[ri].texIds[ti] = id;
                  if (patchStamp[ri] === pSeq) patchMasks[patchPos[ri]] |= 64;
                  else { patchStamp[ri] = pSeq; patchPos[ri] = pCount; patchRecs[pCount] = ri; patchMasks[pCount++] = 64; }
                }
              } else {
                if ((ref.kind === 4 ? storage.index(v) : storage.attribute(v)) !== ref.id) { same = false; break; }
                ref.version = v.version;
              }
              const last = cold.pop();
              if (i < cold.length) cold[i] = last;
              hot.push(ref);
              if (ref.meta && ref.meta.owner === feedId) unwrapHotVersion(v, ref.meta);
            }
            if (same) B.coldVerEpoch = coldVersionRev;
          }
        }
      }

      if (same) {
        tCount = drawnRecs.length;
        const hotP = B.hotPropRecs;
        for (let i = 0, nh = hotP.length; i < nh; i++) {
          const r = hotP[i];
          const draw = r.drawRange, cSrc = r.countSrc, num = cSrc ? cSrc.count : draw.count;
          const im = r.instMode;
          const count = im === 0 ? 1 : im === 1 ? r.node.count : r.geometry.instanceCount;
          let mask = 0;
          if (draw.start !== r.r0 || draw.count !== r.r1 || num !== r.r2 || count !== r.r3) {
            r.r0 = draw.start; r.r1 = draw.count; r.r2 = num; r.r3 = count;
            mask |= 2;
          }
          const src = r.sphereSource;
          let bs = src.boundingSphere;
          if (!bs) { computeFastSphere(src); bs = src.boundingSphere; }
          const bc = bs.center;
          if (r.bs !== bs || r.sx !== bc.x || r.sy !== bc.y || r.sz !== bc.z || r.sr !== bs.radius) {
            r.bs = bs; r.bc = bc;
            r.sx = bc.x; r.sy = bc.y; r.sz = bc.z; r.sr = bs.radius;
            mask |= 32;
          }
          if (mask) {
            const ri = r.ri;
            if (patchStamp[ri] === pSeq) patchMasks[patchPos[ri]] |= mask;
            else { patchStamp[ri] = pSeq; patchPos[ri] = pCount; patchRecs[pCount] = ri; patchMasks[pCount++] = mask; }
          }
        }
        const ic = B.instCountRecs;
        for (let i = 0, ni = ic.length; i < ni; i++) {
          const r = ic[i];
          const count = r.node.count;
          if (count !== r.r3) {
            const draw = r.drawRange, cSrc = r.countSrc, num = cSrc ? cSrc.count : draw.count;
            r.r0 = draw.start; r.r1 = draw.count; r.r2 = num; r.r3 = count;
            const ri = r.ri;
            if (patchStamp[ri] === pSeq) patchMasks[patchPos[ri]] |= 2;
            else { patchStamp[ri] = pSeq; patchPos[ri] = pCount; patchRecs[pCount] = ri; patchMasks[pCount++] = 2; }
          }
        }
        if (B.coldPropEpoch !== coldPropRev) {
          const coldP = B.coldPropRecs;
          let anyUnwrapped = false;
          for (let i = coldP.length - 1; i >= 0; i--) {
            const r = coldP[i];
            let changed = false;
            const ms = r.propMetas;
            for (let j = 0; j < ms.length; j++) if (ms[j].dirty || ms[j].unwrapped) { changed = true; break; }
            const draw = r.drawRange, cSrc = r.countSrc, num = cSrc ? cSrc.count : draw.count;
            const im = r.instMode;
            const count = im === 0 ? 1 : im === 1 ? r.node.count : r.geometry.instanceCount;
            let mask = 0;
            if (draw.start !== r.r0 || draw.count !== r.r1 || num !== r.r2 || count !== r.r3) {
              r.r0 = draw.start; r.r1 = draw.count; r.r2 = num; r.r3 = count;
              mask |= 2;
              changed = true;
            }
            const src = r.sphereSource;
            let bs = src.boundingSphere;
            if (!bs) { computeFastSphere(src); bs = src.boundingSphere; }
            const bc = bs.center;
            if (r.bs !== bs || r.sx !== bc.x || r.sy !== bc.y || r.sz !== bc.z || r.sr !== bs.radius) {
              r.bs = bs; r.bc = bc;
              r.sx = bc.x; r.sy = bc.y; r.sz = bc.z; r.sr = bs.radius;
              mask |= 32;
              changed = true;
            }
            if (mask) {
              const ri = r.ri;
              if (patchStamp[ri] === pSeq) patchMasks[patchPos[ri]] |= mask;
              else { patchStamp[ri] = pSeq; patchPos[ri] = pCount; patchRecs[pCount] = ri; patchMasks[pCount++] = mask; }
            }
            if (changed) {
              const last = coldP.pop();
              if (i < coldP.length) coldP[i] = last;
              hotP.push(r);
              if (r.instMode === 1) {
                const ii = ic.indexOf(r);
                if (ii >= 0) { const il = ic.pop(); if (ii < ic.length) ic[ii] = il; }
              }
              for (let j = 0; j < ms.length; j++) if (unwrapProp(ms[j], feedId)) anyUnwrapped = true;
            }
          }
          if (anyUnwrapped) {
            for (let i = coldP.length - 1; i >= 0; i--) {
              const ms = coldP[i].propMetas;
              let hit = false;
              for (let j = 0; j < ms.length; j++) if (ms[j].unwrapped) { hit = true; break; }
              if (hit) {
                const r = coldP[i];
                const last = coldP.pop();
                if (i < coldP.length) coldP[i] = last;
                hotP.push(r);
                if (r.instMode === 1) {
                  const ii = ic.indexOf(r);
                  if (ii >= 0) { const il = ic.pop(); if (ii < ic.length) ic[ii] = il; }
                }
              }
            }
          }
          B.coldPropEpoch = coldPropRev;
        }
        if (B.coversAll && B.addGen === storage.addGen && B.invalidGen === storage.invalidGen && B.liveEntries.length === storage.liveCount) {
          storage.touchAll();
        } else {
          storage.touch(B.liveEntries);
        }
        B.bound = revision;
        break;
      }

      tCount = 0;
      pCount = 0;
      const pSeqSlow = ++B.patchSeq;

      for (let ri = 0; ri < nRecs; ri++) {
        const r = recs[ri];
        if (r.companion) r.drawn = false;
      }

      for (let ri = 0; ri < nRecs; ri++) {
        const r = recs[ri];
        if (r.companion) continue;
        const node = r.node;
        const mat = r.material;
        const g = r.geometry;
        if (node.material !== mat || node.geometry !== g) { layoutChanged = true; break; }
        if (node.onBeforeRender !== r.obr) { layoutChanged = true; break; }
        if (node.layers !== r.layersObj) r.layersObj = node.layers;
        const drawn = !!(effVisible[r.nodeIdx] && mat.visible && (r.layersObj.mask & passMaskAll) !== 0);
        r.drawn = drawn;
        if (!effVisible[r.nodeIdx]) continue;
        if (!mat.visible) {
          if (r.flags & 4) {
            r.flags = flagsOf(node, false);
            r.side = mat.side;
            r.force = mat.forceSinglePass ? 1 : 0;
            r.forceBool = mat.forceSinglePass;
            if (patchStamp[ri] === pSeqSlow) patchMasks[patchPos[ri]] |= 16;
            else { patchStamp[ri] = pSeqSlow; patchPos[ri] = pCount; patchRecs[pCount] = ri; patchMasks[pCount++] = 16; }
          }
          continue;
        }
        const layers = r.layersObj.mask;
        if ((layers & passMaskAll) === 0) {
          if (layers !== r.layers) {
            r.layers = layers;
            if (patchStamp[ri] === pSeqSlow) patchMasks[patchPos[ri]] |= 8;
            else { patchStamp[ri] = pSeqSlow; patchPos[ri] = pCount; patchRecs[pCount] = ri; patchMasks[pCount++] = 8; }
          }
          continue;
        }

        let mask = 0;
        const idx = g.index;
        const item = storage.draw(node, true);
        if (item.layout !== r.layoutObj) { layoutChanged = true; break; }
        r.drawItem = item;
        if (item.id !== r.drawId) { mask |= 1; r.drawId = item.id; }
        r.indexObj = idx; r.indexVer = idx ? idx.version : -1;
        r.posAttr = g.attributes.position || null;
        r.countSrc = idx || r.posAttr;
        for (let j = 0; j < r.attrCount; j++) {
          const k = r.attrKind[j];
          const obj = k === 0 ? g.attributes[r.attrNames[j]] : k === 1 ? node.instanceMatrix : node.instanceColor;
          r.attrObjs[j] = obj; r.attrVers[j] = obj ? obj.version : -1;
        }
        for (let k = 0; k < r.texCount; k++) {
          const obj = r.isShader ? r.texEntries[k]?.value : mat.map;
          const id = storage.texture(obj);
          if (id === 0 && r.texNames[k] !== 'planar') throw Error('Unexpected landscape render target');
          r.texObjs[k] = obj; r.texVers[k] = obj ? obj.version : -1;
          if (id !== r.texIds[k]) { r.texIds[k] = id; mask |= 64; }
        }
        const draw = g.drawRange;
        r.drawRange = draw;
        const num = idx ? idx.count : g.attributes.position ? g.attributes.position.count : draw.count;
        const im = r.instMode;
        const instances = im === 0 ? 1 : im === 1 ? node.count : g.instanceCount;
        if (r.r0 !== draw.start || r.r1 !== draw.count || r.r2 !== num || r.r3 !== instances) {
          mask |= 2;
          r.r0 = draw.start; r.r1 = draw.count; r.r2 = num; r.r3 = instances;
        }
        if (node.renderOrder !== r.renderOrder) { mask |= 4; r.renderOrder = node.renderOrder; }
        if (layers !== r.layers) { mask |= 8; r.layers = layers; }
        if (node.frustumCulled !== r.culled || mat.side !== r.side || mat.forceSinglePass !== r.forceBool
          || ((r.flags & 1) !== 0) !== mat.transparent || (r.flags & 4) === 0 || node.name !== r.name) {
          const flags = flagsOf(node, false);
          if ((flags & 16) !== (r.flags & 16)) { layoutChanged = true; break; }
          r.flags = flags; r.side = mat.side; r.force = mat.forceSinglePass ? 1 : 0;
          r.culled = node.frustumCulled; r.forceBool = mat.forceSinglePass; r.name = node.name;
          mask |= 16;
        }
        const src = r.sphereSource;
        let bs = src.boundingSphere;
        let sphereChanged = false;
        if (bs !== r.bs || !bs) {
          if (!bs) { computeFastSphere(src); bs = src.boundingSphere; }
          r.bs = bs;
          r.bc = bs.center;
          sphereChanged = true;
        }
        const bc = r.bc;
        if (sphereChanged || r.sx !== bc.x || r.sy !== bc.y || r.sz !== bc.z || r.sr !== bs.radius) {
          mask |= 32;
          r.sx = bc.x; r.sy = bc.y; r.sz = bc.z; r.sr = bs.radius;
        }
        if (mask) {
          if (patchStamp[ri] === pSeqSlow) patchMasks[patchPos[ri]] |= mask;
          else { patchStamp[ri] = pSeqSlow; patchPos[ri] = pCount; patchRecs[pCount] = ri; patchMasks[pCount++] = mask; }
        }
        const to = (transformBase + tCount * SIZES.transform) >> 3;
        ui[to * 2] = ri;
        fp.set(r.matElems, to + 1);
        tCount++;

        if (r.resolverRec !== INVALID_INDEX && mainPassEligibleStorm) {
          const rr = recs[r.resolverRec];
          rr.node.material.side = mat.side;
          rr.node.matrixWorld.copy(node.matrixWorld);
          const rItem = storage.draw(rr.node, false);
          if (rItem.layout !== rr.layoutObj) { layoutChanged = true; break; }
          rr.drawItem = rItem;
          rr.drawn = true;
          let rMask = 0;
          if (rItem.id !== rr.drawId) { rMask |= 1; rr.drawId = rItem.id; }
          for (let j = 0; j < rr.attrCount; j++) {
            const k = rr.attrKind[j];
            const obj = k === 0 ? rr.geometry.attributes[rr.attrNames[j]] : k === 1 ? rr.node.instanceMatrix : rr.node.instanceColor;
            rr.attrObjs[j] = obj; rr.attrVers[j] = obj ? obj.version : -1;
          }
          for (let k = 0; k < rr.texCount; k++) {
            const obj = rr.isShader ? rr.texEntries[k]?.value : rr.material.map;
            const id = storage.texture(obj);
            if (id === 0 && rr.texNames[k] !== 'planar') throw Error('Unexpected landscape render target');
            rr.texObjs[k] = obj; rr.texVers[k] = obj ? obj.version : -1;
            if (id !== rr.texIds[k]) { rr.texIds[k] = id; rMask |= 64; }
          }
          if (rMask) {
            const rri = r.resolverRec;
            if (patchStamp[rri] === pSeqSlow) patchMasks[patchPos[rri]] |= rMask;
            else { patchStamp[rri] = pSeqSlow; patchPos[rri] = pCount; patchRecs[pCount] = rri; patchMasks[pCount++] = rMask; }
          }
        }
      }

      if (!layoutChanged) {
        releaseLiveOwners(B);
        buildLiveWatch(B, storage, feedId, passMaskAll);
        B.lastReduceStorm = mainPassEligibleStorm;
        B.bound = revision;
        break;
      }
      releaseAllOwners(B);
      stable = buildStable(nodes, parents);
      B = built;
    }

    const recs = B.records;
    const effVisible = B.visibility;
    const patchBase = transformBase + tCount * SIZES.transform;
    const patchRecs = B.patchRecs;
    const patchMasks = B.patchMasks;
    for (let i = 0; i < pCount; i++) {
      const ri = patchRecs[i];
      const r = recs[ri];
      const j = (patchBase + i * SIZES.patch) >> 3;
      const k = j * 2;
      ui[k] = ri;
      ui[k + 1] = patchMasks[i];
      ui[k + 2] = r.drawId;
      ui[k + 3] = r.layers;
      ui[k + 4] = r.flags;
      ui[k + 5] = r.side;
      ui[k + 6] = r.force;
      fp[j + 4] = r.renderOrder;
      fp[j + 5] = r.sx; fp[j + 6] = r.sy; fp[j + 7] = r.sz; fp[j + 8] = r.sr;
      fp[j + 9] = r.r0; fp[j + 10] = r.r1; fp[j + 11] = r.r2; fp[j + 12] = r.r3;
      const tc = r.texCount;
      for (let t = 0; t < tc; t++) ui[k + 26 + t] = r.texIds[t];
      for (let t = tc; t < 8; t++) ui[k + 26 + t] = 0;
    }

    const overrideBase = patchBase + pCount * SIZES.patch;
    const dynRecObjs = B.dynRecObjs;
    const nDyn = dynRecObjs.length;
    const shared = B.sharedDynSlotObjs;
    let ovU = B.overrideWords;
    let ovF = B.overrideFloats;
    let ovNext = 0;
    let ovCount = 0;
    let hazard = false;

    if (nDyn > 0) {
      const revBefore = bindingRevision;
      const savedRanges = B.savedRanges;
      const savedVis = B.savedVis;
      for (let d = 0; d < nDyn; d++) {
        const r = dynRecObjs[d];
        savedRanges[d * 2] = r.drawRange.start;
        savedRanges[d * 2 + 1] = r.drawRange.count;
        savedVis[d] = (r.node.visible ? 1 : 0) | (r.material.visible ? 2 : 0);
      }

      for (let pi = 0; pi < passCount; pi++) {
        const pass = passPool[pi];
        const cam = pass.camera;
        const camMask = cam.layers.mask;
        viewport.x = 0;
        viewport.y = pass.totalHeight - pass.top - pass.height;
        viewport.z = pass.width;
        viewport.w = pass.height;
        for (let d = 0; d < nDyn; d++) {
          const r = dynRecObjs[d];
          if (!(r.layersObj.mask & camMask)) continue;
          if (!effVisible[r.nodeIdx] || !r.material.visible) continue;
          const node = r.node;
          node.onBeforeRender(queried, scene, cam, r.geometry, r.material, null);
          const payOff = ovNext;
          const ownW = r.dynOwnWords;
          if (ownW > 0) {
            if (ovNext + ownW > ovU.length) {
              const bigger = new Uint32Array(Math.max(ovNext + ownW, ovU.length * 2));
              bigger.set(ovU);
              ovU = B.overrideWords = bigger;
              ovF = B.overrideFloats = new Float32Array(ovU.buffer);
            }
            const ownSlots = r.dynOwnSlotObjs;
            for (let f = 0, nf = ownSlots.length; f < nf; f++) {
              const sl = ownSlots[f];
              const kind = sl.kind;
              if (kind === K_FLOAT) {
                const v = sl.src.value;
                if (v == null) throw Error('Missing uniform ' + sl.label);
                ovF[ovNext] = v;
              } else if (kind === K_VEC4) {
                const v = sl.src.value;
                if (v && v.x !== undefined) { ovF[ovNext] = v.x; ovF[ovNext + 1] = v.y; ovF[ovNext + 2] = v.z; ovF[ovNext + 3] = v.w; }
                else packSlot(sl, ovF, ovU, ovNext);
              } else if (kind === K_VEC2) {
                const v = sl.src.value;
                if (v && v.x !== undefined) { ovF[ovNext] = v.x; ovF[ovNext + 1] = v.y; }
                else packSlot(sl, ovF, ovU, ovNext);
              } else if (kind === K_VEC3) {
                const v = sl.src.value;
                if (v && v.x !== undefined) { ovF[ovNext] = v.x; ovF[ovNext + 1] = v.y; ovF[ovNext + 2] = v.z; }
                else packSlot(sl, ovF, ovU, ovNext);
              } else {
                packSlot(sl, ovF, ovU, ovNext);
              }
              ovNext += sl.words;
            }
          }
          const draw = r.drawRange;
          const cSrc = r.countSrc;
          const num = cSrc ? cSrc.count : draw.count;
          const im = r.instMode;
          const instances = im === 0 ? 1 : im === 1 ? node.count : r.geometry.instanceCount;
          const j = (overrideBase + ovCount * SIZES.override) >> 3;
          const k = j * 2;
          ui[k] = pi;
          ui[k + 1] = r.ri;
          ui[k + 2] = payOff;
          ui[k + 3] = ovNext - payOff;
          fp[j + 2] = draw.start;
          fp[j + 3] = draw.count;
          fp[j + 4] = num;
          fp[j + 5] = instances;
          fp.set(r.matElems, j + 6);
          ovCount++;
        }
      }

      if (bindingRevision !== revBefore) hazard = true;
      if (!hazard && ovCount > 0) {
        for (let d = 0; d < nDyn; d++) {
          const r = dynRecObjs[d];
          const curVis = (r.node.visible ? 1 : 0) | (r.material.visible ? 2 : 0);
          if (curVis !== savedVis[d]) { hazard = true; break; }
        }
      }
      if (!hazard && shared.length > 0 && ovCount > 0) {
        const sF64 = B.savedSharedF64;
        const sObj = B.savedSharedObj;
        const gU = B.guardU;
        const gF = B.guardF;
        guard: {
          if (B.fShCnt > 0) {
            const src = B.fShSrc, sls = B.fShSlots, n = B.fShCnt;
            for (let i = 0, s = B.fShF64, o = payloadWordOff + B.fShBase; i < n; i++, s++, o++) {
              const val = src[i].value;
              if (val == null) throw Error('Missing uniform ' + sls[i].label);
              if (val !== sF64[s]) {
                tmpF[0] = val;
                if (tmpU[0] !== ui[o]) { hazard = true; break guard; }
              }
            }
          }
          if (B.opShCnt > 0) {
            const src = B.opShSrc, sls = B.opShSlots, n = B.opShCnt;
            for (let i = 0, s = B.opShF64, o = payloadWordOff + B.opShBase; i < n; i++, s++, o++) {
              const val = src[i].opacity;
              if (val == null) throw Error('Missing uniform ' + sls[i].label);
              if (val !== sF64[s]) {
                tmpF[0] = val;
                if (tmpU[0] !== ui[o]) { hazard = true; break guard; }
              }
            }
          }
          if (B.tShCnt > 0) {
            const src = B.tShSrc, sls = B.tShSlots, n = B.tShCnt;
            for (let i = 0, s = B.tShF64, o = payloadWordOff + B.tShBase; i < n; i++, s += 3, o += 3) {
              const c = src[i].color;
              if (c == null) throw Error('Missing uniform ' + sls[i].label);
              if (c.r !== sF64[s] || c.g !== sF64[s + 1] || c.b !== sF64[s + 2]) {
                tmpF[0] = c.r; tmpF[1] = c.g; tmpF[2] = c.b;
                if (tmpU[0] !== ui[o] || tmpU[1] !== ui[o + 1] || tmpU[2] !== ui[o + 2]) { hazard = true; break guard; }
              }
            }
          }
          if (B.cShCnt > 0) {
            const src = B.cShSrc, sls = B.cShSlots, n = B.cShCnt;
            for (let i = 0, s = B.cShF64, o = payloadWordOff + B.cShBase; i < n; i++, s += 3, o += 3) {
              const v = src[i].value, oi = sls[i].shObjIdx;
              if (v && v.isColor && sObj[oi] === null) {
                if (v.r !== sF64[s] || v.g !== sF64[s + 1] || v.b !== sF64[s + 2]) {
                  tmpF[0] = v.r; tmpF[1] = v.g; tmpF[2] = v.b;
                  if (tmpU[0] !== ui[o] || tmpU[1] !== ui[o + 1] || tmpU[2] !== ui[o + 2]) { hazard = true; break guard; }
                }
              } else {
                packSlot(sls[i], gF, gU, 0);
                if (gU[0] !== ui[o] || gU[1] !== ui[o + 1] || gU[2] !== ui[o + 2]) { hazard = true; break guard; }
              }
            }
          }
          if (B.v2ShCnt > 0) {
            const src = B.v2Src, sls = B.v2ShSlots, n = B.v2ShCnt;
            for (let i = 0, s = B.v2ShF64, o = payloadWordOff + B.v2Base; i < n; i++, s += 2, o += 2) {
              const v = src[i].value, oi = sls[i].shObjIdx;
              if (v && v.x !== undefined && sObj[oi] === null) {
                if (v.x !== sF64[s] || v.y !== sF64[s + 1]) {
                  tmpF[0] = v.x; tmpF[1] = v.y;
                  if (tmpU[0] !== ui[o] || tmpU[1] !== ui[o + 1]) { hazard = true; break guard; }
                }
              } else {
                packSlot(sls[i], gF, gU, 0);
                if (gU[0] !== ui[o] || gU[1] !== ui[o + 1]) { hazard = true; break guard; }
              }
            }
          }
          if (B.v3ShCnt > 0) {
            const src = B.v3Src, sls = B.v3ShSlots, n = B.v3ShCnt;
            for (let i = 0, s = B.v3ShF64, o = payloadWordOff + B.v3Base; i < n; i++, s += 3, o += 3) {
              const v = src[i].value, oi = sls[i].shObjIdx;
              if (v && v.x !== undefined && sObj[oi] === null) {
                if (v.x !== sF64[s] || v.y !== sF64[s + 1] || v.z !== sF64[s + 2]) {
                  tmpF[0] = v.x; tmpF[1] = v.y; tmpF[2] = v.z;
                  if (tmpU[0] !== ui[o] || tmpU[1] !== ui[o + 1] || tmpU[2] !== ui[o + 2]) { hazard = true; break guard; }
                }
              } else {
                packSlot(sls[i], gF, gU, 0);
                if (gU[0] !== ui[o] || gU[1] !== ui[o + 1] || gU[2] !== ui[o + 2]) { hazard = true; break guard; }
              }
            }
          }
          if (B.v4ShCnt > 0) {
            const src = B.v4Src, sls = B.v4ShSlots, n = B.v4ShCnt;
            for (let i = 0, s = B.v4ShF64, o = payloadWordOff + B.v4Base; i < n; i++, s += 4, o += 4) {
              const v = src[i].value, oi = sls[i].shObjIdx;
              if (v && v.x !== undefined && sObj[oi] === null) {
                if (v.x !== sF64[s] || v.y !== sF64[s + 1] || v.z !== sF64[s + 2] || v.w !== sF64[s + 3]) {
                  tmpF[0] = v.x; tmpF[1] = v.y; tmpF[2] = v.z; tmpF[3] = v.w;
                  if (tmpU[0] !== ui[o] || tmpU[1] !== ui[o + 1] || tmpU[2] !== ui[o + 2] || tmpU[3] !== ui[o + 3]) { hazard = true; break guard; }
                }
              } else {
                packSlot(sls[i], gF, gU, 0);
                if (gU[0] !== ui[o] || gU[1] !== ui[o + 1] || gU[2] !== ui[o + 2] || gU[3] !== ui[o + 3]) { hazard = true; break guard; }
              }
            }
          }
          if (B.m4ShCnt > 0) {
            const src = B.m4Src, sls = B.m4ShSlots, n = B.m4ShCnt;
            for (let i = 0, s = B.m4ShF64, o = payloadWordOff + B.m4Base; i < n; i++, s += 16, o += 16) {
              const v = src[i].value, oi = sls[i].shObjIdx;
              if (v && v.elements && sObj[oi] === null) {
                const els = v.elements;
                for (let k = 0; k < 16; k++) {
                  if (els[k] !== sF64[s + k]) {
                    tmpF[0] = els[k];
                    if (tmpU[0] !== ui[o + k]) { hazard = true; break guard; }
                  }
                }
              } else {
                packSlot(sls[i], gF, gU, 0);
                for (let k = 0; k < 16; k++) if (gU[k] !== ui[o + k]) { hazard = true; break guard; }
              }
            }
          }
          if (B.av2ShCnt > 0) {
            const src = B.av2Src, cnts = B.av2Cnt, shF64 = B.av2ShF64, shObj = B.av2ShObj, sls = B.av2ShSlots, n = B.av2ShCnt;
            let o = payloadWordOff + B.av2Base;
            for (let i = 0; i < n; i++) {
              const arr = src[i].value, cnt = cnts[i], oi = shObj[i];
              if (arr && typeof arr[0] !== 'number' && sObj[oi] === null) {
                let s = shF64[i];
                for (let k = 0; k < cnt; k++) {
                  const p = arr[k];
                  if (!p) {
                    if (ui[o] !== 0 || ui[o + 1] !== 0 || ui[o + 2] !== 0 || ui[o + 3] !== 0) { hazard = true; break guard; }
                  } else if (p.x !== sF64[s] || p.y !== sF64[s + 1]) {
                    tmpF[0] = p.x; tmpF[1] = p.y;
                    if (tmpU[0] !== ui[o] || tmpU[1] !== ui[o + 1] || ui[o + 2] !== 0 || ui[o + 3] !== 0) { hazard = true; break guard; }
                  }
                  s += 4; o += 4;
                }
              } else {
                packSlot(sls[i], gF, gU, 0);
                const w = cnt * 4;
                for (let k = 0; k < w; k++) if (gU[k] !== ui[o + k]) { hazard = true; break guard; }
                o += w;
              }
            }
          }
          if (B.av3ShCnt > 0) {
            const src = B.av3Src, cnts = B.av3Cnt, shF64 = B.av3ShF64, shObj = B.av3ShObj, sls = B.av3ShSlots, n = B.av3ShCnt;
            let o = payloadWordOff + B.av3Base;
            for (let i = 0; i < n; i++) {
              const arr = src[i].value, cnt = cnts[i], oi = shObj[i];
              if (arr && typeof arr[0] !== 'number' && sObj[oi] === null) {
                let s = shF64[i];
                for (let k = 0; k < cnt; k++) {
                  const p = arr[k];
                  if (!p) {
                    if (ui[o] !== 0 || ui[o + 1] !== 0 || ui[o + 2] !== 0 || ui[o + 3] !== 0) { hazard = true; break guard; }
                  } else if (p.x !== sF64[s] || p.y !== sF64[s + 1] || p.z !== sF64[s + 2]) {
                    tmpF[0] = p.x; tmpF[1] = p.y; tmpF[2] = p.z;
                    if (tmpU[0] !== ui[o] || tmpU[1] !== ui[o + 1] || tmpU[2] !== ui[o + 2] || ui[o + 3] !== 0) { hazard = true; break guard; }
                  }
                  s += 4; o += 4;
                }
              } else {
                packSlot(sls[i], gF, gU, 0);
                const w = cnt * 4;
                for (let k = 0; k < w; k++) if (gU[k] !== ui[o + k]) { hazard = true; break guard; }
                o += w;
              }
            }
          }
          if (B.av4ShCnt > 0) {
            const src = B.av4Src, cnts = B.av4Cnt, shF64 = B.av4ShF64, shObj = B.av4ShObj, sls = B.av4ShSlots, n = B.av4ShCnt;
            let o = payloadWordOff + B.av4Base;
            for (let i = 0; i < n; i++) {
              const arr = src[i].value, cnt = cnts[i], oi = shObj[i];
              if (arr && typeof arr[0] !== 'number' && sObj[oi] === null) {
                let s = shF64[i];
                for (let k = 0; k < cnt; k++) {
                  const p = arr[k];
                  if (!p) {
                    if (ui[o] !== 0 || ui[o + 1] !== 0 || ui[o + 2] !== 0 || ui[o + 3] !== 0) { hazard = true; break guard; }
                  } else if (p.x !== sF64[s] || p.y !== sF64[s + 1] || p.z !== sF64[s + 2] || p.w !== sF64[s + 3]) {
                    tmpF[0] = p.x; tmpF[1] = p.y; tmpF[2] = p.z; tmpF[3] = p.w;
                    if (tmpU[0] !== ui[o] || tmpU[1] !== ui[o + 1] || tmpU[2] !== ui[o + 2] || tmpU[3] !== ui[o + 3]) { hazard = true; break guard; }
                  }
                  s += 4; o += 4;
                }
              } else {
                packSlot(sls[i], gF, gU, 0);
                const w = cnt * 4;
                for (let k = 0; k < w; k++) if (gU[k] !== ui[o + k]) { hazard = true; break guard; }
                o += w;
              }
            }
          }
          if (B.otherShCnt > 0) {
            const other = B.otherSlots, n = B.otherShCnt;
            for (let i = 0; i < n; i++) {
              const sl = other[i], base = payloadWordOff + sl.off;
              packSlot(sl, gF, gU, 0);
              for (let k = 0, w = sl.words; k < w; k++) if (gU[k] !== ui[base + k]) { hazard = true; break guard; }
            }
          }
        }
      }

      if (hazard) {
        const savedSharedF64 = B.savedSharedF64;
        const savedSharedObj = B.savedSharedObj;
        for (let i = 0, ns = shared.length; i < ns; i++) {
          const sl = shared[i];
          const k = sl.kind;
          const o = sl.shF64Off;
          const oi = sl.shObjIdx;
          if (k === K_FLOAT || k === K_INT) {
            if (sl.src.value !== savedSharedF64[o]) {
              const desc = Object.getOwnPropertyDescriptor(sl.src, 'value');
              if (!desc || desc.writable || desc.set) sl.src.value = savedSharedF64[o];
            }
          } else if (k === K_OPACITY) { if (sl.src.opacity !== savedSharedF64[o]) sl.src.opacity = savedSharedF64[o]; }
          else if (k === K_TINT) sl.src.color.setRGB(savedSharedF64[o], savedSharedF64[o + 1], savedSharedF64[o + 2]);
          else if (k === K_VEC2 && sl.src.value?.x !== undefined) { const v = sl.src.value; v.x = savedSharedF64[o]; v.y = savedSharedF64[o + 1]; }
          else if (k === K_VEC3 && sl.src.value?.x !== undefined) { const v = sl.src.value; v.x = savedSharedF64[o]; v.y = savedSharedF64[o + 1]; v.z = savedSharedF64[o + 2]; }
          else if (k === K_VEC4 && sl.src.value?.x !== undefined) { const v = sl.src.value; v.x = savedSharedF64[o]; v.y = savedSharedF64[o + 1]; v.z = savedSharedF64[o + 2]; v.w = savedSharedF64[o + 3]; }
          else if (k === K_COLOR && sl.src.value?.isColor) { const v = sl.src.value; v.r = savedSharedF64[o]; v.g = savedSharedF64[o + 1]; v.b = savedSharedF64[o + 2]; }
          else if (k === K_ARR_VEC3 && savedSharedObj[oi] === null) {
            const arr = sl.src.value, cnt = sl.count;
            let src = o;
            for (let j = 0; j < cnt; j++) { const p = arr[j]; p.x = savedSharedF64[src]; p.y = savedSharedF64[src + 1]; p.z = savedSharedF64[src + 2]; src += 4; }
          } else if (k === K_ARR_VEC2 && savedSharedObj[oi] === null) {
            const arr = sl.src.value, cnt = sl.count;
            let src = o;
            for (let j = 0; j < cnt; j++) { const p = arr[j]; p.x = savedSharedF64[src]; p.y = savedSharedF64[src + 1]; src += 4; }
          } else if (k === K_ARR_VEC4 && savedSharedObj[oi] === null) {
            const arr = sl.src.value, cnt = sl.count;
            let src = o;
            for (let j = 0; j < cnt; j++) { const p = arr[j]; p.x = savedSharedF64[src]; p.y = savedSharedF64[src + 1]; p.z = savedSharedF64[src + 2]; p.w = savedSharedF64[src + 3]; src += 4; }
          } else if ((k === K_MAT4 || k === K_MAT3) && savedSharedObj[oi] === null) {
            const els = sl.src.value.elements;
            for (let j = 0; j < sl.words; j++) els[j] = savedSharedF64[o + j];
          } else restoreSharedSlot(sl, savedSharedObj[oi]);
        }
        for (let d = 0; d < nDyn; d++) {
          const r = dynRecObjs[d];
          r.drawRange.start = savedRanges[d * 2];
          r.drawRange.count = savedRanges[d * 2 + 1];
        }
        frameStats.stableBytes = 0;
        frameStats.frameBytes = 0;
        frameStats.transforms = tCount;
        frameStats.patches = pCount;
        frameStats.overrides = ovCount;
        frameStats.uniformRuns = 1;
        frameStats.uniformWords = B.payloadWords;
        frameStats.payloadWords = B.payloadWords;
        frameStats.records = recs.length;
        frameStats.hazard = true;
        frameStats.rebuilds = rebuilds;
        frameOut.stable = null;
        frameOut.frame = null;
        frameOut.frameBytes = 0;
        return frameOut;
      }
    }

    const end = overrideBase + ovCount * SIZES.override;
    const length = end + ovNext * 4;
    if (length > B.block.byteLength) {
      ensureBlock(B, length);
      ui = B.unsigned;
    }
    if (ovNext) {
      const dst = end >> 2;
      if (ovNext <= 64) {
        for (let k = 0; k < ovNext; k++) ui[dst + k] = ovU[k];
      } else {
        ui.set(ovU.subarray(0, ovNext), dst);
      }
    }

    ui[0] = FRAME_MAGIC;
    ui[1] = VERSION;
    ui[2] = (bendOn ? 1 : 0) | (changing ? 2 : 0) | 28 | (mainPassEligibleStorm ? 32 : 0);
    ui[3] = passCount;
    ui[4] = B.nodes.length;
    ui[5] = tCount;
    ui[6] = pCount;
    ui[7] = ovCount;
    ui[8] = uniformBytes;
    ui[9] = ovNext;
    ui[10] = length;

    B.frameIdx++;
    frameStats.stableBytes = stable ? stable.byteLength : 0;
    frameStats.frameBytes = length;
    frameStats.transforms = tCount;
    frameStats.patches = pCount;
    frameStats.overrides = ovCount;
    frameStats.uniformRuns = 1;
    frameStats.uniformWords = B.payloadWords;
    frameStats.payloadWords = B.payloadWords;
    frameStats.records = recs.length;
    frameStats.hazard = false;
    frameStats.rebuilds = rebuilds;
    frameOut.stable = stable;
    frameOut.frame = B.data;
    frameOut.frameBytes = length;
    return frameOut;
  }

  return {
    frame,
    get built() { return built; },
    get rebuilds() { return rebuilds; },
    dispose() { releaseAllOwners(built); built = null; planar.dispose(); },
  };
}
