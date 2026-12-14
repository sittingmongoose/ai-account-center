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
  function turn(rows,count,shape) {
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
    [.85,2.55,0,.26,.07],[.99,2.67,0,.37,.21],
    [1.01,2.78,brass,.39,.29],[.87,2.84,brass,.37,.34],
    [.64,2.78,0,.16,.14],[.42,2.71],[.39,3.12,0,.105],
    [.46,3.19,brass,.09],[.37,3.3,brass,.07],[.24,3.69,opal,.06],
    [.31,3.74,brass],[.27,3.9,brass],
  ],48,([r,y,,width=0,rise=0],a)=>{
    const flute=.5+.5*Math.cos(8*a);
    const radius=r+flute*width;
    return [Math.sin(a)*radius,y+rise*flute,Math.cos(a)*radius];
  });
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
      const width=(start<1?.072:.106)*Math.sqrt(5/speed);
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
    for(let i=1;i<=14;i++) {
      const k=seed*17+i*2.4;
      const speed=.76+.26*Math.sin(3*k);
      const up=1.96+.96*Math.cos(5*k);
      fleck([s*end,level,c*end],[Math.sin(k)*speed,up,Math.cos(k)*speed],k,1);
      if(i<=8) {
        const reach=run+.16*Math.sin(k),side=.26*Math.cos(k);
        fleck([s*start,height,c*start],[(s*reach+c*side)/flight,
          (level-height+lift)/flight,(c*reach-s*side)/flight],k,3);
      }
    }
  }
  for(let i=0;i<8;i++) jet(i*tau/8,1.22,3.22,4.62,3.31,i);
  for(let i=0;i<4;i++) jet((i+.25)*tau/4,.16,3.88,5.66,2.21,8+i);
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
  uniform float seconds;

  float strike(float r,float a,float count,float radius) {
    float q=(fract(a*count/6.2831853+.5)-.5)*6.2831853/count;
    return length(vec2(r*cos(q)-radius,r*sin(q)));
  }

  vec3 enamel(float r,float a,vec3 v) {
    float d=min(strike(r,a,8.,3.31),strike(r,a-.392699,4.,2.21));
    float phase=17.*d-8.*seconds;
    float ripple=sin(phase)*exp(-1.6*d);
    vec2 w=sin(p.xz*vec2(6.,8.)+p.zx*4.+seconds*vec2(1.8,-2.4));
    float wave=.42*ripple+.17*w.x+.13*w.y;
    float radius=r+wave*.13;
    float rays=cos(8.*a+wave*.4);
    float edge=abs(radius-2.18-.67*rays);
    float ink=min(edge,min(abs(radius-3.76),abs(radius-1.59)));
    float aa=clamp(fwidth(r)*.57,.025,.22);
    float line=1.-smoothstep(.01,.042+aa,ink);
    vec3 floorTint=mix(vec3(.009,.08,.133),vec3(.027,.239,.285),.5+.5*rays);
    vec3 color=mix(floorTint,vec3(.54,.305,.105),.69*line);
    float caustic=pow(max(0.,1.-abs(w.x+w.y+ripple)),4.);
    color+=vec3(.054,.245,.266)*(caustic+.58*wave);
    float beam=exp(-2.6*d);
    color+=vec3(.098,.415,.54)*(beam+exp(-5.*abs(radius-1.54)));
    color+=vec3(.49,.83,.94)*exp(-6.*d)*(.76+.44*cos(phase));
    vec3 n=normalize(vec3(.28*w.x,1.,.28*w.y)+vec3(p.x,0.,p.z)*ripple*.13);
    vec3 refl=reflect(-v,n);
    float glint=pow(max(0.,cos(9.*refl.x+6.*refl.z)),12.);
    color+=vec3(.22,.29,.34)*glint*(1.-v.y*.63);
    return color*(.56+.44*smoothstep(0.,.38,min(4.02-r,r-1.32)));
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
      vec3 light=vec3(.16,.25,.38)*sky+gold*(.65*window+.82*lamp)+vec3(.86,.89,.92)*sheen*sky;
      vec3 granite=vec3(.039,.064,.099)*cool*(1.+.15*marble);
      color=granite+light*(.21+.51*rim)+vec3(.017,.17,.21)*bounce;
      if(kind>.5) color=gold*(.22+.52*cool+.29*sky+.74*sheen+lamp)+light*.4;
      if(kind>1.5) color=vec3(2.42,1.19,.37)*(.63+.37*cool);
      color*=smoothstep(-.08,.33,p.y);
    }
    gl_FragColor=vec4(max(color,vec3(0.)),1.);
    ${finish}
  }
`;

const arcs=`
  uniform float seconds;
  attribute vec4 detail;
  varying vec4 film;
  varying vec3 facing;
  void main() {
    vec3 p=position;
    film=detail;
    facing=normalMatrix*normal;
    if(detail.w<.5) {
      float t=detail.x*detail.y-seconds;
      film.y=t;
      float bead=sin(34.*t+detail.z)+.47*sin(61.*t+3.*detail.z);
      p+=normal*(.009+.012*detail.x)*bead;
    } else if(detail.w==1. || detail.w==3.) {
      float duration=(normal.y+sqrt(normal.y*normal.y+19.62*(p.y-${level})))/9.81;
      float age=fract(seconds/duration+detail.z);
      float t=age*duration;
      p+=normal*t-vec3(0.,4.905*t*t,0.);
      film.z=age;
    } else if(detail.w==2.) {
      p.y+=.21;
      film.z=seconds*.37+detail.z;
    }
    vec4 view=modelViewMatrix*vec4(p,1.);
    if(detail.w>.5) {
      float size=detail.w==2. || detail.w==4. ? .58 : .066+.021*sin(detail.z);
      view.xy+=detail.xy*size*length(modelViewMatrix[0].xyz);
    }
    gl_Position=projectionMatrix*view;
  }
`;

const gleam=`
  varying vec4 film;
  varying vec3 facing;
  void main() {
    vec3 ice=vec3(.49,.85,1.);
    vec3 color;
    float alpha;
    if(film.w<.5) {
      vec3 n=normalize(facing);
      float flash=sin(film.y*35.+film.z)+.54*cos(film.y*56.+2.*film.z);
      float rim=1.-abs(n.z);
      float thread=pow(max(0.,dot(n,vec3(-.57,.73,.37))),4.);
      float foam=smoothstep(.66,1.,film.x);
      color=ice*(.61+.58*rim+.26*flash+foam*.39)+vec3(1.3,1.03,.77)*thread;
      alpha=.49+.28*rim+.13*flash+.12*thread;
    } else {
      float mask=max(0.,1.-dot(film.xy,film.xy));
      float blink=sin(film.z*18.);
      color=ice*(1.31+.55*blink);
      alpha=mask*(1.-film.z*film.z);
      if(film.w>3.5) {
        color=vec3(1.74,.76,.21);
        alpha=mask*mask*.24;
      } else if(film.w>2.5) {
        alpha=mask*smoothstep(.27,.71,film.z)*(1.-smoothstep(.83,1.,film.z));
      } else if(film.w>1.5) {
        color=ice;
        alpha=mask*mask*(.29+.058*blink);
      }
    }
    gl_FragColor=vec4(color,min(1.,alpha));
    ${finish}
  }
`;

export function fountain(THREE,kit) {
  stone(surface(THREE,kit,'Sunburst court',masonry,lighting));
  water(surface(THREE,kit,'Fountain jets',arcs,gleam,true));
}
