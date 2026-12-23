import * as THREE from 'three';
import { assemble, craft, dice, disc, falling, foam, ink, loft, lumps, ringOf, seamOf, unlit } from './craft.js';
import { scenery } from './scenery.js';
import { flightPath, onGlass, visitor } from './frame-flight.js';
import { leapingPath } from './open-water.js';

const {PI,cos,sin,abs,min,max,pow,hypot,exp,atan2,floor}=Math,{smoothstep,clamp,lerp,degToRad,radToDeg}=THREE.MathUtils;
const arc=[[.55,-.62,-.42],[.56,-.2,-.02],[.57,.2,.3],[.6,.5,.5],[.64,.645,.6],[.67,.672,.62],[.695,.71,.61],[.72,.65,.55],[.735,.4,.42],[.74,.1,.2],[.75,-.25,-.1],[.75,-.65,-.45]];
const starboard=0,port=1,courses=[flightPath(arc,false),flightPath(arc.map(([side,...rest])=>[-.375-.5*side,...rest]),false)];
const spine=[-1,-.92,-.8,-.65,-.5,-.35,-.15,.05,.25,.45,.6,.75,.87,.95,1];
const girth=[[.028,.028,.022],[.04,.038,.024],[.052,.048,.032],[.066,.064,.05],[.088,.086,.078],[.118,.116,.112],[.148,.158,.15],[.165,.19,.176],[.166,.212,.188],[.152,.218,.184],[.132,.205,.166],[.104,.172,.138],[.07,.122,.102],[.04,.072,.064],[.006,.014,.012]];
const hull=new THREE.CubicInterpolant(spine,girth.flat(),3);
const lips=-17,firstPleat=-27,pleat=5.25;
const half=[90,72,54,38,24,10,-4,-12,lips,-22,...Array.from({length:13},(_,i)=>firstPleat-pleat*i)];
const seams=[...half,...half.slice(1,-1).reverse().map(angle=>180-angle)],rings=40;
const below=angle=>angle>90 ? angle-180 : -angle;
const isPleat=angle=>below(angle)>-firstPleat && Math.round((below(angle)+firstPleat)/pleat)%2===1;
const mould=lumps(4127),blotch=lumps(911),slate=ink('#24333f'),chalk=ink('#e2e8e5'),shadow=ink('#1a2229'),scar=ink('#8a9ba6'),shell=ink('#b9b6a0');
const swell=(x,middle,wide)=>exp(-(((x-middle)/wide)**2));

function skin(x,degrees,rise=1) {
  const [top,low,wide]=hull.evaluate(x),angle=degToRad(degrees),up=sin(angle),out=cos(angle),depth=below(degrees);
  const throat=smoothstep(x,-.16,.02)*(1-smoothstep(x,.9,.98)),mouth=smoothstep(x,.47,.56);
  const jaw=depth>-lips && depth<60 ? .08*mouth*sin(PI*(depth+lips)/(60+lips)) : 0;
  const carve=isPleat(degrees) ? 1-.085*throat : depth===-lips ? 1-.07*mouth : 1+.02*throat*Number(depth>-firstPleat);
  const crown=max(0,up)**5*(.024*swell(x,.5,.05)+.022*swell(x,-.2,.1)+(x<-.42 ? .007*(1+cos(44*x))*smoothstep(-x,.42,.5) : 0));
  return [x,(up>0 ? top : low)*up*carve*rise+crown,wide*out*carve*rise*(1+jaw-.24*smoothstep(x,.5,.92)*max(0,up))];
}

function pigment([x,y,z],depth,dark=1) {
  const mottle=.5+.5*blotch([5*x,9*y,9*z]),edge=36+48*smoothstep(-x,.12,.72)-13*smoothstep(x,.3,.8)+17*mould([4.4*x,2*y,3*z]);
  const white=smoothstep(depth,edge-6,edge+6),worn=smoothstep(mould([9*x+4,13*y,13*z]),.42,.8)*(1-white);
  return slate.map((v,k)=>lerp(lerp(v*(.72+.55*mottle),scar[k],.42*worn),chalk[k]*(.84+.2*mottle),white)*dark);
}

function trunk() {
  const shape=loft(Array.from({length:rings},(_,i)=>{
    const x=1-2*pow(1-i/(rings-1),1.25);
    return seams.map(angle=>skin(x,angle));
  }));
  return {shape,paint:(x,y,z,k)=>{
    const angle=seams[seamOf(k,seams.length)],throat=smoothstep(x,-.16,.02)*(1-smoothstep(x,.92,.99));
    if (angle!==90 && below(angle)===-lips && x>.5) return [...shadow.map(v=>.4*v),-.5];
    return [...pigment([x,y,z],below(angle),isPleat(angle) ? 1-.74*throat : 1),-.85];
  }};
}

const foil=[[0,0],[.1,.62],[.34,1],[.66,.7],[.9,.25],[1,0],[.9,-.25],[.66,-.7],[.34,-1],[.1,-.62]];
const blade=(rows,place)=>loft(rows.map(row=>foil.map(([along,thick])=>place(row,row.lead-row.chord*along,row.thick*thick))));
const table=(rows,at)=>{
  const k=max(1,rows.findIndex(([s])=>s>=at)),[from,to]=[rows[k-1],rows[k]],t=smoothstep(at,from[0],to[0]);
  return from.map((v,i)=>lerp(v,to[i],t));
};
const shoulder=[.4,-.09,.15];

function flipper(side) {
  const rows=Array.from({length:19},(_,i)=>{
    const s=i/18,[,lead,chord]=table([[0,.045,.1],[.28,.06,.135],[.6,.02,.1],[.86,-.06,.066],[1,-.13,.012]],s),knob=i%2 && i<18 ? .014*(1-.4*s) : 0;
    return {s,lead:lead+knob,chord:chord+knob,thick:.021*(1-s)**.7+.003};
  });
  const shape=blade(rows,({s},x,thick)=>[shoulder[0]+x,shoulder[1]-.07*s-.05*s*s+thick,side*(shoulder[2]-.03+.68*s)]);
  return {shape,spin:[shoulder[0],shoulder[1],side*shoulder[2],side],paint:(x,y,z,k)=>{
    const [,thick]=foil[seamOf(k,foil.length)],s=ringOf(k,foil.length)/18,patch=.5+.5*mould([6*x,5*s,7*side]);
    const dark=thick>=0 ? smoothstep(patch-.75*s,.02,.3) : .7*smoothstep(patch-1.6*s,.35,.6);
    return [...slate.map((v,i)=>lerp(chalk[i]*(.8+.2*patch),v,dark)),-.8];
  }};
}

function fluke(side) {
  const rows=Array.from({length:15},(_,i)=>{
    const s=i/14,[,lead,trail]=table([[0,-.9,-1.075],[.14,-.94,-1.14],[.5,-1.03,-1.17],[.84,-1.135,-1.2],[1,-1.215,-1.226]],s),nick=i%2 ? .009*(1-s) : 0;
    return {s,lead,chord:lead-trail-nick,thick:.02*(1-s)**.8+.003};
  });
  const shape=blade(rows,({s},x,thick)=>[x,.004+.03*s*s+thick,side*(.004+.37*s)]);
  return {shape,paint:(x,y,z,k)=>{
    const [along,thick]=foil[seamOf(k,foil.length)],s=ringOf(k,foil.length)/14,patch=.5+.5*blotch([7*x,3*side,9*s]);
    const white=thick<0 ? smoothstep(along,.12,.3)*(1-smoothstep(along,.72,.95))*smoothstep(patch+.3-.35*s,.3,.5) : 0;
    return [...slate.map((v,i)=>lerp(v*(.8+.4*patch),chalk[i],.9*white)),-.8];
  }};
}

function dorsal() {
  const rows=Array.from({length:6},(_,i)=>{ const s=i/5; return {s,lead:-.16-.15*s,chord:.2*(1-s)**1.2+.018,thick:.02*(1-s)+.003}; });
  return {shape:blade(rows,({s},x,thick)=>[x,.118+.115*s,thick]),paint:(x,y,z)=>[...pigment([x,y,z],-90),-.8]};
}

function features() {
  const random=dice(2287),bumps=[];
  const knob=(x,angle,r,color=[...slate.map(v=>1.5*v),-.8])=>bumps.push({shape:new THREE.SphereGeometry(r,5,3),at:skin(x,angle),scale:[1.15,.9,1],paint:()=>color});
  for (const x of [.6,.68,.76,.84,.91]) knob(x,90,.0155);
  for (const flank of [angle=>angle,angle=>180-angle]) {
    for (let i=0;i<6;i++) knob(.58+.068*i,flank(5),.0145);
    for (let i=0;i<4;i++) knob(.64+.074*i,flank(42),.0125);
    for (let i=0;i<4;i++) knob(.66+.076*i,flank(-25),.0125);
    for (let i=0;i<5;i++) knob(.9+.075*random(),flank(-34-44*random()),.007+.007*random(),[...shell,-.2]);
    const eye=skin(.5,flank(-9),1.005);
    bumps.push({shape:new THREE.SphereGeometry(.015,8,6),at:eye,paint:()=>[.012,.01,.01,-1]},
      {shape:new THREE.TorusGeometry(.0185,.005,4,10),at:eye,paint:()=>[...slate.map(v=>1.9*v),-.7]},
      {shape:new THREE.SphereGeometry(1,5,4),at:skin(.455,flank(84)),scale:[.026,.006,.007],color:'#07090b'});
  }
  return bumps;
}

const whale=()=>assemble([trunk(),flipper(1),flipper(-1),fluke(1),fluke(-1),dorsal(),...features()]);

const slant=new THREE.Matrix3().set(.8,.36,0,-.36,.8,-.48,-.48,-.36,.8);
function thread(at,push,width,phase,gap) {
  const links=4,sides=3,thick=i=>width*sin(PI*(i+.5)/(links+1)),out=j=>new THREE.Vector3(cos(2*PI*j/sides),0,sin(2*PI*j/sides)).applyMatrix3(slant).normalize();
  const shape=loft(Array.from({length:links+1},(_,i)=>Array.from({length:sides},(_,j)=>out(j).multiplyScalar(thick(i)).toArray())));
  shape.setAttribute('normal',new THREE.Float32BufferAttribute(Array.from({length:links+1},()=>Array.from({length:sides},(_,j)=>out(j).toArray())).flat(2),3));
  return {shape,grain:(x,y,z,k)=>thick(ringOf(k,sides)),at,fly:(x,y,z,k)=>[...push,phase+gap*ringOf(k,sides)]};
}
const drop=(grain,at,fly)=>({shape:new THREE.OctahedronGeometry(grain,0),grain,at,fly,color:foamy,glow:.8,cover:[.3,1]});

const foamy='#b9e6f2';
function water() {
  const random=dice(7013),parts=[];
  const edge=()=>{ const s=random(); return [.34-.16*s,-.14-.1*s,(random()<.5 ? 1 : -1)*(.18+.6*s)]; };
  for (let i=0;i<40;i++) {
    const [x,y,z]=i%5 ? skin(.92-1.75*pow(random(),1.3),360*random(),1.015) : edge();
    parts.push({...thread([x,y,z],[.12*(random()-.5),.7*y,.7*z],.003+.004*random(),random(),.007+.01*random()),color:foamy,glow:.5,cover:[.12,.6]});
  }
  for (let i=0;i<84;i++) {
    const [x,y,z]=i%4 ? skin(.95-1.85*random(),360*random(),1.015) : edge();
    parts.push(drop(.0045+.009*random()*random(),[x,y,z],[.3*(random()-.5),1.2*y,1.2*z,random()]));
  }
  return assemble(parts);
}

function crownSheet(random,reach,tall,density) {
  const around=46,rows=4,surge=lumps(Math.floor(9000*random())+1);
  const tips=Array.from({length:around},(_,j)=>{
    const a=2*PI*j/around,wild=.86+.42*surge([1.9*cos(a),0,1.9*sin(a)]);
    return {out:reach*wild*(.75+.5*random()),up:tall*wild*(j%2 ? .5+.35*random() : .75+.35*random()),bright:j%2 ? .42+.25*random() : .65+.35*random()};
  });
  const shape=loft(Array.from({length:rows+1},(_,i)=>tips.map((tip,j)=>{ const a=2*PI*j/around,r=.42+.05*i; return [r*cos(a),.03*i,r*sin(a)]; })));
  const share=k=>ringOf(k,around)/rows;
  return {shape,grain:.0005,color:foamy,glow:.55,
    fly:(x,y,z,k)=>{ const {out,up}=tips[seamOf(k,around)],s=share(k),r=hypot(x,z); return [out*s*x/r,up*s**.8,out*s*z/r,0]; },
    cover:(x,y,z,k)=>[0,density*tips[seamOf(k,around)].bright*(1-share(k))**1.25]};
}

function splash() {
  const random=dice(5501),lace=lumps(3307),torn=(x,z)=>.2+.8*smoothstep(lace([3.4*x,1,3.4*z]),-.25,.45);
  const parts=[
    {...foam([[.001,.75],[.2,.7],[.34,.85],[.44,1],[.52,.75],[.6,.5],[.68,.34],[.78,.18],[.9,0]],1,44,torn),color:foamy,glow:.62},
    crownSheet(random,.62,2.15,.62),crownSheet(random,.26,2.7,.5),
  ];
  for (let i=0;i<34;i++) {
    const a=2*PI*i/34+.25*random(),r=.36+.16*random(),out=.2+.55*random();
    parts.push({...thread([r*cos(a),-.03,r*sin(a)],[out*cos(a),1.4+.95*random(),out*sin(a)],.003+.0045*random(),-.14*random(),.012+.012*random()),color:foamy,glow:.7,cover:[0,.8]});
  }
  for (let i=0;i<104;i++) {
    const a=2*PI*random(),r=.2+.35*random(),out=.12+.75*random();
    parts.push(drop(.006+.014*random()*random(),[r*cos(a),-.02,r*sin(a)],[out*cos(a),1.25+1.35*random(),out*sin(a),-.2*random()]));
  }
  for (let i=0;i<10;i++) {
    const a=2.4*i,r=.44*Math.sqrt((i+.5)/10),grain=.16+.18*random();
    parts.push({shape:new THREE.SphereGeometry(grain,7,4),grain,at:[r*cos(a),-.05,r*sin(a)],color:foamy,glow:.13,cover:[-1.9,1],fly:[.4*cos(a),1+.9*random(),.4*sin(a),-.2*random()]});
  }
  return assemble(parts);
}

function shimmer() {
  return assemble([
    {shape:disc(6,26,(r,a)=>[r*sin(a),0,r*cos(a)]),color:'#22b9bd',glow:.36,cover:(x,y,z)=>[0,falling(hypot(x,z))]},
    {shape:disc(4,18,(r,a)=>[.62*r*sin(a),.02,.2*r*cos(a)]),color:'#000000',cover:(x,y,z)=>[1,.5*falling(hypot(x/.62,z/.2))]},
  ]);
}

export function whaleBreach(kit,light) {
  const period=23,flight=13,whole=15.6,scale=.18,crests=1.3,gap=.036,sun=new THREE.Vector3(0,1,0);
  const paint={sun:[0,1,0],key:[1,1,1],sky:[.26,.36,.52],ground:[.05,.24,.25],axis:new THREE.Vector3(.35,.94,0).normalize().toArray()};
  const spot=new THREE.Vector3(),inverse=new THREE.Matrix4(),size=new THREE.Vector3(),turned=new THREE.Quaternion(),upward=new THREE.Vector3(0,1,0),nose=new THREE.Vector3(),day=new THREE.Vector3();
  const night=[[1.1,.76,.44],[.24,.34,.5],[.05,.25,.26]],noon=[[1.92,1.74,1.45],[.5,.6,.74],[.15,.28,.32]],dusk=[2.2,1.06,.5];
  const height=u=>u+.88*sin(2*PI*u)/(2*PI),pace=part=>height(flown(part));
  const torso=[[-.9,0,0,.24],[0,0,0,.34],[.9,0,0,.24]],flippers=[[.3,0,-.7,.16],[.3,0,.7,.16]],flukes=[[-1.15,.1,-.28,.06],[-1.15,.1,.28,.06]];
  const bodies=[torso,flippers,flukes],flown=part=>min(1,part*whole/flight),tilt=new THREE.Euler(),attitude=new THREE.Quaternion(),about=new THREE.Quaternion(0,1,0,0);
  function pose(part,course) {
    const u=flown(part),tip=smoothstep(u,.24,.86);
    attitude.setFromEuler(tilt.set(degToRad(15-170*smoothstep(u,.04,.76)),degToRad(lerp(42,10,tip)),degToRad(74-78*tip),'YZX'));
    return course===port ? attitude.set(attitude.x,-attitude.y,-attitude.z,attitude.w).multiply(about) : attitude;
  }
  function portside() {
    const {closeup=0,swing=0}=kit.phase,degrees=radToDeg(swing),turned=degrees-360*floor(degrees/360);
    const landed=lerp(67,37,closeup),cleared=lerp(237,170,closeup),handover=22;
    return smoothstep(turned,landed-handover,landed+handover)*(1-smoothstep(turned,cleared-handover,cleared+handover));
  }
  const path=leapingPath(kit,courses,{span:whole,size:scale,gap,bodies,pace,pose,sink:.3,early:.1,preferred:()=>portside()>.5 ? port : starboard,low:[.04,.88]});
  const reach=max(...torso.map(([x,,,radius])=>abs(x)+radius))*scale+gap,[rising,landing]=[.14,.74].map(pace);
  const up=new THREE.Vector3(),down=new THREE.Vector3(),places=courses.map(()=>({x:0,z:0,radius:0,share:0}));
  kit.phase.leaping=glass=>{
    const aside=portside();
    courses.forEach((course,i)=>{
      onGlass(glass,course,rising,up);
      onGlass(glass,course,landing,down);
      Object.assign(places[i],{x:(up.x+down.x)/2,z:(up.z+down.z)/2,radius:reach*glass.across+hypot(up.x-down.x,up.z-down.z)/2,share:i===port ? aside : 1-aside});
    });
    return places;
  };
  let shed,crown,pool,stage=0;
  function build() {
    const body=craft('Breaching whale',scenery('whale/body',whale),paint);
    shed=craft('Water off the whale',scenery('whale/water',water),paint,{clear:true,uniforms:{...body.material.uniforms,spray:{value:new THREE.Vector4()},glow:{value:1}}});
    crown=craft('Whale splash',scenery('whale/splash',splash),paint,{clear:true});
    pool=craft('Whale light on the sea',scenery('whale/shimmer',shimmer),unlit,{clear:true});
    for (const part of [crown,pool]) part.matrixAutoUpdate=false;
    pool.renderOrder=-15;
    body.add(shed,crown,pool);
    return body;
  }
  function lit(position,{key,sky,ground}) {
    const {daylight:{value:bright},twilight:{value:low},sweepAngle:{value:sweep},lantern:{value:lamp}}=light;
    const across=atan2(position.z-lamp.z,position.x-lamp.x),caught=pow(max(0,cos(across-sweep)),60)*(1-bright);
    sun.subVectors(lamp,position).normalize().lerp(day.copy(light.sun.value),bright).normalize();
    const mixed=(k,i)=>lerp(night[k][i],k ? noon[k][i] : lerp(noon[0][i],dusk[i],.8*low),bright);
    key.value.set(...[0,1,2].map(i=>mixed(0,i)*(1+2.6*caught)));
    sky.value.set(...[0,1,2].map(i=>mixed(1,i)));
    ground.value.set(...[0,1,2].map(i=>mixed(2,i)));
  }
  function crossing(along,wet,level) {
    let air=.5*flight/whole;
    for (let i=0;i<14;i++) {
      const at=(air+wet)/2;
      if (along(at,spot).y>level) air=at;
      else wet=at;
    }
    return wet;
  }
  visitor(kit,build,{path,period,share:whole/period,start:1-1.2/period,size:scale,bodies,sun,pace,
    lamp:{at:[0,0,0],color:[.3,.95,.88],level:()=>1.1*stage*(1-light.daylight.value)},
    steer(node,{part,seconds}) {
      const u=flown(part),{uniforms}=node.material;
      node.quaternion.copy(pose(part,path.course));
      uniforms.turn.value=-1.15*(1-smoothstep(u,.18,.42))+.1*sin(1.1*seconds)+.3*smoothstep(u,.62,.84);
      uniforms.flex.value.set(-.1*sin(PI*u),.075*(1-.55*smoothstep(u,.2,.4)),1.7,-1.5*seconds);
      lit(node.position,uniforms);
    },
    attend(node,{part,seconds,along}) {
      const unit=node.scale.x,{y}=node.position,leaving=part<.5*flight/whole,moment=leaving ? crossing(along,0,-unit) : crossing(along,flight/whole,.14*unit),burst=(part-moment)*whole;
      inverse.copy(node.matrix).invert();
      nose.set(1,0,0).applyQuaternion(node.quaternion);
      const reach=unit*(abs(nose.y)+.16),under=clamp((reach-y)/(2*reach),0,1);
      stage=leaving ? smoothstep(y,-1.6*unit,.3*unit) : 1-smoothstep(burst,.6,2.4);
      shed.material.uniforms.spray.value.set(seconds/1.9,1,1.7,1);
      shed.material.uniforms.glow.value=(.45+.55*under)*lerp(1,1.4,light.daylight.value);
      const slide=abs(nose.y)>.2 ? clamp(-y/nose.y,-unit,unit) : 0;
      if (leaving) spot.copy(node.position).addScaledVector(nose,slide);
      else along(moment,spot);
      spot.y=crests;
      turned.setFromAxisAngle(upward,-atan2(nose.z,nose.x));
      crown.matrix.compose(spot,turned,leaving ? size.set(.68*unit,.75*unit,.68*unit) : size.set(1.9*unit,1.1*unit,1.05*unit)).premultiply(inverse);
      crown.material.uniforms.glow.value=lerp(1,1.7,light.daylight.value)*(leaving ? smoothstep(4*under*(1-under),0,.7) : smoothstep(burst,-.1,.35)*max(0,1-burst/3)**1.4);
      crown.material.uniforms.spray.value.set(burst/(leaving ? 2.9 : 2.4),1,leaving ? 2 : 2.6,0);
      const lift=max(0,y),wide=unit*(1.25+.01*lift)*(1.001-smoothstep(under,.6,1));
      spot.set(node.position.x,crests,node.position.z);
      pool.matrix.compose(spot,turned,size.setScalar(wide)).premultiply(inverse);
      pool.material.uniforms.glow.value=stage*lerp(1,.12,light.daylight.value)/(1+.015*lift);
      for (const name of ['key','sky','ground']) crown.material.uniforms[name].value.copy(node.material.uniforms[name].value);
      crown.material.uniforms.sun.value.copy(sun);
      for (const child of [crown,pool]) child.updateMatrixWorld(true);
    }});
}
