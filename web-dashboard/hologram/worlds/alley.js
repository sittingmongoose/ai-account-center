import * as THREE from 'three';
import { scenery } from './scenery.js';
import { lighting, streetLight } from './kyoto-light.js';
import { reflections } from './mirror.js';
import { merchantQuarter } from './kyoto-machiya.js';
import { autumn } from './kyoto-maples.js';
import { weather } from './kyoto-rain.js';

const finish = `
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
`;

const depth = `
  gl_Position.z=mix(gl_Position.z,gl_Position.w,.64);
`;

const bend=53;
const perspective=`
  uniform vec3 vista;
  vec4 street(vec3 p){
    float recession=vista.z*max(0.,dot(p.xz,vista.xy)-${bend}.);
    p.xz+=vista.xy*(${bend}.*recession);
    return vec4(p,1.+recession);
  }
`;

const atmosphere = `
  uniform vec3 viewer;
  uniform vec3 vista;
  uniform float clock;
  uniform sampler2D grain;
  ${lighting}
  vec3 veil(vec3 color,vec3 p) {
    float range=length(p.xz);
    float layer=1.-exp(-.0046*max(0.,range-23.));
    vec2 uv=vec2(p.x+.32*p.z,p.y-.039*p.z);
    vec2 bank=fleck(uv*vec2(.034,.112)+vec2(clock*.042,0.)).rg;
    float mist=1.-smoothstep(4.,43.,p.y+19.*(bank.x-.5));
    float density=layer*(.64+.32*mist+.13*bank.y);
    vec3 dusk=mix(vec3(.065,.113,.213),vec3(.159,.194,.292),mist);
    vec3 glow=vec3(.093,.039,.014)*mist*exp(-.013*abs(range-92.));
    return mix(color,dusk+glow,density);
  }
`;

function architecture(env) {
  const vertexShader = perspective+`
    attribute vec3 pigment,lamplight;
    attribute float surface;
    varying vec3 p,ink,localLight;
    varying vec2 coord;
    varying float kind;
    void main(){
      coord=uv;
      p=position;
      kind=surface;
      ink=pigment;
      localLight=lamplight;
      gl_Position=projectionMatrix*modelViewMatrix*street(p);
      ${depth}
    }
  `;
  const fragmentShader = `
    varying vec3 p,ink,localLight;
    varying vec2 coord;
    varying float kind;
    ${atmosphere}
    float seam(float x,float width){
      float pixel=max(.008,fwidth(x));
      float mark=1.-smoothstep(width,width+min(.32,pixel),abs(fract(x+.5)-.5));
      return mix(mark,width*2.,smoothstep(.35,.95,pixel));
    }
    void main(){
      vec3 n=normalize(cross(dFdx(p),dFdy(p)));
      vec3 v=normalize(viewer-p);
      float sky=max(0.,dot(n,vec3(-.42,.81,.4)));
      float rim=pow(1.-clamp(dot(v,n),0.,1.),3.);
      float skyLight=exposure(p);
      float grainy=fleck((p.xz+p.y)*2.63).g;
      vec3 bounce=localLight+vec3(.14,.043,.012)*exp(-.21*abs(p.y-8.))*(.25+.75*grainy);
      float shrine=step(.001,vista.z)*smoothstep(108.,161.,-p.z);
      bounce+=vec3(.28,.073,.011)*shrine*(.58+.6*grainy)*ink.r;
      vec3 c=ink*(vec3(.11,.145,.225)+sky*(.14+.86*skyLight)*vec3(.59,.79,1.21));
      if(kind<.5){
        vec2 timber=coord+vec2(p.z*.017,p.x*.011);
        float grainWarp=fleck(timber*vec2(.36,.88)).x;
        timber.y+=.105*grainWarp+.017*sin(3.1*timber.x+6.*grainWarp);
        vec2 fibre=fleck(timber*vec2(.91,16.)).rg;
        float knot=.5+.5*sin(63.*timber.y+7.*grainWarp+2.*fibre.y);
        float wood=.45+.56*fibre.x+.66*grainWarp+.24*knot*(1.-smoothstep(.022,.11,fwidth(timber.y)));
        c=(c+(.19+ink*2.4)*bounce)*wood;
        c+=vec3(.055,.079,.123)*rim*(.18+.82*skyLight)*(.25+fibre.y);
      } else if(kind<1.5){
        vec2 tile=coord*vec2(1.22,.94);
        vec2 pix=fwidth(tile);
        float roll=fract(tile.x+.5)-.5;
        float arc=exp(-39.*roll*roll);
        float lap=fract(tile.y);
        float chip=fleck(floor(tile+vec2(.5,0.))).b;
        float resolved=1.-smoothstep(.28,.94,pix.x);
        float lip=seam(tile.y,.039);
        float crown=seam(tile.y-.094,.012);
        vec3 along=dFdx(p)*dFdy(tile.y)-dFdy(p)*dFdx(tile.y);
        vec3 tangent=along/max(.00001,length(along));
        vec3 glazed=normalize(n+resolved*tangent*(roll*arc*14.-.21*roll));
        float shine=pow(max(0.,dot(glazed,normalize(v+vec3(-.52,1.,.49)))),25.);
        float strip=exp(-94.*(roll+.078)*(roll+.078));
        float occlusion=(1.-.61*lip)*(1.-.53*resolved*exp(-190.*pow(abs(abs(roll)-.18),2.)));
        vec3 wet=vec3(.19,.322,.49)*(.13+.87*skyLight)*max(0.,n.y);
        c*=.54+.37*grainy+.29*chip+.21*lap;
        c+=wet*(.057+.41*rim+resolved*strip*.32+.24*crown+1.48*shine);
        c=c*occlusion+bounce*(.33+.61*max(0.,-n.y))*(.62+.45*arc);
      } else if(kind<2.5){
        vec2 q=coord;
        float slat=max(seam(q.x*4.,.046),seam(q.y*5.,.037));
        float shade=max(seam(q.x*4.-.085,.12),seam(q.y*5.+.1,.12));
        vec2 edge=min(q,1.-q);
        float wall=smoothstep(0.,.18,min(edge.x,edge.y));
        vec2 paper=fleck(q*vec2(3.,4.)+floor(p.z*.019)).rg;
        float light=exp(-5.*dot(q-vec2(.43,.4),q-vec2(.43,.4)));
        float shadow=.32+.68*smoothstep(.09,.81,paper.x*.64+.36*paper.y+.26*light);
        c=ink*(.44+1.05*light)*shadow*(.59+.41*wall)*(.82+.36*grainy)*(1.-slat*.86)*(1.-shade*.25);
        c+=ink*shrine*(.11+.35*light)*(1.-.78*slat);
      } else if(kind<3.5){
        float rib=mix(pow(.5+.5*cos(42.*p.y),3.),.3125,smoothstep(.05,.14,fwidth(p.y)));
        float seal=length(vec2((coord.x-.5)*5.,coord.y-.52));
        float stamp=1.-smoothstep(.016,.031+fwidth(seal),abs(seal-.16));
        c=ink*(1.-.48*rim)*(.84+.35*grainy-.28*rib-.6*stamp);
      } else if(kind<4.5){
        float folds=.74+.24*cos(13.*coord.x);
        float crest=length(coord-vec2(.5,.65));
        c=(c+bounce*.45)*folds;
        c+=vec3(.53,.39,.2)*(1.-smoothstep(.014,.027+fwidth(crest),abs(crest-.19)));
      } else if(kind<5.5){
        c*=.57+.75*grainy;
        c+=bounce*(.41+ink)+vec3(.12,.15,.19)*rim*(.21+.79*skyLight);
      } else {
        vec2 q=vec2(coord.x,coord.y+.56*clock);
        vec2 stream=fleck(q*vec2(5.,19.)+p.x).rg;
        float glint=pow(stream.r,4.)*(.5+.5*cos(21.*q.y));
        c=ink*(.22+rim+.74*stream.g)+bounce*(.44+glint)+vec3(.62,.78,1.)*glint;
      }
      if(dot(p.xz,normalize(viewer.xz))>32.) discard;
      gl_FragColor=vec4(veil(c,p),1.);
      ${finish}
    }
  `;
  const material = new THREE.ShaderMaterial({
    uniforms:env.uniforms,vertexShader,fragmentShader,side:THREE.DoubleSide,
  });
  material.addEventListener('dispose',env.light.dispose);
  return (name,build,variant=env.tint)=>{
    const geometry=scenery('kyoto/'+name+'/'+variant,()=>structure(env,build));
    return env.add(name,new THREE.Mesh(geometry,material),true);
  };
}

function structure(env,build){
  const positions=[],pigments=[],surfaces=[],coords=[],indices=[];
  function face(kind,color,points,uv) {
    const first=surfaces.length;
    const w=kind===0 ? Math.hypot(...points[1].map((v,i)=>v-points[0][i])) : 1;
    const h=kind===0 ? Math.hypot(...points.at(-1).map((v,i)=>v-points[0][i])) : 1;
    if(kind===1 || (kind===0 && h>.33 && w>1)) env.light.solid(points);
    for(let i=0;i<points.length;i++) {
      positions.push(...points[i]);
      pigments.push(...color);
      surfaces.push(kind);
      coords.push(...(uv?.[i] ?? [i===1||i===2 ? w : 0,i>1 ? h : 0]));
      if(i>1) indices.push(first,first+i-1,first+i);
    }
  }
  build(face);
  const g=new THREE.BufferGeometry();
  for(const [key,data,size] of [['position',positions,3],['pigment',pigments,3],['surface',surfaces,1],['uv',coords,2]]) {
    g.setAttribute(key,new THREE.Float32BufferAttribute(data,size));
  }
  const spill=new Float32Array(positions.length);
  for(const [x,y,z,tint] of env.glows){
    for(let j=0;j<positions.length;j+=3){
      const dz=positions[j+2]-z;
      if(Math.abs(dz)>16) continue;
      const dx=positions[j]-x,dy=positions[j+1]-y;
      const distance=dx*dx+dy*dy+dz*dz;
      if(distance>=256) continue;
      const strength=(1-distance/256)**2*4.8/(distance+5);
      for(let k=0;k<3;k++) spill[j+k]+=strength*tint[k];
    }
  }
  g.setAttribute('lamplight',new THREE.Float32BufferAttribute(spill,3));
  g.setIndex(indices);
  return g;
}

function instances(key,geometry,material,count,populate){
  let mesh;
  const layout=scenery(key,()=>{
    mesh=new THREE.InstancedMesh(geometry,material,count);
    populate(mesh);
    mesh.computeBoundingSphere();
    const data=new THREE.BufferGeometry();
    data.boundingSphere=mesh.boundingSphere;
    for(const name of ['instanceMatrix','instanceColor']){
      const attr=mesh[name];
      if(attr) data.setAttribute(name,new THREE.BufferAttribute(attr.array,attr.itemSize));
    }
    return data;
  });
  if(mesh) return mesh;
  mesh=new THREE.InstancedMesh(geometry,material,0);
  for(const [name,attr] of Object.entries(layout.attributes)){
    mesh[name]=new THREE.InstancedBufferAttribute(attr.array,attr.itemSize);
  }
  mesh.count=mesh.instanceMatrix.count;
  mesh.boundingSphere=layout.boundingSphere;
  return mesh;
}

function ridges(env) {
  const positions=[],tones=[],indices=[];
  for(const [layer,r] of [184,271,385,535].entries()){
    const n=416;
    const base=positions.length/3;
    for(let i=0;i<n;i++){
      const a=i*2*Math.PI/n;
      const slope=3.1*a+layer*2.1;
      const ridges=7*Math.sin(4*a+layer*3.5)+4*Math.cos(11*a+layer*.93)+2*Math.sin(27*a-layer);
      const h=17+layer*13+ridges+Math.sin(61*a)+env.random()*2.3;
      const radius=r+12*Math.sin(6*a+layer)+3*Math.sin(19*a);
      for(const t of [0,1]){
        const d=radius-(1-t)*41;
        positions.push(d*Math.sin(a),t ? h : -3,-d*Math.cos(a));
        tones.push(layer,t,.5+.37*Math.sin(slope+Math.sin(15*a))+.13*env.random());
      }
      const j=base+2*i,k=base+2*((i+1)%n);
      indices.push(j,k,j+1,k,k+1,j+1);
    }
  }
  const geometry=new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
  geometry.setAttribute('ridge',new THREE.Float32BufferAttribute(tones,3));
  geometry.setIndex(indices);
  return geometry;
}

function foothills(env) {
  const geometry=scenery('kyoto-hills',()=>ridges(env));
  env.add('Mist over Higashiyama',new THREE.Mesh(geometry,new THREE.ShaderMaterial({
    uniforms:env.uniforms,side:THREE.DoubleSide,
    vertexShader:perspective+`
      attribute vec3 ridge;
      varying vec3 p,terrain;
      void main(){
        terrain=ridge;
        p=position;
        if(vista.z>0. && ridge.x==0.){
          float side=smoothstep(.36,.78,abs(p.x)/length(p.xz));
          p.xz*=1.-side*.53*(1.-ridge.y);
        }
        gl_Position=projectionMatrix*modelViewMatrix*street(p);
        ${depth}
      }
    `,
    fragmentShader:`
      varying vec3 p,terrain;
      ${atmosphere}
      void main(){
        if(dot(p.xz,viewer.xz)>0.) discard;
        vec2 uv=vec2(p.x+.37*p.z,p.y);
        float ridge=terrain.x;
        vec2 slope=normalize(p.xz)*(179.+ridge*87.+terrain.y*52.);
        vec3 copse=fleck(slope*1.4).rgb;
        float grove=.57*fleck(slope*.33).r+.43*copse.b;
        vec2 cloud=fleck(uv*vec2(.019,.079)+vec2(clock*.046,ridge)).rg;
        float plume=fleck(uv*vec2(.054,.154)+vec2(clock*.073,cloud.x)).g;
        float mist=1.-smoothstep(.26,1.03,terrain.y+.43*(plume-.5)+.49*(cloud.x-.5));
        float valley=1.-smoothstep(.06,.39,abs(terrain.y-.51+.29*(cloud.y-.5)));
        vec3 cedars=vec3(.016,.035,.071)*(.45+.43*grove+terrain.z);
        vec3 c=mix(cedars,vec3(.127,.174,.353),.286*ridge);
        vec3 fog=mix(vec3(.149,.205,.314),vec3(.247,.242,.365),cloud.y);
        if(vista.z>0.){
          vec2 maple=fleck(slope*.119+.36*grove).rg;
          float canopy=smoothstep(.41,.87,maple.r+.52*(grove-.5)+.19*(copse.g-.5));
          vec3 gold=mix(vec3(.15,.024,.027),vec3(.41,.166,.036),maple.g*maple.g);
          c+=gold*canopy*(.13+.91*grove)*exp(-1.61*ridge);
          c*=.67+.54*grove+.24*copse.r;
          c+=vec3(.046,.018,.014)*ridge*.33;
          mist*=.74+.22*ridge;
        }
        c=mix(c,fog,.62*mist+.19*valley*plume);
        if(vista.z>0.) c=mix(vec3(.136,.168,.258),c,smoothstep(0.,4.,p.y));
        gl_FragColor=vec4(c,1.);
        ${finish}
      }
    `,
  })));
}

export function alley(kit,lights) {
  let seed=7531;
  const random=()=> (seed=seed*16807%2147483647)/2147483647;
  const viewer=new THREE.Vector3(-13,51,149);
  const vista=new THREE.Vector3(0,-1,0);
  function add(name,mesh,reflected=false) {
    mesh.name=name;
    mesh.raycast=()=>{};
    mesh.userData.light=true;
    if(reflected) mesh.layers.enable(reflections);
    kit.root.add(mesh);
    return mesh;
  }
  const uniforms={viewer:{value:viewer},vista:{value:vista},clock:kit.phase.time,grain:{value:kit.textures?.acquire('grain') ?? null}};
  const tint=kit.style==='holographic' ? 'cool' : 'warm';
  const env={add,instances,tint,uniforms,random,depth,atmosphere,finish,perspective,bend,light:streetLight(uniforms),glows:[]};
  foothills(env);
  const batch=architecture(env);
  const [tower,temple]=merchantQuarter(batch,env);
  autumn(batch,env);
  weather(kit,env,lights);
  if(!tower.geometry.boundingBox) tower.geometry.computeBoundingBox();
  const bounds=tower.geometry.boundingBox;
  const finial=bounds.getCenter(new THREE.Vector3());
  finial.y=bounds.max.y;
  const clip=new THREE.Matrix4(),tip=new THREE.Vector4(),pivot=new THREE.Vector4();
  function frameTower(camera){
    const distance=finial.x*vista.x+finial.z*vista.y-bend;
    if(distance<=0) return;
    tower.updateWorldMatrix(false,false);
    clip.multiplyMatrices(camera.projectionMatrix,camera.matrixWorldInverse).multiply(tower.matrixWorld);
    pivot.set(bend*vista.x,0,bend*vista.y,1).applyMatrix4(clip);
    tip.copy(finial).applyMatrix4(clip).addScaledVector(pivot,distance*vista.z);
    const excess=tip.y/tip.w-.84;
    if(excess<=0) return;
    const limit=.84+.13*excess/(.13+excess);
    const clearance=limit*pivot.w-pivot.y;
    if(clearance>0) vista.z+=Math.min(.03,(tip.y-limit*tip.w)/(distance*clearance));
  }
  kit.prepareView(eye=>{
    viewer.copy(eye);
    const folded=kit.phase.folded;
    const yaw=folded ? kit.root.rotation.y : 0;
    vista.set(Math.sin(yaw),-Math.cos(yaw),folded ? .0111 : 0);
    tower.scale.set(folded ? 1.46 : 1,folded ? 1.31 : 1,1);
    tower.position.x=folded ? -2.8 : 0;
    temple.scale.x=folded ? 1.48 : 1;
    tower.frustumCulled=temple.frustumCulled=!folded;
    const camera=kit.phase.passes?.[0]?.camera;
    if(folded && camera) frameTower(camera);
  });
}
