import { scenicProfile } from './scenic-depth.js';
import * as THREE from 'three';
import { rainLevel } from './kyoto-contact.js';
import { courtLight, coveredLight, pavingLight } from './kyoto-light.js';
import { artwork } from './artwork.js';
import { mirrorSampler } from './mirror.js';
import { parasolDrop, parasolRibs, parasols, parasolTilt, ribEnd } from './kyoto-site.js';
import { columns, eyeRoom, raindrops, splashGround } from './raindrops.js';
import { instanceRange, layers } from './crossing.js';
import { shaderFloat } from './motion-phase.js';
import { windowPass } from './scene-view.js';

const siteScale=.46, sky={left:-29,right:29,back:-25,front:38}, storeys=2, tall=76, unglazed=1e6;
const breeze=[.34,.14], gusts=[.06,.03];
const lean=breeze.map((slope,i)=>(slope+.5*gusts[i])*siteScale);

export const downpour=`
  vec3 noiseAt(vec2 p){
    vec3 a=fract(p.xyx*vec3(.1031,.103,.0973));
    a+=dot(a,a.yzx+33.33);
    return fract((a.xxy+a.yzz)*a.zyx);
  }
  float cycle(vec2 cell,float time){
    vec3 seed=noiseAt(cell+.67);
    return time*(.81+seed.z*.36)+seed.x;
  }
  vec3 drizzle(vec2 cell,float phase,float upcoming){
    vec2 site=noiseAt(cell+(floor(phase)+upcoming)*3.42).xy*.56+.22;
    return vec3(site,fract(phase));
  }
  vec3 wind(vec2 p,float time,float j){
    float w=.08*p.y+.05*p.x+time;
    return vec3(${breeze[0]}+.055*sin(w)+${gusts[0]}*j,1.,${breeze[1]}+.028*cos(w)+${gusts[1]}*j);
  }
  vec2 channels(vec2 p){
    float race=(1.-smoothstep(2.57,3.02,abs(p.y-19.)))*(1.-smoothstep(8.5,14.,abs(p.x+1.)));
    float drain=(1.-smoothstep(.56,.88,abs(abs(p.x)-38.1)))*smoothstep(-15.,-4.,p.y)*(1.-smoothstep(21.,30.,p.y));
    return vec2(drain,race);
  }
`;

export const strike=`
      vec4 strike(vec2 cell,float time,float life,float aa,float water,float wake){
        vec2 id=floor(cell),fc=fract(cell);
        float phase=cycle(id,time),age=fract(phase);
        if(age>=life) return vec4(0.);
        vec2 gap=fc-drizzle(id,phase,0.).xy,b=min(fc,1.-fc);
        float r=length(gap),m=smoothstep(0.,.075,min(b.x,b.y))/(1.+1.6*aa),wave=0.,pat=0.;
        vec2 rip=vec2(0.);
        if(water>.01){
          float k=1.-age/life,wl=.056+.9*aa,behind=.4-.37*k*k-r;
          if(behind>-wl*.45){
            float env=exp(-max(0.,behind)/(wl*1.4))*smoothstep(-wl*.45,wl*.12,behind)*k*water*m*smoothstep(0.,.045,age)*smoothstep(.01,.065,water);
            float ph=behind*6.283/wl;
            rip=env*cos(ph)*(gap/max(.01,r));
            wave=env*max(0.,sin(ph));
          }
        }
        if(wake>0. && age<.34){
          vec2 dir=normalize(-wind(cell/.46,time,0.).xz);
          float al=dot(gap,dir),ac=dot(gap,vec2(-dir.y,dir.x));
          float fd=smoothstep(0.,.05,age)*(1.-smoothstep(.06,.34,age))*m,s0=.05+aa,sw=s0+.16*max(0.,al);
          float wk=exp(-ac*ac/(sw*sw))*smoothstep(-.04,.02,al)*(1.-smoothstep(.06,.24,al));
          float cr=(1.-smoothstep(0.,.14,age))*exp(-r*r/(s0*s0));
          pat=(cr*(.65+.35*water)+wk*(.82-.32*water))*fd;
          rip+=(.4-.14*water)*wk*fd*dir;
        }
        return vec4(rip,wave,pat);
      }
`;

export const lampUniforms=(kit,lights)=>({
  lights:{value:lights},count:{value:kit.exhibit.items.length},
  glow:{value:new THREE.Color(kit.style==='holographic' ? 0x47daff : 0xffa04d)},
});

function flagstones(kit,{add,uniforms,depth,finish,perspective,bend},lamps) {
  const mirror=kit.mirror={planar:{value:null},projector:{value:new THREE.Matrix4()}};
  const surface=new THREE.ShaderMaterial({
    transparent:true,
    uniforms:{...uniforms,...mirror,...lamps,sockets:kit.phase.sockets??{value:0},supports:{value:kit.phase.supports??new THREE.Vector4()},
      stone:{value:kit.textures?.acquire('asphalt') ?? null}},
    vertexShader:perspective+`
      varying vec2 road;
      varying vec4 projected;
      varying vec3 ground;
      uniform mat4 projector;
      void main(){
        road=position.xz;
        vec4 local=street(vec3(road.x,0.,road.y));
        ground=local.xzw;
        vec4 p=modelMatrix*local;
        projected=projector*p;
        gl_Position=projectionMatrix*viewMatrix*p;
        ${depth}
      }
    `,
    fragmentShader:`
      varying vec2 road;
      varying vec4 projected;
      varying vec3 ground;
      ${scenicProfile}
      uniform vec3 viewer,glow;
      uniform vec4 horizon;
      uniform vec4 lights[5],supports;
      uniform float sockets;
      uniform int count;
      uniform sampler2D planar,grain,stone;
      uniform float clock;
      ${downpour}
      ${pavingLight}
      ${courtLight}
      ${coveredLight}
      ${strike}
      vec4 leafRipple(vec2 p,vec2 site,float per,float ph,float fl,float time,float aa,float water){
        vec2 d=p-site;
        float d2=dot(d,d);
        if(d2>36.) return vec4(0.);
        float age=(fract(ph+time/per)-fl)*per;
        if(age<=0. || age>=1.55) return vec4(0.);
        float r=sqrt(d2),rad=.42+3.45*pow(age,.72),wl=.58+.14*age+1.3*aa,behind=rad-r;
        float wet=.4+.6*water,fade=smoothstep(0.,.04,age)*(1.-smoothstep(.55,1.55,age))*wet/(1.+.5*aa);
        float env=exp(-max(0.,behind)/(wl*1.6))*smoothstep(-wl*.42,wl*.12,behind)*fade;
        float ang=behind*6.283185/wl;
        vec2 dir=d/max(.05,r);
        float crest=(r-.78-age*2.2)/(.26+.6*aa);
        float rim=exp(-crest*crest)*smoothstep(0.,.04,age)*(1.-smoothstep(.07,.28,age))*wet;
        return vec4(env*cos(ang)*dir+rim*.42*dir,env*(.42+.58*max(0.,sin(ang))),rim);
      }
      vec4 fleck(vec2 p,vec2 dx,vec2 dy){
        return textureGrad(relief,p/128.,dx/128.,dy/128.);
      }
      ${mirrorSampler}
      vec3 wetPaving(vec2 p,vec2 site){
        float range=length(p);
        vec2 pixel=fwidth(p);
        float aa=clamp(.36*length(pixel),.014,.43);
        vec2 grit=clamp((texture2D(grain,p*.046).rg-vec2(.502,.498))*23.,-.52,.52);
        vec4 swale=fleck(p*.091)-.5;
        vec4 chips=fleck(p*1.14+.43*swale.rg)-.5;
        mediump vec3 aggregate=texture2D(stone,p*.031).rgb;
        vec2 dust=p*5.13,dustX=dFdx(dust),dustY=dFdy(dust);
        vec2 drift=.31*chips.xy-vec2(0.,clock*1.25);
        vec2 frequency=vec2(1.14,.41);
        vec2 along=p*frequency+drift,across=p.yx*frequency+drift;
        vec4 dx=dFdx(vec4(along,across)),dy=dFdy(vec4(along,across));
        float haze=smoothstep(49.,182.,range);
        vec3 fog=mix(vec3(.119,.158,.264),vec3(.184,.206,.302),.5+.32*swale.y);
        if(haze==1.) return fog;
        vec4 sand=fleck(dust,dustX,dustY)-.5;
        vec2 lanes=channels(p);
        float gutter=lanes.x+lanes.y;
        vec2 flow=fleck(along,dx.xy,dy.xy).rg;
        if(lanes.y>0.) flow=mix(flow,fleck(across,dx.zw,dy.zw).gr,lanes.y);
        flow-=.5;
        float depression=swale.x+.43*swale.y+.11*chips.z+.05*sand.x+.03*grit.x;
        vec2 block=p+.14*chips.xy+.093*sand.zw+.26*swale.rg+.064*grit;
        float row=block.y/3.17;
        float shift=noiseAt(vec2(floor(row),1.96)).y-.5;
        float next=noiseAt(vec2(floor(row)+1.,1.96)).y-.5;
        row+=mix(shift,next,fract(row))*.38;
        vec3 course=noiseAt(vec2(floor(row),.61));
        vec2 size=vec2(4.19+course.x*4.67,3.17);
        vec2 blocks=vec2(block.x/size.x+course.y,row);
        vec3 seed=noiseAt(floor(blocks));
        vec2 local=(fract(blocks)-.5)*size;
        vec2 edge=.5*size-abs(local);
        float corner=.17+.26*seed.x+.19*chips.w;
        vec2 outside=max(vec2(corner)-edge,0.);
        float joint=min(min(edge.x,edge.y),corner-length(outside));
        float slab=smoothstep(.014,.078+aa,joint);
        float bevel=1.-smoothstep(.047,.24+aa,joint);
        vec2 slope=sign(local)*smoothstep(vec2(-.19),vec2(.19),edge.yx-edge);
        float seam=1.-slab;
        vec3 tile=mix(vec3(.5),seed,slab);
        float channel=abs(abs(p.x)-38.1);
        vec4 bank=textureLod(court,courtUV(p),0.);
        float level=depression+slab*(.135*(tile.y-.5)+dot(local,tile.xz-.5)*.0265)+.21*bevel+.72*gutter;
        float water=smoothstep(-.04-aa*.22,.18+aa*.21,level);
        float meniscus=4.*water*(1.-water);
        vec4 hit=vec4(0.),hr=vec4(0.);
        if(range<118.){
          float shelter=1.-smoothstep(.005,.16,bank.r);
          if(shelter>0.){
            hit=strike(p*.46,clock,mix(.34,.68,water),aa*.46,water,1.);
            if(water>.05 && range<88.) hit.xyz+=.52*smoothstep(.05,.12,water)*(1.-smoothstep(74.,88.,range))*strike(p*.97+3.7,clock*1.28,.46,aa*.97,water,0.).xyz;
            hit*=1.-smoothstep(100.,118.,range);
            hit*=shelter;
          }
          if(p.x>-34. && p.x<12. && p.y>-40. && p.y<12.){
            ${artwork.heroRippleCalls}
          }
        }
        vec2 motion=flow*(.052*gutter+.004*water);
        vec2 rough=.13*grit+.042*sand.rg+.038*chips.xy+.048*(tile.xz-.5);
        vec2 normal=mix(rough,.004*grit+.009*chips.yz+.011*swale.xy,water)+motion;
        normal+=.108*hit.xy+.129*hr.xy+.047*meniscus*chips.xy;
        normal+=bevel*slope*(.068-.062*water)*slab;
        vec2 q=projected.xy/max(.001,projected.w)*.5+.5;
        q+=normal*vec2(.55,1.29);
        float valid=smoothstep(.001,.057,.5-max(abs(q.x-.5),abs(q.y-.5)))*step(.01,projected.w);
        vec4 image=vec4(0.);
        if(valid>0.) image=mirrorImage(q,vec2(.0036,.014)*(1.32-1.18*water));
        vec3 point=vec3(p.x,0.,p.y);
        float grazing=abs(normalize(viewer-vec3(site.x,0.,site.y)).y);
        float sky=coveredSky(point,1.-smoothstep(.35,1.25,bank.g*15.9375)),lift=.47+.53*sky;
        vec3 twilight=vec3(.046,.079,.144)*((.84+.54*swale.y+.23*chips.z)*lift);
        vec3 reflected=twilight*(1.-image.a*valid)+image.rgb*valid;
        float rim=1.-grazing,damp=smoothstep(-.18,.04,level)*(1.-water);
        float shine=.078+.51*water+.055*damp+.19*rim*rim*rim;
        float variation=.67+.66*tile.z+.53*chips.x+.32*grit.y+.43*sand.w;
        mediump vec3 granite=mix(vec3(.024,.033,.052),vec3(.082,.071,.068),tile.x*tile.x);
        mediump float shade=variation*lift*(1.-.72*seam)*(1.-.16*damp);
        mediump vec3 base=(granite+aggregate*vec3(.29,.39,.52))*shade;
        vec2 moon=vec2(-.71,.69);
        base+=vec3(.11,.145,.21)*slab*(.56+chips.r)*(bevel*max(0.,dot(slope,moon))+.28*(1.-water)*lift*(.45*damp+max(0.,dot(rough*2.8+bevel*slope,moon))));
        vec3 c=mix(base,reflected,shine);
        float radius2=dot(site,site);
        if(radius2>9. && radius2<6724. && supports.w>0.){
          vec2 shaft=vec2(supports.y,supports.x);
          vec2 shade=vec2(.52,-.49)*supports.w-shaft*(supports.z-sockets);
          float scale=1./dot(shade,shade);
          vec2 across=vec2(shaft.y,-shaft.x)*42.;
          vec2 delta=site+sockets*shaft;
          vec2 foot=delta-sign(dot(delta,across))*across;
          float t=clamp(dot(foot,shade)*scale,0.,1.);
          vec2 ramp=foot-shade*t;
          float softness=.12+t;
          c*=.56+.44*smoothstep(.57-softness,.73+softness,length(ramp));
          c*=.25+.75*smoothstep(1.,2.2,length(foot));
        }
        vec2 viewOffset=(site-viewer.xz)/max(1.,viewer.y);
        vec2 distortion=normal*vec2(92.,142.);
        vec2 energy=vec2(0.);
        for(int i=0;i<min(count,5);i++){
          vec4 l=lights[i];
          vec2 d=site-l.xy;
          vec2 reflection=abs(d+viewOffset*l.w+distortion);
          float pool=exp(-dot(d,d)*.0071);
          float column=exp(dot(reflection,vec2(-.29,-.044)));
          float core=exp(dot(reflection,vec2(-.78,-.086)));
          energy+=l.z*vec2(pool,column*.5+core*1.1);
        }
        c+=glow*dot(energy,vec2(.17*(.54+.49*variation),.16+.8*water));
        c+=vec3(.71,.222,.047)*(exp(-channel*.35)*(.076+.41*water)*(.55+.43*cos(.64*p.y+flow.x*2.)));
        c*=1.-seam*(.58-.47*water);
        vec3 sheen=vec3(.13,.174,.25);
        c+=sheen*(.36*meniscus*(.5+chips.w))+(sheen*1.25+glow*min(1.15,energy.x*.48+energy.y*.26))*(max(hit.z,0.)*(.28+.48*water)+hit.w*(.24+.18*water));
        c+=(sheen*1.55+glow*(.24+min(1.3,energy.x*.74+energy.y*.42)))*(hr.z*(.084+.092*water)+hr.w*(.117+.065*water));
        float crest=max(0.,flow.r+.5);
        crest*=crest;
        crest*=crest;
        c+=vec3(.42,.53,.68)*(gutter*crest*crest);
        c*=1.-.55*bank.b;
        c+=glow*bank.a*(.11+.24*water)*(.43+.57*variation);
        return mix(c,fog,haze);
      }
      void main(){
        vec2 site=ground.xy/ground.z;
        vec3 c=wetPaving(road,site);
        vec2 foothill=site;
        float beyond=dot(site,scenicPlane.xz)+scenicPlane.w;
        if(beyond>0.) {
          vec2 shift=scenicLift.xz-site*scenicLift.w+(site-viewer.xz)*(scenicLift.y/max(.001,viewer.y));
          foothill-=shift*(beyond/max(.001,1.+dot(shift,scenicPlane.xz)));
        }
        float recession=horizon.z*max(0.,dot(foothill,horizon.xy)-horizon.w);
        vec2 distant=foothill-horizon.xy*(horizon.w*recession);
        float reach=length(distant)/max(.001,1.-recession);
        gl_FragColor=vec4(c,1.-smoothstep(440.,860.,reach));
        ${finish}
      }
    `,
  });
  const plane=new THREE.PlaneGeometry(3200,3200,1,2).rotateX(-Math.PI/2);
  plane.attributes.position.setZ(2,-bend).setZ(3,-bend);
  const street=add('Rain polished flagstones',new THREE.Mesh(plane,surface));
  street.renderOrder=-24;
}

const lampCatch=`
  uniform vec3 glow;
  uniform vec4 lights[5];
  uniform int count;
  float lampCatch(vec3 p){
    float lamp=0.;
    for(int i=0;i<min(count,5);i++){
      vec4 l=lights[i];
      vec3 d=p-vec3(l.x,l.w,l.y);
      if(d.y<0.) d.y*=.68;
      float q=1./(1.+dot(d,d)*.0036);
      lamp+=l.z*q*q;
    }
    vec2 ed=vec2(abs(p.x)-mix(47.5,22.,(1.-smoothstep(-68.,10.,p.z))),p.y-9.5);
    return smoothstep(.05,.95,lamp*1.05+.75*exp(-.0065*dot(ed,ed))*(1.-smoothstep(15.,32.,p.z)));
  }
  vec3 lampTint(float g){ return mix(vec3(.58,.75,.98),glow*1.18+vec3(.14,.1,.04),g); }
`;

const cover=`
  ${rainLevel}
  float parasolTop(vec2 p){
    float top=0.;
    vec2 d;
    float q;
${parasols.map(([x,z,r,h,tone])=>`    d=(p-vec2(${shaderFloat(x)},${shaderFloat(z)}))/${shaderFloat(r)}; q=length(d); if(q<1.) top=${shaderFloat(h)}-${shaderFloat(parasolDrop)}*q+${shaderFloat(parasolTilt*tone)}*d.x;`).join('\n')}
    return top;
  }
  float rainFloor(vec2 p){ return max(landing(p).x,parasolTop(p)); }
`;

function drizzle(kit,{add,instances,uniforms,depth,finish,perspective},lamps){
  function streak(ground){
    const shape=new THREE.BufferGeometry();
    shape.setAttribute('position',new THREE.Float32BufferAttribute([-.66,0,ground,.66,0,ground,0,1.26,ground],3));
    shape.setIndex([0,1,2]);
    return shape;
  }
  const showers=columns(sky,{lean,reach:tall,storeys}).filter(({rank})=>rank<.3);
  const crowns=showers.filter(({storeys})=>storeys.includes(0)).map(({x,z})=>[x,-1,z]);
  const streaks=[...showers.flatMap(({x,z,storeys})=>storeys.map(storey=>[x,storey,z])),...crowns];
  const drops=instances('kyoto-rain',streak(0),new THREE.ShaderMaterial({
    uniforms:{...uniforms,...lamps},
    side:THREE.DoubleSide,transparent:true,depthWrite:false,forceSinglePass:true,
    vertexShader:perspective+`
      uniform float clock;
      uniform vec3 viewer;
      uniform sampler2D relief;
      varying vec2 film;
      varying float opacity,impact,wet;
      varying vec3 tint;
      ${downpour}
      ${cover}
      ${lampCatch}
      ${splashGround}
      ${eyeRoom}
      void main(){
        vec2 cell=instanceMatrix[3].xz;
        float storey=instanceMatrix[3].y;
        bool landed=storey<0.;
        vec3 seed=noiseAt(cell+.67);
        float phase=cycle(cell,clock);
        vec3 drop=drizzle(cell,phase,landed ? 0. : 1.+storey);
        impact=landed ? drop.z/.22 : 1.;
        float u=position.x/.66,t=position.y/1.26,scale=length(modelViewMatrix[0].xyz),fade,base;
        film=vec2(u,t);
        vec2 target=(cell+drop.xy)/${siteScale};
        float level=!landed && onGround() ? 0. : rainFloor(target);
        if(!splashes(level,landed) || landed && impact>=1.){
          gl_Position=vec4(2.,2.,2.,1.);
          return;
        }
        vec3 slant=wind(target,clock,seed.y),p;
        vec4 v;
        if(landed){
          vec2 sw=textureLod(relief,target*.000711,0.).rg-.5;
          wet=smoothstep(-.01,.14,sw.x+.43*sw.y+.72*dot(channels(target),vec2(1.)));
          vec2 dir=normalize(-slant.xz),fwd=normalize(viewer.xz-target+vec2(0.,1e-4));
          float sp=.48+.72*impact,r=mix(1.35,1.1,wet)*sp*(.82+.36*seed.y);
          p=vec3(target.x,level+.03+t*mix(.75,1.48,wet)*(.8+.4*seed.z),target.y);
          p.xz+=vec2(fwd.y,-fwd.x)*(u*r)+(dir*.9-fwd)*(mix(1.15,.8,wet)*t*sp)-dir*(r*.18*(1.-t));
          v=modelViewMatrix*street(p);
          fade=smoothstep(0.,.08,impact)*(1.-impact);
          base=.22+.13*wet;
        }else{
          wet=0.;
          float h=(storey+1.-drop.z)*${tall}.;
          vec3 sDir=normalize(slant),head=vec3(target.x,level,target.y)+slant*h;
          float c=dot(normalize(viewer-head),sDir);
          vec3 tail=head+sDir*(2.63+3.42*seed.x)*mix(1.,1.65,smoothstep(.39,.94,c*c));
          p=mix(head,tail,t);
          vec4 v0=modelViewMatrix*street(head),v1=modelViewMatrix*street(tail);
          vec3 p0=v0.xyz/v0.w;
          float bw=.18+.1*seed.y,dw=max(bw,length(p0)/max(.001,scale)*.00062);
          v=mix(v0,v1,t);
          v.xyz+=normalize(cross(p0,v1.xyz/v1.w)+vec3(1e-5,0.,0.))*(u*dw*scale*v.w);
          fade=(storey<${storeys-1}. ? 1. : smoothstep(0.,.2,drop.z))*(bw/dw)*eyeRoom(p0);
          base=(.11+.12*seed.z)*(.72+.28*sin(.09*target.x-.07*target.y+clock));
        }
        float g=lampCatch(p);
        opacity=(base+.18*g)*fade*(1.-smoothstep(66.,90.,length(p.xz)));
        tint=lampTint(g);
        gl_Position=projectionMatrix*v;
        ${depth}
      }
    `,
    fragmentShader:`
      varying vec2 film;
      varying float opacity,impact,wet;
      varying vec3 tint;
      void main(){
        float x=film.x,y=film.y,e=max(.01,1.-y);
        float bound=smoothstep(0.,.08,y)*smoothstep(0.,.07,e-abs(x));
        float trail;
        if(impact<1.){
          float crown=4.*impact*(1.-impact),r=.11+.33*impact,fw=.14+.34*y;
          vec2 lc=vec2(abs(x)-r,y-.18-.28*crown),bc=vec2(x,y-.22-.42*crown);
          float fan=exp(-x*x/(fw*fw))*(1.-smoothstep(.42,.95,y))*(.65+.35*cos(x*28.+y*16.));
          trail=mix(.32,.95,wet)*(.72*exp(-dot(lc,lc)*36.)+.82*exp(-dot(bc,bc)*64.)+.42*exp(-abs(lc.x)*11.-y*9.))+mix(.88,.42,wet)*fan;
        }else{
          float w=min(.27,e*.48);
          trail=exp(-x*x/(w*w))*sqrt(e)*(.55+.45*e)*(1.+.28*exp(-y*y*18.));
        }
        gl_FragColor=vec4(tint,trail*bound*opacity);
        ${finish}
      }
    `,
  }),streaks.length,rain=>{
    const placement=new THREE.Matrix4();
    for(const [i,place] of streaks.entries()) rain.setMatrixAt(i,placement.makeTranslation(...place));
  });
  const splashes=new THREE.InstancedMesh(streak(1),drops.material,0);
  splashes.instanceMatrix=instanceRange(drops.instanceMatrix,streaks.length-crowns.length,streaks.length);
  splashes.count=crowns.length;
  for(const [name,mesh,order] of [['Rain across Gion',drops,4],['Splashes across Gion',splashes,layers.held]]){
    mesh.frustumCulled=false;
    mesh.renderOrder=order;
    add(name,mesh);
  }
  const glass={value:unglazed};
  kit.prepareView?.(()=>{ glass.value=windowPass(kit.phase)?.glassDistance ?? unglazed; });
  const large=raindrops({
    field:sky,stride:3,lean,storeys:4,reach:48,
    runoff:parasols.flatMap(shape=>Array.from({length:parasolRibs},(_,i)=>ribEnd(shape,i))),
    uniforms:{...uniforms,...lamps,glass},
    rules:`${perspective}
      uniform float clock,glass;
      ${downpour}
      ${cover}
      ${lampCatch}
      vec3 dropSeed(vec2 site){ return noiseAt(site+.67); }
      float dropRate(vec2 site){ return .81+dropSeed(site).z*.36; }
      float dropPhase(vec2 site){ return cycle(site,clock); }
      vec2 dropTarget(vec2 site,float visit){ return (site+drizzle(site,visit,0.).xy)/${siteScale}; }
      float dropLevel(vec2 target){ return rainFloor(target); }
      vec3 dropSlant(vec2 target,float seed){ return wind(target,clock,seed); }
      vec3 dropLight(vec3 p){ return 1.12*lampTint(lampCatch(p))+vec3(.06,.09,.13); }
      float dropCover(vec3 p){
        vec4 view=modelViewMatrix*street(p);
        return .64*(1.-step(16.,p.y)*step(-26.,p.z)*step(-view.z/view.w,glass));
      }
    `,
    place:p=>`street(${p})`,
    finish,
  });
  add('Large raindrops',large.drops);
  add('Raindrop splashes',large.splashes);
}

function halos({add,instances,tint,glows,uniforms,depth,finish,perspective}){
  const material=new THREE.ShaderMaterial({
    uniforms,transparent:true,depthWrite:false,blending:THREE.AdditiveBlending,
    vertexShader:perspective+`
      varying vec2 q;
      varying vec3 tint;
      uniform vec3 viewer;
      void main(){
        vec3 p=instanceMatrix[3].xyz;
        q=position.xy*2.;
        tint=instanceColor;
        vec4 v=modelViewMatrix*street(p);
        v.xy+=q*vec2(5.4,6.2)*length(modelViewMatrix[0].xyz);
        v.z+=1.2*length(modelViewMatrix[0].xyz);
        gl_Position=projectionMatrix*v;
        ${depth}
      }
    `,
    fragmentShader:`
      varying vec2 q;
      varying vec3 tint;
      void main(){
        float d=length(q);
        gl_FragColor=vec4(tint,.54*exp(-d*3.94)*(1.-smoothstep(.68,1.,d)));
        ${finish}
      }
    `,
  });
  const mesh=instances('kyoto-halos/'+tint,new THREE.PlaneGeometry(),material,glows.length,halos=>{
    glows.forEach(([x,y,z,c],i)=>{
      halos.setMatrixAt(i,new THREE.Matrix4().makeTranslation(x,y,z));
      halos.setColorAt(i,new THREE.Color(...c));
    });
  });
  mesh.frustumCulled=false;
  add('Chochin haloes',mesh);
}

export function weather(kit,env,lamps){
  flagstones(kit,env,lamps);
  drizzle(kit,env,lamps);
  halos(env);
}
