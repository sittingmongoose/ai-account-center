import * as THREE from 'three';
import { scenery } from './scenery.js';

export const gardens = [[21,12],[-21,12],[14,21],[-14,21],[26,3],[-26,3]];
export const banks = [
  [-22,26.5,-49,32,4],[20,27,43,44,0],[-12,32,-26,54,1],[8,34,19,59,4],
  [-26,15.8,-57,20,5],[26,15.2,51,24,1],[-20,-10,-33,13,0],[19,-12,31,14,2],
];

const width=512, height=384;
const {sin,cos,PI,max,min,abs}=Math;
function noise(seed) {
  return ()=>((seed=Math.imul(1664525,seed)+1013904223>>>0)/4294967296);
}

function beach(visit) {
  const random=noise(2616);
  for (const [x,z,scale] of [[-24,34,3.5],[-20,39,2.25],[-17,40,1.5],[21,36,2.97],[19,40,2.3],[12,41,1.15],[24,31,1.55]]) {
    for(let i=0;i<19;i++) {
      const a=random()*PI*2,d=i ? scale*(.43+random()*1.23) : 0;
      const r=scale*(i>3 ? .051+.153*random() : i ? .22+.34*random() : 1);
      const u=x+sin(a)*d,v=z+cos(a)*d*.86;
      visit(u,v,r,r*(.47+.54*random()),random());
    }
  }
}

function colonies() {
  const data=new Uint8Array(width*height*4);
  const random=noise(42631);
  function mound(channel,x,z,r,opacity,widthRatio=.78) {
    const u=(x/140+.5)*width-.5, v=(z+26)/105*height-.5;
    const dx=r*width/140, dz=dx*widthRatio;
    for(let j=max(0,Math.ceil(v-dz));j<=min(height-1,v+dz);j++) {
      const zz=((j-v)/dz)**2;
      for(let i=max(0,Math.ceil(u-dx));i<=min(width-1,u+dx);i++) {
        const offset=4*(j*width+i)+channel;
        const t=1-zz-((i-u)/dx)**2;
        if(t>0) data[offset]=max(data[offset],min(255,opacity*t*t*(3-2*t)));
      }
    }
  }
  for (const [x,z,fx,fz] of [...gardens,...banks]) {
    const turn=PI*random();
    const spread=3+random()*3.8;
    for (const folded of [false,true]) {
      const ch=folded ? 2 : 0;
      const s=folded && fx ? 1.74 : 1;
      const u=folded && fx ? fx : x,v=folded && fz ? fz : z;
      mound(ch,u+.32*s,v+.66*s,4.9*s,209);
      mound(ch,u,v,3.3*s,318);
      mound(ch+1,u,v,4.1*s,289);
      for(let j=0;j<135;j++) {
        const d=(random()*2-1)*spread, a=turn+.17*d;
        const e=(random()-.5)*(3.2+.48*abs(d));
        const radius=s*(.31+random()**2*1.53);
        const px=u+s*(d*cos(a)-e*sin(a)),pz=v+s*(d*sin(a)+e*cos(a));
        mound(ch+1,px,pz,radius,128+random()*152);
        mound(ch,px+.24*radius,pz+.49*radius,1.5*radius,78+118*random());
      }
    }
  }
  beach((x,z,r)=>{
    for (const folded of [false,true]) {
      const ch=folded ? 2 : 0;
      const size=folded ? r*2.1 : r;
      const u=folded ? x*2.83 : x,v=folded ? z*1.86 : z;
      mound(ch,u,v,1.61*size,407);
      mound(ch+1,u,v,1.74*size,321);
      mound(ch,u+size*.03,v+size*.81,1.9*size,173);
    }
  });
  return data;
}

export function reefTexture(kit) {
  const map=new THREE.DataTexture(scenery('coral-shelf',colonies),width,height);
  map.magFilter=THREE.LinearFilter;
  map.minFilter=THREE.LinearMipmapLinearFilter;
  map.generateMipmaps=true;
  map.needsUpdate=true;
  kit.release?.(()=>map.dispose());
  return {value:map};
}

function foreshore() {
  const vertices=[],indices=[],zones=[];
  const random=noise(9182);
  beach((x,z,r,h,color)=>{
    const bottom=.45-2.57*(1-THREE.MathUtils.smoothstep(z-39.9+min(9,.011*x*x)-1.17*sin(.26*x)-.53*sin(.83*x+.37*z),-8.7,3.2));
    const ledge=max(-.66,bottom);
    const start=vertices.length/3;
    const turn=random()*PI, count=r>1?13:7;
    const slant=random()-.5;
    const ribs=Array.from({length:count},()=>.71+.38*random());
    for (const [k,[rise,s]] of [[-2.7,.83],[ledge+.09,1],[ledge+h*.73,.85],[ledge+h,.53],[ledge+h*1.04,.18]].entries()) {
      for(let j=0;j<count;j++) {
        const a=turn+2*PI*j/count;
        const side=r*s*(ribs[j]+.11*random());
        vertices.push(x+side*sin(a)+slant*k*r*.095,rise+r*(random()-.53)*.114,z+side*cos(a)*.84);
        zones.push(color,k/4);
        if (k) {
          const a=start+(k-1)*count+j,b=start+(k-1)*count+(j+1)%count;
          indices.push(a,b,a+count,b,b+count,a+count);
        }
      }
    }
    for(let j=1;j<count-1;j++) indices.push(start+4*count,start+4*count+j,start+4*count+j+1);
  });
  const geometry=new THREE.BufferGeometry();
  geometry.setIndex(indices);
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(vertices,3));
  geometry.setAttribute('zone',new THREE.Float32BufferAttribute(zones,2));
  geometry.computeVertexNormals();
  return geometry;
}

const vertex=`
  uniform float horizon;
  attribute vec2 zone;
  varying vec3 p,ridge;
  varying vec2 shade;
  void main(){
    vec3 s=horizon>.3?vec3(2.83,1.32,1.86):vec3(1.);
    p=position*s;
    ridge=normal/s;
    shade=zone;
    gl_Position=projectionMatrix*modelViewMatrix*vec4(p,1.);
  }
`;

const rock=`
  varying vec3 p,ridge;
  varying vec2 shade;
  uniform vec3 eye;
  uniform float seconds,reveal,flare,flash;
  uniform sampler2D stones,normalRock;
  void main(){
    vec2 uv=p.xz*.179+p.y*vec2(.067,.16);
    vec3 relief=texture2D(normalRock,uv).rgb-.5;
    vec3 chips=texture2D(stones,uv*1.41+.07*relief.xy).rgb;
    float salt=clamp((chips.r-.221)*8.,-.58,1.);
    vec3 facet=normalize(cross(dFdx(p),dFdy(p)));
    vec3 n=normalize(mix(normalize(ridge),facet*sign(dot(facet,ridge)),.42)+vec3(relief.r,0.,relief.g)*2.41);
    vec3 v=normalize(eye-p);
    vec3 sun=normalize(vec3(-.47,.45,-.63));
    float ndl=max(0.,dot(n,sun));
    float gloss=max(0.,dot(n,normalize(sun+v)));
    float rim=1.-max(0.,dot(n,v));
    float wet=1.-smoothstep(.16,1.3,p.y-.21*salt);
    float wave=sin(dot(p.xz,vec2(.38,1.51))-seconds*1.41);
    float runoff=1.-smoothstep(.01,.14,abs(p.y-.055-.071*wave-.13*relief.b));
    float grit=smoothstep(.26,.61,salt);
    vec3 basalt=mix(vec3(.013,.011,.019),vec3(.115,.053,.018),shade.x)*(.88+salt);
    vec3 body=basalt*mix(.21,1.,shade.y)*(.43+.59*n.y+.87*ndl);
    body+=vec3(.18,.249,.36)*rim*rim*(.29+.52*wet);
    body+=vec3(1.52,.61,.065)*(.68+.28*flare)*(pow(gloss,14.)*.73+pow(gloss,56.)*(1.+2.*grit));
    body+=vec3(.49,.243,.085)*ndl*grit*(.64+flash);
    body+=vec3(.53,.47,.33)*runoff*(.61+.38*wave);
    gl_FragColor=vec4(body*reveal,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

export function tidepools(kit,light) {
  const uniforms={...light,stones:{value:kit.textures?.acquire('basalt')},normalRock:{value:kit.textures?.acquire('basalt-relief')}};
  const mesh=new THREE.Mesh(scenery('tide-rocks',foreshore),new THREE.ShaderMaterial({uniforms,vertexShader:vertex,fragmentShader:rock}));
  mesh.userData.light=true;
  mesh.frustumCulled=false;
  mesh.name='Sunset tide pools';
  mesh.raycast=()=>{};
  kit.root.add(mesh);
}
