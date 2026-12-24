import * as THREE from 'three';

const simpleVertex = `
#ifdef HAS_IMAGE
varying vec2 coord;
#endif
#ifdef USE_INSTANCING_COLOR
varying vec3 paint;
#endif
void main() {
  vec4 p = vec4(position, 1.0);
  #ifdef USE_INSTANCING
    p = instanceMatrix * p;
  #endif
  #ifdef USE_INSTANCING_COLOR
    paint = instanceColor;
  #endif
  #ifdef HAS_IMAGE
    coord = uv;
  #endif
  gl_Position = projectionMatrix * modelViewMatrix * p;
}
`;
const simpleFragment = `
uniform vec3 tint;
uniform float opacity;
#ifdef HAS_IMAGE
uniform sampler2D image;
varying vec2 coord;
#endif
#ifdef USE_INSTANCING_COLOR
varying vec3 paint;
#endif
void main() {
  vec4 c = vec4(tint, opacity);
  #ifdef HAS_IMAGE
    c *= texture2D(image, coord);
  #endif
  #ifdef USE_INSTANCING_COLOR
    c.rgb *= paint;
  #endif
  gl_FragColor = c;
}
`;

function hash(text) {
  let a = 0x811c9dc5, b = 0x967a889b;
  for (let i = 0; i < text.length; i++) {
    const value = text.charCodeAt(i);
    a = Math.imul(a ^ value, 0x01000193);
    b = Math.imul(b ^ value, 0x85ebca6b);
  }
  return 'p' + (a >>> 0).toString(16).padStart(8, '0') + (b >>> 0).toString(16).padStart(8, '0');
}

const cache = new WeakMap();
const keys = new Map();

export function programFor(mesh) {
  const mat = mesh.material;
  const variant = +!!mesh.isInstancedMesh + 2 * +!!mesh.instanceColor;
  let programs = cache.get(mat);
  if (programs?.[variant]) return programs[variant];
  if (!programs) cache.set(mat, programs = []);
  if (!mat.isShaderMaterial && !mat.isMeshBasicMaterial && !mat.isLineBasicMaterial) {
    throw Error('Unsupported landscape surface ' + mat.type);
  }
  const program = {
    vertexShader: mat.vertexShader ?? simpleVertex,
    fragmentShader: mat.fragmentShader ?? simpleFragment,
    defines: mat.isShaderMaterial ? Object.fromEntries(Object.entries(mat.defines).sort(([a],[b])=>a<b?-1:a>b?1:0))
      : mat.map ? { HAS_IMAGE: 1 } : {},
    instanced: !!mesh.isInstancedMesh,
    instanceColor: !!mesh.instanceColor,
  };
  const source = JSON.stringify(program);
  let key = keys.get(source);
  if (!key) {
    if (keys.size >= 192) keys.delete(keys.keys().next().value);
    key = hash(source);
    keys.set(source,key);
  }
  program.key = key;
  programs[variant] = program;
  return program;
}

export function byteFormat(buffer) {
  if (buffer.itemSize===3) {
    if (buffer.array instanceof Int8Array && buffer.normalized) return 'snorm';
    if (buffer.array instanceof Uint8Array) return buffer.normalized ? 'unorm' : 'uint';
  }
  if (buffer.itemSize===1 && buffer.array instanceof Uint8Array && buffer.normalized) return 'unorm';
}

export const writesDepth = ({ depthTest, depthWrite }) => depthTest && depthWrite;

export function drawStyle(mesh, layout) {
  const mat = mesh.material, key = programFor(mesh).key, depth = writesDepth(mat);
  if (depth && !layout.readableDepth) throw Error('Depth writer without readable depth ' + mesh.name + ' ' + key);
  if (!mat.colorWrite) throw Error('Hidden colour has no Metal style ' + mesh.name + ' ' + key);
  const blend = mat.blending === THREE.AdditiveBlending ? (mat.premultipliedAlpha ? 'premultipliedAdd' : 'add')
    : mat.transparent && mat.blending !== THREE.NoBlending ? (mat.premultipliedAlpha ? 'premultiplied' : 'alpha') : 'opaque';
  const attributes = layout.attributes.map(({location,size,name}) => {
    const data = attribute(mesh, name);
    if (!data || data.itemSize !== size || data.isInterleavedBufferAttribute) {
      throw Error('Unexpected attribute ' + mesh.name + '.' + name + ' (' + data?.itemSize + ' vs ' + size + ')');
    }
    return {location, size, instance: !!data.isInstancedBufferAttribute, bytes:byteFormat(data)};
  });
  return { key, blend, attributes, volume:mat.blendDstAlpha===THREE.OneFactor || undefined, depthTest:mat.depthTest, writesDepth:depth,
    depthFunc:mat.depthFunc, primitive:mesh.isPoints ? 'point' : mesh.isLineSegments ? 'line' : mesh.isLine ? 'strip' : 'triangle' };
}

export function attribute(mesh, name) {
  return name === 'instanceMatrix' || name === 'instanceColor' ? mesh[name] : mesh.geometry.attributes[name];
}
