import * as THREE from 'three';
import { defaults } from './projection.js';
import { depthBudget, openingDepth } from './worlds/scenic-depth.js';

const spacing = 10;

const vertexShader = `
  attribute vec3 lattice;
  varying vec3 cell;
  void main() {
    cell = lattice;
    gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.);
  }
`;

const fragmentShader = `
  uniform vec3 tint;
  uniform float reach;
  varying vec3 cell;
  void main() {
    vec2 grid = cell.xy / ${spacing}.;
    vec2 offset = abs(fract(grid + .5) - .5) / max(fwidth(grid), vec2(.0001));
    float slope = fwidth(cell.z);
    float rim = slope > 0. ? abs(cell.z - reach) / slope : 1e4;
    float near = min(min(offset.x, offset.y), rim);
    float core = 1. - smoothstep(.35, 1.15, near);
    float edge = 1. - smoothstep(1.15, 2.6, near);
    float fade = 1. - .38 * clamp(cell.z / max(reach, 1.), 0., 1.);
    gl_FragColor = vec4(tint * core * fade, .7 * edge * fade);
  }
`;

export function farWall(config, passes) {
  if (!(config?.deepSpace || config?.deepSpacePreview) || config.mode !== 'duo' || passes?.length !== 2) return null;
  const [wall] = passes;
  const tilt = -wall.camera.rotation.x;
  const seatY = config.seat?.y ?? config.eyeY ?? defaults.eyeY, seatZ = config.seat?.z ?? config.eyeZ ?? defaults.eyeZ;
  const distance = seatY * Math.sin(tilt) + seatZ * Math.cos(tilt);
  return config.deepSpacePreview ? openingDepth(distance, wall.heightMm) : depthBudget(distance, wall.farMm - wall.nearMm);
}

export function recess() {
  const positions = new Float32Array(5 * 4 * 3);
  const lattice = new Float32Array(5 * 4 * 3);
  const index = [];
  for (let face = 0; face < 5; face++) index.push(4 * face, 4 * face + 1, 4 * face + 2, 4 * face, 4 * face + 2, 4 * face + 3);
  const geometry = new THREE.BufferGeometry();
  const place = new THREE.BufferAttribute(positions, 3);
  const grid = new THREE.BufferAttribute(lattice, 3);
  geometry.setAttribute('position', place);
  geometry.setAttribute('lattice', grid);
  geometry.setIndex(index);
  const reach = { value: 0 };
  const material = new THREE.ShaderMaterial({
    vertexShader, fragmentShader, side: THREE.DoubleSide,
    transparent: true, premultipliedAlpha: true, depthWrite: false,
    uniforms: { tint: { value: new THREE.Color(.16, .2, .26) }, reach },
  });
  const mesh = new THREE.Mesh(geometry, material);
  mesh.name = 'Deep space';
  mesh.frustumCulled = false;
  mesh.renderOrder = -1;
  mesh.raycast = () => {};
  mesh.visible = false;
  let shape = '';
  function build(half, bottom, top, tilt, depth) {
    const sin = Math.sin(tilt), cos = Math.cos(tilt);
    const corners = [
      [[-half, bottom, 0], [half, bottom, 0], [half, bottom, depth], [-half, bottom, depth]],
      [[-half, top, 0], [half, top, 0], [half, top, depth], [-half, top, depth]],
      [[-half, bottom, 0], [-half, top, 0], [-half, top, depth], [-half, bottom, depth]],
      [[half, bottom, 0], [half, top, 0], [half, top, depth], [half, bottom, depth]],
      [[-half, bottom, depth], [half, bottom, depth], [half, top, depth], [-half, top, depth]],
    ];
    const plan = [(x, up, back) => [x, back], (x, up, back) => [x, back], (x, up, back) => [back, up], (x, up, back) => [back, up], (x, up) => [x, up]];
    let i = 0;
    for (const [face, quad] of corners.entries()) {
      for (const [x, up, back] of quad) {
        positions.set([x, up * cos - back * sin, -up * sin - back * cos], i);
        lattice.set([...plan[face](x, up, back), back], i);
        i += 3;
      }
    }
    place.needsUpdate = true;
    grid.needsUpdate = true;
    geometry.computeBoundingSphere();
    reach.value = depth;
  }
  function update(scene, passes, config) {
    const depth = farWall(config, passes);
    mesh.visible = depth !== null;
    if (!mesh.visible) return;
    if (!mesh.parent) scene.add(mesh);
    const [wall] = passes;
    const tilt = -wall.camera.rotation.x;
    const next = [wall.halfWidthMm, wall.nearMm, wall.farMm, tilt, depth].join();
    if (next !== shape) {
      shape = next;
      build(wall.halfWidthMm, wall.nearMm, wall.farMm, tilt, depth);
    }
    mesh.scale.setScalar(wall.unitsPerMm);
  }
  function dispose() {
    mesh.removeFromParent();
    geometry.dispose();
    material.dispose();
  }
  return { mesh, update, dispose };
}
