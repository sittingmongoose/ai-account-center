import * as THREE from 'three';
import { architecture } from './architecture.js';
import { artwork } from './artwork.js';
import { caldera } from './caldera.js';
import { volcanoCone } from './volcano-cone.js';
import { volcanoEruption, eruptionLight } from './volcano-eruption.js';
import { volcanoPlume, charge } from './volcano-plume.js';
import { volcanoPalms } from './volcano-palms.js';
import { coveCliffs } from './cove-cliffs.js';
import { tidepools } from './cove-tidepools.js';
import { coveCorals } from './cove-corals.js';
import { lagoonWater, islandSunset } from './cove-water.js';

const vertical=new THREE.Vector3(0,1,0);

function group(parent,name) {
  const node=new THREE.Group();
  node.name=name;
  parent.add(node);
  return node;
}

export function volcanic(kit) {
  const {root,phase}=kit;
  const light={
    seconds:{value:0},reveal:{value:1},flash:{value:0},flare:{value:.9},
    eye:{value:new THREE.Vector3(0,28,72)},horizon:{value:0},
    sunset:{value:kit.textures?.acquire('violet')??null},
  };
  phase.eruption=light;
  kit.tick(time=>{
    const t=phase.enabled ? time : 0;
    const {flash,flare}=eruptionLight(t);
    light.seconds.value=t;
    light.flare.value=flare;
    light.flash.value=phase.enabled ? flash : 0;
  });
  kit.animate(t=>light.reveal.value=THREE.MathUtils.smootherstep(t,0,.61));
  const bay=group(root,'Crater Cove');
  const island={...kit,root:bay};
  const reading=group(root,'Share dial');
  const focus=new THREE.Vector3();
  const annotations=[];
  const chart=caldera({...kit,root:reading,prepareView:fn=>annotations.push(fn)},light);
  const crown=artwork.crown(architecture,kit,reading,light);
  const mount=group(bay,'Volcanic island');
  mount.matrixAutoUpdate=false;
  const islandFrame=group(mount,'Crater pivot');
  islandFrame.rotation.y=-.43035;
  const cone=group(islandFrame,'Erupting summit');
  cone.position.set(20,0,88);
  const ridges=group(bay,'Outer ridgeline');
  const valleys=group(ridges,'Outer pivot');
  valleys.rotation.copy(islandFrame.rotation);
  const foothills=group(valleys,'Foothills');
  foothills.position.copy(cone.position);
  const summit={...kit,root:cone,foothills};
  const local={...light,chargeOffset:{value:new THREE.Vector3()},basin:{value:0},eye:{value:new THREE.Vector3()}};
  volcanoCone(summit,local);
  volcanoEruption(summit,local);
  const cloud=volcanoPlume(summit,local);
  volcanoPalms(island,light);
  coveCliffs(island,light);
  bay.traverse(node=>{
    if (node.isMesh && !node.material.transparent) node.layers.enable(2);
  });
  coveCorals(island,light);
  tidepools(island,light);
  const mirror=kit.mirror={planar:{value:null},projector:{value:new THREE.Matrix4()}};
  const surface={
    ...light,...mirror,springs:crown.height,rise:crown.rise,shore:chart.shore,sweep:chart.sweep,turn:{value:0},
    circle:{value:new THREE.Vector2(0,1)},
    molten:{value:new THREE.Vector3()},
  };
  lagoonWater(island,surface);
  islandSunset(kit,light);
  function place() {
    const folded=phase.folded;
    const angle=root.rotation.y;
    const depth=folded ? 3.15 : 5.5;
    reading.position.set(-depth*Math.sin(angle),0,depth*Math.cos(angle));
    reading.scale.setScalar(folded ? 1.005 : 1.02);
    surface.circle.value.set(depth,reading.scale.x);
    surface.turn.value=angle;
    bay.rotation.y=-angle;
    const relief=folded && phase.config?.tabletop ? 1-THREE.MathUtils.smoothstep(phase.closeup||0,0,1) : 0;
    local.basin.value=relief;
    cloud.scale.set(1-.105*relief,1-.246*relief,1);
    cloud.material.uniforms.ceiling.value=2;
    mount.position.set(folded ? -2.2 : -2,0,folded ? -33.6 : -86);
    const rise=.024+.976*light.reveal.value;
    if (folded) mount.scale.set(.952,1.27*rise,.185);
    else mount.scale.set(2.13,1.54*rise,.413);
    const mouth=surface.molten.value.set(8,0,-27).add(cone.position).applyAxisAngle(vertical,islandFrame.rotation.y);
    ridges.position.copy(mount.position);
    ridges.scale.copy(mount.scale);
    let shear=0;
    if (relief) {
      ridges.position.y=-10*relief;
      ridges.position.z-=13.4*relief;
      ridges.scale.set(.952-.13*relief,(1.27-.035*relief)*rise,.185-.067*relief);
      mount.position.x+=mouth.x*.159*relief;
      const c=phase.config;
      const tilt=THREE.MathUtils.degToRad(THREE.MathUtils.clamp(c.angle??134.06,107,145)-90);
      const s=Math.sin(tilt),b=Math.cos(tilt);
      const unit=Math.max(.01,phase.scale?.value??1);
      const shore=26+mount.position.z+mouth.z*.185;
      const step=THREE.MathUtils.clamp(6.5/unit-shore*b,-6,5.4);
      const slope=Math.sqrt(48.25*48.25-step*step);
      const height=(slope*b+step*s)/42;
      const y=c.seat?.y??c.eyeY??260,z=c.seat?.z??c.eyeZ??350;
      const run=slope*s-step*b;
      const reach=Math.min(Math.max(.58,.64*height),(run+15*height*z/Math.max(1,y))/mouth.z);
      shear=(reach*mouth.z-run)*relief/42;
      const front=(reach-.185)*relief;
      mount.position.z-=mouth.z*front;
      mount.scale.set(.952-.159*relief,(1.27-(1.27-height)*relief)*rise,.185+front);
      const far=c.heightMm*c.hinge;
      if(far>0) {
        const ceiling=far-Math.min(6,far*.106);
        const vent=26+mount.position.z+42*shear;
        const up=z+ceiling*s,back=y-ceiling*b;
        const space=ceiling*(y*s+z*b)/unit+back*vent-up*height*42;
        const high=(up*height-back*shear)*.754*48+back*reach*23;
        const size=THREE.MathUtils.clamp(space/high,.67,1);
        cloud.scale.multiplyScalar(1+(size-1)*relief);
        cloud.material.uniforms.ceiling.value=1-2*(far-ceiling)/far+1.3*(1-relief);
      }
    }
    mount.updateMatrix();
    mount.matrix.elements[6]=shear*rise;
    local.chargeOffset.value.copy(charge).multiply(cloud.scale).sub(charge);
    mouth.multiply(mount.scale).add(mount.position);
  }
  place();
  kit.prepareView(eye=>{
    place();
    kit.soundAt?.(0,cloud,0,0,0);
    kit.soundAt?.(1,cloud,charge.x,charge.y,charge.z);
    crown.move(eye,focus);
    reading.updateWorldMatrix(true,false);
    for (const update of annotations) update(focus);
    light.eye.value.copy(eye).applyAxisAngle(vertical,root.rotation.y);
    local.eye.value.copy(light.eye.value).sub(mount.position);
    local.eye.value.z-=mount.matrix.elements[6]*local.eye.value.y/mount.scale.y;
    local.eye.value.divide(mount.scale).applyAxisAngle(vertical,-islandFrame.rotation.y).sub(cone.position);
  });
}
