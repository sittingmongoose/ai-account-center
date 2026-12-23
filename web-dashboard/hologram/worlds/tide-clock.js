import { ampler } from '../steady-turn.js';
import { capeShadow } from './cape-shadow.js';
const metal=`
  attribute vec4 fitting;
  uniform float height;
  uniform mat4 clockFrame;
  varying vec3 viewDir, face;
  varying vec3 surface,point;
  void main() {
    vec3 p=position;
    p.y=1.32+(p.y-1.32)*smoothstep(.0,1.34,height);
    p=mix(p,(clockFrame*vec4(p,1.)).xyz,fitting.x);
    vec4 v=modelViewMatrix*vec4(p,1.);
    viewDir=-v.xyz;
    face=normalMatrix*mix(normal,mat3(clockFrame)*normal,fitting.x);
    surface=fitting.yzw;
    point=p;
    gl_Position=projectionMatrix*v;
  }
`;

const finish=`
  ${capeShadow}
  uniform float daylight,seconds;
  varying vec3 viewDir,face;
  varying vec3 surface,point;
  void main() {
    vec3 n=normalize(face);
    vec3 ray=reflect(-normalize(viewDir),n);
    float up=dot(n,vec3(-.23,.72,.635));
    float shine=max(0.,dot(ray,normalize(vec3(-.34,.61,.70))));
    float highlight=pow(shine,34.)*1.4+pow(max(0.,1.-abs(ray.y-.55)),22.)*.23;
    float brass=clamp(surface.x,0.,1.);
    float dial=surface.y;
    float across=surface.z-2.;
    float hour=abs(fract(dial+.5)-.5);
    float trim=smoothstep(.84,1.07,across);
    float scale=abs(fract(dial*5.+.5)-.5);
    float tick=(1.-smoothstep(.065,.13+fwidth(dial)*3.8,scale))*trim;
    float full=1.-smoothstep(.016,.038+fwidth(dial),abs(fract(dial+.5)-.5));
    vec3 warm=vec3(.81,.364,.085);
    vec3 bronze=mix(vec3(.018,.083,.104),warm,brass*brass);
    vec3 tint=bronze*(.21+.44*max(.0,up)+.33*daylight);
    tint+=highlight*mix(vec3(.068,.16,.19),vec3(1.21,.87,.37),brass);
    tint+=vec3(.046,.148,.19)*(.5+.5*ray.y)*(.71-.56*brass);
    tint+=vec3(1.,.53,.16)*(max(0.,surface.x-1.)+tick*(.27+.74*full))*(1.-.56*daylight);
    float highlightClock=fract(seconds/12.);
    float shimmer=abs(fract(dial/24.-highlightClock+.5)-.5);
    tint+=vec3(.19,.57,.81)*trim*max(0.,1.-shimmer*13.)*(.22+tick);
    float soft=max(fwidth(hour),.004);
    if(surface.z>.25) {
      float band=abs(across);
      float outside=smoothstep(.68,1.03,band);
      float inset=1.-smoothstep(.176,.21+soft,hour);
      float slash=abs(hour-.36);
      float marks=(1.-smoothstep(.009,.026+soft,slash))*(1.-smoothstep(.03,.54,band));
      tint*=mix(.48+.28*hour,1.,outside);
      tint+=warm*(.62*marks+1.07*tick+.078*inset);
      tint+=vec3(.19,.28,.47)*highlight*(.25+.8*inset);
      tint+=warm*.48*exp(-17.*abs(band-.854))*(.36+inset);
    }
    gl_FragColor=vec4(tint*(1.-vec3(.48,.41,.28)*towerShadow(point)),1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

function frame(T) {
  const points=[],parts=[],indices=[];
  const tau=Math.PI*2;
  function lathe(segments,profile,place,dial=false) {
    const start=points.length/3;
    for (const [r,y,h,value] of profile) {
      const row=points.length/3;
      for(let i=0;i<=segments;i++) {
        const a=tau*i/segments;
        const [x,z]=place(r,Math.sin(a),-Math.cos(a));
        points.push(x,y,z);
        parts.push(h,value,24*i/segments,dial ? 2+r : 0);
        if(row===start||!i) continue;
        const j=row+i,k=j-segments-1;
        indices.push(j-1,k-1,j,k-1,k,j);
      }
    }
  }
  const plate=(r,x,z)=>{
    const f=r/Math.hypot(10.4*x,26*z);
    return [x*(26+f*10.4),12.8+z*(10.4+f*26)];
  };
  lathe(144,[
    [-1.19,1.32,1,.86],[-1.06,1.32,1,.64],[-1.02,1.318,1,.06],
    [1.03,1.318,1,.02],[1.07,1.32,1,.75],[1.19,1.32,1,.81],[1.27,1.21,1,1.16],
    [1.27,1.09,1,1.07],[1.13,1.06,1,.16],[1.12,.48,1,.04],
    [1.23,.42,1,.86],[1.22,.32,1,.72],[-1.15,.32,1,.45],
    [-1.18,.43,1,.97],[-1.12,.58,1,.02],[-1.12,1.16,1,.29],[-1.19,1.32,1,.9]
  ],plate,true);
  function pier(x,z,r) {
    lathe(10,[
      [r*1.44,.28,0,.02],[r*1.44,1.49,0,.34],[r*1.3,1.67,0,.94],[r,1.68,0,.27],
      [r,1.3,.27,.05],[r*1.06,1.35,.27,1.32],[r*1.04,1.58,.27,.96],
      [r*.69,1.69,.27,.41],[r*.69,1.05,.78,.97],[r*.78,1.05,.78,1.37],
      [r*.78,1.28,.78,.65],[r*.73,.08,1,.04],[r*1.44,.31,1,.83]
    ],(radius,c,s)=>[x+radius*c,z+radius*s]);
  }
  function arcade(a) {
    const b=a+tau/8;
    const x=26*Math.sin(a),z=-10.4*Math.cos(a);
    const dx=26*Math.sin(b)-x,dz=-10.4*Math.cos(b)-z;
    const length=Math.hypot(dx,dz);
    const course=[[0,.27,.49],[.08,.42,.41],[.22,.53,.31],[.41,.59,.28],
      [.5,.65,.43],[.59,.59,.28],[.78,.53,.31],[.92,.42,.41],[1,.27,.49]];
    for(const [u,h,r] of course) {
      const row=points.length/3;
      for(let k=0;k<6;k++) {
        const w=Math.cos(k*tau/6)*r/length;
        points.push(x+dx*u-dz*w,1.14+r*Math.sin(k*tau/6),12.8+z+dz*u+dx*w);
        parts.push(h,k%3===0?.96:k%3===1?.18:.53,-1,0);
        if(u) {
          const f=row+k,g=row+(k+1)%6;
          indices.push(f-6,f,g,g,g-6,f-6);
        }
      }
    }
  }
  for(let j=0;j<8;j++) {
    const a=tau*(j+.5)/8;
    pier(26*Math.sin(a),12.8-10.4*Math.cos(a),.82);
    arcade(a);
  }
  pier(0,12.8,1.09);
  for (let i=0;i<8;i++) {
    const a=tau*(i+.5)/8;
    const x=26*Math.sin(a),z=-10.4*Math.cos(a);
    const length=Math.hypot(x,z);
    const arc=[[.05,.19,.84],[.14,.17,.93],[.3,.1,.971],[.71,.14,.971],[.89,.17,.93],[.98,.21,.84]];
    for(let j=0;j<arc.length;j++) {
      const [along,w,h]=arc[j];
      const row=points.length/3;
      for(let k=0;k<6;k++) {
        const dx=w*Math.sin(k*tau/6);
        points.push(x*along+z*dx/length,.03+.22*Math.cos(k*tau/6),12.8+z*along-x*dx/length);
        parts.push(h,k===1||k===4?.23:.84,-1,0);
        if(j>0) {
          const f=row+k,g=row+(k+1)%6;
          indices.push(f-6,f,g,g,g-6,f-6);
        }
      }
    }
  }
  const shape=new T.BufferGeometry();
  shape.setAttribute('position',new T.Float32BufferAttribute(points,3));
  shape.setAttribute('fitting',new T.Float32BufferAttribute(parts,4));
  shape.setIndex(indices);
  shape.computeVertexNormals();
  return shape;
}

export function tideClock(T,kit,light,mirror,field,sort) {
  const root=new T.Group();
  root.name='Marine chronometer';
  const height=light.lift;
  const base=new T.Mesh(frame(T),new T.ShaderMaterial({
    uniforms:{height,castAxis:light.castAxis,castShape:light.castShape,castShift:light.castShift,clockFrame:light.clockFrame,daylight:light.daylight,seconds:light.seconds},side:T.DoubleSide,
    vertexShader:metal,fragmentShader:finish,
  }));
  base.name='Tidal lift';
  base.userData.light=true;
  base.frustumCulled=false;
  base.raycast=()=>{};
  base.layers.enable(mirror);
  base.visible=false;
  kit.root.add(base,root);
  let t=1;
  const local=new T.Vector3(),axis=new T.Vector3(),restore=root.quaternion.clone();
  const radius=(s,c)=>6.1+Math.hypot(32*s,13.8*c);
  const readoutRadius=(s,c)=>radius(s,c)+16.9*T.MathUtils.smoothstep(-c,.05,.85);
  function stand(yaw,slope) {
    const forward=radius(Math.sin(yaw),Math.cos(yaw));
    const base=Math.max(16.2,5+forward*slope);
    return base+(76.9-base)*T.MathUtils.smootherstep(.5-.5*Math.cos(yaw),.12,.55);
  }
  function pitch(y,z) {
    const sight=Math.atan2(z,y);
    return Math.min(1.12,.91*sight-.46*Math.min(sight,.61)*T.MathUtils.smoothstep(y,180,298));
  }
  kit.phase.clockScale=(c,size,yaw)=>{
    const y=c.seat?.y??c.eyeY??260,z=c.seat?.z??c.eyeZ??350;
    const width=(c.widthMm??110.93)*.45;
    const height=(c.heightMm??157.72)*((c.hinge??.5)-(size.top||0)/size.height)-5;
    const angle=(c.angle-90)*Math.PI/180;
    const sin=Math.sin(angle),cos=Math.cos(angle);
    const lean=pitch(y,z),s=Math.sin(lean),k=Math.cos(lean);
    const top=stand(yaw,s);
    const lateral=width+115;
    const spread=(a,b)=>35.6*Math.hypot(1,lateral*(k*b-s*a))+lateral*(top*a+26*b+10*Math.abs(a*k+b*s));
    const near=Math.max(150,y-30),far=z+30;
    const reach=near*sin+Math.max(120,z-30)*cos;
    const floor=spread(1/near,0);
    const wall=spread(sin/reach,cos/reach);
    const side=width/Math.min(floor,wall);
    const up=far+height*sin,back=near-height*cos;
    const plate=up*top-back*26+10*Math.abs(up*k-back*s)+35.6*Math.abs(up*s+back*k);
    const summit=up*70+back*3;
    const extent=(c.heightMm??157.72)*((size.bottom??size.height)/size.height-(c.hinge??.5))-2;
    const rim=readoutRadius(Math.sin(yaw),Math.cos(yaw));
    const bound=26+rim*k+4-(top-rim*s-2)*Math.max(0,z-30-extent)/(y+30);
    return Math.min(side,Math.max(8,extent)/Math.max(1,bound),Math.max(8,height)*(near*sin+far*cos)/ampler(summit,plate));
  };
  kit.animate(value=>{t=value;});
  kit.prepareView(eye=>{
    const phase=kit.phase;
    const yaw=kit.axis?.rotation.y||0;
    const c=phase.config;
    const pressure=phase.folded&&c?.tabletop ? (1.-T.MathUtils.smootherstep(phase.closeup||0,0,.96))*T.MathUtils.smootherstep(t,.035,.82) : 0;
    const seat=c?.seat;
    const angle=pitch(seat?.y??c?.eyeY??260,seat?.z??c?.eyeZ??350);
    const tilt=pressure*angle;
    const amount=height.value=pressure*stand(yaw,Math.sin(angle));
    root.quaternion.setFromAxisAngle(axis.set(Math.cos(yaw),0,Math.sin(yaw)),tilt);
    root.position.set(0,0,-12.8).applyQuaternion(root.quaternion);
    root.position.y+=amount;
    root.position.z+=12.8;
    root.updateMatrix();
    light.clockFrame.value.copy(root.matrix);
    base.visible=amount>.005;
    field.position.copy(root.position);
    field.quaternion.copy(root.quaternion);
    local.copy(eye).sub(root.position).applyQuaternion(restore.copy(root.quaternion).invert());
    sort(local);
  });
  const ray=new T.Vector3();
  function upright(point,up) {
    if(kit.phase.folded&&kit.phase.config?.tabletop) {
      const yaw=kit.axis?.rotation.y||0;
      up.set(Math.cos(yaw),0,Math.sin(yaw)).cross(ray.subVectors(point,local));
    }
    return up;
  }
  function period(point,up,h) {
    if(!kit.phase.folded||!kit.phase.config?.tabletop) return;
    const long=Math.abs(point.x)>.01;
    const yaw=kit.axis?.rotation.y||0;
    const s=Math.sin(yaw);
    if(long) point.x=Math.sign(point.x)*33.3;
    else if(point.z>12.8) point.z=27.76+4.3*s*s;
    else {
      const c=kit.phase.config, seat=c.seat;
      const distance=Math.hypot(seat?.y??c.eyeY??260,seat?.z??c.eyeZ??350);
      const near=1-T.MathUtils.smoothstep(distance,192,342);
      point.x=(2.27+4.6*near)*s;
      point.z=8.21+(.34+1.88*near)*s*s;
    }
    point.y=4.16;
    upright(point,up);
    return long ? 1.27 : 2.42/h;
  }
  function readout(point,up) {
    const yaw=kit.axis?.rotation.y||0;
    const s=Math.sin(yaw),c=Math.cos(yaw);
    const r=readoutRadius(s,c);
    const active=kit.phase.folded&&kit.phase.config?.tabletop;
    if(active) point.set(-s*r,1.06,12.8+c*r);
    else point.set(0,1.06,30.9);
    upright(point,up.set(0,1,0));
  }
  return {...kit,root,readout,period,prepareView:fn=>kit.prepareView(()=>fn(local))};
}
