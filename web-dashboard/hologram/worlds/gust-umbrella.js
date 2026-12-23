import * as THREE from 'three';
import { assemble, craft, ink, loft, panels } from './craft.js';
import { scenery } from './scenery.js';
import { rackTurn } from '../choreography.js';
import { sceneRoute, sincePicture, timedPath, visitor } from './frame-flight.js';

const {PI,atan2,cos,hypot,min,sin}=Math;
const {degToRad,smoothstep,lerp}=THREE.MathUtils;
const ribs=18,columns=2*ribs,sheet=.014,runner=-.43,grip=-1.62,gather=.52;
const rise=.36;
const wide=timedPath([
  [-3.47,18.86,-85.74,-1.15],[-3.89,11.28,-78.75,-1.15],[-2.8,3.95,-71.29,-1.15],[2.13,-3.34,-59.96,-1.15],[8.13,.57,-46.49,-1.25],[11.44,5.73,-36.05,-1.5],
  [10.93,8,-30.71,-1.7],[10.21,9.67,-27.91,-1.75],[8.31,10.72,-26.49,-1.7],[5.56,11.9,-25.8,-1.5],[1.1,14.7,-25,-1.05],[-5.76,19.3,-21.1,-.42],
  [-10.21,24.61,-18.73,.14],[-11.37,26.39,-19.09,.28],[-11.37,26.11,-19.77,.28],[-11.37,25.86,-20.16,.28],[-11.36,26.24,-19.87,.28],[-11.35,26.86,-18.88,.28],
  [-10.24,23.79,-18.65,.12],[-2.67,13.59,-25.65,-.5],[6.07,1.69,-44.52,-1.05],[2.56,-3.22,-58.82,-1.15],[-2.75,4.49,-72.35,-1.15],[-3.45,18.44,-86.59,-1.15]]);
const close=timedPath([
  [21.7,35.21,-38.81,-1.2],[18.64,29.33,-35.8,-1.2],[15.53,23.25,-33.77,-1.2],[11.61,18.2,-32.91,-1.2],[4.74,16.21,-32.78,-1.3],[-5.26,17.59,-30.52,-1.5],
  [-14.07,19.83,-27.77,-1.7],[-19.3,22.75,-26.32,-1.75],[-21.8,24.41,-24.83,-1.75],[-22.74,24.98,-23.53,-1.75],[-23.47,26.25,-22.9,-1.6],[-23.51,30.8,-22.19,-1],
  [-24.23,34.07,-20.79,-.35],[-24.67,33.58,-20.28,.15],[-24.6,33.21,-20.43,.28],[-24.65,33.09,-20.38,.3],[-24.6,33.21,-20.43,.28],[-24.27,33.58,-19.87,.1],
  [-21.7,30.67,-20.76,-.3],[-14.32,22.31,-25.21,-.8],[-2.81,17.62,-31.33,-1.1],[8.06,17.42,-35.35,-1.2],[16.52,26.06,-36.27,-1.2],[21.2,35.21,-39.33,-1.2]]);
const around=timedPath([
  [0,-6,4],[4,-4,1],[8,-1,0],[6,0,3],[4,0,2],[1,0,0],[0,0,-3],[0,0,-6],[0,0,-7],[0,0,-7],[0,0,-7],
  [0,0,-7],[0,0,-7],[0,0,-7],[0,0,-7],[0,0,-7],[0,0,-5],[2,-1,-2],[5,-4,2],[9,-6,3],[4,-6,3]]);
const downWide=timedPath([
  [10,68,-24,-.2],[10,65,-24,-.2],[9,60,-24,-.2],[8,55,-24,-.2],[6,49,-23,-.1],[3,43,-22,0],[0,38,-21,.2],[-3,34.5,-20.5,.35],
  [-6,33,-20,.45],[-8,31.6,-20,.52],[-10,30.9,-19.7,.57],[-11,30.6,-19.5,.6],[-11.4,30.5,-19.5,.6],[-11.4,30.3,-19.6,.6],[-11.4,30.6,-19.5,.6],[-11.4,30.4,-19.6,.6],
  [-11.4,30.5,-19.5,.6],[-11.3,30.7,-19.5,.6],[-10.5,33,-20,.45],[-8,38,-21.5,.1],[-4,47,-23,-.3],[0,57,-24,-.5],[3,65,-24,-.5],[5,70,-24,-.5]]);
const downClose=timedPath([
  [-10,66,-26,-.2],[-10,63,-26,-.2],[-11,58,-26,-.2],[-12,52,-26,-.2],[-13,47,-25,-.1],[-15,42,-24,0],[-17,38.5,-23,.1],[-19.5,36,-22,.2],
  [-21.5,34.5,-21.3,.28],[-23,33.6,-20.8,.28],[-24,33.3,-20.5,.28],[-24.5,33.2,-20.4,.28],[-24.6,33.3,-20.4,.28],[-24.6,33.1,-20.4,.28],[-24.6,33.3,-20.4,.28],[-24.6,33.1,-20.4,.28],
  [-24.6,33.2,-20.4,.28],[-24.3,33.5,-20.4,.28],[-23,35.5,-21,.2],[-20,40,-22.5,0],[-16,47,-24,-.3],[-12,56,-25,-.5],[-10,63,-26,-.5],[-9,68,-26,-.5]]);
const top=new THREE.Vector3(0,1,0),leftward=degToRad(-12),rightward=degToRad(6),court=34,climb=1.8;
const moon=new THREE.Vector3(-.46,.62,.64).normalize();

const roof=r=>-rise*(.8*r+.2*r*r);
const spot=(a,r,y)=>[r*sin(a),y,r*cos(a)];
const spoke=(i,r,drop=0)=>{
  const middle=i%2,sag=middle*r*r;
  return spot(i*2*PI/columns,r*(1-.022*sag),roof(r)-.014*sag-drop);
};

function bar(from,to,width,height) {
  const a=new THREE.Vector3(...from),b=new THREE.Vector3(...to),middle=a.clone().add(b).multiplyScalar(.5),along=b.clone().sub(a);
  const side=new THREE.Vector3(0,1,0).cross(along).normalize(),above=along.clone().cross(side).normalize();
  const frame=new THREE.Matrix4().makeBasis(along.clone().normalize(),above,side).setPosition(middle);
  return new THREE.BoxGeometry(along.length(),height,width).applyMatrix4(frame);
}

function paper() {
  const bands=[.05,.18,.35,.385,.405,.62,.8,.82,.84,.93,.95,.975,1.01];
  const red=ink('#c4140f'),deep=ink('#960c0c'),dark=ink('#2c0810'),cream=ink('#f0c583');
  const dye=[deep,deep,dark,cream,red,red,cream,red,dark,cream,red,deep];
  const shell=(rings,drop)=>loft(rings.map(r=>Array.from({length:columns},(_,j)=>spoke(j,r,drop))));
  const glowing=ink('#b3240c'),ember=ink('#5c0f08'),honey=ink('#e39a45');
  const lining=[ember,glowing,ember,honey,glowing,glowing,honey,glowing,ember,honey,glowing,ember];
  const rim=loft([[1.01,0],[1.01,sheet]].map(([r,drop])=>Array.from({length:columns},(_,j)=>spoke(j,r,drop))));
  return [
    {shape:shell(bands,0),paint:panels(columns,i=>[...dye[i],-.8])},
    {shape:shell(bands,sheet),paint:panels(columns,(i,j)=>[...lining[i],j%2 ? .5 : .42])},
    {shape:rim,color:'#f2cf94',gloss:.6},
  ];
}

function blossoms() {
  const middle=.715,cream=ink('#f7d9a2'),shapes=[];
  for (let i=0;i<ribs;i++) {
    const a=(2*i+1)*2*PI/columns,centre=new THREE.Vector3(...spoke(2*i+1,middle,-.004)),out=new THREE.Vector3(...spoke(2*i+1,middle+.05,-.004)).sub(centre).normalize();
    const beside=new THREE.Vector3(cos(a),0,-sin(a)),frame=new THREE.Matrix4().makeBasis(beside,out,beside.clone().cross(out).normalize()).setPosition(centre);
    shapes.push({shape:new THREE.RingGeometry(.066,.075,20,1).applyMatrix4(frame),paint:()=>[...cream,-.7]});
    for (let k=0;k<5;k++) {
      const turn=2*PI*k/5;
      shapes.push({shape:new THREE.CircleGeometry(.021,8).scale(.86,1.2,1).translate(0,.033,.001).rotateZ(turn).applyMatrix4(frame),paint:()=>[...cream,-.7]});
    }
  }
  return shapes;
}

function frame() {
  const parts=[],cane='#b98343',pale='#dca45c';
  for (let i=0;i<ribs;i++) {
    const j=2*i,a=j*2*PI/columns;
    for (const [from,to] of [[.05,.36],[.36,.72],[.72,1.045]]) {
      parts.push({shape:bar(spoke(j,from,.028),spoke(j,to,.028),.017,.022),color:cane,gloss:.35});
      parts.push({shape:bar(spoke(j,from,-.003),spoke(j,to,-.003),.0075,.004),color:'#1d0a0c',gloss:.8});
    }
    parts.push({shape:new THREE.OctahedronGeometry(.016,0),at:spoke(j,1.045,.028),color:'#d9a13d',gloss:1});
    for (const side of [-1,1]) parts.push({shape:bar(spot(a+side*.09,.06,runner),spot(a+side*.018,gather,roof(gather)-.05),.011,.014),color:pale,gloss:.3});
  }
  const strut=(i,t)=>{ const a=i*2*PI/ribs; return spot(a,lerp(.06,gather,t),lerp(runner,roof(gather)-.05,t)-.012); };
  for (const [t,color] of [[.34,'#ff5d7e'],[.44,'#ffd25a'],[.72,'#35c7b4'],[.8,'#ffd25a']])
    for (let i=0;i<ribs;i++) parts.push({shape:bar(strut(i,t),strut(i+1,t),.008,.008),color,glow:.5});
  for (let i=0;i<ribs;i++) for (const [from,to] of [[.44,.72],[.72,.44]]) parts.push({shape:bar(strut(i,from),strut(i+1,to),.006,.006),color:'#ff7f9b',glow:.42});
  return parts;
}

function stem() {
  const post=(radius,from,to,color,extra={},sides=10)=>({shape:new THREE.CylinderGeometry(radius,radius,to-from,sides),at:[0,(from+to)/2,0],color,...extra});
  const wrap=Array.from({length:9},(_,i)=>post(.036,grip+.045*i,grip+.045*i+.038,i%3===1 ? '#c2342c' : '#15090c',{gloss:.9},12));
  return [
    post(.021,grip,-.06,'#c8924c',{gloss:.6}),
    ...[-.62,-.86,-1.1].map(y=>post(.0265,y,y+.016,'#8c5c28',{gloss:.6})),
    post(.066,runner-.05,runner+.05,'#2b1216',{gloss:.9},18),post(.072,runner-.012,runner+.012,'#d9a13d',{gloss:1},18),
    post(.075,-.12,-.03,'#2b1216',{gloss:.9},18),
    ...wrap,
    post(.04,grip-.02,grip,'#d9a13d',{gloss:1},12),post(.04,grip+.405,grip+.42,'#d9a13d',{gloss:1},12),
    {shape:new THREE.SphereGeometry(.036,10,6),at:[0,grip-.03,0],color:'#d9a13d',gloss:1},
    {shape:new THREE.ConeGeometry(.125,.085,18,1,true),at:[0,.012,0],color:'#1a090d',gloss:1},
    {shape:new THREE.TorusGeometry(.092,.008,6,18),turn:[PI/2,0,0],at:[0,.0,0],color:'#d9a13d',gloss:1},
    post(.026,.03,.09,'#1a090d',{gloss:1}),{shape:new THREE.SphereGeometry(.032,10,6),at:[0,.1,0],color:'#d9a13d',gloss:1},
  ];
}

function drops() {
  let seed=9176;
  const random=()=>(seed=seed*16807%2147483647)/2147483647;
  const rim=Array.from({length:54},(_,i)=>{
    const j=2*(i%ribs),a=j*2*PI/columns,out=.1+.16*random(),grain=.012+.008*random();
    return {shape:new THREE.OctahedronGeometry(grain,0).scale(.8,1.5,.8),grain,at:spoke(j,1.05,.02),color:'#cfe6ff',glow:.85,fly:[out*sin(a)+.05*(random()-.5),0,out*cos(a)+.05*(random()-.5),random()]};
  });
  const splash=Array.from({length:42},()=>{
    const r=.2+.75*random(),a=random()*2*PI,grain=.0075;
    return {shape:new THREE.TetrahedronGeometry(grain,0),grain,at:spot(a,r,roof(r)+.004),color:'#dcecff',glow:.95,fly:[.09*sin(a)+.07*(random()-.5),.12+.12*random(),.09*cos(a)+.07*(random()-.5),random()]};
  });
  return [...rim,...splash];
}

const solid=()=>assemble([...paper(),...blossoms(),...frame(),...stem(),...drops()]);

function gustFlight(phase) {
  const alley=sceneRoute(phase,wide,close,around),since=sincePicture(phase),beside=new THREE.Vector3(),near=new THREE.Vector3();
  let lifted=0,left=0;
  const angle=()=>atan2(sin(phase.swing ?? 0),cos(phase.swing ?? 0)),rack=()=>rackTurn(angle(),phase.config,phase.closeup);
  const across=()=>smoothstep(lifted,.4,1),aside=()=>smoothstep(lifted,0,.16)*(rack()-left);
  const lean=(distant,nearby,part)=>lerp(distant.at(part,3),nearby.at(part,3),phase.closeup ?? 0);
  return {ofScene:true,
    turn:()=>lifted && aside()+left*across(),
    lean:part=>lerp(lean(wide,close,part),lean(downWide,downClose,part),lifted),
    along(part,out) {
      alley.along(part,out);
      if (!lifted) return out;
      const within=THREE.MathUtils.clamp(part,0,1),over=across();
      out.applyAxisAngle(top,aside()*(1-smoothstep(hypot(out.x,out.z),court,court+14)));
      downWide.getPointAt(within,beside).y-=3*smoothstep(cos(angle()),.5,1);
      beside.lerp(downClose.getPointAt(within,near),phase.closeup ?? 0).applyAxisAngle(top,rack());
      return out.set(lerp(out.x,beside.x,over),lerp(out.y,beside.y,smoothstep(lifted,0,.6)),lerp(out.z,beside.z,over));
    },
    settle(glass,seconds) {
      const {passed,going}=since(seconds),turned=angle()<leftward || angle()>rightward;
      if (!going) lifted=turned ? 1 : 0;
      else if (turned) {
        if (!lifted) left=rack();
        lifted=min(1,lifted+passed/climb);
      }
      phase.unsettled ||= turned && lifted<1;
    }};
}

export function gustUmbrella(kit) {
  const light={sun:moon.toArray(),key:[1.75,1.16,.76],sky:[.2,.18,.24],ground:[.85,.42,.17]};
  const route=gustFlight(kit.phase);
  const pole=new THREE.Vector3(),spin=new THREE.Quaternion();
  const passes=20,period=34;
  visitor(kit,()=>craft('Umbrella in the gust',scenery('kyoto/umbrella',solid),light),{path:route,period,share:passes/period,start:1-4/period,size:[10.5,8],sun:moon,
    lamp:{at:[0,-.1,0],color:[1,.3,.12],level:(seconds,part)=>2.4*smoothstep(part,.33,.42)*(1-smoothstep(part,.7,.78))},
    steer(node,{part,seconds}) {
      const {uniforms}=node.material;
      uniforms.spray.value.set(seconds/1.3,1,.75,1);
      const lean=route.lean(part)+.07*sin(.8*seconds);
      pole.set(.22*sin(.55*seconds)+.08*sin(1.3*seconds),cos(lean),sin(lean)).normalize();
      node.quaternion.setFromUnitVectors(top,pole).multiply(spin.setFromAxisAngle(top,.42*seconds)).premultiply(spin.setFromAxisAngle(top,route.turn()));
    }});
}
