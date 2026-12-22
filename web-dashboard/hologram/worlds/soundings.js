const {cos,sin,PI}=Math;

const shoals=[
  [55.5,-65,-46.2,2.51,[3.4,8.3,9.6,14,6.2,4.4,2]],
  [55.5,-41.8,-23.8,2.51,[1.1,5.6,6.8,10,14.4,8.9,3.2]],
  [55.5,-21.6,-2.7,2.51,[4.4,8.5,8.3,13.1,10.4,9.4,7.5,3.2]],
  [55.5,1.3,12.95,2.51,[8.4,11,10.2,7.8]],
  [55.5,16.2,40.6,2.51,[2.6,10.2,14.3,11.4,8.6,7.2,3.3,2,3.8]],
  [70.35,-75.1,-56.2,3.64,[1.3,5.2,4.7,8.9,9.7,7.1,3.4]],
  [70.35,-53,-32,3.64,[2.8,5.1,12.7,13.6,9.8,7.6,5.4,1.7]],
  [70.35,-20.6,-.8,3.64,[.9,3.2,7.5,9.2,8.4,11.6,9.1,4.3]],
  [70.35,7.2,30.3,3.64,[5.6,12.5,10.9,9.8,6.4,6.2,8.3,5.3,1.9]],
  [70.35,35.7,49.9,3.64,[1.6,2.3,7.9,8.6,6.2,2.5]],
];

function cliffLine(r) {
  function line(angle,sign){
    return 'dot(p,vec2('+(sign*cos(angle/r)).toFixed(6)+','+(-sign*sin(angle/r)).toFixed(6)+'))';
  }
  return shoals.filter(row=>row[0]===r).map(([,start,end])=>{
    return 'limit=min(limit,max('+line(start,-1)+','+line(end,1)+'));';
  }).join('\n');
}

const buttress=[[-1,1.1],[.84,.96],[.97,.66,0,0,.06]];
const boulder=[[-1,1],[.86,.7]];
const secondLedge=9.3;

const bank=shoals[0],cape=shoals.find(row=>row[0]!==bank[0]);

export const keelRock=`
  float outerSurf(vec2 p) {
    float r=length(p);
    if(p.y<11.||r<46.||r>82.)return 30.;
    float limit=30.;
    float rim;
    if(r<60.) {
      ${cliffLine(bank[0])}
      rim=abs(r-${bank[0]})-${bank[3]};
    } else {
      ${cliffLine(cape[0])}
      rim=abs(r-${cape[0]})-${cape[3]};
    }
    return max(limit,rim);
  }
`;

export function soundings(add,index,points) {
  let seed=1892629;
  function random(){
    seed=(Math.imul(seed,1664525)+1013904223)>>>0;
    return seed/4294967296;
  }
  const smooth=t=>t*t*(3-2*t);
  function stone(radius,arc,off,breadth,depth,top,tiers,faces,sod){
    const color=[0,.09+.79*random(),sod,0];
    const turn=random(),yaw=(random()-.5)*.7,c=cos(yaw),s=sin(yaw);
    const split=faces>6?Math.floor(random()*faces):-1,lean=(random()-.5)*.5;
    const rim=Array.from({length:faces},(_,i)=>{
      const a=(i+turn+.38*random())*PI*2/faces,u=cos(a),v=sin(a);
      const reach=(.8+.27*random())/(u**4+v**4)**.25;
      return [u*reach,v*reach,random(),smooth(random())];
    });
    const place=(u,v,y)=>{
      const a=(arc+u)/radius,r=radius+off+v;
      return add(r*sin(a),y,r*cos(a),...color);
    };
    let last;
    for(const [level,scale,shift=0,bite=0,chip=.13] of tiers){
      const ring=rim.map(([x,z,scar,broken],i)=>{
        const reach=(scale-bite*broken)*(.87+.2*random())*(i===split&&level>0?.62:1);
        const rise=Math.max(0,level),u=breadth*(x*reach+lean*rise),v=depth*(z*reach-shift);
        const y=level<0?-1.7:top*(level-chip*scar)-.13*u-.17*v*level;
        return place(u*c+v*s,v*c-u*s,y);
      });
      for(let i=0;last&&i<faces;i++){
        const j=(i+1)%faces;
        index.push(last[i],ring[i],last[j],last[j],ring[i],ring[j]);
      }
      last=ring;
    }
    const u=breadth*lean,v=-depth*(tiers.at(-1)[2]??0);
    const summit=place(u*c+v*s,v*c-u*s,top);
    for(let i=0;i<faces;i++)index.push(summit,last[(i+1)%faces],last[i]);
    return summit;
  }
  function tuft(x,y,z){
    const turn=random()*2*PI;
    for(let i=0;i<9;i++){
      const a=i*2.4+turn,s=sin(a),c=cos(a);
      const h=.65+random()*.94;
      const k=.32+random()*.87;
      const first=add(x-.14*s,y-.32,z+.14*c,.061,.08,.016,1);
      add(x+.14*s,y-.32,z-.14*c,.064,.087,.019,1);
      add(x+.36*k*c-.13*s,y+h*.49,z+.36*k*s+.13*c,.24,.31,.062,1,.52,a);
      add(x+.36*k*c+.13*s,y+h*.49,z+.36*k*s-.13*c,.3,.33,.073,1,.52,a);
      add(x+k*c,y+h,z+k*s,.83,.67,.23,1,1,a);
      index.push(first,first+1,first+2,first+1,first+3,first+2,first+2,first+3,first+4);
    }
  }
  for(const [r,a,b,w,heights]of shoals){
    const step=(b-a)/heights.length;
    heights.forEach((h,i)=>{
      const s=a+(i+.36+.28*random())*step,top=h*1.035;
      const ledge=.34+.2*random();
      const pillar=[[-1,1.1],[ledge,1.04],[ledge+.02,.99,.02,.32]];
      if(top>secondLedge)pillar.push([.68,.99,0,.24]);
      pillar.push([.9,.92,0,.14],[.98,.68,-.04,0,.05]);
      const summit=stone(r,s,-.05*w,(.8+.4*random())*step,.84*w,top,pillar,8,.5+.4*random());
      if(top>5.2)tuft(...points.slice(3*summit,3*summit+3));
      const side=i%3===1?-1:1;
      stone(r,s+step*(.7*random()-.35),.5*w*side,(.46+.24*random())*step,.44*w,.9+top*(.32+.32*random()),buttress,6,.35+.6*random());
      for(const end of [-1,1])stone(r,s+step*(.24*end+.3*random()),.7*w*(random()<.7?side:-side),(.2+.17*random())*step,.24*w,.7+1.5*random(),boulder,5,.2);
    });
  }
  const pine=[.143,.07,.029,4],iron=[.028,.042,.056,4],chalk=[.69,.66,.5,4];
  const vermilion=[.77,.067,.014,4],amber=[1.24,.541,.097,5];
  function netLoft(r,arc) {
    const canvas=[.81,.58,.34,7],paint=[.42,.062,.021,7],trim=[.85,.78,.61,7];
    const spruce=[.127,.048,.021,7],planks=[.282,.152,.064,7],copper=[.041,.142,.156,7];
    const slate=[.037,.063,.089,7],turquoise=[.033,.27,.25,7];
    const s=sin(arc/r),c=cos(arc/r);
    const deck=8.45,eave=deck+3.37,peak=eave+1.88;
    const end=points.length/3;
    for(let i=0;i<end;i++){
      const x=points[3*i],z=points[3*i+2],q=x*c-z*s,d=x*s+z*c-r;
      const fade=Math.max(0,Math.min(1,(Math.abs(q)-6.91)*.34));
      if(Math.abs(d)>5.8||fade===1)continue;
      const ht=points[3*i+1];
      points[3*i+1]=Math.min(ht,deck-.55+fade*9.8);
    }
    function v(x,y,z,hue) {
      return add(c*x+s*(r+z),y,c*(r+z)-s*x,...hue);
    }
    function face(a,b,c,d,hue){
      const i=v(...a,hue);
      v(...b,hue);
      v(...c,hue);
      v(...d,hue);
      index.push(i,i+1,i+2,i,i+2,i+3);
    }
    function board(x,y,z,w,h,t,hue){
      const a=x-w/2,b=x+w/2,u=y+h,c=z-t/2,d=z+t/2;
      face([a,u,d],[b,u,d],[b,u,c],[a,u,c],hue);
      face([a,y,c],[b,y,c],[b,y,d],[a,y,d],hue);
      face([a,y,d],[b,y,d],[b,u,d],[a,u,d],hue);
      face([b,y,c],[a,y,c],[a,u,c],[b,u,c],hue);
      face([b,y,d],[b,y,c],[b,u,c],[b,u,d],hue);
      face([a,y,c],[a,y,d],[a,u,d],[a,u,c],hue);
    }
    for(let j=-2;j<=2;j++){
      for(const side of [-1,1]){
        board(j*2.86,-1.16,side*1.45,.34,deck+1.27,.34,spruce);
        board(j*2.86,deck+.095,side*1.45,.386,.11,.386,trim);
      }
      board(j*2.86,deck-.71,0,.32,.35,3.99,spruce);
    }
    for(let i=0;i<14;i++){
      board((i-6.5)*.9,deck-.36,0,.882,.36,3.84,i%3?planks:canvas);
    }
    const length=3.46,wall=1.39;
    board(0,deck,0,length*2,3.37,2*wall,paint);
    for(const side of [-1,1]){
      const u=side*length;
      const i=v(u,eave,wall,paint);
      v(u,eave,-wall,paint);
      v(u,peak,0,paint);
      index.push(i,i+1,i+2);
      const roof=(a,b,rise,material)=>{
        const reach=1.81*side,lip=eave-.22+rise;
        face([a,lip,reach],[b,lip,reach],[b,peak+rise,0],[a,peak+rise,0],material);
      };
      roof(-3.87,3.87,0,copper);
      for(let j=-6;j<=6;j++)roof(j*.61-.045,j*.61+.046,.065,j%3?turquoise:slate);
      board(0,eave-.38,1.8*side,7.76,.22,.13,trim);
      for(let x of [-3.28,3.28])board(x,deck,1.435*side,.21,3.29,.15,trim);
      for(let x of [-1.97,1.97]){
        board(x,deck+1.04,1.448*side,1.57,1.501,.142,slate);
        board(x,deck+1.18,1.525*side,1.29,1.19,.035,amber);
        board(x,deck+1.14,1.567*side,.085,1.34,.076,spruce);
        board(x,deck+1.73,1.567*side,1.36,.081,.076,spruce);
        board(x,deck+.97,1.515*side,1.7,.14,.34,trim);
      }
      board(0,deck,1.431*side,1.46,2.7,.18,copper);
      board(0,deck+2.63,1.54*side,1.83,.21,.47,canvas);
      board(3.5*side,deck,0,.19,2.76,1.86,spruce);
      board(3.614*side,deck,0,.08,2.67,1.55,turquoise);
      board(3.66*side,deck+1.32,0,.062,.86,.84,amber);
      for(let j=0;j<3;j++){
        const x=side*(4.17+.61*j);
        board(x,deck,1.33,.135,.98,.132,slate);
        board(x,deck,-1.33,.135,.98,.132,slate);
      }
      for(const z of [-1.33,1.33])board(4.8*side,deck+.96,z,1.57,.11,.14,canvas);
      board(4.42*side,deck,-.17,.91,.82,.94,planks);
      for(let k of [0,.32,.65])board(4.42*side,deck+.061+k,-.17,1.02,.122,1.02,spruce);
    }
    board(0,peak-.023,0,7.85,.18,.22,turquoise);
    board(2.3,peak-.92,-.45,.63,2.26,.61,paint);
    board(2.3,peak+1.29,-.45,.79,.2,.75,slate);
  }
  netLoft(bank[0],-31.78);
  function marker(r,s,bottom,levels,fabric){
    const c=cos(s/r),d=sin(s/r);
    function vertex(x,y,z,tint,weight=0) {
      return add(d*(r+z)+c*x,bottom+y,c*(r+z)-d*x,...tint,weight,s);
    }
    let prev;
    for(const [y,w,tint]of levels){
      const pos=(angle,height,width)=>vertex(width*cos(angle),height,width*sin(angle),tint);
      if(prev){
        const [h,f]=prev;
        const first=pos(0,h,f);
        pos(0,y,w);
        for(let j=1;j<=8;j++){
          const t=j*PI/4;
          const i=pos(t,h,f);
          pos(t,y,w);
          index.push(i-2,i-1,i,i,i-1,i+1);
        }
        if(levels.at(-1)[0]===y)for(let j=2;j<8;j++)index.push(first+1,first+2*j+1,first+2*j-1);
      }
      prev=[y,w];
    }
    if(!fabric)return;
    const [tip]=prev;
    for(let j=0;j<=8;j++){
      const t=j/8;
      const shade=j<4?vermilion:chalk;
      const flag=[...shade.slice(0,3),6];
      const i=vertex(4.38*t,tip-.28-.26*t,.026,flag,t);
      vertex(3.24*t,tip-2.11+.54*t,.026,flag,t);
      if(j)index.push(i-2,i,i-1,i-1,i,i+1);
    }
  }
  marker(bank[0],-8.6,6.82,[[0,.28],[2.9,.21,pine],[3.8,.17,chalk],[4.65,.16,vermilion],[5.27,.16,chalk],[5.68,.22,iron]],true);
  marker(cape[0],-63.1,6.3,[[0,.51],[3.6,.38,iron],[5.1,.34,chalk],[5.7,.47,iron],[6.3,.42,amber],[6.8,.03,iron]],false);
  marker(cape[0],23.91,5.7,[[0,.33],[3.96,.27,pine],[5.15,.23,chalk],[6.14,.18,vermilion],[6.31,.22,iron]],true);
}
