import { Vector3 } from 'three';
import { leaves, metal } from './farm-mesh.js';

const bark = 0x563622, oak = 0x785032, pine = 0xc49a69;
const foliage = [0x465629,0x566429,0x76782c,0x858439,0xb69436];

function crown({random,face,branch},tip,size,motion) {
  const base = random()*Math.PI*2;
  for (let k=0; k<3; k++) {
    const a = base+k*2.094;
    const limb = new Vector3(Math.cos(a)-.25,random()-.31,Math.sin(a)-.14)
      .normalize().multiplyScalar(size*(.38+.34*random()));
    const end = tip.clone().add(limb);
    branch(tip,end,.026,.008,oak,motion,3);
    for (let i=0; i<8; i++) {
      const angle = a+i*2.4+random()*.42;
      const elevation = (random()-.445)*1.58;
      const stem = tip.clone().lerp(end,(i+1)/8);
      const length = (.41+size*.59)*(.67+random()*.54);
      const axis = new Vector3(Math.cos(angle)-.46,elevation,Math.sin(angle)-.19).normalize();
      const side = new Vector3(axis.z,0,-axis.x).normalize()
        .applyAxisAngle(axis,(random()-.5)*2.8).multiplyScalar(length*(.226+random()*.13));
      const corner = (t,s) => stem.clone().addScaledVector(axis,t*length).addScaledVector(side,s).toArray();
      const paint = foliage[Math.min(4,Math.floor(random()*3.51+1.74*Math.max(0,axis.y)))];
      face([corner(0,-.68),corner(0,.68),corner(1,1),corner(1,-1)],paint,motion,leaves,.01+random());
    }
  }
}

function tree(mesh,x,z,h,spread,bend) {
  const {branch,random} = mesh;
  const motion = [x,0,z,bend];
  const point = t => new Vector3(x+.21*Math.sin(7*t)-t*t*.623,h*t,z+.33*Math.sin(5*t));
  const heights = [0,.093,.346,.58,.729,.937];
  const radii = [.043,.024,.021,.016,.012,.003];
  const centers = heights.map(point);
  function trunk(t) {
    const n = heights.findIndex(h => t<=h);
    return centers[n-1].clone().lerp(centers[n],(t-heights[n-1])/(heights[n]-heights[n-1]));
  }
  for (let i=1; i<heights.length; i++) {
    branch(centers[i-1],centers[i],h*radii[i-1],h*radii[i],bark,motion,7);
  }
  for (let i=0; i<6; i++) {
    const a = i*1.047;
    branch(point(.085),new Vector3(x+Math.cos(a)*.846,-.037,z+Math.sin(a)*.846),.17,.063,bark,motion);
  }
  for (let i=0; i<13; i++) {
    const t = i/13;
    const a = i*2.4+random()*.54;
    const start = trunk(.346+t*.498);
    const reach = spread*(1-.56*t)*(.65+.4*random());
    const elbow = start.clone().add(new Vector3(Math.cos(a)*reach*.62,h*(.102+random()*.098),Math.sin(a)*reach*.626));
    branch(start,elbow,h*(.016-.009*t),.063,bark,motion);
    for (let k=-1; k<=1; k++) {
      const angle = a+k*.896;
      const tip = elbow.clone().add(new Vector3(Math.cos(angle)*reach*.61,
        h*(.055+random()*.101)*(1-t*.48),Math.sin(angle)*reach*.638));
      branch(elbow,tip,.072,.013,oak,motion,4);
      crown(mesh,tip,(.572+random()*.674)*h*.093,motion);
    }
  }
}

function verge({face,random},x,z) {
  const motion = [x,0,z,-.195];
  for (let i=0; i<24; i++) {
    const px = x+random()*1.61, pz = z+random()*.74;
    const h = .195+random()**2*.951;
    const lean = h*(random()-.786);
    const blade = [px+lean,h,pz-.178];
    face([[px,0,pz],[px+.163,h*.351,pz+.025],blade,[px-.102,h*.372,pz-.072]],
      foliage[i%5],motion,leaves);
    if (h>.81) face([blade,[blade[0]-.124,h+.054,pz-.173],[blade[0]-.17,h+.259,pz-.274]],0xffc754,motion,leaves);
  }
}

function fence({box,panel,random}) {
  const wind = -.066;
  for (let i=0; i<9; i++) {
    const x = 26+i*1.73;
    const tilt = (random()-.49)*.126;
    box(x,.78,-5.92,.166,1.642,.178,oak,tilt,wind);
    box(x-.803*tilt,1.57,-5.92,.186,.108,.197,pine,tilt,wind);
    for (const y of [.59,1.201]) {
      box(x-(y-.78)*tilt,y,-5.785,.059,.059,.086,0x454545,.785,wind,metal);
      if (i===8) continue;
      if (i===2 || i===3 || i===6) {
        if (y<1) box(x+.84,.359,-6,1.768,.131,.099,pine,-.338,wind);
      } else if (i===5 && y>1) {
        box(x+.561,.862,-6,1.42,.161,.104,pine,-.554,[x,1.201,-6,49]);
      } else {
        box(x+.866,y,-5.898,1.766,.154,.098,pine,.016*random(),wind);
      }
    }
  }
  for (const [x,z,angle] of [[33.62,-5.367,-.043],[34.535,-5.561,.074],[39.43,-5.225,-.244]]) {
    box(x,.113,z,1.731,.139,.155,pine,angle);
    panel(x-.53,.144,z+.086,.074,.074,oak);
  }
}

export function farmGrove(mesh) {
  tree(mesh,37.58,-14.28,11.68,3.215,-.022);
  tree(mesh,41.01,-11.82,8.64,2.443,-.018);
  tree(mesh,28.27,-14.576,8.25,2.552,-.022);
  fence(mesh);
  for (const [x,z] of [[26,-6.836],[27.65,-5.993],[32.87,-6.65],[34.57,-6.382],[38.966,-6.642],
    [39.8,-7.962],[39.95,-10.12],[26.48,-9.831],[26.536,-12.42],[30.722,6.33],[29.904,5.261]]) {
    verge(mesh,x,z);
  }
}
