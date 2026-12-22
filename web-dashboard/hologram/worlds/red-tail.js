import { frameFlight, inTheWay, stride } from './frame-flight.js';
import { hawkPeriod, nearPass, farPass, hawkPhase, hawkRoute, hawkEffort, wingAngle, wingReach, bump } from './hawk-clock.js';

const { PI, sin, cos, hypot } = Math;
const tau = PI*2;

const longPrimary=[5.008,-.177,.183];
function raptorGeometry(THREE) {
  const points = [], pen = [], indices = [];
  function vertex(x,h,f,part,u,v,pigment=0) {
    pen.push(part,u,v,pigment);
    return points.push(x,h,-f)/3-1;
  }
  function join(a,b,c,d,sign) {
    if (sign>0) indices.push(a,b,c,b,d,c);
    else indices.push(a,c,b,b,c,d);
  }
  function loft(path,sides,part) {
    let last;
    for (const [f,h,w,r,tilt=0] of path) {
      const row = [];
      for (let j=0;j<sides;j++) {
        const a = tau*j/sides;
        row.push(vertex(w*cos(a),h+r*cos(tilt)*sin(a),f+r*sin(tilt)*sin(a),part,f,sin(a),cos(a)));
      }
      if (last) for (let j=0;j<sides;j++) {
        const k = (j+1)%sides;
        join(last[j],last[k],row[j],row[k],-1);
      }
      last=row;
    }
    for (const [cap,sign] of [[last,-1],[last.map(i=>i-(path.length-1)*sides),1]]) {
      for (let j=2;j<sides;j++) indices.push(cap[0],cap[j-(sign>0?1:0)],cap[j-(sign<0?1:0)]);
    }
  }
  loft([
    [-1.53,.064,.069,.059],[-1.33,.055,.23,.135],[-1.02,.022,.336,.223],
    [-.74,-.019,.393,.316],[-.41,-.052,.464,.414],[-.12,-.036,.512,.505],
    [.19,-.014,.54,.536],[.45,.019,.514,.513],[.65,.053,.46,.458],
    [.82,.095,.406,.39],[.93,.164,.369,.357],[1.072,.191,.35,.356],
    [1.207,.204,.308,.323],[1.33,.19,.239,.255],[1.41,.152,.153,.15],[1.43,.132,.081,.073],
  ],14,0);
  loft([[1.285,.106,.14,.109],[1.398,.114,.143,.113],[1.494,.124,.111,.103],
    [1.586,.105,.079,.075,.27],[1.631,.067,.058,.052,.83],
    [1.648,.013,.034,.033,1.4],[1.635,-.061,.007,.009,1.81]],10,1);
  loft([[1.286,.033,.124,.068],[1.414,.021,.112,.051],[1.527,.018,.074,.035],[1.596,.031,.025,.018]],7,2);

  function gaze(side) {
    let last;
    for (const [r,bulge] of [[.139,-.034],[.104,.009],[.081,.024],[.045,.035]]) {
      const row=[];
      for (let j=0;j<12;j++) {
        const a=tau*j/12, u=cos(a), v=sin(a);
        const f=.865*u*r+.5*bulge;
        row.push(vertex(side*(.299-.5*u*r+.865*bulge),.239+.92*v*r-.23*f,1.208+f,3,u*r/.105,v*r/.105,side));
      }
      if (last) for (let j=0;j<12;j++) {
        const k=(j+1)%12;
        join(last[j],last[k],row[j],row[k],side);
      }
      last=row;
    }
    for (let j=2;j<12;j++) indices.push(last[0],last[j-(side>0?1:0)],last[j-(side<0?1:0)]);
    let a,b;
    for (const [f,x,h,r] of [[.92,.312,.398,.01],[1.07,.345,.376,.044],[1.23,.323,.333,.05],[1.34,.242,.278,.041],[1.43,.136,.225,.01]]) {
      const c=vertex(side*x,h,f,4,0,1), d=vertex(side*(x-.072),h+r,f,4,1,1);
      if (a!==undefined) join(a,b,c,d,-side);
      a=c; b=d;
    }
  }
  const arm = [
    [.20,.625,-.672,.023,.286],[.53,.655,-.816,.079,.252],
    [.93,.55,-.931,.107,.207],[1.42,.548,-.961,.124,.173],
    [1.98,.714,-.787,.145,.139],[2.42,.773,-.602,.15,.108],
    [2.78,.747,-.372,.116,.075],[3.11,.688,-.113,.085,.062],
    [3.42,.572,.085,.046,.044],[3.756,.465,.316,.005,.022],
  ];
  function vaneHeight(x,f,h,u) {
    const i=arm.findIndex(station=>station[0]>=x);
    if (i<1) return h;
    const a=arm[i-1], b=arm[i], t=(x-a[0])/(b[0]-a[0]);
    const mid=j=>a[j]+t*(b[j]-a[j]);
    const trail=mid(2), span=mid(1)-trail;
    const chord=THREE.MathUtils.clamp((mid(1)-f)/span,0,1);
    const camber=mid(3)-.148*chord*chord-.009*(u*u+.51*u);
    return camber+(h-camber)*THREE.MathUtils.smoothstep(trail-f,0,.55);
  }
  function leading(side) {
    let last;
    for (const [x,a,b,h,r] of arm) {
      const row=[];
      for (let i=0;i<9;i++) {
        const angle=tau*i/9;
        const chord=.5-.5*cos(angle);
        row.push(vertex(side*x,h+r*sin(angle)*(.99-.48*chord)-.148*chord**2,a+chord*(b-a),5,x,chord,sin(angle)));
      }
      if(last) for(let i=0;i<9;i++) {
        const k=(i+1)%9;
        join(last[i],last[k],row[i],row[k], side);
      }
      last=row;
    }
    for(let i=2;i<9;i++) indices.push(last[0],last[i-(side>0?1:0)],last[i-(side<0?1:0)]);
  }

  function feather(side,kind,id,root,tip,width) {
    const dx=tip[0]-root[0], df=tip[2]-root[2], d=hypot(dx,df);
    const primary=kind===6 && id>=12;
    const bend=.06+.02*cos(id*2.31);
    let last;
    const extent=primary?.887:.922;
    for(const [t,scale] of [[0,.54],[.41,1.04],[.748,primary?.79:1],[extent,.7]]) {
      const row=[];
      for (const u of [-1,0,1]) {
        const w=width*scale*(u-.09*Math.abs(u))+bend*t*(1.-t);
        const f=root[2]+df*t+w*dx/d;
        const x=root[0]+dx*t-w*df/d;
        const h=root[1]+(tip[1]-root[1])*t+.046*sin(PI*t)-.028*u*u-.012*u;
        row.push(vertex(side*x,kind===6?vaneHeight(x,f,h,u):h,f,kind,u,t,id));
      }
      if (last) for(let i=0;i<2;i++) join(last[i],last[i+1],row[i],row[i+1],-side);
      last=row;
    }
    const end=vertex(side*tip[0],tip[1]-.02,tip[2],kind,0,1,id);
    for(let j=0;j<2;j++) indices.push(last[j+(side>0?1:0)],last[j+(side<0?1:0)],end);
  }

  for (const side of [-1,1]) {
    gaze(side);
    leading(side);
    for(let i=0;i<10;i++) {
      const u = i/9;
      feather(side,6,i,[.32+1.694*u,.027+.033*u,-.29+.11*u],
        [.411+2.26*u,-.215+.087*u-.028*sin(i*2.4),-1.437-.18*sin(PI*u)+.129*u],.212-.015*u);
    }
    const fingers = [
      [3.01,-1.33,-.104],[3.34,-1.275,-.145],[3.695,-1.18,-.168],
      [4.042,-1.048,-.166],[4.48,-.882,-.102],[4.823,-.566,.035],
      longPrimary,[4.923,.178,.164],[4.646,.426,.071],[4.169,.6,.004],
    ];
    for(let i=0;i<fingers.length;i++) {
      const [x,f,h]=fingers[i], u=i/9;
      feather(side,6,i+10,[2.064+u*1.046,.053-.047*u,-.101+.529*u],[x,h,f],.236-.057*u);
    }
    for(let j=0;j<6;j++) {
      const a=.121*(j+.5);
      feather(side,7,j,[j*.041+.021,.004-.012*j,-.84],
        [1.596*sin(a),-.04-.012*j,-1.117-1.597*cos(a)],.147);
    }
  }

  const geometry=new THREE.BufferGeometry();
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(points,3));
  geometry.setAttribute('plumage',new THREE.Float32BufferAttribute(pen,4));
  geometry.setIndex(indices);
  geometry.computeVertexNormals();
  return geometry;
}

const wingPose = `
  attribute vec4 plumage;
  attribute float bird;
  uniform vec4 stroke,trim,rudder,mateStroke,mateTrim,mateRudder;
  uniform mat4 mate;
  varying vec4 feather;
  varying vec3 rest, face, eye;
  vec2 turn(vec2 p,float a){
    vec2 t=vec2(cos(a),sin(a));
    return p*t.x+p.yx*t.y*vec2(-1.,1.);
  }
  void main(){
    feather=plumage;
    vec4 wing=mix(stroke,mateStroke,bird),poise=mix(trim,mateTrim,bird),tail=mix(rudder,mateRudder,bird);
    float part=plumage.x;
    vec3 q=position, n=normal;
    float side=sign(q.x), x=abs(q.x);
    rest=vec3(x,q.y,-q.z);
    if (part<4.5) {
      float amount=smoothstep(.45,1.12,-q.z);
      vec3 center=vec3(0.,.145,-.8);
      q-=center;
      q.xy=turn(q.xy,poise.z*amount);
      n.xy=turn(n.xy,poise.z*amount);
      q.yz=turn(q.yz,poise.y*amount);
      n.yz=turn(n.yz,poise.y*amount);
      q.xz=turn(q.xz,poise.x*amount);
      n.xz=turn(n.xz,poise.x*amount);
      q+=center;
    } else if(part<6.5) {
      float ext=smoothstep(2.41,4.98,x);
      float twist=wing.z*smoothstep(1.15,4.78,x);
      q.yz=turn(q.yz-vec2(.05,-.34),twist)+vec2(.05,-.34);
      n.yz=turn(n.yz,twist);
      float fold=wing.w*side*smoothstep(2.37,3.44,x);
      q.xz=turn(q.xz-vec2(2.46*side,-.44),fold)+vec2(2.46*side,-.44);
      n.xz=turn(n.xz,fold);
      float curl=side*(wing.y*smoothstep(2.1,2.92,x)+ext*poise.w);
      q.xy=turn(q.xy-vec2(2.48*side,.09),curl)+vec2(2.48*side,.09);
      n.xy=turn(n.xy,curl);
      float beat=(wing.x+side*tail.w)*side*smoothstep(.28,.84,x);
      q.xy=turn(q.xy-vec2(.32*side,.05),beat)+vec2(.32*side,.05);
      n.xy=turn(n.xy,beat);
    } else {
      float a=side*(.665-tail.x)*(plumage.w+.5)/5.5;
      q.xz=turn(q.xz-vec2(0.,.839),a)+vec2(0.,.839);
      n.xz=turn(n.xz,a);
      q.xy=turn(q.xy,tail.y);
      n.xy=turn(n.xy,tail.y);
      q.yz=turn(q.yz-vec2(0.,.84),tail.z)+vec2(0.,.84);
      n.yz=turn(n.yz,tail.z);
    }
    if(bird>.5) {
      q=(mate*vec4(q,1.)).xyz;
      n=mat3(mate)*n;
    }
    face=n;
    vec4 view=modelViewMatrix*vec4(q,1.);
    eye=-view.xyz*mat3(modelViewMatrix);
    gl_Position=projectionMatrix*view;
  }
`;

const plumageLight = `
  uniform vec3 sunlight;
  varying vec4 feather;
  varying vec3 rest,face,eye;
  const vec3 walnut=vec3(.122,.046,.018), peat=vec3(.033,.014,.011), oat=vec3(.91,.715,.454);
  float fleck(vec2 p) {
    vec3 i=fract(p.xyx*vec3(.1083,.1013,.1217));
    i+=dot(i,i.yxz+31.3);
    return fract((i.x+i.y)*i.z);
  }
  float plumageAt(vec2 st) {
    float width=fwidth(st.x)+fwidth(st.y);
    float row=floor(st.y);
    st.x+=row*.427+.24*sin(row*1.93+st.x*1.37);
    st.y+=.084*sin(3.6*st.x+st.y*2.2);
    float shade=fleck(floor(st));
    vec2 q=fract(st)-.5;
    q.x+=.197*(shade-.5);
    float edge=q.y+(.81+.39*shade)*q.x*q.x;
    float stipple=smoothstep(.09,.28,edge)*(1.-smoothstep(.3,.5,edge));
    float stroke=1.-smoothstep(.005,.06,abs(q.x));
    float pigment=.36*shade+stipple*(.6+.7*shade)+.13*stroke;
    return mix(.346,pigment,1.-smoothstep(.24,.99,width));
  }
  float rim(float d, float size, float w) {
    return 1.-smoothstep(size-w,size+w,d);
  }
  void main(){
    float part=feather.x, u=feather.y, v=feather.z, id=feather.w;
    vec3 E=normalize(eye);
    vec3 N=normalize(face);
    float underside=step(dot(N,E),0.);
    N*=1.-2.*underside;
    vec3 c=vec3(0.);
    float polish=.017,transmission=0.,light=0.;
    float x=rest.x, h=rest.y, f=rest.z;
    if(part<.5){
      float angle=atan(id,v);
      vec2 st=vec2(angle*4.2+f*.54,-f*6.3-.26*cos(angle*6.2));
      float speck=plumageAt(st);
      float buff=1.-smoothstep(-.12,.37,v+.12*sin(f*3.8));
      float cheek=smoothstep(.38,1.19,f)*(1.-smoothstep(-.18,.12,v));
      float hood=smoothstep(.63,1.12,f);
      vec3 back=mix(walnut,peat,.22+.35*hood)+vec3(.139,.063,.021)*speck;
      float throat=smoothstep(.26,.68,f);
      float theta=atan(id,-v);
      float belt=1.-smoothstep(.102,.47,abs(f+.225+.064*cos(7.*theta)+.033*sin(16.*theta)));
      vec2 patchUV=vec2(theta*4.1+.33*sin(f*5.24+theta*1.83),f*3.91+.63*cos(theta*2.));
      patchUV.x+=.47*floor(patchUV.y);
      float seed=fleck(floor(patchUV));
      vec2 daub=fract(patchUV)-.5;
      daub.x+=.27*(seed-.5)+.25*daub.y*(seed-.32);
      daub.y+=.18*(seed-.5);
      float radius=length(daub*vec2(2.94-1.63*belt+.69*daub.y,.84+.31*seed));
      float dash=(1.-smoothstep(.055,.376,radius))*(.15+.85*seed);
      float distanceFade=smoothstep(.23,.9,fwidth(st.x)+fwidth(st.y));
      vec3 breast=mix(oat,vec3(.73,.465,.227),.44-.33*throat+.24*speck);
      breast=mix(breast,walnut,mix((.31+.94*belt)*dash+.044*belt,.039+.16*belt,distanceFade));
      c=mix(back,breast,max(buff,cheek)*(.95-.24*hood));
      float mask=length((vec2(f,h)-vec2(1.174,.225))*vec2(.55,1.));
      c=mix(c,peat,.91*rim(mask,.112,.058)*hood);
      c+=vec3(.34,.195,.089)*smoothstep(-.028,.43,f)*smoothstep(.49,.95,v)*(.4+speck);
      c*=.69+.31*smoothstep(-1.59,-.72,f);
    } else if(part<2.5){
      float horn=smoothstep(1.441,1.54,f);
      c=mix(vec3(.95,.477,.032),vec3(.041,.026,.021),horn);
      if(part>1.5)c=mix(vec3(.54,.203,.014),peat,horn);
      c=mix(c,vec3(.014,.008,.005),rim(length((vec2(f,h)-vec2(1.426,.157))*vec2(.63,1.)),.017,.009));
      c*=.48+.52*smoothstep(.0,.024,abs(h-.059));
      polish=.21;
    } else if(part<3.5){
      vec2 uv=vec2(u-.093,v+.078);
      float d=length(uv),aa=clamp(fwidth(d)*.57,.014,.16);
      c=mix(vec3(.016,.007,.005),vec3(.472,.176,.017),rim(d,.763,aa));
      c*=.64+.42*rim(d,.63,.12)+.13*sin(atan(uv.y,uv.x)*19.);
      c=mix(c,vec3(.005,.002,.001),rim(d,.425,aa));
      light=1.21*rim(length(uv-vec2(.04,.212)),.117,aa);
      polish=.29;
    } else if(part<4.5){
      c=mix(vec3(.183,.066,.017),vec3(.513,.297,.139),u);
    } else if(part<5.5){
      float below=1.-smoothstep(-.12,.1,id);
      float scap=1.-smoothstep(1.48,2.62,x);
      float mantle=plumageAt(vec2(4.73*x+.68*v-.39*sin(2.5*x+v),4.26*v-.427*x+.39*sin(3.7*x)));
      vec3 dorsal=mix(peat,vec3(.26,.084,.022),.24+.56*scap)+mantle*vec3(.231,.116,.051);
      float stripe=1.-smoothstep(.09,.283,v);
      float dark=clamp(stripe*smoothstep(.36,.62,x)+.67*smoothstep(2.4,2.7,x)*(1.-smoothstep(2.72,3.41,x)),0.,1.);
      vec3 cover=mix(oat,walnut,dark)*(.81+.26*mantle);
      c=mix(dorsal,cover,below);
    } else {
      float edge=abs(u),shaft=1.-smoothstep(.01,.056,edge);
      float stretch=v+.031*u+.041*abs(u);
      float line=stretch*138.+id*3.;
      float grain=.061*sin(line)*(1.-smoothstep(.6,3.,fwidth(line)));
      float marks=stretch*5.9+.046*id;
      float bars=mix(1.-smoothstep(.065,.184,abs(fract(marks)-.56)),.25,smoothstep(.25,.87,fwidth(marks)));
      float tip=smoothstep(.782,.91,v);
      float fringe=smoothstep(.809,.999,edge);
      if(part<6.5){
        float finger=smoothstep(12.6,15.2,id);
        vec3 base=mix(vec3(.175,.091,.044),vec3(.076,.031,.015),v);
        base=mix(base,vec3(.041,.024,.023),finger*.79);
        vec3 below=mix(vec3(.82,.66,.468),vec3(.048,.027,.015),max(tip,.89*smoothstep(.61,.91,v)*finger));
        c=mix(base,below,underside);
        c*=1.-bars*(.15+.22*underside)*(1.-tip);
        transmission=.16;
      } else {
        vec3 base=mix(vec3(.315,.086,.017),vec3(.687,.162,.036),smoothstep(.15,.71,v));
        c=mix(base,vec3(.858,.572,.32),.76*underside);
        c=mix(c,peat,.91*rim(abs(stretch-.85),.043,.018));
        c=mix(c,oat,.64*smoothstep(.94,.983,v));
        transmission=.26;
      }
      c*=.89+.07*sin(id*2.)+.12*u+grain;
      c+=shaft*vec3(.13,.081,.052)*(.5+.5*underside);
      c*=1.-.24*fringe;
    }
    vec3 L=sunlight;
    float nl=dot(N,L), sun=max(0.,nl);
    float edge=1.-clamp(dot(N,E),0.,1.);
    vec3 bounce=mix(vec3(.69,.421,.299),vec3(.47,.527,.664),smoothstep(-1.,1.,N.y));
    vec3 amber=vec3(2.57,1.53,.775);
    vec3 lit=c*(bounce+amber*(sun+transmission*max(-nl,0.)));
    lit+=vec3(.94,.724,.44)*(.12*edge*edge+.19*edge*edge*sun);
    lit+=polish*vec3(1.54,1.19,.63)*pow(max(0.,dot(N,normalize(E+L))),45.)+light;
    gl_FragColor=vec4(lit,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;


export const mateLoop={at:[0,.62],swing:.97,sweep:.36,lead:.5,depth:.32,pace:-.21,start:1.2,size:.018};

export function redTail(THREE,kit,prepare=build=>build()) {
  const sun=new THREE.Vector3(-.86,.46,-.55).normalize(), inverse=new THREE.Quaternion();
  const {index,attributes}=prepare(()=>raptorGeometry(THREE)), geometry=new THREE.InstancedBufferGeometry().setIndex(index);
  for (const [name,attribute] of Object.entries(attributes)) geometry.setAttribute(name,attribute);
  geometry.setAttribute('bird',new THREE.InstancedBufferAttribute(new Float32Array([0,1]),1));
  geometry.instanceCount=1;
  const raptor=()=>({stroke:new THREE.Vector4(),trim:new THREE.Vector4(),rudder:new THREE.Vector4(),heading:new THREE.Quaternion(),
    origin:new THREE.Vector3(),ahead:new THREE.Vector3(),behind:new THREE.Vector3(),frame:new THREE.Matrix4()});
  const hawk=raptor(), mate=raptor(), {stroke,trim,rudder,origin,ahead,behind,frame}=hawk;
  const sunlight=sun.clone(), beside=new THREE.Matrix4(), away=new THREE.Matrix4(), size=new THREE.Vector3();
  const mesh=new THREE.Mesh(geometry,new THREE.ShaderMaterial({
    vertexShader:wingPose,fragmentShader:plumageLight,side:THREE.DoubleSide,
    uniforms:Object.fromEntries(Object.entries({stroke,trim,rudder,sunlight,mate:beside,mateStroke:mate.stroke,mateTrim:mate.trim,mateRudder:mate.rudder}).map(([key,value])=>[key,{value}])),
  }));
  mesh.frustumCulled=false;
  mesh.name='Red-tailed hawk';
  mesh.userData.light=mesh.userData.crosses=mesh.userData.roams=true;
  mesh.raycast=()=>{};
  kit.root.add(mesh);
  inTheWay(kit,mesh,[[-4.2,0,.3,1.1],[0,0,.4,1.7],[4.2,0,.3,1.1]]);
  const shade={value:Array.from({length:7},()=>new THREE.Vector4())};
  const curve = new THREE.CatmullRomCurve3([
    [-26,23,14],[-8,19,21],[12,14.8,23],[33,17,17],[46,21,-10],[27,24.5,-19],
    [4,26,-23],[-15,25,-22],[-34,22.5,-16],[-44,20,-3],[-38,20.5,11],[-31,22,15],
  ].map(point=>new THREE.Vector3(...point)),true,'centripetal');
  const glideHeight=12.6;
  const velocity = new THREE.Vector3(), accel = new THREE.Vector3();
  const forward = new THREE.Vector3(), right = new THREE.Vector3(), upAxis = new THREE.Vector3(), back = new THREE.Vector3();
  const worldUp = new THREE.Vector3(0,1,0);
  const basis = new THREE.Matrix4(), roll = new THREE.Matrix4(), pitch = new THREE.Matrix4();
  let sightSlope = 0;
  function place(tau,out) {
    const w = 2*Math.PI*tau;
    const u = hawkRoute(tau);
    curve.getPointAt(((u%1)+1)%1,out);
    out.x += .4*Math.sin(5*w+2.1);
    const pass = THREE.MathUtils.smootherstep(tau,.43,.616)*(1-THREE.MathUtils.smootherstep(tau,.74,.902));
    out.y += .5*sin(3*w+1.7)+.26*sin(7*w+.4)-8.07*pass-2.41*bump(tau,farPass,.155)-1.07*bump(tau,.775,.102);
    out.z += .35*sin(4*w+.9)+9.12*bump(tau,.601,.237)+3.8*bump(tau,.733,.104)+1.42*bump(tau,.79,.089);
    out.z += 5.4*bump(tau,.42,.21)*THREE.MathUtils.smoothstep(kit.phase?.heroStep??0,0,24);
    if (sightSlope>0) {
      const leg=tau>.7 ? tau-1 : tau;
      const approach=THREE.MathUtils.smootherstep(leg,-.171,-.013)*(1-THREE.MathUtils.smootherstep(leg,.185,.346));
      const low=out.y*Math.min(1,.79/sightSlope);
      const shoulder=Math.max(0,2-Math.abs(low-glideHeight));
      const altitude=Math.max(glideHeight,low)+shoulder*shoulder/8;
      const track=20.68+3.88*bump(tau,nearPass,.132);
      out.y+=approach*(altitude-out.y);
      out.z+=approach*(track+sightSlope*low+Math.min(sightSlope,2.4)*(altitude-low)-out.z);
    }
    return out;
  }
  const joint = new THREE.Vector3();
  function bone(k,x,y,z,radius) {
    joint.set(x,y,z).applyMatrix4(frame).add(mesh.position);
    shade.value[k].set(joint.x,joint.y,joint.z,radius);
  }
  function arm(side,index) {
    const a=stroke.x*side+rudder.w;
    const ca=cos(a), sa=sin(a);
    bone(index,side*(.32+2.16*ca)-.04*sa,.05+side*2.16*sa+.04*ca,-.03,.74);
    const dz=.34-longPrimary[1],dy=longPrimary[2]-.07;
    const sweep=stroke.w*side, curl=side*(stroke.y+trim.w);
    const lifted=dy*cos(stroke.z)-dz*sin(stroke.z);
    const trail=dy*sin(stroke.z)+dz*cos(stroke.z)+.10;
    const reach=(longPrimary[0]-2.46)*side;
    const span=reach*cos(sweep)-trail*sin(sweep)-.02*side;
    const x=2.16*side+span*cos(curl)-(lifted-.04)*sin(curl);
    const h=.04+span*sin(curl)+(lifted-.04)*cos(curl);
    bone(index+1,.32*side+x*ca-h*sa,.05+x*sa+h*ca,reach*sin(sweep)+trail*cos(sweep)-.44,.34);
  }
  function position(fall=0) {
    mesh.position.copy(origin);
    mesh.position.y-=fall;
    mesh.position.z+=.154*fall;
    bone(0,0,0,0,.74);
    arm(1,1);
    arm(-1,3);
    bone(5,0,.117,-1.42,.281);
    bone(6,0,-.127-1.56*sin(rudder.z),2.4,.173+1.27*sin(rudder.x));
  }
  const sunrise=kit.root.getObjectByName('Sunrise balloon');
  const wicker=new THREE.Vector3();
  let pass=0;
  if (sunrise) kit.prepareView?.(()=>{
    if(!pass) return;
    wicker.set(0,-8.95*sunrise.scale.x,0).applyQuaternion(sunrise.quaternion).add(sunrise.position);
    const distance=origin.distanceTo(wicker);
    position(1.2*pass*(1.-THREE.MathUtils.smootherstep(distance,6.75,13.25)));
  });
  kit.prepareView?.(()=>kit.soundAt?.(2,mesh,0,0,0));
  kit.tick(time=>{
    const t = kit.phase?.enabled===false ? 0 : time;
    const tau = hawkPhase(t);
    const w = 2*Math.PI*tau;
    const {config,folded}=kit.phase??{};
    const height=config?.seat?.y??config?.eyeY??260;
    const distance=config?.seat?.z??config?.eyeZ??350;
    sightSlope=folded && config?.tabletop ? THREE.MathUtils.clamp((distance-46)/Math.max(100,height),.33,3.1) : 0;
    const step = .35/hawkPeriod;
    place(tau,origin);
    place((tau+step)%1,ahead);
    place((tau-step+1)%1,behind);
    fly(hawk,.35,w,hawkEffort(tau),bump(tau,.14,.034),bump(tau,.13,.07));
    mesh.quaternion.copy(hawk.heading);
    sunlight.copy(sun).applyQuaternion(inverse.copy(mesh.quaternion).invert());
    origin.z+=kit.phase?.heroStep??0;
    origin.y+=kit.phase?.heroRise??0;
    pass=THREE.MathUtils.smootherstep(tau,.545,.653)*(1.-THREE.MathUtils.smootherstep(tau,.795,.874));
    position();
  });
  const [{route:[before,spot,after]}]=frameFlight(kit,[mateLoop],5.2,0);
  kit.prepareView?.(()=>{
    geometry.instanceCount=spot.w>0 ? 2 : 1;
    if (geometry.instanceCount<2) return;
    const tau=hawkPhase(kit.phase.time.value+hawkPeriod/3);
    mate.origin.copy(spot);
    mate.ahead.copy(after);
    mate.behind.copy(before);
    fly(mate,stride,2*Math.PI*tau,hawkEffort(tau),0,0,1/spot.w);
    mesh.updateMatrix();
    beside.compose(mate.origin,mate.heading,size.setScalar(spot.w)).premultiply(away.copy(mesh.matrix).invert());
  });
  function fly({stroke,trim,rudder,heading,origin,ahead,behind,frame},step,w,effort,glance,nod,units=1) {
    velocity.subVectors(ahead,behind).multiplyScalar(units/(2*step));
    accel.copy(ahead).add(behind).addScaledVector(origin,-2).multiplyScalar(units/(step*step));
    const speed = velocity.length();
    forward.copy(velocity).normalize();
    right.crossVectors(forward,worldUp).normalize();
    upAxis.crossVectors(right,forward);
    const bank = THREE.MathUtils.clamp(Math.atan2(accel.dot(right),9.8),-.95,.95);
    const beat=wingAngle(w);
    const dive=THREE.MathUtils.clamp((speed-2.2)/3.4,0,1);
    const reach=wingReach(beat);
    stroke.set(.112+.04*sin(3*w+1)+effort*.626*sin(beat),
      .081+.027*sin(7*w+.5)+effort*.54*sin(beat-.98),
      -.046-.042*dive+effort*.223*sin(beat-.81),
      .017+effort*.37*reach*reach);
    trim.set(.244*sin(2*w+.8)+.14*sin(9*w)+.38*glance,
      -.044+.067*sin(3*w+2.)-.28*nod,
      bank*.84,.061*sin(7*w+.52)+effort*.19*sin(beat-1.65));
    rudder.set(.432+.168*(1.-dive)+.113*effort+.148*Math.abs(bank),
      .3*bank,.032+.044*(1.-dive)+.089*effort+.027*sin(5*w+.82),.032*sin(5*w+.47));
    basis.makeBasis(right,upAxis,back.copy(forward).negate());
    roll.makeRotationZ(-bank);
    pitch.makeRotationX(.06+.081*effort+.031*(1-dive)+effort*.026*sin(beat-.4));
    frame.copy(basis).multiply(roll).multiply(pitch);
    origin.y+=effort*.088*sin(beat-.7)/units;
    heading.setFromRotationMatrix(frame);
  }
  return shade;
}

export const raptorShadow = `
  uniform vec4 overflight[7];
  float plumeShadow(vec3 q,vec4 a,vec4 b,float blur) {
    vec3 d=b.xyz-a.xyz;
    vec3 s=d-sun*dot(d,sun);
    vec3 f=a.xyz-q;
    f-=sun*dot(f,sun);
    float t=clamp(-dot(f,s)/max(.001,dot(s,s)),0.,1.);
    float w=mix(a.w,b.w,t);
    return 1.-smoothstep(w*.76,w+blur,length(f+t*s));
  }
  float hawkShade(vec3 p) {
    vec4 center=overflight[0];
    vec3 delta=center.xyz-p;
    float reach=dot(delta,sun);
    vec3 gap=delta-reach*sun;
    if(reach<0. || dot(gap,gap)>64.) return 0.;
    float pen=.22+.017*reach;
    float a=plumeShadow(p,center,overflight[1],pen);
    float b=plumeShadow(p,overflight[1],overflight[2],pen);
    float c=plumeShadow(p,center,overflight[3],pen);
    float d=plumeShadow(p,overflight[3],overflight[4],pen);
    float e=plumeShadow(p,center,overflight[5],pen);
    float f=plumeShadow(p,center,overflight[6],pen);
    return exp(-.009*reach)*.8*max(max(max(a,b),max(c,d)),max(e,f));
  }
`;
