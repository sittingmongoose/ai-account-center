const { sin,cos,PI } = Math;

const west = [
  [-132,19,18],[-124,22,13],[-116,19,6],[-111,25,1],[-107,26,-4],
  [-103,24,-6],[-101,14,-8],[-96,12,-5],[-94,15,0],[-92,25,2],
  [-88,27,4],[-87,25,5],[-86,19,7],[-83,17,6],[-81,10,1],
  [-77,8,-3],[-73,6,-9],[-66,4,-14],
];

const bend = [
  [-41,7,-6],[-36,10,-9],[-32,9,-10],[-27,13,-11],[-25,17,-8],
  [-22,15,-6],[-20,12,-4],[-17,11,2],[-14,12,5],[-11,18,7],
  [-8,21,9],[-4,20,10],[0,21,9],[3,18,6],[6,17,3],[8,9,-4],
  [13,8,-7],[17,13,-9],[21,14,-7],[24,12,-6],[30,8,0],[39,5,7],
];

const saddle = [
  [-48,8,8],[-42,12,6],[-38,13,2],[-36,19,1],[-33,19,-2],
  [-30,16,-1],[-29,23,1],[-24,25,5],[-22,21,8],[-17,20,11],
  [-15,13,9],[-12,12,5],[-8,7,0],[-3,6,-5],[3,8,-8],
  [9,9,-9],[12,15,-6],[15,14,-4],[19,16,-3],[23,12,-4],
  [28,11,-8],[34,7,-11],[40,6,-11],
];

const profile = [
  [0,2.18,.4],[.27,1.32,.78],[.42,1.07,1],[.455,.69,.44],
  [.73,.65,.81],[.87,.57,.61],[.925,.71,1],[1,.46,1],
  [1,-.41,.93],[.43,-.81,.67],[0,-1.72,.44],
];

export function rim(point,indices,draw) {
  function bluff(path,angle,reach,depth,scale,step) {
    const c = cos(angle), s = sin(angle);
    let previous;
    function column(x,crest,offset) {
      const cut = draw()**3;
      const spur = .31*sin(.67*x+angle)+.42*cos(1.87*x)-1.42*cut;
      const cap = crest*scale;
      const top = cap-.62*sin(.22*x+angle)+.68*(draw()-.5)-cut*(1.1+.093*cap);
      const lean = depth*(draw()-.5)*.19;
      const center = offset+depth*.5*spur;
      const bench = Math.max(.34*top,Math.min(.50*top,7.5+1.08*sin(.18*x+angle)+.012*x));
      let first;
      for (const [j,[t,width,ao]] of profile.entries()) {
        const level = j===2 || j===3 ? bench+(j-2)*Math.min(.62,.11*top) : t*top;
        const height = t ? level*(1+.034*(draw()-.5)) : -4;
        const flute = sin(.94*x+.24*height+angle);
        const dz = center+depth*(width+.074*flute+.082*(draw()-.5))+t*lean-reach;
        const shade = ao*(1-.57*cut+.08*flute);
        const k = point(c*x-s*dz,height,s*x+c*dz,shade);
        if (!j) first = k;
        if (j && previous!==undefined) {
          const a = previous+j;
          indices.push(a-1,k-1,a,a,k-1,k);
        }
      }
      if (previous===undefined) end(first,true);
      previous = first;
    }
    function end(start,left) {
      function triangle(a,b,c) {
        if (left) indices.push(start+a,start+b,start+c);
        else indices.push(start+a,start+c,start+b);
      }
      triangle(0,1,10);
      triangle(1,2,10);
      triangle(2,9,10);
      for (let i=2;i<5;i++) triangle(i,i+1,9);
      triangle(5,8,9);
      triangle(5,6,8);
      triangle(6,7,8);
    }
    for (const [i,[x,y,z]] of path.entries()) {
      if (i) {
        const [u,v,w] = path[i-1];
        const slices = Math.ceil((x-u)/step);
        for (let j=1;j<slices;j++) {
          const t = j/slices;
          column(u+t*(x-u),v+t*(y-v),w+t*(z-w));
        }
      }
      column(x,y,z);
    }
    end(previous,false);
  }
  bluff(west,0,102,8,1.05,2.65);
  bluff(bend,PI*.48,117,10,.96,7);
  bluff(saddle,PI*.84,108,8,.81,7);
  bluff(bend,PI*1.21,121,12,1.19,7);
  bluff(saddle,PI*1.56,113,9,.87,7);
}

export function foothills(point,indices) {
  const ridge = [
    [-61,-115,4.8],[-55,-114,7.9],[-49,-117,7.4],[-44,-118,6.1],
    [-39,-120,5.6],[-33,-118,6.2],[-31,-117,8.6],[-26,-116,8.4],
    [-23,-119,6.6],[-18,-121,4.4],[-10,-121,5.2],[-4,-120,6.1],
    [2,-117,8.2],[9,-114,8.5],[15,-112,6.7],[22,-109,6.1],
  ];
  let previous;
  for (const [x,z,h] of ridge) {
    const start = point(x,-3,z+13+2*sin(x),.42);
    point(x,h*.71,z+4+sin(x*.6),.83);
    point(x,h,z+.7*cos(x),1);
    point(x,h-.44,z-3,.87);
    point(x,-3,z-8,.39);
    if (previous!==undefined) {
      for (let i=0;i<4;i++) {
        const a = previous+i, b = start+i;
        indices.push(a,b,a+1,a+1,b,b+1);
      }
    } else {
      indices.push(start,start+1,start+4,start+1,start+2,start+4,start+2,start+3,start+4);
    }
    previous = start;
  }
  const end = previous+4;
  indices.push(end,end-1,end-4,end-1,end-2,end-4,end-2,end-3,end-4);
}
