import * as THREE from 'three';

const point = (x,y,z) => new THREE.Vector3(x,y,z);

export const part = {
  glass:0, basalt:1, coping:2, pier:3, louver:4, fan:5, beacon:6,
  bronze:7, soffit:8, leaves:9, lobby:10, rail:11, door:12, lantern:13, skylight:14,
};

export function structure() {
  const positions = [], normals = [], panels = [], kinds = [], indices = [];
  function face(a,b,c,d,kind,left=0,right=1) {
    const start = kinds.length;
    const normal = b.clone().sub(a).cross(c.clone().sub(a)).normalize();
    for (const p of d ? [a,b,c,d] : [a,b,c]) {
      positions.push(p.x,p.y,p.z);
      normals.push(normal.x,normal.y,normal.z);
      panels.push(p === a || p === d ? left : right,Number(p === c || p === d));
      kinds.push(kind);
    }
    indices.push(start,start+1,start+2);
    if (d) indices.push(start,start+2,start+3);
  }
  function wrap(bottom,top,kind,bays) {
    for (let i=0; i<bottom.length; i++) {
      const j = (i+1)%bottom.length;
      face(bottom[i],bottom[j],top[j],top[i],kind,bays?.[i],bays?.[i+1]);
    }
  }
  function cap(ring,kind) {
    if (ring.length === 4) return face(...ring,kind);
    const center = point(0,0,0);
    for (const p of ring) center.add(p);
    center.divideScalar(ring.length);
    ring.forEach((p,i) => face(p,ring[(i+1)%ring.length],center,null,kind));
  }
  function volume(bottom,top,kind,lid=kind,underside=kind) {
    wrap(bottom,top,kind);
    cap(top,lid);
    cap(bottom.slice().reverse(),underside);
  }
  function box(x,y,z,w,h,d,kind,lid,underside) {
    const corners = level => [[-1,1],[1,1],[1,-1],[-1,-1]].map(([a,b]) => point(x+a*w/2,level,z+b*d/2));
    volume(corners(y),corners(y+h),kind,lid,underside);
  }
  function beam(a,b,width,depth,kind) {
    const axis = b.clone().sub(a).normalize();
    const across = Math.abs(axis.y)>.95 ? point(1,0,0) : point(-axis.z,0,axis.x);
    const back = axis.clone().cross(across).normalize();
    across.copy(back).cross(axis).normalize();
    const end = p => [[-1,-1],[1,-1],[1,1],[-1,1]].map(([u,v]) =>
      p.clone().addScaledVector(across,u*width*.5).addScaledVector(back,v*depth*.5));
    volume(end(a),end(b),kind);
  }
  function geometry() {
    const mesh = new THREE.BufferGeometry();
    mesh.setIndex(indices);
    for (const [key,data,size] of [['position',positions,3],['normal',normals,3],['uv',panels,2],['part',kinds,1]]) {
      mesh.setAttribute(key,new THREE.Float32BufferAttribute(data,size));
    }
    mesh.computeBoundingBox();
    return mesh;
  }
  return { wrap,cap,box,volume,beam,geometry };
}

function plan(variant) {
  if (variant === 0) return [
    [-.96,.02],[-.81,.46],[-.53,.75],[-.2,.88],[.13,.92],[.44,.76],[.72,.49],[.9,.16],
    [.94,-.09],[.73,-.47],[.44,-.75],[.12,-.89],[-.2,-.86],[-.51,-.71],[-.79,-.45],[-.92,-.18],
  ];
  if (variant === 3) return Array.from({length:24},(_,i) => {
    const angle = i*Math.PI/12;
    return [Math.sin(angle)*.9,Math.cos(angle)*.91];
  });
  const edge = variant === 1
    ? [[-.76,.83],[-.53,.83],[-.44,.71],[-.32,.71],[-.36,.92],[.36,.92],[.32,.71],[.44,.71],[.53,.83],[.76,.83]]
    : [[-.56,.87],[.56,.87],[.72,.827],[.827,.72]];
  return Array.from({length:4},(_,i) => edge.map(([x,z]) => [[x,z],[z,-x],[-x,-z],[-z,x]][i])).flat();
}

function mass(variant,t,section) {
  if (variant === 0) {
    const sweep = Math.pow(t,2.6);
    return [.91-.53*sweep,.98-.4*sweep,.415*sweep-.035,.0,(t-.43)*1.29];
  }
  if (variant === 1) {
    const step = [1,.86,.67,.46][section];
    return [step,step,0,0,0];
  }
  if (variant === 2) {
    const [w,x,z] = [[.88,-.105,.024],[.86,.105,-.048],[.84,-.13,.058],[.69,.21,-.01]][section];
    return [w,.96-.06*section,x,z,0];
  }
  const radius = .67+.32*Math.sin(.16+3.48*t);
  return [radius,radius,-.064*Math.sin(2*Math.PI*t),0,0];
}

export function envelope(variant,width,depth,baseY,roofY,floors) {
  const outline = plan(variant);
  const storey = (roofY-baseY)/floors;
  const levels = [[.31,.65],[.41,.69,.874],[.28,.56,.81],[.36,.7]][variant].map(t => Math.round(t*floors));
  const garden = i => levels.includes(i);
  const section = i => levels.filter(level => i>level).length;
  function ring(y,floor,scale=1) {
    const t = THREE.MathUtils.clamp((y-baseY)/(roofY-baseY),0,1);
    const [w,d,x,z,turn] = mass(variant,t,section(floor));
    const c = Math.cos(turn), s = Math.sin(turn);
    return outline.map(([a,b]) => point(
      width*.5*(x+scale*(a*w*c-b*d*s)),y,depth*.5*(z+scale*(a*w*s+b*d*c))));
  }
  function bays(y,floor,scale) {
    const wall = ring(y,floor,scale);
    const ends = [0];
    wall.forEach((p,i) => ends.push(ends[i]+p.distanceTo(wall[(i+1)%wall.length])));
    const count = 3*Math.round(ends.at(-1)/(storey*1.14));
    return ends.map(x => x*count/ends.at(-1));
  }
  return {variant,width,depth,baseY,roofY,floors,storey,garden,section,ring,bays};
}
