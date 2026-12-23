import { prepareLayout, viewLocal } from './scene-view.js';
import { scenicAnchor, scenicDepth, scenicProfile } from './scenic-depth.js';
import * as THREE from 'three';
import { defaults, displayWindow } from '../eye.js';
import { scenery } from './scenery.js';
import { lighting, streetLight } from './kyoto-light.js';
import { reflections } from './mirror.js';
import { artwork } from './artwork.js';
import { architecture as materials } from './architecture.js';
import { rainLevel } from './kyoto-contact.js';
import { lampUniforms, weather } from './kyoto-rain.js';
import { rainChain, streetHeight, streetPoint } from './kyoto-site.js';
import { instanceRange, layers, ownMaterial } from './crossing.js';

const finish = `
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
`;

const depthShift = '.64';
const wetFilm = .07;
const depth = `
  gl_Position.z=mix(gl_Position.z,gl_Position.w,${depthShift});
`;

const bend=53;
const perspective=`
  uniform vec4 vista;
  vec4 street(vec3 p){
    float distanceBack=dot(p.xz,vista.xy);
    p.xz+=vista.xy*(vista.w*distanceBack);
    p.y*=vista.z>0. ? ${streetHeight} : 1.;
    return vec4(p,1.+vista.z*distanceBack);
  }
`;

const atmosphere = `
  uniform vec3 viewer;
  uniform vec4 vista;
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
    vec3 dusk=mix(vec3(.075,.109,.198),vec3(.135,.194,.287),mist);
    float valley=smoothstep(88.,215.,range);
    dusk+=valley*vec3(.072,.066,.098);
    density=clamp(density*(.78+.78*valley),0.,.86);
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
      float skyLight=1.;
      if(kind<1.5 || (kind>=3.5 && kind<5.5)) skyLight=exposure(p);
      float grainy=fleck((p.xz+p.y)*2.63).g;
      float temple=smoothstep(139.,155.,-p.z);
      if(kind<.5) skyLight*=1.-.72*temple;
      vec3 bounce=localLight+vec3(.14,.043,.012)*exp(-.21*abs(p.y-8.))*(.25+.75*grainy);
      float shrine=step(.001,vista.z)*smoothstep(108.,161.,-p.z);
      bounce+=vec3(.28,.073,.011)*shrine*(1.-.81*temple)*(.58+.6*grainy)*ink.r;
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
        float sheen=.057+.41*rim+resolved*strip*.32+.24*crown+1.48*shine;
        sheen=mix(sheen,.025+.11*rim+.32*sheen+.16*sky*sky,temple);
        float alley=smoothstep(27.,71.,-p.z)*(1.-temple);
        c+=wet*sheen*(1.-.71*alley);
        c*=1.-.31*alley;
        c+=vec3(.053,.125,.186)*sky*skyLight*(.41*alley+.93*temple)*(.34+.66*rim);
        c+=vec3(.49,.197,.053)*skyLight*shrine*pow(1.-min(1.,abs(n.y)),5.);
        c=c*occlusion+bounce*(.33+.61*max(0.,-n.y))*(.62+.45*arc);
        c+=localLight*temple*(.23+.57*rim)*(.55+.45*grainy);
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
      } else if(kind<6.5){
        vec2 q=vec2(coord.x,coord.y+.56*clock);
        vec2 stream=fleck(q*vec2(5.,19.)+p.x).rg;
        float glint=pow(stream.r,4.)*(.5+.5*cos(21.*q.y));
        c=ink*(.22+rim+.74*stream.g)+bounce*(.44+glint)+vec3(.62,.78,1.)*glint;
      } else {
        vec2 grove=fleck(p.xz*.39+p.y*.54).rg;
        c=ink*(.36+.64*sky)*(.58+.49*grove.x+.58*grainy);
        c+=vec3(.18,.058,.017)*smoothstep(.54,.91,grove.y+.28*(grainy-.5))*sky;
      }
      vec3 air=veil(c,p);
      if(kind>6.5) air=mix(c,air,.69);
      gl_FragColor=vec4(air,1.);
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
  const positions=[],pigments=[],surfaces=[],coords=[],indices=[],indirect=[];
  function face(kind,color,points,uv,light) {
    const first=surfaces.length;
    const w=kind===0 ? Math.hypot(...points[1].map((v,i)=>v-points[0][i])) : 1;
    const h=kind===0 ? Math.hypot(...points.at(-1).map((v,i)=>v-points[0][i])) : 1;
    if(kind===1 || (kind===0 && h>.33 && w>1)) env.light.solid(points);
    if(light) indirect.push([first,points,light]);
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
  for(const [first,points,light] of indirect){
    for(let i=0;i<points.length;i++) spill.set(light(points[i]),3*(first+i));
  }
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
      const ridges=9*Math.sin(4*a+layer*3.5)+5.9*Math.cos(11*a+layer*.93)+3.57*Math.sin(27*a-layer);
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
      ${scenicProfile}
      attribute vec3 ridge;
      uniform vec4 horizon;
      vec4 street(vec3 p,vec4 profile){
        float shift=profile.z*max(0.,dot(p.xz,profile.xy)-profile.w);
        p.xz+=profile.xy*(profile.w*shift);
        return vec4(p,1.+shift);
      }
      varying vec3 p,terrain;
      void main(){
        terrain=ridge;
        p=position;
        if(vista.z>0. && ridge.x==0.){
          float side=smoothstep(.36,.78,abs(p.x)/length(p.xz));
          p.xz*=1.-side*.53*(1.-ridge.y);
        }
        gl_Position=projectionMatrix*modelViewMatrix*scenicPoint(street(p,horizon));
        gl_Position.z=mix(gl_Position.z,gl_Position.w,vista.z>0. ? .771 : .64);
      }
    `,
    fragmentShader:`
      varying vec3 p,terrain;
      ${atmosphere}
      void main(){
        if(dot(p.xz,vista.z>0.?viewer.xz:-vista.xy)>0.) discard;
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
          float canopy=smoothstep(.39,.79,maple.r+.52*(grove-.5)+.19*(copse.g-.5));
          vec3 gold=mix(vec3(.15,.024,.027),vec3(.41,.166,.036),maple.g*maple.g);
          c+=gold*canopy*(.09+.44*grove)*exp(-1.91*ridge);
          c*=.67+.54*grove+.24*copse.r;
          c+=vec3(.046,.018,.014)*ridge*.33;
          fog*=vec3(.79,.83,.88);
          c*=1.-.08*ridge;
          mist*=.66+.13*ridge;
          float range=length(p.xz);
          float distanceHaze=1.-exp(-.0034*max(0.,range-115.));
          float gap=exp(-.57*abs(p.x/max(1.,range)+.23));
          vec3 haze=mix(vec3(.122,.174,.28),vec3(.219,.219,.339),gap*gap);
          float veil=.46+.32*cloud.x+.42*plume;
          c=mix(c,haze,clamp(.16+.78*distanceHaze*veil,.0,.89));
          float trees=smoothstep(.28,.83,grove+.35*copse.r);
          float margin=smoothstep(.66,.997,terrain.y);
          float along=atan(p.x,-p.z)*range;
          vec2 forestUV=vec2(along*.74,p.y*.43);
          float stagger=fract(sin(floor(forestUV.x)+34.*ridge)*98.16);
          float tip=.86+stagger*.13;
          float spine=abs(fract(forestUV.x)-.5);
          float fir=1.-smoothstep(.12,.46,spine+(.42+.23*stagger)*smoothstep(tip-.16,tip,terrain.y));
          float serration=(.36+.64*fir)*(.67+.52*copse.g);
          c=mix(c,vec3(.018,.045,.078)*(.57+1.79*stagger),serration*margin*.46*(1.-.7*distanceHaze));
          if(terrain.y>.961+serration*.043 && ridge<1.1)discard;
          c=mix(c,c*.71+vec3(.004,.018,.029),.49*trees*(1.-distanceHaze));
          c+=vec3(.085,.068,.086)*margin*gap*gap*distanceHaze*(.26+.6*trees);
          c+=vec3(.088,.044,.015)*trees*margin*(1.-distanceHaze)*canopy;
          float separation=(1.-smoothstep(33.,107.,p.y))*(1.-smoothstep(0.,1.8,ridge));
          fog=mix(fog,vec3(.253,.253,.369),separation*.87);
          c=mix(c,vec3(.101,.174,.292)+.05*cloud.x,separation*.58);
        }
        c=mix(c,fog,.68*mist+.23*valley*plume);
        if(vista.z>0.) {
          vec3 apron=mix(vec3(.077,.137,.212),vec3(.192,.193,.303),.32*ridge+.11*cloud.g);
          float air=(1.-smoothstep(.39,.99,terrain.y));
          c=mix(c,apron,.49*air);
          float warm=exp(-.00024*pow(abs(p.x+61.),2.));
          c+=vec3(.158,.047,.012)*warm*air*(.26+.71*plume);
        }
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
  const vista=new THREE.Vector4(0,-1,0,0);
  const horizon=new THREE.Vector4(0,-1,0,bend);
  function add(name,mesh,reflected=false) {
    mesh.name=name;
    mesh.raycast=()=>{};
    mesh.userData.light=true;
    if(reflected) mesh.layers.enable(reflections);
    kit.root.add(mesh);
    return mesh;
  }
  function aloft(name,mesh,count) {
    const part=new THREE.InstancedMesh(mesh.geometry,ownMaterial(mesh.material),0);
    for(const placement of ['instanceMatrix','instanceColor']) part[placement]=instanceRange(mesh[placement],0,count);
    Object.assign(part,{name,count,frustumCulled:false,raycast(){}});
    Object.assign(part.userData,{light:true,crosses:true});
    kit.prepareView?.(()=>{ part.visible=!displayWindow(kit.phase.config); });
    mesh.add(part);
  }
  const uniforms={...scenicDepth(kit),court:{value:null},roofs:{value:null},viewer:{value:viewer},vista:{value:vista},horizon:{value:horizon},clock:kit.phase.time,grain:{value:kit.textures?.acquire('grain') ?? null}};
  const tint=kit.style==='holographic' ? 'cool' : 'warm';
  const env={add,aloft,instances,tint,uniforms,lights,random,depth,rainLevel,atmosphere,finish,perspective,bend,light:streetLight(uniforms),glows:[]};
  kit.weather=uniforms.relief.value;
  Object.assign(kit.phase,{depthShift:Number(depthShift),ground:wetFilm});
  foothills(env);
  const batch=architecture(env);
  const [tower,temple]=artwork.merchantQuarter(batch,env);
  const [chainX,chainY,chainZ]=rainChain(-1,1);
  artwork.autumn(materials,batch,env);
  const lamps=lampUniforms(kit,lights);
  weather(kit,env,lamps);
  kit.root.getObjectByName('Chochin haloes').renderOrder=layers.held;
  if(!tower.geometry.boundingBox) tower.geometry.computeBoundingBox();
  const bounds=tower.geometry.boundingBox;
  const finial=bounds.getCenter(new THREE.Vector3());
  finial.y=bounds.max.y;
  if(!temple.geometry.boundingBox) temple.geometry.computeBoundingBox();
  const grove=temple.geometry.boundingBox.getCenter(new THREE.Vector3());
  const distance=-finial.z;
  const towerHeight=1.31;
  function frameTower(){
    const {config={},reservedTop,passes}=kit.phase;
    const {nearMm,farMm}=passes[0];
    const seated=config.tabletop||config.seat;
    const manual=kit.phase.config ? null : passes[0].camera;
    const y=(config.seat?.y??config.eyeY??manual?.position.y??defaults.eyeY)+(seated?40:0);
    const z=Math.max(100,(config.seat?.z??config.eyeZ??manual?.position.z??defaults.eyeZ)-(seated?32:0));
    const a=manual ? -manual.rotation.x : ((config.angle??defaults.angle)-90)*Math.PI/180;
    const s=Math.sin(a),c=Math.cos(a);
    const m=kit.root.matrixWorld.elements;
    const height=towerHeight*finial.y*m[5];
    let ceiling=farMm-(reservedTop||0)-1.4;
    if(!seated){
      const shift=(distance-bend)*horizon.z;
      const top=m[13]+height/(1+shift);
      const back=m[14]-m[5]*(distance+bend*shift)/(1+shift);
      const projection=(top*z-back*y)/((y-top)*s+(z-back)*c);
      const half=(farMm-nearMm)*.5;
      const excess=(projection-nearMm)/half-1.84;
      if(excess<=0) return;
      ceiling=nearMm+half*(1.84+.13*excess/(.13+excess));
    }
    const vertical=z+ceiling*s,forward=ceiling*c-y;
    const start=ceiling*(y*s+z*c)-vertical*m[13]-forward*m[14];
    const slope=forward*m[5];
    const rise=vertical*height-slope*distance-start;
    if(rise<=(distance-bend)*horizon.z*(start+slope*bend)) return;
    const limit=seated ? .026 : .0411;
    const room=d=>(distance-d)*(start+slope*d);
    if(room(bend)*limit<rise){
      let lo=16,hi=bend;
      for(let i=0;i<12;i++){
        const d=(lo+hi)/2;
        if(room(d)*limit<rise) hi=d;
        else lo=d;
      }
      horizon.w=lo;
    }
    const space=room(horizon.w);
    if(space>0) horizon.z=THREE.MathUtils.clamp(rise/space,.0111,.0411);
  }
  const source=new THREE.Vector3();
  const support=new THREE.Vector4(),base=new THREE.Vector3();
  const corner=new THREE.Vector4(),glass=new THREE.Vector3(),fold=new THREE.Vector3();
  function clearance(node){
    const {config}=kit.phase,lift=uniforms.scenicLift.value;
    const tilt=((config?.angle??defaults.angle)-90)*Math.PI/180;
    const yaw=kit.root.rotation.y;
    glass.set(Math.sin(yaw),-Math.tan(tilt),-Math.cos(yaw));
    viewLocal(kit, fold.set(0,0,0));
    const eye=lift.x*glass.x+lift.y*glass.y+lift.z*glass.z-lift.w*fold.dot(glass);
    if(!(eye<0)) return 0;
    const box=node.geometry.boundingBox;
    let nearest=Infinity;
    for(let i=0;i<8;i++){
      const x=i&1?box.max.x:box.min.x,y=i&2?box.max.y:box.min.y,z=i&4?box.max.z:box.min.z;
      const back=x*vista.x+z*vista.y;
      corner.set(x+vista.x*vista.w*back,y*streetHeight,z+vista.y*vista.w*back,1+vista.z*back).applyMatrix4(node.matrix);
      nearest=Math.min(nearest,(corner.x*glass.x+corner.y*glass.y+corner.z*glass.z)/corner.w-fold.dot(glass));
    }
    return nearest*lift.w/-eye;
  }
  function footing(node){
    const box=node.geometry.boundingBox;
    return box.getCenter(base).setY(box.min.y);
  }
  function locate(index,node,x,y,z,reach=1){
    streetPoint(source.set(x,y,z).multiplyScalar(reach),vista);
    kit.soundAt(index,node,source.x,source.y,source.z);
  }
  prepareLayout(kit,(eye,live)=>{
    viewer.copy(live);
    const folded=kit.phase.folded;
    const yaw=folded ? kit.root.rotation.y : 0;
    horizon.set(Math.sin(yaw),-Math.cos(yaw),folded ? .0111 : 0,bend);
    tower.frustumCulled=temple.frustumCulled=!folded;
    if(folded && kit.phase.passes?.[0]?.farMm>0) frameTower();
    const shift=horizon.z*(distance-horizon.w);
    const viewOnly=folded&&!kit.phase.config;
    const layout=viewOnly ? .0111*(distance-bend) : shift;
    const slope=Math.min(0.00585,.56*layout/distance);
    const size=(1+slope*distance)/(1+layout);
    const advance=(1+(viewOnly?bend:horizon.w)*layout/distance)*size-1;
    const radius=Math.max(.01,Math.hypot(eye.x,eye.z));
    const dx=folded?horizon.x:-eye.x/radius,dz=folded?horizon.y:-eye.z/radius;
    vista.set(dx,dz,slope,advance);
    function model(node,d,span,rise,x=0) {
      if(!folded){
        node.position.set(0,0,0);
        node.scale.set(1,1,1);
        node.userData.recession=1;
        return;
      }
      node.position.set(x,0,0);
      const t=horizon.z*(d-horizon.w);
      const k=(1+slope*d)/(1+t);
      const facing=THREE.MathUtils.smoothstep(-vista.y,.24,.84);
      const depth=THREE.MathUtils.lerp(1,k*k/(1+advance),facing);
      node.scale.set(span*k,rise*k/streetHeight,depth);
      node.position.z=facing*(depth*d*(1+advance)/(1+slope*d)-(d+horizon.w*t)/(1+t));
      node.updateMatrix();
      const ground=footing(node);
      const back=ground.x*vista.x+ground.z*vista.y;
      support.set(ground.x+vista.x*advance*back,ground.y*streetHeight,ground.z+vista.y*advance*back,1+slope*back).applyMatrix4(node.matrix);
      node.userData.recession=scenicAnchor(uniforms,node,support,clearance(node));
    }
    model(tower,distance,1.46,towerHeight,-2.8);
    model(temple,-grove.z,1.48,1);
    tower.visible=dx*(finial.x*tower.scale.x+tower.position.x)+dz*finial.z>-32;
    const bearing=dx*grove.x*temple.scale.x+dz*grove.z;
    temple.visible=bearing>-32;
    if(kit.soundAt){
      locate(0,temple,grove.x,grove.y,grove.z,temple.visible ? 1 : -32/bearing);
      locate(1,kit.root,chainX,chainY,chainZ);
    }
  });
  return {perspective,depth,vista:uniforms.vista,add,uniforms,finish,light:env.light,lamps};
}
