import { scenery } from './scenery.js';
import * as THREE from 'three';
import { volcanicRelief } from './volcano-rock.js';

const vertexShader = `
  attribute vec4 channel;
  attribute float sunlight;
  varying vec4 path;
  varying vec3 p, ridge, toCamera;
  varying float sun;
  void main(){
    p=position;
    ridge=normal;
    path=channel;
    sun=sunlight;
    vec4 here=modelViewMatrix*vec4(position,1.);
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

  float hash(vec2 v){
    vec3 a=fract(v.xyx*vec3(.1031,.103,.0973));
    a+=dot(a,a.yzx+33.33);
    return fract((a.x+a.y)*a.z);
  }
  float ash(vec2 v){
    vec2 i=floor(v), f=fract(v);
    f=f*f*(3.-2.*f);
    return mix(mix(hash(i),hash(i+vec2(1,0)),f.x),
               mix(hash(i+vec2(0,1)),hash(i+1.),f.x),f.y);
  }
  float seam(float x,float width){
    float aa=max(.008,.55*fwidth(x));
    return (1.-smoothstep(max(0.,width-aa),width+aa,abs(x)))*min(1.,width/aa);
  }
  vec3 moltenCore(float s,float power,float river,float bend,float chips){
    float advance=s-seconds*(1.13+1.59*power);
    vec2 drift=vec2(river*2.81,advance*.31);
    float shear=ash(drift*.71);
    vec2 tide=drift+vec2(1.17*shear,.61*bend+abs(river)*.6);
    float clinker=ash(tide*1.23);
    float flakes=ash(tide*3.16);
    float crust=.64*clinker+.26*shear+.1*flakes+.05*chips;
    float raft=smoothstep(.62,.79,crust);
    float crack=1.-smoothstep(.01,.085,abs(crust-.57));
    float heat=clamp(.24+crack*.58+.62*flakes+.38*shear-.49*clinker,0.,1.);
    float filament=1.-smoothstep(.018,.16,abs(shear+.34*clinker-.72));
    float convection=.54+.46*smoothstep(.2,.86,flakes+shear*.29);
    float temperature=clamp(.06+heat*.86+.41*filament-.22*abs(river),0.,1.);
    vec3 fluid=mix(vec3(1.18,.019,.0007),vec3(4.71,1.87,.009),temperature*convection);
    fluid+=vec3(1.48,1.94,.068)*smoothstep(.54,.91,temperature);
    fluid=mix(fluid,vec3(.115,.003,.0005),raft*(1.-.78*filament));
    return fluid;
  }
  vec3 melt(vec3 rock,float chips,vec3 n,float fissure){
    float s=path.z;
    float power=path.y;
    float master=smoothstep(.65,.99,power);
    float west=smoothstep(.54,.61,power);
    float spread=smoothstep(0.,18.,s);
    float delta=1.-smoothstep(.1,6.,p.y);
    vec2 key=vec2(s,p.x*.28+p.z*.09);
    float bend=ash(key*.87)-.5;
    float eddy=ash(key*.31);
    float river=path.x-(.11+.52*spread)*bend-.069*chips;
    float width=mix(.042+.51*power,.55+.73*spread+.93*delta,master);
    width*=.72+.54*eddy+.14*chips;
    float bank=abs(river)-width;
    float flow=seam(river,width);
    float fork=river-(.78+spread*4.7)*(eddy-.45)-1.19*bend;
    float fringe=smoothstep(.04,.43,bank);
    float split=seam(fork,.075+.066*master)*fringe;
    float forklet=abs(river)+1.16*bend+.21*chips-1.87*eddy-.48;
    float activeRock=smoothstep(.22,.69,eddy+.25*chips);
    float sparks=seam(forklet,.051)*activeRock*fringe;
    float run=1.-smoothstep(8.+22.*power,28.+38.*power,s);
    float energy=mix(run*(.21+.79*activeRock),.59+.41*activeRock,west);
    float strength=mix(energy*power*1.26,1.,master)*smoothstep(.03,.21,power);
    vec2 radial=normalize(p.xz+vec2(20.001,88.001));
    float inward=-sign(river)*dot(n.xz,vec2(radial.y,-radial.x));
    float facing=max(0.,inward-.32*n.y);
    float spill=exp(-max(0.,bank)*.47);
    float reflected=(.076+.69*facing*facing+.046*activeRock)*spill;
    float joints=fissure*activeRock*fringe*spill;
    vec3 glow=vec3(.97,.057,.002)*reflected*(.74+.44*chips+.48*eddy);
    glow+=vec3(2.1,.147,.004)*(split+.48*sparks+.26*joints);
    float pulse=.88+.29*flare;
    vec3 banks=rock+glow*strength*pulse;
    if(flow*strength<=0.) return banks;
    vec3 fluid=moltenCore(s,power,river,bend,chips);
    return mix(banks,fluid*pulse,flow*strength);
  }
  void main(){
    vec3 face=normalize(cross(dFdx(p),dFdy(p)));
    vec3 slab=normalize(mix(ridge,face*sign(dot(ridge,face)),.53));
    vec3 w=slab*slab;
    w*=w;
    w/=w.x+w.y+w.z;
    vec3 q=p*.152;
    vec2 a=texture2D(relief,q.zy).rg-.5;
    vec2 b=texture2D(relief,q.xz).rg-.5;
    vec2 c=texture2D(relief,q.xy).rg-.5;
    vec3 grain=vec3(0.,a.y,a.x)*w.x+vec3(b.x,0.,b.y)*w.y+vec3(c,0.)*w.z;
    float grit=texture2D(basalt,q.zy).r*w.x+texture2D(basalt,q.xz).r*w.y
      +texture2D(basalt,q.xy).r*w.z;
    vec2 uv=vec2(p.x+.32*p.z,p.z-p.y*.87);
    vec2 fracture=texture2D(relief,uv*.029).rg-.5;
    float chips=clamp((grit-.23)*17.+fracture.x*2.2,-1.,1.);
    float joint=ash(uv*vec2(1.91,.49)+p.y*.34);
    float crevice=smoothstep(.11,.19,abs(joint+chips*.087-.41));
    vec3 n=normalize(slab+grain*3.83+vec3(fracture.x,fracture.y,-fracture.y)*2.13);
    float fault=ash(uv*vec2(.44,.18)+p.y*.12)-.5+.37*fracture.x;
    float fissure=seam(fault,.032);
    float sky=clamp(.47+.53*n.y,0.,1.);
    float cavity=path.w*(1.+.7*chips)*(1.-.61*fissure)*(.62+.38*crevice);
    float grazing=1.-clamp(dot(normalize(normalMatrix*n),normalize(toCamera)),0.,1.);
    grazing*=grazing;
    float sunset=max(0.,dot(n,normalize(vec3(1.,.43,0.))));
    float moon=max(0.,dot(n,normalize(vec3(-.63,.7,.39))));
    float wet=1.-smoothstep(.05,1.3,p.y+.32*chips);
    vec3 rock=vec3(.005,.004,.009)+vec3(.023,.021,.033)*sky*(.39+.81*moon);
    rock+=vec3(.024,.016,.021)*grazing*sky;
    rock+=vec3(.295,.135,.049)*sunset*sunset*sun*(.39+1.1*grazing);
    rock+=vec3(.115,.109,.213)*flash*(.12+sky*sky);
    rock+=vec3(.019,.067,.088)*wet*grazing;
    rock*=cavity*(1.-.56*wet);
    if(path.z<80.){
      vec3 vent=vec3(-20.,45.,-88.)-p;
      float bounce=max(0.,dot(n,normalize(vent)));
      float blast=(.68+flare)*(.14+1.74*bounce+.39*grazing+.46*fissure);
      rock+=vec3(1.,.105,.006)*blast/(1.+dot(vent,vent)*.029);
      rock=melt(rock,chips,n,fissure);
      float lip=path.z+.48*chips+.65*fault;
      float throat=1.-smoothstep(-.51,.94,lip);
      rock+=vec3(3.24,1.06,.026)*throat*(.79+.46*flare);
    }
    float farRange=step(80.,path.z);
    float distanceFog=smoothstep(124.,330.,length(toCamera));
    float haze=exp(-.18*max(0.,p.y))*(.057+.051*ash(uv*.08));
    float layers=farRange*(.19+.31*smoothstep(104.,202.,-p.z));
    vec3 dusk=vec3(.105,.052,.089)+vec3(.15,.13,.26)*flash;
    vec3 terrain=mix(rock,dusk,.038*distanceFog+haze+layers);
    gl_FragColor=vec4(terrain*reveal,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

export function volcanoCone(kit, light) {
  const material = new THREE.ShaderMaterial({
    uniforms: {
      ...light,
      basalt: { value: kit.textures?.acquire?.('basalt') ?? null },
      relief: { value: kit.textures?.acquire?.('basalt-relief') ?? null },
    },
    vertexShader,
    fragmentShader,
  });
  function mount(parent, part, name) {
    const mesh = new THREE.Mesh(scenery('volcano-'+part,()=>volcanicRelief(part)), material);
    mesh.name = name;
    mesh.userData.light = true;
    mesh.raycast = () => {};
    parent.add(mesh);
  }
  mount(kit.root, kit.foothills ? 'summit' : 'all', 'Stratovolcano and lava deltas');
  if (kit.foothills) mount(kit.foothills, 'foothills', 'Distant volcanic ridges');
}
