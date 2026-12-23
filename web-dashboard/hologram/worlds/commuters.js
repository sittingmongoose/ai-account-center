import { add, clamp, cross, curve, ease, kinds, mix, modeller, oval, parts, steps, tau, unit, weaves } from './figure-forms.js';

const {wrap,left,right,head,swing,carry,ground}=parts;
const rest=.09, hip=.88, throat=1.4, ribs=8;
const grip=[.16,1.19,.25], crown=[.085,2.16,.13];
const night=[.02,.024,.036], leather=[.06,.026,.012], steel=[.32,.35,.4];
const wool=kinds.cloth, checked=kinds.cloth+16*weaves.check;

const wardrobe=[
  {coat:[.42,.21,.055],hem:.52,cover:[.55,.3,.05],hair:[.03,.016,.011],skin:[.55,.29,.18],trousers:night,scarf:[.62,.56,.48],hat:false},
  {coat:[.035,.075,.18],hem:.62,cover:[.05,.15,.42],hair:[.016,.012,.012],skin:[.5,.25,.14],trousers:[.06,.062,.075],scarf:[.4,.05,.04],hat:true},
  {coat:[.3,.035,.03],hem:.42,cover:[.5,.055,.04],hair:[.075,.03,.014],skin:[.6,.36,.25],trousers:[.03,.022,.028],scarf:[.7,.6,.45],hat:false},
  {coat:[.045,.17,.17],hem:.48,cover:[.03,.26,.27],hair:[.016,.012,.012],skin:[.56,.31,.2],trousers:night,scarf:[.75,.44,.1],hat:false},
  {coat:[.17,.13,.1],hem:.58,cover:[.42,.03,.09],hair:[.12,.11,.105],skin:[.5,.27,.17],trousers:[.045,.04,.045],scarf:[.09,.14,.3],hat:true},
  {coat:[.52,.42,.3],hem:.46,cover:[.03,.24,.22],hair:[.05,.022,.012],skin:[.6,.36,.25],trousers:[.1,.05,.03],scarf:[.35,.04,.08],hat:false},
  {coat:[.05,.052,.065],hem:.56,cover:[.6,.27,.045],hair:[.016,.012,.012],skin:[.52,.28,.17],trousers:[.05,.052,.065],scarf:[.6,.6,.58],hat:true},
];

function commuter(m,{coat,hem,cover,hair,skin,trousers,scarf,hat}) {
  const striding=y=>{ const fall=clamp((hip-y)/(hip-.1)); return fall*mix(fall,1,.45); };
  for(const side of [1,-1]) {
    const region=side>0 ? left : right, x=side*rest;
    m.tube([[x,.05,-.03],[x*.95,.46,.005],[x*.8,.9,0]],[[0,.052,.06],[.5,.062,.072],[1,.08,.09]],4,2,(u,v,p)=>({part:[region,striding(p[1]),0],ink:trousers,kind:wool,at:[u,v]}));
    const last=curve([[-.1,.03,.05],[-.05,.046,.085],[.06,.046,.066],[.17,.022,.024]]);
    m.sheet(4,[-.1,-.05,.06,.17],(u,z)=>{ const [w,h]=last(z), [a,b]=oval((u+.125)*tau,w*1.2,h*.6); return [x+a,h/2+b*.83,z]; },{part:[region,1,0],ink:leather,kind:kinds.lacquer});
  }
  const body=curve([[hem,.21,.18,-.01],[.72,.186,.158,-.004],[.98,.158,.128,0],[1.18,.19,.138,.004],[1.33,.19,.112,0],[1.42,.09,.075,-.004]]);
  m.sheet(steps(8,0,tau),[hem,.78,1,1.2,1.33,1.42],(a,y)=>{ const [w,d,z]=body(y), [px,pz]=oval(a,w,d,2.3); return [px,y,pz+z]; },(a,y)=>({part:[wrap,0,0],ink:coat,edge:scarf,kind:wool,at:[a*.17,y]}));
  m.sheet(5,[1.37,1.48],(u,y)=>{ const [px,pz]=oval(u*tau,y<1.4 ? .108 : .074,y<1.4 ? .106 : .078); return [px,y,pz+.006]; },(u,y)=>({part:[wrap,0,0],ink:scarf,edge:coat,kind:checked,at:[u*.5,y]}));
  const arm=(side,elbow,wrist,part)=>{
    m.tube([[side*.125,1.33,-.004],elbow,wrist],[[0,.05],[.5,.062],[1,.05]],5,2,(u,v)=>({part:part(v),ink:coat,edge:scarf,kind:wool,at:[u*.3,v*.5]}));
    m.blob(add(wrist,[-side*.004,.004,.03]),[.036,.044,.042],4,3,{part:part(1),ink:leather,kind:wool});
  };
  arm(1,[.25,1.1,.02],[.168,1.17,.2],v=>[carry,ease(.1,1,v),0]);
  arm(-1,[-.235,1.08,-.03],[-.235,.84,.05],v=>[swing,ease(.05,.8,v),0]);
  const skull=curve([[0,.03,.04],[.25,.066,.08],[.6,.083,.1],[1,.05,.06]]);
  m.sheet(7,[0,.25,.6,1],(u,v)=>{ const [w,d]=skull(v), [px,pz]=oval(u*tau,w,d); return [px,1.465+.22*v,pz+.022-.008*v]; },(u,v)=>({part:[head,1,0],ink:Math.cos(u*tau)<-.1 && v>.2 ? hair : skin,kind:kinds.skin,at:[u,v]}));
  const felt=curve([[0,.145,.162],[.04,.1,.118],[.7,.086,.104],[1,.004,.03]]), locks=curve([[0,.092,.11],[.6,.092,.108],[1,.004,.006]]);
  m.sheet(7,hat ? [0,.04,.7,1] : [0,.6,1],(u,v)=>{
    const a=u*tau, [w,d]=(hat ? felt : locks)(v), [px,pz]=oval(a,w,d), front=Math.cos(a);
    return hat ? [px,1.645+.13*Math.min(v,.86)-(v ? 0 : .012*front),pz+.014] : [px,mix(mix(1.51,1.66,ease(.1,.6,front)),1.738,v),pz+.002];
  },(u,v)=>({part:[head,1,0],ink:hat ? coat.map(c=>c*.6) : hair,edge:scarf,kind:hat ? wool : kinds.hair,at:[u*tau,v]}));
  const axis=unit(add(crown,grip,-1)), x=unit(cross([0,0,1],axis)), z=cross(x,axis), part=[carry,1,0];
  const spot=(a,r,h)=>add(add(add(crown,x,r*Math.sin(a)),z,r*Math.cos(a)),axis,h);
  const canopy=under=>(i,t)=>spot(i*Math.PI/ribs,.64*t*(i%2 ? .955 : 1),-.27*t*t-(i%2 ? 0 : .012*t)-under);
  m.sheet(steps(ribs*2,0,ribs*2),[0,.55,1],canopy(0),(i,t)=>({part,ink:cover,kind:kinds.nylon,at:[i/2,t]}),axis);
  m.sheet(steps(ribs,0,ribs*2),[1,0],canopy(.02),(i,t)=>({part,ink:cover.map(c=>c*.45),kind:kinds.nylon,at:[i/2,t]}),axis.map(v=>-v));
  m.sheet(3,[-1.02,.05],(u,h)=>spot(u*tau,.011,h),{part,ink:steel,kind:kinds.lacquer});
}

export const commuters={
  hinges:[[...grip,-1]],
  embers:[[0,0,0,0]],
  hip,rest,throat,reach:.3,
  build(THREE,count) {
    const m=modeller();
    for(let i=0;i<count;i++) {
      m.sheet([-1,1],[-1,1],(x,z)=>[x*1.3,.009,z*1.7],{part:[ground,0,0],ink:night,kind:kinds.ground},[0,1,0]);
      commuter(m,wardrobe[i%wardrobe.length]);
      m.next();
    }
    return m.geometry(THREE);
  },
};
