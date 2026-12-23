import * as THREE from 'three';
import { windpump } from './farm-windpump.js';
import { farmGrain } from './farm-light.js';
import { groundHeight } from './farm-relief.js';
import { shineOnFrame } from './frame-flight.js';
import { granary } from './granary.js';
import { stormTractor } from './storm-tractor.js';
import { stormFlash } from './farm-clock.js';
import { wheat } from './wheat.js';

export function prairie(kit) {
  const span = Math.max(0,kit.exhibit.items.length-1)*5.2;
  const centers = kit.exhibit.items.map((_,i) => -3-span+10.4*i);
  const grain = farmGrain(kit);
  const {phase}=kit;
  const height={value:1};
  phase.towerHeight=height;
  phase.poseSubject=()=>{
    const {seat,eyeY=260,eyeZ=350,tabletop}=phase.config??{};
    const y=seat?.y??eyeY, z=seat?.z??eyeZ;
    const lift=Math.min(1,Math.max(0,(y-160)/120));
    const run=Math.min(1,z/Math.max(1,y));
    height.value=phase.folded&&tabletop ?
      1+.41*lift*run*run*(phase.sweep?.value??1)*(1-(phase.closeup||0)):1;
    for(const bin of bins) bin.scale.y=height.value;
  };
  kit.prepareView(phase.poseSubject);
  wheat(kit,span,grain);
  phase.relief=groundHeight;
  for (const name of ['Prairie and wagon road','Winter wheat']) kit.root.getObjectByName(name).userData.covers=true;
  kit.root.getObjectByName('Harvest and twin ruts').userData.floods=true;
  for (const name of ['Prairie and wagon road','Winter wheat','Harvest and twin ruts']) kit.root.getObjectByName(name).userData.beneath=true;
  const bins=granary(kit,centers,grain);
  windpump(kit);
  stormTractor(kit);
  const cloud=new THREE.Object3D();
  cloud.position.set(33,44,-6);
  kit.root.add(cloud);
  const lightning={node:cloud,color:[.6,.8,1.25],level:0};
  shineOnFrame(phase,lightning);
  kit.tick(seconds=>{ lightning.level=phase.enabled ? 5*stormFlash(seconds) : 0; });
}
