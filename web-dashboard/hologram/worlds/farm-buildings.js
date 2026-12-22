import { glass, hay, lantern, metal, shingle } from './farm-materials.js';
import { farmMesh } from './farm-mesh.js';

const ivory = 0xffedc5, cedar = 0xb38752, oak = 0x67412d, coal = 0x261e1c;
const zinc = 0x899797, iron = 0x353339, oxblood = 0xb3361d, vermilion = 0xd04421;
const sides = [-1,1];

function barnDoors({box,panel}) {
  box(31,1.6,-9.01,3.16,3.19,.12,coal);
  for (let i=0; i<11; i++) {
    panel(29.56+.288*i,1.611,-8.931,.278,3.176,0x875029,0,lantern);
  }
  for (const s of sides) box(31+s*1.56,1.6,-8.195,.146,3.19,1.574,oak);
  box(31,.063,-8.313,3.11,.126,1.359,cedar);
  box(31,3.065,-8.22,3.11,.228,1.51,oak);
  box(31,.095,-7.45,3.2,.19,.79,oak);
  box(31,3.35,-7.36,6.18,.22,.22,ivory);
  box(31,3.19,-7.19,5.55,.09,.1,iron,0,0,metal);
  for (const s of sides) {
    const x = 31+s*(s<0 ? .81 : 1.12);
    box(31+s*1.59,1.65,-7.43,.16,3.3,.28,ivory);
    box(x,1.61,-7.31,1.5,2.98,.13,oak);
    for (let i=-2; i<=2; i++) panel(x+i*.294,1.6,-7.23,.28,2.94,i%2 ? oxblood : vermilion);
    for (const k of sides) {
      box(x+k*.678,1.61,-7.19,.134,3,.104,ivory);
      box(x,1.61+k*1.422,-7.185,1.24,.146,.101,ivory);
      box(x,1.61,-7.168+k*.014,.121,2.95,.061,ivory,k*.42);
      panel(x+k*.51,3.12,-7.108,.089,.282,iron,0,metal);
      box(x+k*.51,3.21,-7.106,.138,.138,.108,zinc,.78,0,metal);
      const y = 1.61+k*1.08;
      panel(x+s*.54,y,-7.118,.47,.105,iron,0,metal);
      for (const dx of [.37,.63]) panel(x+s*dx,y,-7.107,.041,.041,zinc,.78,metal);
    }
    box(x-s*.58,1.49,-7.086,.056,.298,.092,iron,0,0,metal);
  }
}

function barnLoft({box,panel,face}) {
  box(31,4.41,-7.51,1.76,1.64,.18,coal);
  for (const s of sides) {
    box(31+s*.877,4.4,-7.32,.133,1.66,.24,ivory);
    box(31,4.4+s*.81,-7.3,1.88,.13,.32,ivory);
    box(31+s*1.605,4.388,-7.42,1.17,1.47,.115,oak);
    for (let i=-2; i<=2; i++) panel(31+s*1.605+.222*i,4.39,-7.349,.21,1.41,oxblood);
    for (const h of [3.86,4.91]) panel(31+s*1.605,h,-7.33,1.19,.11,cedar);
    panel(31+s*1.605,4.395,-7.32,1.51,.112,cedar,s*.76);
    face([[31,5.93,-7.17],[31,5.93,-6.37],[31+s*1.03,5.47,-7.17]],zinc,undefined,metal);
    box(31+s*.49,5.685,-7.2,1.13,.132,.16,ivory,-s*.42);
  }
  for (let i=0; i<7; i++) {
    panel(30.338+i*.219,3.76,-7.392,.21,.31+i%3*.044,0xe2ae50,.05*Math.sin(i));
  }
  box(31,5.508,-6.995,.17,.17,1.57,cedar);
  box(31,5.33,-6.436,.23,.23,.14,iron,.785,0,metal);
  panel(31,5.33,-6.36,.114,.114,zinc,.785,metal);
  panel(31,4.91,-6.45,.035,.77,cedar);
  panel(31.043,4.54,-6.45,.119,.047,iron,.57,metal);
}

const barnHeight = u => 6.02-.39*Math.min(u,2.28)-1.32*Math.max(u-2.28,0);
const roofBack = -12.895;
const houseRidge = 5.204;

function barnRoof({box,face,random}) {
  const height = barnHeight;
  for (const s of sides) {
    for (const [a,b,slope] of [[0,2.28,.39],[2.28,3.42,1.32]]) {
      const width = Math.hypot(b-a,height(b)-height(a));
      const x = 31+s*(a+b)/2;
      const y = (height(a)+height(b))/2;
      for (let j=-3; j<=3; j++) {
        box(x,y-.13,-10+j*.936,width+.058,.168,.14,Math.abs(j)===3 ? ivory : cedar,-s*Math.atan(slope));
      }
    }
    for (let row=0; row<6; row++) {
      const u = row*.57, next = u+.57;
      const x = 31+s*u, end = 31+s*next;
      const y = height(u)+.065, low = height(next)+.102;
      box(x,y-.104,-10,.104,.088,5.625,oak);
      for (let col=0; col<10; col++) {
        const z = roofBack+col*.58;
        const loss = random() < (s===1 ? .73 : .42);
        const release = 3+(5-row)*6.9+(9-col)*.18+random()*1.1;
        const motion = [(x+end)/2,(y+low)/2,z+.285,loss ? release : 0];
        const paint = random()<.22 ? 0x96664a : random()<.55 ? 0x52616b : 0x44484c;
        const a = [end,low,z], b = [end,low,z+.574];
        face([[x,y,z],a,b,[x,y,z+.574]],paint,motion,shingle);
        face([a,b,[end,low-.056,z+.574],[end,low-.056,z]],0x433c36,motion,shingle);
      }
    }
  }
  box(31,6.124,-10,.195,.121,5.87,zinc,0,0,metal);
}

export function barn(mesh) {
  const {box,face,random,panel} = mesh;
  for (const s of sides) {
    const z = -10+s*2.49;
    const x = 31+s*3.104;
    face([[x,0,-12.49],[x,0,-7.51],[x,3.91,-7.51],[x,3.91,-12.49]],oak);
    for (let i=0; i<16; i++) {
      const depth = -12.49+i*.311;
      const outer = x+s*.045;
      face([[outer,0,depth],[outer,0,depth+.293],[outer,3.92,depth+.293],[outer,3.92,depth]],oxblood);
    }
    for (let i=-12; i<12; i++) {
      const dx = (i+.5)*.26;
      const low = s>0 && Math.abs(dx)<1.56 ? 3.39 : .1+random()*.084;
      const high = 5.93-.39*Math.min(2.28,Math.abs(dx))-1.32*Math.max(0,Math.abs(dx)-2.28);
      panel(31+dx,(high+low)/2,z,.246,high-low,i%4===0 ? vermilion : oxblood);
    }
    box(x,1.97,-7.477,.184,3.94,.21,ivory);
    box(x,1.97,-12.495,.17,3.94,.15,cedar);
    box(x,.16,-10,.24,.32,5.18,oak);
    for (const depth of [-11.14,-8.84]) {
      const pane = x+s*.061;
      face([[pane,1.6,depth-.61],[pane,1.6,depth+.61],[pane,2.8,depth+.61],[pane,2.8,depth-.61]],0x495263,undefined,glass);
      for (const y of [1.59,2.22,2.8]) box(pane,y,depth,.112,.092,1.33,ivory);
      for (const dz of [-.61,0,.61]) box(pane,2.2,depth+dz,.09,1.24,.073,ivory);
    }
  }
  mesh.place(31,-12.504,Math.PI,() => {
    box(0,4.392,0,1.71,1.059,.081,coal);
    for (let i=-3; i<=3; i++) {
      box(0,4.39+i*.127,.072,1.585,.073,.132,cedar);
    }
    for (const s of sides) {
      box(.849*s,4.39,.076,.109,1.145,.145,ivory);
      box(0,4.39+.519*s,.076,1.753,.111,.155,ivory);
      sash(mesh,1.812*s,2.251,.069,1.034,1.018,false);
    }
  });
  barnRoof(mesh);
  barnDoors(mesh);
  barnLoft(mesh);
}

const sage = 0xb5c4ae, pine = 0x37574e, shale = 0x465465, brick = 0x994631;

function sash({box,panel,face},x,y,z,width,h,broken) {
  const rail = width*.5;
  box(x,y,z,width+.16,h+.17,.085,pine);
  panel(x,y,z+.051,width,h,coal);
  for (const s of sides) {
    for (const t of sides) {
      const cx = x+s*width*.25, cy = y+t*h*.25;
      if (broken && s===1 && t===1) {
        face([[cx-rail*.47,cy+h*.235,z+.062],[cx-rail*.27,cy-h*.115,z+.062],
          [cx-rail*.023,cy+h*.09,z+.062],[cx+rail*.47,cy+h*.235,z+.062]],0x89b0bf,undefined,glass);
      } else {
        panel(cx,cy,z+.062,rail,h*.5,t<0 ? 0x364352 : 0x678594,0,glass);
      }
    }
    box(x+s*(rail+.039),y,z+.076,.082,h+.18,.119,ivory);
    box(x,y+s*(h*.5+.044),z+.089,width+.28,.095,.152,ivory);
  }
  panel(x,y,z+.091,.045,h,ivory);
  panel(x,y,z+.095,width,.06,ivory);
  if (broken) {
    box(x,y-.16,z+.186,width+.37,.143,.058,cedar,.348);
    panel(x-.49*width,y-.16-width*.17,z+.221,.052,.05,iron,.73,metal);
  }
}

function porch(mesh) {
  const {box,face,panel} = mesh;
  box(37.35,.241,-7.85,5.18,.49,1.47,oak);
  for (let i=0; i<6; i++) box(37.35,.49,-7.22-i*.234,5.29,.074,.224,cedar);
  for (let i=0; i<3; i++) box(37.37,.079+i*.16,-6.31-i*.33,1.44,.158,.335,0x958775);
  box(37.35,1.56,-8.496,1.21,2.16,.18,ivory);
  box(37.35,1.548,-8.38,1.024,2.019,.091,pine);
  sash(mesh,37.35,2.015,-8.319,.604,.646,false);
  for (const s of sides) {
    panel(37.35+s*.218,1.052,-8.325,.367,.735,0x273d37);
    panel(37.35+s*.218,1.052,-8.313,.295,.667,pine);
  }
  box(37.762,1.403,-8.302,.088,.095,.127,0xeab967,.7,0,metal);
  for (const s of sides) {
    const x = 37.35+s*1.528;
    sash(mesh,x,1.725,-8.463,.885,1.26,s>0);
    for (const k of sides) {
      const loose = s===1 && k===1;
      const tilt = loose ? .39 : 0;
      const cx = x+k*.709+(loose ? .223 : 0), cy = loose ? 1.61 : 1.725;
      box(cx,cy,-8.34,.31,1.41,.095,pine,tilt);
      for (let i=-4; i<=4; i++) {
        panel(cx-i*.132*Math.sin(tilt),cy+i*.132*Math.cos(tilt),-8.281,.277,.039,0x769181,tilt);
      }
    }
    for (const dx of [.958,2.373]) {
      const post = 37.35+s*dx;
      const lean = s===1 && dx>2 ? -.158 : 0;
      box(post,1.596,-7.289,.137,2.166,.149,ivory,lean);
      for (const y of [.728,2.468]) box(post-lean*(y-1.596),y,-7.289,.213,.31,.213,sage,lean);
      box(post+(dx>2 ? -s : s)*.215,2.431,-7.299,.104,.715,.115,ivory,(dx>2 ? s : -s)*.76);
    }
    for (let i=0; i<7; i++) {
      if (s===1 && i>3) break;
      box(37.35+s*(1.143+i*.175),.864,-7.295,.067,.69,.09,sage);
    }
    box(37.35+s*1.687,s<0 ? 1.228 : 1.058,-7.286,1.447,.112,.154,ivory,s<0 ? 0 : -.283);
    box(37.35+s*1.687,.59,-7.286,1.447,.109,.144,ivory);
  }
  box(37.35,2.591,-7.725,.047,.497,.048,iron,0,0,metal);
  box(37.35,2.321,-7.725,.168,.25,.168,0xffbb58,0,0,lantern);
  for (const s of sides) {
    box(37.35,2.321+s*.142,-7.725,.251,.055,.251,iron,0,0,metal);
    for (const k of sides) box(37.35+s*.088,2.321,-7.725+k*.088,.021,.27,.021,iron,0,0,metal);
  }
  box(37.35,2.681,-7.28,5.294,.179,.196,ivory);
  for (let i=0; i<13; i++) {
    const x = 34.66+i*.414;
    const y = i===12 ? 2.49 : 2.78;
    face([[x,3.244,-8.523],[x+.413,3.244,-8.523],[x+.413,y,-7.035],[x,y,-7.035]],shale,undefined,shingle);
    face([[x,y,-7.035],[x,3.244,-8.523],[x,3.29,-8.523],[x,y+.046,-7.035]],zinc,undefined,metal);
  }
  box(36.794,2.731,-7.052,4.283,.124,.146,zinc,0,0,metal);
  box(39.39,2.454,-7.042,1.09,.124,.146,0xaa6950,-.584,0,metal);
  box(34.765,1.739,-7.113,.105,1.957,.124,zinc,0,0,metal);
  box(34.94,.467,-7.104,.105,.749,.124,zinc,.547,0,metal);
}

function houseRoof({box,face,panel}) {
  const ridge = -10.71;
  for (const s of sides) {
    const x = 37.35+s*2.506;
    face([[x,3.31,ridge-2.12],[x,3.31,ridge+2.12],[x,5.041,ridge]],sage);
    for (let i=0; i<=10; i++) {
      const u = 34.644+.541*i;
      face([[u,5.162,ridge],[u,3.079,ridge+s*2.585],[u,2.94,ridge+s*2.585],[u,4.971,ridge]],cedar);
      face([[u,5.162,ridge],[u+.1,5.162,ridge],[u+.1,3.079,ridge+s*2.585],[u,3.079,ridge+s*2.585]],oak);
      if (i===10) continue;
      for (let j=0; j<6; j++) {
        if (s===1 && i>=6 && j>0 && (i+j*3)%5!==1 && (i<9 || j===3)) continue;
        const z = ridge+s*j*.437, y = 5.192-.352*j;
        const lip = y-.317+(i===8 && s===1 ? .085 : 0);
        face([[u,y,z],[u+.537,y,z],[u+.537,lip,z+s*.446],[u,lip,z+s*.446]],shale,undefined,shingle);
        face([[u,lip,z+s*.446],[u+.537,lip,z+s*.446],[u+.537,lip-.061,z+s*.446],[u,lip-.061,z+s*.446]],iron,undefined,shingle);
        face([[u,y,z],[u,lip,z+s*.446],[u,lip-.061,z+s*.446],[u,y-.023,z]],iron,undefined,shingle);
      }
    }
  }
  box(37.39,houseRidge,ridge,5.611,.137,.197,zinc,0,0,metal);
  box(37.41,3.222,ridge,5.06,.163,4.285,coal);
  for (let j=1; j<6; j++) {
    box(38.92,5.068-.352*j,ridge+j*.437,2.137,.074,.084,oak);
  }
  const cx = 36.447;
  box(cx,3.857,-8.975,1.468,1.161,1.352,sage);
  face([[cx-.757,4.408,-8.295],[cx+.757,4.408,-8.295],[cx,5.012,-8.295]],ivory);
  for (const s of sides) {
    box(cx+s*.41,4.723,-9.227,1.121,.097,2.118,shale,-s*.672,0,metal);
    box(cx+s*.41,4.723,-8.146,1.121,.124,.1,ivory,-s*.672);
  }
  sash({box,face,panel},cx,3.89,-8.282,.741,.845,false);
  box(38.644,5.04,-11.36,.599,1.914,.664,brick);
  for (let i=0; i<7; i++) panel(38.644,4.849+i*.172,-11.018,.593,.024,cedar);
  box(38.644,5.964,-11.36,.727,.173,.799,0xc08564);
  box(38.644,6.074,-11.36,.423,.098,.469,coal);
}

function farmhouseWalls(mesh) {
  const {box,face,random,panel} = mesh;
  for (const s of sides) {
    const x = 37.35+s*2.5, z = -10.71+s*2.12;
    box(x,1.653,-10.71,.058,3.314,4.263,oak);
    box(37.35,1.653,z,5.023,3.314,.058,oak);
    for (const k of sides) box(x,1.68,-10.71+k*2.12,.163,3.37,.158,ivory);
    for (let i=0; i<17; i++) {
      const y = .16+i*.187;
      const edge = 39.85-(i>12 && s===1 ? .3+random()*.251 : 0);
      face([[34.85,y,z+s*.088],[edge,y,z+s*.088],[edge+.014,y+.192,z+s*.033],[34.85,y+.192,z+s*.033]],sage);
      face([[x+s*.088,y,-12.83],[x+s*.088,y,-8.59],[x+s*.033,y+.192,-8.59],[x+s*.033,y+.192,-12.83]],sage);
    }
  }
  mesh.place(37.35,-12.957,Math.PI,() => {
    sash(mesh,-1.48,1.697,0,1.075,1.184,true);
    sash(mesh,.87,1.741,0,.792,1.233,false);
    sash(mesh,1.952,1.741,0,.792,1.233,false);
    box(-.296,1.621,.131,.114,3.235,.137,zinc,0,0,metal);
  });
  for (const s of sides) {
    mesh.place(37.35+s*2.63,-10.71,s*Math.PI/2,() => {
      sash(mesh,-.961,1.83,0,1.054,1.342,false);
      sash(mesh,.959,1.737,0,.782,1.198,s===1);
      panel(0,3.846,0,.586,.586,pine,.785);
      panel(0,3.846,.013,.455,.455,0x5d7d91,.785,glass);
      panel(0,3.846,.026,.061,.68,ivory);
      panel(0,3.846,.028,.68,.061,ivory);
    });
  }
}

export function farmhouse(mesh) {
  farmhouseWalls(mesh);
  houseRoof(mesh);
  porch(mesh);
  hayShed(mesh);
}

export function farmOccluderBoxes(limit) {
  function envelope(build,maxWallY) {
    const yLo = Math.min(.5, maxWallY * .5);
    const mesh = farmMesh(() => .5);
    build(mesh);
    const geom = mesh.geometry();
    const pos = geom.attributes.position, mot = geom.attributes.motion, idx = geom.index;
    let minX = Infinity, maxX = -Infinity, minZ = Infinity, maxZ = -Infinity;
    const add = (x, z) => {
      if (x < minX) minX = x; if (x > maxX) maxX = x;
      if (z < minZ) minZ = z; if (z > maxZ) maxZ = z;
    };
    const count = idx ? idx.count : pos.count;
    for (let i = 0; i < count; i += 3) {
      const i0 = idx ? idx.getX(i) : i;
      const i1 = idx ? idx.getX(i + 1) : i + 1;
      const i2 = idx ? idx.getX(i + 2) : i + 2;
      if (mot.getW(i0) !== 0 || mot.getW(i1) !== 0 || mot.getW(i2) !== 0) continue;
      const pts = [
        [pos.getX(i0), pos.getY(i0), pos.getZ(i0)],
        [pos.getX(i1), pos.getY(i1), pos.getZ(i1)],
        [pos.getX(i2), pos.getY(i2), pos.getZ(i2)],
      ];
      const lo = Math.min(pts[0][1], pts[1][1], pts[2][1]);
      const hi = Math.max(pts[0][1], pts[1][1], pts[2][1]);
      if (hi < yLo || lo > maxWallY) continue;
      for (const p of pts) {
        if (p[1] >= yLo && p[1] <= maxWallY) add(p[0], p[2]);
      }
      for (let e = 0; e < 3; e++) {
        const a = pts[e], b = pts[(e + 1) % 3];
        for (const yCut of [yLo, maxWallY]) {
          if ((a[1] - yCut) * (b[1] - yCut) < 0) {
            const t = (yCut - a[1]) / (b[1] - a[1]);
            add(a[0] + t * (b[0] - a[0]), a[2] + t * (b[2] - a[2]));
          }
        }
      }
    }
    geom.dispose();
    return { minX, maxX, minY: 0, maxY: maxWallY, minZ, maxZ };
  }
  const eave = barnHeight(2.56);
  const boxes = [
    envelope(barn,limit ?? eave),
    envelope(mesh => { farmhouseWalls(mesh); porch(mesh); },limit ?? houseRidge),
  ];
  if (limit == null) {
    boxes.push({minX:29,maxX:33,minZ:roofBack,maxZ:-7.17,minY:eave,maxY:barnHeight(.25)});
  }
  return boxes;
}

function hayShed({box,face,strip,panel,place}) {
  const ry = z => 2.52-.25*(z+5.6);
  for (const s of sides) {
    const z = s<0 ? -8.6 : -5.6, h = s<0 ? 3.28 : 2.52;
    for (const k of sides) box(42+k*1.35,h/2,z,.16,h,.16,oak);
    box(42,h-.06,z,2.86,.14,.16,cedar);
    box(42+s*1.05,2.18,-5.6,.64,.11,.11,cedar,-s*.78);
  }
  place(42,-7.1,Math.PI/2,() => {
    for (let i=0; i<4; i++) {
      const h = i<2 ? 1.6 : 2.84;
      box(0,2.9,-1.35+i*.9,3.4,.12,.1,cedar,.245);
      panel(-1.1+i*.7,h/2,1.38,.62,h,i%2 ? oxblood : cedar);
    }
  });
  for (let i=0; i<4; i++) {
    const y = .16+i*.12;
    if (i<3) box(42,ry(-8.4+i*1.3)+.02,-8.4+i*1.3,2.9,.08,.1,oak);
    box(40.7,y,-7,.24,.11,1.8,cedar,0,i>1 ? [40.7,y,-7,49+i] : 0);
  }
  for (const [x0,x1,dy,c,m,n] of [
    [41.25,42.5,.085,zinc,[41.88,3.35,-8.6,48],4],[42.45,43.6,.08,shale,undefined,1],[42.45,43.6,.125,zinc,[43,3.01,-7.05,50],3],
  ]) {
    for (let i=0; i<n; i++) { const a = -8.8+3.5*i/n, b = a+3.5/n; face([[x0,ry(a)+dy,a],[x1,ry(a)+dy,a],[x1,ry(b)+dy,b],[x0,ry(b)+dy,b]],c,m,shingle); }
  }
  for (let q=-2; q<4; q++) {
    const [x,z] = [[42.1,-7.2],[43.58,-3.24]][q+2] ?? [40.85,-3.65];
    const r = t => [...(q<0 ? [] : [[x,.88,z+t]]),...Array.from({length:q<0 ? 10 : 4},(_,i) => {
      const a = (q<0 ? i/5 : (q*3+i)/6)*Math.PI;
      return [x+.88*Math.cos(a),.88+.88*Math.sin(a),z+t];
    })];
    strip(r(-.76),r(.76),q%2 ? 0xe2ae50 : 0xd59f3e,[x,.88,z,q<0 ? 0 : 100+q],hay,true);
  }
}
