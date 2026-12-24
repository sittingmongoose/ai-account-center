import { scenery } from './scenery.js';
import * as THREE from 'three';
import { architecture } from './architecture.js';
import { artwork } from './artwork.js';

const vertexShader = `
attribute vec4 channel;
attribute float sunlight;
uniform float basin;
varying vec4 path;
varying vec3 p, ridge, toCamera;
varying float sun;
void main(){
  p=position;
  ridge=normal;
  path=channel;
  sun=sunlight;
  vec3 rock=position;
  float distanceToVent=dot(position.xz+vec2(20.,88.),vec2(.41718,.90882));
  float slope=min(0.,distanceToVent+4.)*.77;
  float skirt=max(0.,6.-position.y)*4.;
  rock.y+=basin*(channel.z>80.?-skirt:slope);
  vec2 shoreAxis=vec2(.90882,-.41718);
  float across=dot(position.xz+vec2(20.,88.),shoreAxis);
  float shelf=basin*smoothstep(14.,49.,abs(across))*step(channel.z,80.)*(1.-smoothstep(26.,37.,distanceToVent));
  rock.xz+=shoreAxis*across*(.184*shelf);
  float ledge=2.8+.58*sin(.45*across+.338*distanceToVent)+.34*sin(1.12*across-.62*distanceToVent);
  rock.y+=shelf*max(0.,min(8.,ledge-rock.y))*smoothstep(-5.,12.,distanceToVent)*(1.-smoothstep(61.,68.,channel.z));
  vec4 here=modelViewMatrix*vec4(rock,1.);
  toCamera=-here.xyz;
  gl_Position=projectionMatrix*here;
}
`;

const fragmentShader = `
uniform float seconds, flare, flash, reveal;
uniform mat3 normalMatrix;
uniform sampler2D basalt, relief;
varying vec4 path;
varying vec3 p, ridge, toCamera;
varying float sun;
#define M mediump
float ash(vec2 v){
  vec2 i=floor(v), f=fract(v);
  f*=f*(3.-2.*f);
  vec2 a=fract((i.x+vec2(0.,1.))*.1031), b=fract((i.y+vec2(0.,1.))*.103), c=fract((i.x+vec2(0.,1.))*.0973);
  vec2 d=b+33.33, e=c+33.33, g=c*(a+33.33);
  vec4 X=a.xyxy, Y=b.xxyy, Z=c.xyxy, s=X*d.xxyy+Y*e.xyxy+g.xyxy;
  vec4 h=fract(((X+s)+(Y+s))*(Z+s));
  vec2 m=mix(h.xz,h.yw,f.x);
  return mix(m.x,m.y,f.y);
}
M float seam(float x,float width){
  float aa=max(.008,.55*fwidth(x));
  return (1.-smoothstep(max(0.,width-aa),width+aa,abs(x)))*min(1.,width/aa);
}
M float glare(M vec3 nView,M vec3 vDir,M vec3 lView){
  M vec3 h=vDir+lView;
  M float d=dot(nView,h);
  return d>0.?min(1.,d*inversesqrt(max(1e-4,dot(h,h)))):0.;
}
M vec3 moltenCore(float s,float power,float river,float width,M float bend,M float chips,M float master,M float slope,M vec3 rock,M float grazing){
  M float u=river/max(.14,width), bankDist=min(1.,abs(u)), b2=bankDist*bankDist;
  float bow=b2*(1.35+1.05*width);
  float advance=s-bow-seconds*(.62+1.26*power);
  float slow=s*1.08-bow*.55-seconds*(.34+.74*power);
  vec2 flowUV=vec2(river*mix(1.75,1.34,master),advance*.4);
  M float warp=ash(flowUV*.6+vec2(0.,.15*s))-.5;
  vec2 plateUV=flowUV+vec2(1.12*warp,.62*bend);
  M float slabA=ash(plateUV*1.08);
  M float slabB=ash(vec2(river*1.65-warp*.7,slow*.66)+vec2(3.7,1.9));
  M float rope=ash(plateUV*vec2(1.2,3.3)+vec2(slabA*1.6,0.));
  M float rapid=smoothstep(.32,.84,abs(bend)*1.8+slope*.68), sm=s, ventHeat=exp(-sm*.085);
  M float crustField=.54*slabA+.32*slabB+.14*rope+.07*chips;
  M float fWidth=mix(.078,.104,master*(1.-.45*bankDist)+.36*ventHeat+.22*rapid);
  M float crackA=1.-smoothstep(fWidth*.24,fWidth,abs(slabA-.5+.22*warp));
  M float crackB=(1.-smoothstep(.018,.076,abs(slabB+.34*rope-.66)))*(.48+.52*master);
  M float spine=(1.-smoothstep(.08,.44,abs(u+.26*warp)))*(.74-.28*smoothstep(6.,44.,sm))*(1.-.58*smoothstep(.46,.72,crustField));
  M float surge=(1.-smoothstep(.23,.39,crustField+.17*b2+.11*smoothstep(6.,42.,sm)-.15*ventHeat-.1*rapid))*master;
  M float molten=clamp(max(max(surge,spine*(.72+.28*master)),max(crackA,.74*crackB))*(1.-.78*b2*bankDist),0.,1.);
  M float temp=clamp(molten*(.48+.33*master+.26*ventHeat+.18*rapid-.18*bankDist+.15*rope),0.,1.);
  M vec3 crust=vec3(.009,.008,.014)*(.55+.8*rope)+rock*(.22+.2*grazing)+vec3(.028,.019,.03)*grazing*(.4+.6*rope);
  crust+=vec3(.34,.016,.001)*smoothstep(.04,.28,molten)*(1.-molten);
  M vec3 magma=mix(vec3(.78,.022,.001),vec3(2.95,.68,.01),smoothstep(.06,.74,temp))+vec3(2.15,1.88,.24)*smoothstep(.68,.98,temp);
  return mix(crust,magma,smoothstep(.06,.38,molten));
}
M vec3 melt(M vec3 rock,M float chips,M vec3 n,M float fissure,M vec3 nView,M vec3 vDir,M float grazing,M float fl){
  float s=path.z, pw=path.y;
  if(pw<=.03 || (pw<=.54 && s>=28.+38.*pw)) return rock;
  M float power=pw, master=smoothstep(.65,.99,power), west=smoothstep(.54,.61,power);
  M float spread=smoothstep(0.,18.,s), delta=1.-smoothstep(.1,6.,p.y);
  vec2 key=vec2(s,p.x*.28+p.z*.09);
  M float bend=ash(key*.87)-.5, eddy=ash(key*.31);
  float river=path.x-(.11+.52*spread)*bend-.069*chips;
  float width=mix(.13+.54*pw,.58+.74*spread+.93*delta,master)*(.74+.52*eddy+.14*chips);
  float bank=abs(river)-width;
  M float flow=seam(river,width), activeRock=smoothstep(.22,.69,eddy+.25*chips);
  M float run=1.-smoothstep(8.+22.*pw,28.+38.*pw,s);
  M float energy=mix(run*(.32+.68*activeRock),.66+.34*activeRock,west);
  M float strength=mix(energy*power*1.36,1.,master)*smoothstep(.03,.21,power);
  M float blend=flow*strength, pulse=.88+.29*fl;
  M vec3 banks=rock;
  if(blend<1.){
    M float fringe=smoothstep(.04,.43,bank), b0=max(0.,bank);
    M float wideSpill=exp(-b0*.26), stepE=exp(-b0*.56), nearSpill=wideSpill*stepE, levee=nearSpill*stepE*strength;
    vec2 radial=p.xz+vec2(20.001,88.001);
    radial*=inversesqrt(max(1e-12,dot(radial,radial)));
    M vec3 lavaDir=normalize(vec3(-sign(river)*radial.y,-.34-.26*clamp(bank,0.,2.),sign(river)*radial.x));
    M float facing=max(0.,dot(n,lavaDir)), g=glare(nView,vDir,normalize(normalMatrix*lavaDir)), g2=g*g, g4=g2*g2;
    M float spec=g4*g4*g2*(.32+.68*grazing);
    M float sm=s, hs=sin(s*.52-seconds*2.3+eddy*6.);
    M float heatScale=(.36+.64*master+.36*exp(-sm*.045))*(.88+.12*hs);
    M vec3 bounce=vec3(1.24,.26,.018)*(facing*facing*.84+.045)*nearSpill+vec3(.62,.075,.006)*facing*wideSpill+vec3(1.75,.58,.058)*spec*nearSpill*(.35+.65*facing);
    M float joints=fissure*activeRock*fringe*nearSpill*nearSpill;
    M vec3 glow=bounce*heatScale*(.78+.38*chips+.34*eddy)+vec3(1.32,.17,.005)*joints*(.45+.55*master);
    banks=rock*(1.-.5*levee)+glow*strength*pulse;
  }
  if(blend<=0.) return banks;
  M vec3 fluid=moltenCore(s,pw,river,width,bend,chips,master,1.-n.y,rock,grazing)*pulse;
  return blend>=1.?fluid:mix(banks,fluid,blend);
}

precision mediump float;
#define H highp
float glare2(vec3 nView,vec3 vDir,float ndv,vec3 l){
  float iL=inversesqrt(max(1e-4,dot(l,l)));
  float d=ndv+dot(nView,l)*iL;
  return d>0.?min(1.,d*d/max(1e-4,2.+2.*dot(vDir,l)*iL)):0.;
}
void main(){
  H vec3 dpx=dFdx(p), dpy=dFdy(p);
  H vec3 faceH=normalize(cross(dpx,dpy));
  H vec3 q=p*.152, dqx=dpx*.152, dqy=dpy*.152;
  H vec2 uv=vec2(p.x+.32*p.z,p.z-p.y*.87);
  vec2 fracture=vec2(texture2D(relief,uv*.029).rg)-.5;
  vec3 f=vec3(faceH), r=vec3(ridge);
  vec3 slab=normalize(mix(r,f*sign(dot(r,f)),.53));
  vec3 w=slab*slab;
  w*=w;
  w*=step(0.012*(w.x+w.y+w.z),w);
  w/=w.x+w.y+w.z;
  vec3 grain=vec3(0.);
  float grit=0.;
  if(w.x>0.){
    grain.yz+=vec2(textureGrad(relief,q.zy,dqx.zy,dqy.zy).gr)*w.x;
    grit+=float(textureGrad(basalt,q.zy,dqx.zy,dqy.zy).r)*w.x;
  }
  if(w.y>0.){
    grain.xz+=vec2(textureGrad(relief,q.xz,dqx.xz,dqy.xz).rg)*w.y;
    grit+=float(textureGrad(basalt,q.xz,dqx.xz,dqy.xz).r)*w.y;
  }
  if(w.z>0.){
    grain.xy+=vec2(textureGrad(relief,q.xy,dqx.xy,dqy.xy).rg)*w.z;
    grit+=float(textureGrad(basalt,q.xy,dqx.xy,dqy.xy).r)*w.z;
  }
  float joint=ash(uv*vec2(1.91,.49)+p.y*.34);
  H float fault=ash(uv*vec2(.44,.18)+p.y*.12)-.5+.37*fracture.x, ffw=fwidth(fault);
  float chips=clamp((grit-.23)*17.+fracture.x*2.2,-1.,1.);
  float crevice=smoothstep(.11,.19,abs(joint+chips*.087-.41));
  vec3 n=normalize(slab+grain*3.83+1.915*(w-1.)+vec3(fracture.x,fracture.y,-fracture.y)*2.13);
  float faa=max(.008,.55*float(ffw)), af=abs(float(fault));
  float fissure=af<.032+faa?(1.-smoothstep(max(0.,.032-faa),.032+faa,af))*min(1.,.032/faa):0.;
  float sky=clamp(.47+.53*n.y,0.,1.), cavity=float(path.w)*(1.+.7*chips)*(1.-.61*fissure)*(.62+.38*crevice);
  mat3 nm=mat3(normalMatrix);
  vec3 nView=normalize(nm*n);
  H float d2=dot(toCamera,toCamera), invD=inversesqrt(d2);
  float dist=float(d2*invD);
  vec3 vDir=vec3(toCamera*invD);
  float ndv=dot(nView,vDir), grazing=1.-clamp(ndv,0.,1.);
  grazing*=grazing;
  float sunset=max(0.,dot(n,vec3(.918669,.395028,0.))), moon=max(0.,dot(n,vec3(-.618063,.686737,.382610)));
  float py0=float(p.y), wet=1.-smoothstep(.05,1.3,py0+.32*chips), sn=float(sun), flh=float(flash);
  vec3 rock=vec3(.005,.004,.009)+vec3(.023,.021,.033)*(sky*(.39+.81*moon))+vec3(.024,.016,.021)*(grazing*sky);
  rock+=vec3(.295,.135,.049)*(sunset*sunset*sn*(.39+1.1*grazing))+vec3(.115,.109,.213)*(flh*(.12+sky*sky))+vec3(.019,.067,.088)*(wet*grazing);
  rock*=cavity*(1.-.56*wet);
  float layers=0.;
  if(path.z<80.){
    vec3 vent=vec3(vec3(-20.,45.,-88.)-p);
    float v2=dot(vent,vent);
    vec3 ventDir=vent*inversesqrt(max(1e-4,v2));
    float bounce=max(0.,dot(n,ventDir)), ventSpec=0.;
    if(bounce>0. || v2<400.){
      float g2=glare2(nView,vDir,ndv,nm*ventDir);
      g2*=g2; g2*=g2;
      ventSpec=g2*g2*(.25+.75*grazing);
    }
    float fl=float(flare), fall=1./(1.+v2*.031);
    rock+=vec3(1.12,.19,.012)*((.68+fl)*(.08+1.65*bounce+1.15*ventSpec+.32*fissure)*fall);
    rock=melt(rock,chips,n,fissure,nView,vDir,grazing,fl);
    H float lip=path.z+.48*chips+.65*fault;
    if(lip<.92){
      float throat=1.-smoothstep(-.48,.92,float(lip)), crustRim=.45+.55*smoothstep(-.2,.5,ash(uv*.9-vec2(0.,seconds*.35)));
      rock+=vec3(2.95,1.02,.038)*(throat*crustRim*(.79+.46*fl));
    }
  } else {
    layers=.19+.31*smoothstep(104.,202.,float(-p.z));
  }
  float distanceFog=smoothstep(124.,330.,dist), py=max(0.,py0), he=exp(-.18*py);
  float haze=he*(.057+.051*(py0<5.83?ash(uv*.08):.5));
  vec3 dusk=vec3(.105,.052,.089)+vec3(.15,.13,.26)*flh;
  gl_FragColor=vec4(mix(rock,dusk,.038*distanceFog+haze+layers)*float(reveal),1.);
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
}
`;

const smooth=(a,b,x)=>{const t=Math.min(1,Math.max(0,(x-a)/(b-a)));return t*t*(3-2*t);};

export function tabletopRelief(out,x,y,z,lip) {
  const distanceToVent=(x+20)*.41718+(z+88)*.90882;
  const slope=Math.min(0,distanceToVent+4)*.77;
  const skirt=Math.max(0,6-y)*4;
  let height=y+(lip>80?-skirt:slope);
  const across=(x+20)*.90882-(z+88)*.41718;
  const shelf=smooth(14,49,Math.abs(across))*(lip<=80?1:0)*(1-smooth(26,37,distanceToVent));
  const ledge=2.8+.58*Math.sin(.45*across+.338*distanceToVent)+.34*Math.sin(1.12*across-.62*distanceToVent);
  height+=shelf*Math.max(0,Math.min(8,ledge-height))*smooth(-5,12,distanceToVent)*(1-smooth(61,68,lip));
  return out.set(x+.90882*across*.184*shelf,height,z-.41718*across*.184*shelf);
}

export function volcanoCone(kit, light) {
  const material = new THREE.ShaderMaterial({
    side: THREE.DoubleSide,
    uniforms: {
      basin:{value:0},...light,
      basalt: { value: kit.textures?.acquire?.('basalt') ?? null },
      relief: { value: kit.textures?.acquire?.('basalt-relief') ?? null },
    },
    vertexShader,
    fragmentShader,
  });
  function mount(parent, part, name) {
    const mesh = new THREE.Mesh(scenery('volcano-'+part,()=>artwork.volcanicRelief(architecture,part)), material);
    mesh.name = name;
    mesh.userData.light = true;
    mesh.raycast = () => {};
    mesh.userData.relief = tabletopRelief;
    parent.add(mesh);
    return mesh;
  }
  const cone = mount(kit.root, kit.foothills ? 'summit' : 'all', 'Stratovolcano and lava deltas');
  if (kit.foothills) mount(kit.foothills, 'foothills', 'Distant volcanic ridges');
  return cone;
}
