import * as THREE from 'three';

export function afloat(boat,berth) {
  const {fleet,farHeight}=boat.material.uniforms;
  return point=>{
    const {x,y:z,z:course,w:far}=fleet.value[berth];
    const c=Math.cos(course),s=Math.sin(course);
    const world=new THREE.Vector3(
      x+c*point.x-s*point.z,
      point.y*THREE.MathUtils.lerp(1,farHeight.value,far),
      z+s*point.x+c*point.z,
    ).applyMatrix4(boat.matrixWorld);
    const center=new THREE.Vector3(x,0,z).applyMatrix4(boat.matrixWorld);
    world.z=THREE.MathUtils.lerp(world.z,center.z,.9*far);
    return world;
  };
}
