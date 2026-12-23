import { Group } from 'three';
import { kinds, parts } from '../../hologram/worlds/figure-forms.js';
import { pedestrians } from '../../hologram/worlds/pedestrians.js';
import { vertexStage } from './hologram-vertex.mjs';

const footed=[parts.left,parts.right];
const less=(a,b)=>a.map((x,i)=>x-b[i]);
const dot=(a,b)=>a.reduce((sum,x,i)=>sum+x*b[i],0);

export function axial(foot,tip) {
  const span=less(tip,foot), length=Math.hypot(...span), axis=span.map(x=>x/length);
  return p=>{
    const d=less(p,foot), along=dot(d,axis), across=d.map((x,i)=>x-axis[i]*along);
    return {along,across,off:Math.hypot(...across),length,axis};
  };
}

export function walkers(city) {
  const clock={value:0};
  let update;
  const mesh=pedestrians({root:new Group(),phase:{time:clock},tick:fn=>update=fn},city);
  const {trail,gait,hinge}=mesh.material.uniforms, {index}=mesh.geometry, stage=vertexStage(mesh);
  const people=trail.value.map(()=>({vertices:[],faces:[]}));
  const vertices=stage.vertices.map(({position,normal,rig:[person,region,follow,slack],make:[make],dye,trim,uv},i)=>{
    const vertex={i,position,normal,region,follow,slack,kind:make%16,weave:Math.floor(make/16),dye:dye.map(c=>c*c),trim:trim.map(c=>c*c),uv};
    people[person].vertices.push(vertex);
    return Object.assign(vertex,{person});
  });
  for(let t=0;t<index.count;t+=3) {
    const face=[0,1,2].map(k=>vertices[index.getX(t+k)]);
    people[face[0].person].faces.push(face);
  }
  for(const [i,person] of people.entries()) {
    const list=person.vertices, carried=list.filter(v=>v.region===parts.carry && v.follow===1);
    const grip=hinge.value[i].toArray().slice(0,3);
    person.cover=carried.filter(v=>v.kind===kinds.paper || v.kind===kinds.nylon);
    person.crown=person.cover.reduce((best,v)=>v.position[1]>best.position[1] ? v : best);
    const seat=axial(grip,person.crown.position);
    const near=v=>seat(v.position), rod=carried.filter(v=>v.kind===kinds.lacquer && near(v).off<.012);
    const ends=rod.map(v=>near(v).along), low=Math.min(...ends), high=Math.max(...ends);
    person.shaft=[low,high].map(end=>rod.filter(v=>Math.abs(near(v).along-end)<1e-3));
    person.thickness=Math.max(...rod.map(v=>near(v).off));
    person.hand=carried.filter(v=>[kinds.skin,kinds.cloth].includes(v.kind) && Math.abs(near(v).along)<.09 && near(v).off<.08);
    person.head=list.filter(v=>v.region===parts.head && v.position[1]>1.42);
    person.soles=footed.map(region=>list.filter(v=>v.region===region && v.position[1]<.012));
    person.limbs=person.faces.filter(face=>face.every(v=>footed.includes(v.region)));
    person.cloth=person.faces.filter(face=>face.every(v=>v.region===parts.wrap || v.region===parts.hang));
    person.figure=person.faces.filter(face=>face.every(v=>v.region!==parts.ground && ![kinds.paper,kinds.nylon].includes(v.kind) && !(v.region===parts.carry && [kinds.lacquer,kinds.gold].includes(v.kind))));
  }
  const world=v=>stage.vertex(v.i).gl_Position.slice(0,3);
  return {
    mesh,people,world,
    route:person=>({path:trail.value[person].toArray(),size:gait.value[person].y,phase:gait.value[person].x}),
    pose(time) { update(clock.value=time); stage.settle(); },
    body(v) {
      const [x,y,z]=world(v), {x:ox,y:oz,z:dx,w:dz}=trail.value[v.person], size=gait.value[v.person].y;
      return [((x-ox)*dz-(z-oz)*dx)/size,y/size,((x-ox)*dx+(z-oz)*dz)/size];
    },
  };
}
