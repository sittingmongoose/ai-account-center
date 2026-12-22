import { boughClearance } from './lift-clock.js';
import { cabinX, cabinZ, clearance } from './snow-clearing.js';
import { noiseCorners } from './alpine-optics.js';

const tau = 2 * Math.PI;

export function planting(random,terrain) {
  const ground = terrain.timberline ?? terrain;
  const trees = [];
  function plant(x,z,h,detail) {
    if (Math.hypot(x-cabinX,z-cabinZ)<6 || (z>21 && z<36 && Math.abs(x-cabinX+.96*(z-22))<2.6)) return;
    const walk = z-cabinZ-4.8;
    const trail = cabinX-.91*walk+1.43*Math.sin(.48*walk);
    if (walk>0 && walk<18 && Math.abs(x-trail)<.42+.25*h) return;
    h = Math.min(h,.81*(clearance(x,z)-ground(x,z)-.21));
    if (h<1.5) return;
    if (trees.some(t=>Math.hypot(x-t.x,z-t.z)<.145*(h+t.h))) return;
    trees.push({x,z,h,detail});
  }
  for (const [x,z,h] of [
    [-32,19,6.4],[-29,18,4.2],[-34,21,5.7],[-22,29,7],[-19,28,3.4],
    [24,20,6.1],[28,18,5.4],[26,22,3.9],[33,29,7.2],[31,30,4.6],
    [-7,33,3.6],[-10,32,5.5],[6,39,6.8],[9,38,4.7],[-45,6,8],[45,7,7.8],
  ]) plant(x,z,h,2);
  for (const [cx,cz,extent,tilt] of [
    [-48,18,10,-.87],[-45,-8,8,.94],[46,1,9,.81],[48,-20,10,-1.11],
    [-38,-28,14,-.65],[-21,-35,10,.53],[-10,-46,13,.92],
    [12,-32,11,-.63],[27,-26,8,.3],[37,-39,12,-.9],[48,27,10,.7],
    [-31,24,12,-.45],[-20,31,9,.73],[-10,35,7,-.48],[29,26,11,1.1],
    [6,41,9,-.38],[37,39,8,.38],
  ]) {
    const along = Math.cos(tilt), across = Math.sin(tilt);
    for (let i=0;i<21;i++) {
      const a = random()*tau, radius = random()**.72;
      const u = Math.cos(a)*radius*extent;
      const v = Math.sin(a)*radius*extent*.54+.83*Math.sin(u*.6);
      const x = cx+along*u-across*v, z = cz+across*u+along*v;
      if (Math.abs(x)<40 && z<13 && z>-21) continue;
      const h = (2.55+random()**1.24*7.5)*(1-radius*.36);
      plant(x,z,h,h>5.1 || (z>12 && (h>3.9 || (Math.hypot(x-cabinX,z-cabinZ)<20 && h>2.1))) ? 1 : 0);
    }
  }
  for (const tree of trees) {
    const {x,z,h}=tree;
    tree.h=Math.min(h,(boughClearance(x,z,h)-ground(x,z))/1.02);
  }
  return trees;
}

export function forest({vertex,triangle,shed}, trees, ground, random) {
  for (const {x,z,h,detail} of trees) {
    const y = ground(x,z)-.09;
    let horizon = 0;
    for (const step of [2.5,5,9,15,23,34]) {
      horizon = Math.max(horizon,ground(x-step,z+.424*step)-y-.45*step);
    }
    const width = .195+.078*random();
    const lean = random()*.082-.041;
    const tint = .72+random()*.52;
    const bark = [.072,.034,.023];
    const phase = random()*tau;
    function point(level,dx,dz,color,snow=0,depth=0,shade=1,flex) {
      return vertex(x+h*(lean*level+dx),y+h*level,z+h*dz,color,snow,depth,shade,flex);
    }
    const apex = point(.975,0,0,bark);
    const base = [];
    for (let i=0;i<4;i++) base.push(point(-.075,.021*Math.cos(i*tau/4),.021*Math.sin(i*tau/4),bark));
    base.forEach((a,i)=>triangle(a,apex,base[(i+1)%4]));
    const count = [22,27,39][detail];
    const skirt = .148+.082*random();
    for (let i=0;i<count;i++) {
      const rank = i/(count-1);
      const angle = phase+i*2.4+.42*random();
      const dirX = Math.cos(angle), dirZ = Math.sin(angle);
      const level = skirt+(1-skirt)*rank-.022*random()*(1-.6*rank);
      const reach = width*(1-.84*rank**1.38)*(.82+.34*random());
      const droop = (.076+.094*random())*(1-.84*rank);
      const swell = .82-.4*rank;
      const load = (.027+.071*rank)*(.68+.48*random())*Math.min(h,3.6);
      const frost = .62+.22*random()+.16*rank;
      const opening = Math.max(0,Math.min(1,.5+(h*level-horizon)*.63));
      const light = (.56+.3*rank+.075*random()-.085*dirX+.035*dirZ)*(.58+.42*opening);
      const sap = tint*(1+.19*Math.cos(3.2*angle+phase));
      const shedding = detail>0 && rank>.24 && rank<.86 && i%(detail===2 ? 3 : 8)===1;
      const delay = .13*(x-.21*z)+.36*Math.cos(phase)+.42*Math.sin(angle)+.26*(1-rank);
      function shoot(r,s,lift,snow=0,depth=0) {
        const needles = [.01+.02*r,.07+.035*s,.05*sap+detail];
        const flex = [delay,h*reach*r*r*(.1+.46*load),h*reach*r*(.078+.082*rank),Number(shedding)];
        return point(level-r*droop+lift*swell,reach*(dirX*r-dirZ*s*.49),
          reach*(dirZ*r+dirX*s*.49),needles,snow*frost,depth*load,light*(.46+.58*r+.06*(1-Math.abs(s))),flex);
      }
      const stem = shoot(0,0,0,.44,.26);
      const crest = shoot(.52,.08*random()-.04,.042,1,1);
      const bud = shoot(1,.16*Math.sin(3*angle),.02+.026*random());
      const pillow = detail>0 && shoot(.79,0,.026,.62,.68);
      if (shedding) shed?.(crest,pillow);
      for (const side of [-1,1]) {
        function face(a,b,c,catchSnow=false) {
          if (side===1) triangle(a,b,c,catchSnow);
          else triangle(a,c,b,catchSnow);
        }
        const edge = shoot((detail===2 ? .44 : .48)+.14*random(),side*((detail===2 ? .84 : .88)+.22*random()),
          -.038-.026*random(),detail===2 ? 0 : detail===1 ? .42 : .38,detail===2 ? 0 : detail===1 ? .1 : .09);
        if (detail===0) {
          face(stem,edge,crest);
          face(crest,edge,bud);
          continue;
        }
        if (detail===2) {
          const shoulder = shoot(.58,side*.4,.016,.54,.62);
          const fork = shoot(.87+.12*random(),side*(.58+.28*random()),-.042-.048*random());
          face(stem,edge,shoulder);
          face(stem,shoulder,crest,true);
          face(crest,shoulder,pillow,true);
          if (rank<.5) {
            const spray = shoot(.68+.12*random(),side*(.92+.18*random()),-.092-.038*random());
            face(shoulder,edge,spray);
            face(shoulder,spray,fork);
          } else {
            face(shoulder,edge,fork);
          }
          face(shoulder,fork,pillow);
          face(pillow,fork,bud);
        } else {
          face(stem,edge,crest,true);
          face(crest,edge,pillow,true);
          face(pillow,edge,bud);
        }
      }
    }
  }
}

export function spruce(material) {
  material.fragmentShader = `
    uniform float buildup, sunrise;
    varying vec3 p, n, view;
    varying vec4 finish;
    varying float shade;
    ${noiseCorners}
    float val(vec2 q){return interpolateNoise(floor(q),smoothstep(0.,1.,fract(q)));}
    void main(){
      vec3 sun=normalize(vec3(-.85,.36+.05*sunrise,.33+.06*sunrise)),gN=normalize(n+vec3(0,.0001,0)),c;
      float fw=length(fwidth(vec2(clamp((finish.r-.01)*50.,0.,1.2),finish.g*28.5714)));
  if(finish.g<finish.r){
        c=finish.rgb*(.86+.14*sin(p.y*14.+2.4*sin(p.x*5.+p.z*5.)))*(vec3(.32,.48,.82)+max(dot(gN,sun),0.)*vec3(1.22,.72,.38));
      }else{
        float u=clamp((finish.r-.01)*50.,0.,1.2),v=(finish.g-.07)*28.5714,dt=floor(finish.b),sp=fract(finish.b)*20.,br=sp*5.85,sw=abs(v);
        float lod=clamp(log2(max(fw*42.,1.)),0.,4.),fd=1.-smoothstep(.03,.24,fw);
        float cl=val(vec2(u*4.6+.6*v,3.5*v+br)),sg=.5,fine=0.;
        if(fd>0.){
          sg=mix(.5,val(vec2(u*11.5-3.2*sw,8.2*v+br*1.7)),fd);
          fine=sin(68.*(u-.46*sw)+4.5*cl+br);
        }
        float sh=.5+.5*sin(26.*(u-.32*sw+.07*cl)+br+1.3*sin(5.2*v)),nd=.5+.5*fd*fine;
        float hb=smoothstep(.14,.34,u),ld=finish.a+.11*buildup+.30*(cl-.5)+.15*(sh-.5)+.072*(sg-.5),mt=smoothstep(.27,.55,ld);
        float pl=(.19*(sh-.5)+.16*(cl-.5)+.11*fd*(nd-.5))*hb;
        if(hb>.02&&(sw>(dt>1.5?.88:.78)*(1.02-.68*max(0.,u-.38))+pl+.07*mt+.025*lod||u+pl*.55>.97+.012*lod))discard;
        vec3 V=normalize(view);
        float topFace=smoothstep(-.18,.22,dot(gN,V)),ts=mt*(.18+.82*topFace);
        vec3 dm=normalize(mix(gN,normalize(vec3(gN.x*.62,max(gN.y,.34)+.52*ts+.22*(1.-sw),gN.z*.62)),.44)+vec3(.14*(cl-.5),.08*(sh-.5),.14*(sg-.5))*fd);
        float ao=clamp(shade,.24,1.),sv=smoothstep(.22,.86,shade),nl=dot(dm,sun),lt=smoothstep(-.08,.92,nl+.14*(cl-.5))*sv,wr=smoothstep(-.38,.42,nl)*(1.-lt)*sv;
        vec3 sk=vec3(.165,.28,.515)*(.52+.48*max(dm.y,0.));
        vec3 fir=mix(vec3(.011,.04,.046),vec3(.024,.072,.042),clamp(.35*sp+.28*u+.2*cl,0.,1.))*(.76+.22*sh+.16*fd*nd+.14*cl)*(1.-.26*smoothstep(.12,.34,ld)*(1.-ts))*(sk*1.35*(.55+.45*ao)+vec3(1.18,.68,.33)*lt+vec3(.32,.44,.16)*wr*(.35+.65*u));
        float rl=smoothstep(.08,.68,ld),lp=rl*(1.-smoothstep(.44,.74,ld));
        vec3 swc=(sk*(.52+.48*ao)+vec3(1.02,.63,.37)*lt+vec3(.28,.14,.09)*wr+(vec3(.16,.11,.075)*lp+vec3(.22,.19,.16)*pow(max(0.,dot(dm,normalize(sun+V))),18.))*lt)*(.84+.22*rl)*(.74+.26*cl+.114*sh+.053*sg);
        c=mix(fir,swc/(1.+.46*max(0.,swc.r-.74)),ts);
        vec2 tc=p.xz-vec2(${cabinX},${cabinZ});
        float d2=dot(tc,tc);
        if(d2<240.){float cabGlow=exp(-.028*d2)*(1.-smoothstep(.4,8.,p.y));c+=vec3(.48,.18,.045)*cabGlow*(.42+.58*max(0.,-dot(dm.xz,normalize(tc+vec2(.001)))))*(.45+.55*ts);}
      }
      float d=length(p.xz),vl=smoothstep(44.,112.,d),ms=.17*smoothstep(34.,59.,d)*(1.-smoothstep(3.,16.,p.y));
      c=mix(c,mix(vec3(.31,.42,.64),vec3(.52,.46,.58),smoothstep(-.6,.8,-p.x/max(d,1.))),vl+ms*(1.-vl));
      gl_FragColor=vec4(c,1.);
      #include <tonemapping_fragment>
      #include <colorspace_fragment>
    }
  `;
}
