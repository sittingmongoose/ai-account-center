import { scenery } from './scenery.js';
import * as THREE from 'three';
import { skyPlate } from './firmament.js';
import { reefTexture } from './cove-tidepools.js';

const atmosphere=`
  ${skyPlate}
  uniform float horizon;
  float sunsetLongitude(float angle,float time) {
    float drift=.024*sin(time*.0204);
    return photoLongitude(.5+angle*(horizon>.3?2.4:.63)+drift);
  }
  vec3 atmosphereAt(vec3 d,float time,float lightning,sampler2D light) {
    float x=atan(d.x,-d.z);
    float y=asin(clamp(d.y,-1.,1.))+horizon;
    float elevation=horizon>.3 ? .134+(y+.054)*2.9 : .093+y*1.54;
    vec2 uv=vec2(sunsetLongitude(x,time),elevation);
    vec3 glow=texture2D(light,uv).rgb;
    vec3 sky=mix(vec3(1.6,.44,.133),glow*1.71,smoothstep(-.055,.227,elevation));
    return sky+vec3(.782,.74,1.2)*lightning*max(0.,.48-y);
  }
`;

export function islandSunset(kit,light) {
  kit.sky=new THREE.ShaderMaterial({
    uniforms:light,side:THREE.BackSide,depthWrite:false,
    vertexShader:`
      varying vec3 bearing;
      void main(){
        bearing=position;
        vec4 p=projectionMatrix*vec4(mat3(viewMatrix)*position,1.);
        gl_Position=p.xyww;
      }
    `,
    fragmentShader:`
      varying vec3 bearing;
      ${atmosphere}
      uniform float seconds,flash;
      uniform sampler2D sunset;
      void main() {
        vec3 d=normalize(bearing);
        gl_FragColor=vec4(atmosphereAt(d,seconds,flash,sunset),1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  kit.release(()=>kit.sky.dispose());
}

const common=`
  uniform float seconds,flare,flash,turn,sweep;
  uniform vec2 circle;
  uniform vec3 eye,molten;
  uniform sampler2D northsea,sunset,shore,caustic;
  varying vec3 localPlace;
  uniform sampler2D shoals;
  vec2 coral(vec2 point,float fold) {
    vec4 map=texture2D(shoals,(point+vec2(70.,26.))/vec2(140.,105.));
    return fold>.3 ? map.ba : map.rg;
  }
  vec3 swell(vec2 uv){
    return texture2D(northsea,uv).rgb-.502;
  }
  vec3 prism(vec2 q) {
    vec2 off=(q-vec2(0.,circle.x))/circle.y;
    float a=mod(atan(off.x,-off.y)+turn,6.283185);
    vec4 rim=texture2D(shore,vec2(a/6.283185,.5));
    return rim.rgb*rim.a*step(a,sweep)*exp(-.43*abs(length(off)-18.));
  }
  float lens(vec2 p,vec2 distortion){
    vec2 drift=vec2(.006,-.003)*seconds;
    vec3 spect=texture2D(caustic,p*.032+drift+distortion,-.42).rgb;
    vec3 shift=vec3(0.,-2.094395,2.094395)+1.13*seconds;
    vec3 weights=.5+.5*cos(shift);
    weights*=weights*weights;
    float ray=dot(spect*spect,weights)/dot(weights,vec3(1.));
    return smoothstep(.174,.557,ray);
  }
`;

const shelf=`
  uniform float horizon;
  attribute vec3 foldedPlace;
  varying vec3 localPlace;
  vec3 shoal() {
    return horizon>.3?foldedPlace:position;
  }
`;

const sand=`
  ${common}
  uniform float horizon;
  uniform sampler2D stones,sediment;
  void main() {
    vec2 p=localPlace.xz;
    vec2 q=(p-vec2(0.,circle.x))/circle.y;
    float r=length(q);
    vec3 v=normalize(eye-localPlace);
    float pool=smoothstep(6.,14.2,r);
    float coast=smoothstep(-2.08,.19,localPlace.y);
    float exposure=smoothstep(-.31,.22,localPlace.y);
    vec3 swellA=swell(p*.015+seconds*vec2(.01,-.009));
    vec3 swellB=swell(p.yx*.051+seconds*vec2(-.013,.017)+swellA.rg*.015);
    vec2 drift=(swellA.rg*.69+swellB.gr*.21)*(1.-coast);
    vec2 bed=p+drift;
    vec3 bank=swell(bed*.0063);
    vec3 stonesAt=texture2D(stones,bed*.041+bank.xy*.13).rgb;
    float grain=texture2D(sediment,bed*.157).r;
    float coarse=clamp((stonesAt.r-.224)*6.3,-.48,.56);
    float sandGrain=clamp((grain-.501)*29.,-.29,.35);
    vec2 ridgesAt=coral(bed+bank.rg*.77,horizon);
    float rim=smoothstep(.12,.62,ridgesAt.g+coarse*.37+bank.g*.47);
    float reef=max(rim,smoothstep(.061,.34,bank.b+coarse*.49+.44*bank.g));
    float channel=smoothstep(-14.,18.,p.y+bank.b*9.);
    float shelfLight=smoothstep(20.,37.,r+bank.b*11.+.21*abs(p.x))*smoothstep(-8.,25.,p.y);
    vec3 deep=mix(vec3(.003,.041,.082),vec3(.004,.104,.132),channel);
    vec3 tide=mix(vec3(.006,.145,.156),vec3(.012,.32,.275),channel);
    vec3 sand=mix(vec3(.126,.219,.179),vec3(.57,.322,.141),coast);
    sand=mix(sand,vec3(.98,.562,.263),exposure);
    vec3 bedLight=mix(tide,sand,min(1.,.54*shelfLight+coast));
    float ridges=sin(5.2*bed.y+.77*bed.x+6.*bank.r+2.4*bank.b+sin(.55*bed.x));
    float grit=smoothstep(.22,.36,coarse+.47*sandGrain);
    bedLight*=1.+coarse*.86+sandGrain*.72+.089*ridges;
    bedLight+=vec3(.42,.23,.086)*grit*coast;
    vec3 outcrop=mix(vec3(.003,.024,.036),vec3(.165,.168,.072),smoothstep(-.26,.36,coarse+.52*bank.r));
    outcrop+=vec3(.34,.16,.037)*rim*smoothstep(.25,.6,coarse+sandGrain*.32);
    bedLight=mix(bedLight,outcrop,reef*max(.93-.57*coast,rim*.92));
    bedLight*=1.-ridgesAt.r*.79;
    float shade=1.-.73*exp(-.24*pow(abs(r-18.7),2.));
    vec3 base=mix(deep*.59,bedLight,pool)*shade;
    float incoming=lens(p,drift*.057+swellB.rg*.014);
    float clarity=smoothstep(.11,.53,v.y);
    float light=incoming*(.22+.78*clarity)*(1.-exposure)*(.98-.68*reef);
    vec3 tint=mix(vec3(.034,.59,.68),vec3(1.6,1.07,.39),shelfLight);
    float filigree=pow(max(.0,incoming),1.54);
    base+=light*(base*1.83+tint*(.11+pool*(.54+filigree*.89)))*shade*(1.-.77*ridgesAt.r);
    base+=prism(bed)*(.104+.57*incoming);
    base=mix(vec3(.002,.024,.061),base,.31+.69*clarity);
    gl_FragColor=vec4(base*(.95+.69*flash),1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

const ripples=`
  uniform mat4 projector;
  uniform float seconds;
  varying vec4 projected;
  varying vec3 sight;
  ${shelf}
  varying float depth;
  varying vec2 slope;
  void main() {
    vec3 p=shoal();
    float floorHeight=p.y;
    vec2 a=vec2(.493,-.87);
    vec2 b=vec2(.132,.991);
    float f=dot(a,p.xz)*.79+seconds*1.61;
    float g=dot(b,p.xz)*1.14-seconds*1.97;
    float nearWater=1.-smoothstep(36.,55.,length(position.xz));
    float lap=smoothstep(-.87,.02,floorHeight);
    p.y=nearWater*(.036*sin(f)+.027*sin(g)+.086*lap*sin(g*.46));
    depth=p.y-floorHeight;
    slope=-nearWater*(.02844*a*cos(f)+.03078*b*cos(g));
    localPlace=p;
    vec4 world=modelMatrix*vec4(p,1.);
    projected=projector*world;
    sight=world.xyz-cameraPosition;
    gl_Position=projectionMatrix*viewMatrix*world;
  }
`;

const transmission=`
  ${atmosphere}
  varying vec3 sight;
  ${common}
  varying vec4 projected;
  varying vec2 slope;
  varying float depth;
  uniform sampler2D planar;
  void main() {
    vec2 p=localPlace.xz;
    vec3 v=normalize(eye-localPlace);
    vec2 flow=vec2(-.012,.018)*seconds;
    vec3 a=swell(p*vec2(.013,.027)+flow);
    vec3 b=swell(mat2(.936,.352,-.352,.936)*(p*vec2(.031,.079))-flow.yx*1.13+.017*a.rg);
    vec3 c=swell(p.yx*vec2(.176,.084)+flow.yx*1.86+.019*b.rg);
    float r=length(p-vec2(0.,circle.x))/circle.y;
    float lagoon=smoothstep(6.,14.6,r);
    float distanceFade=1.-smoothstep(-32.,8.,p.y);
    vec2 g=(slope+.212*a.rg+.145*b.rg+.074*c.rg)*(.57+.43*lagoon);
    vec3 n=normalize(vec3(g.x,1.,g.y));
    vec3 ray=reflect(-v,n);
    float incidence=1.-clamp(dot(n,v),0.,1.);
    float F=.022+.978*pow(incidence,5.);
    vec3 bearings=photoBearings(ray.xz,.5+.024*sin(seconds*.0204),horizon>.3?2.4:.63);
    vec3 sky=photoSample(sunset,bearings,.045+max(0.,ray.y)*1.61);
    vec2 uv=projected.xy/max(.001,projected.w)*.5+.5;
    uv+=g*vec2(.117,.314)+b.gr*.013;
    float mask=step(0.,projected.w)*smoothstep(.003,.038,min(min(uv.x,1.-uv.x),min(uv.y,1.-uv.y)));
    vec4 reflection=texture2D(planar,uv);
    vec3 reflected=sky*(1.-mask*reflection.a)+mask*reflection.rgb;
    float wave=a.b+.59*b.g+.23*c.b;
    float facet=smoothstep(.019,.135,g.y+.11*wave);
    vec3 water=mix(vec3(.003,.167,.185),vec3(.004,.052,.107),distanceFade);
    water*=max(.31,.73+.68*wave+facet*.54);
    float mirror=clamp(.09+F*.63+distanceFade*.26+facet*.29,.08,.84);
    water=mix(water,reflected*vec3(.56,.74,.96),mirror);
    vec2 hot=p-molten.xz;
    float line=((eye.x-molten.x)*hot.y)/max(1.,eye.z-molten.z);
    float fire=abs(hot.x-line+g.x*24.+b.g*3.3);
    float trail=exp(-fire*.235-.014*abs(hot.y))*smoothstep(-.61,1.7,hot.y);
    float crest=sin(p.y*3.1-seconds*2.85+1.47*a.b+3.2*b.g+.31*p.x);
    float spark=smoothstep(.036,.158,g.y+wave*.17+crest*.078);
    float boiling=1.-smoothstep(1.,8.,length(hot));
    float moltenPath=trail*(.06+1.54*spark+boiling)*(.11+.89*distanceFade);
    water+=vec3(5.23,.876,.074)*moltenPath*(.68+.48*flare);
    water+=vec3(3.21,1.63,.38)*spark*smoothstep(.46,.88,trail);
    float glitter=smoothstep(.115,.186,abs(g.y)+.17*c.z)*smoothstep(.09,.38,wave);
    float shallow=1.-smoothstep(.12,1.53,depth);
    water+=vec3(3.2,1.91,.65)*glitter*(.63+shallow);
    water+=prism(p+g*1.48)*(.28+.98*facet);
    float fall=abs(length((p-vec2(24.,-20.))*vec2(.68,1.))-2.9);
    float spray=exp(-.61*fall)+.89*exp(-.37*length(hot));
    float lap=depth+.32*wave+.17*c.r;
    float edge=1.-smoothstep(.045,.23,abs(lap-.14));
    float lace=smoothstep(.09,.37,b.r+c.b+.21*crest+.28*edge);
    float wash=1.-smoothstep(.018,.088,abs(lap-.54-.11*crest));
    float shelf=coral(p+b.gr*1.2,horizon).g;
    float impact=(1.-smoothstep(.045,.22,abs(shelf-.42+.12*wave)))*smoothstep(24.,34.,p.y);
    float fizz=clamp((c.b+b.r)*3.6+.41*crest+.41,0.,1.);
    float foam=clamp((edge*(.29+.62*fizz)+lace+.51*wash)*shallow+spray*(.17+.92*lace)
      +impact*(.28+.67*fizz)*(.73+.24*sin(3.*seconds+p.y)),0.,1.);
    water=mix(water,vec3(.98,.91,.74)+.49*lace,foam);
    water*=mix(vec3(.028,.123,.214),vec3(1.),lagoon);
    water+=flash*vec3(.22,.37,.57)*(.22+.78*lagoon);
    float horizonLine=horizon>.3?smoothstep(37.,61.,-p.y):smoothstep(61.,243.,-p.y);
    float visible=clamp(.105+.83*F+.54*distanceFade+.17*facet+.48*glitter+foam+.64*moltenPath,.1,.98);
    if(horizonLine>0.)water=mix(water,atmosphereAt(normalize(sight),seconds,flash,sunset),horizonLine);
    visible=mix(visible,1.,horizonLine);
    gl_FragColor=vec4(water,visible);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

function lagoonFloor() {
  const geometry=new THREE.PlaneGeometry(100,100,62,60).rotateX(-Math.PI/2);
  const pos=geometry.attributes.position;
  const folded=pos.clone();
  const stretch=x=>x+Math.sign(x)*683*Math.pow(Math.abs(x)*.02,48);
  const basin=(x,z)=>1.97*(1-THREE.MathUtils.smoothstep(Math.hypot(x,z-4),6,16));
  for (let i=0;i<pos.count;i++) {
    const x=stretch(pos.getX(i)), z=stretch(pos.getZ(i));
    const coast=39.9-Math.min(9.,.011*x*x)+1.17*Math.sin(.26*x)+.53*Math.sin(.83*x+.37*z);
    const bank=THREE.MathUtils.smoothstep(z-coast,-8.7,3.2);
    const depth=-2.12+2.57*bank;
    pos.setXYZ(i,x,depth-basin(x,z),z);
    const u=2.83*x, v=1.86*z;
    folded.setXYZ(i,u,depth-basin(u,v),v);
  }
  geometry.setAttribute('foldedPlace',folded);
  geometry.deleteAttribute('normal');
  geometry.deleteAttribute('uv');
  return geometry;
}

export function lagoonWater(kit,light) {
  const sample=name=>({value:kit.textures?.acquire(name)??null});
  const uniforms={...light,shoals:reefTexture(kit),caustic:sample('caustic'),northsea:sample('northsea'),stones:sample('basalt'),sediment:sample('arid')};
  const floor=scenery('lagoon',lagoonFloor);
  const folded=floor.attributes.foldedPlace;
  floor.boundingSphere=new THREE.Sphere(new THREE.Vector3(),Math.hypot(folded.getX(0),folded.getZ(0),5));
  const sandbed=new THREE.Mesh(floor,
    new THREE.ShaderMaterial({uniforms,vertexShader:`
      ${shelf}
      void main(){
        localPlace=shoal();
        gl_Position=projectionMatrix*modelViewMatrix*vec4(localPlace,1.);
      }
    `,fragmentShader:sand}));
  sandbed.name='Cove shallows';
  const water=new THREE.Mesh(floor,new THREE.ShaderMaterial({
    uniforms,transparent:true,depthWrite:false,vertexShader:ripples,fragmentShader:transmission,
  }));
  water.renderOrder=-16;
  water.name='Cove surface';
  for (const mesh of [sandbed,water]) {
    mesh.userData.light=true;
    mesh.raycast=()=>{};
    kit.root.add(mesh);
  }
}
