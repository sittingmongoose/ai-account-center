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
  const { geometry, material, sightline } = squallVolume({
    towerHeight:kit.phase.towerHeight??{value:1}, seconds, reveal, field: { value: field }, shadeMap: { value: shadow }, profile: { value: profile },
    closeup: {value:0}, eye: { value: eye }, drift: { value: drift },
    span: { value: Math.max(0,kit.exhibit.items.length-1)*5.2 },
  });
  add('Supercell',geometry,material,-20);
  const bank=material.uniforms.bank;
  kit.phase.stormBank=bank.value;
  const farm = prairieDamage(add,random,seconds,bank);
  kit.prepareView(viewer => {
    const pose=kit.phase, yaw=kit.root.rotation.y;
    if (pose.folded && pose.config?.tabletop) {
      const pitch=THREE.MathUtils.degToRad(THREE.MathUtils.clamp((pose.config.angle??134.06)-90-8,9,49));
      const reach=.8*Math.sin(pitch);
      bank.value.set(reach*Math.sin(yaw),.8*Math.cos(pitch)-1,-reach*Math.cos(yaw));
    } else bank.value.set(0,0,0);
    sightline(viewer,kit.root.matrixWorld.getMaxScaleOnAxis());
    material.uniforms.closeup.value=kit.phase.closeup ?? 0;
    if (kit.soundAt) {
      const {data,width} = profile.image;
      const waist = Math.round((width-1)*.29);
      kit.soundAt(2,kit.root,31.8,.88,-5);
      kit.soundAt(3,kit.root,41.88,2.55,-5.6);
      kit.soundAt(0,kit.root,4+data[0]*28/255,0,-36+data[1]*8/255);
      const h=82*waist/(width-1),lean=bank.value;
      kit.soundAt(1,kit.root,4+data[waist*4]*28/255+lean.x*h,h*(1+lean.y),-36+data[waist*4+1]*8/255+lean.z*h);
    }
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
