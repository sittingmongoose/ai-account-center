import * as THREE from 'three';
import { assemble, craft, ink, loft, panels } from './craft.js';
import { scenery } from './scenery.js';
import { glassAcross, glassUp, timedPath, visitor } from './frame-flight.js';

const {PI,cos,sin}=Math;
const {smoothstep,lerp}=THREE.MathUtils;
const ribs=18,columns=2*ribs,sheet=.014,runner=-.43,grip=-1.62,gather=.52;
const rise=.36;
const seen=stops=>timedPath(stops.map(([side,height,lead,lean])=>[side/glassAcross,height/glassUp,lead/glassAcross,lean]));
const wide=seen([
  [-26,134,-58,-1.15],[-25,114,-54,-1.15],[-24,95,-50,-1.15],[-22,78,-41,-1.15],[-20,66,-16,-1.25],[-18,61,12,-1.5],[-17,57.5,28,-1.7],[-16,56.8,40,-1.75],
  [-16,59.5,48,-1.75],[-17,58.8,50,-1.75],[-18,59.8,53.3,-1.6],[-19,76,62.3,-1],[-20,84.8,70.8,-.35],[-22,75.5,71,.1],[-23.5,74.5,69.3,.2],[-25,74.3,67.8,.22],
  [-26.5,75,67.8,.2],[-28,78.5,73.5,.05],[-30,68.5,53.8,-.3],[-32,59,22,-.8],[-34,64,-13,-1.1],[-36,79,-43,-1.15],[-38,108,-52,-1.15],[-40,134,-58,-1.15]]);
const close=seen([
  [-34,134,-98,-1.2],[-33,114,-92,-1.2],[-32,94,-82,-1.2],[-30,77,-62,-1.2],[-28,66,-36,-1.3],[-26,59,-8,-1.5],[-25,54.5,16,-1.7],[-25,54.5,36,-1.75],
  [-25,57.8,47,-1.75],[-25,56.5,49.3,-1.75],[-26,56.3,52.5,-1.6],[-27,69.8,60.8,-1],[-29,84,69.5,-.35],[-31,79.5,71.8,.15],[-32.5,75.5,70.8,.28],[-34,77.5,68.5,.3],
  [-35.5,74.8,70,.28],[-36,82.5,74.3,.1],[-37,68.8,53.3,-.3],[-38,59,20,-.8],[-39,64,-16,-1.1],[-40,80,-52,-1.2],[-42,108,-82,-1.2],[-44,134,-96,-1.2]]);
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

export function gustUmbrella(kit) {
  const light={sun:moon.toArray(),key:[1.75,1.16,.76],sky:[.2,.18,.24],ground:[.85,.42,.17]};
  const other=new THREE.Vector3(),route={getPointAt(part,out) {
    return wide.getPointAt(part,out).lerp(close.getPointAt(part,other),kit.phase.closeup ?? 0);
  }};
  const pole=new THREE.Vector3(),top=new THREE.Vector3(0,1,0),spin=new THREE.Quaternion();
  const passes=20,period=34;
  visitor(kit,()=>craft('Umbrella in the gust',scenery('kyoto/umbrella',solid),light),{path:route,period,share:passes/period,start:1-4/period,size:.19,sun:moon,
    lamp:{at:[0,-.1,0],color:[1,.3,.12],level:(seconds,part)=>2.4*smoothstep(part,.33,.42)*(1-smoothstep(part,.7,.78))},
    steer(node,{part,seconds}) {
      const {uniforms}=node.material;
      uniforms.spray.value.set(seconds/1.3,1,.75,1);
      const zoom=kit.phase.closeup ?? 0,lean=lerp(wide.at(part,3),close.at(part,3),zoom)+.07*sin(.8*seconds);
      pole.set(.22*sin(.55*seconds)+.08*sin(1.3*seconds),cos(lean),sin(lean)).normalize();
      node.quaternion.setFromUnitVectors(top,pole).multiply(spin.setFromAxisAngle(top,.42*seconds));
    }});
}
