import { tractorPose } from './farm-ground.js';
import { glass, metal, tire } from './farm-materials.js';

const rust = 0x944321, enamel = 0xd65623, iron = 0x504439, rim = 0xe7c994;
const rubber = 0x292a29, brass = 0xffb754;

function wheel({strip,face},s,x,r,w,n) {
  const y = r*1.034;
  const z = s*.889;
  const point = (i,radius,depth) => {
    const a = i*Math.PI*2/n;
    return [x+r*radius*Math.cos(a),y+r*radius*Math.sin(a),z+s*w*depth];
  };
  let last;
  for (const [radius,depth,paint] of [
    [.48,-.48],[.89,-.48,rubber],[1,-.33,rubber],[1,.33,0x34302b],[.89,.48,rubber],
    [.53,.49,rubber],[.514,.56,rim],[.44,.57,rim],[.417,.443,rust],[.203,.533,enamel],[.155,.69,iron],
  ]) {
    const ring = Array.from({length:n},(_,i) => point(i,radius,depth));
    if (last) strip(last,ring,paint,undefined,radius>=.53 ? tire : metal);
    last = ring;
  }
  face(last,brass,undefined,metal);
  face(Array.from({length:n},(_,i) => point(i,.482,-.47)),iron,undefined,metal);
  for (let i=0; i<n; i++) {
    for (const k of [-1,1]) {
      const a = point(i,1.046,0), b = point(i+.35,1.025,k*.398);
      face([a,b,point(i+.598,1.022,k*.398),point(i+.229,1.046,0)],0x413c33,undefined,tire);
      face([a,b,point(i+.35,.965,k*.398),point(i,.992,0)],rubber,undefined,tire);
    }
  }
  for (let i=0; i<6; i++) {
    const lug = point(i*n/6,.304,.512);
    const hex = depth => Array.from({length:6},(_,j) => [lug[0]+.044*r*Math.cos(j*1.047),
      lug[1]+.044*r*Math.sin(j*1.047),lug[2]+s*depth]);
    strip(hex(-.019),hex(.028),iron,undefined,metal);
    face(hex(.028),rim,undefined,metal);
  }
}

export function tractorBody({box,strip,face,panel}) {
  const body = (x,y,z,w,h,d,color,tilt=0) => box(x,y,z,w,h,d,color,tilt,0,metal);
  body(0,.773,0,3.56,.284,.723,iron);
  body(-1.487,.564,0,.171,.178,1.92,iron);
  body(1.03,1.023,0,.314,.311,1.84,iron);
  const cowling = x => [[-.525,1.103],[.525,1.103],[.525,1.651],[.397,1.839],
    [.197,1.91],[-.197,1.91],[-.397,1.839],[-.525,1.651]].map(([z,y]) => [x,y,z]);
  strip(cowling(-1.96),cowling(.103),enamel,undefined,metal,true);
  body(-1.985,1.447,0,.084,.698,.846,iron);
  body(-2.036,1.459,0,.023,.595,.75,0x221e1d);
  for (let i=-4; i<=4; i++) body(-2.066,1.459,.083*i,.049,.598,.034,rim);
  body(-2.132,.911,0,.194,.214,1.356,rust);
  body(-1.026,1.023,0,1.824,.379,.835,rust);
  for (const s of [-1,1]) {
    body(-1.758,1.564,s*.592,.271,.211,.198,iron);
    const lens = (x,r) => Array.from({length:12},(_,i) => {
      const a = Math.PI*i/6;
      return [x,1.564+r*Math.sin(a),s*.592+r*Math.cos(a)];
    });
    strip(lens(-1.867,.126),lens(-1.926,.109),rim,undefined,metal);
    strip(lens(-1.926,.109),lens(-1.948,.086),iron,undefined,metal);
    strip(lens(-1.948,.086),lens(-1.967,.064),0xffd383,undefined,glass);
    face(lens(-1.967,.064),0xffefac,undefined,glass);
    for (let i=0; i<4; i++) {
      body(-.71+.157*i,1.018,s*.441,.123,.283,.108,iron);
      body(-.71+.157*i,1.043,s*.504,.075,.19,.048,brass);
    }
    body(-.467,.902,s*.511,.773,.068,.073,iron);
    body(-.125,1.023,s*.509,.261,.065,.072,iron,.94);
    body(.563,.524,s*.63,.493,.065,.299,rust);
    for (const k of [-1,1]) body(.563+k*.191,.595,s*.69,.046,.221,.063,iron);
    panel(-.934,1.613,s*.536,1.874,.066,rim,0,metal);
    for (let i=0; i<8; i++) panel(-1.688+i*.096,1.37,s*.535,.054,.279,iron,-.122,metal);
    body(.644,.688,s*.61,.63,.083,.394,iron);
    for (let i=0; i<5; i++) {
      const a = (i-2)*.287;
      body(1.03+1.15*Math.sin(a),1.023+1.15*Math.cos(a),s*.918,.351,.084,.547,i===3 ? rust : enamel,-a);
    }
    body(1.049,1.592,s*.606,.146,1.078,.094,rust);
  }
  body(-1.314,2.336,-.295,.108,1.048,.109,iron);
  body(-1.314,2.392,-.295,.177,.589,.165,rust);
  body(-1.353,2.912,-.294,.112,.204,.109,iron,.57);
  body(.925,1.362,0,.294,.738,.286,rust);
  body(.948,1.742,0,.623,.11,.68,0x462b20);
  body(1.263,1.959,0,.115,.495,.666,0x572f1e,-.231);
  body(.271,1.722,0,.066,.893,.066,iron,-.52);
  const steering = (i,r) => {
    const a = i*Math.PI/6;
    return [.491+.866*r*Math.cos(a),2.106-.5*r*Math.cos(a),r*Math.sin(a)];
  };
  for (let i=0; i<12; i++) {
    face([steering(i,.301),steering(i+1,.301),steering(i+1,.257),steering(i,.257)],iron,undefined,metal);
    if (i%4===0) face([steering(i,.266),steering(i+.32,.266),steering(i,0)],rim,undefined,metal);
  }
}

export const axles = [{ x: 1.03, radius: .982, width: .516, sides: 18 }, { x: -1.487, radius: .529, width: .321, sides: 12 }];

export function tractorWheel(mesh,side,{ x, radius, width },sides) {
  wheel(mesh,side,x,radius,width,sides);
}

export function tractor(mesh) {
  mesh.place(tractorPose.x,tractorPose.z,tractorPose.yaw,() => {
    for (const side of [-1,1]) for (const axle of axles) tractorWheel(mesh,side,axle,axle.sides);
    tractorBody(mesh);
  });
}
