import * as THREE from 'three';
import { crystal, plateReach } from './reading-crystal.js';

const vertexShader = `
  attribute vec3 engraving;
  varying vec3 detail;
  varying vec3 point;
  uniform float scan;
  void main() {
    point = position;
    detail = engraving;
    if (engraving.z > 0.) {
      point.y += mix(-6.8, 6.8, scan);
      point.z += mix(-3.6, 3.6, scan);
    }
    gl_Position = projectionMatrix * modelViewMatrix * vec4(point, 1.);
  }
`;

const fragmentShader = `
  varying vec3 detail;
  varying vec3 point;
  uniform float focus, opacity, scan, motion, clockTime, turn, bearing;
  void main() {
    float path = point.x * .36 + point.z * .64;
    float angle = path + bearing * 6. + motion * (turn + clockTime * .38);
    vec3 spectrum = .5 + .5 * cos(angle + vec3(0., 2.1, 4.2));
    vec3 cyan = vec3(.37, .84, 1.) + .21 * spectrum;
    vec3 ink = mix(cyan, vec3(1.35, .52, .105), detail.y * focus);
    float wave = exp(-abs(point.y + 6.8 - scan * 13.6) * 1.55);
    float pulse = pow(.5 + .5 * cos(angle), 12.);
    float alpha = detail.x * opacity * mix(.64, 1., focus);
    if (detail.z > 0.) {
      alpha *= smoothstep(0., .16, scan) * (1. - smoothstep(.8, 1., scan));
      alpha *= 1. - smoothstep(2., 9.8, abs(point.x));
    }
    gl_FragColor = vec4(ink * (1. + motion * (.38 * pulse + .85 * wave)), alpha);
    #include <colorspace_fragment>
  }
`;

const noop = () => {};
const templates = [null, null];

function engravingTemplate(mechanical) {
  const slot = +mechanical;
  let template = templates[slot];
  if (template) return template;
  const divisions = mechanical ? 24 : 16;
  const floats = 12 * (divisions + 14);
  const position = new Float32Array(floats);
  const engravingData = new Float32Array(floats);
  let offset = 0;
  function stroke(ax, ay, az, bx, by, bz, intensity, amber = 0, scan = 0) {
    position[offset] = ax; position[offset + 1] = ay; position[offset + 2] = az;
    position[offset + 3] = bx; position[offset + 4] = by; position[offset + 5] = bz;
    engravingData[offset] = intensity; engravingData[offset + 1] = amber; engravingData[offset + 2] = scan;
    engravingData[offset + 3] = intensity; engravingData[offset + 4] = amber; engravingData[offset + 5] = scan;
    offset += 6;
  }
  for (let s = 0; s < 2; s++) {
    const sign = s ? 1 : -1;
    const x = sign * 9.6;
    stroke(sign * 1.5, 5.55, -1.5, x, 5.55, -1.5, .44);
    stroke(x, 5.55, -1.5, x + sign * .86, 4.69, -2.4, .52);
    stroke(x + sign * .86, 4.69, -2.4, x + sign * 1.88, 4.69, -2.4, .7);
    stroke(x, -5.7, -.6, sign * 3, -5.7, -.6, .36);
    stroke(x, -5.7, -.6, x + sign * 1.24, -4.46, -2.9, .53);
    for (let i = 0; i <= divisions; i++) {
      const u = sign * (1.5 + i * 8.1 / divisions);
      const major = i % 4 === 0;
      stroke(u, 5.85, -1.5, u, major ? 6.38 : 6.05, -1.5, major ? .8 : .42);
    }
    for (let i = 0; i < 4; i++) {
      const u = sign * (7.8 + i * .42);
      stroke(u, -6.15, 1.25, u + sign * .22, -5.87, 1.25, .64);
    }
    stroke(sign * .62, 6.06, 2.05, 0, 5.42, 2.05, 1, 1);
    stroke(sign * .63, -5.7, 1.7, sign * 1.95, -5.7, 1.7, .95, 1);
    stroke(sign * 9.8, 0, 0, 0, 0, 0, .66, 0, 1);
    stroke(sign * 9.8, -.17, -.24, 0, -.17, -.24, .19, 0, 1);
  }
  const probe = new THREE.BufferGeometry();
  probe.setAttribute('position', new THREE.BufferAttribute(position, 3));
  probe.computeBoundingBox();
  probe.computeBoundingSphere();
  template = {
    position, engraving: engravingData,
    boundingBox: probe.boundingBox, boundingSphere: probe.boundingSphere,
  };
  templates[slot] = template;
  return template;
}

function engraving(style) {
  const template = engravingTemplate(style === 'mechanical');
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position', new THREE.BufferAttribute(template.position, 3));
  geometry.setAttribute('engraving', new THREE.BufferAttribute(template.engraving, 3));
  geometry.boundingBox = template.boundingBox.clone();
  geometry.boundingSphere = template.boundingSphere.clone();
  return geometry;
}

export function lightField(root, objects, uniforms, style) {
  const geometry = engraving(style);
  const plates = new Map();
  const layers = objects.map(({ group,ink }) => {
    const local = {
      ...uniforms, focus: { value: 0 }, opacity: { value: 0 }, bearing: { value: 0 },
    };
    const marks = new THREE.LineSegments(geometry, new THREE.ShaderMaterial({
      uniforms: local, vertexShader, fragmentShader, transparent: true,
      depthTest: false, depthWrite: false, toneMapped: false,
    }));
    marks.name = 'Laser etch';
    marks.renderOrder = 58;
    marks.raycast = noop;
    group.add(marks);
    const { tilt, bound } = crystal(group, local, ink, plates);
    return { group, marks, local, tilt, bound };
  });
  let stretched = false;
  return (expansion, t, enabled) => {
    const { x: sx, y: sy, z: sz } = root.scale;
    const stretch = sx !== sy || sy !== sz;
    uniforms.motion.value = +enabled;
    uniforms.scan.value = enabled ? t < 1 ? t : expansion : 1;
    for (let i = 0; i < layers.length; i++) {
      const { group, marks, local, tilt, bound } = layers[i];
      const rx = group.rotation.x;
      const ry = group.rotation.y;
      tilt.value = rx;
      local.focus.value = group.userData.focus;
      local.opacity.value = group.userData.opacity;
      local.bearing.value = ry;
      marks.rotation.set(-.3 * (rx + .4), -.42 * ry, 0);
      if (stretch ? group.visible : stretched) plateReach(bound, root.scale, group.quaternion);
    }
    stretched = stretch;
  };
}
