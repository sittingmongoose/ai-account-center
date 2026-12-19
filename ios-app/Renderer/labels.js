import * as THREE from 'three';

function rgba(value, fallback) {
  const css = String(value).slice(0, 64).trim().toLowerCase();
  if (css === 'transparent') return 0;
  if (/^#(?:[\da-f]{3,4}|[\da-f]{6}|[\da-f]{8})$/.test(css)) {
    const hex = css.length < 6 ? css.slice(1).replace(/./g, '$&$&') : css.slice(1);
    return parseInt(hex.length === 6 ? hex + 'ff' : hex, 16);
  }
  const rgb = /^rgba?\(([^)]+)\)$/.exec(css);
  if (!rgb) return fallback;
  const parts = rgb[1].split(',').map(Number);
  if (parts.length < 3 || parts.length > 4 || !parts.every(Number.isFinite)) return fallback;
  const [r, g, b, a = 1] = parts;
  return [r, g, b, a * 255].reduce((n, c) => n * 256 + Math.round(Math.max(0, Math.min(255, c))), 0);
}

function captionText(value) {
  return String(value).slice(0, 1024).toWellFormed();
}

const captions = new Map();
const originals = new WeakMap();
const upcoming = new Map();

export function captionRaster(texture) {
  const source = originals.get(texture);
  if (source && texture.version === source.version && texture.image?.data === source.bytes) return source.bytes;
}
const maximumBytes = 16 * 1024 * 1024;
let cachedBytes = 0;

function pixels(key) {
  if (captions.has(key)) {
    const value = captions.get(key);
    captions.delete(key);
    captions.set(key,value);
    return value;
  }
  const value = upcoming.get(key)?.data ?? globalThis.__aacCaption(key);
  if (!(value instanceof Uint8Array) || value.byteLength > maximumBytes) return value;
  while (captions.size && (cachedBytes + value.byteLength > maximumBytes || captions.size >= 96)) {
    const oldest = captions.keys().next().value;
    cachedBytes -= captions.get(oldest).byteLength;
    captions.delete(oldest);
  }
  cachedBytes += value.byteLength;
  captions.set(key,value);
  return value;
}

function specification(text, width, height, options = {}) {
  if (!(width > 0 && height > 0 && Number.isFinite(width) && Number.isFinite(height))) {
    throw new RangeError('Invalid caption dimensions');
  }
  const lines = captionText(text).split(/\r\n?|\n/u, 12);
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
  return { key, w, h };
}

export function captionKey(...args) {
  return specification(...args).key;
}

export function requestCaptions(keys) {
  const previous = new Map(upcoming);
  upcoming.clear();
  const pending = [];
  let bytes = 0;
  for (const key of keys) {
    if (upcoming.has(key)) continue;
    const { width, height } = JSON.parse(key);
    bytes += width * height * 4;
    if (bytes > maximumBytes || upcoming.size === 12) break;
    const item = previous.get(key) ?? { width, height };
    item.data ??= captions.get(key);
    if (!item.data) pending.push(key);
    upcoming.set(key, item);
  }
  globalThis.__aacWarmCaptions(JSON.stringify(pending));
}

export function stageCaptions(storage) {
  if (!upcoming.size || typeof globalThis.__aacPreparedCaption !== 'function') return;
  let visited = false;
  let deferred;
  for (const [key, item] of upcoming) {
    if (!item.map && !visited) {
      visited = true;
      item.data ??= captions.get(key) ?? globalThis.__aacPreparedCaption(key);
      if (item.data) item.map = captionMap(item.data, item.width, item.height);
      else deferred = key;
    }
    if (item.map) storage.texture(item.map);
  }
  if (deferred) {
    const item = upcoming.get(deferred);
    upcoming.delete(deferred);
    upcoming.set(deferred, item);
  }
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
