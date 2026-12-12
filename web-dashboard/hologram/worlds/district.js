import * as THREE from 'three';
import { scenerySet } from './scenery.js';
import { districtMaterial, spillMaterial } from './district-optics.js';
import { finish, plan, shopfront, streetDetail, crown, cistern, parapet } from './district-architecture.js';

const {office,trim,louver,cornice,beacon,roof,copper} = finish;

function batch() {
  const positions = [], panels = [], finishes = [], indices = [];
  function polygon(points, uvs, finish) {
    const start = positions.length / 3;
    for (let i = 0; i < points.length; i++) {
      positions.push(...points[i]);
      panels.push(...(uvs?.[i] ?? [0,0]));
      finishes.push(...finish);
      if (i > 1) indices.push(start,start+i-1,start+i);
    }
  }
  function build() {
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
    geometry.setAttribute('uv',new THREE.Float32BufferAttribute(panels,2));
    geometry.setAttribute('finish',new THREE.Float32BufferAttribute(finishes,4));
    geometry.setIndex(indices);
    return geometry;
  }
  return { polygon, build, get count() { return indices.length; } };
}

function mesh({attributes,index,boundingBox,boundingSphere},name,material) {
  const geometry = Object.assign(new THREE.BufferGeometry(),{attributes,boundingBox,boundingSphere});
  geometry.setIndex(index.clone().setUsage(THREE.DynamicDrawUsage));
  const original = index.array;
  const object = new THREE.Mesh(geometry,material);
  object.name = name;
  object.userData.light = true;
  object.raycast = () => {};
  return {
    object,
    show(lots,key) {
      let count = lots[0][key][0];
      for (const lot of lots) {
        if (!lot.visible) continue;
        const [start,regular,near] = lot[key];
        const end = lot.inspect ? near : regular;
        geometry.index.array.set(original.subarray(start,end),count);
        count += end-start;
      }
      geometry.setDrawRange(0,count);
      geometry.index.clearUpdateRanges();
      geometry.index.addUpdateRange(0,count);
      geometry.index.needsUpdate = true;
    },
  };
}

const quad = [[-1,-1],[1,-1],[1,1],[-1,1]];

function construct(solid,lights,random,x,z,w,d,radius,landmark) {
  const seed = random()*91;
  const style = Math.floor(random()*5);
  const detailed = radius < 68;
  const cut = landmark ? 1.26 : style === 1 ? 1.34 : style === 3 ? .52 : 0;
  function volume(cx,cz,y,width,depth,h,corner,kind,inset=0,pitch=0) {
    const base = plan(cx,cz,width,depth,corner);
    const uv = base.map(([u,v]) => [(u-cx)/width,(v-cz)/depth]);
    const top = base.map(([u,v],i) => [u+(cx-u)*inset,y+h+pitch*uv[i][0],v+(cz-v)*inset]);
    for (let i = 0; i < base.length; i++) {
      const j = (i+1)%base.length;
      const [a,b] = base[i], [c,e] = base[j];
      const length = Math.hypot(c-a,e-b);
      const bays = Math.max(1,Math.round(length/(.94+.13*style)));
      const rows = kind === office ? Math.max(1,Math.round(h/(1.14+.085*style))) : 1;
      solid.polygon([[a,y,b],[c,y,e],top[j],top[i]],[[0,0],[bays,0],[bays,rows],[0,rows]],
        [kind,style,kind === beacon || kind === copper ? seed : seed+i*.23,rows]);
    }
    solid.polygon(top,uv,[kind===beacon ? beacon : roof,style,seed,1]);
    if (y > 0 && (kind === cornice || kind === trim)) {
      solid.polygon(base.reverse().map(([u,v]) => [u,y,v]),null,[trim,style,seed,1]);
    }
  }
  function glow(a,h,b,kind,size) {
    const p = [a,h,b];
    lights.polygon([p,p,p,p],quad,[kind,size,seed,radius]);
  }
  const high = THREE.MathUtils.smoothstep(radius,36,101);
  const peak = Math.pow(random(),2.5);
  const ridge = (1-Math.cos(x*.089))*(4+3.4*Math.sin(seed*1.8));
  const height = Math.min(23.6,4.6 + (1.7+ridge)*high + (7.1 + 6.3*high)*peak + random()*2.2);
  const base = detailed ? 2.45+random()*.53 : 0;
  const sign = random() < .5 ? -1 : 1;
  const corner = landmark ? 1.23 : .905+.088*style;
  const lot = {x,z,w,d,base,style,seed,corner,landmark};
  if (detailed) {
    const tenants = shopfront(solid,glow,lot);
    volume(x,z,base,w+.76,d+.76,.24,corner+.235,cornice);
    const pad = quad.map(([u,v]) => [x+u*(w/2+2.5),.036,z-v*(d/2+2.5)]);
    lights.polygon(pad,quad,[0,w/2,d/2,tenants]);
  }
  const bottom = detailed ? base+.24 : 0;
  let width = w*(style === 2 ? .67 : .81+random()*.14);
  let depth = d*(style === 4 ? .63 : .78+random()*.18);
  let cx = x, cz = z;
  if (landmark) {
    width = w*.91;
    depth = d*.92;
  }
  const step = height > 8 && (style === 0 || style === 3 || style === 4 || (!detailed && style===2));
  const shoulder = step ? bottom+(.64+.18*Math.sin(seed))*(height-bottom) : height;
  volume(x,z,bottom,width,depth,shoulder-bottom,cut,office);
  if (detailed && style === 2 && !landmark) {
    const floors = Math.round((height-bottom)/1.31);
    for (let level=2; level<floors; level+=2) {
      volume(x,z,bottom+(height-bottom)*level/floors-.056,width+.36,depth+.36,.112,0,trim);
    }
  }
  if (detailed && (style === 0 || style === 4)) {
    for (const side of [-1,1]) {
      volume(x+side*width*.5,z-sign*depth*.25,bottom,.46,depth*.24,shoulder-bottom+.34,0,louver);
    }
  }
  if (step) {
    const dx = style === 4 ? .43 : .2, dz = style === 3 ? .34 : .12;
    cx += width*dx*sign*.43;
    cz -= depth*dz*sign*.42;
    width *= 1-dx;
    depth *= 1-dz;
    const batter=style===0 ? .23 : 0;
    volume(cx,cz,shoulder,width,depth,height-shoulder,cut,office,batter);
    width*=1-batter;
    depth*=1-batter;
  }
  const cap = detailed || peak > .52;
  if (cap) volume(cx,cz,height,width+.18,depth+.18,.22,cut,style%2 ? cornice : trim);
  const deck = height+(cap ? .22 : 0);
  const plant = .47+random()*(style === 2 ? 2.5 : 1.04);
  const px = cx+sign*width*.096;
  if (detailed && style!==3 && !landmark) parapet(solid,lot,cx,cz,deck,width,depth,cut);
  let anchor=deck+plant;
  if (landmark) {
    anchor=deck+4.15;
    volume(cx,cz,deck,width*.84,depth*.84,.43,1.1,cornice);
    volume(cx,cz,deck+.43,width*.73,depth*.73,1.12,.93,office);
    volume(cx,cz,deck+1.55,width*.78,depth*.78,.23,.96,cornice);
    volume(cx,cz,deck+1.78,width*.68,depth*.68,1.26,.84,copper,.43);
    volume(cx,cz,deck+3.04,1.45,1.45,.94,.33,louver);
    volume(cx,cz,deck+3.98,1.56,1.56,.17,.34,cornice);
  } else if (style === 3) {
    anchor+=1.06;
    volume(cx,cz,deck,width-.13,depth-.13,plant+.72,cut,copper,.23+.13*Math.sin(seed));
    volume(px,cz,deck+plant+.72,width*.42,depth*.27,.34,0,louver);
  } else if (style === 4 && detailed) {
    anchor=deck+2.42;
    volume(px,cz,deck,1.27,1.27,.4,0,louver);
    cistern(solid,px,cz,deck,style,seed);
    volume(cx-sign*width*.31,cz,deck,width*.17,depth*.45,.59,0,louver);
  } else if (!detailed && style!==1 && peak<.45 && seed%3<1.32) {
    volume(cx,cz,deck,width*.96,depth*.96,plant+1.72,0,louver,.14,sign*(3.4-style*.42));
  } else {
    const pavilion=style===1 || (style===0 && peak>.52);
    const footprint=width*.57;
    volume(px,cz,deck,footprint,depth*.49,plant,pavilion ? .52 : 0,pavilion ? office : louver,pavilion ? .19 : 0);
    if (pavilion) {
      volume(px,cz,anchor,footprint*.88,depth*.434,.86,.41,copper,.73);
      anchor+=.86;
    }
    if (detailed) volume(cx-sign*width*.32,cz+depth*.08,deck,width*.14,depth*.39,.36,0,louver);
  }
  if (peak > .45 && random() < .46) {
    const mast = 1.35+random()*2.5;
    volume(px,cz,anchor,.097,.097,mast,0,trim);
    volume(px,cz,anchor+mast,.15,.15,.17,0,beacon);
    glow(px,anchor+mast+.08,cz,2,1.38);
  }
  const regular = solid.count;
  if (Math.hypot(x-28,z-11)<32) {
    streetDetail(solid,lot);
    if (landmark) crown(solid,lot,width,depth,bottom,height,cut);
  }
  return regular;
}

function blocks() {
  const solid = batch(), lights = batch();
  for (const side of [-1,1]) {
    for (const [x,z] of [[10,21],[12,27],[17,31],[24,32]]) {
      const pool=quad.map(([u,v])=>[side*x+u*4,.025,z-v*4]);
      lights.polygon(pool,quad,[-1,side*x,z,0]);
    }
  }
  let state = 1747;
  const random = () => (state = Math.imul(state,1664525)+1013904223>>>0)/4294967296;
  const lots = [];
  for (let i=-9; i<=7; i++) {
    const center = 6+i*12+(i>=2 ? 12 : 0);
    for (let j=-8; j<=7; j++) {
      let x = center+random()*1.2-.6;
      let z = j*12+(j>0 ? 14 : -1.7)+random()*1.2-.6;
      if (Math.abs(x)>64 && j === 0) z += 3.9;
      if (Math.abs(x)>64 && j === 1) z -= 5.3;
      if (Math.abs(z)>64 && center === 18) x += 4.7;
      const radius = Math.hypot(x,z);
      if (radius < 39 || radius > 106) continue;
      const w = 7.1+random()*2.7, d = 7.2+random()*2.58;
      const start = solid.count, glow = lights.count;
      const regular = construct(solid,lights,random,x,z,w,d,radius,i===2 && j===0);
      lots.push(x,z,w,d,start,regular,solid.count,glow,lights.count);
    }
  }
  return [solid.build(),lights.build(),new Uint8Array(new Float64Array(lots).buffer)];
}

export function district(kit) {
  const get = scenerySet('district',blocks);
  const data = new Float64Array(new Uint8Array(get(2)).buffer);
  const lots = [];
  for (let i=0; i<data.length; i+=9) {
    const [x,z,w,d,start,regular,end,glow,limit] = data.subarray(i,i+9);
    lots.push({x,z,w,d,walls:[start,regular,end],spill:[glow,limit,limit]});
  }
  const walls = mesh(get(0),'Distant neighborhood',districtMaterial(kit.phase.time,kit.textures));
  const spill = mesh(get(1),'Arcade light pools',spillMaterial(kit.phase.time,kit.textures));
  kit.root.add(walls.object,spill.object);
  const focus = new THREE.Vector3();
  function view(eye) {
    const root = kit.root;
    focus.set(0,root.position.y,26).sub(root.position).divideScalar(root.scale.x)
      .applyAxisAngle(THREE.Object3D.DEFAULT_UP,-root.rotation.y);
    const dx = eye.x-focus.x, dz = eye.z-focus.z;
    const length = Math.hypot(dx,dz) || 1;
    const u = dx/length, v = dz/length;
    let changed = false;
    for (const lot of lots) {
      const x = lot.x-focus.x, z = lot.z-focus.z;
      const side = Math.abs(x*v-z*u);
      const front = x*u+z*v + Math.abs(u)*(lot.w/2+.4) + Math.abs(v)*(lot.d/2+.4);
      const visible = front < Math.max(0,side-33)*.64;
      const inspect = visible && kit.phase.closeup>.34 && lot.walls[1]!==lot.walls[2];
      if (visible !== lot.visible || inspect !== lot.inspect) changed = true;
      lot.inspect = inspect;
      lot.visible = visible;
    }
    if (changed) {
      walls.show(lots,'walls');
      spill.show(lots,'spill');
    }
  }
  kit.prepareView(view);
  kit.animate(t => {
    walls.object.scale.y = spill.object.scale.y = .8+.2*THREE.MathUtils.smoothstep(t,0,.65);
  });
}
