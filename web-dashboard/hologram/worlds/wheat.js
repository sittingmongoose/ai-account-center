import * as THREE from 'three';
import { scenery } from './scenery.js';
import { farmGround, tractorPose } from './farm-ground.js';
import { shelterbelts } from './farm-horizon.js';
import { farmGrain, farmShade, fieldDepth, fieldLight, fieldNoise, fieldPerspective } from './farm-light.js';
import { prairieWind } from './farm-wind.js';

const wind = prairieWind+fieldLight+`
  uniform float span;
  float bridleway(vec2 p) {
    float bend=17.6+6.8*cos((p.y-9.)*.094)-.391*(p.y-8.)+1.14*sin(.238*p.y);
    float rut=abs(p.x-bend);
    float track=1.-smoothstep(.09,.52,abs(rut-.93));
    float strip=1.-smoothstep(.69,1.84,rut);
    return (.54*track+.46*strip)*smoothstep(7.,14.,p.y)*(1.-smoothstep(73.,102.,p.y));
  }
  float shadow(vec2 p){
    vec2 d=p-vec2(-3.,-2.);
    float along=clamp((d.y-.52*(d.x-clamp(d.x,-span,span)))*.78,0.,24.);
    float center=clamp(10.4*floor((d.x-along*1.83+span)/10.4+.5)-span,-span,span);
    vec2 q=d-vec2(center,0.);
    vec2 sun=vec2(.878,.479);
    float reach=clamp(dot(q,sun),0.,48.);
    float shade=1.-smoothstep(3.7,5.1+.085*reach,length(q-sun*reach));
    return (1.-.62*shade)*(1.-.68*(1.-smoothstep(4.4,6.4,length(q))));
  }
`;

const terrain = `
  varying vec3 field;
  varying vec3 grade;
  float hash(vec2 p){
    vec3 q=fract(p.xyx*.1031);
    q+=dot(q,q.yzx+33.33);
    return fract((q.x+q.y)*q.z);
  }
  ${fieldNoise}
  ${farmGround}
  void main(){
    vec2 p=field.xz;
    vec2 footprint=fwidth(p);
    vec2 earth=mat2(.8,.6,-.6,.8)*p;
    float dust=noise(earth*2.7);
    float fold=noise(earth*.092);
    vec2 bent=p+vec2(2.3,-1.8)*(fold-.5);
    float broad=noise(bent*.112);
    float distanceToYard=length(p);
    vec3 gust=windAt(p,seconds);
    float comb=dot(p,vec2(1.,.168))+.81*sin(.156*p.y)+.62*fold+.16*broad;
    float pitch=comb*6.71;
    float rows=sin(pitch)*(1.-smoothstep(.72,3.1,fwidth(pitch)));
    vec2 lean=mat2(.8,.6,-.6,.8)*gust.xy*gust.z;
    vec2 flow=earth-.62*lean;
    vec2 stream=vec2(.59*flow.x+.81*flow.y,-.81*flow.x+.59*flow.y);
    float streak=noise(stream*vec2(.46,1.79)+fold);
    float blade=noise((earth-.33*lean)*vec2(7.23,2.43));
    float straw=noise((stream+.18*streak)*vec2(2.37,11.23));
    float fiber=.61*blade+.39*straw;
    float tipping=smoothstep(.49,.87,fiber+.18*streak);
    float glint=tipping*max(.0,.18+.79*gust.z+.21*rows);
    vec3 n=normalize(grade);
    float sun=clamp(dot(n,vec3(-.818,.404,-.41))+.56,.29,1.29);
    float light=.22+.19*fold+.26*streak+.073*rows+.28*fiber+gust.z*(.33+.42*streak);
    vec3 crop=mix(vec3(.266,.102,.018),vec3(.813,.404,.071),.69*broad+.31*fold)*light;
    crop+=vec3(.425,.262,.084)*glint;
    float swale=bridleway(p+vec2(.23*(dust-.5)+.42*(streak-.5),0.));
    crop=mix(crop,vec3(.169,.083,.032)*(.62+straw+.41*dust)+vec3(.189,.11,.027)*tipping,swale);
    float axis=p.x-24.-.38*p.y-4.*sin(p.y*.077);
    float road=abs(axis);
    float lane=length(vec2(max(max(-3.-p.x,p.x-24.),0.),p.y-1.4));
    road=min(road,lane);
    float yard=length(vec2(max(0.,abs(p.x+3.)-span),p.y+2.));
    float shed=length(max(abs(p-vec2(33.6,-10.))-vec2(6.94,4.),vec2(0.)));
    float outside=min(min(yard-5.65,shed-.53),road-2.48);
    vec2 local=tractorSpace(p);
    float turnout=length(max(abs(local-vec2(1.,.1))-vec2(2.39,1.12),vec2(0.)));
    outside=min(outside,turnout-.51);
    vec3 soil=vec3(0.);
    if (outside<1.14) {
      float rut=1.-smoothstep(.101,.463,abs(road-1.29)+dust*.124);
      float gravel=hash(floor(p*11.));
      float lod=log2(max(.001,max(footprint.x,footprint.y)*7.23));
      float clods=textureLod(grainMap,(p*7.23+.5)/256.,lod).r;
      float sand=textureLod(grainMap,(vec2(axis*5.7,p.y*.743)+.5)/256.,lod-.5).r;
      float track=tread(local,clods);
      float compact=1.-smoothstep(.052,.195,abs(fract((p.y-.64*abs(road-1.29))*3.+dust*.41)-.5));
      float ruts=rut*(.32+.174*compact+.17*sand);
      float grit=smoothstep(.67,.91,.71*gravel+.29*clods);
      soil=mix(vec3(.197,.078,.031),vec3(.58,.312,.124),.37*broad+.39*dust+.24*sand);
      soil*=.48+.39*clods+.27*gravel+.29*dust;
      soil*=1.-max(track,ruts);
      soil+=vec3(.281,.202,.126)*grit*(1.-track);
      soil+=vec3(.27,.204,.115)*rut*smoothstep(.61,.79,broad*.6+dust*.4);
    }
    float distanceScale=smoothstep(38.,130.,distanceToYard);
    float boundary=dot(bent,vec2(.031,.021))+.052*field.y+.27*fold;
    float bank=abs(fract(boundary)-.5);
    float verge=1.-smoothstep(.016,.094,bank);
    float hedge=1.-smoothstep(.009,.045+fwidth(boundary),bank+.014*blade);
    float parcel=smoothstep(.39,.64,noise(earth*.031)+.24*verge);
    crop=mix(crop,crop*vec3(.43,.78,.68),distanceScale*parcel);
    crop*=1.-.38*verge*distanceScale;
    crop=mix(crop,vec3(.109,.122,.039)*(.52+streak+fiber),hedge*distanceScale);
    crop*=.93+.16*sin(.043*p.y+.082*p.x+.71*broad);
    vec3 rgb=mix(soil,crop,smoothstep(-.55,.65,outside+streak-.45));
    if (p.x>19. && p.x<50. && abs(p.y)<20.) rgb*=contact(p);
    float shade=texture2D(groveShade,shadeUV(p+.26*gust.xy*gust.z)).r;
    rgb*=shadow(p)*sunbreak(p,seconds)*sun;
    rgb*=mix(vec3(1.),vec3(.119,.19,.318),shade*(1.16-.27*fiber));
    gl_FragColor=vec4(haze(rgb,p),1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

function elevation(x,z) {
  const distance = Math.hypot(x,z);
  const bank = THREE.MathUtils.smoothstep(z,12,45)*(1-THREE.MathUtils.smoothstep(distance,57,106));
  const rise = 1.86+1.32*Math.sin(.094*x+.107*z)+.97*Math.cos(.144*z-.051*x);
  return bank*rise+THREE.MathUtils.smoothstep(distance,45,132) *
    (5.4+3.8*Math.sin(x*.047+z*.024)+2.13*Math.cos(.082*z-.025*x)+1.6*Math.sin(.13*x+.086*z));
}

function terrainGeometry() {
  const geometry = new THREE.PlaneGeometry(480,480,40,40).rotateX(-Math.PI/2);
  const vertices = geometry.attributes.position;
  for (let i=0; i<vertices.count; i++) {
    vertices.setY(i,elevation(vertices.getX(i),vertices.getZ(i)));
  }
  geometry.computeVertexNormals();
  return geometry;
}

function landscape(uniforms) {
  const geometry = scenery('prairie',terrainGeometry);
  const material = new THREE.ShaderMaterial({
    uniforms,
    vertexShader: fieldPerspective+`
      varying vec3 field;
      varying vec3 grade;
      void main(){
        field=position;
        grade=normal;
        gl_Position=projectionMatrix*modelViewMatrix*(vec4(position,1.)+distanceShift(position.xz));
      }
    `,
    fragmentShader: wind+fieldDepth+terrain,
  });
  return new THREE.Mesh(geometry,material);
}

function groundHeight(x,z) {
  const left = Math.floor(x/12)*12, back = Math.floor(z/12)*12;
  const u = (x-left)/12, v = (z-back)/12;
  const cross = elevation(left+12,back), along = elevation(left,back+12);
  return u+v<=1 ? (1-u-v)*elevation(left,back)+u*cross+v*along
    : (u+v-1)*elevation(left+12,back+12)+(1-v)*cross+(1-u)*along;
}

function seeds() {
  let seed = 3751;
  const random = () => (seed = Math.imul(seed,1664525)+1013904223 >>> 0)/4294967296;
  const roots = [];
  const c = Math.cos(tractorPose.yaw), s = Math.sin(tractorPose.yaw);
  function turnout(x,z) {
    const dx = x-tractorPose.x, dz = z-tractorPose.z;
    return Math.abs(c*dx-s*dz-1)<3.25 && Math.abs(s*dx+c*dz)<1.98;
  }
  function sow(left,back,width,depth,cols,rows,margin=0) {
    for (let j=0; j<rows; j++) {
      const stagger = random();
      for (let i=0; i<cols; i++) {
        const x = left+(i+stagger+.89*(random()-.5))*width/cols;
        const z = back+(j+random())*depth/rows;
        const grain = random();
        const meadow = Math.sin(.31*x+.72*z)+.43*Math.sin(.83*x-.47*z);
        if (margin && z>back+depth-margin*grain+meadow+2.2*Math.sin(.21*x)) continue;
        if (back===-16 && z< -8-7*grain+meadow) continue;
        if (x>25 && x<41 && z< -2.13+.91*meadow && z> -8 && grain>.09) continue;
        if (turnout(x,z) || Math.hypot(Math.max(-3-x,x-24,0),z-1.4)<2.74 ||
            (Math.abs(x-33.6)<7.55 && Math.abs(z+10)<4.82) ||
            Math.abs(x-24-.38*z-4*Math.sin(.077*z))<2.74) continue;
        roots.push(x,groundHeight(x,z)-.072,z,grain);
      }
    }
  }
  sow(-43,1,88,27,103,32,6);
  sow(22,-16,24,24,32,32);
  sow(-68,-42,136,106,43,24,15);
  sow(-30,17,60,65,55,58,17);
  return new Uint8Array(new Float64Array(roots).buffer);
}

function wheatRows(uniforms) {
  const field = new Float64Array(new Uint8Array(scenery('wheat',seeds)).buffer);
  const roots = [];
  for (let i=0; i<field.length; i+=4) {
    const x = field[i], z = field[i+2];
    if (Math.hypot(Math.max(0,Math.abs(x+3)-uniforms.span.value),z+2)<5.95) continue;
    roots.push(x,field[i+1],z,field[i+3]);
  }
  const geometry = new THREE.InstancedBufferGeometry();
  geometry.instanceCount = roots.length/4;
  const vertices = [];
  for (const h of [0,.57,1]) vertices.push(-1,h,0,1,h,0);
  geometry.setAttribute('position',new THREE.Float32BufferAttribute(vertices,3));
  geometry.setAttribute('rootSeed',new THREE.InstancedBufferAttribute(new Float32Array(roots),4));
  geometry.setIndex([0,1,2,2,1,3,2,3,4,4,3,5]);
  const material = new THREE.ShaderMaterial({
    uniforms, side: THREE.DoubleSide,
    vertexShader: wind+fieldNoise+fieldDepth+fieldPerspective+`
      attribute vec4 rootSeed;
      varying vec3 spike;
      varying vec3 canopy;
      varying float light;
      void main(){
        vec2 plot=rootSeed.xz;
        float h=position.y, s=rootSeed.w;
        vec3 breeze=windAt(plot,seconds);
        float gusting=breeze.z;
        float foreground=smoothstep(12.,39.,plot.y);
        float drift=sin(.32*plot.x+.71*plot.y)+.64*sin(.91*plot.x-.36*plot.y);
        float edge=length(plot*vec2(1.12+.52*foreground,1.))+.83*drift;
        float density=1.-smoothstep(56.,83.,edge+4.4*s);
        float swale=bridleway(plot+vec2(.16*drift,0.));
        float shade=textureLod(groveShade,shadeUV(plot),0.).r;
        float height=1.42+.46*s+.17*drift+.29*foreground;
        height*=mix(.09,1.,density)*(1.-.94*swale)*(1.-.69*shade);
        float verge=smoothstep(23.,28.,plot.x)*(1.-smoothstep(40.,43.,plot.x));
        height*=1.-.37*verge*(1.-smoothstep(1.,5.2,abs(plot.y+4.)));
        float yard=length(vec2(max(0.,abs(plot.x+3.)-span),plot.y+2.));
        height*=.21+.79*smoothstep(5.97,9.24,yard+.45*s);
        float flutter=sin(s*36.1+seconds*6.4+plot.x*.94);
        float roll=sin(.78*plot.x+.54*plot.y+seconds*2.32+.51*drift);
        float sway=.196+.691*gusting+.057*roll+.036*flutter;
        float bend=h*(.29+.71*h)*sway;
        vec2 side=vec2(-breeze.y,breeze.x);
        vec2 lean=breeze.xy*bend+side*h*(.116*sin(s*43.)+.054*flutter*h);
        vec3 v=rootSeed.xyz+height*vec3(lean.x,h-.531*bend*bend,lean.y);
        vec2 right=vec2(modelViewMatrix[0].x,modelViewMatrix[2].x);
        right/=max(.001,length(right));
        float width=(.557+.257*fract(s*77.)+.167*foreground)*(.45+.55*density);
        width*=1.-.5*swale;
        vec2 axis=right+vec2(-right.y,right.x)*(.83*sin(s*79.)+.138*flutter*h);
        v.xz+=axis*position.x*width*(.91+.18*h);
        v.y+=position.x*h*min(.123,.118*height)*sin(s*47.+.4*flutter);
        spike=vec3(position.xy,s);
        float sun=shadow(plot)*sunbreak(plot,seconds)*(1.-.78*shade);
        vec2 earth=mat2(.8,.6,-.6,.8)*plot;
        float fold=textureLod(grainMap,(earth*.092+.5)/256.,0.).r;
        vec2 bent=plot+vec2(2.3,-1.8)*(fold-.5);
        float broad=textureLod(grainMap,(bent*.112+.5)/256.,0.).r;
        canopy=mix(vec3(.24,.092,.014),vec3(.74,.378,.067),broad)*sun*(.63+.34*broad+.73*gusting);
        canopy*=mix(vec3(.64,.91,.72),vec3(1.),smoothstep(.04,.42,fold+.2*s));
        canopy=haze(canopy,plot);
        light=(.55+.18*s+.51*gusting+.032*flutter+.071*roll)*sun;
        gl_Position=projectionMatrix*modelViewMatrix*(vec4(v,1.)+distanceShift(plot));
      }
    `,
    fragmentShader: `
      varying vec3 spike;
      varying vec3 canopy;
      varying float light;
      void main(){
        float h=spike.y, s=spike.z;
        float density=6.+floor(fract(s*31.94)*4.);
        float across=(spike.x*.5+.5)*density;
        float strand=floor(across);
        float k=fract((strand+9.32*s)*(strand*1.439+7.29*s));
        float u=fract(across)-.5+(.18-k*.36)*cos(h*3.9+s*7.);
        float x=abs(u);
        float head=(h-.553-.137*k-.049*s)*4.68;
        float part=step(0.,u);
        float rank=head*6.-x*2.61+part*.52;
        float scale=abs(fract(rank)-.5);
        float husk=sqrt(max(0.,4.*head*(1.-head)));
        float pixel=fwidth(across);
        float unresolved=smoothstep(.125,.72,pixel);
        float aa=min(.78,pixel);
        float width=.056+.091*aa+husk*(.133+.091*(1.-smoothstep(.17,.49,scale)));
        float whisker=abs(fract(rank-x*1.14)-.5);
        bool awn=rank>.18 && rank<5.83 && x<.372 && whisker<.049+.012*aa;
        float barb=abs(u-(k-.5)*.39*(head-.81));
        awn=awn || (head>.83 && head<1.17 && barb<.046*(1.17-head)*3.);
        float furrow=h-.34-.151*k;
        float leaf=abs(u-(k>.5 ? 1. : -1.)*furrow*(2.43-4.*furrow));
        bool flag=furrow>0. && furrow<.329 && leaf<.128*(1.-furrow*3.);
        float ribbon=h-.14-.12*(1.-k);
        float lower=abs(u+(k>.5 ? 1. : -1.)*ribbon*(2.72-4.32*ribbon));
        flag=flag || (ribbon>0. && ribbon<.31 && lower<.149*(1.-ribbon*3.2));
        if ((x>width || head>1.) && !awn && !flag) discard;
        vec3 straw=mix(vec3(.149,.055,.007),vec3(1.08,.543,.097),h);
        if (flag) straw*=vec3(.78,.904,.53);
        float grain=.31+.29*k+.163*part-.33*scale+.24*husk;
        float edge=smoothstep(.032,.167,-u)*smoothstep(.21,.68,head);
        vec3 seed=mix(vec3(.53,.191,.021),vec3(1.49,.746,.153),grain);
        float ripe=smoothstep(.793,.976,s+.17*k);
        seed*=mix(vec3(1.),vec3(1.09,.62,.36),ripe);
        if (awn && x>width) seed=vec3(1.58,.854,.221);
        vec3 rgb=mix(straw,seed,smoothstep(-.08,.09,head))*light;
        rgb+=vec3(.71,.422,.146)*edge*light*(1.-unresolved);
        rgb*=.39+.61*smoothstep(.09,.81,h);
        float glint=smoothstep(.35,.86,h)*(.71+.39*husk);
        vec3 mass=canopy*(.38+.74*h)+vec3(.21,.126,.041)*light*glint;
        float coverage=1.-smoothstep(-.08,.42,x-width);
        float resolve=mix(.93,.12,unresolved)*mix(.52,1.,coverage);
        gl_FragColor=vec4(mix(mass,rgb,resolve),1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  const mesh = new THREE.Mesh(geometry,material);
  mesh.frustumCulled = false;
  return mesh;
}

export function wheat(kit, span, grainMap = farmGrain(kit)) {
  const shade = farmShade(kit,groundHeight);
  const ridgePlane = new THREE.Vector3(), recession = new THREE.Vector4(0,0,0,0);
  const uniforms = {
    seconds: { value: 0 }, span: { value: span }, grainMap, groveShade: { value: shade.map },
    ridgePlane: { value: ridgePlane }, recession: { value: recession },
  };
  kit.prepareView?.(() => {
    const yaw = kit.root.rotation.y;
    const x = Math.sin(yaw), z = -Math.cos(yaw);
    const scale = kit.root.matrixWorld.getMaxScaleOnAxis();
    ridgePlane.set(x,z,-36-12*Math.abs(x));
    recession.set(-52*x,0,-52*z,1).multiplyScalar(kit.phase.folded ? .008*Math.min(1,scale/.78) : 0);
  });
  for (const [name,mesh] of [
    ['Prairie and wagon road',landscape(uniforms)],
    ['Winter wheat',wheatRows(uniforms)],
    ['Prairie shelterbelts',shelterbelts(uniforms,groundHeight,shade.cast)],
  ]) {
    mesh.name = name;
    mesh.userData.light = true;
    mesh.raycast = () => {};
    kit.root.add(mesh);
  }
  kit.tick(seconds => { uniforms.seconds.value = kit.phase.enabled ? seconds : 0; });
}
