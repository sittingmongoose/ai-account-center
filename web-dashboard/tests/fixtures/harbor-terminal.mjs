import { InstancedBufferAttribute } from 'three';

export const terminalNames=['Pasir Panjang terminal','Harbor landing'];

export function terminal(root) {
  const [yard,cargo]=terminalNames.map(name=>root.getObjectByName(name));
  const count=yard.count+cargo.count;
  function joined({array,itemSize}) {
    const whole=new array.constructor(array.buffer,array.byteOffset,count*itemSize);
    return new InstancedBufferAttribute(whole,itemSize);
  }
  const geometry=yard.geometry.clone();
  for(const [name,attribute] of Object.entries(yard.geometry.attributes))
    geometry.setAttribute(name,attribute.isInstancedBufferAttribute ? joined(attribute) : attribute);
  return Object.create(yard,Object.fromEntries(Object.entries({
    count,geometry,instanceMatrix:joined(yard.instanceMatrix),instanceColor:joined(yard.instanceColor),
  }).map(([name,value])=>[name,{value,enumerable:true}])));
}
