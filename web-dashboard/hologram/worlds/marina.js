export { marinaFragment } from './marina-light.js';

const stone=0xecd2a5, bronze=0x825331, glass=0x335867, leaf=0x294729;

export function marina(box,beam) {
  const slab=(y,w,h,d,c,z=-92,k)=>box(38,y,z,w,h,d,c,0,0,0,k);
  slab(1,23.6,1,11,bronze);
  slab(2,23,1,10,glass,-92,3);
  slab(2.6,23.5,.4,10.4,stone,-92,42);
  for(let i=-11;i<=11;i+=2) box(38+i,2,-86.98,.17,1,.23,stone);
  for(let i=-10;i<=10;i++) {
    if(i%3) box(38+i,2.89,-87.27,1,.37+.12*Math.sin(i),.59,i%2?leaf:0x526632,.045,0,0,23);
  }
  slab(23.5,21.6,.6,3.2,glass,-94.4);
  for(const x of [30,38,46]) {
    box(x,13,-94.4,5.4,20.6,3.2,glass,0,0,0,16);
    box(x,3.33,-87.93,2.56,.12,.91,bronze,0,0,0,21);
    let base=2.7;
    for(const h of [6.86,12.72,18.58,23.3]) {
      const z=-88.23-.178*(h-2.7);
      for(const side of [-1,1]) {
        const depth=4.8-.109*h;
        box(x+side*2.54,(base+h)/2,-94+depth/2,.58,h-base,depth,stone,0,0,0,42);
        if(h<23) box(x+side*.94,h+.69,z+.21,2.13,1.58+.26*Math.sin(x+h+side),.96,side<0?0x628633:leaf,0,0,0,24);
        else box(x+side*1.96,3.32,-87.7,1.92,1.69,1.63,0x517e36,0,0,0,24);
      }
      if(h<23) box(x,h-.51,z+.48,3.61,1.45,.34,leaf,0,0,0,43);
      base=h;
    }
    for(let i=0;i<=9;i++) {
      const u=x+(i-4.5)*.6, f=j=>1-((j-4.5)/6)**2;
      if(i<9) box(u+.3,13,-90.5,.6,20.6,4.8,glass,0,0,0,18,f(i),f(i+1));
      beam([u,2.7,-92.9+4.8*f(i)],[u,23.3,-92.9+1.2*f(i)],i%9 ? .066 : .25,.23,stone);
    }
  }
  for(let i=0;i<12;i++) {
    const angle=i=>Math.PI*i/12, x=i=>-Math.cos(angle(i)), r=i=>Math.sin(angle(i))**.72;
    const a=x(i), b=x(i+1), l=r(i), h=r(i+1);
    const arc=(y,w,t,d,c,z=-94,k=19)=>box(38+w*(a+b)/2,y,z,w*(b-a),t,d,c,0,0,0,k,l,h);
    arc(23.6,11.9,.7,6.9,stone);
    arc(24,12,.12,7.2,stone);
    arc(24.16,11.9,.2,7,glass);
    arc(24.31,12,.1,7.2,0xc69869);
    arc(24.4,9.8,.09,3.94,stone,-92.7);
    arc(24.47,9.6,.07,3.72,glass,-92.7,20);
    const rail=j=>[38+12*x(j),24.82,-94+3.6*r(j)];
    beam(rail(i),rail(i+1),.056,.06,stone);
    const [u,,z]=rail(i);
    box(u,24.56,z,.06,.52,.06,bronze);
  }
  box(50,24.56,-94,.06,.52,.06,bronze);
  for(const x of [28.8,30,34.5,40.8,46,47.8]) {
    const z=Math.abs(x-38)>9?-95.29:-95.74, y=26.5+Math.sin(x*4)*.76;
    const crown=[x+.32+.16*Math.cos(x),y,z];
    box(x,24.55,z,1.65,.4,1.24,leaf,0,0,0,23);
    box(x-.23,24.78,z+.2,.88,.6,.87,0x617c31,.18,x,0,23);
    beam([x,24.4,z],crown,.11,.11,bronze);
    for(let i=0;i<6;i++) {
      const a=i*Math.PI/3+x;
      const frond=(r,h)=>[crown[0]+r*Math.cos(a),y+h,z+r*Math.sin(a)];
      const bend=frond(.66,.31+i*.062);
      beam(crown,bend,.12,.38,leaf);
      const drop=.24+i*.15, reach=.53+.17*Math.cos(a);
      box(...frond(.66+reach/2,bend[1]-y-drop/2),Math.hypot(reach,drop),.11,.51,
        i%2?leaf:0x729243,-Math.atan2(drop,reach),-a,0,22);
    }
  }
  for(const pair of [31.6,36,38.4,42.7]) {
    for(const x of [pair,pair+.7]) {
      box(x,24.47,-95.22,.53,.22,1.04,stone,0,0,0,44);
      box(x,24.72,-95.86,.53,.1,.63,stone,0,0,.86,44);
    }
    box(pair+1.25,24.63,-95.39,.19,.55,.19,stone,0,0,0,21);
    box(pair+.35,25.16,-95.61,.073,1.6,.073,bronze);
    box(pair+.35,25.73,-95.61,2.04,.46,1.91,0xffe7bb,0,.26,0,41);
  }
}

export const marinaVertex=`
  if(kind>=18. && kind<=20.) {
    float r=mix(section.y,section.z,local.x+.5);
    if(kind==18.) pos.z=(local.z+.5)*r*(.625-.75*local.y)-.5;
    else {
      pos.z*=r;
      n.x-=n.z*local.z*(section.z-section.y)*length(part[2].xyz)/length(part[0].xyz);
      if(origin.y<23.9) pos.z*=.88+.24*local.y;
    }
  } else if(kind==22.) pos.z*=.54-local.x;
  else if(kind==41.) {
    pos.xz*=.54-.92*local.y;
    n.y+=2.*(abs(n.x)+abs(n.z));
  }
  else if(kind==23.) pos.xz*=.84-local.y*.32;
`;
