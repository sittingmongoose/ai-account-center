import { layers } from '../../../hologram/worlds/crossing.js';

export const quiet=45;
const rim={x:.1,y:.0703,lip:.014};
const foot=.5+27/157.72;

const copied=node=>node.name.endsWith(' over the border');
export const parts={
  solid:node=>node.userData.crosses || copied(node) && node.parent.userData.wades,
  body:node=>copied(node) && !!node.parent.userData.pierces,
  smoke:node=>!!node.userData.billows,
  air:node=>!node.userData.crosses && !copied(node) && node.material.transparent && node.renderOrder>layers.airspace,
};

export function mute(root,...chosen) {
  const saved=new Map();
  root.traverse(node=>{
    if (!node.material || saved.has(node.material) || !chosen.some(part=>part(node))) return;
    const {colorWrite,depthWrite}=node.material;
    saved.set(node.material,{colorWrite,depthWrite});
    Object.assign(node.material,{colorWrite:false,depthWrite:false});
  });
  return ()=>{ for (const [material,state] of saved) Object.assign(material,state); };
}

export function borderStart(root,height) {
  let covered=false;
  root.traverse(node=>{ covered||=!!node.userData.covers; });
  return covered ? Math.ceil(foot*height) : 0;
}

export function frame(gl) {
  const data=new Uint8Array(4*gl.drawingBufferWidth*gl.drawingBufferHeight);
  gl.readPixels(0,0,gl.drawingBufferWidth,gl.drawingBufferHeight,gl.RGBA,gl.UNSIGNED_BYTE,data);
  return data;
}

function* ring(width,height,from) {
  const left=Math.floor((rim.x-rim.lip)*width),low=Math.floor((rim.y-rim.lip*width/height)*height);
  for (let y=from;y<height;y++) for (let x=0;x<width;x++) {
    if (y>=low && y<height-low && x===left) x=width-left;
    yield 4*(y*width+x);
  }
}

export function share(width,height,accept,from=0) {
  let found=0,count=0;
  for (const i of ring(width,height,from)) {
    count++;
    if (accept(i)) found++;
  }
  return found/count;
}

export function differs(a,b) {
  return i=>Math.max(Math.abs(a[i]-b[i]),Math.abs(a[i+1]-b[i+1]),Math.abs(a[i+2]-b[i+2]))>12;
}

export const dark=data=>i=>Math.max(data[i],data[i+1],data[i+2])<quiet;

export function edgeLight(data,width,height,from=0) {
  let peak=0;
  const at=(x,y)=>{ const i=4*(y*width+x); peak=Math.max(peak,data[i],data[i+1],data[i+2]); };
  for (let x=0;x<width;x++) { if (!from) at(x,0); at(x,height-1); }
  for (let y=from;y<height;y++) { at(0,y); at(width-1,y); }
  return peak;
}
