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

const shelves=[
  [-24,34,3.5,-23.4,22.8,5.4,7.2],
  [-20,39,2.25,-17.1,29.74,4.28,7.3],
  [-17,40,1.5,-10.1,33.6,2.1,1.84],
  [21,36,2.97,17.5,26.78,4.15,1.84],
  [19,40,2.3,14.1,31.6,4.3,6.94],
  [12,41,1.15,10.1,34.2,1.62,2.5],
  [24,31,1.55,23.2,22.6,4.5,7.44],
];

function beach(visit) {
  const random=noise(2616);
  for (const [x,z,scale,cx,cz,span,peak] of shelves) {
    const w=Math.hypot(cx,cz);
    const angle=Math.atan2(cx,cz);
    for(let i=0;i<19;i++) {
      const a=random()*PI*2,d=i ? scale*(.43+random()*1.23) : 0;
      const r=scale*(i>3 ? .051+.153*random() : i ? .22+.34*random() : 1);
      const dx=sin(a)*d,dz=cos(a)*d*.86;
      const taper=.47+.54*random(),value=random();
      const side=i%2===0?1:-1;
      const path=(i===0?0:i<6?side*(.24+.135*i)+dx*.24/scale:dx*.92/scale+.41*side);
      const along=angle+path*span/w;
      const radius=w+(i===0?0:i===1?1.52:i===2?-2.15:i<7?dz*.89/scale:dz*1.65/scale);
      const weight=i===0?.66:i<5?.26+.225*value:.72*r/scale+.08;
      const width=span*weight;
      const height=peak*(i===0?1:i<5?.38+.43*value:i<8?.12+.4*value:.039+.22*taper*value);
      const shoal={x:radius*sin(along),z:radius*cos(along),width,height,along,leaf:i-9};
      visit(x+dx,z+dz,r,r*taper,value,shoal);
    }
  }
}

function reefPoint(bank,dx,dz) {
  const {along,x,z}=bank,cs=cos(along),sn=sin(along);
  const turn=Math.tanh(dz*.39)*2.05;
  return [x+dx*cs+turn*sn,z-dx*sn+turn*cs];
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
  beach((x,z,r,h,color,shoal)=>{
    for (const folded of [false,true]) {
      if(folded&&shoal.leaf>0)continue;
      const ch=folded ? 2 : 0;
      const size=folded ? shoal.width : r;
      const u=folded ? shoal.x : x,v=folded ? shoal.z : z;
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

function clump(folded,id,k,j,count,seed,anchor) {
  const t=k/4,theta=PI*2*j/count;
  const bearing=anchor[0]*.84+id*2.412;
  const height=anchor[3];
  const len=height*(.79+.48*seed);
  const bloom=id>7;
  const run=len*(t*(bloom?.45:1.22)+.11);
  const crown=bloom ? [.19,.59,1.,1.35,1.58][k] : [.18,.61,.847,.91,.88][k];
  const rise=len*crown-.14;
  const breadth=(bloom?[.037,.053,.084,.221,.028]:[.075,.171,.234,.153,.006])[k];
  const cross=len*breadth*sin(theta),depth=len*breadth*cos(theta)*(bloom?.51:.19);
  const radial=run+depth;
  folded.push(anchor[0]+radial*sin(bearing)+cross*cos(bearing),anchor[1]+rise-depth*.55,anchor[2]+radial*cos(bearing)-cross*sin(bearing));
}

function foreshore() {
  const leaves=[];
  let anchor;
  const vertices=[],indices=[],zones=[],folded=[];
  const random=noise(9182);
  beach((x,z,r,h,color,shoal)=>{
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
        const cut=r*(random()-.53)*.114;
        vertices.push(x+side*sin(a)+slant*k*r*.095,rise+cut,z+side*cos(a)*.84);
        if(shoal.leaf>0){
          clump(folded,shoal.leaf,k,j,count,color,anchor);
        } else {
          const scale=shoal.width/r,ht=shoal.height;
          const fracture=sin(j*3.83+color*12)*.138+cos(j*1.17+color*18.4)*.06;
          const shell=side*scale*[1.28,1.21,1.01,1.22,1.37][k];
          const u=shell*sin(a)+slant*k*shoal.width*.098;
          const v=shell*cos(a)*1.02+shell*.31*sin(a+color*6.28);
          const [fx,fz]=reefPoint(shoal,u,v);
          const upper=ht*(.93+fracture*.79+.22*sin(a+color*3.2)-.21*slant);
          const y=[-2.7,upper*.15-.63,.59*upper+.07,upper,ht*.94+.3*fracture][k];
          folded.push(fx,y+.36*cut,fz);
        }
        leaves.push(shoal.leaf>0?shoal.leaf:0);
        zones.push(color,k/4);
        if (k) {
          const a=start+(k-1)*count+j,b=start+(k-1)*count+(j+1)%count;
          indices.push(a,b,a+count,b,b+count,a+count);
        }
      }
    }
    for(let j=1;j<count-1;j++) indices.push(start+4*count,start+4*count+j,start+4*count+j+1);
    if(shoal.leaf===-9){
      const mid=[0,0,0,min(1.68,.6+shoal.height*.16)];
      for(let j=0;j<count;j++){
        for(let axis=0;axis<3;axis++)mid[axis]+=folded[(start+4*count+j)*3+axis]/count;
      }
      mid[1]-=.36*mid[3];
      anchor=mid;
    }
  });
  const geometry=new THREE.BufferGeometry();
  geometry.setIndex(indices);
  const shelf=new THREE.Float32BufferAttribute(folded,3);
  geometry.setAttribute('position',shelf);
  geometry.computeVertexNormals();
  geometry.setAttribute('foldedPlace',shelf);
  geometry.setAttribute('foldedNormal',geometry.attributes.normal);
  geometry.deleteAttribute('normal');
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(vertices,3));
  geometry.setAttribute('leaf',new THREE.Float32BufferAttribute(leaves,1));
  geometry.setAttribute('zone',new THREE.Float32BufferAttribute(zones,2));
  geometry.computeVertexNormals();
  return geometry;
}

const vertex=`
  uniform float horizon;
  attribute vec2 zone;
  attribute float leaf;
  varying float blade;
  uniform float seconds;
  attribute vec3 foldedPlace,foldedNormal;
  varying vec3 p,ridge;
  varying vec2 shade;
  void main(){
    p=horizon>.3?foldedPlace:position;
    ridge=horizon>.3?foldedNormal:normal;
    blade=horizon>.3?leaf:0.;
    shade=zone;
    if(blade>0.) {
      p.x+=.15*shade.y*shade.y*sin(seconds*2.1+p.z*.36+.6*leaf);
    }
    gl_Position=projectionMatrix*modelViewMatrix*vec4(p,1.);
  }
`;

const rock=`
  varying vec3 p,ridge;
  varying vec2 shade;
  uniform vec3 eye;
  varying float blade;
  uniform float seconds,reveal,flare,flash;
  uniform sampler2D stones,normalRock;
  void main(){
    vec2 uv=p.xz*.179+p.y*vec2(.067,.16);
    vec3 relief=texture2D(normalRock,uv).rgb-.5;
    vec3 chips=texture2D(stones,uv*1.41+.07*relief.xy).rgb;
    float salt=clamp((chips.r-.221)*8.,-.58,1.);
    vec3 facet=normalize(cross(dFdx(p),dFdy(p)));
    vec3 n=normalize(mix(normalize(ridge),facet*sign(dot(facet,ridge)),.51)+vec3(relief.r,0.,relief.g)*2.78);
    vec3 v=normalize(eye-p);
    vec3 sun=normalize(vec3(-.47,.45,-.63));
    float ndl=max(0.,dot(n,sun));
    float gloss=max(0.,dot(n,normalize(sun+v)));
    float rim=1.-max(0.,dot(n,v));
    float wet=1.-smoothstep(.46,2.14,p.y-.38*salt);
    float wave=sin(dot(p.xz,vec2(.38,1.51))-seconds*1.41+2.1*relief.z);
    float runoff=1.-smoothstep(.01,.21,abs(p.y-.055-.094*wave-.22*relief.b));
    float grit=smoothstep(.12,.63,salt);
    float sky=clamp(n.y*.59+.46,0.,1.);
    float fold=1.36*p.y+.49*p.x+.24*p.z+.79*salt;
    float seam=smoothstep(.58,.99,cos(fold*2.11+relief.z*1.4));
    float upper=smoothstep(.32,.94,n.y+salt*.26+.43*relief.x);
    vec3 basalt=mix(vec3(.021,.017,.033),vec3(.122,.066,.053),shade.x);
    basalt*=max(.24,1.+.85*salt-.55*seam);
    vec3 kelp=mix(vec3(.036,.074,.023),vec3(.263,.293,.043),grit);
    basalt=mix(basalt,kelp,upper*smoothstep(1.3,3.6,p.y+salt)*smoothstep(-.29,.32,relief.g+chips.r));
    vec3 body=basalt*(.62+.63*shade.y)*(.4+.76*sky+1.77*ndl);
    body+=vec3(.092,.162,.225)*rim*rim*(.2+.4*wet)*(.89+.45*salt);
    body+=vec3(.012,.057,.062)*(1.-sky)*(.66+.4*wet)*(.8+salt*.76);
    body+=vec3(1.31,.562,.081)*(.49+.28*flare)*(pow(gloss,14.)*.33+pow(gloss,56.)*(.28+.8*grit))*(.24+.76*wet);
    body+=vec3(.31,.139,.042)*ndl*grit*(.47+flash);
    body+=vec3(.065,.03,.012)*flare*(.33+.45*ndl);
    body+=vec3(.098,.19,.192)*runoff*(.63+.35*wave);
    if(blade>0.) {
      float veins=smoothstep(.11,.61,chips.r+.7*relief.g);
      vec3 petal=mix(vec3(.42,.075,.006),vec3(1.13,.119,.04),smoothstep(.38,.79,shade.y));
      petal=mix(petal,vec3(1.66,.716,.06),smoothstep(.75,1.,shade.y));
      vec3 leaf=mix(vec3(.008,.042,.007),vec3(.124,.289,.024),smoothstep(.06,.79,shade.y));
      leaf=mix(leaf,vec3(.28,.45,.058),.21*veins+.24*shade.x);
      body=mix(leaf,petal,step(7.5,blade))*(.61+.55*sky+.45*abs(dot(n,sun))+.29*flare);
      body+=vec3(.086,.156,.05)*grit*rim;
    }
    gl_FragColor=vec4(body*reveal,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

export function tidepools(kit,light) {
  const uniforms={...light,stones:{value:kit.textures?.acquire('basalt')},normalRock:{value:kit.textures?.acquire('basalt-relief')}};
  const mesh=new THREE.Mesh(scenery('tide-rocks',foreshore),new THREE.ShaderMaterial({uniforms,vertexShader:vertex,fragmentShader:rock}));
  mesh.userData.light=mesh.userData.crosses=mesh.userData.wades=true;
  mesh.frustumCulled=false;
  mesh.name='Sunset tide pools';
  mesh.raycast=()=>{};
  kit.root.add(mesh);
}
