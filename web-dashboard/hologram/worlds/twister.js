import * as THREE from 'three';
import { wheatForce } from './farm-wind.js';
import { farmBench } from './farm-relief.js';
import { prairieDamage } from './prairie-damage.js';
import { funnelProfileBounds, squallField } from './squall-field.js';
import { squallVolume } from './squall-volume.js';

const splay = .0105;
const height = { wide:1.15, close:.8 }, rake = 6.4;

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
  const { geometry, material, sightline, foot, pierces, entersAt } = squallVolume({
    towerHeight:kit.phase.towerHeight??{value:1}, seconds, reveal, field: { value: field }, shadeMap: { value: shadow }, profile: { value: profile },
    closeup: {value:0}, eye: { value: eye }, drift: { value: drift },
    span: { value: Math.max(0,kit.exhibit.items.length-1)*5.2 },
  });
  Object.assign(add('Supercell',geometry,material,-20).userData,{pierces,entersAt});
  const bank=material.uniforms.bank;
  kit.phase.stormBank=bank.value;
  const farm = prairieDamage(add,random,seconds,bank,material.uniforms.eye);
  farm.userData.crosses = true;
  kit.prepareView(viewer => {
    const pose=kit.phase, yaw=kit.root.rotation.y;
    if (pose.folded && pose.config?.tabletop) {
      const closeup=pose.closeup??0, tall=THREE.MathUtils.lerp(height.wide,height.close,closeup);
      const pitch=THREE.MathUtils.degToRad(THREE.MathUtils.clamp((pose.config.angle??134.06)-90-rake/tall,9,49));
      const reach=tall*Math.sin(pitch);
      const across=splay*(foot.x*Math.cos(yaw)+foot.y*Math.sin(yaw))*(1-closeup);
      bank.value.set(reach*Math.sin(yaw)+across*Math.cos(yaw),tall*Math.cos(pitch)-1,across*Math.sin(yaw)-reach*Math.cos(yaw));
    } else bank.value.set(0,0,0);
    sightline(viewer,kit.root.matrixWorld.getMaxScaleOnAxis());
    material.uniforms.closeup.value=kit.phase.closeup ?? 0;
    if (kit.soundAt) {
      const {data,width} = profile.image;
      const waist = Math.round((width-1)*.29);
      kit.soundAt(2,kit.root,31.8,farmBench+.88,-5);
      kit.soundAt(3,kit.root,41.88,farmBench+2.55,-5.6);
      const { xMin, xSpan, zMin, zSpan, height } = funnelProfileBounds;
      kit.soundAt(0,kit.root,xMin+data[0]*xSpan/255,0,zMin+data[1]*zSpan/255);
      const h=height*waist/(width-1),lean=bank.value;
      kit.soundAt(1,kit.root,xMin+data[waist*4]*xSpan/255+lean.x*h,h*(1+lean.y),zMin+data[waist*4+1]*zSpan/255+lean.z*h);
    }
  });
  kit.tick(time => {
    seconds.value = kit.phase.enabled ? time : 0;
    const gust = wheatForce(seconds.value-.22,25,-30);
    material.uniforms.dustLift.value = .78+.54*THREE.MathUtils.smoothstep(gust,.26,1.17);
    update(seconds.value);
    const angle = -.32*seconds.value;
    drift.set(Math.cos(angle),Math.sin(angle));
  });
  kit.animate(t => {
    reveal.value = THREE.MathUtils.smoothstep(t,0,.68);
    farm.material.uniforms.rise.value = Math.max(.001,THREE.MathUtils.smootherstep(t,0,.55));
    farm.visible = t > 0;
  });
}
