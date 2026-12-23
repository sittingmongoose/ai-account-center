import * as THREE from 'three';

const pivot=new THREE.Vector3(),axis=new THREE.Vector3(),place=new THREE.Vector3(),deep=new THREE.Vector3();

function drawnAt({geometry:{attributes:{position,axle}},material:{uniforms}},i,out) {
  out.fromBufferAttribute(position,i);
  if (axle && uniforms.apart) {
    pivot.fromBufferAttribute(axle,i);
    axis.copy(uniforms.axis.value);
    out.sub(pivot).applyAxisAngle(axis,uniforms.turn.value*axle.getW(i)).addScaledVector(pivot,uniforms.apart.value);
    const {x:bend,y:beat,z:waves,w:phase}=uniforms.flex.value,{x}=out;
    out.y+=beat*THREE.MathUtils.clamp(.55-x,0,2)*Math.sin(waves*x+phase)-bend*x*x;
  }
  return out;
}

function seenFrom({camera,seatDepth,unitsPerMm},root,[halfWidth,halfHeight],place) {
  const lead=(deep.copy(place).applyMatrix4(camera.matrixWorldInverse).z+seatDepth)/unitsPerMm,{y}=root.worldToLocal(deep.copy(place));
  place.project(camera);
  return {x:place.x*halfWidth,y:place.y*halfHeight,lead,above:y};
}

export const centre=(node,pass,root,half)=>seenFrom(pass,root,half,place.setFromMatrixPosition(node.matrixWorld));

export function outline(part,pass,root,half,most=900) {
  const {position,veil}=part.geometry.attributes,skip=Math.max(1,Math.floor(position.count/most)),points=[];
  for (let i=0;i<position.count;i+=skip) {
    if (veil?.getZ(i)>0) continue;
    points.push(seenFrom(pass,root,half,drawnAt(part,i,place).applyMatrix4(part.matrixWorld)));
  }
  return points;
}
