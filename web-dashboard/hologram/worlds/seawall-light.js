import { capeShadow } from './cape-shadow.js';
const output=`
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

const illumination=`
  uniform float daylight,twilight,sweepAngle,seconds;
  uniform vec3 perspective,sun;
  uniform vec2 litStone;
  varying vec3 p;
  vec3 keyDirection(){
    vec3 d=mix(vec3(-.32,.46,-.94),sun,daylight);
    return normalize(vec3(d.x,max(.08,d.y),d.z));
  }
  float sweep(){
    vec2 axis=normalize(p.xz+vec2(5.,9.));
    return pow(max(0.,dot(axis,vec2(cos(sweepAngle),sin(sweepAngle)))),76.);
  }
  float selected(){
    vec2 delta=p.xz-litStone;
    return exp(-.38*dot(delta,delta));
  }
  vec3 sprayLight(){
    float key=max(0.,keyDirection().y);
    vec3 tint=mix(vec3(.22,.34,.49),vec3(.58,.81,1.04)+key*vec3(.87,.78,.64),daylight);
    tint+=vec3(1.,.45,.14)*(.52*twilight+(.16+.54*sweep())*(1.-daylight)+.57*selected());
    return tint;
  }
`;

export const stoneVertex=`
  attribute vec4 finish;
  uniform float rise;
  varying vec4 stone;
  varying vec3 p,slope;
  void main(){
    p=position;
    p.y-=2.8*(1.-rise);
    slope=normal;
    stone=finish;
    gl_Position=projectionMatrix*modelViewMatrix*vec4(p,1.);
  }
`;

export const stoneFragment=illumination+`
  ${capeShadow}
  uniform highp sampler3D relief;
  uniform sampler2D grain;
  varying vec4 stone;
  varying vec3 slope;
  float fissure(float value){
    float aa=fwidth(value);
    return (1.-smoothstep(.009,.027+aa*.56,abs(value)))*.066/(.066+aa);
  }
  float lobe(vec3 ray,vec3 direction,float power){
    return pow(max(0.,dot(ray,direction)),power);
  }
  void main(){
    vec3 view=normalize(perspective-p);
    vec3 face=normalize(cross(dFdx(p),dFdy(p)));
    vec3 smoothFace=normalize(slope);
    if(dot(smoothFace,face)<0.) smoothFace=-smoothFace;
    float roughStone=step(.5,stone.x);
    vec3 q=vec3(p.x-.42*p.y,p.y+.18*p.z+.14*p.x,p.z+.26*p.y);
    vec3 vein=texture(relief,q*vec3(.035,.019,.041)).rgb-.5;
    vec3 flake=texture(relief,q*vec3(.113,.072,.16)+vein*.022).rgb-.5;
    vec3 pit=texture(relief,q*.43+flake*.028).rgb-.5;
    vec3 crystal=texture(relief,q*1.62).rgb-.5;
    vec2 detail=clamp((texture2D(grain,q.xy*.133+q.z*vec2(.11,-.082)).xy-.497)*12.,-.21,.21);
    float fracture=fissure(vein.r+.19*flake.g+.052*pit.b-.11);
    float bedding=fissure(flake.r+.18*pit.g+.02);
    float pores=smoothstep(.02,.28,pit.b+.51*crystal.g);
    float weather=clamp(.42+.52*stone.z+.46*vein.b+.36*flake.b,.0,1.);
    float wet=clamp(1.-.32*p.y+.32*vein.r+.29*flake.g+.15*pit.r,.17,1.);
    vec3 rock=mix(vec3(.035,.051,.068),vec3(.152,.129,.103),weather);
    rock*=.92+.37*pit.r+.43*flake.g+.26*crystal.b-.29*pores;
    rock*=1.-(.56+.21*roughStone)*max(fracture,bedding*.69);
    rock*=1.-.39*wet;
    vec3 n=normalize(mix(face,smoothFace,.11+.48*roughStone)
      +(.21+.14*roughStone)*flake+.35*pit+.26*crystal+vec3(detail.x,0.,detail.y));
    vec3 key=keyDirection();
    vec3 specular=reflect(-view,n);
    float fresnel=pow(1.-clamp(dot(view,n),0.,1.),4.);
    float direct=max(0.,dot(n,key))*(1.-.91*towerShadow(p));
    float up=clamp(n.y,0.,1.);
    vec3 sky=mix(vec3(.069,.134,.218),vec3(.35,.53,.71),daylight);
    vec3 sunColor=mix(vec3(.34,.54,.81),vec3(1.77,1.58,1.36),daylight);
    sunColor+=twilight*vec3(1.37,.32,.064);
    vec3 gold=vec3(1.,.406,.114)*(1.-.91*daylight);
    vec3 lamp=normalize(vec3(-5.,21.,-9.)-p);
    float light=sweep();
    float gloss=(.11+.39*wet)*(1.-.52*pores);
    vec3 color=rock*(sky*(.61+.63*up)+sunColor*direct);
    color+=gloss*(sky*fresnel*(.37+.64*up)+sunColor*direct*lobe(specular,key,87.));
    color+=gold*(rock*(.16+.79*light)*max(0.,dot(n,lamp))
      +gloss*(1.18+.81*light)*lobe(specular,lamp,51.));
    color+=gold*gloss*.83*lobe(specular,normalize(vec3(-23.,6.,-3.)-p),73.);
    float focus=selected();
    vec3 glass=mix(vec3(.071,.93,1.1),vec3(2.,.56,.026),smoothstep(.18,.54,focus));
    if(stone.x<.5){
      #if DIAL == 1
        vec2 arc=(p.xz-vec2(0.,12.8))*vec2(.4,1.);
        float a=atan(arc.x,-arc.y);
        float s=abs(sin(12.*a))*length(vec2(26.*cos(a),10.4*sin(a)))/12.;
      #else
        float s=abs(mod(p.x,2.78)-1.39);
      #endif
      float glow=exp(-1.76*s*s-3.1*max(0.,1.32-p.y));
      color+=glass*glow*(.021+.041*up+.11*gloss+.051*focus);
    }
    float ao=stone.y*(.46+.54*smoothstep(-.13,.79,p.y));
    color*=ao;
    if(stone.x>1.5){
      float grille=abs(sin(9.425*stone.z));
      float bars=mix(.49,1.,smoothstep(.08,.29,grille));
      float lens=smoothstep(2.68,2.98,stone.y);
      color=mix(.49*color+vec3(.013,.021,.028),glass*bars*(1.68-.7*daylight),lens);
    }
    gl_FragColor=vec4(color,1.);
`+output;

const impact=`
  uniform vec2 pulse;
  float surge(float phase){
    return .5+.5*dot(pulse,vec2(cos(phase),-sin(phase)));
  }
`;

export const surfVertex=impact+`
  attribute vec4 finish;
  uniform float seconds,rise;
  varying vec3 p;
  varying vec4 flow;
  float seaLevel(vec2 q){
    float h=.327*sin(.637*dot(q,vec2(.949,-.314))+seconds*2.02)
      +.182*sin(1.096*dot(q,vec2(.537,.844))+seconds*2.44)
      +.115*sin(1.407*dot(q,vec2(.251,-.968))+seconds*3.38)
      +.076*sin(2.35*dot(q,vec2(.853,-.522))+seconds*4.09)
      +.052*sin(3.16*dot(q,vec2(.733,.682))+seconds*4.56);
    return h*(1.-.88*smoothstep(28.,113.,length(q)));
  }
  void main(){
    flow=finish;
    p=position;
    float s=seconds;
    if(flow.x<.5){
      p.y+=seaLevel(p.xz)+.071*sin(4.7*flow.y-3.62*flow.z+s*3.);
    }else if(flow.x<1.5){
      float a=flow.w+flow.y*7.4;
      p.xz+=flow.z*flow.z*vec2(.083*sin(a+4.*s),.061*sin(1.71*a+3.*s));
      p.y+=seaLevel(p.xz)*smoothstep(.54,1.,flow.z);
    }else{
      float crest=surge(flow.w);
      p.y*=.31+.69*crest*crest;
      p.y+=seaLevel(p.xz)*(1.-.65*flow.z);
      p.xz+=flow.z*vec2(.16*sin(3.4*s+flow.y),.23*sin(1.87*s+flow.w));
    }
    p.y-=2.8*(1.-rise);
    gl_Position=projectionMatrix*modelViewMatrix*vec4(p,1.);
  }
`;

export const surfFragment=illumination+`
  uniform highp sampler3D relief;
  varying vec4 flow;
  void main(){
    bool spill=flow.x>.5 && flow.x<1.5;
    bool jet=flow.x>1.5;
    float t=seconds;
    vec3 uv=vec3(p.xz+vec2(.34,-.48)*t,.46*t);
    if(spill) uv=vec3(flow.y*2.3,flow.z*1.4-2.39*t,flow.w+.16*t);
    if(jet) uv=vec3(p.x*1.37,p.y-1.91*t,p.z+.33*t);
    vec3 roll=texture(relief,uv*vec3(.049,.039,.029)).rgb-.5;
    vec3 lace=texture(relief,uv*vec3(.16,.115,.082)+.036*roll).rgb-.5;
    vec3 bubbles=texture(relief,uv*.45+lace*.053).rgb-.5;
    float field=roll.g+.54*lace.b+.41*bubbles.g;
    float film=1.-smoothstep(.01,.093+.38*fwidth(field),abs(field));
    float air=smoothstep(-.14,.38,field)+.41*film;
    float alpha;
    if(spill){
      float threads=texture(relief,vec3(flow.y*.27,flow.z*.017-.061*t,flow.w)).r;
      float weight=smoothstep(.17,.82,threads+.42*field);
      alpha=(.16+.78*weight)*(1.-smoothstep(.58,1.,abs(flow.y)+.18*roll.b));
      float volume=.73+.27*cos(flow.w+1.87*t-1.2*flow.z);
      alpha*=smoothstep(.0,.21,flow.z)*(1.-smoothstep(.81,1.,flow.z))*volume;
      air*=.29+.69*weight;
    }else if(jet){
      alpha=(1.-smoothstep(.47,1.,abs(flow.y)+.57*lace.g))
        *(1.-smoothstep(.63,1.,flow.z+.53*field));
      alpha*=.27+.68*smoothstep(-.21,.22,field+.19);
      air+=.21;
    }else{
      float ring=.072*sin(6.1*flow.z-2.37*t+4.6*roll.b);
      alpha=(.22+.64*air)*(1.-smoothstep(.14,1.95,flow.z+roll.b+ring));
    }
    vec3 face=normalize(cross(dFdx(p),dFdy(p)));
    vec3 n=normalize(face+.52*roll+.42*lace+.17*bubbles);
    vec3 view=normalize(perspective-p);
    float sheen=pow(1.-clamp(dot(view,n),0.,1.),3.);
    float sparkle=pow(max(0.,dot(reflect(-view,n),keyDirection())),63.);
    vec3 color=mix(vec3(.013,.064,.091),sprayLight(),clamp(.08+.78*air+.26*sheen,0.,1.));
    color+=sprayLight()*(sparkle*1.61+.22*film);
    gl_FragColor=vec4(color,clamp(alpha,0.,.95));
`+output;

export const sprayVertex=impact+`
  attribute vec4 launch;
  attribute vec3 velocity;
  uniform float seconds,rise,pixels;
  varying vec3 p;
  varying float opacity;
  void main(){
    float lifetime=(velocity.y+sqrt(velocity.y*velocity.y+19.62*position.y))/9.81;
    float age=fract(seconds/lifetime+launch.y);
    float s=age*lifetime;
    float crest=surge(launch.x);
    float strength=mix(.78,.32+.68*crest*crest,step(2.,launch.w));
    p=position+s*(velocity-vec3(.36,4.905,.18)*s);
    p.y*=strength;
    p.y-=2.8*(1.-rise);
    vec4 v=modelViewMatrix*vec4(p,1.);
    float size=.5*pixels*projectionMatrix[1][1]*length(modelMatrix[0].xyz)*launch.z/max(1.,-v.z);
    opacity=smoothstep(.0,.08,age)*(1.-smoothstep(.82,1.,age))*min(1.,size*.84)*strength;
    gl_PointSize=clamp(size,1.33,13.);
    gl_Position=projectionMatrix*v;
  }
`;

export const sprayFragment=illumination+`
  varying float opacity;
  void main(){
    vec2 q=gl_PointCoord*2.-1.;
    float r=dot(q,q);
    float a=opacity*(1.-smoothstep(.04,1.,r));
    gl_FragColor=vec4(sprayLight()*(1.9-.73*r),a);
`+output;
