import { scenicProfile } from './scenic-depth.js';
import * as THREE from 'three';
import { skyPlate } from './firmament.js';
import { artwork } from './artwork.js';

const common = `
  ${skyPlate}
  uniform float seconds;
  varying vec2 panel;
  flat varying vec4 detail;
  float pulse(float seed) {
    return .18+.82*smoothstep(.42,.96,sin(seconds*2.68+seed));
  }
`;

const finish = `
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
`;

const facade = () => `
  ${common}
  varying vec3 site, eye;
  varying float distanceFade;
  vec3 hash(vec2 p) {
    vec3 h = fract(p.xyx*vec3(.1031,.103,.0973));
    h += dot(h,h.yzx+33.33);
    return fract((h.xxy+h.yzz)*h.zyx);
  }
  float bar(float d,float width,float pixel) {
    return 1.-smoothstep(width-pixel,width+pixel,abs(d));
  }
  ${artwork.interiors}
  ${artwork.finishes}
  void main() {
    vec3 v=normalize(eye);
    vec3 n=normalize(cross(dFdx(site),dFdy(site)));
    float scale=max(.0001,length(fwidth(site))*.48);
    vec2 aa=max(vec2(.0001),fwidth(panel)*.55);
    float kind=detail.x;
    float seed=detail.z;
    float facing=clamp(dot(n,v),0.,1.);
    float rim=pow(1.-facing,3.);
    float key=.57+.43*dot(n,vec3(-.66,.69,.27));
    float finishTone=.69+.52*fract(seed*.457);
    vec3 metal=mix(vec3(.026,.043,.064),vec3(.094,.061,.03),step(.5,detail.y)*step(detail.y,2.)+step(3.5,detail.y));
    metal*=(key+.82*rim)*finishTone;
    vec3 along=vec3(n.z,0.,-n.x);
    vec2 st=abs(n.y)>.82 ? site.xz : vec2(dot(site,along),site.y);
    vec3 r=reflect(-v,n);
    float horizon=pow(abs(sin(16.*r.x+11.*r.z+2.*r.y)),12.);
    vec3 glass=vec3(.009,.021,.039)*(.53+1.4*rim+.83*horizon)*finishTone;
    vec3 weather=vec3(1.);
    if (distanceFade<.64 && scale<.19) {
      float fine=(1.-smoothstep(.054,.19,scale))*(1.-smoothstep(.41,.64,distanceFade));
      float level=max(0.,log2(scale*762.));
      float grit=textureLod(aggregate,st*.37,level).r;
      float drips=textureLod(aggregate,st*vec2(.716,.052),level).r;
      vec2 wet=textureLod(grain,st*vec2(.39,.105),max(0.,level-1.)).rg-.5;
      float damp=smoothstep(.041,.093,drips+wet.x*.57);
      float mineral=clamp(.47+8.42*grit,.59,1.57);
      weather=mix(vec3(1.),vec3(1.09,.986,.936)*mineral*(1.23-.51*damp),fine);
      vec3 u=photoBearings(r.xz,.584,.95493);
      float elevation=clamp(.65+r.y*1.42+.024*damp,.01,.99);
      vec2 shift=wet*vec2(.28,.47);
      float lod=max(0.,level-2.92);
      vec3 reflected=textureLod(city,vec2(r.x<0.?u.x:u.y,elevation)+shift,lod).rgb;
      float blend=min(u.z,1.-u.z);
      if(blend>0.) reflected=mix(reflected,textureLod(city,vec2(r.x<0.?u.y:u.x,elevation)+shift,lod).rgb,blend);
      glass+=fine*(reflected*(.47+rim*1.16)+vec3(.047,.079,.11)*damp*(.21+rim));
    }
    vec3 masonry=stone(st,scale,metal,weather)*(.22+.62*key+.37*rim);
    vec2 ray=-vec2(dot(along,v),v.y)/max(.09,facing);
    vec3 color;
    if (kind==OFFICE) color=offices(ray,masonry,glass,aa);
    else if (kind==LOBBY || kind==DOOR) color=shop(ray,glass,metal,aa);
    else color=detailFinish(metal,masonry,glass,weather,aa,key);
    float lowMist=exp(-max(0.,site.y)*.15);
    float basin=smoothstep(22.,96.,length(site.xz));
    float streetFog=.5+.5*sin(.133*site.x+.192*site.z+.32*seconds);
    float density=.017+.456*basin+(.073+.27*streetFog)*lowMist;
    float lamps=exp(-.23*abs(site.x-35.25))+exp(-.32*abs(site.z-7.22));
    float streetlight=lamps*exp(-.351*abs(site.y-3.42))*(1.-distanceFade);
    color+=vec3(.063,.029,.009)*streetlight*(.49+key+rim);
    vec3 air=mix(vec3(.009,.015,.026),vec3(.017,.039,.067),basin);
    float midtown=exp(-.0027*pow(abs(site.x+35.),2.));
    air+=basin*vec3(.041,.011,.013)*midtown;
    color+=vec3(.159,.061,.019)*lowMist*streetFog*basin;
    float flash=mod(seconds+2.1,17.9);
    float lightning=exp(-10.*abs(flash-6.))+.42*exp(-11.*abs(flash-6.29));
    color=mix(color*(1.-.29*distanceFade),air,density)*(1.+lightning*key);
    gl_FragColor=vec4(color,1.);
    ${finish}
  }
`;

export function districtMaterial(time,textures,depth) {
  return new THREE.ShaderMaterial({
    side:THREE.DoubleSide,
    defines:Object.fromEntries(Object.entries(artwork.blocks.finish).map(([name,value])=>[name.toUpperCase(),value+'.0'])),
    uniforms:{
      ...depth,seconds:time,
      grain:{value:textures?.acquire('grain') ?? null},
      aggregate:{value:textures?.acquire('asphalt') ?? null},
      city:{value:textures?.acquire('metropolitan') ?? null},
    },
    vertexShader:`
      ${artwork.night.recession}
      ${scenicProfile}
      attribute vec4 finish;
      attribute vec2 lotSite;
      flat varying vec4 detail;
      varying vec2 panel;
      varying vec3 site, eye;
      varying float distanceFade;
      void main() {
        site = position;
        panel = uv;
        detail = finish;
        vec4 world = modelMatrix*(vec4(wardAt(position,lotSite),1.)+scenicOffset(lotAnchor(lotSite)));
        eye = (cameraPosition*world.w-world.xyz)*mat3(modelMatrix);
        distanceFade = smoothstep(40.,112.,length(site.xz));
        gl_Position = projectionMatrix*viewMatrix*world;
      }
    `,
    fragmentShader:facade(),
  });
}

export function spillMaterial(time,textures,depth) {
  return new THREE.ShaderMaterial({
    uniforms:{...depth,seconds:time,grain:{value:textures?.acquire('grain') ?? null}},
    transparent:true, depthWrite:false, forceSinglePass:true,
    vertexShader:`
      ${artwork.night.recession}
      ${scenicProfile}
      attribute vec4 finish;
      attribute vec2 lotSite;
      flat varying vec4 detail;
      varying vec2 panel;
      varying vec3 eye;
      varying float range;
      void main() {
        vec4 local=vec4(wardAt(position,lotSite),1.)+scenicOffset(lotAnchor(lotSite));
        eye=(cameraPosition*local.w-(modelMatrix*local).xyz)*mat3(modelMatrix);
        range=length(position.xz);
        vec4 view = modelViewMatrix*local;
        if (finish.x > .5) view.xy += uv*finish.y*length(modelViewMatrix[0].xyz);
        gl_Position = projectionMatrix*view;
        panel = uv;
        detail = finish;
      }
    `,
    fragmentShader:`
      ${common}
      uniform sampler2D grain;
      varying vec3 eye;
      varying float range;
      void main() {
        float fade = 1.-.77*smoothstep(38.,101.,range);
        vec3 glow;
        float opacity;
        if (detail.x < -.5) {
          vec2 p=panel*vec2(4.,-4.);
          vec2 uv=(p+detail.yz)*vec2(.116,.11);
          vec2 grit=texture2D(grain,uv).rg-.5;
          vec2 flow=texture2D(grain,uv*.38+vec2(-.18,.06)*seconds).rg-.5;
          float r=length(p);
          float aa=max(.01,fwidth(r)*.5);
          vec2 v=eye.xz/max(.01,length(eye.xz));
          float d=dot(v,p);
          float spread=abs(dot(vec2(-v.y,v.x),p)+(grit.x+flow.x)*(.38+.56*r));
          float streak=exp(-spread*4.-r*(.39+.54*abs(normalize(eye).y)))*smoothstep(.0,.48,d);
          float pool=exp(-r*.86)*(.76+grit.y);
          float lens=1.-smoothstep(.19-aa,.19+aa,r);
          float brass=1.-smoothstep(.026,.026+aa,abs(r-.33));
          vec3 amber=vec3(1.,.48,.158);
          glow=amber*(3.2*lens+.47*brass+.51*streak+.18*pool);
          opacity=clamp(lens+brass+pool+streak,0.,1.)*(1.-smoothstep(3.,4.,r));
        } else if (detail.x < .5) {
          vec2 size = detail.yz;
          vec2 wall = abs(panel)*(size+2.5)-size;
          float side=max(max(wall.x,wall.y),(wall.x+wall.y+1.08)*.7071);
          float along=min(wall.x,wall.y);
          float face=wall.x>wall.y ? (panel.x>0. ? 0. : 2.) : (panel.y>0. ? 1. : 3.);
          float tenant=mod(floor(detail.w*exp2(-2.*face)),4.);
          vec2 offset=vec2(side-.41,along+1.27);
          float pool=exp(-1.53*dot(offset,offset));
          float falloff=1.-smoothstep(.0,2.45,max(.0,side));
          float splash=exp(-.86*abs(side-.34))*smoothstep(-.08,.55,side);
          float bars=.79+.21*cos(along*6.79+1.27);
          vec3 light=tenant==3. ? vec3(.083,.162,.275) : vec3(.337,.139,.038);
          float window=tenant==0. ? .03 : tenant==1. ? .68 : .41;
          glow=vec3(.004,.007,.011)+(light*window*bars+vec3(.382,.162,.057)*pool)*splash;
          opacity=falloff*mix(.85,.51,smoothstep(-.13,.38,side));
        } else {
          float radius = length(panel);
          float disc = 1.-smoothstep(.051,.075+fwidth(radius),radius);
          float halo = exp(-5.3*radius)*(1.-smoothstep(.69,1.,radius));
          float glare=exp(-34.*abs(panel.y)-4.6*abs(panel.x));
          bool red = detail.x > 1.5;
          glow = red ? vec3(1.84,.048,.017)*pulse(detail.z) : vec3(1.53,.726,.209);
          opacity = clamp(disc+halo*.57+glare*.094,0.,1.);
        }
        gl_FragColor = vec4(glow,opacity*fade);
        ${finish}
      }
    `,
  });
}
