import { platform } from './metro-layout.js';
import { shaderFloat } from './motion-phase.js';
import { concourse, glass } from './skyline-arcade.js';
export { motion, lamp, rigid, setback, streetside } from './skyline-arcade.js';

const iron=0x172636,blue=0x233952,bronze=0xa36135,gold=0xe7a762,marble=0x64534d;
const china=0x99b1bf,honey=0xffb85a,lens=0x89d8ec;
export const facade=-4.5;

function roof(t,a) {
  return [Math.cos(t)*a,7.39+Math.sin(t)*(a-1.07)];
}

export function westHall({box,ring,loft,geometry,face},end,panes) {
  function bar(x,y,s,w,h,d,tint,light) {
    box(x,y,s+end,w,h,d,tint,light);
  }
  function arch(s,length,inner,outer,count,tint,light=0) {
    for(let i=0;i<count;i++) {
      const a=i*Math.PI/count,b=(i+1)*Math.PI/count;
      const shape=[roof(a,inner),roof(a,outer),roof(b,outer),roof(b,inner)];
      loft([ring(shape,end+s),ring(shape,end+s+length)],tint,light);
    }
  }
  if(panes) {
    arch(.34,25.47,2.87,2.889,12,0x316a8c,-2);
    return geometry();
  }
  const run=(x,y,w,h,tint,glow)=>bar(x,y,platform.length/2,w,h,platform.length,tint,glow);
  concourse(face);
  run(0,3.968,5.97,.45,marble);
  run(0,4.213,platform.width,.057,iron);
  run(0,3.54,3.66,.39,blue);
  for(let n=0;n<73;n++) bar(0,4.31,.21+n*.431,1.98,.14,.196,iron);
  for(const sign of [-1,1]) {
    run(sign*.54,4.49,.062,.14,iron);
    run(sign*.54,4.58,.118,.07,china,.12);
    run(sign*2.03,4.72,1.827,.954,blue);
    run(sign*2.05,5.204,1.785,.054,marble);
    run(sign*1.193,5.236,.123,.033,gold,.65);
    run(sign*2.94,4.99,.127,.61,bronze);
    run(sign*3.011,4.87,.071,.092,honey,1.87);
    run(sign*2.918,7.4,.22,.29,bronze);
    run(sign*2.716,7.3,.106,.073,honey,2.31);
    run(sign*2.931,5.67,.1,.068,china);
    for(let i=0;i<6;i++) {
      const s=.31+i*5.084;
      bar(sign*2.77,6.323,s,.176,2.32,.211,blue);
      bar(sign*2.77,5.42,s,.286,.397,.32,bronze);
      bar(sign*2.77,7.031,s,.316,.26,.361,gold);
      if(i<5) {
        bar(sign*2.38,5.56,s+2.61,.453,.124,1.61,bronze);
        bar(sign*2.605,5.685,s+2.61,.086,.7,1.61,iron);
        bar(sign*2.567,6.74,s+2.61,.083,.471,1.59,blue);
        bar(sign*2.505,6.729,s+2.61,.038,.25,1.354,lens,-3);
      }
    }
    for(let i=0;i<2;i++){
      const y=i===0?8.703:9.042;
      bar(sign*(i===0?2.09:1.27),y,13,.071,.104,26,bronze);
    }
    bar(sign*2.36,5.86,29.01,1.82,3.04,6.4,marble,facade);
    bar(sign*2.78,8.21,29.01,.52,2.24,6.37,blue,facade);
    bar(sign*2.4,6.33,25.77,.28,2.35,.12,gold);
    bar(sign*1.473,6.18,25.74,.12,.164,.083,lens,-4);
    for(const offset of [.49,25.77]) {
      bar(sign*2.789,6.48,offset,.119,.354,.137,0xffcd84,3.2);
    }
  }
  for(let i=0;i<7;i++){
    const s=.735+5.04*i;
    bar(.634,1.722,s,.97,3.443,.813,marble);
    bar(.634,.167,s,1.28,.334,1.164,iron);
    bar(.634,3.14,s,2.236,.431,1.177,bronze);
    loft([ring([[-.03,2.06],[1.17,2.06],[2.86,3.42],[-2.69,3.42]],s+end-.331),
      ring([[-.03,2.06],[1.17,2.06],[2.86,3.42],[-2.69,3.42]],s+end+.331)],blue);
  }
  for(let i=0;i<6;i++) arch(.235+5.084*i,.123,2.765,2.992,10,i===0?gold:iron,.127);
  arch(.158,.081,2.695,2.752,12,honey,1.98);
  arch(25.81,6.39,1.421,2.97,10,marble,facade);
  arch(25.64,.156,1.429,2.063,12,bronze);
  bar(0,6.33,31.89,4.65,5.03,.21,0x0d121b,facade);
  bar(0,9.427,28.99,6.2,.38,6.484,blue);
  bar(0,9.372,13,.22,.135,26,bronze);
  bar(0,8.466,.17,1.04,1.032,.188,iron);
  bar(0,8.466,.057,.945,.944,.059,honey,-1);
  for(let i=0;i<17;i++) {
    const y=.1525+i*.306;
    bar(3.63,y,5.53-i*.297,1.306,.306,.334,marble);
    if(i%3===0) bar(3.63,y+.128,5.71-i*.297,1.31,.053,.024,honey,1.12);
  }
  bar(3.64,5.09,.44,1.4,.23,.938,marble);
  return geometry();
}

export function headhouse(box,ring,loft) {
  const section=[[-2.89,9.08],[2.89,9.08],[2.77,9.34],[0,9.93],[-2.77,9.34]];
  loft([ring(section,-19.73),ring(section,-14.28)],blue,-5);
  box(0,9.951,-17,.146,.081,5.73,gold,.3);
  for(const s of [-1,1]) {
    box(s*2.81,9.33,-17,.178,.131,5.86,bronze);
    box(s*3.63,9.15,-17,.182,.154,6.11,gold,.18);
    box(s*3.29,8.56,-13.791,.244,.447,.25,honey,2.3);
    for(const z of [-19.45,-17.08,-14.64]) {
      box(s*3.78,4.36,z,.144,8.72,.329,bronze);
      box(s*3.727,8.32,z,.327,.47,.5,marble);
    }
  }
  const rib=section.map(([x,y])=>[x*1.02,y+.048]);
  for(const z of [-19.55,-17.83,-16.13,-14.39]) {
    loft([ring(rib,z-.064),ring(rib,z+.064)],bronze,.12);
  }
  box(0,8.86,-13.67,5.99,.171,.212,gold,.76);
}

export const fittings=`
  ${glass}
  bool coated(vec4 coat,float tag){
    return abs(coat.a-tag)<.25;
  }
  float boxStep(float x,float edge){
    float w=max(fwidth(x),1e-4);
    vec2 a=vec2(x-.5*w,x+.5*w);
    vec2 F=floor(a)*(1.-edge)+max(fract(a)-edge,0.);
    return (F.y-F.x)/w;
  }
  float band(float x,float lo,float hi,float aa){
    return smoothstep(lo-aa,lo+aa,x)*(1.-smoothstep(hi-aa,hi+aa,x));
  }
  float arched(vec2 q,float w,float sill,float spring){
    return q.y>spring ? length(vec2(q.x,q.y-spring))-w : max(abs(q.x)-w,sill-q.y);
  }
  vec3 terminalFace(vec3 c,vec3 p,float fresnel){
    vec3 face=abs(cross(dFdx(p),dFdy(p)));
    if(face.y>max(face.x,face.z)) return c;
    bool end=face.x>face.z;
    float s=${shaderFloat(platform.x)}-p.x;
    float u=end ? p.z-${shaderFloat(platform.z)} : s-29.005;
    float aa=max(.004,length(fwidth(vec2(u,p.y))));
    float flank=abs(u)-2.36;
    float bay=end ? (abs(u)<1.45 ? u : flank) : u-2.13*floor(u/2.13+.5);
    float w=end ? (abs(u)<1.45 ? 1.12 : .34) : .5;
    float sill=end && abs(u)<1.45 ? 4.42 : 4.75;
    float spring=end ? (abs(u)<1.45 ? 6.62 : 6.45) : 6.55;
    vec2 q=vec2(bay,p.y);
    float d=arched(q,w,sill,spring);
    float opening=1.-smoothstep(-aa,aa,d);
    float pane=1.-smoothstep(-aa,aa,d+.075);
    float pier=end ? max(band(abs(u),1.45,1.7,aa),band(abs(u),3.04,3.4,aa))
      : max(band(abs(bay),.88,1.2,aa),band(abs(u),3.02,3.4,aa));
    vec3 stone=c*(p.y<4.46 ? .78 : 1.)*(1.+.28*pier+.34*band(p.y,4.46,4.57,aa));
    stone+=vec3(.39,.167,.048)*.5*exp(-.84*abs(p.y-6.8))*(1.+.4*pier)+vec3(.06,.034,.014)*pier*(.5+fresnel);
    stone=mix(stone,vec3(.5,.29,.11)*(.62+fresnel),band(p.y,7.3,7.46,aa));
    if(!end) {
      float oculus=length(vec2(bay,p.y-8.28));
      stone=mix(stone,vec3(.36,.2,.08)*(.6+fresnel),1.-smoothstep(.27-aa,.27+aa,oculus));
      stone=mix(stone,vec3(.98,.55,.2)*.82,1.-smoothstep(.2-aa,.2+aa,oculus));
    }
    float muntin=w*.5;
    float vertical=p.y>spring
      ? length(q-vec2(0.,spring))*abs(sin(atan(bay,p.y-spring)*4.))*.25
      : abs(bay-muntin*floor(bay/muntin+.5));
    float transom=min(abs(p.y-spring),abs(p.y-.5*(sill+spring)));
    float bars=1.-smoothstep(.022-aa,.022+aa,min(vertical,transom));
    vec3 room=vec3(.95,.5,.17)*(.5+.38*smoothstep(sill,spring+w,p.y))+vec3(.05,.12,.19)*(.35+fresnel);
    vec3 glazing=mix(room,vec3(.12,.075,.035)*(.6+fresnel),bars);
    vec3 frame=vec3(.4,.23,.095)*(.55+fresnel);
    return mix(mix(stone,frame,opening),glazing,pane);
  }
  vec3 stationLight(vec3 c, vec4 coat, vec3 p, vec3 view, float fresnel, vec4 dispatch) {
    float s=${shaderFloat(platform.x)}-p.x;
    if(coated(coat,-5.)) {
      float span=abs(p.x+33.);
      vec2 panel=vec2(span*1.451,(p.z+19.58)*1.732);
      vec2 line=abs(fract(panel)-.5);
      float edge=max(line.x,line.y);
      float aw=max(fwidth(panel.x),fwidth(panel.y));
      float glass=1.-smoothstep(.36-aw,.48+aw,edge);
      float wave=15.*p.z+2.*floor(panel.x)+.28*dispatch.z;
      float bay=.5+.5*sin(wave)*(1.-smoothstep(.8,2.4,fwidth(15.*p.z)));
      vec3 sky=vec3(.052,.144,.217)*(.57+fresnel);
      return mix(vec3(.082,.049,.021),sky+vec3(.96,.48,.137)*(.27+.63*bay),glass*(1.-smoothstep(1.89,2.94,span)));
    }
    if(coated(coat,-2.)) {
      float bars=s*.7868;
      float turn=atan(p.y-7.39,p.z-${shaderFloat(platform.z)})*7.63944;
      float bar=abs(fract(bars)-.5);
      float join=abs(fract(turn)-.5);
      float bw=fwidth(bars),jw=fwidth(turn);
      float joint=max(1.-smoothstep(.014-bw,.049+bw,bar),1.-smoothstep(.024-jw,.09+jw,join));
      float streak=sin(19.*s+.24*sin(p.z*9.)+dispatch.z*.247)*(1.-smoothstep(.8,2.4,fwidth(19.*s)));
      float shade=mix(.119,.39,fresnel)+.058*streak;
      return mix(vec3(.105,.266,.425)*shade,vec3(.142,.093,.053),joint);
    }
    if(coated(coat,-1.)) {
      vec2 q=vec2(p.z-${shaderFloat(platform.z)},p.y-8.466);
      float a=atan(q.x,q.y);
      float ring=length(q);
      float hand=smoothstep(.925,.989,cos(a-.1*dispatch.z))*step(ring,.331);
      float hour=step(.97,cos(a-2.1))*step(ring,.199);
      float marks=step(.81,cos(12.*a))*step(.31,ring);
      return mix(1.71*coat.rgb,vec3(.037,.024,.013),max(max(hour,hand),max(marks,step(.42,ring))));
    }
    if(coated(coat,-3.)) {
      float pixel=boxStep(7.1*(s+.31*dispatch.z),.39);
      return coat.rgb*(.19+1.24*pixel)*(.37+.63*boxStep(17.1*p.y,.2));
    }
    if(coated(coat,-4.)) return mix(vec3(3.9,.038,.018),vec3(.036,2.8,1.05),dispatch.y);
    if(coated(coat,${facade})) return terminalFace(c,p,fresnel);
    if(s>25.76 && p.y>9.6) {
      vec2 roof=vec2((s-25.76)*1.25,p.z-12.);
      float skylight=(1.-smoothstep(1.4,2.,abs(p.z-${shaderFloat(platform.z)})))*smoothstep(.35,.65,min(s-25.76,32.16-s));
      vec2 bar=abs(fract(roof)-.5);
      float panes=1.-smoothstep(.31,.48,max(bar.x,bar.y));
      c+=vec3(.277,.156,.071)*(.18+.82*panes)*skylight;
    }
    if(s>0. && p.y>4.2){
      float warm=exp(-.84*abs(p.y-6.8))*smoothstep(0.,2.,s);
      c+=vec3(.39,.167,.048)*warm*(.4+.6*pow(abs(cos(.618*s-.17)),4.));
    }
    return c*(.48+.52*smoothstep(0.,1.25,p.y));
  }
`;
