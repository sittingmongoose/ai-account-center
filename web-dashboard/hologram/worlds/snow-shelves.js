import { alpineNoise as noise } from './alpine-ice.js';
import { stationX, stationZ, spanX, spanZ, cableLength, cableHeight, boughClearance } from './lift-clock.js';
import { cabinX, cabinZ } from './snow-clearing.js';

const { abs, sin, cos, hypot, max, min } = Math;

function ease(x,lo,hi) {
  const t = max(0,min(1,(x-lo)/(hi-lo)));
  return t*t*(3-2*t);
}

function cut(a,b,radius) {
  const overlap = max(0,radius-abs(a-b));
  return min(a,b)-.25*overlap*overlap/radius;
}

export function bootTrail(x,z) {
  const w=z-cabinZ-4.45;
  const turn=w-7.86;
  const bend=3.82*Math.exp(-.079*turn*turn);
  const dx=x-cabinX+.91*w-1.43*sin(.48*w)-bend;
  const tangent=-.91+.686*cos(.48*w)-.158*turn*bend;
  return hypot(dx/Math.sqrt(1+tangent*tangent),max(0,-w,w-17.4));
}

function cableFrame(x,z) {
  const along=((stationX-x)*spanX+(z-stationZ)*spanZ)/cableLength;
  const cross=abs(((x-stationX)*spanZ+(z-stationZ)*spanX)/cableLength);
  const road=hypot(max(0,-along-1.85,along-cableLength-1.85),cross);
  const stop=hypot(max(0,abs(along+1.1)-2.5),max(0,cross-1.1));
  return {along,road,stop};
}

function terminal(x,z) {
  const {along,road,stop}=cableFrame(x,z);
  const span=cableHeight((along-2.8)/cableLength)-5.22;
  return min(span+max(0,road-2.28)*3.25,.31+max(0,stop-1.36)*2.16);
}

export function cableHold(x,z) {
  const {road,stop}=cableFrame(x,z);
  return max(1-ease(road,2.28,3.72),1-ease(stop,1.36,2.8));
}

export const benchSpan = {rim:54, x:62, foot:67.5, near:-16, far:65};
const groveSpan = {x:65, near:-16, far:65, dx:11, dz:10};

export function benchStage(x,z) {
  return z<=10 && abs(x)<=38;
}

function passHeight(x,z) {
  const axis=38.5-.365*(x-14)-.0049*(x-14)**2;
  const reach=max(0,abs(z-axis)-7.2);
  return 7.74+.132*max(0,abs(x-14)-6)+.94*reach;
}

export function plinthFloor(x,z) {
  return .24-1.12*hypot(max(0,abs(x-cabinX+.82)-3.62),max(0,abs(z-cabinZ-.38)-4.03));
}

function sideSight(x) {
  return .657*(abs(x)-35.5)-.74;
}

function benchWeight(z) {
  return ease(z,10,14)*(1-ease(z,54,65));
}

export function benchFlank(x,z) {
  return ease(abs(x),38,44)*ease(z,-16,-6)*(1-ease(z,21,29));
}

function cabinDeck(dx,dz) {
  return ease(dx,2.68,4.12)*(1-ease(dx,5.62,7.3))*(1-ease(abs(dz-.89),3.5,5.23));
}

const courtDepth = 4.42;
const pathWidth = 1.27;
export const driftReach = 4;

function cabinClearing(dx,dz) {
  return hypot(max(0,abs(dx)-4.3),max(0,abs(dz)-courtDepth));
}

export function chaletHold(x,z) {
  return 1-ease(cabinClearing(x-cabinX,z-cabinZ),2,driftReach);
}

export function chaletDrift(x,z) {
  const dx=x-cabinX, dz=z-cabinZ;
  const skirt=ease(abs(dz)-courtDepth,0,1);
  if (dz<0) return skirt;
  const landing=ease(dx,0,pathWidth);
  return skirt*(1-landing)*ease(bootTrail(x,z),.45,pathWidth);
}

export function snowBench(x,z,grade) {
  if (z<=benchSpan.near || z>=benchSpan.far || abs(x)>=benchSpan.x || benchStage(x,z)) return grade;
  const swell=noise(.072*x,.081*z);
  const spur=noise(.137*x-.047*z,.124*z+.059*x);
  const scour=noise(.304*x,.372*z+.58*spur);
  const flute=2.8*(swell-.5)+1.58*(spur-.5)+.52*(scour-.5);
  const east=x+.33*(z-31);
  const head=z+.31*x+flute;
  const shoulder=10.8+2.1*sin(.146*x-.072*z)+flute;
  const tongue=1.62*ease(head,36,38.5)+1.76*ease(head,46,47.9);
  const notch=abs(east+12+2.8*sin(z*.23)+flute);
  const channel=(1-ease(notch,.54,3.43))*ease(z,18,28);
  const gap=abs(head-33.4-2.1*sin(.42*x+.085*z));
  const seam=(1-ease(gap,.12,1.65))*ease(abs(x),5,29);
  const lean=.012*max(0,abs(x)-44)**2;
  const bank=shoulder+tongue+lean-4.5*channel-2.14*seam;
  const ramp=(z-7.42)*.566-.25;
  const rib=(1-ease(abs(head-18),.31,2.5))*.92;
  const gully=abs(z-18.3-1.37*sin(.31*x)-.76*flute);
  const drift=(1-ease(gully,.14,2.45))*(.39+2.22*spur);
  const layers=cut(bank,ramp-1.23*(1-swell)-rib-drift,2.3);
  const corridor=cut(terminal(x,z),passHeight(x,z),1.46);
  let y=cut(layers,corridor,1.92);
  const dx=x-cabinX, dz=z-cabinZ;
  const clearing=cabinClearing(dx,dz);
  const path=bootTrail(x,z);
  const ski=abs(dx-2.-.22*(dz-4.2)-.72*sin(.29*(dz-4.2)));
  const tracks=max(0,path-pathWidth);
  const tow=hypot(ski,max(0,4-dz,dz-12.6));
  const walk=.31+max(0,dz-11.2)*.39+tracks*(1.84+.45*spur);
  const run=.44+max(0,dz-4.3)*.39+max(0,tow-1.02)*1.5;
  const deck=cabinDeck(dx,dz);
  const court=.24+max(0,clearing-.97-deck)*(1.43+.43*spur)-.34*deck;
  const yard=cut(court,min(walk,run),.46);
  y=cut(y,yard,1.21);
  const porch=hypot(dx,dz-3.28);
  const opening=.52+.488*porch+.32*max(0,porch-9.5);
  y=cut(y,opening,1.32);
  const weight=benchWeight(z);
  const flank=benchFlank(x,z);
  const rift=abs(z-.17*abs(x)+1.6*flute);
  const bluff=min(sideSight(x),11.4+flute+1.5*sin(x*.23+z*.43));
  const spine=flank*(bluff-2.77*(1-ease(rift,.5,3.14))-grade);
  const bench=weight*(max(grade*ease(clearing,1.1,4)-.42*deck,y,plinthFloor(x,z))-grade);
  return grade+(flank>0 ? max(spine,bench) : bench);
}

export function benchRunout(x,grade,{root,rim,flank}) {
  const run=rim+(flank-rim)*(abs(x)-benchSpan.rim)/(benchSpan.foot-benchSpan.rim);
  return grade+max(0,min(run,sideSight(x))-grade)*ease(rim-root,0,2);
}

export function nearby(axis,center,reach) {
  let lo = 0, hi = axis.length;
  while (lo<hi) {
    const mid = (lo+hi)>>1;
    if (axis[mid]<center-reach) lo = mid+1;
    else hi = mid;
  }
  let end = lo;
  while (end<axis.length && axis[end]<=center+reach) end++;
  return [max(0,lo-1),min(axis.length,end+1)];
}

export function groveBenches(xs,zs,heights,soil,trees) {
  for (const {x,z,h} of trees) {
    if (z<groveSpan.near || z>groveSpan.far || abs(x)>groveSpan.x) continue;
    const lift=boughClearance(x,z,h);
    const lodge=1.34+.473*hypot(x-cabinX,z-cabinZ);
    const chart=max(.553*(z-6.52)-.16,.631*(abs(x)-35.5)-.26);
    const ceiling=min(chart,passHeight(x,z)+.79,lift,lodge);
    const deck=max(soil(x,z)-.74*(1-ease(hypot(x-cabinX,z-cabinZ),9,11)),ceiling-1.03*h-.23);
    const deckWidth=.61+.155*h;
    const [top,bottom]=nearby(zs,z,groveSpan.dz), [first,last]=nearby(xs,x,groveSpan.dx);
    for(let j=top;j<bottom;j++){
      const dz=abs(zs[j]-z);
      if(dz>groveSpan.dz) continue;
      for(let i=first;i<last;i++){
        const dx=abs(xs[i]-x);
        if(dx>groveSpan.dx) continue;
        const reach=hypot(dx,dz*.87);
        const cap=deck+1.98*max(0,reach-deckWidth);
        const k=j*xs.length+i;
        if(heights[k]>cap-.72) heights[k]=cut(heights[k],cap,.72);
      }
    }
  }
}

const iceFalls = [
  [-11.41,27.6,.21,3.5,1.22,1.26],[-7.57,28.44,.42,4.8,1.64,1.39],
  [-3.5,28.25,.33,4.17,1.33,.84],[-.76,28.56,-.3,3.63,1.51,1.62],[1.83,27.45,-1.08,3.64,1.21,1.26],
  [-31.75,34.76,.55,6.1,1.82,1.62],[-27,36.16,-.17,5.18,1.41,1.46],
  [-22.52,33.62,-.62,3.81,1.38,1.27],[-20.56,33.74,-1.19,2.21,.91,.98],
  [40.6,30.95,.27,6.14,1.55,1.72],[36.97,29.31,1.02,3.5,1.67,1.47],
  [-19.96,48.2,.32,6.63,2.24,1.73],[-14.57,49.87,1.02,4.37,1.8,1.9],
  [-11.83,49.6,-.85,4.83,1.72,.89],[-6.96,48.02,-.04,5.66,2.,1.68],
  [15.1,51.85,-.18,7.03,1.53,2.11],[20.21,50.47,-.67,4.44,1.84,1.69],
  [25.46,49.17,-.27,6.41,2.35,2.21],
];

export function iceShelves(ground) {
  return iceFalls.map(([x,z,angle,width,reach,lip])=>{
    const u=cos(angle), v=sin(angle);
    return {x,z,u,v,width,reach,lip,crest:ground(x,z)+lip};
  });
}

export function ledgeShade(x,z,y,shelves) {
  if (z<17 || z>57 || abs(x)>53) return 1;
  let shadow=0;
  for (const shelf of shelves) {
    const a=x-shelf.x,b=z-shelf.z;
    if (a< -5 || a>16 || b< -10 || b>5 || y>shelf.crest+.5) continue;
    const {u,v,width,reach,crest}=shelf;
    const along=a*u+b*v,cross=b*u-a*v;
    const east=u-.424*v, north=-v-.424*u;
    const s=along/east,t=cross/north;
    const ds=abs(.5*width/east),dt=abs(.83*reach/north);
    const enter=max(0,s-ds,t-dt),leave=min(s+ds,t+dt);
    if (leave<=enter) continue;
    const dark=ease(leave-enter,0,1.29)*ease(crest-y-.45*enter,-.43,.98);
    shadow=max(shadow,dark);
  }
  return 1-.78*shadow;
}

export function cornices(field,ground) {
  for (const {x,z,u,v,width,reach,lip,crest} of ground.ice) {
    const points=[];
    for(const [f,taper,sunk] of [[-.5,.3,true],[-.375,.6,false],[-.25,.85,false],[0,1,false],[.25,.85,false],[.375,.6,false],[.5,.3,true]]) {
      const distance=f*width;
      const px=x+u*distance,pz=z+v*distance;
      const side=noise(px*.67,pz*.75);
      const jut=reach*(.84+.42*side);
      const y=min(crest+.55*(side-.5),ground(px,pz)+lip+.91);
      const top=min(y,.547*(pz-6)-.71), root=ground(px,pz)-.56;
      function point(d,h,pack,light,buried=false) {
        const bx=px-v*d*jut*taper,bz=pz+u*d*jut*taper;
        const by=buried ? min(ground(bx,bz)-.56,top-h) : min(top-h,.553*(bz-6)-.53);
        const lowered=by+(1-taper)*(root-by);
        return field.vertex(bx,buried || sunk ? min(lowered,ground(bx,bz)-.56) : lowered,bz,null,1,pack,light);
      }
      const start=point(-1.17,.61,0,.43,true);
      point(-.53,.28,.25,.83);
      point(.18,-.13,.32+.24*side,1);
      point(.735,.25+.08*side,.19,.9);
      const foot=point(.98,1.69,0,.35,true);
      if (points.length) {
        const prev=points.at(-1);
        for(let j=0;j<foot-start;j++) {
          field.triangle(prev+j,prev+j+1,start+j,j===1 || j===2);
          field.triangle(start+j,prev+j+1,start+j+1,j===1 || j===2);
        }
      }
      points.push(start);
    }
  }
}
