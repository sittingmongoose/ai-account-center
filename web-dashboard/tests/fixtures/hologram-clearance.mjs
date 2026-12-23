import * as THREE from 'three';

const leafSize=6;

function triangleTree(points,corners) {
  const count=corners.length/3,order=Uint32Array.from({length:count},(_,i)=>i),middle=new Float32Array(3*count);
  for (let i=0;i<count;i++) for (let k=0;k<3;k++) middle[3*i+k]=(points[3*corners[3*i]+k]+points[3*corners[3*i+1]+k]+points[3*corners[3*i+2]+k])/3;
  const boxes=[],links=[];
  function grow(from,to) {
    const node=links.length,box=[Infinity,Infinity,Infinity,-Infinity,-Infinity,-Infinity],low=[Infinity,Infinity,Infinity],high=[-Infinity,-Infinity,-Infinity];
    for (let i=from;i<to;i++) {
      const t=order[i];
      for (let k=0;k<3;k++) {
        for (let j=0;j<3;j++) {
          const v=points[3*corners[3*t+j]+k];
          if (v<box[k]) box[k]=v;
          if (v>box[k+3]) box[k+3]=v;
        }
        const m=middle[3*t+k];
        if (m<low[k]) low[k]=m;
        if (m>high[k]) high[k]=m;
      }
    }
    boxes.push(...box);
    links.push([from,to,0]);
    if (to-from<=leafSize) return;
    const spans=[0,1,2].map(k=>high[k]-low[k]),axis=spans.indexOf(Math.max(...spans)),half=(low[axis]+high[axis])/2;
    let a=from,b=to-1;
    while (a<=b) {
      if (middle[3*order[a]+axis]<half) a++;
      else {
        const swap=order[a];
        order[a]=order[b];
        order[b--]=swap;
      }
    }
    if (a===from || a===to) a=(from+to)>>1;
    links[node][0]=-1;
    grow(from,a);
    links[node][2]=links.length;
    grow(a,to);
  }
  grow(0,count);
  const bounds=new Float32Array(boxes),first=Int32Array.from(links,l=>l[0]),end=Int32Array.from(links,l=>l[1]),right=Int32Array.from(links,l=>l[2]);
  const outside=(n,x,y,z)=>{
    const o=6*n,dx=Math.max(bounds[o]-x,0,x-bounds[o+3]),dy=Math.max(bounds[o+1]-y,0,y-bounds[o+4]),dz=Math.max(bounds[o+2]-z,0,z-bounds[o+5]);
    return dx*dx+dy*dy+dz*dz;
  };
  const stack=new Int32Array(128),spot=new THREE.Vector3(),nearest=new THREE.Vector3(),triangle=new THREE.Triangle();
  return {
    bounds:new THREE.Box3(new THREE.Vector3(...bounds.slice(0,3)),new THREE.Vector3(...bounds.slice(3,6))),
    distance(x,y,z,within) {
      let best=within*within,top=0;
      spot.set(x,y,z);
      stack[top++]=0;
      while (top) {
        const node=stack[--top];
        if (outside(node,x,y,z)>=best) continue;
        if (first[node]>=0) {
          for (let i=first[node];i<end[node];i++) {
            const o=3*order[i];
            triangle.a.fromArray(points,3*corners[o]);
            triangle.b.fromArray(points,3*corners[o+1]);
            triangle.c.fromArray(points,3*corners[o+2]);
            best=Math.min(best,triangle.closestPointToPoint(spot,nearest).distanceToSquared(spot));
          }
          continue;
        }
        const a=node+1,b=right[node],nearer=outside(a,x,y,z)<outside(b,x,y,z);
        stack[top++]=nearer ? b : a;
        stack[top++]=nearer ? a : b;
      }
      return Math.sqrt(best);
    },
  };
}

function drawnTriangles({attributes:{position},index,drawRange:{start,count}},place) {
  const points=new Float32Array(3*position.count),p=new THREE.Vector3();
  for (let i=0;i<position.count;i++) p.fromBufferAttribute(position,i).applyMatrix4(place).toArray(points,3*i);
  const stop=Math.min((index ?? position).count,start+count),corners=new Uint32Array(Math.max(0,stop-start));
  for (let i=start;i<stop;i++) corners[i-start]=index ? index.getX(i) : i;
  return {points,corners};
}

const shown=node=>{
  for (let up=node;up;up=up.parent) if (!up.visible) return false;
  return true;
};
const measured=new Set(['Alpine ridge','Day clock','Hourly totals','Weekly totals','City blocks']);
const solid=({isMesh,name,geometry,material,userData})=>isMesh && !geometry.isInstancedBufferGeometry && (!material.transparent || measured.has(name)) && material.visible!==false
  && !userData.overlay && !userData.roams && userData.text===undefined;
const still=new THREE.Matrix4(),column=new THREE.Vector3();
const scales=place=>[0,4,8].map(k=>column.fromArray(place.elements,k).length());
const between=(box,x,y,z)=>Math.hypot(Math.max(box.min.x-x,0,x-box.max.x),Math.max(box.min.y-y,0,y-box.max.y),Math.max(box.min.z-z,0,z-box.max.z));
const apart=(a,b)=>Math.hypot(...['x','y','z'].map(axis=>Math.max(0,a.min[axis]-b.max[axis],b.min[axis]-a.max[axis])));

function surfaces(root,each,above=-Infinity) {
  const trees=new Map(),pieces=new Map(),extents=new Map(),toRoot=new THREE.Matrix4(),place=new THREE.Matrix4(),site=new THREE.Matrix4();
  const local=new THREE.Vector3(),nearest=new THREE.Vector3(),box=new THREE.Box3(),around=new THREE.Box3(),triangle=new THREE.Triangle();
  function extentOf({attributes:{position}}) {
    let kept=extents.get(position);
    if (kept?.version!==position.version) extents.set(position,kept={version:position.version,box:new THREE.Box3().setFromBufferAttribute(position)});
    return kept.box;
  }
  function treeOf(node,even) {
    const {index,drawRange:{start,count},attributes:{position}}=node.geometry;
    const drawn=[index?.version,position.version,start,count,...even ? [] : place.elements].join();
    let kept=trees.get(node);
    if (kept?.drawn!==drawn) {
      const {points,corners}=drawnTriangles(node.geometry,even ? still : place),toHeight=even ? place : still;
      const height=c=>local.fromArray(points,3*c).applyMatrix4(toHeight).y;
      const dry=above===-Infinity ? corners : corners.filter((_,i)=>[0,1,2].some(k=>height(corners[i-i%3+k])>above));
      trees.set(node,kept={drawn,tree:dry.length ? triangleTree(points,dry) : undefined});
    }
    return kept.tree;
  }
  function toMesh(node,points,radii,widest,gap) {
    if (apart(box.copy(extentOf(node.geometry)).applyMatrix4(place),around)-widest>=gap.distance) return;
    const sides=scales(place),scale=Math.min(...sides),even=Math.max(...sides)<1.001*scale,tree=treeOf(node,even);
    if (!tree) return;
    if (!even) place.identity();
    box.copy(tree.bounds).applyMatrix4(place);
    if (apart(box,around)-widest>=gap.distance) return;
    const size=even ? scale : 1;
    place.invert();
    for (let i=0;i<points.length;i+=3) {
      const radius=radii?.[i/3] ?? 0;
      local.fromArray(points,i).applyMatrix4(place);
      note(gap,tree.distance(local.x,local.y,local.z,(gap.distance+radius)/size)*size-radius,node);
    }
  }
  function toPieces(node,points,radii,widest,gap) {
    const {geometry}=node;
    if (!pieces.has(geometry)) pieces.set(geometry,{...drawnTriangles(geometry,still),bounds:new THREE.Box3().setFromBufferAttribute(geometry.attributes.position)});
    const {points:own,corners,bounds}=pieces.get(geometry),base=place.clone(),world=new Float32Array(own.length);
    for (let k=0;k<node.count;k++) {
      node.getMatrixAt(k,site);
      place.multiplyMatrices(base,site);
      box.copy(bounds).applyMatrix4(place);
      if (apart(box,around)-widest>=gap.distance) continue;
      for (let i=0;i<own.length;i+=3) local.fromArray(own,i).applyMatrix4(place).toArray(world,i);
      for (let i=0;i<points.length;i+=3) {
        const radius=radii?.[i/3] ?? 0;
        local.fromArray(points,i);
        if (between(box,local.x,local.y,local.z)-radius>=gap.distance) continue;
        for (let c=0;c<corners.length;c+=3) {
          triangle.a.fromArray(world,3*corners[c]);
          triangle.b.fromArray(world,3*corners[c+1]);
          triangle.c.fromArray(world,3*corners[c+2]);
          if (Math.max(triangle.a.y,triangle.b.y,triangle.c.y)<=above) continue;
          note(gap,triangle.closestPointToPoint(local,nearest).distanceTo(local)-radius,node);
        }
      }
    }
  }
  function note(gap,distance,node) {
    if (distance<gap.distance-1e-6) Object.assign(gap,{distance:Math.max(0,distance),from:node.name || node.parent.name || node.type});
  }
  return {
    distance(points,radii,within=Infinity) {
      const gap={distance:within,from:undefined},widest=radii ? Math.max(...radii) : 0;
      around.setFromArray(points);
      toRoot.copy(root.matrixWorld).invert();
      each(node=>{
        if (!shown(node)) return;
        place.multiplyMatrices(toRoot,node.matrixWorld);
        (node.isInstancedMesh ? toPieces : toMesh)(node,points,radii,widest,gap);
      });
      return gap;
    },
  };
}

export const solidScenery=(root,without=[],above)=>surfaces(root,see=>root.traverse(node=>{
  if (solid(node) && !without.includes(node.name)) see(node);
}),above);

const spot=new THREE.Vector3(),pivot=new THREE.Vector3();

function posed(mesh,i,out) {
  const {attributes:{position,axle,panel}}=mesh.geometry,{uniforms}=mesh.material;
  out.fromBufferAttribute(position,i);
  if (axle && uniforms.apart) {
    pivot.fromBufferAttribute(axle,i);
    out.sub(pivot).applyAxisAngle(uniforms.axis.value,uniforms.turn.value*axle.getW(i)).addScaledVector(pivot,uniforms.apart.value);
    const {x:bend,y:beat,z:waves,w:phase}=uniforms.flex.value,{x}=out;
    out.y+=beat*THREE.MathUtils.clamp(.55-x,0,2)*Math.sin(waves*x+phase)-bend*x*x;
  }
  if (panel?.getX(i)>.5) {
    const swing=.89*uniforms.time.value+uniforms.variant.value*3,sway=.133*Math.sin(swing),nod=.078*Math.sin(.73*swing+1.4),drop=Math.max(0,-5.86-out.y);
    out.y+=(sway*out.x+nod*out.z+.5*drop*(sway*sway+nod*nod))*THREE.MathUtils.smoothstep(drop,0,1.5);
    out.x+=drop*sway;
    out.z+=drop*nod;
  }
  return out;
}

export function craftSurface(root,mesh,{every=3,place=mesh.matrixWorld}={}) {
  const {position,veil,panel}=mesh.geometry.attributes,inside=root.matrixWorld.clone().invert().multiply(place),out=[];
  for (let i=0;i<position.count;i+=every) {
    if (veil?.getZ(i)>0 || panel?.getX(i)===3) continue;
    out.push(...posed(mesh,i,spot).applyMatrix4(inside).toArray());
  }
  for (const part of mesh.children) if (part.isMesh && !part.material.transparent) out.push(...craftSurface(root,part,{every}));
  return Float32Array.from(out);
}

const {smoothstep}=THREE.MathUtils;

function feathered(p,{x:raise,y:curl,z:lift,w:sweep},{w:tip},{w:roll}) {
  const x=Math.abs(p.x),side=Math.sign(p.x);
  const turn=(a,b,angle,u,v)=>{
    const h=p[a]-u,k=p[b]-v;
    p[a]=u+h*Math.cos(angle)-k*Math.sin(angle);
    p[b]=v+h*Math.sin(angle)+k*Math.cos(angle);
  };
  turn('y','z',lift*smoothstep(x,1.15,4.78),.05,-.34);
  turn('x','z',sweep*side*smoothstep(x,2.37,3.44),2.46*side,-.44);
  turn('x','y',side*(curl*smoothstep(x,2.1,2.92)+tip*smoothstep(x,2.41,4.98)),2.48*side,.09);
  turn('x','y',(raise*side+roll)*smoothstep(x,.28,.84),.32*side,.05);
  return p;
}

export function hawkSurface(root,mesh,{mate=false,every=3}={}) {
  const {position}=mesh.geometry.attributes,uniforms=mesh.material.uniforms,out=[];
  const pose=(mate ? ['mateStroke','mateTrim','mateRudder'] : ['stroke','trim','rudder']).map(name=>uniforms[name].value);
  const inside=root.matrixWorld.clone().invert().multiply(mesh.matrixWorld);
  if (mate) inside.multiply(uniforms.mate.value);
  for (let i=0;i<position.count;i+=every) out.push(...feathered(spot.fromBufferAttribute(position,i),...pose).applyMatrix4(inside).toArray());
  return Float32Array.from(out);
}

function bending(mesh) {
  const {geometry:{attributes:{position,voyage,panel}},material:{uniforms}}=mesh;
  if (voyage) return (i,out)=>{
    const {x,y:z,z:course}=uniforms.fleet.value[voyage.getY(i)];
    return out.fromBufferAttribute(position,i).multiplyScalar(voyage.getZ(i)).applyAxisAngle(THREE.Object3D.DEFAULT_UP,-course).add(pivot.set(x,0,z));
  };
  if (uniforms.stroke) return (i,out)=>feathered(out.fromBufferAttribute(position,i),uniforms.stroke.value,uniforms.trim.value,uniforms.rudder.value);
  if (panel || uniforms.flex?.value.lengthSq()>0) return (i,out)=>posed(mesh,i,out);
}

export function movingThings(root,names) {
  const things=names.map(name=>{
    const node=root.getObjectByName(name),bend=bending(node),{index,attributes:{position}}=node.geometry;
    if (!bend) return {node,drawn:node};
    const geometry=new THREE.BufferGeometry().setAttribute('position',new THREE.BufferAttribute(new Float32Array(3*position.count),3)).setIndex(index);
    return {node,bend,drawn:Object.assign(new THREE.Mesh(geometry),{name})};
  });
  const bodies=surfaces(root,see=>things.forEach(({drawn})=>see(drawn)));
  return {
    distance(...body) {
      for (const {node,bend,drawn} of things) {
        if (!bend) continue;
        drawn.visible=shown(node);
        if (!drawn.visible) continue;
        const {position}=drawn.geometry.attributes;
        for (let i=0;i<position.count;i++) bend(i,spot).toArray(position.array,3*i);
        position.needsUpdate=true;
        drawn.matrixWorld.copy(node.matrixWorld);
      }
      return bodies.distance(...body);
    },
  };
}

const wingbeat=.45;

export function frameFlockSurface(mesh) {
  const {position}=mesh.geometry.attributes,passage=mesh.material.uniforms.passage.value,out=[],radii=[];
  for (let k=0;k<passage.length;k+=3) {
    const [before,here,after]=passage.slice(k,k+3),yaw=Math.atan2(before.z-after.z,after.x-before.x),size=here.w;
    for (let i=0;i<position.count;i++) {
      spot.fromBufferAttribute(position,i);
      radii.push(wingbeat*size*Math.abs(spot.z));
      out.push(...spot.multiplyScalar(size).applyAxisAngle(THREE.Object3D.DEFAULT_UP,yaw).add(here).toArray());
    }
  }
  return [Float32Array.from(out),radii];
}
