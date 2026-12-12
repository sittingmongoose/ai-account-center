import * as THREE from 'three';
import { caldera } from './caldera.js';
import { volcanoCone } from './volcano-cone.js';
import { volcanoEruption, eruptionLight } from './volcano-eruption.js';
import { volcanoPlume } from './volcano-plume.js';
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
  const mount=group(bay,'Volcanic island');
  const pivot=group(mount,'Crater pivot');
  const cone=group(pivot,'Erupting summit');
  cone.position.set(20,0,88);
  const approach=group(mount,'Rear coast');
  approach.rotation.y=-.43035;
  const foothills=group(approach,'Foothills');
  foothills.position.copy(cone.position);
  const summit={...kit,root:cone,foothills};
  const local={...light,eye:{value:new THREE.Vector3()}};
  volcanoCone(summit,local);
  volcanoEruption(summit,local);
  volcanoPlume(summit,local);
  volcanoPalms(island,light);
  coveCliffs(island,light);
  bay.traverse(node=>{
    if (node.isMesh && !node.material.transparent) node.layers.enable(2);
  });
  coveCorals(island,light);
  tidepools(island,light);
  const mirror=kit.mirror={planar:{value:null},projector:{value:new THREE.Matrix4()}};
  const surface={
    ...light,...mirror,shore:chart.shore,sweep:chart.sweep,turn:{value:0},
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
    mount.position.set(folded ? -2.2 : -2,0,folded ? -33.6 : -86);
    const rise=.024+.976*light.reveal.value;
    if (folded) mount.scale.set(.952,1.27*rise,.185);
    else mount.scale.set(2.13,1.54*rise,.413);
    pivot.rotation.y=angle-.43035;
    surface.molten.value.set(8,0,-27).add(cone.position)
      .applyAxisAngle(vertical,pivot.rotation.y).multiply(mount.scale).add(mount.position);
  }
  place();
  kit.prepareView(eye=>{
    place();
    reading.updateWorldMatrix(true,false);
    for (const update of annotations) update(focus.copy(eye).sub(reading.position).divideScalar(reading.scale.x));
    light.eye.value.copy(eye).applyAxisAngle(vertical,root.rotation.y);
    local.eye.value.copy(light.eye.value).sub(mount.position).divide(mount.scale)
      .applyAxisAngle(vertical,-pivot.rotation.y).sub(cone.position);
  });
}
