const cedar=[.205,.067,.023], cypress=[.34,.154,.06], lacquer=[.104,.021,.011];
const ink=[.025,.018,.021], slate=[.039,.056,.084], brass=[.63,.33,.107];
const plaster=[.445,.354,.266], vermilion=[.54,.059,.014];
const tau=2*Math.PI;

function joinery(face){
  function beam(a,b,w,d,color=cedar,kind=0) {
    const [x,y,z]=b.map((v,i)=>v-a[i]);
    const horizontal=Math.hypot(x,z);
    const length=Math.hypot(x,y,z);
    const u=horizontal ? -z/horizontal : 1;
    const v=horizontal ? x/horizontal : 0;
    const row=point=>[[-1,-1],[1,-1],[1,1],[-1,1]].map(([s,t])=>[
      point[0]+(s*u*w+t*v*y*d/length)*.5,
      point[1]-t*horizontal*d*.5/length,
      point[2]+(s*v*w-t*u*y*d/length)*.5,
    ]);
    const left=row(a),right=row(b);
    for(let i=0;i<4;i++){
      const j=(i+1)%4;
      face(kind,color,[left[i],right[i],right[j],left[j]]);
    }
    if(w>.45) {
      face(kind,color,left);
      face(kind,color,right);
    }
  }
  function turned(x,y,z,profile,count=10){
    let last;
    for(const [h,r,color,kind=5] of profile){
      const row=Array.from({length:count},(_,i)=>[x+r*Math.sin(tau*i/count),y+h,z-r*Math.cos(tau*i/count)]);
      if(last) for(let i=0;i<count;i++){
        const j=(i+1)%count;
        const low=.5+(last[0][1]-y)*.29,high=.5+h*.29;
        if(last[i][0]===x&&last[i][2]===z){
          face(kind,color,[last[i],row[j],row[i]],[[.5,.5],[(i+1)/count,high],[i/count,high]]);
        }else{
          face(kind,color,[last[i],last[j],row[j],row[i]],
            [[i/count,low],[(i+1)/count,low],[(i+1)/count,high],[i/count,high]]);
        }
      }
      last=row;
    }
  }
  return {beam,turned};
}

function district(face,{random,glows,tint}) {
  const {beam,turned}=joinery(face);
  const light=(strength,warm)=>tint==='cool' ? [.36*strength,.85*strength,strength] :
    [strength,(.26+.21*warm)*strength,(.055+.085*warm)*strength];
  function chochin(x,y,z,red) {
    const shade=red ? [1.54,.153,.056] : light(1.89,.92);
    const profile=[[-1.97,.51],[-1.74,.66,ink],[-1.63,.68,brass],
      [-1.43,.92,shade,3],[-.94,1.09,shade,3],[.92,1.09,shade,3],
      [1.43,.92,shade,3],[1.62,.68,shade,3],[1.73,.68,brass],[1.96,.54,ink]];
    turned(x,y,z,profile);
    beam([x,y+1.94,z],[x,y+3.32,z],.097,.097,ink);
    beam([x,y-1.93,z],[x,y-2.54,z],.19,.19,vermilion);
    glows.push([x,y,z,red ? [1.24,.085,.014] : light(.94,.29)]);
  }
  function shop(s,x,z,height,id) {
    const point=(inset,h,t)=>[s*(x-inset),h,z+t];
    const post=(inset,t,bottom,top,size,color)=>beam(point(inset,bottom,t),point(inset,top,t),size,size,color);
    const rail=(inset,h,width,depth,color)=>beam(point(inset,h,-12),point(inset,h,12),width,depth,color);
    const panel=(inset,l,r,b,t,paint,kind)=>face(kind,paint,[point(inset,b,l),point(inset,b,r),point(inset,t,r),point(inset,t,l)]);
    const end=(at,l,r,b,t,color,kind)=>face(kind,color,[point(l,b,at),point(r,b,at),point(r,t,at),point(l,t,at)]);
    const dye=[ink,lacquer,cedar][id%3];
    panel(0,-12,12,0,height,dye,0);
    panel(-16,-12,12,0,height,cedar,0);
    for(const k of [-12,12]){
      end(k,0,-16,0,height,plaster,5);
      const cornice=(t,y)=>point(t,height+y,k);
      face(5,plaster,[cornice(0,0),cornice(-16,0),cornice(-16,1.76),cornice(-8,5.82),cornice(0,1.76)]);
      if(k>0){
        for(const sign of [-1,1]){
          const at=t=>point(-8+sign*t,height+5.45-.51*t,12.34);
          beam(at(0),at(8.49),.56,.43,cypress);
          if(id<3) for(const j of [2,4,6,8]){
            const [a,b,c]=at(j);
            beam([a,b-.15,c],[a,b-.15,c+1.08],.38,.38,dye);
            end(c+1.09,-8+sign*j-.19,-8+sign*j+.19,b-.34,b+.04,brass,5);
          }
        }
      }
    }
    for(const [h,w,d,color] of [[.7,4,1.4,slate],[1.56,4.1,.37,ink],[2,1,.5,cedar],[11.85,1.15,.7,cypress],[15.52,.85,.79,cedar],[height-.45,1,.68,cypress]]) rail(.62,h,w,d,color);
    for(let j=-12;j<=12;j+=6) {
      post(.37,j,1.35,height,.75,dye);
      post(.37,j,1.36,3.32,.86,ink);
      if(j===12) break;
      const warm=random();
      panel(.14,j+.36,j+5.64,2.3,11.63,light(random()>.16 ? .8+random()*1.96 : .073,warm),2);
      panel(.17,j+.36,j+5.64,15.7,height-.72,light(random()>.26 ? .28+random()*1.25 : .041,warm),2);
      const bars=id<4 ? 5 : 2;
      for(let k=1;k<=bars;k++){
        const t=j+6*k/(bars+1);
        post(.44,t,2.1,11.72,k%2 ? .19 : .11,cedar);
        if(k%2) post(.46,t,15.7,height-.69,.22,dye);
      }
    }
    for(const h of [3.5,7.1,10.17,17.31,height-2.24]) rail(.58,h,.29,.25,dye);
    const side=12.04;
    for(let i=0;i<3;i++){
      const a=-1.13-i*4.66;
      end(side,a,a-3.98,3,10.8,light(.38+random()*1.34,random()),2);
      end(side,a,a-3.98,16.4,height-1.75,light(.19+random()*.8,.83),2);
      if(id<3){
        for(const h of [2.77,11.02,16.22,height-1.59]){
          beam(point(a+.15,h,12.35),point(a-4.13,h,12.35),.49,.32,cedar);
        }
        for(const inset of [a,a-1.99,a-3.98]) post(inset,12.23,2.88,11.14,.21,dye);
      }
    }
    for(const t of [-.34,-5.47,-10.5,-15.63]) post(t,12.19,0,height,.57,dye);
    for(const h of [1.1,2.51,11.21,12.9,15.66,height-1,height+.26]){
      beam(point(.27,h,12.19),point(-16.23,h,12.19),.47,.46,h===12.9 ? cypress : dye);
    }
    for(const t of [-2,-4,-6,-8,-10,-12,-14]) post(t,12.18,height+.26,height+5-Math.abs(t+8)*.52,.31,dye);
    if(id<2){
      const start=id===0 ? -.65 : -11.8;
      const slat=(t,f)=>point(2.97-1.92*f*f,1.46+3.17*f,t);
      for(let j=0;j<21;j++){
        const t=start+j*.49;
        const tone=j%4 ? cypress : cedar;
        for(let k=0;k<4;k++){
          const a=k/4,b=(k+1)/4;
          face(0,tone,[slat(t,a),slat(t,b),slat(t+.25,b),slat(t+.25,a)]);
          const side=f=>{
            const v=slat(t+.25,f);
            v[0]+=s*.11;
            return v;
          };
          face(0,lacquer,[slat(t+.25,a),slat(t+.25,b),side(b),side(a)]);
        }
      }
      for(const f of [0,.42,.9,1]) beam(slat(start-.19,f),slat(start+10.28,f),.27,.22,f===.42 ? ink : cedar);
    }
    const noren=-10+6*(id%3);
    beam(point(1.38,11.45,noren-1),point(1.38,11.45,noren+7),.14,.14,cypress);
    for(let i=0;i<4;i++){
      const t=noren-.68+i*1.81;
      const low=7.84+random()*.36;
      const color=id%2 ? [.022,.123,.235] : [.49,.043,.024];
      for(let j=0;j<3;j++){
        const edge=(k,v)=>point(1.49+(1-v)*(.32*Math.sin(2.3*k+i)+.25),low+(11.4-low)*v+.11*k/3*(1-v),t+k*.57);
        face(4,color,[edge(j,0),edge(j+1,0),edge(j+1,1),edge(j,1)],[[j/3,0],[(j+1)/3,0],[(j+1)/3,1],[j/3,1]]);
      }
    }
    for(const [base,eave,rise] of [[12.78,4.83,2.67],[height,4.21,5.86]]) {
      const full=base===height;
      const width=eave+(full ? 8 : 0);
      const roof=(k,t,back=false)=>{
        const offset=eave-k*width;
        return point(back ? -16-offset : offset,base+rise*(.48*k+.52*k*k)+.94*(1-k)*(t/13)**6,t);
      };
      for(const back of full ? [false,true] : [false]){
        const slopes=back && id>1 ? 2 : 4;
        for(let i=0;i<slopes;i++) for(let j=0;j<6;j++){
          const t=j*4.4-13.2;
          const steps=[[i,t],[i,t+4.4],[i+1,t+4.4],[i+1,t]];
          face(1,slate,steps.map(([k,a])=>roof(k/slopes,a,back)),steps.map(([k,a])=>[a,k*width/slopes]));
        }
        for(let j=0;j<6;j++){
          const t=j*4.4-13.2;
          beam(roof(0,t,back),roof(0,t+4.4,back),.48,.48,ink);
        }
        for(const t of [-13.2,13.2]) {
          const steps=id<3 && t>0 ? 4 : 2;
          for(let i=0;i<steps;i++) beam(roof(i/steps,t,back),roof((i+1)/steps,t,back),.38,.38,slate,1);
        }
      }
      if(full){
        beam(roof(1,-13.6),roof(1,13.6),1.09,.79,slate,1);
        if(id<4){
          const h=base+rise;
          beam(point(-8,h+.45,-13.61),point(-8,h+.45,13.61),.71,.44,ink);
          turned(...point(-8,h,13.33),[[0,.61],[.83,.68,slate],[1.05,.4,brass],[1.42,.13,ink]],6);
        }
      }
      rail(eave-.66,base-.55,.57,.57,cypress);
      for(let j=-12;j<=12;j+=id>3 ? 3 : 1.5) {
        beam(point(.25,base+.1,j),point(eave-.25,base-.61,j),.26,.32,cedar);
      }
      if(id<3){
        for(let j=-15;j<=15;j++){
          const t=j*.82;
          const lip=(k,offset,y)=>{
            const v=roof(k,t+offset);
            v[1]+=y;
            v[0]-=s*.28;
            return v;
          };
          const low=lip(0,-.25,.035),high=lip(0,0,.33),end=lip(0,.25,.035);
          const u=lip(.25,-.25,.035),v=lip(.25,0,.33),w=lip(.25,.25,.035);
          face(5,slate,[low,high,v,u]);
          face(5,slate,[high,end,w,v]);
          face(5,ink,[low,high,end,lip(0,0,-.18)]);
        }
        for(let j=-12;j<=12;j+=6){
          beam(point(.69,base-1.58,j),point(eave-1.21,base-.56,j),.35,.37,dye);
          beam(point(1.39,base-.91,j-.83),point(1.39,base-.91,j+.83),.43,.38,cypress);
        }
      }
    }
    if(id<3){
      const [a,,b]=point(4.45,0,5.39);
      turned(a,0,b,[[.04,.88],[.24,1.18,slate],[1.5,1.42,slate],[1.62,1.38,brass],[1.62,1.06,slate],[1.09,.98,ink]],8);
      beam([a,1.12,b],[a,12.61,b],.074,.074,brass,5);
      turned(a,0,b,[[1.32,0],[1.31,1.17,[.043,.093,.14],6]],10);
      turned(a,0,b,[[1.29,.08],[4,.11,[.056,.119,.16],6],[8,.138,[.076,.13,.18],6],[12.65,.11,[.052,.11,.14],6]],5);
      for(let j=0;j<9;j++) turned(a,2.11+1.17*j,b,[[0,.078],[.51,.31,brass],[.59,.32,ink]],6);
    }
    chochin(...point(3.33,9.09,8.58),id%3===1);
    if(id<3) chochin(...point(3.33,9.09,-7.54),id%3===0);
  }
  for(const s of [-1,1]){
    beam([s*42,0,0],[s*42,35.6,0],1.18,1.18,cedar);
    for(const h of [1.9,32.1,34.4,35.75]) beam([s*42,h-.26,0],[s*42,h+.26,0],1.48,1.48,h>35 ? slate : brass,5);
    for(const x of [37.19,39.01]){
      for(let j=0;j<8;j++){
        const z=-6+j*3.69;
        const h=.13+.03*Math.cos(3.7*j+s);
        beam([s*x,h,z],[s*x,h,z+3.63],.49,2*h,j%3 ? slate : [.085,.094,.11],5);
      }
    }
    for(const at of [-2.13,19.16]){
      for(let j=0;j<8;j++){
        const z=at+.33*j;
        beam([s*37.39,.16,z],[s*38.81,.16,z],.16,.17,ink,5);
      }
    }
    const setbacks=s<0 ? [45,40,34,31,23,22,19] : [44,42,37,28,26,21,18];
    setbacks.forEach((x,i)=>shop(s,x,7-i*24+s*2,22+random()*6.1,i));
  }
}

function pagoda(face,distant=false){
  const {beam,turned}=joinery(face);
  const angle=distant ? -.22 : .36;
  const [x,z]=distant ? [-72,-239] : [6,-165];
  function corner(side,r,u,h){
    const a=side*Math.PI/2+angle;
    return [x+Math.sin(a)*r+Math.cos(a)*u,h,z+Math.cos(a)*r-Math.sin(a)*u];
  }
  const layers=distant ? 3 : 5;
  const across=distant ? 2 : 6,up=distant ? 3 : 5;
  for(let tier=0;tier<layers;tier++){
    const h=distant ? 34+tier*6.7 : 13.5+tier*8.43;
    const r=(distant ? 14.8 : 20.4)-tier*1.71;
    for(let side=0;side<4;side++){
      const pt=(v,u,y)=>corner(side,v*r,u*r,h+y);
      const roof=(i,j)=>{
        const t=i/up,u=j/across;
        const run=1-.89*t;
        return pt(run,u*run,1.87*u**6*(1-t)+5.6*(.26*t+.74*t*t));
      };
      for(let i=0;i<up;i++) for(let j=-across;j<across;j++){
        const steps=[[i,j],[i,j+1],[i+1,j+1],[i+1,j]];
        face(1,slate,steps.map(([a,b])=>roof(a,b)),steps.map(([a,b])=>[b*r/across,a*r/up]));
      }
      const bottom=tier ? -8.71 : -h-.04;
      face(0,lacquer,[pt(.51,-.51,bottom),pt(.51,.51,bottom),pt(.51,.51,.47),pt(.51,-.51,.47)]);
      if(distant){
        for(const u of [-.27,0,.27]){
          face(2,[.42,.155,.039],[pt(.517,u-.1,-4.6),pt(.517,u+.1,-4.6),pt(.517,u+.1,-2.11),pt(.517,u-.1,-2.11)]);
        }
        continue;
      }
      const ridge=(i,dy)=>{
        const p=roof(i,6);
        p[1]+=dy;
        return p;
      };
      for(let i=0;i<5;i++) beam(ridge(i,.19),ridge(i+1,.19),.54,.52,slate,1);
      beam(ridge(1,.34),pt(1.031,1.031,2.69),.34,.34,ink);
      beam(pt(.992,.992,2.47),pt(1.032,1.032,2.69),.43,.46,brass,5);
      face(0,ink,[pt(.51,-.51,-6.21),pt(.51,.51,-6.21),pt(.67,.67,-6.21),pt(.67,-.67,-6.21)]);
      for(let j=-6;j<6;j++){
        const a=roof(0,j),b=roof(0,j+1);
        beam(a,b,.36,.47,ink);
        if(j%3===0) beam(pt(.52,j/6*.59,-.56),[a[0],a[1]-.37,a[2]],.3,.31,cedar);
      }
      const rail=(v,w,y,size,color)=>beam(pt(v,-w,y),pt(v,w,y),size,size,color);
      for(let k=-2;k<=2;k++){
        const a=k*.2;
        face(2,[1.54,.47,.082],[pt(.516,a-.078,-5.64),pt(.516,a+.078,-5.64),pt(.516,a+.078,-2.35),pt(.516,a-.078,-2.35)]);
        beam(pt(.525,a+.095,bottom),pt(.525,a+.095,0),.43,.43,vermilion);
        beam(pt(.65,a*1.5,-6.18),pt(.65,a*1.5,-4.69),.24,.24,cedar);
      }
      rail(.56,.58,-1.82,.59,cedar);
      rail(.64,.65,-6.3,.52,ink);
      rail(.65,.66,-4.74,.22,vermilion);
      rail(.59,.64,-1.11,.41,vermilion);
      const bell=roof(0,6);
      beam(bell,[bell[0],bell[1]-1.29,bell[2]],.125,.125,brass,5);
      turned(bell[0],bell[1]-1.63,bell[2],[[0,.38],[.2,.25,brass],[.52,.16,ink]],5);
    }
  }
  const top=distant ? 53 : 52.82;
  face(1,slate,[0,1,2,3].map(side=>corner(side,1.52,1.52,top)));
  const rings=[[0,1.4],[.7,1.14,slate],[1.76,.42,brass]];
  for(let j=0;j<9;j+=distant ? 3 : 1) rings.push([2+j*.85,1.46-.091*j,brass],[2.29+j*.85,.29,ink]);
  rings.push([10.06,.19,brass],[10.74,.68,brass],[12.64,.068,brass]);
  turned(x,top-.31,z,rings,distant ? 5 : 10);
}

export function merchantQuarter(batch,env) {
  batch('Machiya and shoji',face=>district(face,env));
  return [batch('Five storeys of Yasaka',pagoda),batch('Hillside temple',face=>pagoda(face,true),'distant')];
}
