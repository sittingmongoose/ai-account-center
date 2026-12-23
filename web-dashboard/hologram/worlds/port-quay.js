import { Color } from 'three';
import { wash } from './port-tide.js';
import { channelCentre, radius, straight } from './tug-clock.js';

export const quay = {
  oak:70, pile:71, fender:72, line:73, enamel:74, garage:75, nosing:76, pendant:77,
};

const tar=0x152331, iron=0x274958, oxide=0xb84726, brass=0xfbb145, cream=0xffe4b8;
const pine=[0xba7046,0xc58658,0x99593d,0xad6842,0xd19763];
const lamp=new Color(5.18,2.32,.63);
const pitch=11, inset=.87, toe=.36, span=pitch*.5-inset;
const wharves=[
  {start:-33,count:6,back:21.2,front:27.1},
  {start:-12,count:4,back:45.6,front:54.08},
];
const [inner,outer]=wharves;
const fingers=[-5.62,30.02];
const gangway=2.04, boarding=6.42;
export const fairway=Math.min(channelCentre[1]-inner.front,outer.back-channelCentre[1],fingers[0]-gangway*.5-channelCentre[0]-straight*.5)-radius;
const pontoon={x:-16.5,z:27.96,width:5.02,depth:1.3,spacing:5.21,collar:-.09};
const pad={width:1.29,height:2.6,depth:.54,inset:.12,drop:1.71};
const mooringLight=1.54;
const ladder=pontoon.x-1.76;
const step=1.23, low=11.08;
const tugSteps=[8.13,7.75,8.08];
const slip={count:2,level:6.64,depth:1.66,post:1.18,equipment:-1.16,roof:10.79};
const plank=(pitch-.08)/14, well=-1.5*plank, curb=1.24;
const awning={half:pitch*.5-.06,front:2.55,back:.91,depth:2.04,edge:2.39,overhang:.94};
const wings=[-1,1].map(side=>{
  const edge=side*awning.half, notch=well+side*curb;
  return {center:(edge+notch)*.5,length:Math.abs(edge-notch),post:side*5.09,jamb:well+side*(curb+.12)};
});
const handrail=.38;
const bridgeBay=(row,x)=>Math.floor((x-row.start)/pitch);
const level=(row,i)=>row===inner&&i<tugSteps.length?tugSteps[i]:low+i%3*step;

function fittings(draw,box,beam,x,y,z) {
  const put=(u,v,w,a,b,c,paint,finish=quay.enamel,pitch=0)=>box(x+u,y+v,z+w,a,b,c,paint,0,0,pitch,finish);
  const spar=([a,b,c],[d,e,f],g,h,paint)=>beam([x+a,y+b,z+c],[x+d,y+e,z+f],g,h,paint);
  draw(put,spar,y);
}

function reel(put) {
  put(0,.18,0,2.78,.36,1.74,iron);
  for(const s of [-1,1]) {
    put(s,.77,0,.29,1.2,1.38,oxide);
    put(s*1.18,1,0,.19,.48,.51,brass);
    put(s*.77,1,0,.17,1.78,1.78,iron,quay.enamel,0);
  }
  for(let i=0;i<6;i++){
    const a=Math.PI*i/6;
    put(0,1,0,1.42,1.36,.37,0xbc8647,quay.line,a);
  }
}

function dispatch(put) {
  put(0,.21,0,3.68,.42,2.51,iron);
  put(0,1.07,0,3.41,1.38,2.29,0x237473);
  put(0,2.12,0,3.26,.85,2.21,0x142b40);
  for(const s of [-1,1]) {
    for(const i of [-1,0,1])put(i*1.58,2.14,s*1.1,.105,.91,.13,cream);
    put(0,1.71,s*1.19,3.67,.17,.25,cream);
    put(-1.04,2.29,s*1.112,.79,.37,.045,lamp);
  }
  put(0,2.61,0,4.16,.2,2.97,oxide);
  put(0,2.76,0,3.82,.17,2.68,0xe56d30,quay.nosing);
  put(.96,3.28,.42,.24,1.02,.24,tar);
  put(.96,3.86,.42,.32,.26,.32,lamp);
}

function davit(put,spar) {
  put(0,.23,0,1.7,.46,1.7,iron);
  put(0,2.03,0,.57,3.43,.57,brass);
  put(0,3.76,0,.79,.29,.81,iron);
  spar([0,3.48,0],[2.56,3.48,0],.34,.35,brass);
  spar([.13,1.86,0],[2.04,3.48,0],.22,.22,oxide);
  put(2.33,3.48,0,.55,.58,.6,iron);
}

function tackle(put) {
  for(const s of [-1,1]) put(2.33+s*.12,2.61,0,.055,1.71,.055,tar,quay.line);
  put(2.33,1.74,0,.48,.57,.37,oxide,quay.nosing);
  put(2.33,1.35,0,.13,.34,.14,iron);
  put(2.14,1.22,0,.45,.14,.14,iron);
  put(1.95,1.33,0,.1,.19,.14,iron);
}

function canopy(put,spar,y) {
  const ceiling=slip.roof-y, rear=(inner.back-inner.front)*.5;
  const front=rear+awning.front;
  put(0,ceiling,rear+awning.back,2*awning.half,.3,awning.depth,oxide);
  for(const {center,length,post,jamb} of wings) {
    put(post,ceiling*.5,rear+.61,.24,ceiling,.24,oxide);
    for(const a of [post,jamb]) {
      put(a,ceiling*.5,front,.24,ceiling,.26,oxide);
      put(a,.19,front,.32,.38,.38,iron);
      put(a,ceiling-.26,rear+1.36,.24,.32,2.96,iron);
    }
    put(center,ceiling-.33,front,length,.4,.32,iron);
    put(center,ceiling,rear+awning.edge,length,.28,awning.overhang,brass);
  }
}

function bay(box,beam,row,i,place,frame) {
  const {start,back,front}=row;
  const x=start+(i+.5)*pitch, y=level(row,i), z=(back+front)*.5;
  const towpath=row===inner&&i<slip.count;
  const guided=row===inner&&x===pontoon.x;
  const lip=towpath?slip.level:y;
  const cut=towpath?front-slip.depth:front;
  const line=front-(row===inner&&i<tugSteps.length?slip.post:handrail);
  const reach=(front-back)*.5-inset;
  const hatch=x+well;
  const hole=(front-back)*.38;
  for(const end of [-1,1]) {
    const foot=z+reach*end, cap=end>0?lip:y;
    const knee=guided&&end>0?1.38:3.19;
    frame(x,cap,foot,()=>{
      for(const side of [-1,1]) {
        const a=x+span*side;
        box(a,(cap-1.78)*.5,foot,toe*2,cap-.5,toe*2,iron,0,0,0,quay.pile);
        box(a,cap-1.16,foot,1.06,.53,1.04,oxide);
        box(a,cap-knee,foot,.84,.27,.84,brass);
        if(end>0)beam([a,cap-knee,foot],[a-2.6*side,cap-.89,foot],.3,.34,oxide);
        else beam([a,cap-knee,foot],[a,cap-1,foot+2.21],.26,.37,brass);
      }
      box(x,cap-.68,foot,pitch-.11,.77,.54,iron);
      const rim=z+end*((front-back)*.5-.11);
      box(x,cap-.72,rim,pitch-.11,.82,.25,iron);
      box(x,cap-.28,rim,pitch-.08,.31,.27,brass,0,0,0,quay.nosing);
    });
  }
  frame(x,y,z,()=>{
    for(const side of [-1,1]) {
      const a=x+span*side;
      box(a,y-.68,(back+cut)*.5,.49,.74,cut-back,0x7c4329);
      box(hatch+side*curb,y-.47,(cut+back)*.5,.24,.43,cut-back-.32,tar);
      box(a,y+.47,back+.4,.4,.98,.46,iron);
      box(a,y+.97,back+.4,.78,.22,.57,brass);
    }
    for(let j=0;j<14;j++){
      const a=x+(j-6.5)*plank;
      const paint=pine[(j*3+i)%pine.length];
      const board=(b,d)=>box(a,y-.16,b,plank,.32,d,paint,0,0,0,quay.oak);
      if(j>=4&&j<7) {
        const length=(front-back-hole)*.5;
        board(back+length*.5,length);
        const edge=z+hole*.5;
        board((cut+edge)*.5,cut-edge);
      } else board((cut+back)*.5,cut-back);
    }
    if(towpath)box(x,y-.68,cut-.14,pitch-.11,.77,.54,iron);
    for(const s of [-1,1]) {
      box(hatch,y-.38,z+s*(hole*.5+.09),2.45,.37,.22,iron);
      box(hatch+s*.94,y+.07,z,.15,.14,hole+.24,brass);
      box(hatch+s*.75,y-1.12,z-hole*.5+.11,.1,3.92,.1,brass);
      box(hatch+s*.75,y+.84,z-hole*.5-.34,.11,.1,1.01,brass);
      box(hatch+s*.75,y+.43,z-hole*.5-.79,.11,.86,.11,brass);
    }
    for(let j=0;j<6;j++)box(hatch,y-.31-j*.47,z-hole*.5+.19,1.61,.1,.14,iron);
    if(towpath)fittings(canopy,box,beam,x,y,z);
  });
  if(towpath) {
    for(const s of [-1,1])box(x+s*span,(y+lip)*.5-.78,cut-.15,.49,y-lip+.81,.46,iron);
    box(x,(y+lip)*.5-.24,cut-.04,pitch-.11,y-lip-.08,.16,oxide);
    for(let j=0;j<4;j++) {
      const h=(4-j)*(y-lip)/5;
      box(x+1.62,lip+h*.5,cut+(j+.5)*.32,1.35,h,.31,brass);
    }
  }
  frame(x,lip,front,()=>{
    if(towpath)for(let j=0;j<4;j++) {
      box(x,lip-.16,cut+(j+.5)*slip.depth/4,slip.depth/4,.32,pitch-.08,pine[j],0,Math.PI/2,0,quay.oak);
    }
    for(const s of [-1,1]) {
      const a=x+s*span;
      if(towpath)box(a,lip-.68,front-slip.depth*.5,.49,.74,slip.depth,0x7c4329);
      box(a,lip+.64,line,.26,1.37,.26,iron);
      box(a,lip+1.33,line,.46,.19,.46,tar);
      box(a,lip+mooringLight,line,.31,.25,.31,lamp);
      box(a,lip+1.72,line,.41,.12,.41,brass);
      const mount=guided?a-s*pad.width:a;
      box(mount,lip-pad.drop,front-pad.inset,pad.width,pad.height,pad.depth,tar,0,0,0,quay.fender);
      box(mount,lip-1.34,front-.29,.47,1.64,.45,iron);
    }
  });
  const crossing=fingers.find(place=>Math.abs(place-x)<pitch*.5);
  const gate=row===inner ? (guided ? ladder : crossing) : undefined;
  const clearing=guided ? .87 : gangway*.5;
  const around=(opening,run)=>{
    if(opening===undefined)run(x-span,x+span);
    else {
      run(x-span,opening-clearing);
      run(opening+clearing,x+span);
    }
  };
  frame(x,lip,line,()=>around(gate,(a,b)=>{
    const spans=Math.ceil((b-a)/5);
    for(let j=0;j<=spans;j++){
      const post=a+(b-a)*j/spans;
      if(post>x-span+.01 && post<x+span-.01)box(post,lip+.58,line,.15,1.17,.15,iron);
      if(j===spans)break;
      const sag=t=>[post+(b-a)*t/spans,lip+1.12-.42*(b-a)/spans*t*(1-t),line];
      for(let k=0;k<3;k++) beam(sag(k/3),sag((k+1)/3),.091,.088,cream,quay.line);
    }
  }));
  frame(x,y,back,()=>around(row===outer ? crossing : undefined,(a,b)=>{
    const spans=Math.ceil((b-a)/3);
    for(let j=0;j<=spans;j++) {
      const post=a+(b-a)*j/spans;
      if(post>x-span+.01 && post<x+span-.01)box(post,y+.57,back+.36,.11,1.16,.11,oxide);
    }
    for(const h of [.55,1.18]) box((a+b)*.5,y+h,back+.36,b-a,.105,.12,brass);
  }));
  if(guided){
    for(const s of [-1,1]){
      box(ladder+s*.62,lip*.5+.19,front+.11,.15,lip-.22,.15,brass);
      box(ladder+s*.62,lip+.08,front-.15,.15,.13,.62,brass);
    }
    for(let j=0;j<11;j++)box(ladder,.92+j*.53,front+.17,1.31,.14,.19,j%3===0?brass:cream);
  }
  const service=[reel,dispatch,davit][i%3];
  place(service,x+(service===davit?1.2:2.44),y,z+(towpath?slip.equipment:0));
  if(i>0) {
    const height=level(row,i-1)-y;
    for(let j=0;j<4;j++){
      const a=x-pitch*.5+Math.sign(height)*(.22+j*.42);
      const riser=Math.abs(height)*(4-j)/5;
      box(a,Math.min(y,level(row,i-1))+riser*.5,back+1.3,.42,riser,1.33,j%2?0x985530:0xd88738);
    }
  }
}

function bridge(box,beam,x) {
  const back=inner.front,front=outer.back;
  const z=(front+back)*.5, length=front-back;
  const y=level(outer,bridgeBay(outer,x));
  const top=level(inner,bridgeBay(inner,x));
  const run=length/3;
  const walk=b=>boarding+(top-boarding)*Math.max(0,1-(b-back)/run)+(y-boarding)*Math.max(0,1-(front-b)/run);
  function rail(a,h,width,thickness,paint){
    beam([a,top+h,back],[a,boarding+h,back+run],width,thickness,paint);
    box(a,boarding+h,z,thickness,width,run,paint);
    beam([a,boarding+h,front-run],[a,y+h,front],width,thickness,paint);
  }
  for(const side of [-1,1]){
    const a=x+side*(gangway*.5-.16);
    rail(a,-.56,.73,.23,iron);
    for(const h of [.5,1.17])rail(a,h,.11,.11,brass);
    for(let j=0;j<=6;j++){
      const b=back+j*length/6;
      box(a,walk(b)+.52,b,.13,1.32,.13,oxide);
    }
  }
  for(const side of [-1,1]){
    const a=x+side*(gangway*.5-.16);
    for(const b of [back-.97,back+.78]){
      const bed=b<back?top:walk(b);
      box(a,(bed+top+2.47)*.5,b,.15,top+2.97-bed,.17,iron);
    }
    box(a,top+2.58,back-.34,.23,.28,2.74,brass);
    box(a,top+2.36,back+.78,.38,.18,.42,lamp);
  }
  box(x,top+2.81,back-.34,gangway+.63,.2,2.72,oxide);
  box(x,top+2.93,back-.34,gangway+.18,.12,2.39,iron);
  rail(x,-.55,.76,.41,iron);
  for(let j=0;j<27;j++){
    const b=back+(j+.5)*length/27;
    box(x,walk(b)-.16,b,length/27,.32,gangway,pine[j%pine.length],0,Math.PI/2,0,quay.oak);
  }
  for(const side of [-1,1]){
    const b=z+side*length*.25;
    const cap=walk(b);
    box(x,(cap-1.58)*.5,b,.83,cap-.32,.83,iron,0,0,0,quay.pile);
    box(x,cap-1,b,gangway,.42,.77,oxide);
    for(const d of [-1,1])beam([x,cap-3.37,b],[x,walk(b+d*2.95)-.62,b+d*2.95],.32,.47,brass);
  }
}

function float(box,x,z) {
  const {width,depth}=pontoon;
  box(x,.035,z,width,.83,depth,iron,0,0,0,quay.fender);
  for(let j=0;j<8;j++)box(x+(j-3.5)*width/8,.53,z,width/8,.16,depth,pine[j%5],0,0,0,quay.oak);
  for(const side of [-1,1]) {
    const a=x+side*(width*.5-.64);
    box(a,.95,z+.36,.17,.16,.81,oxide);
    box(a,.47,z+.71,.39,.96,.24,tar,0,0,0,quay.pendant);
    box(a,.94,z,.26,.66,.24,brass);
    box(a,1.29,z,.52,.14,.35,iron);
    box(a,1.44,z,.27,.18,.23,lamp);
  }
}

export function landing({fixed,transforms,sections},tug,trail,{quayPose:{value:pose},davits:{value:lifts}}) {
  const apron=transforms.length;
  const joints=[],gear=[],blocks=[],frames=[];
  fixed('landing',(box,beam)=>{
    const booms=[];
    function place(draw,x,y,z) {
      const start=transforms.length;
      fittings(draw,box,beam,x,y,z);
      const mounts=draw===tackle?blocks:gear;
      mounts.push(start,transforms.length,x,y,z);
      if(draw===davit)booms.push([x,y,z]);
    }
    function frame(x,y,z,draw) {
      const start=transforms.length;
      draw();
      frames.push(start,transforms.length,x,y,z);
    }
    for(const row of wharves) for(let i=0;i<row.count;i++) bay(box,beam,row,i,place,frame);
    for(const x of fingers)bridge(box,beam,x);
    for(const anchor of booms)place(tackle,...anchor);
    joints.push(transforms.length);
    for(const side of [-1,1]) {
      const post=pontoon.x+side*span, guide=inner.front-inset;
      for(const edge of [-1,1])box(post+edge*.456,pontoon.collar,guide+.25,.14,.23,1.59,oxide);
      for(const end of [-1,1])box(post,pontoon.collar,guide+end*.456,1.01,.23,.14,brass);
      box(post,pontoon.collar,guide+.91,.27,.19,.93,iron);
      float(box,pontoon.x+side*pontoon.spacing*.5,pontoon.z);
      joints.push(transforms.length);
    }
  },joints,gear,blocks,frames);
  function structure(live,depth,start,end,scale,level) {
    const offset=level*(pose.x-scale);
    for(let i=start;i<end;i+=16) {
      for(let j=i+1;j<i+12;j+=4)live[j]=transforms[j]*scale;
      live[i+13]=transforms[i+13]*scale+offset;
      live[i+14]=transforms[i+14]+depth;
    }
  }
  function fit(live,mounts,depth,t) {
    const scale=Math.sqrt(pose.x);
    for(let n=0;n<mounts.length;n+=5) {
      const start=mounts[n],end=mounts[n+1],x=mounts[n+2],y=mounts[n+3],z=mounts[n+4];
      const hoisting=mounts===blocks;
      const lift=hoisting ? .68*Math.sin(.83*t+.31*x+.23*z) : 0;
      if(hoisting)lifts.setComponent(n/5,lift);
      for(let i=start;i<end;i+=16) {
        const line=hoisting&&sections[i/16*3]===quay.line;
        for(let k=i;k<i+11;k++)live[k]=transforms[k]*scale;
        if(line)live[i+5]-=lift*scale;
        live[i+12]=x+(transforms[i+12]-x)*scale;
        live[i+13]=y*pose.x+(transforms[i+13]-y+lift*(line?.5:1))*scale;
        live[i+14]=z+(transforms[i+14]-z)*scale+depth;
      }
    }
  }
  let lastDepth,lastTime;
  function update(live,depth,hoist,t) {
    let start=live.length;
    const height=pose.x,left=pose.y,right=pose.z;
    tide(pose,hoist,t,tug,trail);
    if(height!==pose.x || lastDepth!==depth) {
      let cursor=apron;
      const scale=Math.sqrt(pose.x);
      for(let i=0;i<frames.length;i+=5) {
        structure(live,depth,cursor,frames[i],pose.x,0);
        cursor=frames[i+1];
        structure(live,depth,frames[i],cursor,scale,frames[i+3]);
      }
      structure(live,depth,cursor,blocks[0],pose.x,0);
      fit(live,gear,depth,t);
      start=apron;
    }
    const moving=t!==lastTime;
    if(start===apron || moving) {
      fit(live,blocks,depth,t);
      start=Math.min(start,blocks[0]);
      lastTime=t;
    }
    if(moving || left!==pose.y || right!==pose.z || lastDepth!==depth) {
      for(let i=joints[0];i<live.length;i+=16) {
        const heave=i<joints[1]?pose.y:pose.z;
        live[i+13]=transforms[i+13]+heave;
        if(sections[i/16*3]===quay.pendant) {
          const angle=.14*Math.sin(2.14*t+transforms[i+12]*.39)+1.17*heave;
          const sine=Math.sin(angle),cosine=Math.cos(angle);
          live[i]=transforms[i]*cosine;
          live[i+1]=transforms[i]*sine;
          live[i+4]=-transforms[i+5]*sine;
          live[i+5]=transforms[i+5]*cosine;
          live[i+12]=transforms[i+12]-live[i+4]*.5;
          live[i+13]+=(transforms[i+5]-live[i+5])*.5;
        }
        live[i+14]=transforms[i+14]+depth;
      }
      start=Math.min(start,joints[0]);
    }
    lastDepth=depth;
    return start;
  }
  return update;
}

function swell(t,x,tug,trail) {
  let pressure=0;
  for(let i=1;i<trail.length;i++) {
    const a=trail[i].x+tug.position.x-x, b=trail[i].y+tug.position.z-pontoon.z;
    const dx=trail[i].x-trail[i-1].x,dz=trail[i].y-trail[i-1].y;
    const distance=Math.hypot(dx,dz);
    if(!distance)continue;
    const inv=1/distance;
    const along=(a*dx+b*dz)*inv;
    const ridge=Math.abs(b*dx-a*dz)*inv-wash.beam-i*wash.spacing*wash.divergence;
    pressure+=Math.exp(-along*along*.21-ridge*ridge*.89)*Math.sin(i*Math.PI/(trail.length-1));
  }
  return .063*Math.sin(t*2.08+x*.53)+.041*Math.sin(t*1.41+x*.71)+pressure*.051*Math.sin(t*3.66+x*.71);
}

function tide(pose,hoist,t,tug,trail) {
  pose.set(.112+.888*hoist,swell(t,pontoon.x-pontoon.spacing*.5,tug,trail),swell(t,pontoon.x+pontoon.spacing*.5,tug,trail));
}

const rowLiteral=({start,count,back,front})=>'vec4('+[start,count,back,front].join(',')+')';
const turn=(outer.back+inner.front)*.5;
const knots=(outer.back-inner.front)*.25;
const spacing=pontoon.spacing*.5;
const bollard=pontoon.width*.5-.64;

const quayLayout = `
  uniform vec3 quayPose;
  const vec4 insideRow=${rowLiteral(inner)};
  const vec4 outsideRow=${rowLiteral(outer)};
  const vec2 mooring=vec2(${pontoon.x},${pontoon.z});
  float frameGap(vec2 d,vec2 extent) {
    vec2 edge=abs(d)-extent;
    return max(edge.x,edge.y);
  }
  bool towpath(vec4 row,float index) {
    return row.z<${turn}&&index<${slip.count}.;
  }
  float railInset(vec4 row,float index) {
    return row.z<${turn}&&index<${tugSteps.length}.?${slip.post}:${handrail};
  }
  vec4 nearestBay(vec2 p,vec4 row) {
    float index=clamp(floor((p.x-row.x)/${pitch}.),0.,row.y-1.);
    float level=${low}+mod(index,3.)*${step};
    if(row.z<${turn}&&index<${tugSteps.length}.)level=vec3(${tugSteps.join(',')})[int(index)];
    return vec4(p-vec2(row.x+(index+.5)*${pitch}.,.5*(row.z+row.w)),quayPose.x*level,index);
  }
`;

export const quayShadows = `
  ${quayLayout}
  uniform vec3 davits;
  float caster(vec2 d,vec2 width,float low,float high,float soft) {
    vec2 a=(d-width)/shadowDirection,b=(d+width)/shadowDirection;
    float inSun=max(low,max(a.x,a.y)),outSun=min(high,min(b.x,b.y));
    return smoothstep(-soft,soft,outSun-inSun);
  }
  vec2 deckLight(vec3 pos,float aa) {
    vec4 row=pos.z<${turn}?insideRow:outsideRow;
    if(pos.z<row.z||pos.z>row.w)return vec2(1.,0.);
    vec4 cell=nearestBay(pos.xz,row);
    float index=cell.w;
    float yard=mod(index,3.);
    float scale=sqrt(quayPose.x);
    bool lowDeck=towpath(row,index);
    vec2 d=(cell.xy-vec2(yard>1.5?1.2:2.44,lowDeck?${slip.equipment}:0.))/scale;
    float soft=.13+aa;
    vec2 post=vec2(abs(cell.x)-${span},pos.z-row.w+railInset(row,index));
    float lamp=.32/(1.+2.18*dot(post,post));
    float occlusion;
    if(yard<.5) {
      occlusion=caster(d,vec2(1.25,.81),.02,1.76,soft);
    } else if(yard<1.5) {
      occlusion=caster(d,vec2(1.72,1.15),.0,2.58,soft);
      occlusion=max(occlusion,.91*caster(d,vec2(2.08,1.46),2.48,2.85,soft));
      vec2 window=vec2(d.x+1.04,abs(d.y)-1.32);
      lamp+=.29/(1.+1.18*dot(window,window));
    } else {
      float lift=davits[int(floor(index/3.)+${Math.floor(inner.count/3)}.*step(${turn},pos.z))];
      occlusion=caster(d,vec2(.29),.0,3.74,soft);
      occlusion=max(occlusion,caster(d-vec2(1.28,0.),vec2(1.28,.19),3.31,3.65,soft));
      occlusion=max(occlusion,caster(d-vec2(2.33,0.),vec2(.26,.22),1.42+lift,2.02+lift,soft));
    }
    if(lowDeck) {
      vec2 roof=vec2(cell.x,pos.z-row.z);
      float foot=(cell.z-pos.y)/scale;
      float ceiling=${slip.roof}-cell.z/quayPose.x+foot;
      float cover=caster((roof-vec2(0.,${awning.back}))/scale,vec2(${awning.half},${awning.depth*.5})/scale,ceiling-.15,ceiling+.15,soft);
      ${wings.map(({center,length,post,jamb})=>`
      cover=max(cover,caster((roof-vec2(${center},${awning.edge}))/scale,vec2(${length*.5},${awning.overhang*.5})/scale,ceiling-.14,ceiling+.14,soft));
      ${[post,jamb].map(x=>`
      occlusion=max(occlusion,caster((roof-vec2(${x},${awning.front}))/scale,vec2(.12,.13)/scale,foot,ceiling,soft));`).join('')}`).join('')}
      occlusion=max(occlusion,.81*cover);
    }
    return vec2(1.-.68*occlusion,lamp);
  }
`;

export const quayWater = `
  ${quayLayout}
  float terminalReach(vec2 p) {
    return frameGap(p-vec2(0.,${(inner.back+outer.front)*.5}),vec2(${Math.max(...wharves.flatMap(r=>[Math.abs(r.start),r.start+r.count*pitch])).toFixed(3)},${(outer.front-inner.back)*.5}));
  }
  vec2 pile(vec2 local,vec4 row) {
    return abs(local)-vec2(${span},(row.w-row.z)*.5-${inset});
  }
  float bayGap(vec2 p,vec4 row) {
    vec4 cell=nearestBay(p,row);
    float gap=frameGap(pile(cell.xy,row),vec2(${toe}));
    float level=towpath(row,cell.w)?quayPose.x*${slip.level}:cell.z;
    float bottom=level-sqrt(quayPose.x)*${pad.drop+pad.height*.5};
    float mount=row.z<${turn}&&cell.w==${bridgeBay(inner,pontoon.x)}.?${span-pad.width}:${span};
    vec2 local=vec2(abs(cell.x)-mount,p.y-row.w+${pad.inset});
    return min(gap,max(bottom,frameGap(local,vec2(${pad.width*.5},${pad.depth*.5}))));
  }
  vec2 trestle(vec2 p) {
    return vec2(min(abs(p.x-(${fingers[0]})),abs(p.x-(${fingers[1]}))),abs(p.y-${turn}));
  }
  float landingGap(vec2 p) {
    float gap=min(bayGap(p,insideRow),bayGap(p,outsideRow));
    gap=min(gap,frameGap(trestle(p)-vec2(0.,${knots}),vec2(.415)));
    vec2 local=p-mooring;
    local.x=abs(local.x)-${spacing};
    return min(gap,frameGap(local,vec2(${pontoon.width*.5},${pontoon.depth*.5})));
  }
  float bayShadow(vec2 p,vec4 row) {
    vec4 cell=nearestBay(p-shadowDirection*(quayPose.x*${low+step}),row);
    cell.xy+=shadowDirection*(quayPose.x*${low+step}-cell.z);
    float halfDepth=(row.w-row.z)*.5;
    bool split=towpath(row,cell.w);
    float drop=split?${slip.depth}:0.;
    float rim=frameGap(cell.xy+vec2(0.,drop*.5),vec2(${pitch*.5},halfDepth-drop*.5));
    float well=frameGap(cell.xy+vec2(${-well},0.),vec2(${-well},.38*halfDepth));
    float soft=.19+cell.z*.088;
    float shade=1.-smoothstep(-soft,soft,max(rim,-well));
    if(split) {
      vec2 lip=cell.xy+shadowDirection*(cell.z-quayPose.x*${slip.level})-vec2(0.,halfDepth-.5*drop);
      shade=max(shade,1.-smoothstep(-soft,soft,frameGap(lip,vec2(${pitch*.5},.5*drop))));
    }
    vec2 site=nearestBay(p,row).xy;
    vec2 foot=pile(site,row)*mix(vec2(-1.),vec2(1.),step(vec2(0.),site));
    float pier=crossing(foot,-shadowDirection,vec2(${toe}),vec2(0.,cell.z)).y;
    return max(shade,pier*.76);
  }
  float bayLights(vec2 p,vec2 ray,vec4 row) {
    float lampHeight=sqrt(quayPose.x)*${mooringLight};
    float level=quayPose.x*${low+step}+lampHeight;
    vec4 cell=nearestBay(p+ray*level,row);
    float base=towpath(row,cell.w)?quayPose.x*${slip.level}:cell.z;
    vec2 d=cell.xy+ray*(base+lampHeight-level);
    vec2 lamp=vec2(abs(d.x)-${span},d.y-(row.w-row.z)*.5+railInset(row,cell.w));
    return 1./(1.+4.7*dot(lamp,lamp));
  }
  vec3 landingLightOnWater(vec3 color,vec2 p,vec2 ray,vec2 slope,float scatter) {
    vec2 q=p+.47*slope;
    float shade=max(bayShadow(q,insideRow),bayShadow(q,outsideRow));
    float floorLevel=${boarding}*quayPose.x;
    float rise=(q.x<${(fingers[0]+fingers[1])*.5}?${level(inner,bridgeBay(inner,fingers[0]))-boarding}:${level(inner,bridgeBay(inner,fingers[1]))-boarding})*quayPose.x;
    float outRise=${low-boarding}*quayPose.x;
    float run=${(outer.back-inner.front)/3};
    float ascent=clamp((${inner.front}+run+floorLevel*shadowDirection.y-q.y)/(run-rise*shadowDirection.y),0.,1.);
    float climb=clamp((q.y-(${outer.back}-run)-floorLevel*shadowDirection.y)/(run+outRise*shadowDirection.y),0.,1.);
    float height=floorLevel+rise*ascent+outRise*climb;
    vec2 shadow=trestle(q-height*shadowDirection);
    shade=max(shade,1.-smoothstep(-.56,.56,frameGap(shadow,vec2(${gangway*.5},${knots*2}))));
    vec2 local=q-mooring;
    float tide=local.x<0.?quayPose.y:quayPose.z;
    local.x=abs(local.x)-${spacing};
    float raft=frameGap(local-shadowDirection*(.61+tide),vec2(${pontoon.width*.5},${pontoon.depth*.5}));
    float flicker=bayLights(q,ray,insideRow)+bayLights(q,ray,outsideRow);
    vec2 point=q+ray*(1.44+tide)-mooring;
    point.x=abs(abs(point.x)-${spacing})-${bollard};
    flicker+=1./(1.+7.4*dot(point,point));
    vec2 strip=nearestBay(q+ray*height,q.y<${turn}?insideRow:outsideRow).xy;
    float paint=1.-smoothstep(.0,.71,abs(abs(strip.x)-${span}));
    float glass=1.-smoothstep(.01,1.76,landingGap(q+ray*.81));
    color=mix(color,vec3(.026,.075,.096)+paint*vec3(.21,.083,.026),glass*(.31+.18*scatter));
    color*=1.-.44*shade;
    color*=.41+.59*smoothstep(-.14,.28,raft);
    return color+amber*flicker*(.19+1.94*scatter);
  }
`;

export const quayFinish = `
        if(kind==${quay.oak}.) {
          float grain=texture2D(grit,vec2(v.x*1.32,v.z*.064)+origin.xz*.17).r;
          float wet=smoothstep(.59,.81,.41*stain.b+.59*chips.r);
          float nail=band(length(vec2(abs(v.x)-.18,abs(v.z)-dims.z*.5+.34)),.044,aa);
          float span=max(.0001,filterSize.x*dims.x);
          float caulk=clamp((.034+.5*span-delta.x)/span,0.,1.)-clamp((-.034+.5*span-delta.x)/span,0.,1.);
          bevel*=1.-caulk;
          pigment*=.68+.53*grain+.12*stain.b;
          pigment=mix(pigment,vec3(.019,.025,.027),max(nail,.94*caulk));
          vec2 taskLight=deckLight(p,aa);
          shade=taskLight.x*(.64+.36*smoothstep(.01,.35,edge));
          glow=amber*taskLight.y*(.58+.49*grain);
          polish=.073+wet*.29+.21*nail;
          wear*=.13;
        } else if(kind==${quay.pile}. || kind==${quay.fender}. || kind==${quay.pendant}.) {
          float waterline=.08*sin(clock*1.93+p.x*.71+p.z*.55)+.22*stain.g;
          float wet=1.-smoothstep(.03,.79,p.y-waterline);
          float growth=band(p.y-waterline,.105,aa);
          float rib=band(fract((v.x+v.z)*4.)-.5,.16,aa*4.);
          float buff=kind==${quay.pile}. ? 0. : rib*abs(n.z);
          float saddle=band(abs(local.y)-.38,.04,localAA.y);
          pigment=mix(pigment,vec3(.026,.137,.124),.55*wet);
          pigment*=1.-.45*buff;
          pigment=mix(pigment,vec3(.44,.291,.135),.71*saddle);
          glow=vec3(.021,.089,.094)*wet*chips.g+amber*.046*growth;
          shade=.44+.56*smoothstep(.13,1.53,p.y);
          polish=.08+.51*wet+.22*buff;
          wear*=.41+.57*growth;
        } else if(kind==${quay.line}.) {
          float turns=sin(42.*v.x+6.*atan(local.y,local.z));
          pigment*=.87+.25*turns*(1.-smoothstep(.03,.16,aa));
          polish=.041;
          wear*=.13;
        } else if(kind==${quay.garage}.) {
          float across=abs(v.z)-2.83;
          float height=v.y+dims.y*.5;
          float gate=(1.-smoothstep(1.94,2.12,abs(across)))*abs(n.x);
          float door=gate*(1.-smoothstep(.69,.76,local.y+.5));
          float slat=band(fract(height*3.)-.5,.064,aa*3.);
          float stop=band(abs(across)-1.84,.13,aa);
          float curb=band(fract(height*.88+v.z)-.5,.22,aa);
          pigment=mix(pigment,vec3(.089,.13,.158)*(.85-.39*slat),door);
          pigment=mix(pigment,mix(vec3(.057,.061,.058),vec3(.9,.46,.07),curb),stop*door);
          float clerestory=band(local.y-.31,.061,localAA.y)*gate;
          glow=amber*(clerestory*(.45+.49*band(fract(v.z*1.3)-.5,.39,aa))+.19*gate*max(0.,local.y));
          shade=.26+.74*smoothstep(.0,1.64,height);
        } else if(kind==${quay.nosing}.) {
          float caution=band(fract((v.x+v.y+v.z)*.91)-.5,.22,aa);
          pigment=mix(pigment,vec3(.036,.052,.054),caution*(1.-abs(n.y)));
          wear*=.54;
        } else if(kind==${quay.enamel}.) {
          polish=.26;
          wear*=.17+.64*bevel;
          shade=.62+.38*smoothstep(.0,.25,v.y+dims.y*.5);
        }
`;
