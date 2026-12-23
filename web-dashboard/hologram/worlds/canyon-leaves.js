import { drift, tumbling } from './drift.js';

const leaves = 340, stations = 8, span = 88, detail = 12;
const meander = [2.4,.085], sway = 1.3;

function course(lane,x) {
  return lane[0]+lane[1]*x+meander[0]*Math.sin(meander[1]*x+lane[2]);
}

export function leafLanes(ground) {
  let seed = 60919;
  const random = () => (seed = seed*16807%2147483647)/2147483647;
  const paths = [];
  while (paths.length<leaves*12) {
    const front = random()<.74;
    const line = [front ? 9+43*random() : -52+38*random(),.24*random()-.12,random()*Math.PI*2,random()];
    const heights = Array.from({length:(stations-1)*detail+1},(_,i)=>{
      const x = -span+2*span*i/((stations-1)*detail), z = course(line,x);
      return Math.max(ground(x,z-sway),ground(x,z),ground(x,z+sway));
    });
    const ridge = Array.from({length:stations},(_,i)=>Math.max(...heights.slice(Math.max(0,(i-1)*detail),(i+1)*detail+1)));
    if (Math.max(...ridge)>30) continue;
    paths.push(...line,...ridge);
  }
  return new Float32Array(paths);
}

const move = `
  uniform float seconds,reveal;
  attribute vec4 lane,near,far;
  float ridge(float u){
    float k=u*${(stations-1).toFixed(1)},i=min(floor(k),${(stations-2).toFixed(1)}),f=smoothstep(0.,1.,k-i);
    vec4 a=i<4. ? near : far,b=i<3. ? near : far;
    return mix(a[int(mod(i,4.))],b[int(mod(i+1.,4.))],f);
  }
  vec3 leafAt(float u,float gust){
    float x=mix(-${span.toFixed(1)},${span.toFixed(1)},u);
    float loft=1.6+35.*seed.y*seed.y+1.9*sin(gust*1.31)+1.1*sin(gust*2.17+seed.w*6.);
    return vec3(x,ridge(u)+max(1.3,loft),lane.x+lane.y*x+${meander[0].toFixed(3)}*sin(${meander[1].toFixed(3)}*x+lane.z)+${sway.toFixed(2)}*sin(gust*1.7));
  }
  Mote launch(){
    float pace=5.4+4.2*seed.z,turn=seconds*pace/${(2*span).toFixed(1)}+seed.x*7.,u=fract(turn);
    float gust=seconds*(.62+.3*seed.w)+seed.y*30.;
    u=clamp(u+.012*sin(gust),0.,1.);
    float leaf=step(.34,seed.w);
    float spin=seconds*(2.1+3.4*seed.z)+seed.x*50.,roll=gust*1.9+.8*sin(spin*.5);
    float plane=sin(spin+.6*sin(gust*2.3));
    float backlit=.5+.5*plane;
    vec3 gold=mix(vec3(.24,.066,.022),mix(vec3(.98,.43,.1),vec3(.84,.23,.065),seed.z),backlit*backlit);
    vec3 dust=vec3(2.3,1.42,.72)*(.35+.65*pow(backlit,3.));
    float shown=smoothstep(0.,.06,u)*(1.-smoothstep(.94,1.,u))*reveal;
    return Mote(leafAt(u,gust),vec3(0.),mix(.07+.06*seed.y,.62+.62*lane.w*lane.w,leaf),vec4(mix(dust,gold,leaf),mix(.75,1.,leaf)*shown),
      vec4(cos(roll),sin(roll),.2+.8*abs(plane),leaf));
  }
`;

const paint = `
  ${tumbling}
  vec4 surface(){
    if(pose.w<.5){
      float r=dot(film,film);
      return vec4(tint.rgb,tint.a*pow(max(0.,1.-r),2.4));
    }
    vec2 q=turned(film*1.04);
    q.x+=.16*q.y*q.y;
    float y=clamp(q.y*.5+.5,0.,1.),width=.62*pow(4.*y*(1.-y),.72)*(1.18-.5*y);
    float edge=abs(q.x)-width,soft=fwidth(edge)+.02;
    float blade=(1.-smoothstep(-soft,soft,edge))*step(abs(q.y),1.);
    float rib=1.-smoothstep(.02,.07,abs(q.x));
    float vein=.5+.5*cos(22.*(q.y-.55*abs(q.x)));
    vec3 color=tint.rgb*(.82+.3*vein*vein)*(1.-.45*rib)*(1.12-.3*smoothstep(-.3,0.,edge));
    return vec4(color,tint.a*blade);
  }
`;

export function windblownLeaves(uniforms,paths) {
  const part = offset=>paths.filter((_,i)=>Math.floor(i%12/4)===offset);
  const lanes = {lane:part(0),near:part(1),far:part(2)};
  return drift({name:'Windblown leaves',count:leaves,density:210000,lanes,uniforms,move,paint});
}
