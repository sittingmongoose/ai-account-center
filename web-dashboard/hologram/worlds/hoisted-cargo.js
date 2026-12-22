import * as THREE from 'three';
import { assemble, craft, dice, foam, ink, unlit } from './craft.js';
import { scenery } from './scenery.js';
import { flightPath, visitor } from './frame-flight.js';
import { surfacingPath } from './open-water.js';
import { homeAt, hornPeriod } from './tug-clock.js';
import { washCrest } from './wash-surface.js';

const {PI,cos,sin,min,max,abs,floor,hypot}=Math,{smoothstep,smootherstep,clamp,lerp}=THREE.MathUtils;
const lift=[[.746,-.448,.15],[.787,-.061,.35],[.81,.149,.451],[.825,.348,.541],[.82,.5,.6],[.785,.68,.66],[.725,.84,.7],[.63,.935,.715],[.52,.965,.715]];
const hoist=flightPath([...lift,...lift.slice(0,-1).toReversed()],false);
const dawn=new THREE.Vector3(-.76,1,-.68).normalize();
const realLength=4.08,shortest=.26,longest=.316,overhang=.03;
const top=-.17,tall=.42,foot=top-tall;
const glyphs={A:['01110','10001','10001','11111','10001','10001','10001'],C:['01111','10000','10000','10000','10000','10000','01111']};
const name='AAC',columns=44,lettered=[...name].flatMap(letter=>[0,1,2,3,4].map(k=>glyphs[letter].map(row=>row[k]==='1')).concat([[]]));
const ivory=ink('#dcd6c6'),vermilion=ink('#b3240f'),rust=ink('#6b3216'),grime=ink('#4a4038');

const box=(w,h,d,at,color,more={})=>({shape:new THREE.BoxGeometry(w,h,d),at,color,...more});
const patch=(x,y)=>.5+.25*sin(11.3*x+3.1*y)+.25*sin(23.7*y-6.1*x+1.7);

function weathered(base,x,y) {
  const low=clamp((foot+.13-y)/.13,0,1),worn=patch(3*x,3*y),stain=clamp((worn*.8+low*.5-.72)*3,0,1),tone=.84+.26*patch(7*x+2,5*y);
  return [0,1,2].map(k=>lerp(lerp(base[k],rust[k],.75*stain),grime[k],.55*low*low)*tone);
}

function sheet(quads) {
  const shape=new THREE.BufferGeometry(),points=[],colors=[];
  for (const {corners:[a,b,c,d],color} of quads) {
    points.push(...a,...b,...c,...a,...c,...d);
    for (let k=0;k<6;k++) colors.push(color);
  }
  shape.setAttribute('position',new THREE.Float32BufferAttribute(points,3));
  shape.computeVertexNormals();
  return {shape,paint:(x,y,z,k)=>[...colors[k],-.32]};
}

function folds(count,from,to,out,inner) {
  const pitch=(to-from)/count;
  return Array.from({length:count},(_,i)=>{
    const x=from+i*pitch,deep=i%2 ? inner : out,next=i===count-1 ? deep : i%2 ? out : inner;
    return [[x,deep,x+.55*pitch,deep],[x+.55*pitch,deep,x+pitch,next]];
  });
}

function sideWall(side) {
  const letterTall=.036,margin=(tall-.03-7*letterTall)/2,rows=[foot+.015,...Array.from({length:8},(_,k)=>foot+.015+margin+k*letterTall),top-.015];
  const start=floor((columns-lettered.length+1)/2);
  return sheet(folds(columns,-.466,.466,.213,.199).flatMap((parts,i)=>rows.slice(1).flatMap((high,j)=>parts.map(([x0,z0,x1,z1])=>{
    const low=rows[j],column=(side>0 ? i : columns-1-i)-start,beside=column<-2 || column>lettered.length,lit=beside ? j===3 || j===5 : j>0 && j<8 && lettered[column]?.[7-j];
    return {corners:[[x0,low,side*z0],[x1,low,side*z1],[x1,high,side*z1],[x0,high,side*z0]],color:weathered(lit ? vermilion : ivory,x0,(low+high)/2)};
  }))));
}

function roof() {
  return sheet(folds(46,-.466,.466,top-.004,top-.016).flatMap((parts,i)=>[-1,0,1].flatMap(third=>parts.map(([x0,y0,x1,y1])=>{
    const z0=-.206+(third+1)*.1373,z1=z0+.1373,faded=ivory.map((v,k)=>lerp(v,grime[k],.3*patch(5*x0,7*third+2)));
    return {corners:[[x0,y0,z1],[x1,y1,z1],[x1,y1,z0],[x0,y0,z0]],color:faded};
  }))));
}

function cooler() {
  const x=-.492,middle=(top+foot)/2,dark='#1b2024',panel='#aeb4b4';
  const fan=z=>[
    {shape:new THREE.CylinderGeometry(.074,.074,.012,22).rotateZ(PI/2),at:[x-.004,middle+.07,z],color:dark},
    {shape:new THREE.TorusGeometry(.076,.006,5,22).rotateY(PI/2),at:[x-.012,middle+.07,z],color:'#d7dad6',gloss:.5},
    ...[0,1,2,3,4].map(k=>({shape:new THREE.BoxGeometry(.006,.058,.022).rotateY(.5).translate(0,.034,0).rotateX(2*PI*k/5+z),at:[x-.012,middle+.07,z],color:'#6d777e',gloss:.5})),
    {shape:new THREE.CylinderGeometry(.016,.016,.022,10).rotateZ(PI/2),at:[x-.012,middle+.07,z],color:'#3a4349',gloss:.5},
  ];
  return [
    box(.014,.36,.36,[x+.002,middle,0],panel,{gloss:.3}),...fan(-.09),...fan(.09),
    box(.02,.1,.2,[x-.006,middle-.1,-.06],dark),
    ...[0,1,2,3,4,5].map(k=>box(.026,.007,.19,[x-.008,middle-.06-k*.016,-.06],'#8d9698',{gloss:.4})),
    box(.024,.11,.09,[x-.006,middle-.1,.115],'#c9cbc5',{gloss:.3}),box(.004,.03,.05,[x-.02,middle-.075,.115],'#0f2a1c'),
    box(.006,.012,.012,[x-.021,middle-.12,.1],'#37ff8a',{glow:3}),box(.006,.012,.012,[x-.021,middle-.12,.13],'#ffb13d',{glow:3}),
  ];
}

function doors() {
  const steel='#8d959b',middle=(top+foot)/2;
  return [-1,1].flatMap(leaf=>[
    ...[-1,0,1].map(level=>({shape:new THREE.BoxGeometry(.012,.108,.174),at:[.487,middle+level*.121,leaf*.0945],paint:(x,y,z)=>[...weathered(ivory,z+leaf,middle+level*.121+y),-.3]})),
    ...[.05,.139].flatMap(z=>[
      {shape:new THREE.CylinderGeometry(.0068,.0068,.39,7),at:[.505,middle,leaf*z],color:steel,gloss:.7},
      ...[-1,1].map(end=>box(.018,.022,.026,[.505,middle+end*.19,leaf*z],'#5d646a',{gloss:.4})),
      box(.012,.012,.062,[.512,middle-.035,leaf*z-.022],steel,{gloss:.7}),
    ]),
    ...[-1.5,-.5,.5,1.5].map(level=>box(.02,.03,.022,[.497,middle+level*.1,leaf*.19],'#8b8678')),
    box(.004,.05,.056,[.4965,middle+.115,leaf*.094],'#b3240f'),
  ]).concat([box(.006,.38,.012,[.49,middle,0],'#1c1512')]);
}

function shell() {
  const post='#b9b2a2',casting='#59626a',hole='#090a0c';
  const corners=[-1,1].flatMap(x=>[-1,1].flatMap(z=>[top-.024,foot+.024].map(y=>[x,y,z])));
  return [
    sideWall(1),sideWall(-1),roof(),...cooler(),...doors(),
    box(.96,.02,.4,[0,foot+.014,0],'#1d1511'),
    ...[-1,1].flatMap(x=>[-1,1].map(z=>box(.036,tall-.02,.036,[x*.48,top-tall/2,z*.2],post,{gloss:.35}))),
    ...[-1,1].flatMap(z=>[box(.93,.036,.028,[0,foot+.018,z*.206],post,{gloss:.3}),box(.93,.024,.024,[0,top-.012,z*.208],post,{gloss:.4})]),
    ...[-1,1].flatMap(x=>[box(.028,.036,.37,[x*.484,foot+.018,0],post,{gloss:.3}),box(.028,.026,.37,[x*.484,top-.013,0],post,{gloss:.4})]),
    ...[-1,1].map(z=>box(.12,.004,.028,[-.09,foot+.02,z*.222],hole)),
    ...corners.flatMap(([x,y,z])=>[
      box(.052,.048,.052,[x*.477,y,z*.197],casting,{gloss:.55}),
      box(.022,.026,.003,[x*.477,y,z*.2236],hole),box(.003,.026,.022,[x*.5036,y,z*.197],hole),
      ...(y>-.3 ? [box(.024,.003,.018,[x*.477,top+.0015,z*.197],hole)] : []),
    ]),
  ];
}

function spreader() {
  const yellow='#d98e0c',dark='#23262b',grey='#7c868e',level=-.118;
  const hazard=(x,y,z)=>(floor(24*(z+.6*y)+40)%2 ? [...ink(yellow),-.4] : [...ink('#15161a'),-.4]);
  return [
    ...[-1,1].flatMap(z=>[
      box(.6,.056,.05,[0,level,z*.07],yellow,{gloss:.4}),box(.94,.036,.034,[0,level,z*.07],grey,{gloss:.7}),
      ...[-.24,-.08,.08,.24].map(x=>box(.012,.064,.056,[x,level,z*.07],'#a96a06')),
      box(.44,.034,.028,[0,-.05,z*.09],yellow,{gloss:.4}),
      ...[-1,1].map(x=>box(.026,.06,.026,[x*.16,-.084,z*.08],dark)),
    ]),
    ...[-1,1].flatMap(x=>[
      {shape:new THREE.BoxGeometry(.052,.05,.47,1,1,20),at:[x*.477,-.134,0],paint:hazard},
      box(.026,.03,.21,[x*.2,-.05,0],yellow,{gloss:.4}),
      box(.05,.04,.13,[x*.42,level,0],yellow,{gloss:.4}),
      ...[-1,1].flatMap(z=>[
        box(.058,.03,.058,[x*.477,-.154,z*.2],dark,{gloss:.3}),
        {shape:new THREE.BoxGeometry(.05,.1,.01),turn:[-z*.3,0,0],at:[x*.4,-.196,z*.243],color:yellow,gloss:.4},
        box(.03,.03,.03,[x*.4,-.146,z*.226],grey,{gloss:.6}),
      ]),
      {shape:new THREE.BoxGeometry(.01,.1,.05),turn:[0,0,x*.3],at:[x*.521,-.196,0],color:yellow,gloss:.4},
    ]),
    box(.15,.07,.12,[0,-.106,0],'#39546b',{gloss:.5}),box(.09,.02,.09,[0,-.064,0],dark),
    ...[-.05,.05].map(x=>box(.03,.01,.1,[x,-.07,0],'#a9b3ba')),
    ...[-1,1].flatMap(x=>[-1,1].flatMap(z=>[
      {shape:new THREE.CylinderGeometry(.05,.05,.02,20).rotateX(PI/2),spin:[x*.17,-.028,z*.115,1],at:[x*.17,-.028,z*.115],paint:(px,py)=>{
        const r=hypot(px,py);
        return r>.04 ? [...ink('#8b949b'),-.9] : [...ink('#33383e'),-.6];
      }},
      ...[0,1,2].map(k=>({shape:new THREE.BoxGeometry(.07,.012,.024).rotateZ(k*PI/3),spin:[x*.17,-.028,z*.115,1],at:[x*.17,-.028,z*.115],color:yellow,gloss:.4})),
      {shape:new THREE.CylinderGeometry(.013,.013,.034,8).rotateX(PI/2),at:[x*.17,-.028,z*.115],color:'#c9d0d4',gloss:1},
    ])),
    ...lamps.map(at=>box(.05,.016,.034,at,'#ffe3b3',{glow:3.4})),
    {shape:new THREE.CylinderGeometry(.013,.016,.03,10),at:beacon,color:'#ff9a1f',glow:3},
  ];
}

const lamps=[-1,1].flatMap(x=>[-1,1].map(z=>[x*.3,-.152,z*.12])),beacon=[0,-.04,0],ropeLength=26;
function ropes() {
  const pieces=26;
  return [-1,1].flatMap(x=>[-1,1].map(z=>({shape:new THREE.CylinderGeometry(.0094,.0094,ropeLength,5,pieces,true),at:[x*.22,ropeLength/2-.02,z*.115],spin:[0,ropeLength,0,0],
    paint:(px,py)=>[...ink(floor((py/ropeLength+.5)*pieces*2+.01)%4<2 ? '#727b84' : '#687179'),-.7]})));
}

const load=()=>assemble([...shell(),...spreader(),...ropes()]);

function shine() {
  const random=dice(6151);
  const drips=Array.from({length:30},(_,i)=>{
    const long=i%3<2,grain=.005+.005*random();
    return {shape:new THREE.OctahedronGeometry(grain,0),grain,at:long ? [random()-.5,foot-.004,(i%2 ? 1 : -1)*.21] : [(i%2 ? 1 : -1)*.495,foot-.004,.42*random()-.21],
      color:'#cdeaf4',gloss:.8,fly:[0,0,0,random()]};
  });
  return assemble([
    ...lamps.map(([x,y,z])=>({shape:new THREE.SphereGeometry(.105,10,7),at:[x,y-.01,z],color:'#ffd9a0',glow:.55,cover:[-9,1]})),
    {shape:new THREE.SphereGeometry(.085,12,8),at:beacon,color:'#ff8a1a',glow:.6,cover:[-8,1]},
    ...drips,
  ]);
}

function wash() {
  const random=dice(9241);
  const drops=Array.from({length:64},(_,i)=>{
    const a=2*PI*i/64+.2*random(),grain=.007+.014*random()*random(),out=.1+.4*random();
    return {shape:new THREE.OctahedronGeometry(grain,0),grain,at:[.5*cos(a),0,.3*sin(a)],color:'#dff5f7',glow:.55,fly:[out*cos(a),.7+.9*random(),out*sin(a),-.2*random()]};
  });
  return assemble([{...foam([[.42,0],[.52,.9],[.6,.35],[.68,.12],[.78,.42],[.9,.1],[1.04,.18],[1.2,0]],.72),color:'#d5eef0',glow:.5},...drops]);
}

function shade() {
  const across=12,deep=9,soft=.17,strength=(x,z)=>.62*(1-smoothstep(abs(x),.5-soft,.5+soft))*(1-smoothstep(abs(z),.22-.6*soft,.22+soft));
  return assemble([{shape:new THREE.PlaneGeometry(1+2*soft,.44+2*soft,across,deep).rotateX(-PI/2),color:'#000000',cover:(x,y,z)=>[1,strength(x,z)]}]);
}

function broadside(u) {
  const away=clamp((u-.5)/.38,-1,1);
  return 1.4*away*(.45+.55*away*away);
}

export function hoistedCargo(kit) {
  const light={sun:dawn.toArray(),key:[1.75,1.12,.66],sky:[.36,.45,.62],ground:[.58,.37,.2],axis:[0,0,1]};
  const lowered=1.7,begun=1.9,work=17,sunk=19.2,span=20.9,girth=.557,clearance=.036,still=new THREE.Quaternion(),size=new THREE.Vector3(),inverse=new THREE.Matrix4(),spot=new THREE.Vector3(),heading=new THREE.Quaternion(),upward=new THREE.Vector3(0,1,0);
  const height=u=>u+.78*sin(2*PI*u)/(2*PI),lifted=part=>clamp((part*span-begun)/work,0,1),when=u=>(begun+u*work)/span,pace=part=>height(lifted(part));
  const raised=part=>1-smootherstep(part*span,0,lowered)+smootherstep(part*span,sunk,span),wet=part=>smoothstep(part*span,lowered-.5,begun+.7)*(1-smoothstep(part*span,sunk-1.6,sunk)),aside=(long,across)=>max(0,long/2-across*overhang);
  let dark,lit,swirl,stowed,yaw;
  function build() {
    const cargo=craft('Hoisted container',scenery('hoist/load',load),light);
    dark=craft('Hoist shadow on the water',scenery('hoist/shade',shade),unlit,{clear:true});
    lit=craft('Hoist lamps and drips',scenery('hoist/shine',shine),light,{clear:true});
    swirl=craft('Hoist wash',scenery('hoist/wash',wash),light,{clear:true});
    for (const part of [dark,swirl]) part.matrixAutoUpdate=false;
    cargo.add(dark,swirl,lit);
    return cargo;
  }
  function surfacing(along,from,to) {
    let [under,over]=[from,to];
    for (let i=0;i<12;i++) {
      const at=(under+over)/2;
      if (along(at,spot).y>.3*stowed) over=at;
      else under=at;
    }
    return over;
  }
  const path=surfacingPath(kit,hoist,{span,low:[[0,when(.3)],[when(.7),1]],load(across) {
    const spare=clearance*across,size=across*clamp(realLength/across,shortest,longest);
    return {reach:girth*min(realLength,across*longest)+spare,long:.27*size,wide:.25*size+spare,hang:spare-foot*size};
  }});
  visitor(kit,build,{path,period:hornPeriod,start:1-(homeAt-.2)/hornPeriod,share:span/hornPeriod,size:1,bodies:[[[-.34,-.38,0,.4],[.34,-.38,0,.4]],[[0,-.1,0,.27],[0,26,0,.27]]],sun:dawn,pace,crest:washCrest,
    lamp:{at:beacon,color:[1,.62,.26],level:(seconds,part)=>2.4*smoothstep(pace(part),.3,.42)*(1-smoothstep(pace(part),.58,.7))*(1+.15*sin(2.2*seconds))},
    steer(node,{part,seconds,upright}) {
      const u=lifted(part),gone=height(u),{uniforms}=node.material;
      const across=node.scale.x,real=realLength/across,near=smoothstep(gone,.2,.47)*(1-smoothstep(gone,.53,.8));
      stowed=across*min(real,longest);
      node.scale.setScalar(lerp(stowed,across*clamp(real,shortest,longest),near));
      node.position.addScaledVector(spot.set(-1,0,0).applyQuaternion(upright),aside(node.scale.x,across)-aside(stowed,across));
      uniforms.turn.value=26*sin(PI*gone);
      const swing=near*(.012*sin(1.35*seconds)+.05*Math.exp(-5.5*max(0,u-.36))*sin(26*(u-.36)));
      yaw=broadside(u);
      node.rotation.set(.4*swing,yaw,swing,'ZXY');
    },
    attend(node,{part,seconds,along,upright}) {
      const scale=node.scale.x;
      inverse.copy(node.matrix).invert();
      const drop=max(0,node.position.y+foot*scale),spread=wet(part),afloat=height=>spread>0 ? height : node.position.y;
      node.material.uniforms.apart.value=1+3*raised(part)*along(when(.5),spot).y/(scale*ropeLength);
      heading.setFromAxisAngle(upward,yaw).premultiply(upright);
      dark.matrix.compose(spot.set(node.position.x-drop*dawn.x/dawn.y,afloat(.025),node.position.z-drop*dawn.z/dawn.y),heading,size.setScalar(scale*max(1e-3,spread))).premultiply(inverse);
      const rising=part<when(.5),at=surfacing(along,when(rising ? 0 : 1),when(.5)),burst=(part-at)*span+(rising ? 0 : .5);
      along(at,spot);
      swirl.matrix.compose(spot.setY(afloat(.03)),still,size.setScalar(stowed*max(1e-3,spread)*(1+.08*sin(.9*seconds)))).premultiply(inverse);
      swirl.material.uniforms.glow.value=.25+.75*max(0,1-abs(burst-.5)/2.2);
      swirl.material.uniforms.spray.value.set(burst/1.5,1,1.5,0);
      lit.material.uniforms.spray.value.set(seconds/1.15,0,1.9,1);
      for (const child of [dark,swirl]) child.updateMatrixWorld(true);
    }});
}
