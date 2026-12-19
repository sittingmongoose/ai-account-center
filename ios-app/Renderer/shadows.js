import { installIceShadows } from '../../web-dashboard/hologram/worlds/alpine-shadow.js';
import { installRockShadows } from '../../web-dashboard/hologram/worlds/canyon-rock-shadow.js';
import { installFlightNormals } from '../../web-dashboard/hologram/worlds/canyon-swifts.js';

const { __aacImprint, __aacIceLight, __aacCast, __aacNormals } = globalThis;
if (typeof __aacImprint === 'function' && typeof __aacIceLight === 'function') {
  installIceShadows(__aacImprint, __aacIceLight);
}
if (typeof __aacCast === 'function') {
  installRockShadows((points,index,column,pixels)=>
    points.itemSize===3 && !points.normalized && !points.isInterleavedBufferAttribute &&
    __aacCast(points.array,index,column.x,column.z,pixels));
}
if (typeof __aacNormals === 'function') installFlightNormals(__aacNormals);
