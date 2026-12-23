import * as THREE from 'three';

const colorCache = new Map();

function parseColor(text) {
  const css = text.slice(0, 64).trim().toLowerCase();
  if (css === 'transparent') return 0;
  if (/^#(?:[\da-f]{3,4}|[\da-f]{6}|[\da-f]{8})$/.test(css)) {
    const hex = css.length < 6 ? css.slice(1).replace(/./g, '$&$&') : css.slice(1);
    return parseInt(hex.length === 6 ? hex + 'ff' : hex, 16);
  }
  const rgb = /^rgba?\(([^)]+)\)$/.exec(css);
  if (!rgb) return -1;
  const parts = rgb[1].split(',').map(Number);
  if (parts.length < 3 || parts.length > 4 || !parts.every(Number.isFinite)) return -1;
  const [r, g, b, a = 1] = parts;
  return (((Math.round(Math.max(0, Math.min(255, r))) * 256
    + Math.round(Math.max(0, Math.min(255, g)))) * 256
    + Math.round(Math.max(0, Math.min(255, b)))) * 256)
    + Math.round(Math.max(0, Math.min(255, a * 255)));
}

function rgba(value, fallback) {
  if (value == null) return fallback;
  if (typeof value === 'string') {
    let cached = colorCache.get(value);
    if (cached === undefined) {
      cached = parseColor(value);
      if (colorCache.size >= 256) colorCache.delete(colorCache.keys().next().value);
      colorCache.set(value, cached);
    }
    return cached < 0 ? fallback : cached;
  }
  const parsed = parseColor(String(value));
  return parsed < 0 ? fallback : parsed;
}

function captionText(value) {
  return String(value).slice(0, 1024).toWellFormed();
}

const captions = new Map();
const originals = new WeakMap();
const upcoming = new Map();
const dimensions = new Map();
const pendingStage = [];
const stagedMaps = [];

export function captionRaster(texture) {
  const source = originals.get(texture);
  if (source && texture.version === source.version && texture.image?.data === source.bytes) return source.bytes;
}
const maximumBytes = 16 * 1024 * 1024;
let cachedBytes = 0;

function remember(key, value) {
  if (!(value instanceof Uint8Array) || value.byteLength > maximumBytes) return value;
  const existing = captions.get(key);
  if (existing) {
    if (existing === value) {
      captions.delete(key);
      captions.set(key, value);
      return value;
    }
    cachedBytes -= existing.byteLength;
    captions.delete(key);
  }
  while (captions.size && (cachedBytes + value.byteLength > maximumBytes || captions.size >= 96)) {
    const oldest = captions.keys().next().value;
    cachedBytes -= captions.get(oldest).byteLength;
    captions.delete(oldest);
  }
  cachedBytes += value.byteLength;
  captions.set(key, value);
  return value;
}

function pixels(key) {
  if (captions.has(key)) {
    const value = captions.get(key);
    captions.delete(key);
    captions.set(key, value);
    return value;
  }
  const value = upcoming.get(key)?.data ?? globalThis.__aacCaption(key);
  return remember(key, value);
}

function specification(text, width, height, options = {}) {
  if (!(width > 0 && height > 0 && Number.isFinite(width) && Number.isFinite(height))) {
    throw new RangeError('Invalid caption dimensions');
  }
  const raw = captionText(text);
  const lines = raw.indexOf('\n') === -1 && raw.indexOf('\r') === -1 ? [raw] : raw.split(/\r\n?|\n/u, 12);
  const secondary = options.secondary ? captionText(options.secondary) : undefined;
  const rows = lines.length + (secondary ? 1 : 0);
  const w = Math.max(64, Math.min(2048, Math.round(144 * rows * width / height)));
  const h = Math.max(rows, Math.min(2048, Math.round(w * height / width)));
  const color = rgba(options.color, 0xf0f7ffff);
  const key = JSON.stringify({
    width: w, height: h, lines, secondary, color,
    secondaryColor: rgba(options.secondaryColor, color),
    background: options.background ? rgba(options.background, 0) : undefined,
    size: Number.isFinite(options.size) ? options.size : .71,
    weight: Number.isFinite(options.weight) ? options.weight : 580,
    align: options.align === 'left' || options.align === 'right' ? options.align : 'center',
    mono: !!options.mono, shadow: !!options.shadow, readout: !!options.readout, fit: !!options.fit,
  });
  if (!dimensions.has(key)) {
    if (dimensions.size >= 256) dimensions.delete(dimensions.keys().next().value);
    dimensions.set(key, (w << 12) | h);
  }
  return { key, w, h };
}

export function captionKey(...args) {
  return specification(...args).key;
}

export function requestCaptions(keys) {
  if (Array.isArray(keys) && keys.length === 0) {
    if (upcoming.size) {
      upcoming.clear();
      pendingStage.length = 0;
      stagedMaps.length = 0;
    }
    globalThis.__aacWarmCaptions('[]');
    return;
  }
  const previous = upcoming.size ? new Map(upcoming) : null;
  upcoming.clear();
  pendingStage.length = 0;
  stagedMaps.length = 0;
  const pending = [];
  let bytes = 0;
  for (const key of keys) {
    if (upcoming.has(key)) continue;
    let width, height;
    const packed = dimensions.get(key);
    if (packed !== undefined) {
      width = packed >>> 12;
      height = packed & 4095;
    } else {
      ({ width, height } = JSON.parse(key));
    }
    bytes += width * height * 4;
    if (bytes > maximumBytes || upcoming.size === 12) break;
    const item = previous?.get(key) ?? { key, width, height };
    item.data ??= captions.get(key);
    if (!item.data) pending.push(key);
    upcoming.set(key, item);
    if (item.map) stagedMaps.push(item.map);
    else pendingStage.push(item);
  }
  globalThis.__aacWarmCaptions(pending.length ? JSON.stringify(pending) : '[]');
}

export function stageCaptions(storage) {
  if ((!pendingStage.length && !stagedMaps.length) || typeof globalThis.__aacPreparedCaption !== 'function') return;
  if (pendingStage.length) {
    const item = pendingStage[0];
    const data = item.data ?? captions.get(item.key) ?? globalThis.__aacPreparedCaption(item.key);
    if (data) {
      const map = captionMap(data, item.width, item.height);
      item.data = data;
      item.map = map;
      if (!captions.has(item.key)) remember(item.key, data);
      pendingStage.shift();
      stagedMaps.push(map);
    } else if (pendingStage.length > 1) {
      pendingStage.push(pendingStage.shift());
    }
  }
  for (let i = 0; i < stagedMaps.length; i++) storage.texture(stagedMaps[i]);
}

function captionMap(data, w, h) {
  if (!(data instanceof Uint8Array) || data.length !== w * h * 4) throw new Error('Caption raster failed');
  const map = new THREE.DataTexture(data, w, h, THREE.RGBAFormat, THREE.UnsignedByteType);
  map.colorSpace = THREE.SRGBColorSpace;
  map.wrapS = map.wrapT = THREE.ClampToEdgeWrapping;
  map.magFilter = THREE.LinearFilter;
  map.minFilter = THREE.LinearMipmapLinearFilter;
  map.generateMipmaps = true;
  map.anisotropy = 4;
  map.needsUpdate = true;
  originals.set(map, {version:map.version, bytes:data});
  return map;
}

const planes = new Map();

function captionPlane(width, height) {
  const key = width + '/' + height;
  let plane = planes.get(key);
  if (!plane) {
    if (planes.size >= 64) planes.delete(planes.keys().next().value);
    plane = new THREE.PlaneGeometry(width, height);
    const hw = width * .5, hh = height * .5;
    plane.boundingBox = new THREE.Box3(new THREE.Vector3(-hw, -hh, 0), new THREE.Vector3(hw, hh, 0));
    plane.boundingSphere = new THREE.Sphere(new THREE.Vector3(0, 0, 0), Math.hypot(hw, hh));
    planes.set(key, plane);
  }
  return plane;
}

export function nativeCaption(text, width, height, options = {}) {
  const { key, w, h } = specification(text, width, height, options);
  const map = captionMap(pixels(key), w, h);
  const material = new THREE.MeshBasicMaterial({
    map, transparent: true, depthWrite: false, toneMapped: false,
  });
  const display = new THREE.Mesh(captionPlane(width, height), material);
  display.userData.text = text;
  if (options.secondary) display.userData.secondary = options.secondary;
  return display;
}
