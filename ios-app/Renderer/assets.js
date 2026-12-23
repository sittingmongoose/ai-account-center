import * as THREE from 'three';
import { captionRaster } from './labels.js';
import { attribute, byteFormat, drawStyle, programFor } from './programs.js';
import { roleOf, roles } from '../../web-dashboard/hologram/looks.js';

function vertices(buffer, indices) {
  if (indices) return buffer.array instanceof Uint32Array || buffer.array instanceof Uint16Array
    ? buffer.array : new Uint32Array(buffer.array);
  if (buffer.array instanceof Float32Array || byteFormat(buffer)) return buffer.array;
  const { count, itemSize } = buffer;
  if (!buffer.normalized) return new Float32Array(buffer.array);
  const data = new Float32Array(count * itemSize);
  for (let i = 0; i < count; i++) {
    for (let k = 0; k < itemSize; k++) data[i * itemSize + k] = buffer.getComponent(i, k);
  }
  return data;
}

function declaredExtent(ranges, bytes, adjacent) {
  if (!adjacent || ranges.length !== 1) return '';
  const { start, count } = ranges[0];
  if (!(count > 0 && count < bytes.length)) return '';
  const size = count * bytes.BYTES_PER_ELEMENT;
  if (start === 0) return String(size);
  if (start + count === bytes.length) return String(-size);
  return '';
}

function uploadExtent(buffer, bytes, entry) {
  const extent = declaredExtent(buffer.updateRanges, bytes, entry.array === bytes && entry.version + 1 === buffer.version);
  entry.array = bytes === buffer.array ? bytes : null;
  buffer.clearUpdateRanges();
  return extent;
}

function imageInfo(texture) {
  const raw = texture.isDataTexture || texture.isData3DTexture;
  const image = raw ? texture.image : {};
  const channels = texture.format === THREE.RedFormat ? 1 : texture.format === THREE.RGFormat ? 2 : 4;
  if (raw && !(image.data instanceof Uint8Array)) throw Error('Unsupported procedural map');
  return {
    name: raw ? undefined : texture.name, width: image.width, height: image.height, depth: image.depth, channels,
    srgb: texture.colorSpace === THREE.SRGBColorSpace, flip: texture.flipY,
    repeatX: texture.wrapS === THREE.RepeatWrapping, repeatY: texture.wrapT === THREE.RepeatWrapping,
    repeatZ: texture.wrapR === THREE.RepeatWrapping, mips: texture.generateMipmaps,
    linear: texture.magFilter === THREE.LinearFilter, anisotropy: texture.anisotropy,
  };
}

export function assets(layouts, bind) {
  const saved = new WeakMap();
  const captions = new WeakMap();
  const captionDraws = new WeakMap();
  const pending = [];
  const retired = [];
  const empty = new THREE.DataTexture(new Uint8Array(4), 1, 1);
  let sequence = 0;
  let revision = 0;
  let stagedThrough = 0;
  let cover = -1;
  let addGen = 0;
  let invalidGen = 0;
  let allSeen = 0;
  function own(object, kind, metadata, bytes) {
    const entry = {
      id: ++sequence, version: object.version, seen: revision, current: true,
      array: kind === 1 && bytes === object.array ? bytes : null, idx: pending.length,
    };
    bind(kind, entry.id, metadata, bytes);
    saved.set(object, entry);
    pending.push(entry);
    addGen++;
    return entry;
  }
  function retireEntry(entry) {
    if (!entry || !entry.current || entry.seen < 0) return;
    entry.current = false;
    const idx = entry.idx;
    if (idx >= 0 && idx < pending.length && pending[idx] === entry) {
      const last = pending.pop();
      if (idx < pending.length) { last.idx = idx; pending[idx] = last; }
    }
    entry.idx = -1;
    if (entry.seen < allSeen) entry.seen = allSeen;
    retired.push(entry);
    invalidGen++;
  }
  function resource(object, kind) {
    if (!object) return 0;
    const existing = saved.get(object);
    if (existing && existing.seen >= 0) {
      if (existing.version === object.version) {
        existing.seen = revision;
        return existing.id;
      }
      const seen = existing.seen < allSeen ? allSeen : existing.seen;
      if (seen < revision && kind !== 2) {
        const bytes = vertices(object, kind === 4);
        bind(1, existing.id, uploadExtent(object, bytes, existing), bytes);
        existing.version = object.version;
        existing.seen = revision;
        return existing.id;
      }
    }
    if (kind === 2) {
      const metadata = JSON.stringify(imageInfo(object));
      const pixels = captionRaster(object);
      if (!pixels) {
        const next = own(object, 2, metadata, object.image?.data);
        retireEntry(existing);
        return next.id;
      }
      const match = captions.get(pixels);
      if (match?.entry.seen >= 0 && match.metadata === metadata) {
        match.entry.seen = revision;
        saved.set(object, match.entry);
        return match.entry.id;
      }
      const entry = own(object, 2, metadata, pixels);
      retireEntry(existing);
      captions.set(pixels, { entry, metadata });
      return entry.id;
    }
    const next = own(object, 1, '', vertices(object, kind === 4));
    object.clearUpdateRanges();
    retireEntry(existing);
    return next.id;
  }
  function reuseBindings(item, mesh) {
    const { geometry } = mesh;
    if (geometry.index !== item.indexSource) return false;
    if (geometry.index) {
      if (item.indexEntry.version !== geometry.index.version || !item.indexEntry.current) return false;
      if ((geometry.index.array instanceof Uint16Array ? 2 : 4) !== item.indexBytes) return false;
      item.indexEntry.seen = revision;
    }
    const attributes = geometry.attributes;
    const inputs = item.inputs;
    for (let i = 0; i < inputs.length; ++i) {
      const input = inputs[i];
      const buffer = input.instance ? mesh[input.name] : attributes[input.name];
      if (buffer !== input.buffer || input.entry.version !== buffer.version || !input.entry.current) return false;
      input.entry.seen = revision;
    }
    item.seen = revision;
    return true;
  }
  function draw(mesh, repeated = false) {
    const { material, geometry } = mesh, role = roleOf(mesh);
    const state = (material.depthTest ? 1 : 0) | (material.depthWrite ? 2 : 0)
      | (material.transparent ? 4 : 0) | (material.premultipliedAlpha ? 8 : 0)
      | material.blending << 4 | material.depthFunc << 12 | roles.indexOf(role) << 16;
    let key = mesh;
    if (mesh.isMesh && !mesh.isInstancedMesh && !mesh.instanceColor && material.isMeshBasicMaterial
        && captionRaster(material.map)) {
      let variants = captionDraws.get(geometry);
      if (!variants) captionDraws.set(geometry, variants = new Map());
      key = variants.get(state);
      if (!key) variants.set(state, key = {});
    }
    let item = saved.get(key);
    let valid = item?.seen >= 0 && item.geometry === geometry && item.state === state
      && (key !== mesh || item.material === material);
    const seen = valid ? (item.seen < allSeen ? allSeen : item.seen) : -1;
    if (valid && ((repeated && seen === revision) || reuseBindings(item, mesh))) return item;
    const layout = valid ? item.layout : layouts[programFor(mesh).key];
    if (!layout) throw Error('Missing Metal shader for ' + mesh.name + ' ' + programFor(mesh).key);
    const index = resource(geometry.index, 4);
    const indexBytes = index ? geometry.index.array instanceof Uint16Array ? 2 : 4 : 0;
    const buffers = valid ? item.buffers : new Array(layout.attributes.length);
    const inputs = valid ? item.inputs : new Array(buffers.length);
    valid = valid && index === item.index && indexBytes === item.indexBytes;
    for (let i = 0; i < buffers.length; ++i) {
      const name = layout.attributes[i].name;
      const buffer = attribute(mesh, name);
      const id = resource(buffer, 1);
      const input = inputs[i] ??= { name, instance: name === 'instanceMatrix' || name === 'instanceColor' };
      input.buffer = buffer;
      input.entry = saved.get(buffer);
      valid = valid && buffers[i] === id;
      buffers[i] = id;
    }
    if (valid) {
      item.seen = revision;
      return item;
    }
    const style = drawStyle(mesh, layout);
    const description = { style, role: role === 'none' ? undefined : role, buffers, index, indexBytes,
      slots: layout.textures.map(texture => texture.slot), bytes: layout.bytes };
    const previous = item;
    item = own(key, 3, JSON.stringify(description));
    retireEntry(previous);
    item.inputs = inputs;
    item.indexSource = geometry.index;
    item.indexEntry = index ? saved.get(geometry.index) : null;
    item.buffers = buffers;
    item.layout = layout;
    item.state = state;
    item.material = key === mesh ? material : null;
    item.geometry = geometry;
    item.index = index;
    item.indexBytes = indexBytes;
    item.inverse = layout.uniforms.some(field => field.name === 'normalMatrix');
    item.view = item.inverse || layout.uniforms.some(field => field.name === 'modelViewMatrix');
    return item;
  }
  function release(all) {
    let rlive = 0;
    for (let i = 0; i < retired.length; i++) {
      const entry = retired[i];
      if (all || (entry.id > stagedThrough && entry.seen + 1 < revision)) {
        bind(0, entry.id, '');
        entry.seen = -1;
      } else {
        if (rlive !== i) retired[rlive] = entry;
        rlive++;
      }
    }
    retired.length = rlive;
    if (!all && cover === pending.length) return;
    let live = 0;
    let removed = 0;
    for (let i = 0; i < pending.length; i++) {
      const entry = pending[i];
      const seen = entry.seen < allSeen ? allSeen : entry.seen;
      if (all || (entry.id > stagedThrough && seen + 1 < revision)) {
        entry.current = false;
        entry.idx = -1;
        bind(0, entry.id, '');
        entry.seen = -1;
        removed++;
      } else {
        if (live !== i) pending[live] = entry;
        entry.idx = live;
        live++;
      }
    }
    pending.length = live;
    if (all) allSeen = 0;
    if (removed) invalidGen++;
  }
  return {
    stage(on) { stagedThrough = on ? sequence : 0; },
    next() { revision++; cover = -1; },
    get revision() { return revision; },
    get addGen() { return addGen; },
    get invalidGen() { return invalidGen; },
    get liveCount() { return pending.length; },
    draw,
    attribute(attr) { return resource(attr, 1); },
    index(idx) { return resource(idx, 4); },
    lookup(object) { return saved.get(object || empty); },
    touch(list) {
      let count = 0;
      for (let i = 0; i < list.length; ++i) {
        const entry = list[i];
        if (entry && entry.seen >= 0) {
          entry.seen = revision;
          count++;
        }
      }
      cover = count;
    },
    touchAll() {
      allSeen = revision;
      cover = pending.length;
    },
    texture(texture) { return texture?.isRenderTargetTexture ? 0 : resource(texture || empty, 2); },
    trim() { if (cover !== pending.length || retired.length > 0) release(false); },
    dispose() { release(true); },
  };
}
