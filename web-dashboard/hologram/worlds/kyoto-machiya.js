import { rainChain, shopDepth, shopRows } from './kyoto-site.js';

const cedar=[.205,.067,.023], cypress=[.34,.154,.06], lacquer=[.104,.021,.011];
const ink=[.025,.018,.021], slate=[.039,.056,.084], brass=[.63,.33,.107];
const plaster=[.445,.354,.266], vermilion=[.54,.059,.014];
const tau=2*Math.PI;

function joinery(face){
  function beam(a,b,w,d,color=cedar,kind=0,wall=-1) {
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
      if(i===wall) continue;
      const j=(i+1)%4;
      face(kind,color,[left[i],right[i],right[j],left[j]]);
    }
    if(w>.45 && wall===-1) {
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
    const post=(inset,t,bottom,top,size,color)=>beam(point(inset,bottom,t),point(inset,top,t),size,size,color,0,t>12?2:s>0?1:3);
    const rail=(inset,h,width,depth,color)=>beam(point(inset,h,-12),point(inset,h,12),width,depth,color,0,s>0?3:1);
    const panel=(inset,l,r,b,t,paint,kind)=>face(kind,paint,[point(inset,b,l),point(inset,b,r),point(inset,t,r),point(inset,t,l)]);
    const stave=(depth,t,y0,y1,width,color)=>face(0,color,[
      point(depth,y0,t-width/2),point(depth,y1,t-width/2),point(depth,y1,t+width/2),point(depth,y0,t+width/2)
    ]);
    const end=(at,l,r,b,t,color,kind)=>face(kind,color,[point(l,b,at),point(r,b,at),point(r,t,at),point(l,t,at)]);
    const dye=[ink,lacquer,cedar][id%3];
    panel(0,-12,12,0,height,dye,0);
    panel(-16,-12,12,0,height,cedar,0);
    const room=(id*7+(s<0?3:0))%5;
    const veranda=room%2===0;
    const bay=room%4;
    const bar=(y,w,d,tone)=>beam(point(-16.42,y,-12),point(-16.42,y,12),w,d,tone,0,s>0?1:3);
    const sill=13.9+(room%3)*.87;
    bar(.8,1.63,1.49,slate);
    bar(sill-.39,.91,.72,ink);
    bar(height-.95,.81,.74,cypress);
    bar(11.05,.52,.59,dye);
    if(veranda){
      bar(sill+2.17,.51,1.58,cedar);
      bar(sill+.19,.47,1.53,ink);
      for(let i=-11;i<=11;i++){
        stave(-17.19,i,sill,sill+2.21,.15,lacquer);
        end(i,-17.19,-17.04,sill,sill+2.21,cedar,0);
      }
    }
    for(let j=0;j<4;j++){
      const at=-12+j*6;
      const bright=(room+j*3)%5;
      const power=[.042,.21,.49,.94,1.28][bright];
      const warm=.5+.38*Math.cos(id+j*3.6);
      const join=(z,size)=>beam(point(-16.44,1.42,z),point(-16.44,height,z),size,size,dye,0,s>0?3:1);
      join(at+.18,.61);
      panel(-16.12,at+.49,at+5.72,sill,height-1.28,light(power,warm),2);
      if(j===bay){
        panel(-16.17,at+.49,at+5.72,1.72,10.75,lacquer,0);
        panel(-16.24,at+1.15,at+5.15,5.2,10.26,light(.34+power*.41,warm),2);
        beam(point(-16.4,1.8,at+3.15),point(-16.4,10.53,at+3.15),.29,.31,ink);
        beam(point(-16.6,1.86,at+.29),point(-16.6,1.86,at+5.91),1.74,.62,slate);
      }else{
        panel(-16.19,at+.55,at+5.59,4.5,9.79,light(.09+power*.54,warm),2);
        for(let j=1;j<=3;j++){
          const t=at+.36+1.37*j;
          stave(-16.56,t,4.21,10.04,.27,ink);
        }
      }
      if(j===3) join(11.91,.75);
      if(!veranda&&j!==bay&&bright!==3){
        const end=at+2.3+.74*Math.sin(z+at);
        panel(-16.29,at+.45,end,sill,height-1.28,dye,0);
        for(let y=sill+.31;y<height-1.2;y+=1.06)
          panel(-16.48,at+.41,end+.06,y-.065,y+.065,cedar,0);
      }
    }
    const awning=[[-19.02,11.31],[-17.31,11.85],[-16,12.67]];
    for(let j=0;j<2;j++){
      const [x1,y1]=awning[j],[x2,y2]=awning[j+1];
      face(1,slate,[point(x1,y1,-12),point(x1,y1,12),point(x2,y2,12),point(x2,y2,-12)],
        [[-12,1.53*j],[12,1.53*j],[12,1.53*j+1.53],[-12,1.53*j+1.53]]);
    }
    beam(point(-19.06,11.21,-12),point(-19.06,11.21,12),.36,.42,ink);
    for(const at of [-11.38,.23,11.38])
      beam(point(-16.33,10.26,at),point(-18.61,11.37,at),.39,.41,cedar);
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
        stave(.53,t,2.1,11.72,k%2 ? .21 : .13,cedar);
        if(k%2) stave(.57,t,15.7,height-.69,.24,dye);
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
          beam(point(a+.15,h,12.35),point(a-4.13,h,12.35),.49,.32,cedar,0,s>0?3:1);
        }
        for(const inset of [a,a-1.99,a-3.98]) post(inset,12.23,2.88,11.14,.21,dye);
      }
    }
    for(const t of [-.34,-5.47,-10.5,-15.63]) post(t,12.19,0,height,.57,dye);
    for(const h of [1.1,2.51,11.21,12.9,15.66,height-1,height+.26]){
      beam(point(.27,h,12.19),point(-16.23,h,12.19),.47,.46,h===12.9 ? cypress : dye,0,s>0?3:1);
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
          beam(roof(0,t,back),roof(0,t+4.4,back),.48,.48,ink,0,0);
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
      const [a,h,b]=rainChain(s,id);
      turned(a,0,b,[[.04,.88],[.24,1.18,slate],[1.5,1.42,slate],[1.62,1.38,brass],[1.62,1.06,slate],[1.09,.98,ink]],8);
      beam([a,1.12,b],[a,h,b],.074,.074,brass,5);
      turned(a,0,b,[[1.32,0],[1.31,1.17,[.043,.093,.14],6]],10);
      turned(a,0,b,[[1.29,.08],[4,.11,[.056,.119,.16],6],[8,.138,[.076,.13,.18],6],[12.65,.11,[.052,.11,.14],6]],5);
      for(let j=0;j<9;j++) turned(a,2.11+1.17*j,b,[[0,.078],[.51,.31,brass],[.59,.32,ink]],6);
    }
    chochin(...point(3.33,9.09,8.58),id%3===1);
    if(id<3) chochin(...point(3.33,9.09,-7.54),id%3===0);
  }
  for(const s of [-1,1]){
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
    const setbacks=shopRows[+(s>0)];
    setbacks.forEach((x,i)=>shop(s,x,shopDepth(s,i),22+random()*6.1,i));
  }
}

function templeGrove(face,x,z){
  let seed=381;
  const random=()=> (seed=seed*16807%2147483647)/2147483647;
  const evergreen=[.016,.05,.067],moss=[.053,.068,.061];
  const summit=[x,20.5,z];
  const sections=32;
  const rings=[[],[],[],[]];
  for(let i=0;i<sections;i++){
    const a=tau*i/sections;
    const roll=3.1*Math.sin(3*a)+1.7*Math.cos(7*a);
    const ridge=4*Math.sin(a)**2+roll;
    for(const [j,[r,y]] of [[11,20.5],[17+random()*4,17+ridge],[28+roll,9+ridge],[45+roll,-4]].entries()){
      rings[j].push([x+r*Math.sin(a),y,z+1.12*r*Math.cos(a)]);
    }
  }
  function crown(point){
    const [cx,cy,cz]=point;
    const tall=random()>.36;
    const height=tall ? 4+random()*6 : 3+random()*3;
    const width=tall ? height*.28 : 2.7+random()*1.6;
    const dye=tall ? evergreen : random()<.46 ? [.17,.053,.027] : moss;
    const drift=random()-.5;
    for(const layer of tall ? [0,.36] : [0]){
      const tip=[cx+drift,cy+height*(tall && !layer ? .63 : 1),cz];
      const skirt=Array.from({length:5},(_,j)=>{
        const angle=tau*j/5+drift+layer;
        const radius=width*(1-layer)*(.8+.4*random());
        return [cx+Math.sin(angle)*radius,cy+layer*height-random()*2,cz+Math.cos(angle)*radius];
      });
      for(let j=0;j<5;j++) face(7,dye,[skirt[j],skirt[(j+1)%5],tip]);
    }
  }
  for(let i=0;i<sections;i++){
    const k=(i+1)%sections;
    face(7,moss,[summit,rings[0][i],rings[0][k]]);
    for(let j=1;j<rings.length;j++){
      const a=rings[j-1],b=rings[j];
      face(7,evergreen,[a[i],b[i],b[k],a[k]]);
      if(j<3) crown(b[i]);
    }
  }
}

function spillFrom(windows){
  return ([px,py,pz])=>{
    const glow=[0,0,0];
    for(const {center:[a,b,c],paper} of windows){
      const d=(px-a)**2+(py-b)**2+(pz-c)**2;
      const strength=2.35/(5+d)**1.3;
      for(let i=0;i<3;i++) glow[i]+=paper[i]*strength;
    }
    return glow;
  };
}

function pagoda(face,distant=false){
  const angle=distant ? -.41 : .56;
  const [x,z]=distant ? [-63,-207] : [6,-165];
  const base=distant ? 27.5 : 13.5;
  const pitch=distant ? 6.7 : 8.43;
  const layers=distant ? 3 : 5;
  const across=distant ? 3 : 6,up=distant ? 3 : 5;
  const bays=distant ? 3 : 5;
  const spacing=distant ? .285 : .2;
  const sill=distant ? -5.12 : -5.69;
  if(distant) templeGrove(face,x,z);
  function corner(side,r,u,h){
    const a=side*Math.PI/2+angle;
    return [x+Math.sin(a)*r+Math.cos(a)*u,h,z+Math.cos(a)*r-Math.sin(a)*u];
  }
  for(let side=0;side<4;side++){
    const sun=Math.cos(side*tau/4+angle+.95);
    const slateLight=.71+.34*sun;
    const paint=[.051*slateLight,.075*slateLight,.104*slateLight];
    let above;
    for(let tier=layers-1;tier>=0;tier--){
      const h=base+tier*pitch;
      const r=(distant ? 14.8 : 20.4)-tier*1.71;
      const rise=distant && tier<layers-1 ? 3.42 : 5.6;
      const exposedCourses=tier===layers-1 ? up : up-1;
      const bottom=tier ? -pitch-.28 : distant ? -8 : -h-.04;
      const pt=(v,u,y)=>corner(side,v*r,u*r,h+y);
      const windows=Array.from({length:bays},(_,k)=>{
        const u=(k-(bays-1)/2)*spacing;
        const room=Math.cos(1.72*k+2.47*tier+2.91*side);
        const shade=room<-.8 ? .18 : .79+.26*room;
        const power=(distant ? .71 : 1.35)*shade*(1-.22*sun)*(.91+.1*Math.cos(tier*2.09));
        const paper=[power,power*(.4+.067*room),power*(.121+.048*room)];
        return {u,paper,center:pt(.51,u,(sill-2)*.5)};
      });
      const light=spillFrom(windows);
      const lit=(kind,color,points,uv)=>face(kind,color,points,uv,light);
      const {beam,turned}=joinery(lit);
      const roof=(i,j,dy=0)=>{
        const t=i/up,u=j/across;
        const run=1-.89*t;
        return pt(run,u*run,dy+1.96*u**6*(1-t)+rise*(.38*t+.62*t*t));
      };
      for(let i=0;i<exposedCourses;i++) for(let j=-across;j<across;j++){
        const steps=[[i,j],[i,j+1],[i+1,j+1],[i+1,j]];
        const shade=tier<layers-1 ? 1-.65*i/up : 1;
        face(1,paint.map(v=>v*shade),steps.map(([a,b])=>roof(a,b)),
          steps.map(([a,b])=>[b*r/across*(1-.89*a/up),a*r/up]),above);
      }
      above=light;
      for(let j=-across;j<across;j++){
        const soffit=k=>pt(.57,.57*k/across,-.96);
        lit(0,ink,[roof(0,j),roof(0,j+1),roof(0,j+1,-.51),roof(0,j,-.51)]);
        lit(0,cedar,[roof(0,j,-.51),roof(0,j+1,-.51),soffit(j+1),soffit(j)]);
      }
      lit(0,lacquer,[pt(.49,-.49,bottom),pt(.49,.49,bottom),pt(.49,.49,.47),pt(.49,-.49,.47)]);
      for(const {u,paper} of windows){
        const w=spacing*.394;
        face(2,paper,[pt(.496,u-w,sill),pt(.496,u+w,sill),pt(.496,u+w,-2.18),pt(.496,u-w,-2.18)]);
      }
      for(let i=0;i<exposedCourses;i++){
        const lip=(k,s)=>{
          const u=1-.89*k/up;
          return pt(u+Math.min(0,s)*.69/r,u-Math.max(0,s)*.69/r,roof(k,across)[1]-h);
        };
        for(const s of [-1,1]) lit(5,s<0 ? slate : ink,
          [lip(i,s),lip(i+1,s),roof(i+1,across,.54),roof(i,across,.54)]);
      }
      if(distant){
        for(const u of [-.45,-.145,.145,.45]){
          lit(0,cedar,[pt(.51,u-.02,bottom),pt(.51,u+.02,bottom),pt(.51,u+.02,-.8),pt(.51,u-.02,-.8)]);
        }
        continue;
      }
      beam(roof(1,across,.34),pt(1.031,1.031,2.69),.34,.34,ink);
      beam(pt(.992,.992,2.47),pt(1.032,1.032,2.69),.43,.46,brass,5);
      lit(0,ink,[pt(.49,-.49,-6.21),pt(.49,.49,-6.21),pt(.67,.67,-6.21),pt(.67,-.67,-6.21)]);
      const rail=(v,w,y,size,color)=>beam(pt(v,-w,y),pt(v,w,y),size,size,color);
      for(let j=-5;j<=5;j+=2){
        const u=j*.1;
        beam(pt(.52,u,bottom),pt(.52,u,-.58),.44,.44,[.32,.046,.019]);
        beam(pt(.65,u*1.3,-6.18),pt(.65,u*1.3,-4.69),.24,.24,cedar);
        beam(pt(.51,u,-1.55),pt(.72,u*1.32,-.68),.43,.42,cypress);
      }
      rail(.56,.58,-1.82,.59,cedar);
      rail(.64,.65,-6.3,.52,ink);
      rail(.65,.66,-4.74,.22,lacquer);
      rail(.59,.64,-1.11,.41,cedar);
      if(tier===0){
        for(const [step,v] of [.65,.61,.57].entries()){
          const y=step*.6-h;
          const inner=step===2 ? .49 : v-.04;
          lit(5,slate,[pt(v,-v,y),pt(v,v,y),pt(v,v,y+.6),pt(v,-v,y+.6)]);
          lit(5,slate,[pt(v,-v,y+.6),pt(v,v,y+.6),pt(inner,inner,y+.6),pt(inner,-inner,y+.6)]);
        }
        for(const u of [-.19,0,.19]) beam(pt(.511,u,1.51-h),pt(.511,u,-6.21),.4,.4,cypress);
      }
      const bell=roof(0,across);
      beam(bell,[bell[0],bell[1]-1.29,bell[2]],.125,.125,brass,5);
      turned(bell[0],bell[1]-1.63,bell[2],[[0,.38],[.2,.25,brass],[.52,.16,ink]],5);
    }
  }
  const {turned}=joinery(face);
  const top=base+pitch*(layers-1)+5.6;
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
