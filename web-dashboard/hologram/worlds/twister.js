import * as THREE from 'three';
import { prairieDamage } from './prairie-damage.js';
import { squallField } from './squall-field.js';
import { squallVolume } from './squall-volume.js';

export function twister(kit) {
  const { field, shadow, profile, update, seed } = squallField();
  let state = seed;
  const random = () => (state = (Math.imul(state,1664525)+1013904223) >>> 0) / 4294967296;
  kit.release(() => {
    field.dispose();
    shadow.dispose();
    profile.dispose();
  });
  const seconds = { value: 0 }, reveal = { value: 1 };
  function add(name, geometry, material, order) {
    const mesh = new THREE.Mesh(geometry, material);
    mesh.name = name;
    mesh.userData.light = true;
    mesh.raycast = () => {};
    mesh.frustumCulled = false;
    mesh.renderOrder = order;
    kit.root.add(mesh);
    return mesh;
  }

  const eye = new THREE.Vector3(0,55,140);
  const drift = new THREE.Vector2(1,0);
  const { geometry, material } = squallVolume({
    seconds, reveal, field: { value: field }, shadeMap: { value: shadow }, profile: { value: profile },
    closeup: {value:0}, eye: { value: eye }, drift: { value: drift },
    span: { value: Math.max(0,kit.exhibit.items.length-1)*5.2 },
  });
  add('Supercell',geometry,material,-20);
  const farm = prairieDamage(add,random,seconds);
  kit.prepareView(viewer => {
    eye.copy(viewer);
    material.uniforms.closeup.value=kit.phase.closeup ?? 0;
  });
  kit.tick(time => {
    seconds.value = kit.phase.enabled ? time : 0;
    update(seconds.value);
    const angle = -.32*seconds.value;
    drift.set(Math.cos(angle),Math.sin(angle));
  });
  kit.animate(t => {
    reveal.value = THREE.MathUtils.smoothstep(t,0,.68);
    farm.scale.y = Math.max(.001,THREE.MathUtils.smootherstep(t,0,.55));
    farm.visible = t > 0;
  });
}
