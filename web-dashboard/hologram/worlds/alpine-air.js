import { flightPeriod, flightPhase } from './rescue-clock.js';
import { rescueCraft } from './alpine-rescue.js';

export const rotorTurns=232;
export const rotorSweep=`
  float sweptBlade(float x,float halfBlade) {
    const float period=1.5707963;
    float k=floor(x/period), u=x-k*period;
    return 2.*halfBlade*k+min(u,halfBlade)+max(0.,u-period+halfBlade);
  }
  float rotorCover(float angle,float radius,float window) {
    float halfBlade=min(.7853982,.04/max(radius,.14));
    float h=max(window,.0001);
    float x=angle+.018+.031*smoothstep(.7,1.,radius);
    return (sweptBlade(x+h,halfBlade)-sweptBlade(x-h,halfBlade))/(2.*h);
  }
`;

const glasshouse=`
  float panel(vec2 d,float r) {
    return length(max(d+r,0.))+min(0.,max(d.x,d.y)+r)-r;
  }
  float panes(vec3 q) {
    float z=abs(q.z), x=q.x, y=q.y, angle=x+.52*y;
    float wind=panel(vec2(1.884-angle,max(.036-z,-.226-y)),.07);
    float doors=panel(vec2(max(.347-x,angle-1.75),max(-.068-.086*x-y,y-.839)),.15);
    float ward=panel(vec2(abs(x+.445)-.613,abs(y-.295)-.408),.146);
    float toes=panel(vec2(max(2.531-x,.201-z),abs(y+.487)-.17),.112);
    return min(min(wind,toes),min(doors,ward));
  }
`;

const avionics=`
  varying vec3 point, norm, sight;
  varying vec4 panelColor;
  uniform vec3 sunAxis, skyAxis;
  uniform vec2 spins;
`;

const common=`
  ${rotorSweep}
  ${avionics}
  ${glasshouse}
  vec3 sheen(vec3 n,vec3 v,float gloss){
    vec3 ray=reflect(-v,n);
    float height=dot(ray,skyAxis);
    float direct=max(0.,dot(ray,sunAxis));
    float edge=pow(1.-max(.0,min(1.,abs(dot(v,n)))),3.);
    float sil=dot(ray,vec3(.14,.25,.73));
    float snow=1.-smoothstep(-.19,.24,height+.135*sin(sil*14.)+.075*cos(33.*sil));
    vec3 lit=mix(vec3(.79,.413,.215),vec3(.119,.292,.649),smoothstep(.06,.48,height));
    lit=mix(lit,vec3(.212,.364,.544)+.29*smoothstep(-.34,.21,-height),snow);
    lit+=vec3(1.,.68,.385)*(6.*pow(direct,124.)+.61*pow(direct,15.));
    return lit*(.41+.47*edge)*gloss;
  }
`;

const frameVertex=`
  ${avionics}
  attribute vec2 joint;
  attribute vec4 finish;
  uniform float blur;
  void main(){
    vec3 p=position,n=normal;
    panelColor=finish;
    if(joint.x>.5){
      bool primary=joint.x<1.5;
      float phi=primary?spins.x:spins.y;
      float c=cos(phi),s=sin(phi);
      mat2 turn=mat2(c,s,-s,c);
      if(primary){
        p.xz=turn*p.xz;
        n.xz=turn*n.xz;
        p.y+=.084*joint.y*sin(phi+p.z*.43)*.041;
      }else{
        vec2 center=vec2(-7.48,.98);
        p.xy=center+turn*(p.xy-center);
        n.xy=turn*n.xy;
      }
      if(blur>.5 && finish.a>7.5)p=primary?vec3(0.,1.74,0.):vec3(-7.48,.98,.24);
    }
    point=p;
    norm=n;
    sight=(cameraPosition-(modelMatrix*vec4(p,1.)).xyz)*mat3(modelMatrix);
    gl_Position=projectionMatrix*modelViewMatrix*vec4(p,1.);
  }
`;

const airframe=`
  ${common}
  uniform float clock;
  void main(){
    vec3 p=point,v=normalize(sight),n=normalize(norm);
    if(dot(n,v)<0.) n=-n;
    float m=panelColor.a, gloss=.13;
    vec3 enamel=panelColor.rgb;
    if(m>8.5){
      float clearance=panes(p);
      if(clearance<0.)discard;
      float y=p.y,x=p.x;
      float stripe=abs(y+.48+.028*x-smoothstep(1.14,3.,-x)*.567);
      float chine=x+.55*y+1.81;
      vec3 cream=vec3(.994,.971,.855);
      enamel=mix(enamel,cream,smoothstep(.866,.885,y));
      enamel=mix(enamel,cream,1.-smoothstep(.078,.095,stripe));
      enamel=mix(enamel,vec3(.176,.014,.006),1.-smoothstep(-.769,-.709,y));
      float mark=min(abs(x+6.38+y*.46)-.32,min(abs(chine+.148)-.116,abs(chine+.459)-.055));
      enamel=mix(enamel,vec3(1.,.562,.004),1.-smoothstep(-.013,.013,mark));
      if(x<-4.8 && abs(x+5.38+y*.46)<.086)enamel=cream;
      float seam=min(abs(x-.262),min(abs(x+.10*y+1.16),abs(x+.29*y-1.764)));
      if(abs(y-.157)<.774)enamel*=.26+.74*smoothstep(.004,.023,seam);
      enamel=mix(vec3(.004,.009,.024),enamel,smoothstep(.037,.054,clearance));
      gloss=.124;
    }else if(m<1.5 && m>.5){
      enamel*=.29;
      gloss=1.;
    }else if(m>1.5 && m<2.5)gloss=.263;
    else if(m>2.5 && m<3.5)gloss=.012;
    float nl=dot(n,sunAxis),up=dot(n,skyAxis);
    float level=clamp(.54+.46*up,.0,1.);
    vec3 lamp=vec3(1.42,.94,.648)*max(0.,nl+.098);
    vec3 fill=mix(vec3(.388,.404,.539),vec3(.571,.736,.97),level);
    float underside=1.-smoothstep(-.93,-.367,p.y);
    float cavity=1.-smoothstep(.84,1.1,abs(p.z));
    float cabin=(1.-smoothstep(.72,.898,p.y))*smoothstep(-.56,-.35,p.y)*smoothstep(-1.26,-.83,p.x)*(1.-smoothstep(1.86,2.29,p.x));
    vec3 rgb=enamel*(lamp+fill)*mix(1.,.49,cabin*cavity)*(1.-.34*underside);
    rgb+=sheen(n,v,gloss);
    if(m<.5 && p.y>.93 && abs(p.x)<2.27) {
      float al=1.-smoothstep(.05,.408,length(p.xz)-.05);
      rgb*=.816-.61*al;
    }
    if(m>3.5 && m<7.5){
      float cycle=abs(fract(clock*.831)-.24);
      float flare=exp(-755.*cycle*cycle)+.77*exp(-1184.*(cycle-.147)*(cycle-.147));
      rgb+=enamel*(m<4.5?.44+9.*flare:3.45);
    }
    gl_FragColor=vec4(rgb,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

const clearVertex=`
  ${avionics}
  attribute vec2 joint;
  void main(){
    point=position;
    norm=normal;
    sight=(cameraPosition-(modelMatrix*vec4(point,1.)).xyz)*mat3(modelMatrix);
    panelColor=vec4(joint,0.,0.);
    gl_Position=projectionMatrix*modelViewMatrix*vec4(position,1.);
  }
`;

const windshield=`
  ${common}
  uniform float blur;
  void main(){
    float lane=panelColor.x;
    vec3 rgb;
    float alpha;
    if(lane<.5){
      if(panes(point)>=0. || dot(sight,norm)<=0.)discard;
      vec3 n=normalize(norm), v=normalize(sight);
      float edge=pow(clamp(1.-dot(v,n),0.,1.),2.);
      vec3 reflected=sheen(n,v,1.);
      rgb=vec3(.007,.027,.081)+reflected*vec3(.349,.513,.721);
      alpha=.45+.48*edge;
    }else{
      if(blur<.5)discard;
      bool mainBlade=lane<1.5;
      vec2 r=mainBlade?point.xz:point.xy-vec2(-7.48,.98);
      float R=mainBlade?5.317:.882;
      float radius=length(r)/R;
      if(radius>1. || radius<.1)discard;
      float angle=atan(r.y,r.x)-(mainBlade?spins.x+.45:spins.y+.785398);
      float tip=smoothstep(mainBlade?.901:.83,mainBlade?.937:.891,radius);
      float dr=.049/max(radius,.14);
      alpha=(mainBlade?mix(.009,rotorCover(angle,radius,.142),.97):dr*1.2732)*(.90+.1*tip);
      rgb=mix(vec3(.009,.014,.026),vec3(1.56,.721,.036),tip);
    }
    gl_FragColor=vec4(rgb,alpha);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;
const overflight = [
  [-15, 18.1, 43],
  [1, 14.7, 42],
  [18.3, 12.97, 36.8],
  [34.8, 17, 27],
  [49.65, 23, 12.7],
  [50.15, 27, -5.2],
  [42.25, 31, -27.5],
  [20, 34.1, -31.1],
  [-3.8, 32, -34.89],
  [-25.8, 32.4, -31],
  [-51.4, 30, -24.8],
  [-55.3, 28, -3],
  [-53.8, 25, 18.6],
  [-35.84, 23.43, 34.41],
];
export { flightPeriod };
export const hullScale = 1.225;
export function mountainRescue(THREE, kit, light) {
  const get = THREE.scenerySet('rescue', () =>
    rescueCraft(THREE),
  );
  const outer = new THREE.Group();
  outer.name = 'Air rescue';
  const uniforms = {
    clock: light.clock,
    spins: { value: new THREE.Vector2() },
    blur: { value: 0 },
    sunAxis: { value: new THREE.Vector3(-0.85, 0.36, 0.33).normalize() },
    skyAxis: { value: new THREE.Vector3(0, 1, 0) },
  };
  for (const glass of [false, true]) {
    const node = new THREE.Mesh(
      get(glass ? 'coat' : 'craft'),
      new THREE.ShaderMaterial({
        vertexShader: glass ? clearVertex : frameVertex,
        fragmentShader: glass ? windshield : airframe,
        uniforms,
        side: THREE.DoubleSide,
        transparent: true,
        blending: glass ? THREE.NormalBlending : THREE.NoBlending,
        forceSinglePass: true,
        depthWrite: !glass,
      }),
    );
    if (!glass) node.geometry.boundingSphere = new THREE.Sphere(new THREE.Vector3(-1.59, 0.18, 0), 7.2);
    node.name = glass ? 'Flight deck glass and rotor arcs' : 'Rescue helicopter';
    node.renderOrder = glass ? 37 : 36;
    Object.assign(node.userData, { light: true, roams: 'air' });
    node.raycast = () => {};
    outer.add(node);
  }

  const route = new THREE.CatmullRomCurve3(
    overflight.map((x) => new THREE.Vector3(...x)),
    true,
  );
  route.arcLengthDivisions = 560;
  if (kit.phase) kit.phase.overflight = { path: route.getSpacedPoints(32), radius: 8.7 };
  const ahead = new THREE.Vector3(),
    aft = new THREE.Vector3(),
    forward = new THREE.Vector3(),
    east = new THREE.Vector3();
  const side = new THREE.Vector3(),
    zenith = new THREE.Vector3(0, 1, 0);
  const heading = new THREE.Matrix4(),
    bank = new THREE.Matrix4(),
    lift = new THREE.Matrix4();
  const axes = new THREE.Quaternion(),
    lightDirection = new THREE.Vector3();
  const air = { value: Array.from({ length: 4 }, () => new THREE.Vector4()) };
  const [hull, nose, mast, apron] = air.value;
  const { sin, PI } = Math;
  const wrap = (t) => t - Math.floor(t);
  const derivatives = {};
  function pose(seconds,p) {
    const u = wrap(flightPhase(seconds,derivatives));
    const { t, a, velocity, braking } = derivatives;
    route.getPointAt(u, p);
    route.getPointAt(wrap(u + 0.0175), ahead);
    route.getPointAt(wrap(u - 0.0175), aft);
    ahead.sub(p);
    aft.subVectors(p, aft);
    forward.addVectors(ahead, aft);
    const pitch = Math.atan2(forward.y, Math.hypot(forward.x, forward.z));
    forward.y = 0;
    forward.normalize();
    side.crossVectors(forward, zenith);
    ahead.normalize();
    aft.normalize();
    const turn = ahead.sub(aft).dot(side);
    const tilting = 0.474 * Math.tanh(1.28 * velocity * turn) + 0.017 * sin(13 * a + 1.14);
    const nod = 0.23 * pitch - 0.057 * velocity - 0.062 * braking + 0.016 * sin(11 * a + 0.84);
    heading
      .makeBasis(forward, zenith, side)
      .multiply(bank.makeRotationX(tilting))
      .multiply(lift.makeRotationZ(nod));
    p.y += 0.256 * sin(9 * a + 0.221) + 0.099 * sin(23 * a);
    p.z += kit.phase?.heroStep ?? 0;
    return heading;
  }
  let angle = 0;
  function tick(seconds) {
    const t = seconds / flightPeriod;
    outer.quaternion.setFromRotationMatrix(pose(seconds,outer.position)).normalize();
    outer.scale.setScalar(hullScale);
    angle = wrap(t * rotorTurns) * 2 * PI;
    uniforms.spins.value.set(angle, wrap(t * 1233) * 2 * PI);
    relay();
  }
  function relay() {
    const p = outer.position;
    const enter = THREE.MathUtils.smootherstep(light.reveal.value, 0.02, 0.78);
    outer.visible = enter > 0;
    outer.scale.multiplyScalar(enter);
    p.y += 7 * (1 - enter);
    const sun = light.sunrise.value;
    lightDirection.set(-0.85, 0.36 + 0.05 * sun, 0.33 + 0.06 * sun).normalize();
    axes.copy(outer.quaternion).conjugate();
    uniforms.sunAxis.value.copy(lightDirection).applyQuaternion(axes);
    uniforms.skyAxis.value.copy(zenith).applyQuaternion(axes);
    const moving = kit.phase?.enabled !== false;
    uniforms.blur.value = moving ? 1 : 0;
    heading.makeRotationFromQuaternion(outer.quaternion);
    east.setFromMatrixColumn(heading, 0);
    side.setFromMatrixColumn(heading, 1);
    hull.set(p.x, p.y, p.z, outer.scale.x);
    nose.set(east.x, east.y, east.z, angle + 0.45);
    mast.set(side.x, side.y, side.z, moving ? 1 : 0);
  }
  tick(0);
  return {
    plane: outer,
    circuit: { period: flightPeriod, pose },
    tick,
    relay,
    air,
    receive(group) {
      apron.set(group.scale.y, group.position.y, 0, 0);
    },
  };
}
