import * as THREE from 'three';
import { assemble, craft, ink, loft, panels } from './craft.js';
import { scenery } from './scenery.js';
import { flightPath, visitor } from './frame-flight.js';

const {PI,cos,sin,sqrt,abs,max,min}=Math;
const loop=flightPath([[-1.54,.93,1.18],[-1.25,.89,1.17],[-.95,.86,1.15],[-.62,.84,1.13],[-.28,.84,1.11],[.05,.88,1.1],[.35,.98,1.09],[.6,1.14,1.08],[.79,1.36,1.06],[.92,1.62,1.04]],false);
const moon=new THREE.Vector3(-.42,.78,.46).normalize();
const gores=32,frames=29,tilt=.5,searchlight=[.3,-.47,0];
const girth=u=>.25*sqrt(max(0,1-abs(u)**2.35))*(1-.13*u-.1*u*u);
const pods=[[.47,-.06,.4],[.47,-.06,-.4],[-.4,-.02,.38],[-.4,-.02,-.38]];

function hull() {
  const around=Array.from({length:gores},(_,j)=>2*PI*((j>>1)+(j%2 ? .9 : .1))/(gores/2));
  const along=Array.from({length:frames+1},(_,i)=>-1+2*((i>>1)+(i%2 ? .93 : .07))/((frames+1)/2));
  const rings=[[-1,.002],...along.map(u=>[u,girth(u)]),[1,.002]].map(([u,r])=>around.map(a=>[u,r*cos(a),r*sin(a)]));
  const pearl=ink('#76879f'),steel=ink('#5c6c86'),teal=ink('#176572'),seam=ink('#182135'),copper=ink('#a4581f');
  return {shape:loft(rings),paint:panels(gores,(i,j)=>{
    const side=j>>1;
    if (i<2 || i>frames) return [...copper,-.8];
    if (i%2===0) return i%4===2 ? [...copper,-.8] : [...seam,-.5];
    if (j%2) return [...seam,-.5];
    if (side===4 || side===11) return [...teal,-.9];
    return [...((side+(i>>1))%2 ? pearl : steel),-.7];
  })};
}

function deck() {
  const crest=u=>girth(u)-.012,ends=[-.42,.46],bays=16,step=(ends[1]-ends[0])/bays;
  const floor={shape:new THREE.BoxGeometry(ends[1]-ends[0],.05,.1),at:[.02,crest(.02)-.012,0],color:'#ff9f45',glow:.8};
  const ribs=Array.from({length:bays+1},(_,i)=>{
    const u=ends[0]+i*step;
    return {shape:new THREE.TorusGeometry(.066,.0042,3,8,PI),turn:[0,PI/2,0],at:[u,crest(u),0],color:'#8f4d1c',gloss:.9};
  });
  const rails=[-1,1].map(side=>({shape:new THREE.BoxGeometry(ends[1]-ends[0]+.02,.016,.012),at:[.02,crest(.02)+.006,side*.068],color:'#8f4d1c',gloss:.9}));
  const ridge={shape:new THREE.BoxGeometry(ends[1]-ends[0]+.02,.008,.01),at:[.02,crest(.02)+.071,0],color:'#a4581f',gloss:.9};
  const guests=[-.3,-.17,-.05,.08,.19,.36].flatMap((x,i)=>[
    {shape:new THREE.CapsuleGeometry(.0105,.022,2,6),at:[x,crest(x)+.034,(i%2 ? 1 : -1)*.022],color:['#25304a','#6b2430','#20443f'][i%3]},
    {shape:new THREE.IcosahedronGeometry(.0095,0),at:[x,crest(x)+.058,(i%2 ? 1 : -1)*.022],color:'#7d5844'}]);
  return [floor,ridge,...rails,...ribs,...guests];
}

function rotors() {
  const profile=[[.131,-.026],[.137,-.032],[.143,-.022],[.144,.012],[.138,.031],[.132,.026],[.13,0],[.131,-.026]].map(p=>new THREE.Vector2(...p));
  return pods.flatMap(([x,y,z],i)=>{
    const at=[x,y,z],turn=[0,0,-tilt],spin=[x,y,z,i%2 ? 1 : -1],side=Math.sign(z);
    const arm=abs(z)-.12;
    return [
      {shape:new THREE.LatheGeometry(profile,24),turn,at,paint:(px,py)=>py>.02 ? [...ink('#b5672c'),-1] : [...ink('#42526b'),-1]},
      ...Array.from({length:5},(_,k)=>{
        const a=2*PI*k/5,blade=new THREE.BoxGeometry(.104,.005,.03).rotateX(.42).translate(.07,0,0).rotateY(a).rotateZ(-tilt);
        return {shape:blade,at,spin,color:'#a9b9cf',gloss:.8};
      }),
      {shape:new THREE.SphereGeometry(.024,8,5),turn,at,color:'#b5672c',gloss:1},
      {shape:new THREE.BoxGeometry(.012,.012,.26),turn,at:[x-.008,y-.018,z],color:'#5d6d86',gloss:.5},
      {shape:new THREE.CylinderGeometry(.013,.02,arm,8),turn:[PI/2,0,0],at:[x,y-.012,side*(arm/2+.02)],color:'#7788a2',gloss:.6},
    ];
  });
}

function gondola() {
  const rings=[[-.31,.004,.004],[-.29,.05,.04],[-.2,.07,.055],[.1,.072,.058],[.26,.066,.054],[.35,.045,.04],[.385,.004,.004]]
    .map(([x,w,h])=>Array.from({length:14},(_,j)=>{ const a=2*PI*j/14; return [x,-.372+h*cos(a)*(cos(a)<0 ? 1.15 : .9),w*sin(a)]; }));
  const body=loft(rings);
  const windows=[-1,1].flatMap(side=>Array.from({length:10},(_,i)=>({
    shape:new THREE.BoxGeometry(.034,.042,.006),color:i%4===2 ? '#8fe6ff' : '#ffc46a',glow:i%4===2 ? 1.5 : 2.6,at:[-.215+.046*i,-.366,side*.0725]})));
  const struts=[-.2,.02,.24].flatMap(x=>[-1,1].map(side=>({shape:new THREE.CylinderGeometry(.007,.007,.13,5),turn:[side*.45,0,0],at:[x,-.275,side*.045],color:'#8f4d1c',gloss:.8})));
  return [
    {shape:body,paint:panels(14,(i,j)=>j>=5 && j<=8 ? [...ink('#1d2740'),-.8] : [...ink('#55667f'),-.9])},
    {shape:new THREE.BoxGeometry(.56,.009,.156),at:[.02,-.396,0],color:'#a4581f',gloss:1},
    {shape:new THREE.SphereGeometry(.043,10,7),at:[.33,-.366,0],color:'#ffe0a6',glow:1.7},
    {shape:new THREE.CylinderGeometry(.03,.038,.03,12),at:[searchlight[0],-.436,0],color:'#5d6d86',gloss:.7},
    {shape:new THREE.CylinderGeometry(.03,.03,.008,12),at:[searchlight[0],-.455,0],color:'#fff3d6',glow:4},
    ...windows,...struts,
  ];
}

function tail() {
  const plan=new THREE.Shape([[-.99,.03],[-.66,.13],[-.7,.3],[-.8,.375],[-1.02,.375],[-1.04,.3]].map(p=>new THREE.Vector2(...p)));
  const edge=new THREE.Shape([[-1.045,.3],[-1.02,.38],[-.795,.38],[-.69,.298],[-.72,.29],[-.81,.352],[-1.0,.352]].map(p=>new THREE.Vector2(...p)));
  const slab=(shape,depth)=>new THREE.ExtrudeGeometry(shape,{depth,bevelEnabled:false}).translate(0,0,-depth/2);
  return [0,1,2,3].flatMap(i=>[
    {shape:slab(plan,.018),turn:[i*PI/2,0,0],paint:(x,y)=>[...ink(x<-.93 ? '#176572' : '#5c6c86'),-.8]},
    {shape:slab(edge,.026),turn:[i*PI/2,0,0],color:'#a4581f',gloss:1},
  ]);
}

const lamps=[[[-.86,0,.39],'#3dff8a'],[[-.86,0,-.39],'#ff3b30'],[[-1.03,.375,0],'#ffffff'],[[.985,0,0],'#ffd9a0'],[[0,-.25,.252],'#ff9a3d'],[[0,-.25,-.252],'#ff9a3d']];

function lights() {
  return lamps.map(([at,color])=>({shape:new THREE.OctahedronGeometry(.011,1),at,color,glow:3}));
}

function splashes() {
  let seed=4211;
  const random=()=>(seed=seed*16807%2147483647)/2147483647;
  return Array.from({length:46},()=>{
    const u=random()*1.7-.85,a=(random()-.5)*1.9,r=girth(u);
    return {shape:new THREE.TetrahedronGeometry(.0065,0),grain:.0065,at:[u,r*cos(a),r*sin(a)],color:'#cfe4ff',glow:.9,
      fly:[(random()-.5)*.09,.1+.08*random(),.1*sin(a)+(random()-.5)*.08,random()]};
  });
}

const solid=()=>assemble([hull(),...deck(),...rotors(),...gondola(),...tail(),...lights(),...splashes()]);

function glassParts() {
  const halo=(at,color,reach,glow)=>({shape:new THREE.SphereGeometry(reach,10,7),at,color,glow,cover:[-11,1]});
  return [
    {shape:new THREE.CylinderGeometry(.064,.064,.88,14,1,true,0,PI).rotateZ(PI/2),at:[.02,girth(.02)-.012,0],color:'#9fdcf0',gloss:1.15,cover:[.12,1]},
    ...pods.map(([x,y,z])=>({shape:new THREE.RingGeometry(.03,.125,24,1).rotateX(-PI/2),turn:[0,0,-tilt],at:[x,y+.004,z],color:'#b9cbe2',cover:[.16,.55]})),
    ...lamps.map(([at,color])=>halo(at,color,.1,.75)),
    halo(searchlight,'#ffe2ae',.17,1.2),
  ];
}

function beam() {
  const rows=5,around=26,spread=.17;
  const cone=loft(Array.from({length:rows+1},(_,i)=>Array.from({length:around},(_,j)=>{
    const a=2*PI*j/around,r=.012+spread*i/rows;
    return [r*cos(a),-1.12*i/rows,r*sin(a)];
  })));
  return assemble([{shape:cone,color:'#ffe3b4',glow:.62,cover:(x,y)=>[-2.5,.05+.42*max(0,1+y/1.12)**1.35]}]);
}

function pool() {
  const reach=[0,.34,.62,.82,1],strength=[1,.86,.42,.12,0],around=28;
  const disc=loft(reach.map(r=>Array.from({length:around},(_,j)=>[(r+.001)*sin(2*PI*j/around),0,(r+.001)*cos(2*PI*j/around)])));
  return assemble([{shape:disc,color:'#ffd9a0',glow:.95,cover:(x,y,z)=>[0,strength[reach.findIndex(r=>Math.hypot(x,z)<r+.01)]]}]);
}

function burning(part) {
  const lit=min(1,9*part,9*(1-part));
  return lit*lit*(3-2*lit);
}

export function nightAirship(kit) {
  const light={sun:moon.toArray(),key:[.4,.52,.8],sky:[.15,.21,.36],ground:[.62,.34,.14],axis:[sin(tilt),cos(tilt),0]};
  const from=new THREE.Vector3(),target=new THREE.Vector3(),down=new THREE.Vector3(0,-1,0),inverse=new THREE.Matrix4();
  let cone,spot;
  function build() {
    const ship=craft('Night airship',scenery('airship',solid),light),{uniforms}=ship.material;
    ship.add(craft('Airship glass',scenery('airship/glass',()=>assemble(glassParts())),light,{clear:true,uniforms}));
    cone=craft('Airship search light',scenery('airship/beam',beam),light,{clear:true});
    spot=craft('Search light on the street',scenery('airship/pool',pool),light,{clear:true});
    for (const part of [cone,spot]) part.matrixAutoUpdate=false;
    ship.add(cone,spot);
    return ship;
  }
  const aim=new THREE.Quaternion(),size=new THREE.Vector3();
  visitor(kit,build,{path:loop,period:32,share:.625,start:1-1.5/32,size:.2,hull:[[-.72,0,.3],[-.36,0,.3],[0,-.1,.45],[.36,0,.3],[.72,0,.3]],sun:moon,
    lamp:{at:searchlight,color:[1,.72,.42],level:(seconds,part)=>1.7*burning(part)},
    steer(node,{way,seconds}) {
      const {uniforms}=node.material;
      uniforms.turn.value=5.2*seconds;
      uniforms.spray.value.set(seconds/1.1,1,.16,1);
      node.rotation.set(.05*sin(.5*seconds),Math.atan2(-way.z,way.x),.3*Math.asin(way.y)+.02*sin(.37*seconds),'YXZ');
    },
    attend(node,{part,seconds,upright}) {
      cone.material.uniforms.glow.value=spot.material.uniforms.glow.value=burning(part);
      from.set(...searchlight).applyMatrix4(node.matrix);
      target.set(8*sin(.41*seconds),0,11+5*cos(.29*seconds)).applyQuaternion(upright).add(from).setY(.14);
      const reach=from.distanceTo(target);
      inverse.copy(node.matrix).invert();
      aim.setFromUnitVectors(down,target.clone().sub(from).normalize());
      cone.matrix.compose(from,aim,size.setScalar(reach)).premultiply(inverse);
      spot.matrix.compose(target,aim.identity(),size.set(.185*reach,.2*reach,.21*reach)).premultiply(inverse);
      cone.updateMatrixWorld(true);
      spot.updateMatrixWorld(true);
    }});
}
