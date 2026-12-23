import { selectionLayer } from '../selection.js';
import * as THREE from 'three';
import { lagoonSigns } from './lagoon-signs.js';
import { island, sectors } from './basalt.js';
import { geology } from './opal.js';

export function caldera(kit, lighting) {
  const arcs = sectors(kit);
  const seconds={value:0};
  const light=lighting ?? {seconds,flare:{value:.45},flash:{value:0}};
  if (!lighting) kit.tick(time=>seconds.value=kit.phase.enabled ? time : 0);
  const material=geology(kit,arcs,light);
  if (arcs.length) {
    island(kit,arcs,material);
    kit.root.getObjectByName('Caldera').layers.enable(2);
    kit.root.getObjectByName('Leading edge').layers.enable(2);
  } else {
    const fit=new THREE.Mesh(new THREE.PlaneGeometry(43,43).rotateX(-Math.PI/2),new THREE.MeshBasicMaterial({visible:false}));
    fit.raycast=()=>{};
    kit.root.add(fit);
    kit.release(()=>material.dispose());
  }
  selectionLayer(kit,part=>lagoonSigns(part,arcs));
  return material.uniforms;
}
