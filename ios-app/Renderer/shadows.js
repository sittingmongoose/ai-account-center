import { installIceShadows } from '../../web-dashboard/hologram/worlds/alpine-shadow.js';
import { installRockShadows } from '../../web-dashboard/hologram/worlds/canyon-rock-shadow.js';
import { installFlightNormals } from '../../web-dashboard/hologram/worlds/canyon-swifts.js';

const { __aacImprint, __aacIceLight, __aacCast, __aacNormals, __aacPose, __aacPrepareFlight } = globalThis;
if (typeof __aacImprint === 'function' && typeof __aacIceLight === 'function') {
  installIceShadows(__aacImprint, __aacIceLight);
}
if (typeof __aacCast === 'function') {
  installRockShadows((points,index,column,pixels)=>
    points.itemSize===3 && !points.normalized && !points.isInterleavedBufferAttribute &&
    __aacCast(points.array,index,column.x,column.z,pixels));
}
function checkedFlight(bind,index,fields,count) {
  const deform=__aacPrepareFlight(bind,index,fields,count);
  if(typeof deform!=='function') throw Error('Missing cached flight');
  const positions=new Float32Array(bind.length/4*count*3);
  const normals=new Float32Array(positions.length);
  const matches=(a,b)=>{
    const control=new Uint32Array(a.buffer,a.byteOffset,a.length);
    const trial=new Uint32Array(b.buffer,b.byteOffset,b.length);
    if(control.length!==trial.length) return false;
    for(let i=0;i<trial.length;i++) if(trial[i]!==control[i]) return false;
    return true;
  };
  return (frame,pos,norm)=>{
    if(!__aacPose(bind,frame,fields,positions)||!__aacNormals(positions,index,normals)) throw Error('Missing reference');
    if(!deform(frame,pos,norm)||!matches(positions,pos)||!matches(normals,norm)) throw Error('Different flight');
    return true;
  };
}
installFlightNormals(
  typeof __aacNormals==='function' ? __aacNormals : undefined,
  typeof __aacPose==='function' ? __aacPose : undefined,
  globalThis.__aacFlightCheck ? checkedFlight : typeof __aacPrepareFlight==='function' ? __aacPrepareFlight : undefined,
);
