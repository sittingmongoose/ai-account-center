import { skyPlate } from './firmament.js';
import { seaDistance } from './coast-light.js';
import { scenery } from './scenery.js';
import * as THREE from 'three';

const vertex=`
  uniform mat4 projector;
  uniform float seconds;
  varying vec3 waterRay;
  varying vec4 projected;
  varying vec3 place;
  varying vec3 swellNormal;
  varying float crest;
  varying vec2 current;
  void swell(vec2 d,float w,float height,float speed,float pinch,inout vec3 p) {
    height*=1.-smoothstep(1.29,3.08,dot(abs(d),uv)*w);
    float f=dot(d,position.xz+current)*w+seconds*speed;
    float u=sin(f),v=cos(f);
    p.y+=height*u;
    p.xz+=d*(height*pinch*v);
    swellNormal.xz-=d*(height*w*v);
    swellNormal.y-=height*pinch*w*u;
    crest+=u*height*pinch*w;
  }
  void main(){
    vec3 p=position;
    current=vec2(1.87,2.32)*sin(mat2(.066,-.058,.054,.077)*p.xz+vec2(.29,.19)*seconds);
    swellNormal=vec3(0.,1.,0.);
    crest=0.;
    swell(vec2(.949,-.314),.637,.327,2.02,.68,p);
    swell(vec2(.537,.844),1.096,.182,2.44,.6,p);
    swell(vec2(.251,-.968),1.407,.115,3.38,.57,p);
    swell(vec2(.853,-.522),2.35,.076,4.09,.46,p);
    swell(vec2(.733,.682),3.16,.052,4.56,.54,p);
    float calm=smoothstep(32.,212.,length(position.xz));
    swellNormal=mix(swellNormal,vec3(0.,1.,0.),calm*.79);
    p.y*=1.-calm*.88;
    place=p;
    vec4 world=modelMatrix*vec4(p,1.);
    waterRay=world.xyz-cameraPosition;
    projected=projector*world;
    gl_Position=projectionMatrix*viewMatrix*world;
  }
`;

const fragment=`
  varying vec3 waterRay;
  varying vec4 projected;
  varying vec3 place;
  varying vec3 swellNormal;
  varying float crest;
  uniform sampler2D planar,polar,trade,northsea;
  uniform float seconds,daylight,twilight,sweepAngle,hour,horizon;
  uniform float fieldMode,dialMode;
  uniform vec3 perspective,sun;
  uniform vec2 litStone;
  varying vec2 current;
  ${skyPlate}
  ${seaDistance}
  vec3 spectrum(vec2 q){
    return texture2D(northsea,q).rgb-.502;
  }
  float furrow(vec2 q,float scale) {
    return length(spectrum(q*scale).xz);
  }
  void main(){
    float elevation=horizon>.2?headlandAngle(waterRay):-.5;
    if (elevation>=0.) discard;
    vec2 p=place.xz;
    vec3 v=normalize(perspective-place);
    float lengthScale=length(p);
    float coast=length((p-vec2(-10.,-10.))*vec2(.593,1.))-14.63;
    float theta=seconds;
    vec2 mainWind=theta*vec2(.049,-.019);
    mat2 rotation=mat2(.67,.742,-.742,.67);
    vec2 windward=p+.71*current;
    vec3 swell=spectrum(windward*.029+mainWind);
    vec3 chop=spectrum(rotation*windward*.087+mainWind*1.92+swell.xy*.027);
    vec3 ripple=spectrum(p.yx*.228+mainWind.yx*2.64+chop.xy*.029);
    vec3 small=spectrum(rotation*p*.71-mainWind*3.32+ripple.xy*.026);
    float proximity=1.-smoothstep(18.,194.,lengthScale);
    float inFront=1.-smoothstep(27.,53.,p.y);
    float scale=1.-.41*smoothstep(1.5,17.,p.y)*inFront;
    vec2 g=.41*swell.rg+.32*chop.rg+.21*ripple.rg+.137*small.rg;
    vec3 N=normalize(vec3(g.x,0.,g.y)+mix(vec3(0.,1.,0.),swellNormal,.72*scale));
    vec3 R=reflect(-v,N);
    float nv=clamp(dot(N,v),0.,1.);
    float fresnel=.021+.979*pow(1.-nv,5.);
    vec3 deep=mix(vec3(.0021,.009,.018),vec3(.005,.073,.106),daylight);
    vec3 shallow=mix(vec3(.004,.053,.079),vec3(.005,.236,.257),daylight);
    float beach=exp(-.068*abs(coast));
    float occlusion=smoothstep(-1.,3.1,coast);
    float roll=max(0.,.5+.38*place.y+.26*swell.z-.4*N.x);
    vec3 water=mix(deep,shallow,min(1.,.1*proximity+beach*.5+max(0.,crest)*.55));
    water*=.12+roll*1.33;
    vec3 bearings=photoBearings(R.xz,.47,.72);
    float height=clamp(R.y*1.89,.029,.96);
    vec3 clouds=photoSample(trade,bearings,height);
    vec3 aurora=photoSample(polar,bearings,height);
    vec3 air=mix(vec3(.015,.055,.097)+aurora*.44,vec3(.086,.193,.27)+clouds*.59,daylight);
    air=mix(air,vec3(.48,.124,.046)+clouds.r*vec3(.98,.43,.2),twilight*.75);
    vec2 uv=projected.xy/projected.w*.5+.5;
    float mask=step(0.,projected.w)*smoothstep(.002,.048,min(min(uv.x,1.-uv.x),min(uv.y,1.-uv.y)));
    vec2 blur=vec2(.00054,.0018+.003*abs(chop.b));
    uv+=N.xz*vec2(.079,.113)+vec2(.024,.012)*ripple.rg;
    vec4 image=texture2D(planar,uv)*.57+texture2D(planar,uv+blur)*.27+texture2D(planar,uv-blur)*.16;
    vec3 reflected=air*(1.-image.a*mask)+image.rgb*mask;
    water=mix(water,reflected,min(.94,.119+.81*fresnel));
    float key=hour*6.2831853;
    vec3 celestial=normalize(mix(vec3(-.66,.411,-1.),vec3(-.24*sin(key),.078+.67*max(0.,sun.y),-1.),daylight));
    vec3 glow=mix(vec3(.61,.85,1.),mix(vec3(1.1,1.,.86),vec3(1.74,.56,.125),twilight),daylight);
    float incidence=max(0.,dot(R,celestial));
    float shine=.03*pow(incidence,20.)+.39*pow(incidence,285.)+2.72*pow(incidence,1540.);
    if(horizon>.2){
      vec2 aim=mix(moonAim(key,horizon),solarAim(key,sun.y),daylight);
      vec2 offset=vec2(headlandAzimuth(normalize(waterRay)),-5.26*elevation)-aim;
      vec2 lobe=offset+N.xz*vec2(.29,.75)+vec2(small.x,chop.y)*.065;
      float haze=dot(lobe*vec2(13.,4.),lobe*vec2(13.,4.));
      float glitter=dot(lobe*vec2(55.,13.),lobe*vec2(55.,13.));
      shine=.24*shine+.165*exp(-haze)+1.84*exp(-glitter);
    }
    water+=glow*shine*(.45+.73*daylight)*(1.-image.a*mask);
    vec2 beam=vec2(cos(sweepAngle),sin(sweepAngle));
    vec2 toward=normalize(p-vec2(-5.,-9.));
    float cone=pow(max(.0,dot(beam,toward)),97.);
    float lamplight=pow(max(.0,dot(R,normalize(vec3(-5.,24.,-9.)-place))),27.);
    float path=pow(max(.0,dot(R,normalize(vec3(-24.,5.,-3.)-place))),94.);
    float light=(.28*cone*exp(-.036*lengthScale)+.79*lamplight+1.36*path)*(.24+max(0.,N.x*3.8));
    water+=vec3(1.,.413,.101)*light*(1.-daylight*.78);
    float apron=abs(length((p-vec2(0.,12.8))*vec2(.4,1.))-10.4);
    float axis=max(abs(p.y-15.6),abs(p.x)-34.);
    float wall=mix(axis,apron,dialMode);
    float wallFoam=1.-smoothstep(.69,3.1,wall);
    float focal=length(p-litStone);
    water+=vec3(1.54,.48,.04)*exp(-focal*.45)*(.26+abs(.58*N.z+swell.b))*(1.-fieldMode);
    water*=.52+.48*occlusion;
    float froth=crest+.48*swell.b+.32*chop.b+.19*ripple.b;
    float shore=1.-smoothstep(0.,6.9,abs(coast+1.));
    float foam=clamp(.83*shore+.82*wallFoam*(1.-fieldMode)+1.46*froth+.37*small.b,0.,1.);
    float breaks=smoothstep(.66,1.,foam);
    water=mix(water,mix(vec3(.28,.37,.46),vec3(.91,1.08,1.23),daylight),
      breaks*clamp(.63+.93*chop.z+.89*small.z,0.,1.)*proximity);
    vec3 haze=mix(vec3(.005,.013,.024),vec3(.186,.339,.463),daylight);
    haze=mix(haze,vec3(.45,.177,.083),twilight*.73);
    float whitecap=smoothstep(.16,.38,froth+small.b*.61);
    float exposure=.18+max(0.,N.z)*.77+.17*swell.b;
    water+=vec3(.4,.63,.75)*whitecap*exposure*(.32+daylight*.73)*(1.-smoothstep(90.,206.,lengthScale));
    float scatter=smoothstep(95.,781.,lengthScale);
    water=mix(water,haze,scatter);
    water+=vec3(.004,.011,.019)*smoothstep(180.,1260.,lengthScale);
    vec3 airlight=mix(vec3(.009,.024,.043),vec3(.19,.35,.48),daylight);
    water=mix(water,airlight,smoothstep(-.027,.002,elevation));
    gl_FragColor=vec4(water,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

function swell() {
  const geometry=new THREE.PlaneGeometry(2,2,157,135).rotateX(-Math.PI/2);
  const points=geometry.attributes.position;
  const rate=v=>v*(43+26*v*v+1500*v**26);
  for(let i=0;i<points.count;i++) {
    const x=points.getX(i),z=points.getZ(i);
    const dx=1/geometry.parameters.widthSegments,dz=1/geometry.parameters.heightSegments;
    geometry.attributes.uv.setXY(i,rate(x+dx)-rate(x-dx),rate(z+dz)-rate(z-dz));
    points.setXYZ(i,rate(x),0,rate(z));
  }
  return geometry;
}

export function atlantic(kit,light) {
  const mirror=kit.mirror={planar:{value:null},projector:{value:new THREE.Matrix4()}};
  const geometry=scenery('swell',swell);
  const mode=kit.exhibit.heatView ?? 'day';
  const material=new THREE.ShaderMaterial({
    uniforms:{...light,...mirror,
      fieldMode:{value:Number(mode==='map'||mode==='city')},dialMode:{value:Number(mode==='dial')},
      northsea:{value:kit.textures?.acquire?.('northsea') ?? null},
    },
    vertexShader:vertex,fragmentShader:fragment,
  });
  const water=new THREE.Mesh(geometry,material);
  water.name='Atlantic swell';
  water.userData.light=true;
  water.raycast=()=>{};
  kit.root.add(water);
}
