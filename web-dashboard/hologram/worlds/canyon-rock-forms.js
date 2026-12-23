import * as THREE from 'three';

const withinSlot = value => Math.abs(value)<.91 ? value : Math.sign(value)*(.91+.09*Math.tanh((Math.abs(value)-.91)/.09));

const formations = [
  {
    beds:[[0,96,99,81],[9,84,94,74],[22,68,88,72],[26,49,84,62],[51,41,72,52],[54,48,79,59],[58,41,70,50],[76,38,64,49],[78,54,72,64],[91,54,69,64],[94,46,58,59],[97,49,61,61],[100,41,57,48]],
    fins:[[-61,14,32,36,73,-14,8],[34,58,42,33,34,12,-14],[-38,-45,48,44,56,9,-3]],
  },
  {
    beds:[[0,98,93,73],[14,86,76,68],[35,79,42,63],[38,72,33,52],[66,65,21,39],[69,67,28,45],[74,56,19,36],[79,38,16,33],[84,41,21,32],[86,72,32,49],[95,77,35,47],[100,62,24,38]],
    fins:[[66,-26,33,32,47,-19,4],[19,49,25,42,64,-23,-9],[-69,-36,27,58,29,3,5]],
  },
  {
    beds:[[0,99,96,78],[11,93,84,64],[21,78,75,69],[23,57,74,57],[53,39,65,53],[63,41,57,45],[65,26,36,38],[74,24,38,39],[77,42,54,40],[87,42,53,39],[90,28,56,32],[92,18,51,27],[98,19,47,24],[100,14,35,19]],
    fins:[[-65,-12,33,44,86,-4,15],[59,41,34,44,51,6,-7],[-34,54,22,38,29,8,-3]],
  },
  {
    beds:[[0,97,97,96],[7,92,85,92],[17,64,70,80],[24,57,67,76],[27,46,40,62],[41,24,32,56],[53,23,29,55],[55,35,37,67],[58,31,31,61],[80,37,27,48],[94,42,31,50],[97,46,33,56],[100,37,28,43]],
    fins:[[55,-36,42,55,36,-15,18],[-62,26,36,58,46,21,-1],[9,68,23,25,67,-14,-12]],
  },
  {
    beds:[[0,99,94,84],[14,95,88,74],[21,89,76,80],[24,82,63,74],[49,78,54,68],[51,65,34,56],[66,56,28,49],[69,62,29,52],[72,47,23,46],[85,39,26,42],[89,36,23,39],[93,42,28,41],[98,39,26,40],[100,29,19,36]],
    fins:[[68,8,31,43,79,8,-3],[-49,53,45,36,40,-8,-11],[23,-48,51,42,65,-5,-18]],
  },
  {
    beds:[[0,95,99,77],[12,74,87,65],[17,66,83,73],[20,41,69,52],[34,31,56,42],[57,25,59,39],[61,33,68,44],[64,26,65,43],[77,23,49,36],[86,19,41,34],[88,34,74,52],[94,37,78,55],[98,35,72,54],[100,33,69,41]],
    fins:[[-53,27,45,35,55,6,-14],[60,-42,35,40,31,-7,8],[-16,-53,38,32,24,10,7]],
  },
  {
    beds:[[0,97,98,99],[9,82,91,91],[29,76,79,80],[32,68,57,72],[61,63,44,71],[65,43,23,59],[78,38,27,55],[81,54,41,65],[92,58,41,63],[94,43,37,54],[98,46,38,52],[100,35,33,47]],
    fins:[[-68,-6,29,65,69,-5,10],[66,27,29,47,92,6,-24],[-15,66,35,28,32,17,-13]],
  },
  {
    beds:[[0,97,92,80],[16,78,71,68],[19,76,63,63],[23,45,38,52],[36,31,37,37],[45,26,35,34],[48,44,52,40],[57,51,56,44],[62,39,49,43],[85,29,55,42],[93,36,63,51],[95,32,57,45],[99,39,58,48],[100,27,52,38]],
    fins:[[-60,-19,34,44,56,12,2],[55,-38,44,49,41,13,3],[11,55,39,39,26,21,-7]],
  },
  {
    beds:[[0,97,99,96],[6,90,91,82],[19,87,68,79],[37,82,54,72],[40,66,41,59],[64,61,34,51],[69,52,27,44],[73,66,41,49],[78,61,39,45],[81,57,31,42],[88,53,29,44],[91,81,58,59],[94,84,60,58],[98,83,57,51],[100,67,47,45]],
    fins:[[54,29,38,56,73,-2,3],[-39,-57,50,39,43,6,-6],[-40,56,48,37,52,11,4]],
  },
];

function courses(beds, count, height) {
  const levels = beds.map(([t]) => height*t/100);
  levels[levels.length-1] = height;
  while (levels.length<count) {
    let gap=0, at=0;
    for (let i=1;i<levels.length;i++) {
      const size=levels[i]-levels[i-1];
      if (size>gap) { gap=size; at=i; }
    }
    levels.splice(at,0,levels[at-1]+.47*gap);
  }
  return levels;
}

function section(beds, t) {
  const i = beds.findIndex(([level]) => level>=t*100);
  const end = beds[i<0 ? beds.length-1 : i];
  if (i<=0) return end;
  const start = beds[i-1];
  const f = (100*t-start[0])/(end[0]-start[0]);
  return end.map((v,j)=>start[j]+f*(v-start[j]));
}

function joints(count, draw) {
  const rotation = draw()*Math.PI;
  const angularity = 2.3+draw()*3.8;
  const cuts = new Map();
  for (let i=0;i<count-3;i+=4+Math.floor(3*draw())) {
    cuts.set(i+1, .23+draw()*.27);
  }
  return Array.from({length:count},(_,i)=>{
    const angle = rotation+Math.PI*2*(i+.49*draw())/count;
    const c=Math.cos(angle), s=Math.sin(angle);
    const edge = (Math.abs(c)**angularity+Math.abs(s)**angularity)**(-1/angularity);
    const taper = .89+.12*draw()+.045*Math.sin(3*angle+rotation);
    return {x:c*edge*taper,z:s*edge*taper,cut:cuts.get(i) ?? 0,phase:draw()*6.28};
  });
}

export function strata({seed, radius, height, layers, footprint}) {
  const positions=[], stone=[], indices=[], colors=[], occlusion=[];
  let state = Math.round(seed*1e6);
  const draw = () => (state = Math.imul(1664525,state)+1013904223 >>> 0)/4294967296;
  const slot = Math.abs(Math.round((seed-1.78)/3.71));
  const formation = formations[slot%formations.length];
  const mirror = Math.floor(slot/formations.length)%2 ? -1 : 1;

  function stack(count, levels, outline) {
    const peak=levels.at(-1);
    for (const [index,layer] of layers.entries()) {
      const { base, top, color, selected, mineral }=layer;
      if (base>=peak) break;
      function vertex(x,y,z,shade,inset=0) {
        positions.push(radius*mirror*withinSlot(x),y,6.2*withinSlot(z));
        stone.push(index,mineral,+selected,top-y+inset);
        colors.push(color.r,color.g,color.b);
        occlusion.push(shade);
      }
      function triangle(a,b,c) {
        if (mirror>0) indices.push(a,b,c);
        else indices.push(a,c,b);
      }
      const end = Math.min(top,peak);
      const rows = [base,...levels.filter(y=>Math.fround(y)>Math.fround(base) && Math.fround(y)<Math.fround(end)),end];
      let previous;
      for (const [row,y] of rows.entries()) {
        const {x,z,rim} = outline(y/peak);
        const start = occlusion.length;
        const cap = y===peak, bottom = y===0;
        const shade = bottom ? .42 : cap ? 1 : y===base || y===top ? .82 : 1;
        const chip = cap ? .78*(peak-rows[row-1]) : 0;
        for (const [u,v,ao,drop] of rim) vertex(u,y-chip*drop,v,shade*ao);
        if (previous!==undefined) {
          for (let i=0;i<count;i++) {
            const j=(i+1)%count;
            triangle(previous+i,start+i,previous+j);
            triangle(previous+j,start+i,start+j);
          }
        }
        if (bottom) footprint?.(positions,start,count,peak);
        if (cap || bottom) {
          const center=occlusion.length;
          vertex(x,y,z,shade,radius);
          for (let i=0;i<count;i++) {
            const a=start+i,b=start+(i+1)%count;
            triangle(center,bottom ? a : b,bottom ? b : a);
          }
        }
        previous=start;
      }
    }
  }

  for (let i=0;i<11;i++) {
    const size=.036+.12*draw()**2;
    const x=(2*draw()-1)*(.98-size);
    const z=(.84+draw()*.15-size*.74)*(i%4 ? 1 : -1);
    const h=Math.min(.09*height,radius*size*(.81+1.48*draw()));
    const rays=joints(5,draw);
    stack(5,[0,h*(.45+.36*draw()),h],t=>{
      const scale=size*(1-.15*t-.42*t**5);
      const rim=rays.map(r=>[x+scale*r.x,z+scale*.61*r.z,.81+.17*r.x,.47+.4*r.z]);
      return {x,z,rim};
    });
  }

  for (const [cx,cz,w,d,h,lean,sweep] of formation.fins) {
    const rays=joints(12,draw);
    const ledge = 41+draw()*33;
    const blade = sweep<0;
    const beds = blade
      ? [[0,100,100,100],[19,78,97,83],[ledge-5,66,78,70],[ledge,46,67,57],
        [83,48,46,49],[85,27,43,36],[100,12,21,28]]
      : [[0,100,100,100],[11,92,82,85],[ledge-4,80,63,78],[ledge,58,50,59],
        [86,45,46,51],[91,62,56,58],[97,61,52,52],[100,37,39,38]];
    stack(12,courses(beds,10,height*(h+1.8*Math.sin(seed+h))/100),t=>{
      const [,left,right,depth] = section(beds,t);
      const x=(cx+t*lean+Math.sign(cx)*w*t*(1-t)*.35)/100,z=(cz+t*sweep)/100;
      const rim=rays.map(r=>{
        const k=(1-r.cut*.71+.08*Math.sin(r.phase+7*t))*.0001;
        const u=x+r.x*w*(r.x<0 ? left : right)*k;
        const v=z+r.z*d*depth*k;
        const drop=THREE.MathUtils.clamp(.36+r.x*.53+r.cut,0,1);
        return [u,v,(1-r.cut)*(.62+.38*THREE.MathUtils.smoothstep(t,0,.33)),drop];
      });
      return {x,z,rim};
    });
  }

  const rays=joints(32,draw);
  const twist=.07*Math.sin(seed);
  const slope=.13*Math.cos(seed*1.2);
  stack(32,courses(formation.beds,26,height),t=>{
    const [,left,right,depth]=section(formation.beds,t);
    const z=slope*t*(1-THREE.MathUtils.smoothstep(t,.81,1));
    const course = 2*Math.PI*t*(4+slot%3)+seed;
    const groove = (.5+.5*Math.cos(course))**3;
    const terrace = 1+.054*Math.sin(course)-.108*groove;
    const rim=rays.map(r=>{
      const flute=r.cut*(.73+.27*Math.cos(r.phase+4*t));
      const flake=.049*Math.sin(17*t+r.phase)+.031*Math.sin(38*t+r.phase*3);
      const k=(terrace-flute+flake)*.01;
      const u=r.x*(r.x<0 ? left : right)*k;
      const v=r.z*depth*k;
      const drop=THREE.MathUtils.clamp(.69*r.x*Math.cos(seed)+.65*r.z*Math.sin(seed)+r.cut,0,1);
      return [u+v*twist,z+v,(1-1.22*flute)*(1-.33*groove),Math.round(3*drop)/3];
    });
    return {x:0,z,rim};
  });

  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute('position', new THREE.Float32BufferAttribute(positions, 3));
  geometry.setAttribute('stone', new THREE.Float32BufferAttribute(stone, 4));
  geometry.setAttribute('tint', new THREE.Float32BufferAttribute(colors, 3));
  geometry.setAttribute('occlusion', new THREE.Float32BufferAttribute(occlusion, 1));
  geometry.setIndex(indices);
  geometry.computeVertexNormals();
  return geometry;
}
