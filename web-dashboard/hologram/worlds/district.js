import { prepareLayout } from './scene-view.js';
import { wardStart, wardFalloff } from './city-depth.js';
import { scenicDepth } from './scenic-depth.js';
import * as THREE from 'three';
import { scenerySet } from './scenery.js';
import { districtMaterial, spillMaterial } from './district-optics.js';
import { artwork } from './artwork.js';
import { markChanged } from './changed-range.js';
import { layers } from './crossing.js';

function batch() {
  const positions = [], panels = [], finishes = [], indices = [], sites = [];
  let anchor;
  function polygon(points, uvs, finish) {
    const start = positions.length / 3;
    for (let i = 0; i < points.length; i++) {
      positions.push(...points[i]);
      sites.push(anchor?.x ?? points[i][0],anchor?.z ?? points[i][2]);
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
    geometry.setAttribute('lotSite',new THREE.Float32BufferAttribute(sites,2));
    geometry.setIndex(indices);
    return geometry;
  }
  return { polygon, build, anchor(x,z) { anchor={x,z}; }, get count() { return indices.length; } };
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
      markChanged(geometry.index,0,count);
    },
    boxes(lots,key) {
      const corner = new THREE.Vector3();
      return lots.map(lot => {
        const box = new THREE.Box3();
        for (let i=lot[key][0]; i<lot[key][2]; i++) box.expandByPoint(corner.fromBufferAttribute(attributes.position,original[i]));
        return {box,lot};
      });
    },
  };
}

const quad = [[-1,-1],[1,-1],[1,1],[-1,1]];

function construct(solid,lights,random,x,z,w,d,radius,landmark) {
  const {finish,plan,shopfront,streetDetail,crown,cistern,parapet,conservatory,hotelSign}=artwork.blocks;
  const {office,trim,louver,cornice,beacon,roof,copper,gilt,grove,zinc}=finish;
  const seed = random()*91;
  const style = Math.floor(random()*5);
  const detailed = radius < 68;
  const bayWidth=[1.41,1.28,1.16,1.84,2.17][style];
  const floorHeight=[1.33,1.42,1.47,1.28,1.97][style];
  const garden = detailed && ((style===3 && seed%4>1) || (style===2 && seed%3<1));
  const hotel = style===1 && detailed;
  const cut = landmark ? 1.26 : hotel ? -w*.37 : style===1 ? 1.34 : garden ? .71 : 0;
  function volume(cx,cz,y,width,depth,h,corner,kind,inset=0,pitch=0,cap=roof) {
    const base = plan(cx,cz,width,depth,corner);
    const uv = base.map(([u,v]) => [(u-cx)/width,(v-cz)/depth]);
    const top = base.map(([u,v],i) => [u+(cx-u)*inset,y+h+pitch*uv[i][0],v+(cz-v)*inset]);
    for (let i = 0; i < base.length; i++) {
      const j = (i+1)%base.length;
      const [a,b] = base[i], [c,e] = base[j];
      const length = Math.hypot(c-a,e-b);
      const bays = Math.max(1,Math.round(length/bayWidth));
      const rows = kind === office ? Math.max(1,Math.round(h/floorHeight)) : 1;
      solid.polygon([[a,y,b],[c,y,e],top[j],top[i]],[[0,0],[bays,0],[bays,rows],[0,rows]],
        [kind,style,kind === beacon || kind === copper ? seed : seed+i*.23,rows]);
    }
    if (cap!==null) {
      const material=kind===beacon || kind===grove ? kind : cap;
      solid.polygon(top,uv,[material,style,seed,kind]);
    }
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
  let height = Math.min(23.6,4.6 + (1.7+ridge)*high + (7.1 + 6.3*high)*peak + random()*2.2);
  if (detailed && !landmark) height*=[1.16,1.23,.93,.82,.86][style];
  if (style===0 && detailed) height+=2*Math.sin(seed);
  if (Math.abs(x)<11) height=Math.min(height,10.8);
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
  const plant = .47+random()*(style === 2 ? 2.5 : 1.04);
  const mast = peak > .45 && random() < .46 ? 1.35+random()*2.5 : 0;
  let anchor=height, px=x;
  function tier(h,scale,kind,inset=0,corner=0) {
    volume(cx,cz,anchor,width*scale,depth*scale,h,corner,kind,inset);
    anchor+=h;
  }
  if (landmark) {
    volume(x,z,bottom,width,depth,height-bottom,cut,office);
    tier(.29,1.04,cornice,0,1.35);
    tier(1.54,.83,office,0,1.06);
    tier(.23,.86,gilt,0,1.09);
    tier(1.62,.68,copper,.48,.91);
    tier(1.3,.31,gilt,.21,.41);
    tier(1.67,.21,gilt,.96,.32);
    for (const s of [-1,1]) {
      for (const u of [-1,1]) {
        volume(x+s*(width*.5-.74),z+u*(depth*.5-.74),bottom,.54,.54,height-bottom+.88,.09,gilt,.49);
      }
    }
  } else if (style===0) {
    const slope=.5+.5*Math.sin(seed*19.45);
    const lean=sign*Math.min(.046+slope*.42,.47*(height-bottom)/width);
    const shoulder=bottom+(.59+.14*Math.sin(seed))*(height-bottom);
    const bevel=detailed && seed%4>2 ? 1.23 : 0;
    volume(x,z,bottom,width,depth,shoulder-bottom,bevel,office,0,0,null);
    volume(x,z,shoulder,width,depth,height-shoulder,bevel,zinc,.035+.41*slope,lean*width,roof);
    if (detailed) {
      for (const s of [-1,1]) {
        volume(x+s*width*.49,z-sign*depth*.17,bottom,.43,depth*.38,shoulder-bottom+.34,0,louver);
      }
    }
  } else if (garden) {
    const terrace=bottom+(height-bottom)*.52;
    volume(x,z,bottom,width,depth,terrace-bottom,cut,office);
    cz-=depth*.135;
    depth*=.67;
    volume(cx,cz,terrace,width*.96,depth,height-terrace,cut,office);
    parapet(solid,lot,cx,cz,height,width*.96,depth,cut);
    conservatory(solid,lot,x,cz,height,width*.79,depth*.61,1.62);
    for (let i=-2;i<=2;i++) {
      const tx=x+width*i*.164, tz=z+depth*.51;
      volume(tx,tz,terrace,width*.16,.69,.32,0,finish.planter);
      volume(tx,tz,terrace+.32,width*.167,.85,.76+.35*Math.sin(seed+4*i),.18,grove,.48);
    }
  } else if (hotel) {
    volume(x,z,bottom,width,depth,height-bottom,cut,office);
    const mansard=seed%3<1.8;
    if (mansard) hotelSign(solid,lot,width,depth,cut,bottom,height);
    tier(.26,1.036,cornice,0,cut);
    cz-=depth*.087;
    depth*=.81;
    tier(.77+plant*.55,.89,office,0,cut);
    if (mansard) {
      tier(.79+1.09*peak,.93,copper,.23+.47*peak,cut);
      cz+=depth*.13;
      tier(.91,.43,gilt,.16,.6);
      tier(1.51,.37,copper,.93,.55);
    } else {
      tier(.18,.92,trim,0,cut);
      tier(1.72,.61,office,.16,cut);
      tier(.35,.55,gilt,0,cut);
    }
  } else if (style===4) {
    width=w*.94;
    depth*=1.26;
    volume(x,z,bottom,width,depth,height-bottom,0,office);
    if (detailed && seed%3<1.5) {
      tier(.18,1.016,trim);
      px=x+sign*width*.289;
      volume(px,z,anchor,1.27,1.27,.4,0,louver);
      cistern(solid,px,z,anchor,style,seed);
      conservatory(solid,lot,x-sign*width*.14,z,anchor,width*.47,depth*.66,1.13);
      anchor+=2.45;
    } else if (!detailed && seed%3<1.5) {
      tier(plant+1,.97,copper,.39);
      tier(.54,.43,louver);
    } else {
      const steep=.41+.69*Math.pow(Math.sin(seed*3.47),2);
      const folded=seed%5>3.23;
      for (const s of [-1,1]) {
        const pitch=folded ? -s : sign;
        volume(x+s*width*.25,z,height,width*.49,depth*.96,steep+.09,0,copper,folded ? .015 : .099,pitch*steep*2);
      }
      px=x+width*.25;
      anchor+=steep+.09;
      if (detailed) {
        for (const s of [-1,1]) volume(x-s*width*.25,z-depth*.34,anchor-.39,.66,.66,plant+1.65,0,louver,.23);
      }
    }
  } else if (style===3) {
    const rise=(height-bottom)/3;
    for (let level=0;level<3;level++) {
      const y=bottom+level*rise;
      const center=z-depth*.113*level, span=depth*(1-.24*level);
      volume(x,center,y,width,span,rise,0,office,0,0,detailed ? null : roof);
      if (detailed) volume(x,center,y+rise-.18,width+.21,span+.23,.18,0,cornice);
    }
    cz-=depth*.226;
    depth*=.5;
    tier(plant,.79,copper,.24);
  } else {
    const shoulder=bottom+(height-bottom)*(.48+.17*Math.sin(seed));
    volume(x,z,bottom,width,depth,shoulder-bottom,cut,office);
    if (detailed) {
      const floors=Math.round((shoulder-bottom)/floorHeight);
      for (let floor=1;floor<=floors;floor++) {
        volume(x,z,bottom+(shoulder-bottom)*floor/floors-.084,width+.32,depth+.32,.113,0,trim);
      }
    }
    cx+=sign*width*.153;
    cz-=depth*.113;
    width*=.62;
    depth*=.73;
    volume(cx,cz,shoulder,width,depth,height-shoulder,cut,office,.08);
    if (detailed) {
      tier(.18,.98,cornice,0,cut);
      volume(x-sign*w*.34,z,bottom,w*.17,d*.45,height-bottom-.68,0,louver);
    }
    tier(plant,.71,style===1 ? copper : gilt,.47);
    px=cx;
  }
  if (mast && !garden && !hotel && !landmark && style!==0) {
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
      if (Math.abs(x)>64 && j === 1) z -= x < -60 && x > -86 ? .65 : 5.3;
      if (Math.abs(z)>64 && center === 18) x += 4.7;
      const radius = Math.hypot(x,z);
      if (radius < 39 || radius > 106) continue;
      let w = 7.1+random()*2.7, d = 7.2+random()*2.58;
      const landmark=i===2 && j===0;
      if (Math.abs(j)>1) {
        const line=n=>1.63*Math.sin(n*2.36+j*1.14);
        const left=line(i), right=line(i+1);
        w=Math.max(6.54,w+right-left);
        x+=(left+right)*.5+2.43*Math.sin(j*1.61);
        if (i===2) x=Math.max(x,35.18+w/2);
        if (i===1 && (j===2 || j===3)) {
          x+=2.55;
          w-=1.42;
        }
        if (j===3 && Math.abs(x)<9) {
          z+=2.31;
          d-=1.56;
        }
        z+=1.46*Math.sin(i*1.67+j*.6);
      } else if (j===-1 && Math.abs(x)>39) {
        x+=Math.sign(x)*1.26;
        z-=1.52;
      } else if (i===3 && j===0) {
        x+=1.04;
        z+=3.2;
        d+=2.13;
      } else if (i===-5 && j===0) {
        x-=1.3;
        w+=2.5;
      }
      solid.anchor(x,z);
      lights.anchor(x,z);
      const start = solid.count, glow = lights.count;
      const regular = construct(solid,lights,random,x,z,w,d,radius,landmark);
      lots.push(x,z,w,d,start,regular,solid.count,glow,lights.count);
    }
  }
  const walls=solid.build();
  return [walls,lights.build(),new Uint8Array(new Float64Array(lots).buffer),...artwork.night.cityFaces(walls,lots)];
}

export function district(kit) {
  const get = scenerySet('district',blocks);
  const data = new Float64Array(new Uint8Array(get(2)).buffer);
  const lots = [];
  for (let i=0; i<data.length; i+=9) {
    const [x,z,w,d,start,regular,end,glow,limit] = data.subarray(i,i+9);
    lots.push({x,z,w,d,bin:i/9*artwork.night.cityStride,walls:[start,regular,end],spill:[glow,limit,limit]});
  }
  const depth = scenicDepth(kit);
  const walls = mesh(get(0),'Distant neighborhood',districtMaterial(kit.phase.time,kit.textures,depth));
  const spill = mesh(get(1),'Arcade light pools',spillMaterial(kit.phase.time,kit.textures,depth));
  spill.object.renderOrder = layers.held;
  kit.root.add(walls.object,spill.object);
  walls.object.userData.blocks = () => walls.boxes(lots,'walls');
  const ordered=get(3),cuts=get(4);
  const original=walls.object.onBeforeRender;
  const focus = new THREE.Vector3(), lastEye=new THREE.Vector3(), local=new THREE.Vector3();
  const lastLift=new THREE.Vector4(), lastPlane=new THREE.Vector4();
  let lastTurn, lastOverhead;
  function view(eye) {
    const root = kit.root;
    focus.set(0,root.position.y,26).sub(root.position).divideScalar(root.scale.x)
      .applyAxisAngle(THREE.Object3D.DEFAULT_UP,-root.rotation.y);
    const dx = eye.x-focus.x, dz = eye.z-focus.z;
    const length = Math.hypot(dx,dz) || 1;
    const u = dx/length, v = dz/length;
    const {config,closeup}=kit.phase;
    const table=!!(kit.phase.floorExtent && config?.tabletop && !(closeup>=.55));
    const along=Math.sin(root.rotation.y), across=Math.cos(root.rotation.y);
    const q=wardFalloff*(wardStart-eye.x*along+eye.z*across);
    const overhead=eye.y>34*(1+q);
    const fixed=table && !closeup && q>1;
    const lift=depth.scenicLift.value, plane=depth.scenicPlane.value;
    const still=lastLift.equals(lift) && lastPlane.equals(plane);
    if(fixed && still && lastOverhead===overhead && lastTurn===root.rotation.y && eye.distanceToSquared(lastEye)<9) return;
    lastLift.copy(lift);
    lastPlane.copy(plane);
    lastEye.copy(eye);
    lastTurn=fixed ? root.rotation.y : undefined;
    let changed = table && lastOverhead!==overhead, spillChanged = false;
    lastOverhead=overhead;
    const lead=table ? 152*(1-THREE.MathUtils.smoothstep(closeup||0,0,.55)) : 0;
    for (const lot of lots) {
      const x = lot.x-focus.x, z = lot.z-focus.z;
      const side = Math.abs(x*v-z*u);
      const front = x*u+z*v + Math.abs(u)*(lot.w/2+.4) + Math.abs(v)*(lot.d/2+.4);
      const visible = front < lead+Math.max(0,side-33)*.64;
      const inspect = visible && kit.phase.closeup>.34 && lot.walls[1]!==lot.walls[2];
      let heading=null;
      if (table) {
        const grow=1+wardFalloff*Math.max(0,lot.x*along-lot.z*across-wardStart);
        const cx=wardStart*along, cz=-wardStart*across;
        const reach=Math.max(0,plane.x*(cx+(lot.x-cx)/grow)+plane.z*(cz+(lot.z-cz)/grow)+plane.w);
        const lean=1+lift.w*reach;
        local.set(eye.x*lean-lift.x*reach,0,eye.z*lean-lift.z*reach);
        local.x=cx+(local.x-cx)*grow;
        local.z=cz+(local.z-cz)*grow;
        heading=artwork.night.cityBlock(lot.x,lot.z,local,grow*lean);
      }
      if (visible !== lot.visible || (inspect !== lot.inspect && lot.spill[1] !== lot.spill[2])) spillChanged = true;
      if (spillChanged || inspect !== lot.inspect || heading !== lot.heading) changed = true;
      lot.heading=heading;
      lot.inspect = inspect;
      lot.visible = visible;
    }
    if (changed) {
      if (table) artwork.night.drawCity(lots,walls.object,ordered,cuts,overhead);
      else {
        walls.object.onBeforeRender=original;
        walls.show(lots,'walls');
      }
      if (spillChanged) spill.show(lots,'spill');
    }
  }
  prepareLayout(kit,view);
  kit.animate(t => {
    walls.object.scale.y = spill.object.scale.y = .8+.2*THREE.MathUtils.smoothstep(t,0,.65);
  });
  return {walls:walls.object.geometry,pools:spill.object.geometry};
}
