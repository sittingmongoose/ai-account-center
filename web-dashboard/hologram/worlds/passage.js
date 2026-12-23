import { avenueCenter, junctionX, junctionZ, laneSpan } from './traffic-routes.js';
import { shaderFloat } from './motion-phase.js';

export const mouth=14.3, endWall=5.48, vault=2.32, arch=.61, edge=3.43;
export const runways=[
  [-1,0,0,junctionZ],[1,0,0,junctionZ],[0,-1,junctionX,avenueCenter],[0,1,junctionX,avenueCenter],
];
const boulevardEnd=laneSpan(1)/2-endWall;
const avenueEnd=avenueCenter+laneSpan(0)/2-endWall;

export function roadSlope(x,z) {
  const pastBoulevard=Math.abs(x)-boulevardEnd;
  const pastAvenue=z-avenueEnd;
  return Math.min(
    Math.max(Math.abs(z-junctionZ),pastBoulevard>=0 ? edge+pastBoulevard : 0),
    Math.max(Math.abs(x-junctionX),pastAvenue>=0 ? edge+pastAvenue : 0)
  );
}

export const roadSlopeShader=`float roadSlope(vec2 p) {
    float pastBoulevard=abs(p.x)-${shaderFloat(boulevardEnd)};
    float pastAvenue=p.y-${shaderFloat(avenueEnd)};
    float boulevardOffset=max(abs(p.y-${shaderFloat(junctionZ)}),step(0.,pastBoulevard)*(${shaderFloat(edge)}+pastBoulevard));
    float avenueOffset=max(abs(p.x-${shaderFloat(junctionX)}),step(0.,pastAvenue)*(${shaderFloat(edge)}+pastAvenue));
    return min(boulevardOffset,avenueOffset);
  }`;
export const passage=`
  vec2 coverDistance(vec2 site) {
    vec2 turn=abs(site-vec2(${shaderFloat(junctionX)},${shaderFloat(avenueCenter)}));
    vec2 side=vec2(abs(site.y-${shaderFloat(junctionZ)}),turn.x);
    vec2 along=vec2(abs(site.x),turn.y)-vec2(${shaderFloat(laneSpan(1)/2-mouth)},${shaderFloat(laneSpan(0)/2-mouth)});
    vec2 distance=min(along,${shaderFloat(mouth-endWall)}-along);
    return vec2(max(along.x,along.y),max(min(distance.x,${edge}-side.x),min(distance.y,${edge}-side.y)));
  }
`;

export function passUnder(face,distant) {
  const concrete=[.093,.139,.173],iron=[.037,.058,.074],dark=[.005,.009,.013],rim=[.36,.223,.092];
  const lamp=[1.32,.61,.14],porcelain=[.24,.365,.406],glass=[.025,.089,.12];
  for(const [dx,dz,x,z] of runways){
    const first=laneSpan(dx)/2-mouth, last=mouth-endWall;
    const point=(w,y,s)=>[x+dx*(first+s)-dz*w,y,z+dz*(first+s)+dx*w];
    function wall(k,tint,w,y,a,top,b){
      face(k,tint,[point(w,y,a),point(w,top,a),point(w,top,b),point(w,y,b)]);
    }
    function plate(k,tint,l,r,y,top,s){
      face(k,tint,[point(l,y,s),point(l,top,s),point(r,top,s),point(r,y,s)]);
    }
    function span(k,tint,l,r,y,a,b){
      face(k,tint,[point(l,y,a),point(l,y,b),point(r,y,b),point(r,y,a)]);
    }
    const ceiling=2.04,shoulder=vault, pier=3.09;
    for(const side of [-1,1]){
      const w=side*edge, a=side*pier;
      wall(0,concrete,w,0,0,shoulder,last);
      wall(0,dark,a,0,0,ceiling,last);
      plate(0,concrete,a,w,0,ceiling,0);
      wall(3,[.0775,.0375,.01575],a-.016*side,.98,.09,1.3,last-.5);
      if(distant) continue;
      plate(1,rim,a+.042*side,w-.04*side,.18,ceiling,-.009);
      plate(0,iron,a+.091*side,w-.09*side,.24,ceiling-.12,-.012);
      plate(3,lamp,a+.13*side,w-.13*side,1.38,1.78,-.015);
      for(let q=0;q<6;q++) {
        const s=q*1.44+.13;
        wall(1,iron,w+.009*side,.21,s,shoulder-.14,s+1.34);
        wall(0,glass,w+.012*side,.36,s+.068,shoulder-.2,s+1.27);
        wall(1,rim,w+.017*side,1.655,s+.055,1.722,s+1.282);
      }
    }
    plate(0,concrete,-edge,edge,ceiling,shoulder,0);
    plate(3,[.002,.004,.008],-edge,edge,0,shoulder,last);
    const peak=vault+arch;
    for(const s of [0,last]){
      face(0,[.062,.049,.034],[point(-edge,vault,s),point(0,peak,s),point(edge,vault,s)]);
    }
    span(0,dark,-pier,pier,ceiling,0,last);
    for(const side of [-1,1]){
      const w=edge*side, u=(side+1)/2;
      face(4,glass,[point(w,vault,0),point(w,vault,last),point(0,peak,last),point(0,peak,0)],[[u,0],[u,1],[.5,1],[.5,0]]);
    }
    const sill=-.014;
    face(6,lamp,[
      point(-2.63,ceiling,sill),point(-2.63,vault,sill),point(2.63,vault,sill),point(2.63,ceiling,sill),
    ],[[0,ceiling],[0,vault],[1,vault],[1,ceiling]]);
    if(!distant) {
      for(let q=0;q<=7;q++){
        const s=.026+(last-.11)*q/7;
        for(const side of [-1,1]){
          const w=edge*side;
          face(1,porcelain,[point(w,vault+.021,s),point(0,peak+.021,s),point(0,peak+.021,s+.066),point(w,vault+.021,s+.066)]);
          wall(1,rim,w,vault,s,vault+.021,s+.066);
        }
      }
      span(1,rim,-.065,.065,peak+.029,0,last);
    }
  }
}
