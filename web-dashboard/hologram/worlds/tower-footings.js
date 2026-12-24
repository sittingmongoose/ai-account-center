import * as THREE from 'three';
import { optionalScenery } from './scenery.js';

const core=144, reach=10, outer=4;
const radius=core+reach*outer;
const size=2*radius+1;
const inside=1/16;

function gradeEdges({attributes:{position},index}) {
  const edges=[];
  let span=0;
  function edge(a,b) {
    const x=position.getX(a),z=position.getZ(a);
    const u=position.getX(b)-x,v=position.getZ(b)-z;
    const length2=u*u+v*v;
    if(!length2) return;
    edges.push({x,z,u,v,inv:1/length2});
    span=Math.max(span,Math.abs(x),Math.abs(x+u),Math.abs(z),Math.abs(z+v));
  }
  const q=index.array;
  for(let i=0;i<q.length;i+=3) {
    const a=q[i],b=q[i+1],c=q[i+2];
    const y=position.getY(a),h=position.getY(b);
    if(y!==0 && h!==0) continue;
    const top=position.getY(c);
    if(top>0 && y===0 && h===0) edge(a,b);
    else if(top===0 && y>0) edge(b,c);
    else if(top===0 && h>0) edge(c,a);
  }
  if(!span) throw Error('Tower has no foot on the plaza');
  return {edges,span:span+1};
}

function squared(edge,x,z) {
  const dx=x-edge.x,dz=z-edge.z;
  const t=Math.max(0,Math.min(1,(dx*edge.u+dz*edge.v)*edge.inv));
  const a=dx-t*edge.u,b=dz-t*edge.v;
  return a*a+b*b;
}

function distances(edges,span) {
  const pixels=new Uint8Array(size*size);
  const axis=Float64Array.from({length:size},(_,i)=>{
    const offset=Math.abs(i-radius);
    return Math.sign(i-radius)*(Math.min(core,offset)*span/core+Math.max(0,offset-core)/outer);
  });
  const crossings=new Int16Array(size);
  for(let j=radius-core;j<=radius+core;j++) {
    crossings.fill(0);
    for(const {x,z,u,v} of edges) {
      if((z>axis[j])===(z+v>axis[j])) continue;
      const at=x+u*(axis[j]-z)/v;
      crossings[Math.ceil(radius+core*at/span)]+=Math.sign(v);
    }
    let winding=0;
    for(let i=radius-core;i<=radius+core;i++) {
      winding+=crossings[i];
      if(winding) pixels[j*size+i]=1;
    }
  }
  const candidates=[],middle=new Float64Array(edges.length);
  const block=12;
  for(let row=0;row<size;row+=block) for(let column=0;column<size;column+=block) {
    const right=Math.min(size,column+block),end=Math.min(size,row+block);
    const x=(axis[column]+axis[right-1])*.5,z=(axis[row]+axis[end-1])*.5;
    let nearest=reach*reach;
    for(let i=0;i<edges.length;i++) {
      middle[i]=squared(edges[i],x,z);
      nearest=Math.min(nearest,middle[i]);
    }
    const diagonal=Math.hypot(axis[right-1]-axis[column],axis[end-1]-axis[row]);
    const limit=(Math.sqrt(nearest)+diagonal)**2;
    candidates.length=0;
    for(let i=0;i<edges.length;i++) if(middle[i]<=limit) candidates.push(edges[i]);
    for(let j=row;j<end;j++) for(let i=column;i<right;i++) {
      let d=reach*reach;
      for(let k=0;k<candidates.length;k++) d=Math.min(d,squared(candidates[k],axis[i],axis[j]));
      const at=j*size+i;
      const distance=pixels[at] ? -Math.sqrt(d) : Math.sqrt(d);
      pixels[at]=Math.round(255*Math.sqrt(Math.max(0,distance+inside)/(reach+inside)));
    }
  }
  return pixels;
}

const recent=new Map();

export function footing(geometry,footprintKey) {
  const name='skyline/footing/'+footprintKey;
  let profile;
  const base=()=>profile??=gradeEdges(geometry);
  const make=()=>distances(base().edges,base().span);
  const cached=()=>{
    if(!recent.has(name)) {
      const tile=make();
      if(recent.size>=8) recent.delete(recent.keys().next().value);
      recent.set(name,{tile,span:base().span});
    }
    return recent.get(name);
  };
  const tile=optionalScenery(name,make,()=>cached().tile);
  const [span]=optionalScenery(name+'/span',()=>Float64Array.of(base().span),()=>[recent.get(name)?.span??base().span]);
  if(!(tile instanceof Uint8Array) || tile.length!==size*size || !Number.isFinite(span) || !(span>0)) throw Error('Invalid tower footing');
  return {tile,span};
}

export function footings(kit,towers) {
  const pixels=new Uint8Array(size*size*Math.max(1,towers.length));
  const landings=Array.from({length:3},()=>new THREE.Vector4(0,0,0,0));
  for(const [i,tower] of towers.entries()) {
    const {landing,footprintKey}=tower.userData;
    const {tile,span}=footing(tower.children[0].geometry,footprintKey);
    pixels.set(tile,i*size*size);
    landings[i].set(landing.span,landing.edge,landing.mullion,span);
  }
  const atlas=new THREE.DataTexture(pixels,size,pixels.length/size,THREE.RedFormat);
  atlas.minFilter=atlas.magFilter=THREE.LinearFilter;
  atlas.needsUpdate=true;
  kit.release?.(()=>atlas.dispose());
  return {footings:{value:atlas},landings:{value:landings}};
}

export const footingLight=`
  uniform sampler2D footings;
  uniform vec4 landings[3];
  const float footingReach=${reach}.;
  float footingDistance(vec2 point,int index) {
    float span=landings[index].w;
    vec2 inner=clamp(point,-span,span);
    vec2 offset=inner*(${core}./span)+(point-inner)*${outer}.;
    vec2 texel=offset+vec2(${radius}.5,${radius}.5+float(index)*${size}.);
    float scaled=textureLod(footings,texel/vec2(textureSize(footings,0)),0.).r;
    return max(0.,(footingReach+${inside})*scaled*scaled-${inside});
  }
`;
