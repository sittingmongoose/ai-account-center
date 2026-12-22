import * as THREE from 'three';
import { artwork } from './artwork.js';
import { optionalScenery } from './scenery.js';
import { footing } from './tower-footings.js';
import { nightSky } from './firmament.js';
import { structure, envelope, part } from './tower-structure.js';
import { entrance, garden, crown } from './tower-details.js';

const forms=4;
const widths=[11.22,11.72];

export function skylineSize(slot) {
  return {height:33.55,width:widths[slot===1?1:0],depth:9.94};
}

let glazing;
function towerGlass(kit,item,index,reading,storey) {
  const {baseY,roofY,levelY,limitY,value} = reading;
  const chosen = {value:Number(kit.selected===item.id)};
  kit.onSelection?.(id=>{ chosen.value = Number(id === item.id); });
  return new THREE.ShaderMaterial({
    side:THREE.DoubleSide,
    vertexShader:artwork.tower.vertex, fragmentShader:glazing ??= artwork.tower.fragment(nightSky,part),
    uniforms: {
      panorama: {value:kit.textures?.acquire('metropolitan') ?? null}, outlook: {value:.344}, design: {value:index%forms},
      baseY: {value:baseY}, roofY: {value:roofY}, limitY: {value:limitY}, levelY: {value:levelY ?? -1},
      over: {value:Number(value>100)}, storey: {value:storey}, seed: {value:index*.731+.28},
      time: kit.phase.time, reveal: {value:1}, chosen,
      finish: {value:['cinematic','sculpted','mechanical','holographic'].indexOf(kit.style)},
    },
  });
}

function posts(mesh,site,i,y,next) {
  const {variant,ring,section,garden,storey} = site;
  if (variant === 1 || variant === 2) {
    if (i!==0 && section(i)===section(i-1)) return;
    let last = i;
    while (last<site.floors && !garden(last)) last++;
    next = last===site.floors ? site.roofY : site.baseY+(last+1)*storey;
  }
  const low = ring(i===0 && variant!==3 ? 0 : y,i,1), high = ring(next,i,1);
  if (variant === 3) {
    for (let j=0; j<24; j+=6) {
      if (i===0 && j!==0) mesh.box(low[j].x,0,low[j].z,.31,y+.093,.31,part.basalt,part.bronze);
      for (const sign of [-1,1]) {
        const portal = i===0 && j===0;
        const start = (j+sign*(portal ? 2 : i)+48)%24;
        if (portal) mesh.box(low[start].x,0,low[start].z,.31,y+.093,.31,part.basalt,part.bronze);
        const end = (j+sign*(i+(i===0 ? 2 : 1))+24*2)%24;
        mesh.beam(low[start],high[end],.112,.112,part.bronze);
      }
    }
    return;
  }
  const locations = [
    [0,2,3,5,8,10,12,14],
    [0,4,5,9,14,15,20,24,25,29,34,35],
    [0,1,4,5,8,9,12,13],
  ][variant];
  const width = Math.min(storey*.156,.23);
  for (const k of locations) {
    const principal = variant === 0 ? k%4===2 : variant === 1 && k%10!==0 && k%10!==9;
    const weight = width*(principal ? 1.38 : variant===2 ? .61 : .82);
    const style = principal || variant===2 ? part.pier : part.bronze;
    const end = row => {
      const a = row[k], b = row[(k+1)%row.length], c = row[(k+row.length-1)%row.length];
      const along = b.clone().sub(c).normalize();
      const out = new THREE.Vector3(-along.z,0,along.x);
      const thickness = weight*(variant===1 ? 1.02 : .72);
      return [[-1,1],[1,1],[1,-1],[-1,-1]].map(([u,v]) =>
        a.clone().addScaledVector(out,thickness*v).addScaledVector(along,weight*u*.5));
    };
    mesh.volume(end(low),end(high),style,part.coping,part.basalt);
    if (variant===1 && !principal && next<site.roofY) {
      const {x,z} = high[k];
      for (let j=0;j<3;j++) {
        mesh.box(x*(1-j*.046),next-storey,z*(1-j*.046),.22,storey*(1.29+j*.19),.22,part.bronze,part.coping);
      }
    }
  }
  if (variant===1) {
    for (const j of [4,14,24,34]) {
      for (const t of [.27,.5,.73]) {
        const foot = low[j].clone().lerp(low[j+1],t);
        const head = high[j].clone().lerp(high[j+1],t);
        if (i===0 && j===4) foot.y = y+storey*1.88;
        const w = width*(.66-section(i)*.077);
        mesh.beam(foot,head,w,w,part.bronze);
      }
    }
  }
}

function architecture(site,height) {
  const {variant,ring,bays,baseY,roofY,storey,floors} = site;
  const mesh = structure();
  const plinth = y => ring(y,0,1.034).map(p => {
    if (p.z>0) p.z *= .738;
    return p;
  });
  mesh.volume(plinth(0),plinth(baseY),part.basalt,part.coping);
  for (let i=0; i<floors; i+=i===0 ? 2 : 1) {
    const terrace = site.garden(i);
    const y = baseY+i*storey;
    const next = i===floors-1 ? roofY : baseY+storey*(i===0 ? 2 : i+1);
    const inset = i===0 ? .728 : terrace ? .675 : [.961,.967,.908,.959][variant];
    const panes = bays(variant===0 || variant===3 ? baseY : y,i,inset);
    mesh.wrap(ring(y,i,inset),ring(next,i,inset),i===0 ? part.lobby : part.glass,panes);
    posts(mesh,site,i,y,next);
    if (variant===0 && i>0 && !terrace) {
      const rim = ring(next-storey*.075,i,1.025);
      for (const k of [2,3,4,10,11,12]) mesh.beam(rim[k],rim[k+1],.33,.075,part.bronze);
    }
    if (variant===2 && i>0 && !terrace) {
      const rim = ring(y,i,1.015);
      const side = Math.floor(i/2)%2;
      for (const k of [0,8]) {
        for (let j=0;j<5;j++) {
          const {x,z} = rim[k+side].clone().lerp(rim[k+1-side],.044+j*.046);
          mesh.box(x,y,z,.095,storey*.93,.23,part.bronze);
        }
      }
      const bed = ring(y,i,.96);
      const k = i%3===0 ? 8 : 0;
      const {x,z} = bed[k+side].clone().lerp(bed[k+1-side],.77);
      mesh.box(x,y,z,1.52,.24,.31,part.basalt,part.bronze);
      for (let j=-2;j<=2;j++) {
        mesh.box(x+j*.28,y+.24,z,.32,.24+.13*Math.cos(j*7.84+i),.35+.046*Math.sin(j*3.1+i),part.leaves);
      }
    }
    if (terrace) {
      garden(mesh,site,i,y);
      if (variant===2) {
        const low = ring(y,i,.93), high = ring(next-storey*.11,i+1,.96);
        mesh.cap(ring(next,i,inset),part.basalt);
        for (const k of [0,1,5,8,9,13]) mesh.beam(low[k],high[k],.135,.17,part.pier);
      }
    }
    if (next===roofY) break;
    const transfer = terrace || site.garden(i===0 ? 2 : i+1) || i===0;
    if (transfer || variant===2) {
      const profile = terrace ? i+1 : i;
      const balcony = variant===2 && !transfer;
      const scale = balcony ? 1.04+.04*Math.sin(i*1.4) : 1.039;
      const lip = ring(next,profile,scale);
      mesh.volume(ring(next-storey*(transfer ? .154 : .086),profile,scale),lip,
        balcony ? part.coping : part.basalt,part.coping,part.soffit);
      if (balcony) mesh.wrap(lip,ring(next+storey*.168,profile,scale),part.rail);
    }
  }
  const landing=entrance(mesh,site);
  crown(mesh,site,height);
  return {geometry:mesh.geometry(),landing};
}

function towerBody(index,{height,width,depth}) {
  const baseY=height*.021,roofY=height*.956;
  const floors=THREE.MathUtils.clamp(Math.round(height/1.62),10,30);
  const variant=index%forms;
  const footprintKey=[variant,width,depth,height].join('/');
  const key='skyline/tower/'+footprintKey;
  let model;
  const build=()=>model??=architecture(envelope(variant,width,depth,baseY,roofY,floors),height);
  const geometry=optionalScenery(key,()=>build().geometry);
  const [x,edge,span,mullion]=optionalScenery(key+'/landing',()=>{
    const door=build().landing;
    return Float64Array.of(door.x,door.edge,door.span,door.mullion);
  });
  return {baseY,roofY,floors,geometry,landing:{x,edge,span,mullion},footprintKey};
}

export function prepareSkyline() {
  for(let variant=0;variant<forms;variant++) for(let slot=0;slot<widths.length;slot++) {
    const {geometry,footprintKey}=towerBody(variant,skylineSize(slot));
    footing(geometry,footprintKey);
  }
}

export function tower(kit, {item,index,x,z,height,width,depth}) {
  const group = new THREE.Group();
  const value = item.state !== 'unavailable' && Number.isFinite(item.value) && item.value >= 0 ? item.value : null;
  const max = Math.max(100,kit.exhibit?.max ?? 100,value ?? 0);
  const {baseY,roofY,floors,geometry,landing,footprintKey}=towerBody(index,{height,width,depth});
  const limitY = baseY+(roofY-baseY)*(100/max);
  const levelY = value === null ? null : baseY+(roofY-baseY)*(value/max);
  group.userData = { value, baseY, roofY, limitY, levelY, door:landing.x, landing, footprintKey };
  group.position.set(x,0,z);
  const material = towerGlass(kit,item,index,group.userData,(roofY-baseY)/floors);
  const mesh = new THREE.Mesh(geometry,material);
  group.add(mesh);
  kit.animate(t => {
    mesh.scale.y = .015+.985*THREE.MathUtils.smootherstep(t,0,.83);
    material.uniforms.reveal.value = THREE.MathUtils.smootherstep(t,.18,.96);
  });
  kit.root.add(group);
  kit.pick(group,item);
  return group;
}
