import * as THREE from 'three';

const enamel = [10,0x526f89], glass = [4,0x172e41], black = [8,0x101722];
const tire = [3,0x202228], alloy = [1,0xb5c3cc], chrome = [2,0xc0ccd3];
const white = [5,0xe3f6ff], red = [5,0xff1924], amber = [5,0xff922c];
const axles = [1.435,-1.415];
const stations = [
  [-2.21,.895,.84],[-1.82,.95,.92],[-1.42,.96,.94],[-.82,.93,.92],
  [-.14,.90,.9],[-.045,.9,.9],[.21,.886,.9],[.87,.864,.91],
  [1.43,.855,.94],[1.85,.83,.92],[2.19,.718,.84],
];

function panels() {
  const positions = [], paints = [], finishes = [], indices = [];
  function vertex([kind,color],point,axle,ao) {
    paints.push(color>>16,(color>>8)&255,color&255);
    finishes.push(kind,axle,ao);
    return positions.push(...point)/3-1;
  }
  function face(material,points,axle=0,ao=255) {
    const start = positions.length/3;
    for (const point of points) {
      const i = vertex(material,point,axle,ao);
      if (i-start >= 2) indices.push(start,i-1,i);
    }
  }
  function strip(material,rows,axle=0,ao=255) {
    let last;
    for (const row of rows) {
      const pair = row.map(p => vertex(material,p,axle,ao));
      if (last) indices.push(last[0],last[1],pair[1],last[0],pair[1],pair[0]);
      last = pair;
    }
  }
  function geometry() {
    const shape = new THREE.BufferGeometry();
    shape.name = 'Distant fastback';
    shape.setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
    shape.setAttribute('paint',new THREE.BufferAttribute(Uint8Array.from(paints),3,true));
    shape.setAttribute('finish',new THREE.BufferAttribute(Uint8Array.from(finishes),3));
    shape.setIndex(indices);
    shape.computeVertexNormals();
    return shape;
  }
  return { face, strip, geometry };
}

function coachwork({face,strip},s) {
  const shoulder = stations.map(([x,y,w]) => [x,y-.077,s*w]);
  const sill = stations.map(([x,,w]) => [x,.16,s*w*.94]);
  const belt = stations.map(([x,y,w]) => [x,y,s*(w-.094)]);
  strip(enamel,shoulder.map((p,i) => [p,belt[i]]));
  for (const i of [0,3,4,5,6,9]) {
    const a = shoulder[i], b = shoulder[i+1];
    face(enamel,[a,b,sill[i+1],sill[i]],0,204);
    face(black,[sill[i],sill[i+1],[b[0],.16,s*.65],[a[0],.16,s*.65]],0,85);
  }
  for (const [j,x] of axles.entries()) {
    const i = j ? 2 : 8;
    const a = shoulder[i-1], b = shoulder[i], c = shoulder[i+1];
    const arch = [sill[i-1],[x-.392,.38,s*.94],[x-.275,.63,s*.94],[x,.736,s*.94],
      [x+.275,.63,s*.94],[x+.392,.38,s*.94],sill[i+1]];
    strip(enamel,arch.map((p,k) => {
      const edge = k<3 ? a : c;
      const t = (p[0]-x)/(edge[0]-x);
      return [p,b.map((v,j) => v+t*(edge[j]-v))];
    }));
    const well = arch.map(([u,y]) => [u,y,s*.65]);
    strip(black,arch.map((p,k) => [p,well[k]]),0,55);
    face(black,well,0,55);
  }
  const rails = [[-1.42,1.08,.75],[-.82,1.32,.65],[-.14,1.392,.585],[-.045,1.389,.585],
    [.21,1.326,.6],[.87,.957,.76]].map(([x,y,w]) => [x,y,s*w]);
  rails.unshift(belt[1]);
  rails.push(belt[8]);
  for (let i=0; i<rails.length-1; i++) {
    const a = rails[i], b = rails[i+1], l = belt[i+1], r = belt[i+2];
    if (!i) face(enamel,[l,r,b]);
    else if (i===6) face(enamel,[l,r,a]);
    else face(i===3 ? black : glass,[l,r,b,a]);
  }
  const roof = [belt[0],...rails,belt[9],belt[10]];
  const crown = roof.map(([x,y],i) => [x+(i===0 ? -.1 : i===10 ? .1 : 0),y+(i<2 || i>7 ? .018 : .056),0]);
  for (let i=0; i<roof.length-1; i++) {
    const a = roof[i], b = roof[i+1], c = crown[i+1], d = crown[i];
    if (i===2 || i===6) {
      const inset = ([x,y,z]) => [x,y+.006,z*.9];
      face(enamel,[a,b,inset(b),inset(a)]);
      face(glass,[inset(a),inset(b),c,d]);
    } else face(enamel,[a,b,c,d]);
  }
  for (const i of [0,10]) {
    const dir = i ? 1 : -1;
    const end = [sill[i],shoulder[i],belt[i]];
    const center = [[dir*2.31,.16,0],[dir*2.36,shoulder[i][1],0],crown[i]];
    face(black,[sill[i],center[0],[sill[i][0],.16,0]],0,85);
    strip(enamel,end.map((p,k) => [p,center[k]]));
  }
  face(black,[[2.34,.24,0],[2.25,.24,s*.55],[2.29,.49,s*.49],[2.36,.49,0]]);
  face(white,[[2.338,.57,s*.29],[2.198,.606,s*.853],[2.198,.694,s*.838],[2.327,.655,s*.323]]);
  face(amber,[[2.198,.606,s*.853],[2.198,.694,s*.838],[2.04,.69,s*.893],[2.04,.653,s*.891]]);
  face(red,[[-2.367,.76,0],[-2.218,.729,s*.853],[-2.218,.836,s*.853],[-2.367,.795,0]]);
  face(red,[[-2.218,.729,s*.853],[-2.218,.836,s*.853],[-2.01,.833,s*.899],[-2.01,.773,s*.899]]);
  const mirror = [[.55,.968,s*.784],[.55,.981,s*1.081],[.57,1.063,s*1.045],[.57,1.049,s*.881]];
  face(chrome,mirror);
  const tip = [.736,1.01,s*.96];
  for (let j=0; j<4; j++) face(enamel,[mirror[j],mirror[(j+1)%4],tip]);
}

function wheel({face,strip},s,x,axle) {
  function point(i,r,z) {
    const angle = i*Math.PI/5;
    return [x+Math.sin(angle)*r,.346+Math.cos(angle)*r,s*z];
  }
  const ring = Array.from({length:11},(_,i) => i);
  strip(tire,ring.map(i => [point(i,.346,.679),point(i,.346,.921)]),axle,162);
  for (const depth of [.679,.921]) face(tire,ring.slice(0,10).map(i => point(i,.346,depth)),axle);
  face(black,ring.slice(0,10).map(i => point(i,.254,.923)),axle);
  face(alloy,[0,2,4,6,8].map(i => point(i,.064,.925)),axle);
  for (let i=0; i<10; i+=2) {
    face(alloy,[point(i,.064,.925),point(i,.254,.925),point(i+.55,.254,.925),point(i+2,.064,.925)],axle);
  }
}

export function distantFastback() {
  const shell = panels();
  for (const side of [-1,1]) {
    coachwork(shell,side);
    axles.forEach((x,i) => wheel(shell,side,x,i+1));
  }
  shell.face(black,[[-2.21,.16,-.65],[2.19,.16,-.65],[2.19,.16,.65],[-2.21,.16,.65]],0,85);
  return shell.geometry();
}
