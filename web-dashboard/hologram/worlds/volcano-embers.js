import { drift, tumbling } from './drift.js';

const halo = 2.7;

const lava = `
  vec3 lava(float heat){
    return mix(vec3(.62,.03,.004),vec3(3.6,.98,.09),smoothstep(.04,.7,heat))+vec3(2.2,1.7,.5)*smoothstep(.62,1.,heat);
  }
`;

const move = `
  uniform float seconds,reveal,flare;
  uniform vec3 vent;
  uniform vec4 brink;
  float climb(float gone,float updraft){
    return 6.75*gone*(1.-gone)*mix(gone,1.-gone,updraft);
  }
  float belowGlass(vec3 at){
    return dot(brink.xyz,at)+brink.w;
  }
  vec3 emberAt(vec3 fate,float gone,float swirl,float size){
    vec2 landing=vec2(mix(-60.,68.,fate.x),mix(2.,68.,sqrt(fate.y)));
    float updraft=fate.z*fate.z,crest=mix(.667,.333,updraft);
    vec3 peak=vec3(mix(vent.xz,landing,mix(crest,crest*crest,updraft)),vent.y*(1.-crest)).xzy;
    float spare=5.*size+.8+5.*fract(7.*fate.x);
    float lift=clamp((spare-belowGlass(peak))/(brink.y*climb(crest,updraft)),2.,9.+60.*updraft);
    vec3 at=vec3(mix(vent.xz,landing,mix(gone,gone*gone,updraft)),vent.y*(1.-gone)+lift*climb(gone,updraft)).xzy;
    return at+smoothstep(0.,.3,gone)*(1.-smoothstep(.86,1.,gone))*vec3(1.8*sin(swirl)+.6*sin(2.3*swirl),.8*sin(1.7*swirl+1.),1.2*cos(1.3*swirl));
  }
  float inGlass(vec3 at,float size){
    return smoothstep(2.,5.,belowGlass(at)/size);
  }
  Mote launch(){
    float life=9.+6.*seed.z,turn=seconds/life+seed.x*19.,u=fract(turn);
    vec3 fate=chance(vec2(seed.y*311.,floor(turn)));
    float swirl=seconds*(.8+.7*seed.y)+seed.w*40.;
    float gone=u*(1.52-.52*u);
    float tumble=seconds*(1.6+2.4*seed.z)+seed.x*50.,plane=sin(tumble),roll=.7*swirl+seed.y*9.;
    float heat=1.-smoothstep(.2+.62*seed.w,.62+.8*seed.w,u);
    heat*=.76+.24*sin(swirl*4.3)*sin(swirl*2.9+1.);
    float size=(.15+.26*seed.y*seed.y)*${halo.toFixed(1)};
    vec3 at=emberAt(fate,gone,swirl,size);
    size*=mix(.34,1.,smoothstep(.06,.5,gone));
    float shown=smoothstep(.02,.1,u)*(1.-smoothstep(.94,1.,u))*reveal*inGlass(at,size);
    return Mote(at,vec3(0.),size,vec4(vec3(.36,.25,.33)*(.62+.5*plane),shown),
      vec4(cos(roll),sin(roll),.3+.7*abs(plane),heat*.99+floor(seed.y*seed.w*4096.)));
  }
`;

const paint = `
  ${lava}
  ${tumbling}
  vec4 surface(){
    vec2 q=turned(film*${halo.toFixed(1)});
    float cut=floor(pose.w),heat=fract(pose.w)/.99;
    vec4 torn=fract(cut*vec4(.7548,.5698,.3247,.8567));
    float edge=max(max(dot(q,vec2(.82+.4*torn.x,.38)),dot(q,vec2(-.7-.5*torn.y,.44))),max(dot(q,vec2(.24,-.86-.5*torn.z)),q.y*(.72+.4*torn.w)-.3*q.x));
    edge+=.09*sin(7.*q.x+cut)*cos(6.*q.y+1.7*cut);
    float flake=1.-smoothstep(.76,1.02,edge);
    float r=dot(film,film);
    float glow=heat*exp(-9.*r)*(1.-smoothstep(.6,1.,r));
    float burning=clamp(heat*1.25-.3*(1.-smoothstep(.1,.9,edge)),0.,1.);
    vec3 body=mix(tint.rgb,lava(heat),burning);
    float a=max(flake,.4*glow);
    vec3 color=mix(lava(heat*.62),body,flake/max(.001,flake+glow*(1.-flake)));
    return vec4(color,tint.a*a);
  }
`;

export function embers(uniforms) {
  return drift({name:'Drifting embers',count:460,density:210000,uniforms,move,paint});
}
