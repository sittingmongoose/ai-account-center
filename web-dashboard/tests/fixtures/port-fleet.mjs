import { Matrix4 } from 'three';
import { surface } from '../../hologram/worlds/port-light.js';
import { functionSource, program } from '../glsl-float.mjs';

export function finishOf(mesh,index) {
  return Math.abs(mesh.geometry.attributes.section.getX(index)+.5)-.5;
}

export function fleetPlacement(yard) {
  const {fleet,trails}=yard.material.uniforms;
  return index=>{
    const part=new Matrix4();
    yard.getMatrixAt(index,part);
    if(finishOf(yard,index)!==surface.horizon || part.elements[14]>=0) return part;
    const mat=[...part.elements].map(Math.fround);
    const [poses,wakes]=[fleet,trails].map(({value})=>value.map(row=>row.toArray().map(Math.fround)));
    const {mat:sailed}=program([functionSource(yard.material.vertexShader,'sail')],{fleet:poses,trails:wakes}).call('sail',[{mat}]);
    return part.fromArray(sailed);
  };
}

export function vesselOf(yard,index) {
  const part=new Matrix4();
  yard.getMatrixAt(index,part);
  return part.elements[12]<-20 ? 1 : 0;
}
