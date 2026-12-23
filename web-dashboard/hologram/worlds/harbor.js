import * as THREE from 'three';
import { metalwork, pier, berth } from './cargo.js';
import { breakwater } from './breakwater.js';
import { gulls } from './port-gulls.js';
import { hoistedCargo } from './hoisted-cargo.js';
import { scenicDepth, sightlineProjection } from './scenic-depth.js';
import { sightline, portDepth } from './port-light.js';

const sailing=15;

function intervalReach(direction,low,high) {
  return direction>0 ? direction*high : direction<0 ? direction*low : 0;
}

export function harborSupports(kit,...meshes) {
  const unit=new THREE.Box3(new THREE.Vector3(-.5,-.5,-.5),new THREE.Vector3(.5,.5,.5));
  const box=new THREE.Box3(), part=new THREE.Matrix4();
  const frame=new THREE.Matrix4();
  const parts=[];
  kit.root.updateMatrixWorld(true);
  for(const mesh of meshes) {
    const section=mesh.geometry.attributes.section;
    frame.copy(kit.root.matrixWorld).invert().multiply(mesh.matrixWorld);
    for(let i=0;i<mesh.count;i++) {
      mesh.getMatrixAt(i,part);
      box.copy(unit).applyMatrix4(part.premultiply(frame));
      const moving=Math.abs(section.getX(i)+.5)-.5===sailing;
      parts.push(moving ? [box.max.y,-Infinity,Infinity,-Infinity,Infinity] : [box.max.y,box.min.x,box.max.x,box.min.z,box.max.z]);
    }
  }
  parts.sort((a,b)=>b[0]-a[0]);
  const extents=Float64Array.from(parts.flat());
  return (x,z,guard)=>{
    for(let k=0;k<extents.length;k+=5) {
      const along=intervalReach(x,extents[k+1],extents[k+2])+intervalReach(z,extents[k+3],extents[k+4]);
      if(along>guard) return extents[k];
    }
    return 0;
  };
}

export function harbor(kit) {
  const projection = sightlineProjection(()=>sightline.compression*portDepth(kit));
  scenicDepth(kit,projection);
  const batch = metalwork(kit);
  const items = kit.exhibit.items;
  const lane = Math.min(7.5,38/Math.max(1,items.length-1));
  breakwater(kit,batch,lane);
  kit.root.getObjectByName('Singapore Strait').userData.floods=true;
  kit.root.getObjectByName('Singapore Strait').userData.beneath=true;
  hoistedCargo(kit);
  gulls(kit);
  const base = pier(batch);
  items.forEach((item,i)=>berth(kit,batch,base,item,i,(i-(items.length-1)/2)*lane));
  projection.support(harborSupports(kit,...['Pasir Panjang terminal','Harbor landing'].map(name=>kit.root.getObjectByName(name))));
}
