import * as THREE from 'three';
import { sceneDepth } from './worlds/volcano-plume.js';

const order = { lines: -22, standing: -21 };
const looks = { lines: 0, dots: 1 };
export const ruled = ({ grid }) => grid in looks;
const pitch = 5;

const vertexShader = `
  uniform mat4 sight;
  varying vec3 ray;
  void main() {
    gl_Position = vec4(position.xy, 0., 1.);
    vec2 plane = (position.xy + projectionMatrix[2].xy) / vec2(projectionMatrix[0][0], projectionMatrix[1][1]);
    ray = mat3(sight) * vec3(plane, -1.);
  }
`;

const fragmentShader = `
  uniform highp sampler2D sceneDepth;
  uniform highp mat4 projectionMatrix, sight;
  uniform float dots, ground, recede;
  varying vec3 ray;
  float most(vec3 v) { return max(v.x, max(v.y, v.z)); }
  vec2 lines(vec3 at, vec3 pixel, vec3 along, vec2 rough) {
    vec3 near = abs(fract(at + .5) - .5) / pixel;
    vec3 seen = along * (1. - smoothstep(vec3(rough.x), vec3(rough.y), pixel));
    return vec2(most(seen * (1. - smoothstep(vec3(.3), vec3(1.2), near))), most(seen * (1. - smoothstep(vec3(1.), vec3(2.4), near))));
  }
  vec2 discs(vec3 at, vec3 pixel, vec3 along) {
    vec3 off = abs(fract(at + .5) - .5) * along;
    float wide = most(pixel * along), away = length(off) / wide, radius = max(1.5, .07 / wide);
    float seen = 1. - smoothstep(.05, .11, wide);
    return seen * (1. - smoothstep(vec2(radius - .5, radius + .5), vec2(radius + .5, radius + 1.9), vec2(away)));
  }
  void main() {
    float depth = texelFetch(sceneDepth, ivec2(gl_FragCoord.xy), 0).r;
    float height = 1. - 2. * (1. - min(depth, .999999)) / (1. - recede);
    float away = projectionMatrix[3].z / (height + projectionMatrix[2].z);
    vec3 spot = sight[3].xyz + ray * away - vec3(0., ground - ${pitch / 2}, 0.);
    vec3 across = dFdx(spot), up = dFdy(spot);
    vec3 at = spot / ${pitch}., pixel = max((abs(across) + abs(up)) / ${pitch}., vec3(1e-5));
    vec3 facing = abs(cross(across, up)), along = vec3(lessThan(facing, vec3(most(facing))));
    vec2 ink = dots > .5 ? discs(at, pixel, along)
      : max(.45 * lines(at, pixel, along, vec2(.05, .11)), lines(.25 * at, .25 * pixel, along, vec2(.022, .04)));
    ink *= (1. - smoothstep(30., 95., length(spot.xz * vec2(1.45, 1.)))) * step(depth, .999999);
    if (ink.y < .004) discard;
    gl_FragColor = vec4(vec3(.44, .57, .66) * ink.x, max(.7 * ink.x, .4 * ink.y));
  }
`;

export function depthGrid(undress) {
  const cleanup = [];
  const depth = sceneDepth({ release: fn => cleanup.push(fn) });
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position', new THREE.Float32BufferAttribute([-1, -1, 0, 3, -1, 0, -1, 3, 0], 3));
  const sight = new THREE.Matrix4(), dots = { value: 0 }, ground = { value: 0 }, recede = { value: 0 };
  const material = new THREE.ShaderMaterial({
    vertexShader, fragmentShader,
    transparent: true, premultipliedAlpha: true, depthTest: false, depthWrite: false,
    uniforms: { sceneDepth: depth.uniform, sight: { value: sight }, dots, ground, recede },
  });
  material.onBeforeRender = depth.read;
  const mesh = new THREE.Mesh(geometry, material);
  mesh.name = 'Depth grid';
  mesh.frustumCulled = false;
  mesh.renderOrder = order.lines;
  mesh.raycast = () => {};
  mesh.visible = false;
  let shown;
  mesh.onBeforeRender = (_, scene, camera) => sight.copy(shown.root.matrixWorld).invert().multiply(camera.matrixWorld);
  const skins = new Map(), nodes = new Map();
  function putBack() {
    undress?.();
    for (const [skin, state] of skins) Object.assign(skin, state);
    for (const [node, renderOrder] of nodes) if (node.renderOrder === order.standing) node.renderOrder = renderOrder;
    skins.clear();
    nodes.clear();
  }
  function standOver(node) {
    const { material: skin, renderOrder } = node;
    if (!skin || node.userData.beneath || nodes.has(node) || skin.transparent && !skins.has(skin)) return;
    if (!skins.has(skin)) {
      const { transparent, blending, forceSinglePass } = skin;
      skins.set(skin, { transparent, blending, forceSinglePass });
      Object.assign(skin, { transparent: true, blending: THREE.NoBlending, forceSinglePass: true });
    }
    nodes.set(node, renderOrder);
    node.renderOrder = order.standing;
  }
  function update(scene, visible, config) {
    const asked = !!visible && ruled(config);
    if (asked !== mesh.visible || visible !== shown) putBack();
    mesh.visible = asked;
    shown = visible;
    if (!mesh.visible) return;
    if (!mesh.parent) scene.add(mesh);
    dots.value = looks[config.grid];
    ground.value = visible.phase.ground ?? 0;
    recede.value = visible.phase.depthShift ?? 0;
    visible.root.traverseVisible(standOver);
    visible.expanded.traverseVisible(standOver);
  }
  function dispose() {
    putBack();
    mesh.removeFromParent();
    geometry.dispose();
    material.dispose();
    for (const fn of cleanup) fn();
  }
  return { mesh, putBack, update, dispose };
}
