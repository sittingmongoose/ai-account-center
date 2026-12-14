const tau=Math.PI*2;
const amber=0xe3983d, mulberry=0xad2135, teal=0x1f7e85, russet=0xb03823, azure=0x3367a7;
const lanes=[
  [[-1,-8,10,42,3.48,3.13,.061,mulberry],[-1,-8,19,42,3.71,3.27,.349,amber],
   [-1,-8,10,42,3.48,3.13,.714,teal],[-1,-8,19,42,3.71,3.27,.819,russet]],
  [[1,3.19,.955,19,1.01,1.22,.046,amber],[1,3.19,.955,19,.98,1.22,.329,azure],
   [1,3.19,.955,19,1.06,1.22,.696,russet],[1,3.19,.955,19,1,1.22,.84,teal],
   [3,21.88,1.98,19,1.06,1.43,.01,mulberry],[3,21.88,1.98,19,1,1.43,.26,teal],
   [3,21.88,1.98,19,1.02,1.43,.79,amber]],
];

export function stepRoute(plan,city,time,origin,gait) {
  const [cx,cz,r,length,size,speed,offset]=plan;
  const half=length*2+Math.PI*r;
  const elapsed=time+offset*half*2/speed;
  const coast=elapsed*speed;
  const phase=coast*Math.PI/half;
  const distance=coast-half*.055*Math.sin(phase*2+.47);
  const u=(distance%(half*2)+half*2)%(half*2);
  const sense=u<half ? 1 : -1;
  const t=u%half;
  const turn=Math.max(0,t-2*length)/r;
  const across=sense*(Math.min(t,2*length)-length+r*Math.sin(turn));
  const transverse=-sense*r*Math.cos(turn);
  const dx=sense*Math.cos(turn), dz=sense*Math.sin(turn);
  const stride=distance/(1.32*size);
  origin.set(cx+(city?across:-transverse),cz+(city?transverse:across),city?dx:-dz,city?dz:dx);
  gait.set(stride-Math.floor(stride),size,Math.sin(.92*elapsed),.4*Math.sin(phase*4)+.22*Math.sin(elapsed*.57));
}

function traveller(THREE,plans) {
  const position=[], joint=[], dye=[], indices=[];
  function form(count,role,side,rings,ink) {
    let previous;
    for (let j=0;j<rings.length;j++) {
      const [y,w,d,z=0,x=0]=rings[j];
      const start=position.length/3;
      for(let i=0;i<count;i++) {
        const a=(i+.5)*tau/count;
        const scallop=role===7 && j===0 && i%2 ? -.022 : 0;
        position.push(x+w*Math.sin(a),y+scallop,z+d*Math.cos(a));
        joint.push(role,side,y);
        dye.push(...ink);
        if(j) {
          const k=(i+1)%count;
          if(rings[j-1][1]) indices.push(previous+i,previous+k,start+i);
          if(w) indices.push(previous+k,start+k,start+i);
        }
      }
      previous=start;
    }
  }
  const indigo=[.023,.031,.064], hair=[.031,.016,.011], skin=[.53,.229,.098];
  const leather=[.074,.034,.015], wool=[.155,.09,.057], silk=[1,.91,.78];
  form(4,9,0,[[.009,1.28,1.85],[.009,0,0]],indigo);
  for(const s of [-1,1]) {
    const x=s*.102;
    form(5,1,s,[[.075,.065,.073,0,x],[.42,.078,.085,.023,x],[.897,.101,.114,0,x]],indigo);
    form(4,2,s,[[.019,.098,.204,.055,x],[.092,.094,.197,.055,x],[.156,0,0,0,x]],leather);
    form(5,3,s,s>0?[[1.17,.071,.056,.219,.218],[1.027,.097,.08,.03,.27],[1.39,.106,.121,.022,.176]]:
      [[.81,.055,.068,.018,-.296],[1.077,.079,.094,-.049,-.272],[1.39,.1,.12,.025,-.179]],wool);
    const a=s>0?1.167:.797, b=s>0?.238:.03, l=s>0?.21:-.296;
    form(5,4,s,[[a-.079,0,0,b,l],[a,.059,.064,b,l],[a+.071,0,0,b,l]],skin);
  }
  form(8,0,0,[[.563,.298,.222,-.057],[.986,.22,.151],[1.322,.273,.165,.023],[1.433,.207,.127,.054],[1.46,0,0,.051]],wool);
  form(6,5,0,[[1.34,.142,.139,.082],[1.46,.156,.152,.076],[1.51,.099,.101,.071]],silk);
  form(7,6,0,[[1.438,0,0,.096],[1.53,.101,.131,.11],[1.633,.118,.128,.104],[1.719,0,0,.099]],skin);
  form(7,6,0,[[1.533,.107,.098,.044],[1.659,.129,.143,.085],[1.758,0,0,.084]],hair);
  form(4,8,0,[[1.051,.015,.015,.235,.206],[2.194,.013,.013,.235,.206]],leather);
  form(20,7,0,[[1.844,.669,.669,.235,.206],[2.012,.48,.48,.235,.206],[2.121,.216,.216,.235,.206],[2.152,0,0,.235,.206]],silk);
  form(6,8,0,[[2.145,.046,.046,.235,.206],[2.19,0,0,.235,.206]],leather);
  const geometry=new THREE.BufferGeometry();
  const colors=plans.flatMap(p=>new THREE.Color(p[7]).toArray());
  for(const [name,list] of Object.entries({position,joint,dye})) geometry.setAttribute(name,new THREE.Float32BufferAttribute(list,3));
  geometry.setIndex(indices);
  geometry.computeVertexNormals();
  const color=new THREE.InstancedBufferAttribute(new Float32Array(colors),3);
  return {geometry,color};
}

const vertex=street=>`
  ${street?.perspective??""}
  attribute vec3 joint,dye;
  varying vec3 surface,fabric,local;
  varying float fade;
  flat varying float role;
  uniform float clock;
  uniform vec4 trail[7],gait[7];
  void main(){
    #ifdef AAC_METAL
    int i=gl_InstanceIndex;
    #else
    int i=gl_InstanceID;
    #endif
    vec4 path=trail[i], stepper=gait[i];
    float stepPhase=stepper.x*6.283185;
    float foot=fract(stepper.x+max(joint.y,0.)*.5);
    float move=smoothstep(.5,1.,foot);
    float raise=sin(3.141593*max(0.,foot*2.-1.));
    float drive=1.32*(.25-foot+move);
    float bob=.022*cos(2.*stepPhase+2.8);
    float swing=.037*sin(stepPhase+.68);
    vec3 p=position;
    vec3 n=normal;
    role=joint.x;
    local=p;
    fabric=dye;
    if(role==1.||role==2.){
      float hip=smoothstep(.1,.87,p.y);
      p.z+=(1.-hip)*drive+raise*.112*sin(hip*3.141593);
      p.y+=hip*bob+raise*raise*.157*(1.-hip*.74);
      p.x+=hip*swing;
    } else if(role<9.){
      p.x+=swing;
      p.y+=bob;
      if(role==0.){
        float flutter=sin(stepPhase+.7+position.x*7.)*.039-.037;
        p.z+=(1.-smoothstep(.55,.93,p.y))*flutter;
      }
      if(role==0.||role==3.) fabric=mix(fabric,instanceColor,.21+.19*stepper.z);
      if(role==5.) fabric=instanceColor*1.35;
      if((role==3.||role==4.)&&joint.y<0.) p.z+=.242*cos(stepPhase)*(1.-smoothstep(.83,1.4,p.y));
      if(role==6.) p.x+=.086*stepper.w;
      if(role==7.||role==8.){
        vec3 hinge=vec3(.206,1.167,.235);
        vec2 tilt=vec2(-.173+.067*stepper.z,.055+.055*sin(.84*clock+.063*path.y)+.046*sin(stepPhase));
        float turn=.35*stepper.w;
        mat2 spin=mat2(cos(turn),sin(turn),-sin(turn),cos(turn));
        p-=hinge;
        p.xz=spin*p.xz;
        p+=vec3(tilt.x*p.y,-dot(tilt,p.xz),tilt.y*p.y);
        p+=hinge;
        n.xz=spin*n.xz+tilt*n.y;
        if(role==7.) fabric=instanceColor;
      }
    }
    mat2 along=mat2(path.w,-path.z,path.z,path.w);
    p*=stepper.y;
    p.xz=path.xy+along*p.xz;
    n.xz=along*n.xz;
    surface=n;
    fade=stepper.x;
    gl_Position=projectionMatrix*modelViewMatrix*${street?"street(p)":"vec4(p,1.)"};
    ${street?.depth??""}
  }
`;

const fragment=`
  varying vec3 surface,fabric,local;
  varying float fade;
  flat varying float role;
  void main(){
    vec3 normal=normalize(surface);
    vec3 light=normalize(vec3(-.61,.64,.44));
    float sun=dot(normal,light);
    vec3 color=fabric*(vec3(.34,.46,.73)+vec3(1.15,.71,.34)*max(.0,sun));
    float opacity=1.;
    if(role==7.){
      vec2 q=local.xz-vec2(.206,.235);
      float r=length(q);
      float a=atan(q.y,q.x)*3.1831;
      float aa=min(.46,fwidth(a)*.34);
      float rib=1.-smoothstep(.009,.042+aa,abs(fract(a)-.5));
      float stripe=smoothstep(.489,.509,r)*(1.-smoothstep(.539,.56,r));
      float edge=smoothstep(.623,.643,r);
      float petal=cos(9.42478*a+2.2*sin(13.*r));
      float pattern=(1.-smoothstep(.0,.137,abs(r-.392-.045*petal)))*.27;
      color*=.85+.098*cos(a*6.2832);
      color+=pattern*fabric*.41;
      color=mix(color,vec3(.47,.321,.156),stripe*.65+edge*.43);
      color*=1.-.44*rib*smoothstep(.044,.16,r);
      color+=vec3(.074,.092,.128)*pow(max(.0,dot(normal,normalize(vec3(.33,.84,.36)))),23.);
    }
    if(role==9.){
      float r=length(local.xz*vec2(1.32,.97));
      color=vec3(.009,.011,.025);
      opacity=.68*(1.-smoothstep(.15,.94,r));
      float wave=fract(fade*2.);
      float ring=abs(length(local.xz-vec2(.0,.32-wave*.66))-.28*wave);
      float ripple=(1.-smoothstep(.011,.049,ring))*(1.-wave);
      color+=vec3(.61,.57,.51)*ripple;
      if(opacity<.02) discard;
    }
    gl_FragColor=vec4(color,opacity);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

export function promenade(THREE,kit,city,street) {
  const plans=lanes[city?1:0];
  const {geometry,color}=traveller(THREE,plans);
  const trail=Array.from({length:7},()=>new THREE.Vector4());
  const gait=trail.map(()=>new THREE.Vector4());
  const uniforms={trail:{value:trail},gait:{value:gait},clock:kit.phase.time};
  if(street) uniforms.vista=street.vista;
  const material=new THREE.ShaderMaterial({
    side:THREE.DoubleSide,forceSinglePass:true,transparent:true,depthWrite:true,
    uniforms,vertexShader:vertex(street),fragmentShader:fragment,
  });
  const figures=new THREE.InstancedMesh(geometry,material,plans.length);
  figures.instanceColor=color;
  figures.frustumCulled=false;
  figures.name=city?'Last train commuters':'Evening promenade';
  figures.raycast=()=>{};
  figures.userData.light=true;
  figures.layers.enable(2);
  figures.renderOrder=-2;
  kit.root.add(figures);
  const advance=time=>{
    for(let i=0;i<plans.length;i++) stepRoute(plans[i],city,time,trail[i],gait[i]);
  };
  advance(0);
  kit.tick(advance);
  return figures;
}
