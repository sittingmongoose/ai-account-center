import * as THREE from 'three';
import { imprint, scenerySet } from './scenery.js';
import { portLight, shadows, surface } from './port-light.js';

const signHeight = 2.59, signWidth = 19.1, costWidth = 9.42;

export function berthSigns(label,item,chosen) {
  const model = label(item.label,signWidth,signHeight,{align:'right',background:chosen?'#164659':'#0d202c',weight:680});
  const cost = label(item.text,costWidth,signHeight,{background:chosen?'#f8eac8':'#0d202c',color:chosen?'#10242e':'#fff5d9',weight:740});
  return [model,cost];
}

function berthPlate(width) {
  const plate=new THREE.PlaneGeometry(width,signHeight,1,3);
  plate.setIndex([0,2,1,2,3,1,4,6,5,6,7,5]);
  const {uv}=plate.attributes;
  uv.array.set([0,1,1,1,0,0,1,0,1,0,0,0,1,1,0,1]);
  return plate;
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
  const hoists = [new THREE.Vector4(),new THREE.Vector4()];
  const hoist = {value:0};
  const seat = new THREE.Vector3();
  const plates=[berthPlate(signWidth),berthPlate(costWidth)];
  let opening=0,side;
  function letter(front) {
    if(front===side) return;
    side=front;
    for (const plate of plates) {
      const {position}=plate.attributes;
      for(let i=2;i<6;i++) position.setY(i,signHeight*(.5-front));
      position.needsUpdate=true;
      plate.setDrawRange(front===0 ? 6 : 0,front===0 || front===1 ? 6 : 12);
    }
  }
  letter(1);
  kit.animate?.(t=>{opening=THREE.MathUtils.smootherstep(t,0,.68);});
  kit.prepareView(eye=>{
    const tabletop=kit.phase.folded && kit.phase.config?.tabletop;
    const reference=tabletop && kit.phase.config.seat;
    if(reference) kit.root.worldToLocal(seat.copy(reference));
    else seat.copy(eye);
    const across=seat.z/Math.max(1,Math.hypot(seat.x,seat.z));
    const front=THREE.MathUtils.smoothstep(across,-.18,.018);
    const rear=THREE.MathUtils.smoothstep(-across,-.18,.018);
    batch.faces=front+rear;
    letter(front/batch.faces);
    hoist.value=tabletop ? 16.9*opening*(1-THREE.MathUtils.smoothstep(kit.phase.closeup||0,0,.8)) : 0;
  });
  const material = portLight(kit,shadow.texture,noise,ends,setback,hoists);
  function batch(shape,base) {
    const transforms = base?.transforms.slice() ?? [];
    const colors = base?.colors.slice() ?? [];
    const sections = base?.sections.slice() ?? [];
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
      arrays.forEach((a,i)=>{
        const bytes = get(i);
        const values = bytes.byteOffset%8 ? new Float64Array(bytes.slice().buffer)
          : new Float64Array(bytes.buffer,bytes.byteOffset,bytes.byteLength/8);
        const offset = a.length;
        a.length += values.length;
        for(let j=0;j<values.length;j++) a[offset+j]=values[j];
      });
    }
    function mount(name, parent, visibleFaces = 4) {
      if(visibleFaces===3) for(let i=2;i<sections.length;i+=3) sections[i]=-2;
      const attribute = (a,size)=>new THREE.InstancedBufferAttribute(new Float32Array(a),size);
      const mesh = new THREE.InstancedMesh(new THREE.BoxGeometry(),material,0);
      mesh.name = name;
      mesh.geometry.setAttribute('section',attribute(sections,3));
      mesh.instanceMatrix = attribute(transforms,16);
      mesh.instanceColor = attribute(colors,3);
      mesh.count = mesh.instanceMatrix.count;
      mesh.userData.unlit = true;
      const geometry = mesh.geometry;
      const faces = geometry.index.array;
      const order = [0,2,4,5,1,3];
      geometry.setIndex(order.flatMap(side=>Array.from(faces.slice(side*6,side*6+6))));
      geometry.clearGroups();
      geometry.setDrawRange(0,visibleFaces*6);
      if (!parent) {
        mesh.userData.light = true;
        mesh.raycast = () => {};
      } else {
        mesh.raycast = (ray,hits)=>{
          const count = geometry.drawRange.count;
          geometry.setDrawRange(0,36);
          try { THREE.InstancedMesh.prototype.raycast.call(mesh,ray,hits); }
          finally { geometry.setDrawRange(0,count); }
        };
      }
      (parent ?? kit.root).add(mesh);
      return mesh;
    }
    function beam(a,b,width,depth,tint) {
      const dx=b[0]-a[0], dy=b[1]-a[1], dz=b[2]-a[2];
      box((a[0]+b[0])*.5,(a[1]+b[1])*.5,(a[2]+b[2])*.5,
        Math.hypot(dx,dy,dz),width,depth,tint,Math.atan2(dy,Math.hypot(dx,dz)),Math.atan2(-dz,dx));
    }
    return { box, mount, transforms, colors, sections, fixed };
  }
  return Object.assign(batch,{noise,shadow,ends,setback,material,hoist,hoists,hoistSlot:0,seat,plates});
}

const cargoPaint = [0xba3824,0x167591,0xffae34,0x287e69,0x204882,0xeb602e,0xdcd6b4,0x842e34];
const start = -15, run = 40;
const brass = new THREE.Color(0xffba51);
const rust = new THREE.Color(0x94502b);
const teal = new THREE.Color(0x34bac3);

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

export function pier(batch) {
  const {box,transforms,colors,sections,fixed} = batch();
  const rails = [];
  box(0,.16,0,72,.82,3.08,0x182637);
  const deck = sections.length;
  box(0,.52,0,72,.13,2.96,0x526066,0,0,0,surface.pier);
  const supports=transforms.length;
  for(const x of [-34.35,-12.5,12.5,34.35]) {
    box(x,-8.96,0,1.13,17.85,2.4,0x16334a);
    box(x,-1.09,0,1.66,1.9,2.64,0xcb6920);
    for(const side of [-1,1]) box(x,-8.97,1.21*side,.21,17.89,.11,0xe0a550);
  }
  for(const side of [-1,1]) {
    rails.unshift(transforms.length/16);
    box(0,.47,side*1.55,72,.224,.13,brass,0,0,0,surface.guard);
    box(0,.605,side*1.418,72,.064,.165,brass,0,0,0,surface.guard);
    fixed('rail'+side,()=>{
      box(0,.12,side*1.55,72,.18,.14,0x101820);
      for(let j=-35;j<=35;j+=5) {
        box(j,.23,side*1.54,.68,.78,.26,0x11212a);
        box(j,.72,side*1.31,.26,.24,.24,0x24313a);
        box(j,.86,side*1.31,.37,.08,.33,0xf4b543);
        box(j,.928,side*1.31,.178,.068,.158,new THREE.Color(1.44,.669,.16));
      }
      if(side>0) for(let j=0;j<=20;j++) box(start+2*j,.65,1.08,.079,.04,j%5===0?.46:.2,0xefebbc);
    });
  }
  return {transforms,colors,sections,rails,deck,supports};
}

export function berth(kit,batch,base,item,i,z) {
  const row = new THREE.Group();
  row.name = item.label;
  row.position.z = z;
  kit.root.add(row);
  kit.pick(row,item);
  let chosen = item.id === kit.selected;
  const missing = item.state === 'unavailable' || item.value == null;
  const length = missing ? 0 : run*(item.value/kit.exhibit.max);
  const {box,mount,transforms,colors,sections} = batch(null,base);
  sections[base.deck] += i;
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
  if (length>0) {
    box(end,2.19,0,.23,.12,2.64,brass,0,0,0,surface.guard);
    for(const side of [-1,1]) box(end,1.38,1.2*side,.15,1.59,.15,brass,0,0,0,surface.guard);
    if(length<.65) {
      for(const side of [-1,1]) box(end+.55,2.18,side*.32,.15,.1,1.3,brass,0,-side*1.05,0,surface.guard);
    }
  } else if(missing) {
    for(const side of [-1,1]) box(end,.77,0,2.42,.16,.28,0xff8856,0,side*.79);
  } else {
    for(let j=0;j<12;j++) {
      const a = j*Math.PI/6;
      box(end+.84*Math.sin(a),.77,.84*Math.cos(a),.47,.16,.2,brass,0,a,0,surface.guard);
    }
  }
  const mesh = mount('Mooring berth',row,3);
  mesh.computeBoundingSphere();
  const live = mesh.instanceMatrix.array;
  function telescope() {
    for(let k=base.supports;k<base.rails[1]*16;k+=16) {
      const scale=Math.min(1,(row.position.y+.23)/(transforms[k+5]*.5-transforms[k+13]));
      live[k+5]=transforms[k+5]*scale;
      live[k+13]=transforms[k+13]*scale;
    }
  }
  const signs = berthSigns(kit.label,item,chosen);
  const [model,cost] = signs;
  signs.forEach((sign,i)=>{
    const original=sign.geometry;
    kit.release(()=>original.dispose());
    sign.geometry=batch.plates[i];
  });
  model.position.set(-25.7,1.78,0);
  cost.position.set(end+6.03,1.78,0);
  row.add(model,cost);
  kit.prepareView(()=>{
    const eye = batch.seat;
    if(row.position.y!==batch.hoist.value) {
      row.position.y=batch.hoist.value;
      telescope();
      mesh.instanceMatrix.needsUpdate = true;
    }
    const tilt = Math.atan2(eye.y-row.position.y-model.position.y,eye.z-z);
    const room=.9*batch.lane*Math.sin(tilt)/signHeight;
    const size = Math.min(1,room);
    model.position.x = -25.7+signWidth*(1-size)/2;
    for(const sign of signs) {
      sign.scale.set(size,Math.min(batch.faces,room),size);
      sign.rotation.x=-tilt;
    }
  });
  let fraction, offset = 0;
  function reveal(next = 1) {
    fraction = next;
    for(let j=cargoStart;j<transforms.length;j+=16) {
      const k = j-offset;
      if(j<markerStart) {
        live[k] = transforms[j]*fraction;
        live[k+12] = start+(transforms[j+12]-start)*fraction;
      } else live[k+12] = transforms[j+12]-length*(1-fraction);
    }
    mesh.instanceMatrix.needsUpdate = true;
    batch.ends[i] = start+length*fraction;
    cost.position.x = start+length*fraction+6.03;
  }
  function fitRails(attribute,source) {
    const {array,itemSize} = attribute;
    if(chosen) array.set(source);
    else {
      for(const r of base.rails) array.copyWithin((r+1)*itemSize,(r+2)*itemSize);
      array.fill(0,mesh.count*itemSize);
    }
  }
  function paint() {
    offset = chosen ? 0 : base.rails.length*16;
    mesh.count = (transforms.length-offset)/16;
    if(!chosen) for(const r of base.rails) mesh.setColorAt(r,rust);
    const section = mesh.geometry.attributes.section;
    fitRails(mesh.instanceMatrix,transforms);
    telescope();
    fitRails(mesh.instanceColor,colors);
    fitRails(section,sections);
    if(!chosen) {
      if(!missing) for(let j=(markerStart-offset)/16;j<mesh.count;j++) mesh.setColorAt(j,teal);
      if(length>0) live[markerStart-offset] = .145;
    }
    mesh.instanceColor.needsUpdate = section.needsUpdate = true;
  }
  if(!chosen) paint();
  else telescope();
  let spare;
  kit.onSelection?.(id=>{
    const selected = id===item.id;
    if(selected===chosen) return;
    if(!spare) {
      spare = berthSigns(kit.label,item,selected);
      kit.release(()=>spare.forEach(sign=>kit.retire(sign)));
    }
    chosen = selected;
    signs.forEach((sign,j)=>{
      const other = spare[j];
      [sign.material.map,other.material.map] = [other.material.map,sign.material.map];
      [sign.userData,other.userData] = [other.userData,sign.userData];
    });
    paint();
    reveal(fraction);
  });
  kit.animate(t=>{
    const next = THREE.MathUtils.smootherstep(t,.024*i,.78+.024*i);
    if(next!==fraction) reveal(next);
  });
}
