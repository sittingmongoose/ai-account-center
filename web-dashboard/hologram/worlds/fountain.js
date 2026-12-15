import {nozzles,pool,show} from './fountain-show.js';

const tau=Math.PI*2;
const level=.78;

function surface(THREE,kit,name,vertexShader,fragmentShader,transparent=false) {
  const position=[],indices=[],detail=[],normal=[];
  function point(x,y,z) {
    position.push(x,y,z);
    return position.length/3-1;
  }
  function join(a,b,count) {
    for(let i=0;i<count;i++) {
      const j=(i+1)%count;
      indices.push(a+i,a+j,b+j,a+i,b+j,b+i);
    }
  }
  function finish() {
    const geometry=new THREE.BufferGeometry();
    const add=(key,values,size)=>geometry.setAttribute(key,new THREE.Float32BufferAttribute(values,size));
    add('position',position,3);
    add('detail',detail,transparent?4:1);
    if(transparent) add('normal',normal,3);
    geometry.setIndex(indices);
    const material=new THREE.ShaderMaterial({
      uniforms:{seconds:kit.phase.time},
      transparent,depthWrite:!transparent,vertexShader,fragmentShader,
    });
    const mesh=new THREE.Mesh(geometry,material);
    mesh.position.set(1,0,36.5);
    mesh.name=name;
    mesh.userData.light=true;
    mesh.raycast=()=>{};
    if(transparent) mesh.renderOrder=3;
    kit.root.add(mesh);
  }
  return {point,join,detail,normal,indices,finish};
}

function stone(body) {
  const {point,join,detail,indices}=body;
  const brass=1,opal=2,pool=3;
  function turn(rows,count,shape,cap=0) {
    function ring(row,kind) {
      let end;
      for(let i=0;i<count;i++) {
        end=point(...shape(row,tau*i/count));
        detail.push(kind);
      }
      return end-count+1;
    }
    let edge,last;
    for(let i=1;i<rows.length;i++) {
      const kind=rows[i][2]??0;
      if(kind!==last) edge=ring(rows[i-1],kind);
      if(i===rows.length-cap) {
        count/=2;
        const next=ring(rows[i],kind);
        for(let j=0;j<count;j++) {
          const a=edge+j*2,b=a+1,c=edge+2*((j+1)%count);
          const d=next+j,e=next+(j+1)%count;
          indices.push(a,b,d,b,e,d,b,c,e);
        }
        edge=next;
        last=kind;
        continue;
      }
      const next=ring(rows[i],kind);
      join(edge,next,count);
      edge=next;
      last=kind;
    }
    for(let i=2;i<count;i++) indices.push(edge,edge+i-1,edge+i);
  }
  turn([
    [4.99,0],[4.99,.11],[4.88,.21],[4.62,.21],[4.62,.35],
    [4.54,.41,brass],[4.39,.41],[4.28,.66],[4.49,.8],
    [4.49,.91,brass],[4.4,1.01],[4.09,1.01],[4.02,.95,brass],[4.02,level],
    [1.32,level,pool],[1.26,.94],[1.11,1.02,brass,.06],
    [.93,1.04,0,.12],[.66,1.42,0,.12],[.49,2.06,0,.09],
    [.55,2.19,brass,.07],[.71,2.24,brass,.09],
    [.92,2.55,0,.26,.07],[1.06,2.67,0,.37,.21],
    [1.08,2.78,brass,.39,.29],[.93,2.84,brass,.37,.34],
    [.64,2.78,0,.16,.14],[.42,2.71],[.39,3.12,0,.105],
    [.46,3.19,brass,.09],[.37,3.3,brass,.07],[.3,3.78,0,.06],
    [.38,3.86,brass,.05],[.34,4.02,opal,.07],[.3,4.18,opal,.05],
    [.33,4.26,brass],[.29,4.35,brass],
  ],40,([r,y,,width=0,rise=0],a)=>{
    const flute=.5+.5*Math.cos(8*a);
    const radius=r+flute*width;
    return [Math.sin(a)*radius,y+rise*flute,Math.cos(a)*radius];
  },3);
  for(let i=0;i<8;i++) {
    const a=tau*i/8,s=Math.sin(a),c=Math.cos(a);
    function relief([r,y,,w,d],b) {
      const x=w*Math.sin(b),z=r+d*Math.cos(b);
      return [c*x+s*z,y,c*z-s*x];
    }
    turn([
      [4.42,.21,0,.43,.38],[4.39,.54,0,.32,.31],[4.3,1.01,brass,.29,.31],
      [4.3,1.095,brass,.3,.32],[4.3,1.13,0,.215,.22],
      [4.3,1.31,opal,.175,.17],[4.3,1.38,brass,.085,.08],
    ],8,relief);
    turn([
      [1.12,.95,0,.19,.1],[1.02,1.29,brass,.125,.14],[.83,1.82,brass,.075,.18],
      [.81,2.18,brass,.06,.18],[.99,2.52,brass,.13,.18],
      [1.29,2.96,brass,.18,.115],[1.22,3.24,brass,.15,.14],
    ],6,relief);
  }
  body.finish();
}

function water(flow) {
  const {point,normal,detail,indices,join}=flow;
  function fleck(origin,velocity,seed,kind) {
    let n;
    for(const x of [-1,1]) for(const y of [-1,1]) {
      n=point(...origin);
      normal.push(...velocity);
      detail.push(x,y,seed,kind);
    }
    indices.push(n-3,n-1,n,n-3,n,n-2);
  }
  function jet(a,start,height,peak,end,seed) {
    const s=Math.sin(a),c=Math.cos(a);
    const lift=(Math.sqrt(peak-height)+Math.sqrt(peak-level))**2;
    const flight=Math.sqrt(lift/4.905);
    const run=end-start;
    let previous;
    for(let i=0;i<=18;i++) {
      const t=i/18,r=start+run*t,y=height+(level-height)*t+lift*t*(1-t);
      const dy=level-height+lift*(1-2*t);
      const speed=Math.hypot(run,dy);
      const width=Math.min(.12,(start<1?.076:.095)*Math.sqrt(5/speed));
      let edge;
      for(let j=0;j<6;j++) {
        const b=tau*j/6,h=Math.cos(b),v=Math.sin(b)/speed;
        const x=c*h-s*dy*v,z=-s*h-c*dy*v;
        edge=point(r*s+x*width,y+run*v*width,r*c+z*width);
        normal.push(x,run*v,z);
        detail.push(t,flight,seed,0);
      }
      if(i) join(previous,edge-5,6);
      previous=edge-5;
    }
    fleck([s*end,level,c*end],[0,0,0],seed,2);
    if(start>1) fleck([s*4.3,1.23,c*4.3],[0,0,0],seed,4);
    for(let i=1;i<=28;i++) {
      const k=seed*17+i*2.4;
      const mark=seed+.07+.047*i;
      const speed=(.76+.26*Math.sin(3*k))*(end>3.4?.55:1);
      const up=1.96+.96*Math.cos(5*k);
      if(i<=18) fleck([s*end,level,c*end],[Math.sin(k)*speed,up,Math.cos(k)*speed],mark,1);
      const reach=run+.26*Math.sin(k),side=.456*Math.cos(k);
      fleck([s*start,height,c*start],[(s*reach+c*side)/flight,
        (level-height+lift)/flight,(c*reach-s*side)/flight],seed+(i-.43)/28,3);
    }
  }
  for(const {seed,inner,turn} of nozzles) {
    if(inner) jet(turn*tau,.16,4.32,5.7,2.65,seed);
    else jet(turn*tau,1.22,3.22,seed%2?4.45:5.05,seed%2?2.95:3.62,seed);
  }
  flow.finish();
}

const finish=`
  #include <tonemapping_fragment>
  #include <colorspace_fragment>
`;

const masonry=`
  attribute float detail;
  varying vec3 p,eye;
  varying float kind;
  void main(){
    kind=detail;
    p=position;
    vec4 world=modelMatrix*vec4(p,1.);
    eye=(cameraPosition-world.xyz)*mat3(modelMatrix);
    gl_Position=projectionMatrix*viewMatrix*world;
  }
`;

const lighting=`
  varying vec3 p,eye;
  varying float kind;
  ${show}
  ${pool}

  vec3 enamel(float r,float a,vec3 v) {
    float d=impactDist(r,a);
    float hit=impactWave(r,a);
    float phase=21.*d-11.55*seconds;
    float ripple=sin(phase)*(.48*exp(-1.6*d)+1.58*hit);
    vec2 bends=sin(vec2(3.3,4.6)*p.zx+.9*p.xz+seconds*vec2(-.87,.86));
    vec2 w=sin(p.xz*vec2(6.,8.)+p.zx*4.+seconds*vec2(1.8,-2.4)+bends*.88);
    float wave=.42*ripple+.17*w.x+.13*w.y;
    float radius=r+wave*.13;
    float rays=cos(8.*a+wave*.4);
    float edge=abs(radius-2.62-.67*rays);
    float ink=min(edge,min(abs(radius-3.76),abs(radius-1.59)));
    float aa=clamp(fwidth(r)*.57,.025,.22);
    float line=1.-smoothstep(.01,.042+aa,ink);
    float tone=.5+.5*sin(4.*a-1.9*seconds+r);
    vec3 floorTint=mix(vec3(.009,.039,.119),vec3(.028,.15,.21),.5+.5*rays);
    floorTint=mix(floorTint,vec3(.3,.2,.09),.34*tone*exp(-1.2*d));
    vec3 color=mix(floorTint,vec3(.46,.28,.11),.55*line);
    float caustic=pow(max(0.,1.-abs(w.x+w.y+ripple)),4.);
    color+=vec3(.045,.19,.22)*(caustic+.28*wave);
    float beam=exp(-2.6*d);
    color+=vec3(.085,.48,.66)*(beam+.7*exp(-5.*abs(radius-1.54)));
    float crest=cos(phase+wave);
    float activeWave=exp(-2.24*d);
    color+=vec3(.51,.85,.96)*activeWave*(.21+.34*crest+.23*crest*crest);
    float causticBand=pow(max(0.,crest),6.);
    color+=vec3(.18,.45,.47)*causticBand*exp(-1.2*d);
    color+=mix(vec3(.3,.85,1.),vec3(1.15,.68,.34),tone)*hit*(.042+.52*causticBand);
    vec3 n=normalize(vec3(.28*w.x,1.,.28*w.y)+vec3(p.x,0.,p.z)*ripple*.13);
    vec3 refl=reflect(-v,n);
    float glint=pow(max(0.,cos(9.*refl.x+6.*refl.z)),12.);
    float gold=pow(max(0.,cos(11.*refl.x-4.*refl.z)),15.);
    color+=(vec3(.23,.34,.47)*glint+vec3(.55,.28,.098)*gold)*(1.-v.y*.61);
    return color*(.62+.38*smoothstep(0.,.38,min(4.02-r,r-1.32)));
  }

  void main() {
    vec3 v=normalize(eye);
    vec3 n=normalize(cross(dFdx(p),dFdy(p)));
    vec3 refl=reflect(-v,n);
    float r=length(p.xz);
    float a=atan(p.x,p.z);
    vec3 gold=vec3(.82,.394,.105);
    vec3 color;
    if(kind>2.5) color=enamel(r,a,v);
    else {
      float sky=smoothstep(-.28,.94,refl.y);
      float sheen=pow(max(0.,cos(9.*refl.x-5.*refl.z)),10.);
      float window=pow(max(0.,sin(16.*refl.z+2.*refl.x)),8.);
      float rim=pow(1.-clamp(dot(n,v),0.,1.),3.);
      float cool=.27+.73*max(0.,dot(n,vec3(-.46,.81,.36)));
      float marble=sin(17.*r+4.*sin(p.z*8.+p.y*12.)+p.x*23.);
      float lamp=exp(-4.*strike(r,a,8.,4.3));
      float bounce=exp(-1.7*abs(p.y-1.37))*(1.-smoothstep(1.4,2.,r));
      float tone=.5+.5*sin(4.*a-1.9*seconds+p.y*1.6);
      vec3 duo=mix(vec3(.16,.5,.68),vec3(.85,.5,.2),tone);
      vec3 light=vec3(.19,.3,.46)*sky+gold*(.65*window+.82*lamp)+vec3(.9,.93,.96)*sheen*sky;
      light+=duo*.16*rim;
      vec3 granite=vec3(.062,.1,.15)*cool*(1.+.15*marble);
      color=granite+light*(.24+.54*rim)+vec3(.02,.2,.25)*bounce;
      float top=smoothstep(.62,.92,n.y)*smoothstep(3.9,4.3,r);
      float sun=.5+.5*cos(16.*a);
      color+=mix(vec3(.05,.34,.46),vec3(.5,.3,.1),sun)*top*(.24+.2*tone*sun);
      color+=duo*top*.18*pow(sun,3.)*(.6+.4*sin(2.*r-1.9*seconds));
      if(kind>.5) color=gold*(.12+.24*cool+.24*sky+.71*sheen+lamp*.7)+light*.34+duo*.11*rim;
      if(kind>1.5) color=vec3(2.6,1.32,.42)*(.63+.37*cool)+vec3(.2,.5,.7)*tone*.25;
      color*=smoothstep(-.08,.33,p.y);
    }
    gl_FragColor=vec4(max(color,vec3(0.)),1.);
    ${finish}
  }
`;

const arcs=`
  ${show}
  attribute vec4 detail;
  varying vec4 film;
  varying vec3 facing;
  varying vec3 chant;
  void main() {
    vec3 p=position;
    film=detail;
    facing=normalMatrix*normal;
    float seed=floor(detail.z);
    chant=vec3(showGain(seed),showTone(seed,detail.x),0.);
    if(detail.w<.5) {
      float t=detail.x*detail.y-seconds;
      film.y=t;
      float delay=showLaunch(detail.z)-detail.x*detail.y;
      float dist=(mod(delay+1.6,3.2)-1.6)*4./detail.y;
      float band=exp(-dist*dist);
      chant.z=band;
      chant.y=showTone(detail.z,detail.x);
      float bead=sin(20.*t+detail.z)+.54*sin(31.*t+3.*detail.z);
      float free=smoothstep(.05,.7,detail.x);
      p+=normal*((.003+.017*free)*bead+.015*band*chant.x+.007*(chant.x-.8));
      float pulse=sin(13.*t+seed*.98);
      p.xz+=sin(vec2(1.285,2.66)*seed+vec2(1.2,3.)*pulse)*free*.038*(1.-detail.x);
    } else if(detail.w==1. || detail.w==3.) {
      float duration=(normal.y+sqrt(normal.y*normal.y+19.62*(p.y-${level})))/9.81;
      float since=showLaunch(seed);
      float impact=since-jetFlight(seed);
      float t=detail.w==3. ? mod(seconds+duration*fract(detail.z)+5.3*seed,duration) : impact-max(0.,fract(detail.z)-.117);
      float held=clamp(t,0.,duration);
      p+=normal*held-vec3(0.,4.905*held*held,0.);
      vec3 speed=normal-vec3(0.,9.81*held,0.);
      facing=(modelViewMatrix*vec4(speed,0.)).xyz;
      chant.z=exp(-17.*(impact-.21)*(impact-.21))*smoothstep(0.,.13,impact);
      film.z=t/duration;
      chant.y=showTone(seed,clamp(film.z,0.,1.));
    } else if(detail.w==2.) {
      float age=(showLaunch(detail.z)-jetFlight(detail.z))/1.2;
      film.z=age;
      p.y+=.025+.17*clamp(age,0.,1.);
      chant.y=showTone(detail.z,1.);
    }
    vec4 view=modelViewMatrix*vec4(p,1.);
    if(detail.w>.5) {
      float size=detail.w==2. ? .32+.52*clamp(film.z,0.,1.)
        : detail.w==4. ? .58 : .037+.019*sin(detail.z*49.);
      if(detail.w==1.) size*=1.+.47*chant.z;
      view.xy+=detail.xy*size*length(modelViewMatrix[0].xyz);
      if(detail.w==1. || detail.w==3.) view.xy+=facing.xy*dot(detail.xy,facing.xy)*.008/max(.01,length(facing.xy));
    }
    gl_Position=projectionMatrix*view;
  }
`;

const gleam=`
  varying vec4 film;
  varying vec3 facing;
  varying vec3 chant;
  void main() {
    vec3 ice=vec3(.087,.64,.93);
    vec3 opal=vec3(1.22,.56,.18);
    vec3 duo=mix(ice,opal,smoothstep(.34,.96,chant.y)*.93);
    vec3 color;
    float alpha;
    if(film.w<.5) {
      vec3 n=normalize(facing);
      float s=n.x*.81-n.y*.53;
      float rough=smoothstep(.08,.85,film.x);
      float size=fwidth(film.y);
      float surge=film.y*28.+film.z*9.;
      float wave=sin(surge+2.*s)+.57*cos(1.87*surge-4.*n.y);
      float filterStrength=1./(1.+740.*size*size);
      float drop=sin(3.23*surge+8.*s)*(.13+.44*rough)*filterStrength;
      float light=cos(14.*s+wave+4.*drop);
      float rim=1.-abs(n.z);
      float thread=smoothstep(.58,1.03,light+drop);
      float foam=smoothstep(.53,1.,film.x)*smoothstep(.0,1.25,wave+drop);
      float edge=smoothstep(.19,.82,rim+.21*wave);
      float mist=rough*filterStrength*smoothstep(.01,.8,-wave+drop);
      float arc=1.-.81*mist;
      vec3 white=vec3(1.43,1.62,1.83);
      color=mix(vec3(.035,.047,.106),duo,.24+.18*edge+.42*chant.z+.16*chant.x)
        +white*(thread*.91+.55*edge+foam)+opal*(.19*chant.z+.09*thread);
      alpha=(.115+.31*edge+.17*thread+.15*chant.z+.08*chant.x+.47*foam)*arc;
    } else {
      float mask=max(0.,1.-dot(film.xy,film.xy));
      float blink=sin(film.z*18.);
      float live=step(0.,film.z)*step(film.z,1.);
      float light=exp(-6.*dot(film.xy+.23,film.xy+.23));
      color=duo*(.67+.27*blink+.33*chant.x)+vec3(1.18,1.29,1.4)*light;
      alpha=mask*smoothstep(0.,.16,film.z)*(1.-film.z*film.z)*live*(.55+.25*chant.z+.31*light);
      if(film.w>3.5) {
        color=vec3(1.5,.69,.21)+ice*chant.y*.22;
        alpha=mask*mask*(.16+.14*chant.x);
      } else if(film.w>2.5) {
        alpha=mask*smoothstep(.03,.26,film.z)*(1.-smoothstep(.91,1.,film.z))*(.57+.6*light);
      } else if(film.w>1.5) {
        color=mix(ice,opal,chant.y*.42);
        float crown=smoothstep(0.,.1,film.z)*(1.-smoothstep(.55,1.,film.z));
        alpha=mask*mask*crown*(.48+.23*chant.x);
      }
    }
    gl_FragColor=vec4(color,clamp(alpha,0.,1.));
    ${finish}
  }
`;

export function fountain(THREE,kit) {
  stone(surface(THREE,kit,'Sunburst court',masonry,lighting));
  water(surface(THREE,kit,'Fountain jets',arcs,gleam,true));
}
