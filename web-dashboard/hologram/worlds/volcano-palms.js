import { scenerySet } from './scenery.js';
import * as THREE from 'three';
import { artwork } from './artwork.js';
import { sunlight } from './cove-rainforest-map.js';

const { sin, cos, PI } = Math;

function batch(withUv=false) {
  const positions = [], traits = [], indices = [], uv = [];
  function point(p,x,y,z,w,u=0,v=0) {
    positions.push(...p);
    traits.push(x,y,z,w);
    if (withUv) uv.push(u,v);
    return positions.length / 3 - 1;
  }
  function bridge(a,b,c,d) {
    indices.push(a,b,c,c,b,d);
  }
  function ring(count, rows, sample) {
    for (let j=0; j<rows; j++) {
      const start = positions.length / 3;
      for (let i=0; i<count; i++) {
        sample(i*2*PI/count,j,i);
        const a = start+i, b = start+(i+1)%count;
        if (j) bridge(a-count,a,b-count,b);
      }
    }
  }
  function build() {
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
    geometry.setAttribute('traits',new THREE.Float32BufferAttribute(traits,4));
    if (withUv) geometry.setAttribute('uv',new THREE.Float32BufferAttribute(uv,2));
    geometry.setIndex(indices);
    geometry.computeVertexNormals();
    return geometry;
  }
  return {point,bridge,ring,build,indices};
}

function mount(kit, light, name, geometry, shader, maps = [], transparent = false) {
  const uniforms = {...light};
  for (const [key,map] of maps) uniforms[key] = {value:kit.textures?.acquire?.(map) ?? null};
  const material = new THREE.ShaderMaterial({
    ...shader, uniforms, side:THREE.DoubleSide, transparent, depthWrite:!transparent, forceSinglePass:true,
  });
  const mesh = new THREE.Mesh(geometry,material);
  mesh.name = name;
  mesh.userData.light = true;
  mesh.raycast = () => {};
  kit.root.add(mesh);
}

function headland(stone, surf, side, random) {
  function stack(x,z,rx,rz,height,lean,hot=false) {
    const phase = random()*6.28;
    const count = height>4 ? 11 : 7;
    const facets = Array.from({length:count},()=>.78+random()*.32);
    const rows = [[-2.35,1.13],[.12*height,1],[.68*height,.76],[.94*height,.48],[height,.19]];
    const cap = stone.point([side*(x+lean),height,z],1,0,phase,1);
    const compact = height<2;
    stone.ring(count,compact ? 4 : 5,(a,j,i)=>{
      const level=compact && j>1 ? j+1 : j;
      const [y,r] = rows[level], t = level/4;
      const angle = a+phase+.12*t;
      const reach = r*facets[i]*(.94+.13*random());
      const u = x+lean*t+rx*reach*cos(angle);
      const dz = reach*sin(angle);
      const v = z+Math.min(rz,(dz<0 ? z+8 : 14-z)/1.34)*dz;
      const h = y+(j ? height*r : .38)*(.12*sin(3*a+phase)+.17*cos(angle)+.12*(random()-.5));
      const vertex = stone.point([side*u,h,v],facets[i],hot && i===2 ? 1:0,phase,t);
      if (level===4) stone.indices.push(cap,vertex+(i===count-1 ? 1-count:1),vertex);
    });
  }
  const rise = side<0 ? 0 : .85;
  stack(39,-2,8.6,6,7.3+rise,-1,true);
  stack(36,-4,4.6,3.4,7+rise,.5);
  stack(32.8,-4.5,3.2,3,4.6+rise,-.55,true);
  stack(31.6,1.4,3.2,3.9,2.65,-.25,true);
  stack(36,4,5.1,4.5,5.8,-.8);
  stack(34,8,4,4.5,2.65,.2,true);
  stack(43,6,9,7,6.2,1);
  stack(53.7,1,side<0 ? 10.1 : 9.3,6.6,side<0 ? 3.38 : 2.65,-3.1);
  stack(49.4,5.2,6.4,5.6,side<0 ? 4.72 : 5.27,-1.6);
  stack(53.1,7.4,4.7,4.5,1.65,-.7);
  stack(58.4,4.2,3.4,3.8,1.08,-1.1);
  const tide = side<0 ? .24 : -.17;
  stack(29.9+tide,5.2,1.64,1.86,1.17,.1);
  stack(33,11.1,2.25,2.12,1.7,-.2);
  stack(37.7,12.4,2.92,1.59,1.29,.41);
  for (let i=0; i<12; i++) {
    const z = -6.5+random()*19.1;
    const x = 29.3+random()**1.6*8+Math.max(0,z-4)*.43;
    const r = Math.min((x-27.1)*.69,.36+random()*1.44);
    stack(x,z,r,r*.86,(.45+random()*.58)*r,r*(random()-.37));
  }
  for (const [x,z,rx,rz] of [[32.8,-4.5,3.2,3],[31.6,1.4,3.2,3.9],
    [29.9+tide,5.2,1.64,1.86],[34,8,4,4.5],[33,11.1,2.25,2.12],[37.7,12.4,2.92,1.59],
    [53.1,7.4,4.7,4.5],[58.4,4.2,3.4,3.8]]) {
    const phase = random();
    const scale = Math.min(1.34,rx*.41);
    const steps = x>50 ? 8:14;
    for (let j=0; j<5; j++) {
      for (let i=0; i<=steps; i++) {
        const a = (i/steps-.42)*2.79+(x>50 ? 1.74 : 0);
        const radius = .62+j*.25+.038*sin(6*a+phase*6.28);
        const dx = Math.min(rx*radius,x-27.03);
        const dz = Math.min(rz*radius,sin(a)>0 ? 13.98-z : z+7.98);
        const k = surf.point([side*(x-dx*cos(a)),.14,z+dz*sin(a)],
          j/4, i/steps, phase, 0);
        if (i && j) surf.bridge(k-steps-2,k-1,k-steps-1,k);
      }
    }
    for (let i=0; i<(x>50 ? 12:32); i++) {
      const a = (random()-.39)*1.75+(x>50 ? 1.74 : 0);
      const px = side*(x-rx*cos(a)*.95), pz=z+rz*sin(a)*.9;
      const size = .03+.07*random(), speed = scale*(.35+random()**2*.88);
      const age = phase+.13*random();
      const k = surf.point([px-size,0,pz],-1,0,age,speed);
      surf.point([px+size,0,pz],1,0,age,speed);
      surf.point([px,size*3,pz],0,1,age,speed);
      surf.indices.push(k,k+1,k+2);
    }
  }
}

function palm(leaves, random, side, x, y, z, height, lean, depth) {
  const hero = height>18;
  const west = hero && side<0;
  const scale = hero ? 1 : Math.min(.91,height*.071);
  const rows = hero ? 15:10;
  const phase = random()*6.28;
  function stem(t) {
    return [side*(x-lean*(1.62*t-.62*t*t)),y+height*t,z+depth*t+.42*sin(t*PI)];
  }
  leaves.ring(hero ? 8:7,rows,(a,j)=>{
    const t = j/(rows-1), p = stem(t);
    const r = scale*(.76-.34*t+.36*(1-t)**8+.22*t**18+.032*sin(5*a+j));
    leaves.point([p[0]+r*cos(a),p[1],p[2]+r*sin(a)],t*t*scale,0,phase,-1-t*height);
  });
  const [cx,cy,cz] = stem(1);
  for (let i=0; i<(hero ? 6:3); i++) {
    const a = i*2.4;
    leaves.ring(hero ? 5:4,4,(b,j)=>{
      const r = (.09+.33*sin(PI*j/3))*scale;
      leaves.point([cx+.62*scale*cos(a)+r*cos(b),cy+scale*(j*.32-.98-.2*sin(a)),
        cz+.62*scale*sin(a)+r*sin(b)],scale,0,phase,-.5);
    });
  }
  const count = hero ? 15:11, per = hero ? 5:4;
  for (let i=0; i<count; i++) {
    const tier = Math.min(2,Math.floor(i/per));
    const a = (i%per)*(2*PI/per)+tier*.62+(side>0 ? -.24:.02)+random()*.17+
      (hero ? .15*sin(i*2.71) : phase);
    const reach = Math.min(scale*(west ? 1.31 : 1)*(i===0 ? 9.48 : [8.9,8.3,5.2][tier]+random()*1.07),
      hero || cos(a)<=.2 ? 99 : (Math.abs(cx)-28.6)/cos(a));
    const rise = scale*([4.62,9.15,west ? 10.5:12.1][tier]+random()*1.07);
    const fall = scale*([8.11,8.27,6.7][tier]+random()*1.33+.73*sin(3*a+phase));
    const twist = (random()-.5)*(west ? 3.4 : 1.85)*scale;
    const color = .22+random()*.64;
    const seat = cy+scale*.12*tier;
    function blade(t,lateral,drop) {
      const r = reach*t;
      const w = twist*t*t+lateral;
      return [cx+side*(-cos(a)*r+sin(a)*w),seat+t*(rise-fall*t)-drop,cz+sin(a)*r+cos(a)*w];
    }
    const steps = hero ? 8:6;
    for (let j=0; j<=steps; j++) {
      const t = j/steps, width = scale*(.19-.155*t);
      const k = leaves.point(blade(t,-width,0),scale*(1+t),0,phase,.03);
      leaves.point(blade(t,0,-width),scale*(1+t),0,phase,.03);
      leaves.point(blade(t,width,0),scale*(1+t),0,phase,.03);
      if (j) {
        leaves.bridge(k-3,k-2,k,k+1);
        leaves.bridge(k-2,k-1,k+1,k+2);
      }
    }
    const pairs = hero ? 25:16;
    for (const edge of [-1,1]) {
      for (let j=0; j<pairs; j++) {
        const binding=.5+.5*sin(2.91*phase+edge*1.7+Math.floor(j/3)*2.37);
        const t = .09+.88*(j+.11+random()*.30)/pairs;
        const notch = sin(j*.68+phase+edge)>.94 && j%2===0;
        const span = scale*(.28+1.88*sin(PI*t)**.74)*(.84+.28*random())*(notch ? .68 : 1);
        const sweep = (.34+.32*t+.2*random())*span/reach;
        const droop = span*(.62+.26*random()+.27*edge*cos(a+3*t)+.14*sin(phase+t*9.));
        const width = (.54+.15*random())/pairs;
        const group=Math.min(pairs-1,3*Math.floor(j/3)+1);
        const rake=(group-j)*(.28+.47*binding)/pairs;
        const id = phase+random()*6.28;
        const tint = color+.1*random();
        function leaflet(u,offset) {
          return leaves.point(blade(t+sweep*u+rake*(.19+.81*u)+offset,edge*span*u*(1.28-.51*u),droop*u*(.24+.76*u)),
            scale*(1+t+offset),u*span*.72,id,tint,u,offset/width);
        }
        const k = leaflet(0,-width);
        leaflet(0,width);
        leaflet(.54,-width*.79);
        leaflet(.54,width*.79);
        leaflet(1,0);
        leaves.bridge(k,k+1,k+2,k+3);
        leaves.indices.push(k+2,k+3,k+4);
      }
    }
  }
}

function grove(leaves,side,random) {
  const left = side<0;
  if (left) palm(leaves,random,side,46.5,3.6,7.7,24.3,11.15,-1.74);
  else palm(leaves,random,side,42.8,4.36,5.74,19.93,10.05,-2.14);
  palm(leaves,random,side,38.5,4.4,-4,left ? 10.8:12.4,left ? 3.26:2.1,left ? -2.84:-1.62);
  palm(leaves,random,side,46.1,3.2,4.46,left ? 12.8:15.3,left ? -4.6:-2.9,left ? 1.87:1.14);
  artwork.understory(leaves,side,random);
}

function coast() {
  let seed = 59381;
  const random = () => (seed = (Math.imul(seed,1664525)+1013904223)>>>0)/4294967296;
  const stone=batch(), leaves=batch(true), surf=batch();
  for (const side of [-1,1]) {
    headland(stone,surf,side,random);
    grove(leaves,side,random);
  }
  const rocks=stone.build(), foliage=leaves.build();
  sunlight(rocks,foliage);
  return [rocks,foliage,surf.build()];
}

export function volcanoPalms(kit,light) {
  const { cliff, canopy, surge } = artwork.reef;
  const get=scenerySet('palms',coast);
  mount(kit,light,'Volcano sea stacks',get(0),cliff,[['basalt','basalt'],['relief','basalt-relief']]);
  mount(kit,light,'Volcano coconut grove',get(1),canopy);
  mount(kit,light,'Volcano shore break',get(2),surge,[['foam','northsea']],true);
}
