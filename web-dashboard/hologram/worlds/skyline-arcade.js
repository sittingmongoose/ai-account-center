const iron=0x20344a, slate=0x38475e, bronze=0x9b572e, brass=0xd7a05b, granite=0x79716b;
const enamel=0x127077, opal=0xffc67c;
const cladding=-5.5, roof=-6, shop=-7, pennant=-8;
const glazing=-6.5, crown=-7.5, trim=-8.5;
export const lamp=-9, setback=.76;
const bead=-9.5;
export const rigid=tag=>tag!==pennant&&tag!==bead;
export const streetside=tag=>tag<=cladding&&tag>-10;

export function concourse(surface) {
  function face(vertices,tint,glow=0,panels) {
    surface(vertices,tint,panels?glow:cladding-glow,panels);
  }
  function pavilion(cx,cz,turn,w,d,h,rise,{steps=0,stall=false,flags=false,radius=0,teal=false}={}) {
    const c=Math.cos(turn),s=Math.sin(turn);
    const point=radius
      ? (x,y,z)=>[cx+(radius+z)*Math.sin(turn+x/radius),y,cz+(radius+z)*Math.cos(turn+x/radius)]
      : (x,y,z)=>[cx+c*x+s*z,y,cz-s*x+c*z];
    const tint=teal?enamel:bronze;
    const floor=steps*.185;
    const color=teal?1:0;
    function rectangle(x0,x1,z0,z1,y) {
      return [point(x0,y,z1),point(x1,y,z1),point(x1,y,z0),point(x0,y,z0)];
    }
    function walls(a,b,paint) {
      for(let i=0;i<a.length;i++){
        const j=(i+1)%a.length;
        face([a[i],a[j],b[j],b[i]],paint);
      }
    }
    function beam(x,z,rx,rz,y,top,paint) {
      const a=rectangle(x-rx,x+rx,z-rz,z+rz,y);
      const b=rectangle(x-rx,x+rx,z-rz,z+rz,top);
      walls(a,b,paint);
      face(a.reverse(),paint);
      face(b,paint);
    }
    function dais() {
      const width=w+.12;
      let start=-d-steps*.374;
      for(let i=0;i<=steps;i++){
        const y=i*.185;
        const stop=i===steps?d:start+.374;
        if(i) {
          const tread=rectangle(-width,width,start,stop,y);
          face(tread,i===steps?slate:granite);
          for(const j of [1,3]){
            const a=tread[j],b=tread[(j+1)%4];
            face([[a[0],0,a[2]],[b[0],0,b[2]],b,a],iron);
          }
        }
        const next=i===steps?0:y+.185;
        const edge=rectangle(-width,width,stop,stop,y);
        face([edge[1],edge[0],point(-width,next,stop),point(width,next,stop)],i===steps?slate:i%3?iron:brass);
        start=stop;
      }
    }
    if(steps)dais();
    const spring=h-.34;
    for(const sign of [-1,1]){
      const x=sign*(w-.25);
      for(const z of [-d+.61,d-.61]){
        const pier=(y,r)=>[point(x-r,y,z+r),point(x+r,y,z+r),point(x,y,z-r)];
        const base=pier(floor+.49,.16),neck=pier(spring-.45,.108);
        walls(pier(floor,.254),base,slate);
        walls(base,neck,tint);
        walls(neck,pier(spring,.245),brass);
      }
      const soffit=rectangle(x-.25,x+.25,-d,d,spring);
      const fascia=soffit.map(([u,,v],j)=>{
        const inside=sign>0?j===0||j===3:j===1||j===2;
        return [u,h+(inside?rise*5/6/w:0),v];
      });
      walls(soffit,fascia,iron);
      face(soffit.reverse(),opal,lamp,[[0,-d,d],[1,-d,d],[1,d,d],[0,d,d]]);
      const [u,,v]=point(x,spring,d*.47);
      const phase=13.72*u+5.31*v;
      const create=(x,y,z)=>[u+x,spring+y,v+z];
      const tips=[create(-.051,-.139,.036),create(.051,-.139,.036),create(0,-.139,-.053)];
      for(let i=0;i<3;i++){
        const a=tips[i],b=tips[(i+1)%3],uv=[phase-Math.floor(phase),spring-floor,0];
        face([a,b,create(0,0,0)],opal,bead,[uv,uv,uv]);
        face([b,a,create(0,-.226,0)],opal,bead,[uv,uv,uv]);
      }
    }
    const rib=(u,y,z)=>point(w*u,h+rise*(1-u*u)+y,z);
    const segments=6;
    for(let i=0;i<segments;i++){
      const a=2*i/segments-1,b=2*(i+1)/segments-1;
      const panel=y=>[rib(a,y,d),rib(b,y,d),rib(b,y,-d),rib(a,y,-d)];
      face(panel(.21),iron,roof,[[a,d,color],[b,d,color],[b,-d,color],[a,-d,color]]);
      const [u,v,r,s]=panel(0);
      face([u,s,r,v],tint,.21);
      for(const z of [-d,d]){
        const edge=[rib(a,0,z),rib(b,0,z),rib(b,.21,z),rib(a,.21,z)];
        face(z>0?edge:edge.reverse(),i===2||i===3?brass:tint);
      }
    }
    for(const u of [-1,1]){
      const edge=[rib(u,0,d),rib(u,0,-d),rib(u,.21,-d),rib(u,.21,d)];
      face(u>0?edge:edge.reverse(),bronze);
    }
    if(stall){
      const x=w-.63,z=d-.88,lintel=Math.min(h-.7,floor+3.77);
      const perimeter=y=>rectangle(-x,x,-z,z,y);
      walls(perimeter(floor),perimeter(floor+.5),iron);
      const low=perimeter(floor+.5),high=perimeter(lintel);
      for(let i=0;i<4;i++){
        const j=(i+1)%4,bays=Math.max(2,Math.round(1.56*(i%2?z:x)));
        face([low[i],low[j],high[j],high[i]],iron,shop,[[0,0,color],[bays,0,color],[bays,1,color],[0,1,color]]);
      }
      beam(0,0,x+.22,z+.23,lintel,lintel+.22,tint);
    }
    if(flags){
      for(const sign of [-1,1]){
        const x=sign*(w-.48);
        for(let i=0;i<4;i++){
          const a=i*.25,b=(i+1)*.25;
          const fabric=(t,z)=>point(x,spring-t*2.33,z);
          const cloth=[fabric(a,.68),fabric(a,-.68),fabric(b,-.68),fabric(b,.68)];
          const uv=[[0,a,sign],[1,a,sign],[1,b,sign],[0,b,sign]];
          face(cloth,iron,pennant,uv);
          face(cloth.reverse(),iron,pennant,uv.reverse());
        }
      }
    }
  }
  function moulding(wall,profile) {
    face(wall,iron,trim,[[0,0,profile],[1,0,profile],[1,1,profile],[0,1,profile]]);
  }
  function passage(route,columns=[],{entrance=false,lantern=false,levelY=deck}={}) {
    const normals=route.slice(1).map(([x,z],i)=>{
      const [u,v]=route[i],length=Math.hypot(x-u,z-v);
      return [(z-v)/length,(u-x)/length];
    });
    const ring=route.map(([x,z,w],i)=>{
      const [a,b]=normals[i-1]??normals[i],[c,d]=normals[i]??normals[i-1];
      const factor=w/(1+a*c+b*d);
      const p=(s,y)=>[x+factor*(a+c)*s,levelY+y,z+factor*(b+d)*s];
      if(lantern)return [p(-1,0),p(1,0),p(1,.26),p(.77,1.14),p(.65,1.27),p(0,2.91),p(-.65,1.27),p(-.77,1.14),p(-1,.26)];
      return [p(-1,0),p(1,0),p(1,.45),p(1,2.55),p(.78,2.81),p(0,3.12),p(-.78,2.81),p(-1,2.55),p(-1,.45)];
    });

    if(entrance)surface(ring[0].filter((_,i)=>i!==2&&i!==8).reverse(),bronze);
    const mirrored=section=>section.map((_,i)=>section[(10-i)%9]);
    if(lantern)for(const [left,right,rail,head,eave,ridge,farEave,farHead,farRail] of [mirrored(ring[0]),ring.at(-1)]){
      moulding([left,right,rail,farRail],1);
      face([farRail,rail,head,farHead],iron,glazing,[[0,0,1],[2,0,1],[1.54,1,.77],[0,1,.77]]);
      moulding([farHead,head,eave,farEave],2);
      face([farEave,eave,ridge],bronze,crown,[[-1,0,0],[1,0,0],[0,1,0]]);
    }
    for(let i=1;i<route.length;i++){
      const [x,z]=route[i],[u,v]=route[i-1];
      const bays=Math.round(Math.hypot(x-u,z-v)/1.13);
      const a=ring[i-1],b=ring[i];
      for(let j=0;j<a.length;j++){
        const k=(j+1)%a.length;
        const wall=[a[j],a[k],b[k],b[j]];
        if(entrance&&i===1){
          surface(wall,j===0?iron:bronze,[0,0,cladding,cladding]);
        }else if(j===4||j===5){
          const l=j-5;
          face(wall,iron,roof,[[l,0,-bays],[l+1,0,-bays],[l+1,bays,-bays],[l,bays,-bays]]);
        }else if(j===0)face(wall,iron);
        else{
          const low=+(j>5),band=Math.min(j,a.length-j);
          const finish=band===1?0:1;
          face(wall,iron,band===2?glazing:trim,[[0,low,finish],[0,1-low,finish],[bays,1-low,finish],[bays,low,finish]]);
        }
      }
    }
    for(const [x,z,r] of columns){
      const level=(width,y)=>[[x-width,y,z+width],[x+width,y,z+width],[x,y,z-width]];
      const ankle=level(r,0),shoulder=level(r*.84,levelY-.98),cap=level(r+.34,levelY);
      for(let j=0;j<ankle.length;j++){
        const k=(j+1)%ankle.length;
        moulding([ankle[j],ankle[k],shoulder[k],shoulder[j]],2);
        face([shoulder[j],shoulder[k],cap[k],cap[j]],bronze);
      }
    }
  }
  function interchange(x,z,w,d) {
    const tier=(y,a=w,b=d)=>[[x-a,y,z+b],[x+a,y,z+b],[x+a,y,z-b],[x-a,y,z-b]];
    const span=(a,b)=>Math.hypot(a[0]-b[0],a[2]-b[2]);
    const radius=Math.min(w,d);
    const gallery=deck+3.43+radius*1.61;
    const panels=[tier(0,.79,.81),tier(.48,.85,.87),tier(deck-.79,.85,.87),tier(deck),tier(deck+3.24),tier(deck+3.43,w+.08,d+.08),tier(gallery,w*.74,d*.74)];
    for(let i=1;i<panels.length;i++){
      const low=panels[i-1],high=panels[i];
      for(let j=0;j<4;j++){
        const k=(j+1)%4;
        const wall=[low[j],low[k],high[k],high[j]];
        if(i===2||i===6){
          const ratio=span(high[j],high[k])/span(low[j],low[k]);
          face(wall,iron,glazing,[[0,0,1],[2,0,1],[2*ratio,1,ratio],[0,1,ratio]]);
        }else if(i===1)face(wall,iron);
        else moulding(wall,i===4?2:1);
      }
    }
    const eaves=panels.at(-1);
    for(let j=0;j<4;j++){
      const patina=j%2;
      face([eaves[j],eaves[(j+1)%4],[x,gallery+radius*1.03,z]],bronze,crown,[[-1,0,patina],[1,0,patina],[0,1,patina]]);
    }
    return {
      west:(width,shift=0)=>[x-w,z+shift,width],
      east:(width,shift=0)=>[x+w,z+shift,width],
      north:(width,shift=0)=>[x+shift,z-d,width],
      south:(width,shift=0)=>[x+shift,z+d,width],
    };
  }

  const deck=5.37;
  const junction=interchange(-49.67,32.57,1.61,1.58);
  const south=interchange(-38.17,44.38,1.48,1.65);
  const market=interchange(-34.58,32.57,1.43,1.49);
  const square=interchange(-38.17,52.8,1.08,1.37);
  const east=interchange(26.22,34.55,1.49,1.48);
  const avenue=interchange(26.22,53.78,1.49,1.42);
  const garden=interchange(-12.96,54.01,1.37,1.18);
  passage([junction.south(1.16,-.28),[-49.95,44.57,1.16],south.west(1.37,.19)],
    [[-50.12,39.4,.48],[-47.74,44.83,.49]]);
  passage([junction.east(1.42),market.west(1.42)]);
  passage([market.south(1.02),[-34.58,44.01,1.02],south.east(1.02,-.37)],
    [[-34.58,38.3,.51]]);
  passage([south.south(.99),square.north(.99)]);
  passage([east.south(1.4),avenue.north(1.4)],[[26.22,39.2,.44],[26.22,47.74,.44]]);
  passage([market.east(1.38),[-27,32.57,1.36],[-24.97,32.57,.91],
    [-24.97,42.64,.86],[-12.96,42.64,.85],garden.north(1.27)],
    [[-24.97,38.29,.49],[-22.53,42.64,.47],[-13.1,44.21,.43]]);
  const promenade={lantern:true,levelY:6.43};
  passage([[-10.49,57.41,1.35],[-10.49,67.9,1.35]],
    [[-11.29,58.95,.2],[-11.29,61.78,.2],[-11.29,65.04,.2]],promenade);
  const across=Math.PI/2;
  pavilion(-18.58,28.34,across,2.78,4.76,7.23,2.14,{steps:5,stall:true});
  pavilion(19.26,29.14,-across,3.47,5.74,6.65,2.62,{steps:4,stall:true,teal:true});
  const court=(turn,w,d,radius,h,rise,steps,stall,teal)=>
    pavilion(1,36.5,turn,w,d,h,rise,{radius,steps,stall,teal});
  court(0,4.25,2.12,10.06,6.64,2.35,4,false,true);
  court(Math.PI,3.53,1.79,9.26,6.31,1.68,5,true,false);
  for(const side of [-1,1]){
    court(side*.86,3.47,2.46,10.07,5.89,1.82,5,true,false);
    court(side*1.61,3.51,2.42,10.27,7.23,2.17,5,false,true);
    court(side*2.37,3.45,2.03,10.04,6.21,1.63,4,true,side<0);
  }
  passage([[-49.78,18.028,1.01],[-49.78,19.76,1.04],[-48.28,22.14,1.33],
    [-48.28,28.28,1.29],[-49.67,30.31,1.13],junction.north(1.16)],
    [[-48.28,25.74,.56]],{entrance:true});
  passage([[-28.38,16.69,2.01],[-12.06,16.69,2.01]],
    [[-27.61,16.15,.39],[-21.76,16.15,.51],[-13.22,16.15,.45]],promenade);
  passage([[13.16,16.69,2.01],[27.83,16.69,2.01]],
    [[13.91,15.45,.39],[19.38,16.15,.51],[26.1,16.15,.45]],promenade);
  pavilion(-27.15,-1.29,Math.PI,2.02,5.94,6.82,1.63,{steps:5,stall:true,teal:true});
  pavilion(26.27,-.76,Math.PI,1.34,5.84,5.27,1.36,{steps:4,stall:true});
  pavilion(-34.29,18.43,across,1.61,5.38,6.38,1.13,{flags:true,teal:true});
  pavilion(-6.32,20.03,across,2.36,5.08,6.58,1.41,{flags:true});
  pavilion(7.28,20.12,across,2.31,5.67,6.23,1.71,{teal:true});
}

const plaza=24.5;
export function southConcourse({attributes:{position},index}) {
  let end=0;
  while(end<index.count && position.getZ(index.getX(end))>plaza) end++;
  return end;
}

export const motion=`
  const float metalwork=${cladding};
  const float skylight=${roof}.;
  vec3 weathered(vec3 p,vec4 panel,vec4 head,float t){
    if(panel.a==${pennant}.) {
      vec2 delta=p.xz-head.xy;
      float along=dot(delta,head.zw);
      float across=abs(dot(delta,vec2(-head.w,head.z)));
      float wake=(1.-smoothstep(1.,12.,across))*(1.-smoothstep(1.,7.,abs(along+2.)));
      float hem=panel.y;
      vec2 breeze=rainSlope(t-.19*hem,p.z*.72,.5);
      float wave=sin(2.89*t+1.9*panel.x+.37*p.x-4.3*hem);
      vec2 lean=-breeze+head.zw*wake*.36;
      p.xz+=hem*hem*(lean+vec2(.03,.082+.12*wake)*wave);
      p.y+=hem*hem*(.024+.28*dot(lean,lean)+.02*wave);
    }else if(panel.a==${bead}){
      float cycle=fract(panel.x+t*(.36+.23*panel.x));
      float release=smoothstep(.37,.64,cycle);
      float elapsed=max(0.,(cycle-.64)/.36);
      float fall=(panel.y-.23)*elapsed*elapsed;
      p.xz-=rainSlope(t,p.z*.72,.5)*fall*.09;
      p.y-=fall-(1.-release)*.1;
    }
    return p;
  }
`;

export const glass=`
  const float skylight=${roof}.;
  float fillet(float d,float width,float aa){
    return 1.-smoothstep(width-aa,width+aa,abs(d));
  }
  float pendantOffset(float bay){
    return 3.*abs(fract((bay+1.)/3.)-.5);
  }
  float galleryPool(float bay){
    float d=pendantOffset(bay);
    return 1./(1.+3.7*d*d);
  }
  vec3 galleryGlass(vec2 uv,vec3 sight,vec3 metal,float sky,float rim,float spec){
    vec2 dx=dFdx(uv),dy=dFdy(uv);
    vec3 ex=dFdx(sight),ey=dFdy(sight);
    vec2 aa=max(vec2(.003),.55*(abs(dx)+abs(dy)));
    float detail=1.-smoothstep(.035,.11,max(aa.x,aa.y));
    vec3 brass=vec3(.39,.19,.063)*(.51+rim+spec);
    vec3 blue=vec3(.026,.066,.109)*(.45+.64*sky+rim);
    vec3 amber=vec3(1.,.446,.143);
    float light=galleryPool(uv.x);
    vec2 edge=vec2(.5-abs(fract(uv.x)-.5),min(uv.y,1.-uv.y));
    float frame=min(edge.x-.046,2.*edge.y-.105);
    float bevel=max(aa.x,2.*aa.y);
    vec3 room=blue+amber*(.022+.21*light);
    if(detail>0.){
      vec3 normal=normalize(cross(ex,ey));
      vec3 along=cross(ey*dx.x-ex*dy.x,normal);
      vec3 up=cross(ey*dx.y-ex*dy.y,normal);
      float facing=abs(dot(normal,sight))/length(sight);
      vec2 slope=vec2(dot(along,sight),dot(up,sight))/(length(up)*length(sight)*max(facing,.08));
      vec2 back=uv+.24*slope;
      float pool=galleryPool(back.x);
      float post=abs(fract(back.x*.5)-.5);
      float opening=smoothstep(.036-aa.x,.045+aa.x,post)*smoothstep(.14,.2,back.y)*(1.-smoothstep(.69,.84,back.y));
      float ceiling=fillet(back.y-.77,.019,.009+aa.y);
      float dado=fillet(back.y-.24,.018,.009+aa.y);
      float sill=1.-smoothstep(.02,.16,abs(back.y-.09));
      float glow=pool*(.046+.37*smoothstep(.31,.66,back.y));
      vec3 inside=vec3(.004,.009,.017)+amber*((.014+glow)*opening+(.047+.42*pool)*sill);
      inside+=brass*dado+amber*ceiling*(.14+pool);
      vec2 lamp=uv+.105*slope;
      vec2 lens=vec2(pendantOffset(lamp.x),lamp.y-.525);
      float chain=fillet(lens.x,.016,aa.x)*smoothstep(.03,.06,lens.y);
      float opal=fillet(lens.x+abs(lens.y)*.62,.058,aa.x)*fillet(lens.y,.065,aa.y);
      inside=mix(inside,metal,chain);
      inside+=amber*(.68/(1.+135.*dot(lens,lens))+opal*2.7);
      float rail=fillet(lamp.y-.3,.026,aa.y);
      inside=mix(inside,metal*.33,rail);
      inside+=brass*(.93+light)*fillet(lamp.y-.328,.014,aa.y);
      float contact=smoothstep(.0,.14,frame)*(1.-smoothstep(.78,.97,uv.y));
      float reflected=fract(.37*(uv.x-.43*slope.x)-.11*uv.y)-.5;
      float reflection=fillet(reflected,.122,.046+aa.x);
      float glint=fillet(reflected-.084,.012,.007+.43*aa.x);
      float horizon=smoothstep(.18,.53,uv.y)*(1.-smoothstep(.74,.95,uv.y));
      vec3 pane=inside*(.22+.78*contact)*smoothstep(.08,.34,facing)+blue*(.35+.38*uv.y);
      pane+=blue*(.85*reflection+1.63*glint)*horizon;
      pane+=vec3(.29,.48,.67)*(.32*spec+.23*rim);
      float fan=abs(fract(uv.x)-.5)+1.74*(uv.y-.94);
      float grille=fillet(abs(fan+.07)-.07,.014,aa.x+aa.y);
      float bar=fillet(uv.y-.707,.015,aa.y);
      pane=mix(pane,brass,grille*smoothstep(.7,.73,uv.y));
      pane=mix(pane,metal,bar);
      room=mix(room,pane,detail);
    }
    float lip=fillet(frame+.016,.012,bevel);
    return mix(metal+brass*lip,room,smoothstep(-bevel,bevel,frame));
  }
  vec3 arcadeLight(vec4 panel,vec3 p,float sky,float rim,float spec,float time,vec2 size,vec3 sight){
    vec2 uv=panel.xy;
    vec3 metal=vec3(.056,.047,.049)+vec3(.34,.183,.052)*(.41*rim+spec);
    if(abs(panel.a-(${glazing}))<.25)return galleryGlass(vec2(uv.x/panel.z,uv.y),sight,metal,sky,rim,spec);
    if(abs(panel.a-(${crown}))<.25){
      float a=.53*(size.x+size.y),w=1.-uv.y,x=abs(uv.x);
      float hip=w-x;
      float seam=min(abs(x-.48*w),x);
      float course=fract(uv.y*3.4-.32);
      float reveal=smoothstep(.0,.115,hip)*smoothstep(.0,.21,uv.y);
      float roll=fillet(hip,.052,a);
      float fold=fillet(seam,.019,a);
      float joint=fillet(min(course,1.-course),.036,size.y*1.7);
      float shine=fillet(hip-.097,.014,a)+fillet(uv.y-.098,.016,a);
      vec3 copper=mix(vec3(.309,.119,.043),vec3(.034,.147,.159),panel.z);
      vec3 plate=copper*(.17+.39*reveal+.32*uv.y+.42*x+.38*rim+.68*spec);
      plate+=vec3(.061,.117,.163)*sky*(.14+course);
      plate*=.7+.3*smoothstep(.015,.19,seam);
      vec3 ribs=vec3(.48,.241,.073)*(.48+spec+.38*sky);
      plate=mix(plate,metal,max(fold,joint*.61));
      plate+=ribs*(.74*shine+.41*fillet(seam-.037,.012,a));
      return mix(plate,ribs,max(roll,smoothstep(.86,.93,uv.y)));
    }
    if(abs(panel.a-(${trim}))<.25){
      float x=.5-abs(fract(uv.x)-.5);
      float y=min(uv.y,1.-uv.y);
      float pool=galleryPool(uv.x);
      vec3 brass=vec3(.46,.214,.072)*(.41+.35*sky+.59*spec+rim);
      if(panel.z>1.5){
        float foot=smoothstep(.0,.19,y);
        float flute=fillet(x-.11,.017,.013+size.x*.5);
        return (metal+vec3(.017,.032,.058))*(.27+.57*foot)+brass*(flute*.57+fillet(y-.067,.018,.53*size.y));
      }
      float bolt=fillet(x,.045,.53*size.x);
      float lip=fillet(uv.y-.71,.068,.53*size.y);
      vec3 band=mix(metal,brass,.13+.28*panel.z)*(.36+.64*smoothstep(.04,.31,y));
      return mix(band,brass*(.5+.47*pool),max(bolt*.52,lip));
    }
    if(abs(panel.a-skylight)<.25){
      vec2 grid=uv*vec2(3.,panel.z<0.?1.:.92);
      vec2 dist=.5-abs(fract(grid)-.5);
      vec2 pixel=max(vec2(.007),min(vec2(.48),size*vec2(1.65,.51)));
      vec2 rib=1.-smoothstep(vec2(.042,.038)-pixel,vec2(.042,.038)+pixel,dist);
      float spine=fillet(uv.x,.059,size.x+.008);
      float frame=max(rib.x,rib.y);
      float lane=floor(uv.y*3.7);
      float phase=lane*2.387+p.x*.063;
      float speed=1.94+.48*cos(1.53*lane);
      float streak=abs(fract(uv.y*3.7)-.5);
      float track=(1.-smoothstep(.024,.13+size.y*2.,streak))/(1.+31.*size.y*size.y);
      float film=track*(1.-smoothstep(.09,.18,size.y))*smoothstep(-.35,.94,cos(6.28*abs(uv.x)-time*speed+phase));
      if(panel.z<0.){
        float pitch=abs(uv.x);
        float falloff=smoothstep(.0,.48,min(uv.y,-panel.z-uv.y))*(1.-smoothstep(.79,1.,pitch));
        float shadow=smoothstep(.03,.19,dist.y)*smoothstep(.02,.21,dist.x);
        float pool=galleryPool(uv.y);
        vec3 pane=vec3(.033,.084,.131)*(.51+.54*sky+.86*rim+1.13*film);
        pane+=vec3(.54,.246,.089)*(.034+.53*pool)*(.14+.86*shadow)*(1.-pitch*.57);
        pane*=.42+.58*falloff;
        pane+=vec3(.27,.39,.52)*spec*(.26+.44*shadow);
        float bead=fillet(dist.y-.072,.019,size.y*.51);
        vec3 cap=vec3(.53,.243,.071)*(.53+.31*sky+.63*spec);
        return mix(mix(pane+cap*.47*bead,metal*.61,frame),cap,spine);
      }
      float room=.5+.5*sin(3.31*floor(grid.y)+p.z*.43);
      vec3 opal=mix(vec3(.22,.114,.052),vec3(.036,.154,.16),panel.z);
      vec3 vault=opal*(.56+.71*room+.33*(1.-abs(uv.x)));
      vault+=vec3(.18,.41,.66)*(.08+.44*sky+.61*rim+.56*film);
      vault+=vec3(.96,.77,.48)*(.69*spec+.16*fillet(abs(uv.x)-.87,.036,size.x+.01));
      return mix(mix(vault,metal,frame),vec3(.45,.225,.079)*(.77+sky+spec),spine);
    }
    if(abs(panel.a-(${shop}.))<.25){
      float bay=floor(uv.x);
      vec2 d=.5-abs(fract(uv)-.5);
      vec2 edge=smoothstep(vec2(.04,.056)-size*.53,vec2(.04,.056)+size*.53,d);
      float bar=fillet(uv.y-.72,.023,.006+size.y*.51);
      float blinds=.5+.5*sin(bay*1.731+p.x*.73+p.z*.57);
      float shade=smoothstep(.0,.19,uv.y)*(1.-smoothstep(.82,.97,uv.y));
      float row=fillet(uv.y-.82,.053,.011+size.y*.56);
      float inset=fillet(fract(uv.x)-.5,.29,.018+size.x*.49);
      vec3 room=mix(vec3(1.,.38,.1),vec3(.99,.68,.29),panel.z)*(.13+.82*shade+.82*row);
      vec3 window=vec3(.04,.106,.176)*(.81+rim)+room*(.16+.74*blinds)*(.63+.36*inset);
      return mix(metal,window,edge.x*edge.y*(1.-bar));
    }
    if(abs(panel.a-(${pennant}.))<.25){
      vec2 q=vec2(uv.x-.5,1.73*(uv.y-.43));
      float ring=fillet(length(q)-.275,.046,.012+size.x);
      float rail=fillet(abs(uv.y-.5)-.411,.024,.009+size.y);
      float mark=fillet(abs(q.x)+abs(q.y),.145,.012+size.x);
      vec3 silk=mix(vec3(.74,.061,.033),vec3(.011,.416,.39),step(0.,panel.z));
      vec3 crest=mix(silk,vec3(1.,.624,.18),max(rail,max(ring,mark)));
      return crest*(.62+.24*cos(7.*uv.x-2.8*uv.y)+.25*rim);
    }
    if(abs(panel.a-(${lamp}.))<.25){
      float lens=fillet(uv.x-.5,.194,.012+size.x*.53)*smoothstep(${setback-.09},${setback+.09},panel.z-abs(uv.y));
      return mix(metal,vec3(2.83,1.42,.47),lens);
    }
    return vec3(.19,.36,.51)*(.4+rim)+vec3(1.,.61,.26)*(spec+.47);
  }
`;
