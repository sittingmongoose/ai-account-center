import * as THREE from 'three';
import { imprint, scenerySet } from './scenery.js';
import { portLight, shadows, surface } from './port-light.js';

const signHeight = 2.59, signWidth = 19.1;

export function berthSigns(label,item,chosen) {
  const model = label(item.label,signWidth,signHeight,{align:'right',background:chosen?'#164659':'#0d202c',weight:680});
  const cost = label(item.text,9.42,signHeight,{background:chosen?'#f8eac8':'#0d202c',color:chosen?'#10242e':'#fff5d9',weight:740});
  return [model,cost];
}

export function metalwork(kit) {
  const {pixels,ready} = imprint('port/noise',256,4*256);
  let seed = 12713;
  if(!ready) for(let i=0;i<pixels.length;i++) pixels[i] = (seed=Math.imul(seed,1664525)+1013904223) >>> 24;
  const noise = new THREE.DataTexture(pixels,256,256);
  noise.wrapS = noise.wrapT = THREE.RepeatWrapping;
  noise.magFilter = THREE.LinearFilter;
  noise.minFilter = THREE.LinearMipmapLinearFilter;
  noise.generateMipmaps = noise.needsUpdate = true;
  kit.release(()=>noise.dispose());
  const shadow = shadows(kit);
  const ends = new Float32Array(9);
  const setback = new THREE.Vector2();
  const material = portLight(kit,shadow.texture,noise,ends,setback);
  function batch(shape) {
    const transforms = [], colors = [], sections = [];
    const part = new THREE.Object3D();
    function box(x,y,z,w,h,d,tint,roll=0,yaw=0,pitch=0,kind=surface.steel,left=1,right=1) {
      part.position.set(x,y,z);
      part.scale.set(w,h,d);
      part.rotation.set(pitch,yaw,roll);
      part.updateMatrix();
      shape?.(part.matrix,y,kind);
      sections.push(kind,left,right);
      part.matrix.toArray(transforms,transforms.length);
      new THREE.Color(tint).toArray(colors,colors.length);
    }
    function fixed(key,draw,...extra) {
      const arrays = [transforms,colors,sections,...extra];
      const get = scenerySet('port/'+key,()=>{
        const starts = arrays.map(a=>a.length);
        draw(box,beam);
        return arrays.map((a,i)=>new Uint8Array(new Float64Array(a.splice(starts[i])).buffer));
      });
      arrays.forEach((a,i)=>a.push(...new Float64Array(get(i).slice().buffer)));
    }
    function mount(name, parent) {
      const attribute = (a,size)=>new THREE.InstancedBufferAttribute(new Float32Array(a),size);
      const mesh = new THREE.InstancedMesh(new THREE.BoxGeometry(),material,0);
      mesh.name = name;
      mesh.geometry.setAttribute('section',attribute(sections,3));
      mesh.instanceMatrix = attribute(transforms,16);
      mesh.instanceColor = attribute(colors,3);
      mesh.count = mesh.instanceMatrix.count;
      mesh.userData.unlit = true;
      if (!parent) {
        mesh.userData.light = true;
        mesh.raycast = () => {};
      }
      (parent ?? kit.root).add(mesh);
      return mesh;
    }
    function beam(a,b,width,depth,tint) {
      const dx=b[0]-a[0], dy=b[1]-a[1], dz=b[2]-a[2];
      box((a[0]+b[0])*.5,(a[1]+b[1])*.5,(a[2]+b[2])*.5,
        Math.hypot(dx,dy,dz),width,depth,tint,Math.atan2(dy,Math.hypot(dx,dz)),Math.atan2(-dz,dx));
    }
    return { box, mount, transforms, fixed };
  }
  return Object.assign(batch,{noise,shadow,ends,setback,material});
}

const cargoPaint = [0xba3824,0x167591,0xffae34,0x287e69,0x204882,0xeb602e,0xdcd6b4,0x842e34];
const start = -15, run = 40;
const white = new THREE.Color(3.4,3.1,2.2);
const teal = new THREE.Color(.2,2.2,2.7);

function container(box,x,w,color) {
  box(x,1.32,0,w,1.46,1.9,color,0,0,0,surface.cargo);
  if (w < .42) return;
  const shade = new THREE.Color(color).multiplyScalar(.49);
  for (const side of [-1,1]) {
    box(x,2.07,side*.92,w,.095,.09,shade);
    const edge = x+side*(w/2-.063);
    box(edge,1.34,.96,.124,1.47,.06,shade);
    box(edge,2.07,0,.124,.093,1.87,shade);
    box(edge,2.13,.88,.096,.04,.1,0xe4c994);
  }
}

export function berth(kit,batch,item,i,z) {
  const row = new THREE.Group();
  row.name = item.label;
  row.position.z = z;
  kit.root.add(row);
  kit.pick(row,item);
  const chosen = item.id === kit.selected;
  const missing = item.state === 'unavailable' || item.value == null;
  const length = missing ? 0 : run*(item.value/kit.exhibit.max);
  const { box,mount,transforms,fixed } = batch();
  box(0,.16,0,72,.82,3.08,0x182637);
  box(0,.52,0,72,.13,2.96,0x526066,0,0,0,surface.pier+i);
  for(const side of [-1,1]) {
    box(0,.46,side*1.55,72,.15,.13,chosen ? white : 0x94502b);
    if(chosen) box(0,.612,side*1.421,72,.044,.091,white);
    fixed('rail'+side,()=>{
      box(0,.12,side*1.55,72,.18,.14,0x101820);
      for(let j=-35;j<=35;j+=5) {
        box(j,.23,side*1.54,.68,.78,.26,0x11212a);
        box(j,.72,side*1.31,.26,.24,.24,0x24313a);
        box(j,.86,side*1.31,.37,.08,.33,0xf4b543);
        box(j,.928,side*1.31,.178,.068,.158,new THREE.Color(2.8,1.27,.26));
      }
      if(side>0) for(let j=0;j<=20;j++) box(start+2*j,.65,1.08,.079,.04,j%5===0?.46:.2,0xefebbc);
    });
  }
  const cargoStart = transforms.length;
  const count = Math.ceil(length/3.6);
  for(let j=0;j<count;j++) {
    const w = length/count;
    const color = j%3===0 ? kit.color(item,i) : cargoPaint[(j*5+i*3)%cargoPaint.length];
    container(box,start+w*(j+.5),w,color);
  }
  const end = start+length;
  if(length>.42) {
    for(const s of [-1,1]) {
      box(end-.023,1.32,s*.45,.051,1.37,.85,0x374650);
      for(const offset of [-.26,.26]) box(end-.012,1.32,s*.45+offset,.046,1.42,.06,0xdfdac7);
    }
  }
  const markerStart = transforms.length;
  const beacon = chosen ? white : teal;
  if (length>0) {
    box(end,2.19,0,chosen ? .23 : .145,.12,2.64,beacon);
    for(const side of [-1,1]) box(end,1.38,1.2*side,.15,1.59,.15,beacon);
    if(length<.65) {
      for(const side of [-1,1]) box(end+.55,2.18,side*.32,.15,.1,1.3,beacon,0,-side*1.05);
    }
  } else if(missing) {
    for(const side of [-1,1]) box(end,.77,0,2.42,.16,.28,0xff8856,0,side*.79);
  } else {
    for(let j=0;j<12;j++) {
      const a = j*Math.PI/6;
      box(end+.84*Math.sin(a),.77,.84*Math.cos(a),.47,.16,.2,beacon,0,a);
    }
  }
  const mesh = mount('Mooring berth',row);
  const [model,cost] = berthSigns(kit.label,item,chosen);
  model.position.set(-25.7,1.78,0);
  cost.position.set(end+6.03,1.78,0);
  row.add(model,cost);
  kit.prepareView(eye=>{
    const tilt = Math.atan2(eye.y-model.position.y,Math.abs(eye.z-z));
    const size = Math.min(1,.9*batch.lane*Math.sin(tilt)/signHeight);
    model.position.x = -25.7+signWidth*(1-size)/2;
    for(const sign of [model,cost]) {
      sign.scale.setScalar(size);
      sign.rotation.set(-tilt,eye.z<z ? Math.PI : 0,0,'YXZ');
    }
  });
  const live = mesh.instanceMatrix.array;
  kit.animate(t=>{
    const fraction = THREE.MathUtils.smootherstep(t,.024*i,.78+.024*i);
    for(let j=cargoStart;j<transforms.length;j+=16) {
      if(j<markerStart) {
        live[j] = transforms[j]*fraction;
        live[j+12] = start+(transforms[j+12]-start)*fraction;
      } else live[j+12] = transforms[j+12]-length*(1-fraction);
    }
    mesh.instanceMatrix.needsUpdate = true;
    batch.ends[i] = start+length*fraction;
    cost.position.x = start+length*fraction+6.03;
  });
}
