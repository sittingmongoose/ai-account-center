import { artwork } from './artwork.js';
import { scenery } from './scenery.js';
import * as THREE from 'three';

function swell() {
  const geometry=new THREE.PlaneGeometry(2,2,157,135).rotateX(-Math.PI/2);
  const points=geometry.attributes.position;
  const rate=v=>v*(43+26*v*v+1500*v**26);
  for(let i=0;i<points.count;i++) {
    const x=points.getX(i),z=points.getZ(i);
    const dx=1/geometry.parameters.widthSegments,dz=1/geometry.parameters.heightSegments;
    geometry.attributes.uv.setXY(i,rate(x+dx)-rate(x-dx),rate(z+dz)-rate(z-dz));
    points.setXYZ(i,rate(x),0,rate(z));
  }
  return geometry;
}

export function atlantic(kit,light,wakes,skerryScale={value:1}) {
  const mirror=kit.mirror={planar:{value:null},projector:{value:new THREE.Matrix4()}};
  const geometry=scenery('swell',swell);
  const mode=kit.exhibit.heatView ?? 'day';
  const material=new THREE.ShaderMaterial({
    uniforms:{skerryScale,...light,...mirror,cutters:{value:wakes},
      fieldMode:{value:Number(mode==='map'||mode==='city')},dialMode:{value:Number(mode==='dial')},
      northsea:{value:kit.textures?.acquire?.('northsea') ?? null},
    },
    ...artwork.coast.ocean,
  });
  const water=new THREE.Mesh(geometry,material);
  water.name='Atlantic swell';
  water.userData.light=water.userData.floods=water.userData.beneath=true;
  water.raycast=()=>{};
  kit.root.add(water);
}
