import * as THREE from 'three';
import { scenery } from './scenery.js';
import { farmGround, tractorPose } from './farm-ground.js';
import { shelterbelts } from './farm-horizon.js';
import { farmGrain, farmShade, fieldDepth, fieldLight, fieldNoise, fieldPerspective } from './farm-light.js';
import { prairieWind } from './farm-wind.js';

const med = '#define M mediump\nM float m(float x){return x;}\nM vec3 m3(vec3 x){return x;}\n';

const wind = prairieWind+fieldLight+`
  uniform float span,towerHeight;
  float bridleway(vec2 p) {
    if (any(bvec3(p.y<=7.,p.y>=102.,abs(p.x-17.6+.391*(p.y-8.))>9.8))) return 0.;
    float bend=17.6+6.8*cos((p.y-9.)*.094)-.391*(p.y-8.)+1.14*sin(.238*p.y), rut=abs(p.x-bend);
    return (.54*(1.-smoothstep(.09,.52,abs(rut-.93)))+.46*(1.-smoothstep(.69,1.84,rut)))*smoothstep(7.,14.,p.y)*(1.-smoothstep(73.,102.,p.y));
  }
  float shadow(vec2 p){
    vec2 d=p-vec2(-3.,-2.), sun=vec2(.878,.479);
    float lim=48.*towerHeight, soft=.085, pad=soft*lim;
    if (any(bvec4(d.y<-6.4,d.y>5.1+sun.y*lim+pad,d.x<-span-6.4,d.x>span+5.1+sun.x*lim+pad))
      || abs(d.y*sun.x-d.x*sun.y)>sun.y*span+max(6.4,5.1+pad)) return 1.;
    float along=clamp((d.y-.52*(d.x-clamp(d.x,-span,span)))*.78,0.,24.*towerHeight);
    vec2 q=d-vec2(clamp(10.4*floor((d.x-along*1.83+span)/10.4+.5)-span,-span,span),0.);
    float reach=clamp(dot(q,sun),0.,lim);
    return (1.-.62*(1.-smoothstep(3.7,5.1+soft*reach,length(q-sun*reach))))*(1.-.68*(1.-smoothstep(4.4,6.4,length(q))));
  }
`;

const terrain = med+`
  varying vec3 field, grade;
  float hash(vec2 p){vec3 q=fract(p.xyx*.1031);q+=dot(q,q.yzx+33.33);return fract((q.x+q.y)*q.z);}
  ${fieldNoise}
  ${farmGround}
  void main(){
    vec2 p=field.xz, dpx=dFdx(p), dpy=dFdy(p), fp=abs(dpx)+abs(dpy);
    const mat2 rot=mat2(.8,.6,-.6,.8);
    vec2 earth=rot*p;
    float dust=noise(earth*2.7), fold=noise(earth*.092);
    vec2 bent=p+vec2(2.3,-1.8)*(fold-.5);
    float broad=noise(bent*.112), dist=length(p);
    vec3 gust=windAt(p,seconds);
    float pitch=(dot(p,vec2(1.,.168))+.81*sin(.156*p.y)+.62*fold+.16*broad)*6.71, fpw=fwidth(pitch);
    float bnd=dot(bent,vec2(.031,.021))+.052*field.y+.27*fold, fb=fwidth(bnd);
    M float rows=fpw<3.1 ? m(sin(pitch))*(1.-smoothstep(.72,3.1,m(fpw))) : 0.;
    vec2 lean=rot*(gust.xy*gust.z), flow=earth-.62*lean, stream=vec2(.59*flow.x+.81*flow.y,-.81*flow.x+.59*flow.y);
    float streak=noise(stream*vec2(.46,1.79)+fold);
    M float md=dust, mf=fold, mb=broad, ms=streak, mbl=noise((earth-.33*lean)*vec2(7.23,2.43)), mst=noise((stream+.18*streak)*vec2(2.37,11.23)), mg=gust.z;
    M float fiber=.61*mbl+.39*mst, tip=smoothstep(.49,.87,fiber+.18*ms);
    M float sun=clamp(dot(normalize(m3(grade)),vec3(-.818,.404,-.41))+.56,.29,1.29);
    M vec3 crop=mix(vec3(.266,.102,.018),vec3(.813,.404,.071),.69*mb+.31*mf)*(.22+.19*mf+.26*ms+.073*rows+.28*fiber+mg*(.33+.42*ms))
      +vec3(.425,.262,.084)*(tip*max(0.,.18+.79*mg+.21*rows));
    M float sw=bridleway(p+vec2(.23*(dust-.5)+.42*(streak-.5),0.));
    if (sw>0.) crop=mix(crop,vec3(.169,.083,.032)*(.62+mst+.41*md)+vec3(.189,.11,.027)*tip,sw);
    if (dist>38.) {
      M float ds=smoothstep(38.,130.,m(dist)), bank=abs(fract(bnd)-.5), verge=1.-smoothstep(.016,.094,bank);
      crop=mix(crop,crop*vec3(.43,.78,.68),ds*smoothstep(.39,.64,m(textureGrad(grainMap,(earth*.031+.5)/256.,rot*dpx*(.031/256.),rot*dpy*(.031/256.)).r)+.24*verge));
      crop=mix(crop*(1.-.38*verge*ds),vec3(.109,.122,.039)*(.52+ms+fiber),(1.-smoothstep(.009,.045+m(fb),bank+.014*mbl))*ds);
    }
    crop*=.93+.16*m(sin(.043*p.y+.082*p.x+.71*broad));
    M vec3 rgb=crop;
    float axis=p.x-24.-.38*p.y-4.*sin(p.y*.077);
    if (any(bvec2(abs(axis)<3.63,abs(p.y)<16.))) {
      float road=min(abs(axis),length(vec2(max(max(-3.-p.x,p.x-24.),0.),p.y-1.4)));
      vec2 local=tractorSpace(p);
      float outside=min(min(length(vec2(max(0.,abs(p.x+3.)-span),p.y+2.))-5.65,length(max(abs(p-vec2(33.6,-10.))-vec2(6.94,4.),vec2(0.)))-.53),
        min(road-2.48,length(max(abs(local-vec2(1.,.1))-vec2(2.39,1.12),vec2(0.)))-.51));
      if (outside<1.14) {
        M float rut=1.-smoothstep(.101,.463,abs(road-1.29)+dust*.124), gravel=hash(floor(p*11.));
        float lod=log2(max(.001,max(fp.x,fp.y)*7.23)), clods=textureLod(grainMap,(p*7.23+.5)/256.,lod).r;
        M float mc=clods, sand=textureLod(grainMap,(vec2(axis*5.7,p.y*.743)+.5)/256.,lod-.5).r, track=tread(local,clods);
        M float compact=1.-smoothstep(.052,.195,m(abs(fract((p.y-.64*abs(road-1.29))*3.+dust*.41)-.5)));
        M vec3 soil=mix(vec3(.197,.078,.031),vec3(.58,.312,.124),.37*mb+.39*md+.24*sand)*(.48+.39*mc+.27*gravel+.29*md)*(1.-max(track,rut*(.32+.174*compact+.17*sand)))
          +vec3(.281,.202,.126)*smoothstep(.67,.91,.71*gravel+.29*mc)*(1.-track)+vec3(.27,.204,.115)*rut*smoothstep(.61,.79,mb*.6+md*.4);
        rgb=mix(soil,crop,smoothstep(-.55,.65,m(outside+streak-.45)));
      }
    }
    if (all(bvec3(p.x>19.,p.x<50.,abs(p.y)<20.))) rgb*=m(contact(p));
    rgb*=m(shadow(p)*sunbreak(p,seconds))*sun;
    if (max(abs(p.x),abs(p.y))>=38.5) rgb*=mix(vec3(1.),vec3(.119,.19,.318),m(textureLod(groveShade,shadeUV(p+.26*gust.xy*gust.z),0.).r)*(1.16-.27*fiber));
    if (dist>51.) rgb=m3(haze(rgb,p));
    gl_FragColor=vec4(rgb,1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

function elevation(x,z) {
  const d = Math.hypot(x,z);
  const bank = THREE.MathUtils.smoothstep(z,12,45)*(1-THREE.MathUtils.smoothstep(d,57,106));
  const rise = 1.86+1.32*Math.sin(.094*x+.107*z)+.97*Math.cos(.144*z-.051*x);
  return bank*rise+THREE.MathUtils.smoothstep(d,45,132)*(5.4+3.8*Math.sin(x*.047+z*.024)+2.13*Math.cos(.082*z-.025*x)+1.6*Math.sin(.13*x+.086*z));
}

function terrainGeometry() {
  const g = new THREE.PlaneGeometry(480,480,40,40).rotateX(-Math.PI/2), v = g.attributes.position;
  for (let i=0; i<v.count; i++) v.setY(i,elevation(v.getX(i),v.getZ(i)));
  g.computeVertexNormals();
  return g;
}

function landscape(uniforms) {
  return new THREE.Mesh(scenery('prairie',terrainGeometry),new THREE.ShaderMaterial({
    uniforms,
    vertexShader: fieldPerspective+`varying vec3 field, grade; void main(){ field=position; grade=normal; gl_Position=projectionMatrix*modelViewMatrix*(vec4(position,1.)+distanceShift(position.xz)); }`,
    fragmentShader: wind+fieldDepth+terrain,
  }));
}

function groundHeight(x,z) {
  const l = Math.floor(x/12)*12, b = Math.floor(z/12)*12, u = (x-l)/12, v = (z-b)/12;
  const c = elevation(l+12,b), a = elevation(l,b+12);
  return u+v<=1 ? (1-u-v)*elevation(l,b)+u*c+v*a : (u+v-1)*elevation(l+12,b+12)+(1-v)*c+(1-u)*a;
}

function seeds() {
  let seed = 3751;
  const random = () => (seed = Math.imul(seed,1664525)+1013904223 >>> 0)/4294967296, roots = [];
  const c = Math.cos(tractorPose.yaw), s = Math.sin(tractorPose.yaw);
  function turnout(x,z) {
    const dx = x-tractorPose.x, dz = z-tractorPose.z;
    return Math.abs(c*dx-s*dz-1)<3.25 && Math.abs(s*dx+c*dz)<1.98;
  }
  function sow(left,back,width,depth,cols,rows,margin=0) {
    for (let j=0; j<rows; j++) {
      const stagger = random();
      for (let i=0; i<cols; i++) {
        const x = left+(i+stagger+.89*(random()-.5))*width/cols, z = back+(j+random())*depth/rows, grain = random();
        const meadow = Math.sin(.31*x+.72*z)+.43*Math.sin(.83*x-.47*z);
        if (margin && z>back+depth-margin*grain+meadow+2.2*Math.sin(.21*x)) continue;
        if (back===-16 && z< -8-7*grain+meadow) continue;
        if (x>25 && x<41 && z< -2.13+.91*meadow && z> -8 && grain>.09) continue;
        if (turnout(x,z) || Math.hypot(Math.max(-3-x,x-24,0),z-1.4)<2.74 ||
            (Math.abs(x-33.6)<7.55 && Math.abs(z+10)<4.82) || Math.abs(x-24-.38*z-4*Math.sin(.077*z))<2.74) continue;
        roots.push([x,groundHeight(x,z)-.072,z,grain]);
      }
    }
  }
  sow(-43,1,88,27,103,32,6);
  sow(22,-16,24,24,32,32);
  sow(-68,-42,136,106,43,24,15);
  sow(-30,17,60,65,55,58,17);
  roots.sort((a,b) => Math.abs(b[2])-Math.abs(a[2]));
  return new Uint8Array(new Float64Array(roots.flat()).buffer);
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
      varying vec2 spike;
      flat varying float s;
      flat varying vec3 canopy;
      flat varying float light;
      void main(){
        vec2 plot=rootSeed.xz;
        float h=position.y;
        vec4 shift=distanceShift(plot);
        vec4 center=projectionMatrix*(modelViewMatrix*(vec4(rootSeed.xyz+vec3(0.,1.2,0.),1.)+shift));
        vec4 clipPlane=projectionMatrix[2];
        float radius=4.9*length(modelViewMatrix[0].xyz);
        vec2 pad=abs(vec2(projectionMatrix[0].x,projectionMatrix[1].y))+abs(clipPlane.xy)+abs(clipPlane.w);
        if (any(greaterThan(abs(center.xy)-radius*pad,vec2(center.w))) || center.w+center.z < -radius*abs(clipPlane.w+clipPlane.z)) {
          gl_Position=vec4(2.,2.,2.,1.);
          return;
        }
        s=rootSeed.w;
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
        float densityAcross=6.+floor(fract(s*31.94)*4.);
        spike=vec2((position.x*.5+.5)*densityAcross,h);
        float sun=shadow(plot)*sunbreak(plot,seconds)*(1.-.78*shade);
        vec2 earth=mat2(.8,.6,-.6,.8)*plot;
        float fold=textureLod(grainMap,(earth*.092+.5)/256.,0.).r;
        vec2 bent=plot+vec2(2.3,-1.8)*(fold-.5);
        float broad=textureLod(grainMap,(bent*.112+.5)/256.,0.).r;
        canopy=mix(vec3(.24,.092,.014),vec3(.74,.378,.067),broad)*sun*(.63+.34*broad+.73*gusting);
        canopy*=mix(vec3(.64,.91,.72),vec3(1.),smoothstep(.04,.42,fold+.2*s));
        canopy=haze(canopy,plot);
        light=(.55+.18*s+.51*gusting+.032*flutter+.071*roll)*sun;
        gl_Position=projectionMatrix*modelViewMatrix*(vec4(v,1.)+shift);
      }
    `,
    fragmentShader: med+`
      varying vec2 spike;
      flat varying float s, light;
      flat varying vec3 canopy;
      void main(){
        float h=spike.y, across=spike.x, pixel=fwidth(across), strand=floor(across);
        float k=fract((strand+9.32*s)*(strand*1.439+7.29*s)), head=(h-.553-.137*k-.049*s)*4.68;
        if (head>=1.17) discard;
        float u=fract(across)-.5+(.18-k*.36)*cos(h*3.9+s*7.), x=abs(u);
        if (x>(h>.82?.372:.441)) discard;
        float aa=min(.78,pixel), width=.056+.091*aa, husk=0., scale=0., part=0.;
        bool awn=false, flag=false;
        if (h>=.535) {
          part=step(0.,u);
          float rank=head*6.-x*2.61+part*.52;
          scale=abs(fract(rank)-.5);
          if (head>0. && head<1.) { husk=sqrt(4.*head*(1.-head)); width+=husk*(.133+.091*(1.-smoothstep(.17,.49,scale))); }
          if (x>width || head>1.) awn=all(bvec4(rank>.18,rank<5.83,x<.372,abs(fract(rank-x*1.14)-.5)<.049+.012*aa))
            || (head>.83 && abs(u-(k-.5)*.39*(head-.81))<.046*(1.17-head)*3.);
        }
        bool miss=x>width || head>1.;
        if (h>.14 && h<=.82 && (head<.09 || (miss && !awn))) {
          float sgn=k>.5 ? 1. : -1., r=h-.14-.12*(1.-k), f=h-.34-.151*k;
          if (h<.57) flag=all(bvec3(r>0.,r<.31,abs(u+sgn*r*(2.72-4.32*r))<.149*(1.-r*3.2)));
          if (!flag && h>.34) flag=all(bvec3(f>0.,f<.329,abs(u-sgn*f*(2.43-4.*f))<.128*(1.-f*3.)));
        }
        if (miss && !awn && !flag) discard;
        M float mh=h, mb=light, mhusk=husk, unresolved=smoothstep(.125,.72,m(pixel)), blend=h<.535 ? 0. : smoothstep(-.08,.09,m(head));
        M vec3 rgb=vec3(0.);
        if (blend<1.) { rgb=mix(vec3(.149,.055,.007),vec3(1.08,.543,.097),mh); if (flag) rgb*=vec3(.78,.904,.53); }
        if (blend>0.) {
          M vec3 seed=awn && x>width ? vec3(1.58,.854,.221) :
            mix(vec3(.53,.191,.021),vec3(1.49,.746,.153),.31+.29*m(k)+.163*m(part)-.33*m(scale)+.24*mhusk)*mix(vec3(1.),vec3(1.09,.62,.36),smoothstep(.793,.976,m(s)+.17*m(k)));
          rgb=blend<1. ? mix(rgb,seed,blend) : seed;
          if (unresolved<1.) rgb+=vec3(.71,.422,.146)*(smoothstep(.032,.167,m(-u))*smoothstep(.21,.68,m(head))*(1.-unresolved));
        }
        rgb*=(.39+.61*smoothstep(.09,.81,mh))*mb;
        M vec3 mass=m3(canopy)*(.38+.74*mh)+vec3(.21,.126,.041)*(mb*smoothstep(.35,.86,mh)*(.71+.39*mhusk));
        gl_FragColor=vec4(mix(mass,rgb,mix(.93,.12,unresolved)*mix(.52,1.,1.-smoothstep(-.08,.42,m(x-width)))),1.);
        #include <tonemapping_fragment>
        #include <colorspace_fragment>
      }
    `,
  });
  const mesh = new THREE.Mesh(geometry,material);
  mesh.renderOrder = 1;
  mesh.frustumCulled = false;
  return mesh;
}

export function wheat(kit, span, grainMap = farmGrain(kit)) {
  const shade = farmShade(kit,groundHeight);
  const ridgePlane = new THREE.Vector3(), recession = new THREE.Vector4(0,0,0,0);
  const uniforms = {
    towerHeight:kit.phase.towerHeight??{value:1}, seconds: { value: 0 }, span: { value: span }, grainMap, groveShade: { value: shade.map },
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
