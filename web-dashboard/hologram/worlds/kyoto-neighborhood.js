import { trees } from './kyoto-groves.js';

const wood=0,tile=1,paper=2,lamp=3,leaf=4,slope=5,brass=6,stone=7,bark=8,cloth=9;
const {cos,sin,PI}=Math;

function quarter(THREE){
  let seed=5927;
  const random=()=> (seed=seed*16807%2147483647)/2147483647;
  const positions=[],indices=[],finish=[],coords=[],lots=[];
  let center;
  function face(kind,tone,points,uv){
    const first=positions.length/3;
    for(const [i,p] of points.entries()){
      positions.push(...p);
      lots.push(center?.[0]??p[0],center?.[1]??p[2]);
      finish.push(kind,tone,0);
      coords.push(...(uv?.[i]??[+(i===1||i===2),+(i>1)]));
      if(i>1) indices.push(first,first+i-1,first+i);
    }
  }
  const hill=(a,r)=>Math.max(0,r-97)*(.244+.079*cos(5*a)+.047*sin(11*a)+.032*sin(21*a));
  const polar=(a,r,y)=>[r*sin(a),y,-r*cos(a)];
  const terrain=[];
  function grade([x,,z]){
    for(const [[ax,ay,az],[bx,by,bz],[cx,cy,cz]] of terrain){
      const det=(bx-ax)*(cz-az)-(bz-az)*(cx-ax);
      const u=((x-ax)*(cz-az)-(z-az)*(cx-ax))/det;
      const v=((z-az)*(bx-ax)-(x-ax)*(bz-az))/det;
      if(u>=0&&v>=0&&u+v<=1) return Math.max(0,ay+u*(by-ay)+v*(cy-ay));
    }
    return 0;
  }
  let previous;
  for(let j=0;j<=96;j++){
    const a=(28+j*3.15)*PI/180;
    const row=[96,115,151,186,211].map((d,k)=>{
      const r=d+8*random()-4;
      const h=k===0||k===4||!j||j===96 ? -2 : hill(a,r)+4*random()-2;
      return polar(a,r,h);
    });
    if(previous) for(let i=0;i<4;i++){
      const [a,b,c,d]=[previous[i],row[i],row[i+1],previous[i+1]];
      face(slope,random(),[a,b,c,d]);
      terrain.push([a,b,c],[a,c,d]);
    }
    previous=row;
  }
  function lot(degrees,radius,tiers=0,jitter=9,garden){
    const a=degrees*PI/180,r=radius+jitter*(random()-.5);
    seed=712+Math.floor(degrees*15337+radius*7351);
    const [x,,z]=polar(a,r,0);
    center=[x,z];
    const y=r<105?0:Math.max(hill(a,r),grade([x,0,z]));
    const angle=a+(random()-.5)*(tiers?.95:.54);
    const point=(u,h,v)=>[x+u*cos(angle)-v*sin(angle),y+h,z+u*sin(angle)+v*cos(angle)];
    const near=r<105,detail=near||tiers;
    const w=tiers?9:7+3*random(),d=tiers?9:5.5+2*random();
    const eave=tiers?19:radius<80?9+6*random():10+random()*12;
    const start=positions.length,lights=[];
    const hand=random()>.5?-1:1;
    const entrance=tiers?0:-hand*w*.25;
    const sill=tiers?3:1.38;
    function panel(kind,tone,p,left,right,low,high,v){
      face(kind,tone,[p(left,low,v),p(right,low,v),p(right,high,v),p(left,high,v)],
        kind===wood?[[left,low],[right,low],[right,high],[left,high]]:null);
    }
    function box(u,h,v,b,height,depth,tone,kind=wood){
      const bottom=[[-b,-depth],[b,-depth],[b,depth],[-b,depth]].map(([s,t])=>point(u+s,h,v+t));
      const top=bottom.map(([x,y,z])=>[x,y+height,z]);
      for(let i=0;i<4;i++){
        const k=(i+1)%4;
        face(kind,tone,[bottom[i],bottom[k],top[k],top[i]]);
      }
      face(kind,tone,top);
    }
    const sides=[point,(u,h,v)=>point(v,h,-u),(u,h,v)=>point(-u,h,-v),(u,h,v)=>point(-v,h,u)];
    function roof(h,width,depth,rise,awning){
      const ridge=awning?width-2:tiers?.62:width*.43;
      for(const [i,p] of sides.entries()){
        const side=i%2,b=side?depth:width,f=side?width:depth;
        const cuts=detail&&!awning?[-1,-.64,0,.64,1]:!detail&&i?[-1,1]:[-1,0,1];
        const run=side?width-ridge:depth-(awning?depth-2:.45);
        const edge=(u,t,drop=0)=>{
          const span=b-t*(side?depth-(awning?depth-2:.45):width-ridge);
          const lift=(tiers?1.85:.91)*u**4*(1-t);
          return [p(u*span,h+rise*t*(.41+.59*t)+lift-drop,f-run*t),[u*span,t*run]];
        };
        for(let j=1;j<cuts.length;j++){
          const l=cuts[j-1],q=cuts[j];
          face(wood,.32,[edge(l,0,.6),edge(q,0,.6),edge(q,0),edge(l,0)].map(e=>e[0]));
          if(detail){
            const overhang=awning?1.93:tiers?6:2.5;
            const inner=u=>p(u*(b-overhang),h-1.11,f-overhang);
            face(wood,.24,[edge(l,0,.6)[0],edge(q,0,.6)[0],inner(q),inner(l)]);
          }
          let last=0;
          for(const t of awning?[1]:[.55,1]){
            const strip=[edge(l,last),edge(q,last),edge(q,t),edge(l,t)];
            face(tile,.7+.4*random(),strip.map(e=>e[0]),strip.map(e=>e[1]));
            last=t;
          }
        }
      }
      if(!awning) box(0,h+rise-.12,0,ridge+.31,.71,.51,.29);
    }
    const tint=random();
    const inset=tiers?3.1:1.37;
    const footing=-y-1;
    box(0,footing,0,w+inset,sill-footing,d+inset,.77+tint*.28,stone);
    if(detail){
      const tread=tiers?.8:1;
      const foot=count=>grade(point(entrance,0,d+inset+count*tread));
      let steps=3;
      while(y+sill-foot(steps)>.62*steps) steps++;
      const riser=(y+sill-foot(steps))/steps;
      for(let j=0;j<steps;j++){
        const width=tiers?5.1:2.47;
        box(entrance,footing,d+inset+(.5+j)*tread,width-.075*j,
          sill-riser*j-footing,tread/2,.97,stone);
      }
      const top=(tiers?eave:eave>16?eave/2:eave)-.82;
      const half=tiers?3.9:w*.21;
      for(const sign of [-1,1]){
        const x=entrance+sign*(half+.17);
        box(x,sill,d+.37,.19,top-sill,.24,.56);
        if(near){
          const center=entrance+sign*half*.5;
          panel(cloth,tint,point,center-half*.47,center+half*.47,
            top-3.33-.31*random(),top-.32,d+.71);
        }
      }
      box(entrance,top-.32,d+.53,half+.68,.41,.45,.45);
    }
    for(let k=0;k<(tiers||1);k++){
      const b=w-k*1.27,f=d-k*1.27,h=eave+k*10;
      const floors=!tiers&&h>16?2:1;
      for(const [i,p] of sides.entries()){
        const span=i%2?f:b,front=i%2?b:f;
        panel(wood,.52+tint,p,-span,span,k?h-10:sill-.17,h+.3,front);
        if(i===2||(!detail&&i)) continue;
        const bays=i?2:4;
        for(let j=0;j<bays;j++){
          const l=span*(2*j/bays-1),q=l+2*span/bays;
          for(let level=0;level<floors;level++){
            const door=detail&&!i&&!k&&level===floors-1&&Math.abs((l+q)/2-entrance)<span*.26;
            const top=h-1.2-level*h/floors;
            const low=door?sill:tiers&&!k?5:Math.max(top-7,top-h/floors+2.81);
            const glow=!door&&random()<.24?.036:.31+random()*(tiers?1.26:.84);
            panel(paper,glow,p,l+.29,q-.29,low,top,front+.11);
            lights.push([...p((l+q)/2,(low+top)/2,front+.42),glow]);
          }
        }
      }
      const rise=tiers?6:3.8+random()*2;
      roof(h,b+(tiers?6:2.5),f+(tiers?6:2.5),rise,false);
      if(floors===2&&near) roof(h/2,b+1.93,f+1.93,1.92,true);
      if(detail&&(k||floors===2)){
        const rail=k?h-8.4:h/2+.86;
        box(0,rail,f+.78,b+.6,.41,1,.39);
        box(0,rail+1.92,f+1.69,b+.62,.25,.23,tiers?2.31:.57);
        for(let j=-3;j<=3;j++) panel(wood,.47,point,j*b*.32-.15,j*b*.32+.15,rail,rail+2.21,f+1.69);
      }
      if(k===tiers-1){
        for(const [height,size,length] of [[0,.32,10.6],[.6,1.2,.8],[2,.91,.32],[3,.8,.32],[4,.7,.32],[8.8,.53,.9]])
          box(0,h+rise+height,0,size,length,size,1,brass);
      }
    }
    if(near){
      const l=hand,at=l*(w-.84),v=d+1.43,h=eave>16?eave/2:eave;
      const heat=1+random();
      let ring;
      for(const [offset,size] of [[-4.7,.51],[-4,.95],[-1.4,.95],[-.6,.51]]){
        const next=Array.from({length:6},(_,i)=>point(at+size*sin(i*PI/3),h+offset,v+size*cos(i*PI/3)));
        if(!ring) face(wood,.25,next);
        if(ring) for(let i=0;i<6;i++){
          const j=(i+1)%6;
          face(lamp,heat,[ring[i],ring[j],next[j],next[i]]);
        }
        ring=next;
      }
      box(at,h-.62,v,.53,1.85,.53,.28);
      lights.push([...point(at,h-2.4,v),4]);
      const fence=d+5.1;
      panel(wood,1.21,point,Math.min(0,l*w),Math.max(0,l*w),-.3,3.5,fence);
      box(l*w/2,3.47,fence,w/2+.4,.39,.49,.47);
      for(let j=0;j<=2;j++) box(l*w*j/2,-.18,fence,.32,4.51,.32,.74);
    }
    function maple(u,v,height,tone,width=1){
      let ms=seed;
      const mr=()=>(ms=ms*16807%2147483647)/2147483647;
      for(let k=near?66:31;k--;) random();
      const spin=mr()*6.28,lean=cos(spin)*height*.085;
      const base=point(u,footing,v);
      const fork=point(u+lean,height*.45,v+.64);
      function limb(a,b,r,s){
        const ring=(p,size)=>[0,2.094,4.189].map(t=>[p[0]+size*cos(t),p[1],p[2]+size*sin(t)]);
        const lo=ring(a,r);
        if(s<=.12){
          for(let j=0;j<3;j++) face(bark,tone,[lo[j],lo[(j+1)%3],b]);
          return;
        }
        const hi=ring(b,s);
        for(let j=0;j<3;j++){
          const k=(j+1)%3;
          face(bark,tone,[lo[j],lo[k],hi[k],hi[j]]);
        }
      }
      if(near){
        const knee=point(u-lean*.28,height*.21,v+.32);
        limb(base,knee,.85,.6);
        limb(knee,fork,.6,.42);
      }else limb(base,fork,.86,.48);
      const arms=near?5:4;
      const pads=4;
      for(let j=0;j<arms;j++){
        const crown=j===arms-1;
        const rank=crown?1:(j+mr()*.4)/(arms-1);
        const a=spin+j*2.4;
        const reach=width*height*(crown?.055:.19-.055*rank);
        const tip=(f,h)=>point(u+lean+reach*f*cos(a),height*h,v+.64+reach*f*(.22+.78*sin(a)));
        const top=crown?.93+.06*mr():.65+.26*rank,end=tip(1,top);
        if(near){
          const bend=tip(.48,top-.085);
          limb(fork,bend,.27,.18);
          limb(bend,end,.18,.075);
        }else limb(fork,end,.31,.085);
        for(let m=0;m<pads;m++){
          const r1=mr(),r2=mr(),r3=mr();
          const theta=a+(m-1.5)*1.34+(r2-.5)*.28,dx=cos(theta),dz=sin(theta);
          const size=Math.min(4.75,width*height*(.185+.048*r1)*(crown?.95:1));
          const run=size*1.02,pitch=m%2?.86+.15*r2:.44+.14*r2;
          const rise=Math.max(1.2,Math.min(run*1.16,size*pitch));
          const wing=Math.min(4.5,size*.82),bank=(r3-.5)*.14*size;
          const spread=(sx,sy)=>[end[0]+sx*wing*dx-sy*run*dz,end[1]+sy*rise+sx*bank,end[2]+sx*wing*dz+sy*run*dx];
          const shade=Math.max(.33,tone+.14*(rank+r3-.75));
          face(leaf,shade,[spread(-1,-.39),spread(1,-.39),spread(1,.61),spread(-1,.61)]);
        }
      }
    }
    const [along,setback]=garden??[0,tiers?15:near?11:12];
    maple(w+along,d+setback,15+random()*12,.45+random()*.49,radius===101?.68:1);
    if(!near){
      const height=17+random()*24;
      const root=Math.min(0,grade(point(-w-2,0,-d))-y)-1;
      for(let j=0;j<3;j++){
        const a=angle*.41+j*PI/3;
        const cedar=(s,h)=>point(-w-2+s*height*.32*cos(a),h,-d+s*height*.32*sin(a));
        face(leaf,.21*random(),[cedar(-1,root),cedar(1,root),cedar(1,height),cedar(-1,height)]);
      }
    }
    for(let i=start;i<positions.length;i+=3){
      for(const [x,y,z,power] of lights){
        const distance=(positions[i]-x)**2+(positions[i+1]-y)**2+(positions[i+2]-z)**2;
        finish[i+2]+=power*12/(7+distance)**1.36;
      }
    }
  }
  for(const [angle,garden] of [[125],[153,[9,7]],[207],[235,[0,8]]]) lot(angle,75,0,9,garden);
  const courtyards={3:[-5,11],4:[12,11],5:[3,11],8:[-18,11],9:[1,11],10:[-2,7]};
  for(let i=0;i<15;i++){
    const rear=i>=4&&i<=10;
    lot(54+18*i,rear?101:93,0,rear?2:9,courtyards[i]);
  }
  const terraces={6:[10,11],10:[0,11],11:[0,5]};
  for(let i=0;i<21;i++) lot(39+14*i,132,0,9,terraces[i]);
  for(let i=0;i<27;i++) lot(35+10.72*i,176,i===14?4:i===5||i===22?3:0,9,i===13?[-3,11]:null);
  const geometry=new THREE.BufferGeometry();
  for(const [name,data,size] of [['position',positions,3],['finish',finish,3],['uv',coords,2],['lotCenter',lots,2]])
    geometry.setAttribute(name,new THREE.Float32BufferAttribute(data,size));
  geometry.setIndex(indices);
  return geometry;
}

const fragmentShader=`
  uniform sampler2D grain,grove;
  uniform vec3 viewer;
  uniform float cool,clock;
  varying vec3 p,paint;
  varying vec2 q;
  float joint(float x,float thickness,float px){
    float line=1.-smoothstep(thickness,thickness+min(.32,px),abs(fract(x+.5)-.5));
    return mix(line,2.*thickness,smoothstep(.27,.86,px));
  }
  void main(){
    vec3 n=normalize(cross(dFdx(p),dFdy(p)));
    vec3 v=normalize(viewer-p);
    vec3 key=vec3(-.48,.79,.38);
    float sky=max(0.,dot(n,key));
    float rim=pow(1.-clamp(dot(n,v),0.,1.),3.);
    float range=length(p.xz);
    vec2 grit=clamp((texture2D(grain,(p.xz+p.y)*.043).rg-.5)*18.,-.5,.5);
    vec2 mottling=clamp((texture2D(grain,(p.xz+vec2(.73,-.43)*p.y)*.008).rg-.5)*23.,-.5,.5);
    vec2 px=max(vec2(.008),fwidth(q));
    vec3 footprint=fwidth(p);
    float cloud=texture2D(grain,vec2(.005*p.x+.003*p.z+.004*clock,.021*p.y-.001*p.z)).r;
    if(p.y<0.) discard;
    float k=paint.x,t=paint.y;
    vec3 gold=mix(vec3(1.,.372,.096),vec3(.27,.81,1.),cool);
    vec3 skyBlue=vec3(.091,.197,.361);
    vec3 spill=gold*paint.z/(1.+.47*paint.z);
    vec3 c;
    if(k<.5){
      float boards=joint(q.x,.042,px.x);
      float grainLine=sin(38.*q.x+3.2*mottling.y+grit.x);
      float plank=.84+.29*grit.r+.14*sin(1.81*floor(q.x))+.076*grainLine*(1.-smoothstep(.04,.19,px.x));
      c=vec3(.079,.029,.021)*t*plank*(.48+sky)+spill*.24;
      c*=1.-.56*boards;
      c+=vec3(.13,.053,.018)*joint(q.y*.254,.053,px.y*.254)*(.38+.62*sky);
      c+=skyBlue*(.052+.24*rim+.19*sky*sky);
    }else if(k<1.5){
      float flute=fract(q.x+.5)-.5;
      float roll=exp(-43.*flute*flute);
      float sharp=1.-smoothstep(.21,.84,px.x);
      float seam=joint(q.y,.038,px.y);
      float glint=exp(-91.*(flute+.088)*(flute+.088));
      vec3 ridge=dFdx(p)*dFdy(q.y)-dFdy(p)*dFdx(q.y);
      vec3 wet=normalize(n+sharp*flute*roll*12.*ridge/max(.00001,length(ridge)));
      float gloss=pow(max(0.,dot(wet,normalize(v+key))),27.);
      float sheen=.12+.43*sky+rim*.36+1.38*gloss+sharp*(.54*glint-.21*roll);
      float course=joint(q.y-.124,.018,px.y);
      float drip=fract(.61*clock+q.y*.31+sin(floor(q.x+.5)*4.8));
      float bead=sharp*glint*(1.-smoothstep(.03,.11+px.y*.19,abs(drip-.5)));
      c=skyBlue*t*sheen*(.84+.36*grit.g+.23*mottling.x)*(1.-.74*seam);
      c+=spill*.045+vec3(.109,.156,.217)*(course+1.46*bead);
      c+=vec3(.18,.32,.48)*(1.-smoothstep(.04,.26+px.y,q.y));
    }else if(k<2.5){
      float bars=max(joint(q.x*3.,.046,px.x*3.),joint(q.y*5.,.043,px.y*5.));
      float frame=max(joint(q.x,.047,px.x),joint(q.y,.036,px.y));
      vec2 bulb=q-vec2(.5+.21*sin(19.*t),.38);
      float glow=exp(-6.*dot(bulb,bulb));
      float wick=.96+.04*sin(2.6*clock+32.*t);
      vec3 silk=gold+vec3(0.,.122,.094)*(1.-cool)*glow;
      c=silk*t*wick*(.31+.97*glow+.19*grit.x+.22*mottling.y);
      c=(c+skyBlue*(.08+.15*rim))*(1.-.91*bars)*(1.-.87*frame);
      float shade=smoothstep(.65,.98,q.y);
      float shutters=joint(9.*q.x,.14,9.*px.x)*(1.-smoothstep(.05,.31,t));
      c=c*(1.-.38*shade)+vec3(.058,.071,.103)*shutters;
    }else if(k<3.5){
      c=mix(gold,vec3(1.,.08,.021),step(1.44,t)*(1.-cool))*t;
      c*=.95+.14*grit.y+.15*cos(p.y*17.)-.56*rim;
      c+=vec3(.42,.33,.18)*pow(1.-rim,6.);
    }else if(k<4.5){
      float maple=step(.29,t);
      vec2 seed=vec2(step(.5,fract(t*37.)),maple);
      vec4 tree=texture2D(grove,(.98*q+.01+seed)*.5);
      float lod=clamp(log2(max(length(fwidth(q)*256.),1.)),0.,4.);
      if(tree.a<mix(.42,.2,lod*.25)) discard;
      vec3 vn=dot(n,v)<0.?-n:n;
      vec2 dq=q-vec2(.5,.46);
      vec3 domed=normalize(mix(vn,normalize(vec3(dq.x*1.1,.82+q.y*.38,dq.y*1.1)),maple*.62));
      float dSky=max(0.,dot(domed,key)),top=smoothstep(-.25,.85,domed.y);
      float contact=mix(.66,1.08,smoothstep(.04,.78,q.y))*(.74+.26*top);
      float shift=clamp(tree.b+.2*mottling.y,0.,1.);
      vec3 autumn=mix(mix(vec3(.18,.026,.038),vec3(.55,.11,.04),smoothstep(.34,.66,t)),vec3(.65,.36,.088),smoothstep(.64,1.,t));
      autumn=mix(autumn,vec3(.25,.22,.072),smoothstep(.64,.96,shift)*.38);
      float sheen=pow(max(0.,dot(domed,normalize(v+key))),18.)*maple;
      float back=pow(clamp(dot(-v,key),0.,1.),2.)+.35*(1.-top);
      vec3 trans=mix(vec3(.56,.16,.045),vec3(.74,.44,.095),shift)*tree.g*tree.r*(.3+.5*back+.34*dSky)*maple;
      vec3 bough=mix(vec3(.014,.076,.074)*(.3+.42*q.y+.36*sky+.16*mottling.x),autumn*contact*(.38+.54*dSky+.18*mottling.x),maple)*(.28+.96*tree.r+.12*grit.x)+trans+skyBlue*(.055+.2*dSky+.28*sheen);
      c=mix(vec3(.044,.02,.017),bough,smoothstep(.06,.34,tree.g))+.26*spill*(.42+.58*tree.g)*mix(1.,mix(1.15,.52,smoothstep(-.5,.4,domed.y)),maple);
    }else if(k<5.5){
      vec3 pigment=mix(vec3(.017,.046,.057),vec3(.043,.087,.092),t);
      float cluster=smoothstep(-.44,.42,mottling.y+.24*grit.x);
      c=pigment*(.48+.92*sky)*(.63+.69*cluster+.51*grit.x+.62*grit.y);
      c+=vec3(.114,.055,.022)*sky*smoothstep(.21,.68,mottling.x+.47*grit.y);
      c+=vec3(.04,.05,.093)*rim;
    }else if(k<6.5){
      c=vec3(.56,.24,.056)*(.29+sky+rim);
    }else if(k<7.5){
      float row=p.y*.71;
      float block=mix(p.x,p.z,step(.71,abs(n.x)))*.29+floor(row)*.5;
      float jointing=max(joint(row,.026,footprint.y*.71),joint(block,.034,.29*length(footprint.xz)));
      c=vec3(.062,.081,.119)*t*(.68+.39*grit.x+.43*mottling.y+.7*sky);
      c+=spill*.28+skyBlue*(.12+.61*rim)*max(n.y,0.);
      c*=1.-.59*jointing*(1.-max(n.y,0.));
      float lip=1.-smoothstep(.018,.09+px.y*.31,1.-q.y);
      c+=vec3(.089,.137,.194)*lip*max(0.,n.y);
      c*=.57+.43*smoothstep(0.,.91,p.y);
    }else if(k<8.5){
      c=vec3(.047,.018,.013)*(.53+.38*grit.y+sky)+.14*spill+skyBlue*(.057+.18*sky*rim);
    }else{
      float fold=.77+.2*cos(q.x*12.+.42*sin(clock*1.8+p.z))+.15*grit.x;
      vec3 indigo=mix(vec3(.017,.046,.103),vec3(.23,.026,.033),step(.64,t));
      float seal=length((q-vec2(.5,.42))*vec2(.63,1.));
      float stitch=max(joint(q.x,.045,px.x),joint(q.y,.038,px.y));
      c=(indigo+skyBlue*.16+.076*spill)*fold;
      c+=vec3(.59,.38,.16)*(.37*stitch+1.-smoothstep(.022,.049+.4*px.y,abs(seal-.16)));
    }
    float valley=1.-smoothstep(4.,43.,p.y+84.*(cloud-.5));
    float air=smoothstep(61.,216.,range);
    float mist=air*(.51+.29*valley)+.046*smoothstep(39.,103.,range);
    vec3 dusk=mix(vec3(.068,.105,.211),vec3(.16,.206,.318),valley);
    c+=skyBlue*(.042+.163*rim)*air;
    gl_FragColor=vec4(mix(c,dusk,mist),1.);
    #include <tonemapping_fragment>
    #include <colorspace_fragment>
  }
`;

export function neighborhood(THREE,kit,street){
  const viewer=new THREE.Vector3(0,51,149);
  kit.prepareView(eye=>viewer.copy(eye));
  const pixels=street.scenery?street.scenery('kyoto/grove',trees):trees();
  const grove=new THREE.DataTexture(pixels,512,512);
  grove.magFilter=THREE.LinearFilter;
  grove.minFilter=THREE.LinearMipmapLinearFilter;
  grove.generateMipmaps=true;
  grove.needsUpdate=true;
  const material=new THREE.ShaderMaterial({
    side:THREE.DoubleSide,fragmentShader,
    uniforms:{grove:{value:grove},clock:kit.phase?.time??{value:0},viewer:{value:viewer},vista:street.vista,grain:{value:kit.textures?.acquire('grain')??null},
      cool:{value:kit.style==='holographic'?1:0}},
    vertexShader:street.perspective+`
      attribute vec3 finish;
      attribute vec2 lotCenter;
      uniform float clock;
      varying vec3 p,paint;
      varying vec2 q;
      void main(){
        p=position;
        q=uv;
        paint=finish;
        if(abs(finish.x-4.)<.5||abs(finish.x-8.)<.5||finish.x>8.5){
          float gust=sin(.86*clock+.06*position.x+.08*position.z);
          float swell=sin(1.48*clock+.11*position.x-.07*position.z);
          float tremor=sin(2.45*clock+.34*position.x+.27*position.z);
          float ground=max(0.,length(position.xz)-97.)*.244;
          float sway=smoothstep(2.,28.,position.y-ground);
          if(finish.x>8.5) sway=.38*(1.-uv.y);
          float breeze=sway*(.32*gust+.12*swell+.05*tremor);
          p.xz+=vec2(.88,.38)*breeze;
          if(finish.x<4.5) p.y+=.08*uv.y*sway*tremor;
        }
        vec2 axis=vista.xy;
        float distanceBack=dot(axis,vista.z>0.?lotCenter:p.xz);
        if(vista.z>0. && finish.x!=${slope}. && distanceBack<=0.){
          gl_Position=vec4(2.,0.,0.,1.);
          return;
        }
        p.y=mix(-1.,p.y,smoothstep(0.,48.,distanceBack));
        gl_Position=projectionMatrix*modelViewMatrix*street(p);
        ${street.depth}
      }
    `,
  });
  material.addEventListener('dispose',()=>grove.dispose());
  const build=()=>quarter(THREE);
  const geometry=street.scenery?street.scenery('kyoto/neighborhood',build):build();
  const mesh=new THREE.Mesh(geometry,material);
  mesh.name='Higashiyama terraces';
  mesh.frustumCulled=false;
  mesh.userData.light=true;
  mesh.raycast=()=>{};
  kit.root.add(mesh);
}
