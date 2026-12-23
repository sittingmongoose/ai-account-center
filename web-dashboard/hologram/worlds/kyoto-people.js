import { add, bump, clamp, cross, curve, dot, ease, kinds, mix, modeller, oval, parts, spline, steps, tau, unit, weaves } from './figure-forms.js';

const {hang,wrap,left,right,head,swing,carry,ground}=parts;
const cloth=(weave=0)=>kinds.cloth+16*weave;

const white=[.62,.6,.56], ink=[.012,.012,.017], jet=[.014,.011,.012], gold=[.72,.41,.085], wood=[.19,.08,.028], cypress=[.36,.2,.09];
const rest=.062, hip=.86, throat=1.375, nape=1.356;

const figures={
  slender:curve([[.09,.118,.114,.006],[.3,.128,.118,.004],[.55,.144,.122,0],[.8,.164,.128,-.006],[.93,.152,.12,-.004],[1.05,.143,.112,0],
    [1.17,.147,.114,.003],[1.235,.158,.107,.001],[1.28,.152,.096,-.004],[1.315,.126,.084,-.009],[1.345,.09,.072,-.013],[1.37,.062,.06,-.014],[1.4,.047,.05,-.012]]),
  sturdy:curve([[.09,.142,.132,.004],[.3,.15,.136,.002],[.55,.16,.14,0],[.8,.173,.143,0],[.93,.171,.14,.005],[1.05,.171,.139,.01],
    [1.17,.186,.136,.007],[1.24,.198,.127,.002],[1.29,.187,.111,-.004],[1.325,.153,.095,-.009],[1.352,.107,.08,-.013],[1.376,.072,.067,-.014],[1.4,.054,.054,-.012]]),
};

function garment(figure,ease=0) {
  return (a,y,lift=0)=>{
    const [w,d,z]=figure(y), [x,f]=oval(a,w+ease,d+ease,2.2), out=[Math.sin(a),Math.cos(a)];
    return [x+lift*out[0],y,z+f+lift*out[1]];
  };
}

function frame(body,a,y) {
  const p=body(a,y), da=add(body(a+1e-3,y),p,-1).map(v=>v*1e3), dy=add(body(a,y+1e-3),p,-1).map(v=>v*1e3);
  return {p,da,dy,n:unit(cross(da,dy))};
}

function nearest(body,a,y,goal) {
  for(let i=0;i<5;i++) {
    const {p,da,dy}=frame(body,a,y), r=add(goal,p,-1);
    const A=dot(da,da), B=dot(da,dy), C=dot(dy,dy), E=dot(da,r), F=dot(dy,r), D=A*C-B*B+1e-9;
    a+=clamp((E*C-F*B)/D,-.3,.3);
    y=Math.min(1.39,y+clamp((F*A-E*B)/D,-.03,.03));
  }
  return [a,y];
}

function tailor(m,body) {
  const still=[wrap,0,0];

  function strip(path,{wide,lift=.005,over:above=0,count=12,ink:dye,edge,weave=0,away=()=>0}) {
    const route=spline(path);
    const seat=(s,v,height)=>{
      const [a,y]=route(v), [a0,y0]=route(Math.max(0,v-.01)), [a1,y1]=route(Math.min(1,v+.01));
      const {p,n}=frame(body,a,y), along=unit(add(body(a1,y1),body(a0,y0),-1));
      const out=unit(add(n,along,-dot(n,along))), over=cross(along,out);
      const under=frame(body,...nearest(body,a,y,add(p,over,s*wide)));
      return {point:add(add(under.p,under.n,height+above*ease(.8,.4,a)),[0,0,-1],away(a)),out:under.n,over};
    };
    const paint=(s,v)=>({part:still,ink:dye,edge,kind:cloth(weave),at:[s*wide,v*.6]});
    m.sheet([-1,0,1],count,(s,v)=>seat(s,v,lift).point,paint,seat(0,.5,0).out);
    for(const side of [-1,1]) m.sheet([0,1],count,(h,v)=>seat(side,v,mix(lift-.012,lift,h)).point,(h,v)=>paint(side,v),seat(side,.5,0).over.map(c=>c*side));
  }

  function skirt({hem,top,flare=0,ink:dye,edge,weave,lining=edge,pleats=0}) {
    const rows=[hem+.09,hem+.025,hem,.2,.33,.47,.62,.76,top].filter((y,i)=>i<3 || y>hem+.04), last=rows.length-1;
    const overlap=pleats ? 0 : .5, columns=pleats ? pleats*3 : 26;
    const pleat=a=>{
      const s=(a/tau*pleats+100)%1;
      return s<.7 ? s/.7-.5 : (1-s)/.3-.5;
    };
    m.sheet(steps(columns,-overlap,tau+overlap*.9),rows.map((_,i)=>i),(a,row)=>{
      const y=rows[row], low=ease(.66,.08,y);
      if(row===0) return [0,y,0];
      const under=ease(-overlap+.32,-overlap,a)*!pleats;
      const over=pleats ? 0 : mix(.014,0,ease(.35,1.3,a))-.004*ease(5,6,a);
      const fold=pleats ? pleat(a)*mix(.008,.034,low) : low*(.009*Math.sin(5*a+1.1)+.005*Math.sin(9*a+2.6));
      return body(a+under*low*.2,y,over+under*low*.02+fold+(row===1 ? -.028 : 0)+flare*ease(top,hem,y));
    },(a,row)=>({part:still,ink:row<2 ? lining.map(c=>c*.4) : dye,edge,kind:cloth(weave),at:[a*.15,rows[row]]}));
  }

  function bodice({from,ink:dye,edge,weave,neckline,span=tau/2,columns=20}) {
    m.sheet(steps(columns,-span,span),steps(4),(a,v)=>body(a,mix(from,neckline(a),v),v===1 ? -.004 : 0),
      (a,v,p)=>({part:still,ink:dye,edge,kind:cloth(weave),at:[a*.15,p[1]]}));
  }

  function band({low,high,lift,ink:dye,edge,weave,rows=4,columns=24}) {
    const lips=rows===4 ? [[low,-.004],[low+.004,lift],[mix(low,high,.5),lift+.007],[high-.004,lift],[high,-.004]] : [[low,-.004],[mix(low,high,.5),lift],[high,-.004]];
    m.sheet(steps(columns,0,tau),lips.map((_,i)=>i),(a,i)=>body(a,...lips[i]),(a,i)=>({part:still,ink:dye,edge,kind:cloth(weave),at:[a*.15,lips[i][0]]}));
  }

  function collars(path,shades,{away}={}) {
    shades.forEach(({wide,shift,ink:dye,edge,weave},layer)=>{
      const seen=layer===shades.length-1 ? path : path.slice(0,-2);
      for(const side of [-1,1]) strip(seen.map(([a,y])=>[side*a,y+shift]),{wide,lift:.004+.0075*layer,over:side>0 ? .004 : 0,ink:dye,edge,weave,away});
    });
  }

  function sleeve({side,shoulder,elbow,wrist,drop,room=.05,pouch=.026,ink:dye,edge,weave,lining,region=swing}) {
    const bend=.46, at=v=>v.map((x,i)=>i===0 ? side*x : x);
    const S=at(shoulder), E=at(elbow), W=at(wrist);
    const C=E.map((e,i)=>(e-(1-bend)**2*S[i]-bend*bend*W[i])/(2*bend*(1-bend)));
    const arm=t=>S.map((s,i)=>(1-t)**2*s+2*t*(1-t)*C[i]+t*t*W[i]);
    const travelled=steps(40).reduce((list,t,i,all)=>{
      const [x,,z]=arm(t), [px,,pz]=arm(all[Math.max(0,i-1)]);
      return [...list,(list.at(-1)??0)+Math.hypot(x-px,z-pz)];
    },[]);
    const reach=curve([[0,.13],[.2,.19],[.46,drop*.86],[.7,drop],[1,drop*.97]]);
    const spread=curve([[0,.036,.04],[.2,.062,.05],[.46,room+.01,pouch+.014],[.75,room,pouch],[1,room-.004,pouch]]);
    const place=(u,t,shrink=0)=>{
      const p=arm(t), dir=unit(add(arm(Math.min(1,t+.02)),arm(Math.max(0,t-.02)),-1).map((v,i)=>i===1 ? 0 : v)), across=[dir[2],0,-dir[0]];
      const [thick,low]=spread(t), top=p[1]+thick*.92-shrink, bottom=p[1]-reach(t)[0]+shrink;
      const [s,c]=oval(u*tau,1,1,3), y=mix(bottom,top,(c+1)/2), h=(y-bottom)/(top-bottom), sag=1-h;
      const fold=1+.3*Math.sin(Math.PI*h)*ease(.3,.7,t)+.16*Math.sin(h*9+t*7)*sag*ease(.2,.5,t);
      const point=add(add([p[0],y,p[2]],across,s*Math.max(.004,mix(low,thick,ease(.45,1,h))-shrink*.7)*fold),dir,-.03*sag*sag*t);
      return {point,sag:clamp((p[1]-y)/.45),rise:y-(t<bend ? E[1]-reach(bend)[0] : bottom)};
    };
    const rows=[0,.1,.22,.34,.46,.58,.72,.86,1,1.1,1.2,1.3];
    const seat=v=>v<=1 ? [v,0] : [[1,.012],[.93,.014],[.74,.016]][Math.round((v-1)*10)-1];
    m.sheet(14,rows,(u,v)=>place(u,...seat(v)).point,(u,v)=>{
      const [t,shrink]=seat(v), {sag,rise}=place(u,t,shrink);
      return {part:[region,ease(.12,1,t),sag],ink:v>1.15 ? lining.map(c=>c*(v>1.25 ? .12 : .6)) : v>1 ? lining : dye,edge,kind:cloth(v>1 ? 0 : weave),at:[.7+travelled[Math.round(t*40)],rise]};
    });
    return arm;
  }

  return {strip,skirt,bodice,band,collars,sleeve};
}

function ribbon(m,points,{wide,thick=.006,count,ink:dye,edge,weave=0,outward,part,at}) {
  const path=spline(points), corners=[[-1,0],[-.86,1],[.86,1],[1,0],[0,-1],[-1,0]];
  m.sheet(corners.map((_,i)=>i),count,(i,v)=>{
    const p=path(v), t=unit(add(path(Math.min(1,v+.02)),path(Math.max(0,v-.02)),-1)), w=unit(cross(outward,t)), [over,depth]=corners[i];
    return add(add(p,w,over*wide),unit(cross(t,w)),depth*thick);
  },(i,v)=>({part:part(v),ink:dye,edge,kind:cloth(weave),at:at(corners[i][0]*wide,v)}));
}

function hand(m,{side,grip,axis,arm,ink:dye,region}) {
  const up=unit(axis), from=arm(1), away=unit(add(add(grip,from,-1),up,-dot(add(grip,from,-1),up))), across=unit(cross(up,away));
  m.tube([arm(.78),from,add(grip,away,-.016)],[[0,.03],[.55,.0235],[1,.019]],7,3,(u,v)=>({part:[region,mix(ease(.12,1,.78),1,v),0],ink:dye,edge:dye,kind:kinds.skin}));
  m.sheet(9,[-1,-.94,-.66,-.4,-.1,.2,.5,.8,1],(u,v)=>{
    const round=Math.abs(v)===1 ? .25 : v<-.9 ? .8 : 1-.16*ease(.4,.8,v), knuckle=1+.07*Math.cos(v*tau*2);
    const [a,b]=oval(u*tau,.0225*round*knuckle,.0275*round*knuckle,2.4);
    return add(add(add(grip,up,v*.04),across,a),away,b-.001);
  },(u,v)=>({part:[region,1,0],ink:dye,edge:dye,kind:kinds.skin+16,at:[u*tau,v*2+.5]}));
  const root=add(add(add(grip,up,.02),across,-side*.019),away,-.016);
  m.tube([root,add(add(root,up,.018),away,.018),add(add(add(root,up,.014),away,.037),across,side*.015)],[[0,.0105],[.6,.0095],[1,.0055]],5,3,{part:[region,1,0],ink:dye,edge:dye,kind:kinds.skin});
}

function wagasa(m,{grip,crown,radius,rise,ink:dye,edge,weave,cap=ink}) {
  const ribs=18, columns=ribs*2, part=[carry,1,0];
  const axis=unit(add(crown,grip,-1)), x=unit(cross([0,0,1],axis)), z=cross(x,axis), length=Math.hypot(...add(crown,grip,-1));
  const spot=(a,r,h)=>add(add(add(crown,x,r*Math.sin(a)),z,r*Math.cos(a)),axis,h);
  const roof=t=>-rise*(.86*t+.14*t*t);
  const shell=(i,t,under)=>{
    const dip=i%2*t*t;
    return spot(i*tau/columns,radius*t*(1-.024*dip),roof(t)-.017*dip-under);
  };
  const paint=(i,t)=>({part,ink:dye,edge,kind:kinds.paper+16*weave,at:[i/2,t]});
  const round=steps(columns,0,columns);
  m.sheet(round,[0,.1,.4,.7,1],(i,t)=>shell(i,t,0),paint,axis);
  m.sheet(round,[1,2],(i,t)=>shell(i,1,t>1 ? .013 : 0),i=>({...paint(i,1),ink:edge}));
  m.sheet(round,[1,.55,.06],(i,t)=>shell(i,t,.013),(i,t)=>({...paint(i,t),at:[i/2,t+2]}),axis.map(v=>-v));
  const bamboo={part,ink:[.3,.15,.05],edge:wood,kind:kinds.lacquer};
  for(let i=0;i<ribs;i++) {
    const a=i*tau/ribs;
    m.sheet([-1,1],[0,1],(s,t)=>{ const r=mix(.024,radius*.55,t); return spot(a+s*.0042/r,r,mix(-.3,roof(.55)-.019,t)); },bamboo,axis.map(v=>-v));
  }
  m.sheet(8,2,(u,v)=>spot(u*tau,.027-.004*v,-.33+.052*v),bamboo);
  const shaft=curve([[0,.0115],[.18,.0115],[.2,.0088],[1,.0088]]);
  m.sheet(7,[0,.18,.2,1],(u,v)=>spot(u*tau,shaft(v)[0],mix(-length-.17,0,v)),(u,v)=>({part,ink:v<.19 ? ink : wood,edge:wood,kind:kinds.lacquer}));
  const top=curve([[0,.085],[.24,.076],[.45,.04],[.62,.022],[.82,.019],[1,.002]]);
  m.sheet(12,[0,.24,.45,.62,.82,1],(u,v)=>spot(u*tau,top(v)[0],mix(roof(.12)-.002,.062,v)),(u,v)=>({part,ink:v>.7 ? gold : cap,edge:cap,kind:v>.7 ? kinds.gold : kinds.lacquer}));
}

function footwear(m,{style,sock=white,strap,sole}) {
  const base=style==='geta' ? .066 : .043;
  const foot=curve([[-.09,.012,.05],[-.074,.027,.07],[-.03,.031,.08],[.02,.032,.058],[.065,.0355,.04],[.1,.027,.029],[.117,.007,.014]]);
  for(const side of [1,-1]) {
    const x=side*rest, part=[side>0 ? left : right,1,0];
    m.sheet(9,[-.09,-.074,-.03,.02,.065,.1,.117],(u,z)=>{
      const [w,h]=foot(z), [a,b]=oval(u*tau,w,h/2,2.3);
      const split=.013*bump(a*side+.009,.006)*ease(.06,.1,z)*ease(-.2,.6,b/h);
      return [x+a-side*.004*ease(0,.1,z),base+h/2+b-split,z];
    },{part,ink:sock,edge:sock,kind:cloth()});
    m.tube([[x,base+.055,-.05],[x,base+.13,-.045],[x*.95,.5,0]],[[0,.031],[.35,.029],[1,.048]],8,2,(u,v,p)=>({
      part:[part[0],1-ease(.16,.6,p[1])*.62,0],ink:p[1]<.3 ? sock : ink,edge:sock,kind:cloth()}));
    const plan=(a,grow)=>{
      const [w,l]=oval(a,.045+grow,.123+grow,2.7);
      return [x+w*(1+.12*ease(-.05,.08,l))-side*.003,l+.012];
    };
    const low=style==='geta' ? base-.021 : .001;
    m.sheet(12,[0,1,2,3,4],(u,row)=>{
      const [px,pz]=plan(u*tau,row===3 ? -.004 : 0);
      return row===0 ? [x,low,.012] : row===4 ? [x,base+.001,.012] : [px,row===1 ? low : row===2 ? base-.005 : base,pz];
    },(u,row)=>({part,ink:row<2 && style!=='geta' ? sole.map(c=>c*.45) : sole,edge:sole,kind:kinds.lacquer}));
    if(style==='geta') for(const z of [-.045,.084]) m.sheet(8,[0,1,2],(u,row)=>{
      const [w,d]=oval(u*tau,.043,.011,6);
      return row===2 ? [x,.001,z] : [x+w,row ? .002 : base-.018,z+d];
    },{part,ink:sole.map(c=>c*.7),edge:sole,kind:kinds.lacquer});
    for(const s of [-1,1]) m.tube([[x+side*.006,base+.034,.078],[x+s*.024,base+.062,.03],[x+s*.035,base+.031,-.016]],
      [[0,.006],[.5,.0085],[1,.0065]],4,4,{part,ink:strap,edge:strap,kind:cloth()});
  }
}

const skull=curve([[-.06,.02,.05,-.02],[0,.028,.078,-.004],[.06,.041,.085,-.018],[.14,.0535,.085,-.044],[.24,.0628,.083,-.064],[.36,.0695,.081,-.078],[.48,.0732,.082,-.088],
  [.6,.0752,.085,-.095],[.72,.0738,.083,-.097],[.84,.0643,.071,-.087],[.94,.044,.05,-.064],[1,.004,.006,-.008]]);

function headOn(m,at,{ink:dye,edge,makeup,tall=.224,wide=1,jaw=1,brow=0,soft=1,tilt=.04,ears=true}) {
  const part=[head,1,0], [cx,cy,cz]=at, c=Math.cos(tilt), s=Math.sin(tilt);
  const seat=([x,y,z])=>[cx+x,cy+y*c-z*s,cz+z*c+y*s];
  const crown=(a,h,lift=0)=>{
    const [w,f,b]=skull(h), square=wide*(h<.3 ? mix(jaw,1,ease(0,.34,h)) : 1), forward=Math.cos(a);
    const [x,z]=oval(a,(w+lift)*square,(forward>0 ? f : -b)+lift,forward>0 ? 2.25 : 2.1);
    return [x,h*tall,z];
  };
  const relief=(x,h)=>{
    const u=Math.abs(x);
    let z=soft*(ease(.6,.35,h)*ease(.285,.335,h)*.018*bump(x,.0075+.005*ease(.5,.34,h))+.003*bump(h-.33,.035)*bump(u-.0095,.0055));
    z+=soft*.0035*bump(h-.52,.08)*bump(x,.008);
    z-=.0082*bump(h-.535,.05)*bump(u-.03,.0155);
    z+=.0038*bump(h-.525,.026)*bump(u-.03,.0115);
    z+=(.0018*soft+brow)*bump(h-.625,.028)*bump(u-.026,.02);
    z+=.0036*bump(h-.4,.075)*bump(u-.04,.019);
    z+=(.004*bump(h-.215,.018)+.0044*bump(h-.178,.018))*bump(x,.0165);
    z-=.003*bump(h-.125,.02)*bump(x,.022)+.002*bump(h-.197,.008)*bump(x,.018);
    return z+.0032*bump(h-.06,.04)*bump(x,.02);
  };
  const columns=[-Math.PI,-2.35,-1.7,-1.25,-.92,-.66,-.46,-.3,-.18,-.085,0,.085,.18,.3,.46,.66,.92,1.25,1.7,2.35,Math.PI];
  m.sheet(columns,[-.06,0,.06,.125,.178,.215,.27,.325,.37,.43,.485,.535,.585,.64,.74,.84],(a,h)=>{
    const p=crown(a,h);
    if(Math.abs(a)<1.6) p[2]+=relief(p[0],h);
    return seat(p);
  },(a,h)=>({part,ink:dye,edge,kind:kinds.face+16*makeup,at:[Math.abs(a)>1.6 ? 2*Math.sign(a) : crown(a,h)[0]/.0745,h]}));
  if(ears) for(const side of [-1,1]) m.sheet(7,[0,.35,1],(u,v)=>{
    const [a,b]=oval(u*tau,.017*(1-.62*v),.03*(1-.45*v),2.1);
    return seat([side*(.0735*wide+.011*Math.sin(v*2.2)),.47*tall+b+.002*v,-.012+a-.006*v]);
  },(u,v)=>({part,ink:dye.map(k=>k*(v===1 ? .5 : .85)),edge,kind:kinds.skin}));
  return {crown,seat,part,tall};
}

function hairCap(m,{crown,seat,part,tall},{line,thick,ink:dye,top=1.045,columns=22,rows=7,shape=()=>0}) {
  m.sheet(steps(columns,-Math.PI,Math.PI),steps(rows),(a,v)=>{
    const h=mix(line(a),1,v*(1.35-.35*v)), lift=v===0 ? -.004 : thick*ease(-.05,.3,v)+shape(a,h), rise=ease(.62,1,h);
    const p=crown(a,h,lift*(1-rise));
    p[1]+=(top-1)*tall*rise+lift*rise;
    return seat(p);
  },(a,v)=>({part,ink:dye,edge:dye,kind:kinds.hair,at:[a,v]}));
}

function nihongami(m,face) {
  const {seat,part}=face;
  const roll=(c,r,n,k,warp=p=>p)=>m.blob([0,0,0],r,n,k,(u,v)=>({part,ink:jet,edge:jet,kind:kinds.hair,at:[u*tau,v]}),p=>seat(add(c,warp(p))));
  hairCap(m,face,{line:a=>mix(.79,.26,ease(.72,1.15,Math.abs(a)))-.1*ease(1.8,2.6,Math.abs(a)),thick:.02,ink:jet,top:1.09});
  roll([0,.192,.05],[.064,.029,.034],12,6,([x,y,z])=>[x,y-x*x*4.6,z-x*x*3]);
  for(const s of [-1,1]) roll([s*.083,.1,-.018],[.032,.056,.055],10,6,([x,y,z])=>[x+s*.005*Math.cos(y*20),y+z*.16,z*1.04]);
  roll([0,.058,-.112],[.056,.054,.036],10,6,([x,y,z])=>[x*(1-3*Math.max(0,y)),y,z-.012*Math.cos(y*24)]);
  roll([0,.247,-.032],[.052,.037,.062],12,7,([x,y,z])=>[x*(1+.5*bump(z+.035,.03)),y+.012*Math.cos(z*30),z]);
  const knot=z=>{ const e=Math.sqrt(1-(z/.062)**2); return [.052*e*(1+.5*bump(z+.035,.03)),.037*e,.247+.012*Math.cos(z*30)]; };
  m.sheet(12,2,(u,v)=>{ const z=mix(.044,.012,v), [w,h,c]=knot(z), [x,y]=oval(u*tau,w+.004,h+.004); return seat([x,c+y,z-.032]); },(u,v)=>({part,ink:[.5,.025,.03],edge:white,kind:cloth(weaves.komon),at:[u*.2,v*.05]}));
  for(const [x,y,z,r,dye] of [[.106,.166,.02,.019,[.66,.16,.2]],[.112,.139,.034,.016,white],[.108,.146,0,.015,[.7,.08,.1]]]) m.sheet(10,[0,.55,1],(u,v)=>{
    const a=u*tau, k=r*v*(1+.16*Math.cos(5*a));
    return seat([x+.012*(1-v)-.2*k*Math.cos(a),y+k*Math.sin(a),z+k*Math.cos(a)]);
  },(u,v)=>({part,ink:v===0 ? gold : dye,edge:dye,kind:cloth()}));
  for(let i=0;i<3;i++) m.tube([seat([.114,.127,.03-.012*i]),seat([.117,.099,.032-.013*i]),seat([.116,.069,.034-.014*i])],[[0,.003],[.5,.0052],[1,.004]],4,4,(u,v)=>({part,ink:v>.45 && v<.8 ? white : [.66,.16,.2],edge:white,kind:cloth()}));
  m.tube([[-.1,.188,-.005],[-.065,.2,-.012],[-.03,.214,-.02]].map(seat),[[0,.0022],[1,.0028]],4,1,{part,ink:gold,edge:gold,kind:kinds.gold});
  m.blob([0,0,0],[.0105,.0105,.0105],7,4,{part,ink:[.56,.035,.028],edge:gold,kind:kinds.lacquer},p=>seat(add([-.106,.187,-.003],p)));
  m.sheet(8,2,(u,v)=>{ const a=mix(-1.1,1.1,u); return seat([.052*Math.sin(a),.227+.022*Math.cos(a)*v+.004,.05-.022*v]); },{part,ink:gold.map(c=>c*.55),edge:gold,kind:kinds.gold});
}

function lowBun(m,face) {
  const {seat,part}=face, brown=[.026,.014,.011];
  hairCap(m,face,{line:a=>{
    const s=Math.abs(a);
    return mix(.8+.05*bump(a-.22,.3),.42,ease(.55,1.2,s))-.22*ease(1.7,2.5,s);
  },thick:.015,ink:brown,columns:24,shape:(a,h)=>.007*ease(.5,.75,h)-.006*bump(a-.22,.1)*ease(.7,.86,h)});
  m.blob([0,0,0],[.049,.042,.04],12,7,(u,v)=>({part,ink:brown,edge:brown,kind:kinds.hair,at:[u*tau,v]}),p=>seat(add([0,.06,-.113],[p[0]*(1+.1*Math.sin(p[1]*70)),p[1],p[2]])));
  m.tube([[.075,.098,-.126],[0,.076,-.15],[-.06,.056,-.14]].map(seat),[[0,.0034],[1,.0022]],4,3,{part,ink:gold,edge:gold,kind:kinds.gold});
  m.blob([0,0,0],[.013,.013,.013],8,5,{part,ink:[.05,.33,.27],edge:gold,kind:kinds.lacquer},p=>seat(add([.08,.1,-.125],p)));
}

const barbered=(low,wave=0)=>a=>{
  const s=Math.abs(a);
  return mix(low+wave*(.018*Math.sin(a*15)+.012*Math.sin(a*27+1)),.5,ease(.75,1.05,s))-.05*ease(1.05,1.25,s)-.19*ease(1.5,2.4,s);
};

function shortCrop(m,face) {
  hairCap(m,face,{line:barbered(.79,1),thick:.013,ink:[.02,.014,.012],top:1.03,columns:28,rows:7,shape:(a,h)=>ease(.6,.8,h)*(1-ease(.82,1,h))*(.011+.004*Math.sin(a*9+h*14))*(1+.6*Math.cos(a))});
}

function fedora(m,face,dye,trim) {
  const {seat,part,tall}=face, base=.78*tall;
  hairCap(m,face,{line:barbered(.8),thick:.011,ink:[.15,.14,.135],top:1,rows:5});
  const felt=shade=>({part,ink:shade,edge:trim,kind:cloth()});
  m.sheet(26,[0,1,2,3],(u,row)=>{
    const a=u*tau, t=row===1 || row===2 ? 1 : 0, [x,z]=oval(a,mix(.087,.136,t),mix(.105,.16,t),2.1);
    return seat([x,base+t*(.02*Math.sin(a)**2-.014*Math.max(0,Math.cos(a))+.006*Math.max(0,-Math.cos(a)))-(row>1 ? .008 : 0),z-.008]);
  },felt(dye));
  const shape=curve([[0,.086,.104],[.3,.085,.103],[.62,.079,.097],[.85,.068,.086],[.97,.05,.066],[1,.03,.044]]);
  m.sheet(22,[0,.06,.3,.33,.62,.85,.97,1.1],(u,t)=>{
    const a=u*tau, [w,d]=shape(Math.min(1,t)), [x,z]=t>1 ? [0,oval(a,w,d*.8)[1]] : oval(a,w,d,2.2);
    const pinch=1-.2*bump(Math.abs(Math.sin(a))-.72,.25)*Math.max(0,Math.cos(a))*t*(t>.4);
    const crease=t>.8 ? .022*ease(.8,1.05,t)*bump(x,.02)+(t>1 ? .012 : 0) : 0;
    return seat([x*pinch,base+.11*Math.min(1,t)*(1-.06*Math.cos(a))-crease,z-.008]);
  },(u,t)=>felt(t>.03 && t<.31 ? trim : dye));
}

function neckOf(m,dye,wide) {
  m.tube([[0,1.24,.01],[0,1.315,0],[0,1.365,-.006],[0,1.42,.004],[0,1.45,.01]],
    [[0,.12*wide,.088],[.27,.1*wide,.073],[.5,.057*wide,.054],[.75,.041*wide,.043],[1,.042*wide,.045]],11,5,
    (u,v)=>({part:[head,ease(.4,.95,v),0],ink:dye,edge:dye,kind:kinds.skin}));
}

const crossed=low=>[[Math.PI,nape],[2.5,1.362],[1.9,1.367],[1.4,1.36],[1,mix(low,1.36,.72)],[.66,mix(low,1.36,.42)],[.34,mix(low,1.36,.16)],[.04,low-.022],[-.1,low-.049],[-.18,low-.064],[-.28,low-.12]];

const opening=path=>{
  const line=curve(path.filter(([a])=>a>0).reverse());
  return a=>line(Math.abs(Math.atan2(Math.sin(a),Math.cos(a))))[0]-.01;
};

function maiko(m) {
  const skin=[.6,.42,.345], silk=[.27,.022,.062], hem=[.74,.5,.36], crimson=[.4,.014,.022], brocade=[.05,.018,.028];
  const wear=tailor(m,garment(figures.slender)), low=1.272;
  footwear(m,{style:'geta',strap:crimson,sole:[.15,.055,.02]});
  wear.skirt({hem:.1,top:1,ink:silk,edge:hem,weave:weaves.meadow,lining:crimson});
  wear.bodice({from:1.14,ink:silk,edge:hem,weave:weaves.blossom,neckline:opening(crossed(low))});
  wear.band({low:.925,high:1.17,lift:.02,ink:brocade,edge:gold,weave:weaves.brocade});
  wear.band({low:1.156,high:1.188,lift:.017,ink:[.56,.1,.1],edge:white,weave:weaves.komon,rows:2});
  wear.band({low:1.03,high:1.054,lift:.036,ink:[.05,.3,.27],edge:gold,weave:0,rows:2});
  wear.collars(crossed(low),[{wide:.024,shift:.012,ink:[.5,.03,.035],edge:white,weave:weaves.komon},{wide:.026,shift:-.008,ink:silk,edge:hem,weave:0}],{away:a=>.022*ease(1.7,Math.PI,Math.abs(a))});
  for(const [x,z,end,shift] of [[-.035,-.012,.3,0],[.035,.012,.34,.3]]) ribbon(m,[[x*.5,1.17,-.15],[x*.7,1.12,-.2-z],[x,.95,-.21-z],[x*1.05,.7,-.2-z],[x*1.1,end,-.2-z]],{
    wide:.078,thick:.008,count:8,ink:brocade,edge:gold,weave:weaves.brocade,outward:[0,.1,-1],part:v=>[hang,0,v*v],at:(s,v)=>[s,v*.9+shift]});
  m.blob([0,1.12,-.158],[.1,.075,.05],12,7,(u,v)=>({part:[wrap,0,0],ink:brocade,edge:gold,kind:cloth(weaves.brocade),at:[u*.6,v*.25]}),([x,y,z])=>[x*(1+2.8*Math.abs(y)),y,z]);
  const long={drop:.5,ink:silk,edge:hem,weave:weaves.meadow,lining:crimson}, grip=[.148,1.2,.235];
  const bearer=wear.sleeve({side:1,shoulder:[.085,1.262,-.006],elbow:[.23,1.075,-.03],wrist:[.166,1.15,.135],region:carry,...long});
  hand(m,{side:1,grip,axis:[-.1,1,-.17],arm:bearer,ink:skin,region:carry});
  const free=wear.sleeve({side:-1,shoulder:[.085,1.262,-.006],elbow:[.222,1.06,-.02],wrist:[.105,1.045,.15],...long});
  hand(m,{side:-1,grip:[-.032,1.012,.2],axis:[.35,.9,.1],arm:free,ink:skin,region:swing});
  basket(m,[-.032,.87,.215]);
  neckOf(m,[.66,.54,.47],.94);
  nihongami(m,headOn(m,[0,1.396,.004],{ink:[.7,.58,.51],edge:[.55,.012,.018],makeup:2,tall:.208,wide:1.02,jaw:1,soft:.72,ears:false}));
  wagasa(m,{grip,crown:[.052,2.02,.075],radius:.63,rise:.23,ink:[.43,.014,.018],edge:[.74,.62,.47],weave:1});
}

function basket(m,[x,y,z]) {
  const shape=curve([[0,0],[.05,.04],[.35,.052],[.6,.05],[.8,.036],[.95,.014],[1,.024]]);
  m.sheet(10,[0,.05,.35,.6,.8,.95,1],(u,v)=>{
    const r=shape(v)[0]*(1+.1*Math.cos(u*tau*5)*(v>.7));
    return [x+r*Math.sin(u*tau),y-.07+.15*v,z+r*Math.cos(u*tau)];
  },(u,v)=>({part:[swing,1,.3],ink:v<.5 ? [.3,.14,.045] : [.45,.018,.03],edge:white,kind:cloth(v<.5 ? weaves.check : weaves.komon),at:[u*.3,v*.15]}));
}

function gentleman(m) {
  const skin=[.44,.245,.155], slate=[.1,.11,.135], night=[.022,.03,.062], lining=[.14,.09,.1];
  const body=garment(figures.sturdy), wear=tailor(m,body), over=garment(figures.sturdy,.026), low=1.278;
  footwear(m,{style:'zori',strap:ink,sole:cypress.map(c=>c*.7)});
  wear.skirt({hem:.085,top:1.02,flare:.07,ink:[.07,.078,.1],edge:[.2,.2,.21],weave:weaves.stripe,lining:ink,pleats:14});
  wear.bodice({from:1,ink:slate,edge:white,weave:weaves.komon,neckline:opening(crossed(low)),span:1.35,columns:10});
  wear.band({low:.95,high:1.035,lift:.012,ink:[.15,.095,.05],edge:gold,weave:0,rows:2,columns:20});
  wear.collars(crossed(low),[{wide:.02,shift:.012,ink:white,edge:white,weave:0},{wide:.023,shift:-.006,ink:slate,edge:white,weave:0}]);
  jacket(m,over,{hem:.56,ink:night,edge:white,weave:weaves.crest,lining,gap:.34});
  const sleeves={room:.056,ink:night,edge:[.05,.06,.1],weave:0,lining}, grip=[-.16,1.195,.245], tailoring=tailor(m,over);
  const bearer=tailoring.sleeve({side:-1,shoulder:[.105,1.262,-.006],elbow:[.264,1.06,-.02],wrist:[.18,1.135,.14],drop:.34,region:carry,...sleeves});
  hand(m,{side:-1,grip,axis:[.11,1,-.18],arm:bearer,ink:skin,region:carry});
  const free=tailoring.sleeve({side:1,shoulder:[.105,1.262,-.006],elbow:[.268,1.03,-.045],wrist:[.235,.96,.07],drop:.32,...sleeves});
  hand(m,{side:1,grip:[.222,.9,.13],axis:[0,.25,1],arm:free,ink:skin,region:swing});
  furoshiki(m,[.222,.745,.13]);
  neckOf(m,skin,1.12);
  const face=headOn(m,[0,1.396,.006],{ink:skin,edge:[.28,.085,.06],makeup:1,jaw:1.14,brow:.002,tilt:.02}), grey=[.2,.19,.18];
  m.blob([0,0,0],[.021,.0046,.006],10,5,(u,v)=>({part:face.part,ink:grey,edge:grey,kind:kinds.hair,at:[u*tau,v]}),([x,y,z])=>face.seat([x,.0565+y-x*x*9,.0855+z-x*x*11]));
  fedora(m,face,[.075,.05,.038],ink);
  wagasa(m,{grip,crown:[-.066,2.06,.088],radius:.645,rise:.24,ink:[.5,.27,.085],edge:[.03,.042,.1],weave:2});
}

function jacket(m,body,{hem,ink:dye,edge,weave,lining,gap}) {
  const open=y=>gap+.09*ease(1.15,.7,y)+1.05*ease(1.16,1.372,y)**1.25;
  const heights=[hem+.03,hem,hem+.012,.7,.82,.94,1.06,1.16,1.235,1.29,1.33,1.362].filter((y,i)=>i<3 || y>hem+.04);
  const surface=(a,y,lift=0)=>body(a,y,lift+.028*ease(.95,hem,y)+.008*Math.sin(6*a+.6)*ease(1,hem,y));
  const inside=u=>u<0 || u>1;
  m.sheet([-.02,...steps(24),1.02],heights.map((_,i)=>i),(u,row)=>{
    const y=heights[row], from=open(y);
    return surface(mix(from,tau-from,clamp(u)),y,inside(u) || row===0 ? -.014 : 0);
  },(u,row)=>{
    const y=heights[row], a=mix(open(y),tau-open(y),clamp(u));
    return {part:[wrap,0,0],ink:row===0 || inside(u) ? lining : dye,edge,kind:cloth(weave),at:[(a-Math.PI)*.17,y]};
  });
  const wear=tailor(m,surface), front=[1.33,1.28,1.2,1.1,.95,.78,hem+.004].map(y=>[open(y),y]);
  for(const side of [-1,1]) wear.strip([[Math.PI,1.362],[2.4,1.366],[1.85,1.367],...front].map(([a,y])=>[side>0 ? a : tau-a,y]),{wide:.021,lift:.009,count:17,ink:dye.map(c=>c*1.25),edge,weave:0});
  const [l,r]=[open(1.06),tau-open(1.06)].map(a=>surface(a,1.06,.018));
  m.tube([l,[l[0]*.5,1.035,l[2]+.012],[0,1.03,l[2]+.016],[r[0]*.5,1.035,r[2]+.012],r],[[0,.004],[.42,.0045],[.5,.011],[.58,.0045],[1,.004]],5,8,{part:[wrap,0,0],ink:edge,edge,kind:cloth()});
}

function furoshiki(m,[x,y,z]) {
  const part=[swing,1,.2], dye=[.17,.035,.1], pale=[.56,.44,.36], bend=(v,r)=>Math.sign(v)*Math.abs(v/r)**.72*r;
  m.blob([x,y,z],[.055,.07,.085],14,7,(u,v)=>({part,ink:dye,edge:pale,kind:cloth(weaves.waves),at:[u*.5,.1+v*.22]}),([a,b,c])=>[bend(a,.055),b,bend(c,.085)]);
  for(const s of [-1,1]) {
    m.tube([[x,y+.06,z+s*.03],[x+.006*s,y+.105,z+s*.022],[x,y+.142,z+s*.004]],[[0,.02],[.55,.012],[1,.013]],6,3,{part,ink:dye,edge:pale,kind:cloth()});
    m.tube([[x+s*.01,y+.142,z],[x+s*.04,y+.15,z+.012],[x+s*.056,y+.118,z+.02]],[[0,.01],[.6,.014],[1,.002]],5,3,{part,ink:dye,edge:pale,kind:cloth()});
  }
}

function shopper(m) {
  const skin=[.6,.385,.285], ochre=[.44,.18,.022], weft=[.6,.31,.07], indigo=[.022,.048,.13], pale=[.56,.6,.62], low=1.28;
  const body=garment(figures.slender), wear=tailor(m,body), coat=garment(figures.slender,.026);
  footwear(m,{style:'zori',strap:[.42,.04,.03],sole:cypress});
  wear.skirt({hem:.1,top:.9,ink:indigo,edge:pale,weave:weaves.blossom,lining:[.46,.1,.06]});
  wear.bodice({from:1.2,ink:indigo,edge:pale,weave:weaves.blossom,neckline:opening(crossed(low)),span:1.1,columns:8});
  wear.collars(crossed(low),[{wide:.02,shift:.013,ink:white,edge:white,weave:0},{wide:.022,shift:-.005,ink:indigo,edge:pale,weave:0}]);
  overcoat(m,coat,{hem:.54,ink:ochre,edge:weft,lining:[.36,.08,.04]});
  const sleeves={ink:ochre,edge:weft,weave:weaves.komon,lining:indigo.map(c=>c*2)}, grip=[.142,1.195,.24], tailoring=tailor(m,coat);
  const bearer=tailoring.sleeve({side:1,shoulder:[.09,1.258,-.006],elbow:[.238,1.07,-.03],wrist:[.17,1.145,.13],drop:.35,region:carry,...sleeves});
  hand(m,{side:1,grip,axis:[-.1,1,-.17],arm:bearer,ink:skin,region:carry});
  const free=tailoring.sleeve({side:-1,shoulder:[.09,1.258,-.006],elbow:[.236,1.045,-.03],wrist:[.165,.985,.12],drop:.33,...sleeves});
  hand(m,{side:-1,grip:[-.122,.942,.19],axis:[.6,.3,.75],arm:free,ink:skin,region:swing});
  purse(m,[-.122,.79,.19]);
  neckOf(m,skin,.96);
  lowBun(m,headOn(m,[0,1.396,.004],{ink:skin,edge:[.42,.06,.045],makeup:3,tall:.207,wide:1.01,jaw:.96,soft:.72}));
  wagasa(m,{grip,crown:[.045,2,.075],radius:.615,rise:.21,ink:[.014,.15,.16],edge:[.72,.58,.42],weave:3});
}

function purse(m,[x,y,z]) {
  const part=[swing,1,.3];
  m.blob([x,y,z],[.058,.052,.036],12,7,(u,v)=>({part,ink:[.38,.022,.036],edge:gold,kind:cloth(weaves.blossom),at:[u*.35,v*.13]}));
  m.tube([[x-.035,y+.035,z],[x-.03,y+.1,z],[x,y+.148,z],[x+.03,y+.1,z],[x+.035,y+.035,z]],[[0,.0045],[1,.0045]],4,8,{part,ink:gold,edge:gold,kind:kinds.gold});
}

function overcoat(m,body,{hem,ink:dye,edge,lining}) {
  const heights=[hem+.03,hem,hem+.012,.66,.78,.9,1,1.08,1.15,1.2,1.25,1.29,1.33,1.362], last=heights.length-1;
  const rim=[[Math.PI,1.362],[2.4,1.366],[1.8,1.367],[1.3,1.36],[.95,1.336],[.68,1.29],[.5,1.254],[.4,1.243],[.2,1.243],[0,1.243]], neckline=opening(rim);
  const surface=(a,y,lift=0)=>body(a,y,lift+.012*ease(1,hem,y)+.009*Math.sin(5*a+.4)*ease(1,hem,y)+.05*bump(Math.abs(a-Math.PI),.62)*bump(y-1.08,.085)-.012*bump(y-.93,.09));
  const seam=-.34;
  m.sheet(steps(28,seam,tau+.4),heights.map((_,i)=>i),(a,row)=>{
    const y=Math.min(heights[row],neckline(a)-(last-row)*.0004*(row>2)), over=mix(.014,0,ease(.3,1.2,a))-.004*ease(5,6,a);
    return surface(a,y,over-(row===0 ? .02 : 0));
  },(a,row)=>({part:[wrap,0,0],ink:row===0 ? lining : dye,edge,kind:cloth(weaves.komon),at:[a*.16,heights[row]]}));
  const wear=tailor(m,surface), trim={ink:edge.map(c=>c*1.15),edge,weave:0};
  for(const side of [-1,1]) wear.strip(rim.map(([a,y])=>[side>0 ? a : tau-a,y]),{wide:.013,lift:.011,count:16,...trim});
  wear.strip([1.235,1.1,.95,.78,.6,hem+.01].map(y=>[seam,y]),{wide:.008,lift:.012,count:8,...trim});
  for(const y of [1.19,1.06]) m.blob(surface(seam+.09,y,.026),[.012,.012,.009],7,4,{part:[wrap,0,0],ink:gold,edge:gold,kind:kinds.gold});
}

function craftsman(m) {
  const skin=[.46,.25,.155], rust=[.17,.045,.018], moss=[.02,.072,.06], cream=[.58,.46,.32], low=1.27;
  const body=garment(figures.sturdy), wear=tailor(m,body), coat=garment(figures.sturdy,.027);
  footwear(m,{style:'geta',sock:[.04,.045,.068],strap:[.05,.05,.06],sole:wood});
  wear.skirt({hem:.12,top:.98,ink:rust,edge:cream,weave:weaves.stripe,lining:ink});
  wear.bodice({from:.96,ink:rust,edge:cream,weave:weaves.stripe,neckline:opening(crossed(low)),span:1.35,columns:10});
  wear.band({low:.9,high:.985,lift:.014,ink:[.03,.035,.06],edge:cream,weave:weaves.check,rows:2,columns:20});
  wear.collars(crossed(low),[{wide:.019,shift:.012,ink:[.05,.06,.09],edge:cream,weave:0},{wide:.022,shift:-.006,ink:rust,edge:cream,weave:0}]);
  jacket(m,coat,{hem:.6,ink:moss,edge:cream,weave:weaves.crest,lining:rust,gap:.42});
  const sleeves={room:.058,ink:moss,edge:cream,weave:0,lining:rust}, grip=[.162,1.2,.245], tailoring=tailor(m,coat);
  const bearer=tailoring.sleeve({side:1,shoulder:[.105,1.262,-.006],elbow:[.268,1.065,-.02],wrist:[.182,1.14,.14],drop:.29,region:carry,...sleeves});
  hand(m,{side:1,grip,axis:[-.12,1,-.16],arm:bearer,ink:skin,region:carry});
  const free=tailoring.sleeve({side:-1,shoulder:[.105,1.262,-.006],elbow:[.272,1.035,-.04],wrist:[.235,.975,.09],drop:.27,...sleeves});
  hand(m,{side:-1,grip:[-.21,.935,.172],axis:[.1,.1,1],arm:free,ink:skin,region:swing});
  chochin(m,[-.21,.935,.172]);
  neckOf(m,skin,1.1);
  muffler(m,cream);
  shortCrop(m,headOn(m,[0,1.396,.008],{ink:skin,edge:[.3,.1,.07],makeup:1,jaw:1.1,brow:.0015,tilt:0}));
  wagasa(m,{grip,crown:[.05,2.04,.07],radius:.65,rise:.23,ink:[.028,.05,.13],edge:[.68,.55,.38],weave:4});
}

function muffler(m,dye) {
  const look=(u,v)=>({part:[wrap,0,0],ink:dye,edge:[.36,.075,.04],kind:cloth(weaves.stripe),at:[v*.5,u*.09]});
  m.tube(steps(12,.25,tau+.6).map(a=>[.068*Math.sin(a),1.372-.016*Math.cos(a),-.004+.07*Math.cos(a)]),[[0,.018,.024],[.08,.026,.031],[.5,.029,.034],[.97,.028,.033],[1,.02,.026]],8,16,look);
  const path=spline([[.03,1.35,.08],[.05,1.32,.128],[.066,1.24,.172],[.07,1.13,.188]]);
  m.sheet(7,5,(u,v)=>{ const [a,b]=oval(u*tau,.032,.009,3); return add(path(v),[a,0,b]); },(u,v)=>({...look(u,v),part:[wrap,0,.25*v],at:[u*.12,v*.3]}));
}

function chochin(m,[x,y,z]) {
  const part=[swing,1,.35], tip=[x+.012,y+.02,z+.2], low=tip[1]-.06;
  m.tube([[x,y,z-.06],[x+.004,y+.006,z+.06],tip],[[0,.0075],[1,.005]],5,3,{part:[swing,1,0],ink:wood,edge:wood,kind:kinds.lacquer});
  m.tube([tip,[tip[0],low-.01,tip[2]]],[[0,.0022],[1,.0022]],4,1,{part,ink,edge:ink,kind:kinds.lacquer});
  const round=curve([[0,.005],[.02,.026],[.08,.03],[.1,.034],[.3,.056],[.5,.062],[.7,.056],[.9,.034],[.92,.03],[.98,.026],[1,.005]]);
  m.sheet(14,[0,.02,.09,.1,.22,.36,.5,.64,.78,.9,.91,.98,1],(u,v)=>[tip[0]+round(v)[0]*Math.sin(u*tau),low-.17*(1-v),tip[2]+round(v)[0]*Math.cos(u*tau)],
    (u,v)=>({part,ink:v>.095 && v<.905 ? [1,.42,.1] : ink,edge:[.35,.02,.012],kind:v>.095 && v<.905 ? kinds.lamp : kinds.lacquer,at:[u*4,v]}));
}

export const townsfolk={
  hinges:[[.148,1.2,.235,-1],[-.16,1.195,.245,1],[.142,1.195,.24,-1],[.162,1.2,.245,-1]],
  embers:[[0,0,0,0],[0,0,0,0],[0,0,0,0],[-.198,.81,.372,.12]],
  hip,rest,throat,reach:.06,
  build(THREE) {
    const m=modeller();
    for(const person of [maiko,gentleman,shopper,craftsman]) {
      m.sheet([-1,1],[-1,1],(x,z)=>[x*1.3,.009,z*1.7],{part:[ground,0,0],ink,kind:kinds.ground},[0,1,0]);
      person(m);
      m.next();
    }
    return m.geometry(THREE);
  },
};
