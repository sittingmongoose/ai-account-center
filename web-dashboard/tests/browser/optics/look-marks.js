import * as THREE from 'three';
import { optics } from '../../../hologram/optics.js';
import { lookOf, wardrobe } from '../../../hologram/looks.js';
import { addsCover } from '../../../hologram/worlds/squall-volume.js';

const size=320, margin=24;
const renderer=new THREE.WebGLRenderer({antialias:false}), gl=renderer.getContext();
renderer.setSize(size,size,false);
renderer.setClearColor(0,0);
renderer.autoClear=false;
const lens=optics(renderer), clothes=wardrobe();
const camera=new THREE.PerspectiveCamera(28,1,20,900);
camera.position.set(0,190,230);
camera.lookAt(0,0,0);
camera.updateMatrixWorld(true);

const paint=(color,changes={})=>new THREE.MeshBasicMaterial({color:new THREE.Color(...color),...changes});
const sky=[.12,.3,.55], black=[0,0,0], clear={transparent:true,depthWrite:false};

function hills(smooth) {
  const plane=new THREE.PlaneGeometry(700,700,36,36).rotateX(-Math.PI/2), {position}=plane.attributes;
  for (let i=0;i<position.count;i++) position.setY(i,7*Math.sin(position.getX(i)/21)*Math.cos(position.getZ(i)/26));
  const geometry=smooth ? plane : plane.toNonIndexed();
  geometry.computeVertexNormals();
  return new THREE.Mesh(geometry,paint(sky));
}

function steps(color,changes) {
  return [[0,0,0,700,2,700],[-22,16,8,34,34,34],[26,10,-14,30,22,42]].map(([x,y,z,wide,tall,deep])=>{
    const box=new THREE.Mesh(new THREE.BoxGeometry(wide,tall,deep),paint(color,changes));
    box.position.set(x,y,z);
    return box;
  });
}

function cover(color,changes,order) {
  const sheet=new THREE.Mesh(new THREE.PlaneGeometry(400,400),paint(color,{...clear,...changes}));
  sheet.position.copy(camera.position).multiplyScalar(.6);
  sheet.quaternion.copy(camera.quaternion);
  sheet.renderOrder=order;
  return sheet;
}

function framed(parts) {
  const frame=new THREE.Group();
  frame.userData.frames=true;
  return [frame.add(...parts)];
}

function roled(parts,role) {
  for (const {userData} of parts) userData.role=role;
  return parts;
}

const scenes={
  'cut facets':()=>[hills(false)],
  'boxes':()=>steps(sky),
  'smooth ground':()=>[hills(true)],
  'boxes behind a cloud':()=>[...steps(sky),cover(sky,{},1)],
  'boxes behind a storm':()=>[...steps([.5,.1,.02]),cover(sky,addsCover,-20)],
  'boxes behind a sign and a leaf':()=>[...steps(sky),cover(sky,{toneMapped:false},1),cover(sky,{},2)],
  'black frame around the glass':()=>framed(steps(black)),
  'black glass over the scene':()=>[...steps(sky),...framed([cover(black,{},1)])],
  'front edge of the glass':()=>roled(steps(sky,{transparent:true}),'air'),
};

function picture(name,style) {
  const scene=new THREE.Scene(), root=new THREE.Group(), expanded=new THREE.Group(), pass={camera,x:0,y:0,width:size,height:size};
  root.add(...scenes[name]());
  scene.add(root,expanded);
  scene.updateMatrixWorld(true);
  const model={root,expanded,targets:new Map(),phase:{ground:-60}}, worn=style!=='cinematic';
  if (worn) clothes.dress(model);
  lens.begin(size,size,1);
  renderer.clear();
  lens.region(pass);
  renderer.render(scene,camera);
  lens.present([pass],1,0,.72,0,worn ? {look:lookOf(style),model} : null);
  clothes.putBack();
  root.traverse(({geometry,material})=>{ geometry?.dispose(); material?.dispose(); });
  const pixels=new Uint8Array(4*size*size), least=[255,255,255], most=[0,0,0];
  gl.readPixels(0,0,size,size,gl.RGBA,gl.UNSIGNED_BYTE,pixels);
  for (let y=margin;y<size-margin;y++) for (let x=margin;x<size-margin;x++) for (let c=0;c<3;c++) {
    const value=pixels[4*(y*size+x)+c];
    least[c]=Math.min(least[c],value);
    most[c]=Math.max(most[c],value);
  }
  return {least,most,spread:Math.max(...most.map((value,c)=>value-least[c]))};
}

export function lookMarks(styles) {
  const seen=Object.fromEntries(Object.keys(scenes).map(name=>[name,Object.fromEntries(styles.map(style=>[style,picture(name,style)]))]));
  if (gl.getError() || gl.isContextLost()) throw Error('The scene failed');
  return seen;
}
