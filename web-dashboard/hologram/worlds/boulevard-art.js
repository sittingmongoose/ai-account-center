import { passUnder } from './passage.js';
import * as THREE from 'three';
import { canopy } from './boulevard-leaves.js';
import { track } from './traffic-routes.js';
import { axles } from './tyre-water.js';

const tau = Math.PI*2;
const night = [.009,.013,.021], iron = [.036,.056,.061], bronze = [.39,.205,.076];
export const spillHeight = .025;
export const frontLamp = { line:1.83, x:1.856, y:.494, z:.497 };
export const rearLamp = { line:-1.89, x:-1.89, y:.62, z:.57 };
const corners = [[-1,-1],[1,-1],[1,1],[-1,1]];
const posts = [
  ...[-48,-26,-15,-3,9,22,38,49].map(x => [x,7.22,0,1]),
  ...[-29,-20,-8,5,18,36,47].map(x => [x,14.85,0,-1]),
  ...[-21,-8,3,21,32].map(z => [35.25,z,-1,0]),
];
const lanterns = posts.map(([x,z,dx,dz]) => ({x:x+dx*.96,y:4.28,z:z+dz*.96}));

function loft(face,rows,kind,paint) {
  for (let j = 1; j < rows.length; j++) {
    const last = rows[j-1], next = rows[j];
    for (let i = 0; i < last.length; i++) {
      const k = (i+1)%last.length;
      const color = typeof paint === 'function' ? paint(j-1,i) : paint;
      face(kind,color,[last[i],last[k],next[k],next[i]]);
    }
  }
}

function turn(face,x,z,profile,count,kind,paint) {
  const rings = profile.map(([y,r]) => Array.from({length:count},(_,i) =>
    [x+r*Math.cos(i*tau/count),y,z+r*Math.sin(i*tau/count)]));
  loft(face,rings,kind,paint);
  return rings;
}

function pipe(face,points,widths,count,kind,paint) {
  const path = points.map(([x,y,z]) => new THREE.Vector3(x,y,z));
  let side = new THREE.Vector3(0,0,1);
  const rings = path.map((p,i) => {
    const axis = path[Math.min(path.length-1,i+1)].clone().sub(path[Math.max(0,i-1)]).normalize();
    if (Math.abs(axis.dot(side)) > .998) side = new THREE.Vector3(1,0,0);
    const other = axis.clone().cross(side).normalize();
    side = other.clone().cross(axis);
    const r = widths[i];
    return Array.from({length:count},(_,k) =>
      p.clone().addScaledVector(side,r*Math.cos(tau*k/count)).addScaledVector(other,r*Math.sin(tau*k/count)).toArray());
  });
  loft(face,rings,kind,paint);
}

function lamp(face,index,warmth,distant) {
  const [x,z,dx,dz] = posts[index];
  const {x:a,z:b} = lanterns[index];
  function pane(i,bloom) {
    const f = bloom*(.83+.13*Math.cos(i*5+index));
    return [f*(8.6+1.8*warmth),f*(4.31-.54*warmth),f*(1.47-.54*warmth)];
  }
  const profile = [
    [0,.218],[.094,.218],[.131,.183],[.17,.183],[.203,.149],[.69,.12],[.744,.154],
    [.79,.15],[.838,.101],[.936,.08],[1.04,.09],[1.085,.072],[3.75,.053],
    [3.802,.08],[3.864,.079],[3.91,.056],[4.25,.052],[4.29,.085],[4.343,.082],[4.405,.035],
  ];
  const arm = points => points.map(([r,h]) => [x+dx*r,h,z+dz*r]);
  if (distant) {
    turn(face,x,z,[0,1,4,6,7,9,12,14,16].map(i => profile[i]),4,1,
      j => j===3 || j===6 ? bronze : iron);
    pipe(face,arm([[0,4.25],[.04,4.63],[.22,4.92],[.56,5.045],[.86,4.92],[.96,4.688]]),
      [.064,.054,.047,.043,.041,.035],3,1,iron);
    pipe(face,arm([[0,3.84],[.33,4.43],[.59,4.755],[.434,4.922],[.34,4.865],[.41,4.759]]),
      [.037,.03,.026,.024,.023,.044],3,1,iron);
    turn(face,a,b,[[3.88,.02],[4.052,.193],[4.082,.177]],5,1,j => j ? bronze : iron);
    turn(face,a,b,[[4.068,.166],[4.462,.268]],6,3,(_,i) => pane(i,.83));
    turn(face,a,b,[[4.443,.29],[4.516,.31],[4.65,.103],[4.719,.032]],5,1,j => j ? iron : bronze);
  } else {
    turn(face,x,z,profile,8,1,(j,i) => {
      if ([2,6,10,13,17].includes(j)) return bronze;
      return j === 4 && i%2 ? night : iron;
    });
    pipe(face,arm([[0,4.34],[.032,4.59],[.147,4.85],[.345,5.012],[.56,5.045],
      [.746,5.004],[.892,4.893],[.96,4.766],[.96,4.628]]),
      [.064,.054,.047,.045,.043,.041,.04,.035,.036],6,1,iron);
    pipe(face,arm([[0,3.84],[.104,4.13],[.33,4.43],[.542,4.632],[.59,4.755],
      [.551,4.87],[.434,4.922],[.34,4.865],[.341,4.772],[.41,4.759]]),
      [.037,.033,.03,.027,.026,.026,.024,.023,.023,.044],4,1,iron);
    const finial = turn(face,a,b,[[3.88,.02],[3.96,.069],[3.999,.154],[4.052,.193],[4.082,.177]],6,1,
      j => j === 2 ? bronze : iron);
    face(1,bronze,finial[0]);
    const glass = turn(face,a,b,[[4.068,.166],[4.165,.197],[4.387,.252],[4.462,.268]],6,3,(j,i) => pane(i,[.49,1,.69][j]));
    for (let i = 0; i < 6; i++) {
      pipe(face,[glass[0][i],glass.at(-1)[i]],[.022,.025],4,1,night);
    }
    turn(face,a,b,[[4.443,.281],[4.483,.31],[4.516,.31],[4.55,.246],[4.65,.103],
      [4.704,.086],[4.719,.032]],6,1,j => j === 1 || j === 4 ? bronze : iron);
  }
}

function arbor() {
  let seed = 9485;
  const random = () => (seed = seed*16807%2147483647)/2147483647;
  function tree(x,z) {
    const phase = random()*tau;
    const height = .89+random()*.19;
    const girth = .89+random()*.2;
    function reach(p,angle,r,h) {
      return [p[0]+girth*r*Math.cos(angle),p[1]+height*h,p[2]+girth*r*Math.sin(angle)];
    }
    const base = [x,0,z];
    const knee = reach(base,phase,.08,.99);
    const fork = reach(knee,phase-1.93,.12,.89);
    const leader = reach(fork,phase+1.24,.17,1.46);
    const trunk = [base,reach(base,phase,0,.185),knee,fork,leader];
    const limbs = [];
    for (let i = 0; i < 10; i++) {
      const rank = i/9;
      const angle = phase+2.4*i+random()*.41;
      const start = fork.map((v,k) => v+(leader[k]-v)*rank);
      const spread = 1-.75*rank**4;
      const elbow = reach(start,angle+.36,(.254+random()*.16)*spread,.61-rank*.23);
      const bend = reach(elbow,angle-.34,(.29+random()*.27)*spread,.28+random()*.37);
      const end = rank === 1 ? reach(bend,phase,.12,.49) : reach(bend,angle,.46-rank*.44,.33+random()*.23);
      const tips = [end];
      for (let j = 0; j < 3; j++) {
        const split = angle+[1.17,-1.04,2.73][j]+random()*.55;
        tips.push(reach(j === 2 ? end : bend,split,.35+random()*.32,.04+random()*.67));
      }
      limbs.push({path:[start,elbow,bend,end],tips,rank});
    }
    return {x,z,trunk,limbs};
  }
  return [
    ...[-49,-23,-18,-6,2,13,19,39,45].map(x => tree(x,5.34)),
    ...[-47,-25,-17,16,22,40,49].map(x => tree(x,x < -40 ? 21.51 : 17.53)),
  ];
}

function treeGrate(face,x,z,distant) {
  if (distant) {
    const disc = turn(face,x,z,[[0,.72],[.06,.702]],8,1,iron);
    face(0,night,disc[1]);
    turn(face,x,z,[[.061,.624],[.065,.702]],8,1,iron);
    for (let i=0; i<8; i++) {
      const point = (k,r) => [x+r*Math.cos(k*tau/8),.062,z+r*Math.sin(k*tau/8)];
      face(1,iron,[point(i,.21),point(i,.624),point(i+.28,.624),point(i+.28,.21)]);
    }
    return;
  }
  turn(face,x,z,[[.032,.2],[.041,.297],[.066,.332],[.065,.365],[.042,.39]],10,1,iron);
  const rim = turn(face,x,z,[[.042,.624],[.064,.647],[.065,.702],[0,.72]],16,1,iron);
  const ground = turn(face,x,z,[[0,.65],[.031,.65]],12,0,night);
  face(0,night,ground[1]);
  for (let i = 0; i < 16; i++) {
    const point = k => [x+.35*Math.cos(k*tau/16),.061,z+.35*Math.sin(k*tau/16)];
    const p = rim[1][i], q = rim[1][(i+1)%16];
    face(1,iron,[point(i),p,p.map((v,k) => (v+q[k])*.5),point(i+.5)]);
  }
}

function tree(face,{x,z,trunk,limbs},distant) {
  treeGrate(face,x,z,distant);
  const bark = [.106,.071,.052];
  pipe(face,trunk,[.26,.176,.126,.113,.073],distant ? 5 : 9,0,(j,i) =>
    i%3 === 0 ? [.069,.046,.034] : i%2 === j%2 ? [.15,.092,.057] : bark);
  for (const {path,tips} of limbs) {
    pipe(face,path,[.073,.057,.039,.019],distant ? 3 : 5,0,bark);
    for (let j = 1; j < tips.length; j++) {
      const origin = j === 3 ? path[3] : path[2];
      if (distant) {
        const [u,v,w] = origin;
        const base = [[u-.025,v,w-.018],[u+.025,v,w-.018],[u,v,w+.026]];
        for (let k=0; k<3; k++) face(0,bark,[base[k],base[(k+1)%3],tips[j]]);
      } else pipe(face,[origin,tips[j]],[.026,.009],3,0,bark);
    }
  }
}

function effects(light,poolHeight=spillHeight) {
  return {
    halo(point,radius,color) {
      light(5,color,[point,point,point,point],corners.map(([x,y]) => [x*radius,y*radius]));
    },
    pool(x,z,length,width,color) {
      light(4,color,corners.map(([u,v]) => [x+length*u,poolHeight,z+width*v]),corners);
    },
    spill(kind,x,z,shape,color) {
      light(kind,color,shape.map(([u,v]) => [x+u,spillHeight,z+v]),kind === 9 ? shape : shape.map(([u,v]) => [Math.abs(u),Math.sign(u)*v]));
    },
  };
}

function paving(face) {
  const granite = [.131,.15,.173], edge = [.244,.26,.27];
  function curb(cross,side,from,to) {
    const place = (along,y,d) => cross ? [31.5+side*d,y,along] : [along,y,11+side*d];
    const count = Math.ceil((to-from)/2.32);
    const step = (to-from)/count;
    function section(at,height) {
      return [[0,3.12],[.115,3.12],[.146,3.16],[.146,3.51],[0,3.51]]
        .map(([y,d]) => place(at,height*y,d));
    }
    for (let i = 0; i < count; i++) {
      const a = section(from+step*i,i ? 1 : .19);
      const b = section(from+step*(i+1)-.016,i === count-1 ? .19 : 1);
      face(0,night,a);
      face(0,night,b);
      for (let j = 0; j < 4; j++) {
        const color = j === 1 ? edge : j === 3 ? iron : granite;
        face(j === 1 ? 1 : 0,color,[a[j],b[j],b[j+1],a[j+1]]);
      }
    }
    for (let center = 1.5+Math.ceil((from+.5-1.5)/9)*9; center < to-.5; center+=9) {
      function plate(x,w,y,kind,tint) {
        face(kind,tint,corners.map(([u,v]) => place(x+w*u,y,2.79+v*.156)));
      }
      plate(center,.485,.009,0,night);
      for (let k = -4; k <= 4; k++) plate(center+k*.109,.027,.017,1,granite);
    }
  }
  for (const side of [-1,1]) {
    for (const [a,b] of [[-52,-13.06],[-10.94,24.94],[27.06,27.94],[35.06,35.94],[38.06,52]]) {
      curb(false,side,a,b);
    }
    curb(true,side,-26,7.43);
    curb(true,side,14.57,38);
  }
}

export function avenue(kit) {
  canopy(kit,arbor,lanterns);
}

export function streetLamps() {
  return lanterns.map(lamp => ({...lamp}));
}

export function streetscape(solid,light,contact,lamps,distantSolid) {
  lamps?.push(...streetLamps());
  const plantings = arbor();
  const warmth = posts.map((_,i) => .5+.5*Math.sin(16.5*i));
  function scenery(draw,distant) {
    const face = (kind,color,points,uv) => draw(0,kind,color,points,uv);
    paving(face);
    passUnder(face,distant);
    for (let i=0; i<posts.length; i++) lamp(face,i,warmth[i],distant);
    for (const planting of plantings) tree(face,planting,distant);
  }
  scenery(solid,false);
  if (distantSolid) scenery(distantSolid,true);
  const shadow = effects((...args) => contact(0,...args),0);
  const { halo,pool,spill } = effects((...args) => light(0,...args));
  for (const [i,[x,z]] of posts.entries()) {
    const {x:a,y,z:b} = lanterns[i];
    shadow.pool(x,z,.73,.73,night);
    halo([a,y,b],1.51,[2.19,.84+.15*warmth[i],.201]);
    spill(9,a,b,corners.map(([u,v]) => [5.3*u,5.3*v]),[.216+.028*warmth[i],.097+.017*warmth[i],.032]);
  }
  for (const {x,z} of plantings) {
    shadow.pool(x,z,2.1,1.84,night);
    pool(x,z,1.34,1.34,[.16,.077,.021]);
  }
}

export function automobile(light,contact,id,{dx,dz}) {
  const transform = ([x,y,z]) => [x*dx-z*dz,y,x*dz+z*dx];
  const mist = (kind,color,points,uv) => light(id,kind,color,points.map(transform),uv);
  const shadow = effects((kind,color,points,uv) => contact(id,kind,color,points.map(transform),uv),0);
  shadow.pool(0,0,3.34,1.64,night);
  const { halo,spill } = effects(mist);
  spill(8,frontLamp.line,0,[[.1,-1.1],[9.6,-4.2],[9.6,4.2],[.1,1.1]],[.257,.28,.306]);
  spill(10,rearLamp.line,0,[[-.1,-1.05],[-5.4,-2.3],[-5.4,2.3],[-.1,1.05]],[.15,.006,.002]);
  for (const s of [-1,1]) {
    for (const x of axles) shadow.pool(x,s*track,.56,.32,night);
    halo([frontLamp.x,frontLamp.y,frontLamp.z*s],.91,[1.28,1.247,1.12]);
    halo([rearLamp.x,rearLamp.y,rearLamp.z*s],.59,[1.1,.023,.003]);
    for (let i = 0; i < 22; i++) {
      const drop = [-2.92-i*.038,.12+.34*((i*13)%23)/23,s*(1.27+.54*((i*7)%19)/19)];
      mist(7,[.49,.44,.36],[drop,drop,drop,drop],corners);
    }
    mist(6,[.18,.169,.164],[[-1.27,.045,.69*s],[-4.51,.05,1.28*s],[-4.51,.79,1.24*s],[-1.27,.29,.69*s]],corners);
    mist(6,[.132,.15,.17],[[-1.32,.09,.58*s],[-4.14,.14,.72*s],[-4.14,.24,1.54*s],[-1.32,.12,.91*s]],corners);
  }
}
