import { cabinX, cabinZ, clearance } from './snow-valley.js';

const tau = 2 * Math.PI;

export function planting(random,ground) {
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
      plant(x,z,h,h>5.1 || (z>12 && h>3.9) ? 1 : 0);
    }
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
    const width = .19+.081*random();
    const lean = random()*.082-.041;
    const tint = .72+random()*.52;
    const bark = [.072,.034,.023];
    const phase = random()*tau;
    function point(level,dx,dz,color,snow=0,depth=0,shade=1,flex) {
      return vertex(x+h*(lean*level+dx),y+h*level,z+h*dz,color,snow,depth,shade,flex);
    }
    const apex = point(1,0,0,bark);
    const base = [];
    for (let i=0;i<4;i++) base.push(point(-.075,.021*Math.cos(i*tau/4),.021*Math.sin(i*tau/4),bark));
    base.forEach((a,i)=>triangle(a,apex,base[(i+1)%4]));
    const count = [19,29,45][detail];
    const skirt = .186+.104*random();
    for (let i=0;i<count;i++) {
      const rank = i/(count-1);
      const angle = phase+i*2.4+.48*random();
      const dirX = Math.cos(angle), dirZ = Math.sin(angle);
      const level = skirt+(1-skirt)*rank-.026*random();
      const reach = width*(1-.87*rank**1.42)*(.78+.41*random());
      const droop = (.08+.104*random())*(1-.65*rank);
      const swell = .86-.44*rank;
      const load = (.027+.071*rank)*(.68+.48*random())*Math.min(h,3.6);
      const frost = .59+.23*random()+.15*rank;
      const opening = Math.max(0,Math.min(1,.5+(h*level-horizon)*.63));
      const light = (.64+.24*rank+.075*random()-.078*dirX+.032*dirZ)*(.58+.42*opening);
      const sap = tint*(1+.19*Math.cos(3.2*angle+phase));
      const shedding = detail>0 && rank>.24 && rank<.86 && i%(detail===2 ? 3 : 8)===1;
      const delay = .13*(x-.21*z)+.46*Math.sin(angle)+.27*(1-rank);
      function shoot(r,s,lift,snow=0,depth=0) {
        const needles = [.01+.02*r,.07+.035*s,.05*sap+detail];
        const flex = [delay,h*reach*r*r*(.12+.56*load),h*reach*r*(.09+.093*rank),Number(shedding)];
        return point(level-r*droop+lift*swell,reach*(dirX*r-dirZ*s*.49),
          reach*(dirZ*r+dirX*s*.49),needles,snow*frost,depth*load,light*(.49+.61*r),flex);
      }
      const stem = shoot(0,0,0,.43,.26);
      const crest = shoot(.52,.09*random()-.045,.048,1,1);
      const bud = shoot(1,.19*Math.sin(3*angle),.012+.03*random());
      const pillow = detail>0 && shoot(.79,0,.03,.57,.66);
      if (shedding) shed?.(crest,pillow);
      for (const side of [-1,1]) {
        function face(a,b,c,catchSnow=false) {
          if (side===1) triangle(a,b,c,catchSnow);
          else triangle(a,c,b,catchSnow);
        }
        const edge = shoot(.43+.16*random(),side*(.81+.26*random()),-.048-.034*random(),
          detail===1 ? .41 : 0,detail===1 ? .09 : 0);
        if (detail===0) {
          face(stem,edge,crest);
          face(crest,edge,bud);
          continue;
        }
        if (detail===2) {
          const shoulder = shoot(.58,side*.4,.018,.52,.61);
          const fork = shoot(.87+.126*random(),side*(.56+.31*random()),-.049-.062*random());
          face(stem,edge,shoulder);
          face(stem,shoulder,crest,true);
          face(crest,shoulder,pillow,true);
          if (rank<.71) {
            const spray = shoot(.68+.126*random(),side*(.91+.19*random()),-.116-.048*random());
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
    varying vec3 p, n;
    varying vec4 finish;
    varying float shade;

    float seed(vec2 point) {
      vec3 q = fract(point.xyx*vec3(.1031,.103,.0973));
      q += dot(q,q.yzx+33.33);
      return fract((q.x+q.y)*q.z);
    }

    void main() {
      vec3 sun = normalize(vec3(-.85,.36+.05*sunrise,.33+.06*sunrise));
      vec3 normalUp = normalize(n+vec3(0.,.0001,0.));
      float facing = dot(normalUp,sun);
      vec3 color;
      if (finish.g<finish.r) {
        color = finish.rgb*(vec3(.36,.5,.81)+max(facing,0.)*vec3(1.3,.76,.38));
      } else {
        float u = (finish.r-.01)*50.;
        float v = (finish.g-.07)*28.5714;
        float detail = floor(finish.b);
        float branch = fract(finish.b)*117.;
        float span = abs(v);
        vec2 coords = vec2(u*4.9+.78*v,3.7*v+branch);
        vec2 grid = floor(coords);
        vec2 t = smoothstep(vec2(0.),vec2(1.),fract(coords));
        float clump = mix(mix(seed(grid),seed(grid+vec2(1,0)),t.x),
          mix(seed(grid+vec2(0,1)),seed(grid+1.),t.x),t.y);
        float comb = u-.28*span+.061*clump+.034*sin(7.*u+3.*v+branch);
        float fidelity = 1.-smoothstep(.021,.18,fwidth(comb));
        float tuft = .5+.5*fidelity*sin(34.*comb+branch+1.42*sin(6.*v));
        float barb = seed(vec2(floor(37.*comb),sign(v)+branch));
        float grain = mix(.5,seed(floor((p.xz+p.y*vec2(.61,.39))*48.)),fidelity);
        float fringe = fidelity*(.24*(tuft-.5)+.28*(barb-.5)+.13*(grain-.5));
        float cover = finish.a+.11*buildup;
        float edge = span+.91*max(0.,u-.51)+fringe+.23*(clump-.5);
        float branchWidth = .67+.12*clump+.055*tuft;
        if (detail>1.5) {
          if (span+.82*max(0.,u-.51)>.47 && (edge>branchWidth || u+fringe*.46>.95)) discard;
        } else if ((edge>.81 || u+fringe*.46>1.) && finish.a<.24) discard;
        float load = cover+.31*(clump-.5)+.09*(tuft-.5)-.42*fringe;
        float mantle = smoothstep(.28,.57,load);
        float light = smoothstep(-.06,.91,facing+.18*(clump-.5));
        vec3 fir = vec3(.013,.051,.047)*fract(finish.b)*20.;
        fir *= vec3(.57,.77,1.)+vec3(1.6,.88,.35)*light;
        fir *= .74+.36*tuft+.43*fringe+.23*grain;
        float roll = smoothstep(.06,.69,load);
        float lip = roll*(1.-smoothstep(.44,.72,load));
        vec3 sky = vec3(.184,.318,.568)*(.55+.45*max(normalUp.y,0.));
        vec3 snow = sky+vec3(.97,.57,.32)*light*shade;
        snow += vec3(.17,.119,.08)*lip*light;
        snow *= 1.-.18*(1.-roll)*buildup;
        snow *= (.78+.28*roll)*(.77+.27*clump+.081*tuft+.075*grain);
        snow /= 1.+.53*max(0.,snow.r-.72);
        color = mix(fir,snow,mantle)*shade;
      }
      float distanceToCenter = length(p.xz);
      float veil = smoothstep(44.,112.,distanceToCenter);
      float mist = .17*smoothstep(34.,59.,distanceToCenter)*(1.-smoothstep(3.,16.,p.y));
      color = mix(color,vec3(.39,.49,.71),veil+mist*(1.-veil));
      gl_FragColor = vec4(color,1.);
      #include <tonemapping_fragment>
      #include <colorspace_fragment>
    }
  `;
}
