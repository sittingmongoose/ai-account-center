import * as THREE from 'three';
import { vertexShader, fragmentShader } from './farm-horizon-light.js';

const corners = [[-1,0],[1,0],[1,1],[-1,1]];
const fixed = [0,0,0,0];
const breaks = [195,211,223,239];
const sections = 40;

function ridgeHeights(x,z,ground) {
  const distance = Math.max(Math.abs(x),Math.abs(z));
  const roll = 3.1*Math.sin(.063*x+.027*z)+1.97*Math.cos(.091*z-.042*x);
  const fold = 1.33*Math.sin(.162*x-.151*z);
  const meadow = ground(x,z);
  if (distance===breaks[0]) return meadow-4;
  if (distance===breaks[1]) return Math.max(meadow+1.3,8.2+roll+fold);
  if (distance===breaks[2]) return Math.max(meadow+.58,5.1+roll*.68);
  return Math.max(meadow+2.3,13.4+3.4*Math.sin(.044*x+.054*z)-roll*.72+fold);
}

function ridge(coord,ground,face) {
  const bands = breaks.map(depth => Array.from({ length:sections+1 },(_,i) => {
    const [x,z] = coord((2*i/sections-1)*depth,depth);
    return [x,ridgeHeights(x,z,ground),z];
  }));
  for (let row=1; row<bands.length; row++) {
    const back=bands[row], front=bands[row-1];
    for (let i=0; i<sections; i++) face([front[i],front[i+1],back[i+1],back[i]],0);
  }
  return (x,z) => {
    const [u,v] = coord(x,z);
    const terrain = ground(u,v);
    if (z<=breaks[0]) return terrain;
    const row = breaks.findIndex(depth => depth>=z);
    const i = Math.floor((x/z+1)*sections*.5);
    const front = bands[row-1], back = bands[row];
    const t = (z-breaks[row-1])/(breaks[row]-breaks[row-1]);
    const offset = x-(2*i/sections-1)*z;
    const slope = offset*sections*.5;
    const b = Math.min(t,slope/breaks[row]);
    const a = (slope-b*breaks[row])/breaks[row-1];
    return Math.max(terrain,(1-t-a)*front[i][1]+a*front[i+1][1]+b*back[i+1][1]+(t-b)*back[i][1]);
  };
}

function farmhouse(face,coord,height,x,z,angle,scale,tone) {
  const cos = Math.cos(angle)*scale, sin = Math.sin(angle)*scale;
  const plan = (u,v) => [x+u*cos-v*sin,z+u*sin+v*cos];
  const grade = corners.map(([u,v]) => height(...plan(u*2.97,(2*v-1)*1.69)));
  const base = Math.max(...grade)-.08*scale;
  const shed = tone>.54;
  if (shed) grade.push(height(...plan(-4.83,-1.33)),height(...plan(-4.83,1.33)));
  const footing = (Math.min(...grade)-base)/scale-.45;
  const eave = 3.9-(3.9-2.23)*1.69/1.94;
  const [centerX,centerZ] = coord(x,z);
  const foundation = [centerX,scale*eave,centerZ];
  function panel(vertices,kind,shape=fixed) {
    face(vertices.map(([u,h,v]) => {
      const [px,pz] = coord(...plan(u,v));
      return [px,base+h*scale,pz];
    }),kind,tone,shape,vertices.map(([,h,,s,t]) => [s,t ?? h/eave]),foundation);
  }
  for (const sign of [-1,1]) {
    const end=2.97*sign, side=1.69*sign, edge=1.94*sign;
    panel([[-2.97,footing,side,-1],[2.97,footing,side,1],[2.97,eave,side,1],[-2.97,eave,side,-1]],3);
    panel([[end,footing,-1.69,-1],[end,footing,1.69,1],[end,eave,1.69,1],
      [end,3.9,0,0],[end,eave,-1.69,-1]],3);
    panel([[-3.21,2.23,edge,-1,0],[3.21,2.23,edge,1,0],[3.21,3.9,0,1,1],[-3.21,3.9,0,-1,1]],4);
    panel([[-3.21,2.12,edge,-1,0],[3.21,2.12,edge,1,0],[3.21,2.23,edge,1,.25],[-3.21,2.23,edge,-1,.25]],4);
    if (shed) {
      const lean=1.33*sign;
      panel([[-4.83,footing,lean,-1],[-2.97,footing,lean,1],[-2.97,2.2,lean,1],[-4.83,1.6,lean,-1]],3);
    }
  }
  if (shed) {
    panel([[-4.83,footing,-1.33,-1],[-4.83,footing,1.33,1],[-4.83,1.6,1.33,1],[-4.83,1.6,-1.33,-1]],3);
    panel([[-5,1.55,-1.5,-1,0],[-5,1.55,1.5,1,0],[-2.97,2.2,1.5,1,1],[-2.97,2.2,-1.5,-1,1]],4);
  }
  const chimney = [[1.32,-.77],[1.82,-.77],[1.82,-.31],[1.32,-.31]];
  const brick = [-1,0,0,0];
  for (let i=0; i<4; i++) {
    const [u,v] = chimney[i], [du,dv] = chimney[(i+1)%4];
    panel([[u,2.94,v,-1],[du,2.94,dv,1],[du,4.49,dv,1],[u,4.49,v,-1]],3,brick);
  }
  panel(chimney.map(([u,v]) => [u,4.49,v,0]),3,brick);
}

export function shelterbelts(uniforms,ground,cast) {
  const points = [], detail = [], shapes = [], roots = [], indices = [];
  const ridgeVertices = new Map();
  let seed = 68711;
  const random = () => (seed = Math.imul(seed,1664525)+1013904223 >>> 0)/4294967296;
  function face(vertices,kind,tone=0,shape=fixed,uv=corners,root=[0,0,0]) {
    const ridge = kind===0 && shape===fixed;
    const polygon = vertices.map((p,j) => {
      const index = points.length/3;
      if (ridge) {
        const key = p.join(',');
        if (ridgeVertices.has(key)) return ridgeVertices.get(key);
        ridgeVertices.set(key,index);
      }
      points.push(...p);
      detail.push(...uv[j],kind,tone);
      shapes.push(...shape);
      roots.push(...root);
      return index;
    });
    for (let j=2; j<vertices.length; j++) indices.push(polygon[0],polygon[j-1],polygon[j]);
  }
  function tuft(root,center,rx,ry,rz,kind,tone) {
    const [x,y,z] = center;
    face(corners.map(([u,v]) => [x+u*rx,y+(2*v-1)*ry,z]),kind,tone,[rx,ry,rz,1],corners,root);
  }
  function bough(root,a,b,r,kind) {
    const axis=b.map((x,i) => x-a[i]);
    const points=corners.map(([u,v]) => {
      const [x,y,z]=v ? b : a;
      return [x+u*r,y,z];
    });
    face(points,kind,0,[...axis,-r],corners,root);
  }
  for (const [c,s] of [[1,0],[0,1],[-1,0],[0,-1]]) {
    const coord = (x,z) => [c*x+s*z,s*x-c*z];
    const height = ridge(coord,ground,face);
    function plant(x,z,scale,kind) {
      const [u,v] = coord(x,z);
      const y = height(x,z);
      const root = [u,y-.27,v];
      const tone = random();
      if (kind===0) {
        const w=scale*(1.23+random()*1.36), h=scale*(.59+random()*.74);
        cast?.(u,y,v,w,.43*h);
        tuft(root,[u,y+.34*h,v],w,h,w*(.61+random()*.51),kind,tone);
        return;
      }
      const pine = kind===2;
      const h = scale*(pine ? 5.6+random()*3.41 : 4.7+random()*3.14);
      const reach = h*(pine ? .131+random()*.073 : .327+random()*.187);
      cast?.(u,y,v,reach*(pine ? 1.09 : 1.3),h*(pine ? .49 : .69));
      const turn=random()*6.28;
      const drift=h*(.039+.064*random());
      const top=[u-drift,y+h*.79,v+drift*.54];
      bough(root,root,top,h*(pine ? .034 : .044),kind);
      if (pine) {
        for (let i=0; i<3; i++) {
          const t=.304+.246*i;
          const r=reach*(1.28-.263*i);
          tuft(root,[u-drift*t,y+h*t,v+drift*t*.54],r,h*.277,r*.94,kind,tone);
        }
      } else {
        const fork=root.map((value,i) => value+.36*(top[i]-value));
        tuft(root,top,reach*.78,h*.263,reach*.69,kind,tone);
        const limbs = z<110 ? 4 : 3;
        for (let i=0; i<limbs; i++) {
          const a=turn+i*2.4, length=reach*(.42+random()*(limbs===4 ? .473 : .29));
          const tip=[u-drift+Math.cos(a)*length,y+h*((limbs===4 ? .495 : .551)+random()*.26),v+Math.sin(a)*length];
          const r=reach*(.5+.29*random());
          if (z<110) bough(root,fork,tip,h*.019,kind);
          tuft(root,tip,r,h*(.174+random()*.132),r*.86,kind,.71*tone+.29*random());
        }
      }
    }
    const farms = [[-42,69,.34,1],[54,84,-.58,.86],[16,121,.84,.74]];
    for (const [x,z,angle,size] of farms) {
      const [u,v] = coord(x,z);
      cast?.(u,height(x,z),v,3.14*size,2.1*size);
      farmhouse(face,coord,height,x,z,angle+random()*.36,size,.12+random()*.83);
      for (let i=0; i<3; i++) plant(x+4.8+i*2.31,z+1.72+random()*2.4,size*(.63+.34*random()),i===1 ? 1 : 2);
    }
    for (const [depth,count,scale] of [[61,3,1.07],[99,3,.94],[148,4,.81],[185,6,.69],[232,8,.62]]) {
      for (let j=0; j<count; j++) {
        if (c===-1 && depth===61 && j===1) {
          for (const [x,z,size,kind] of [
            [18,56,1.13,2],[14.7,57.2,.92,1],[11.3,60,.62,2],
            [20,56,.94,0],[17.6,57.5,.72,0],[15.3,58.8,1.13,0],[12,60.4,.91,0],[9.4,61,.69,0],
            [-10.7,54,.74,1],[-9.6,54.8,.68,0],[-12.2,55,.91,0],[-14.7,54.6,.62,0],
          ]) plant(x,z,size,kind);
          continue;
        }
        const center = ((j+.27+.46*random())/count*2-1)*(depth-7);
        const back = depth-(depth>220 ? 2 : random()*9);
        const slope = (random()-.5)*(depth>220 ? .38 : 1.24);
        const extent = 7+Math.floor(random()*6);
        const pine = random()>.53;
        for (let i=0; i<extent; i++) {
          const dx=(i-.5*extent)*(1.93+scale*.57);
          const x=center+dx, z=back+slope*dx+1.8*Math.sin(.54*i+center);
          if (Math.abs(x)>z-5 || z<49 || z>235) continue;
          if (farms.some(([a,b]) => Math.abs(a-x)<6 && Math.abs(b-z)<5)) continue;
          const [u,v] = coord(x,z);
          if (Math.abs(u-24-.38*v-4*Math.sin(.077*v))<4.1) continue;
          const vigor=scale*(.66+random()*.56);
          if (random()>.14) plant(x,z,vigor,0);
          if (i%4===1 || random()<.05) plant(x+.51,z+.63+random()*1.38,vigor,(random()<.73)===pine ? 2 : 1);
        }
      }
    }
  }
  const geometry = new THREE.BufferGeometry();
  geometry.setIndex(indices);
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(points,3));
  geometry.setAttribute('detail',new THREE.Float32BufferAttribute(detail,4));
  geometry.setAttribute('shape',new THREE.Float32BufferAttribute(shapes,4));
  geometry.setAttribute('root',new THREE.Float32BufferAttribute(roots,3));
  geometry.computeVertexNormals();
  return new THREE.Mesh(geometry,new THREE.ShaderMaterial({
    vertexShader, fragmentShader, uniforms, side: THREE.DoubleSide,
  }));
}
