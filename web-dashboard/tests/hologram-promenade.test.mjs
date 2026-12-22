import assert from 'node:assert/strict';
import test from 'node:test';
import { Raycaster } from 'three';
import { kinds, parts } from '../hologram/worlds/figure-forms.js';
import { lanes } from '../hologram/worlds/promenade.js';
import { axial, walkers } from './fixtures/hologram-walkers.mjs';

const mean=list=>list[0].map((_,k)=>list.reduce((sum,p)=>sum+p[k],0)/list.length);
const apart=(a,b)=>Math.hypot(...a.map((x,i)=>x-b[i]));
const lap=([,,r,length,,speed])=>2*(2*length+Math.PI*r)/speed;
const round=value=>JSON.stringify(value,(_,x)=>typeof x==='number' ? Number(x.toFixed(4)) : x);

const slice=.02;

function draped(cloth) {
  const layers=new Map();
  for(const face of cloth) {
    const heights=face.map(p=>p[1]);
    for(let k=Math.floor(Math.min(...heights)/slice);k<=Math.floor(Math.max(...heights)/slice);k++) {
      if(!layers.has(k)) layers.set(k,[]);
      layers.get(k).push(face);
    }
  }
  return ([x,y,z])=>{
    const cuts=[];
    for(const face of layers.get(Math.floor(y/slice)) ?? []) {
      const cut=[];
      for(let k=0;k<3;k++) {
        const a=face[k], b=face[(k+1)%3];
        if(a[1]>y===b[1]>y) continue;
        const t=(y-a[1])/(b[1]-a[1]);
        cut.push([a[0]+(b[0]-a[0])*t,a[2]+(b[2]-a[2])*t]);
      }
      if(cut.length) cuts.push(cut);
    }
    if(!cuts.length) return Infinity;
    const out=Math.hypot(x,z)<1e-3 ? [1e-3,0] : [x,z], length=Math.hypot(...out);
    let furthest=-Infinity;
    for(const [a,b] of cuts) {
      const [ax,az]=a, ex=b[0]-ax, ez=b[1]-az;
      const det=out[0]*ez-out[1]*ex;
      if(Math.abs(det)<1e-12) continue;
      const reach=(ax*ez-az*ex)/det, along=(ax*out[1]-az*out[0])/det;
      if(along>=-1e-6 && along<=1+1e-6 && reach>0) furthest=Math.max(furthest,(reach-1)*length);
    }
    return furthest;
  };
}

function *spread([a,b,c]) {
  const n=Math.ceil(Math.max(apart(a,b),apart(a,c),apart(b,c))/.03);
  for(let i=0;i<=n;i++) for(let j=0;i+j<=n;j++) yield a.map((x,k)=>x+(b[k]-x)*i/n+(c[k]-x)*j/n);
}

function silhouette(faces,plane) {
  const cells=new Set(), cell=.02;
  for(const [a,b,c] of faces.map(face=>face.map(v=>plane.map(k=>v.position[k])))) {
    const n=Math.ceil(Math.max(apart(a,b),apart(a,c))/(cell*.6))+1;
    for(let i=0;i<=n;i++) for(let j=0;i+j<=n;j++) {
      cells.add([0,1].map(k=>Math.floor((a[k]+(b[k]-a[k])*i/n+(c[k]-a[k])*j/n)/cell)).join());
    }
  }
  return cells;
}

const alike=(a,b)=>{
  let both=0;
  for(const cell of a) if(b.has(cell)) both++;
  return both/(a.size+b.size-both);
};

for(const city of [false,true]){
  const name=city?'Skyline':'Kyoto', crowd=walkers(city), {mesh,people}=crowd;
  const everyone=fn=>people.map((person,i)=>fn(person,i));

  test(name+' pedestrians share one reflected batch, stay out of picking and repeat the same motion',t=>{
    const {geometry,material}=mesh, {trail,gait,feet,poise}=material.uniforms;
    const snapshot=time=>{
      crowd.pose(time);
      return [trail,gait,feet,poise].flatMap(({value})=>value.map(v=>v.toArray()));
    };
    assert.equal(people.length,city?7:4);
    assert.deepEqual(mesh.parent.children,[mesh]);
    assert.equal(geometry.groups.length,0);
    const triangles=everyone(({faces})=>faces.length);
    t.diagnostic(round({triangles,total:geometry.index.count/3}));
    assert.equal(triangles.reduce((a,b)=>a+b),geometry.index.count/3);
    assert.ok(geometry.index.count/3<(city?2700:24200));
    assert.ok(Math.max(...triangles)<(city?400:6300));
    assert.ok(mesh.layers.isEnabled(2));
    assert.deepEqual(new Raycaster().intersectObject(mesh),[]);
    const rest=snapshot(0), first=snapshot(12.54);
    assert.notDeepEqual(first,rest);
    assert.deepEqual(first,snapshot(12.54));
    snapshot(251.01);
    assert.deepEqual(rest,snapshot(0));
    assert.deepEqual(first,snapshot(12.54));
    assert.equal(geometry,mesh.geometry);
    assert.equal(material,mesh.material);
    for(const {vertices} of people) for(const v of vertices){
      assert.ok(v.position.every(Number.isFinite));
      assert.ok(Math.abs(Math.hypot(...v.normal)-1)<.02,round(v));
    }
  });

  test(name+' umbrellas clear each other through five minutes of turns while planted feet stay still on straights and corners',t=>{
    const {trail,gait,feet}=mesh.material.uniforms, sides=everyone(({cover,crown})=>{
      const span=Math.max(...cover.map(v=>Math.hypot(v.position[0]-crown.position[0],v.position[2]-crown.position[2])));
      return span+.01;
    });
    let narrowest=Infinity,slip=0,contacts=0,cornered=0,loose=0,previous;
    for(let i=0;i<=36000;i++){
      crowd.pose(i/120);
      const pose=everyone(({crown},j)=>{
        const {x,y,z:dx,w:dz}=trail.value[j], {x:phase,y:size}=gait.value[j], [cx,,cz]=crowd.world(crown);
        const steps=[0,1].map(side=>{
          const foot=feet.value[2*j+side], f=(phase+side*.5)%1;
          return {f,x:x+size*(foot.x*dz+foot.y*dx),z:y+size*(foot.y*dz-foot.x*dx),lift:foot.z};
        });
        return {x,y,dx,dz,size,cx,cz,steps};
      });
      for(const [j,p] of pose.entries()){
        if(city) assert.ok(p.cz<5.22 || p.cz>18.65);
        for(let k=0;k<j;k++) narrowest=Math.min(narrowest,Math.hypot(p.cx-pose[k].cx,p.cz-pose[k].cz)-sides[j]*p.size-sides[k]*pose[k].size);
        if(!p.steps.some(({f,lift})=>f<.6 && lift===0)) loose++;
        if(!previous) continue;
        const q=previous[j], turning=p.dx!==q.dx || p.dz!==q.dz;
        assert.ok(Math.hypot(p.x-q.x,p.y-q.y)<.038);
        assert.ok(p.dx*q.dx+p.dz*q.dz>.9996);
        for(const side of [0,1]){
          const now=p.steps[side], then=q.steps[side];
          if(now.f>=.6 || now.f<=then.f) continue;
          contacts++;
          if(turning) cornered++;
          slip=Math.max(slip,Math.hypot(now.x-then.x,now.z-then.z));
        }
      }
      previous=pose;
    }
    t.diagnostic(round({narrowest,slip,contacts,cornered,loose}));
    assert.ok(contacts>70000);
    assert.ok(cornered>(city?1500:10000));
    assert.ok(slip<1e-9);
    assert.equal(loose,0);
    assert.ok(narrowest>.11);
  });

  test(name+' soles rest on the paving and the supporting foot holds its place around every corner',t=>{
    const rate=60, worst={slide:0,sunk:0,floating:0}, corners=everyone(()=>0);
    const length=Math.max(...lanes[city?1:0].map(lap));
    let previous;
    for(let i=0;i<rate*length;i++){
      crowd.pose(i/rate);
      const now=everyone(({soles},j)=>{
        const {path,size}=crowd.route(j);
        return {path,size,feet:soles.map(sole=>sole.map(crowd.world))};
      });
      for(const [j,{path,size,feet}] of now.entries()){
        const heights=feet.map(sole=>Math.min(...sole.map(p=>p[1]))/size);
        worst.sunk=Math.min(worst.sunk,...heights);
        worst.floating=Math.max(worst.floating,Math.min(...heights));
        if(!previous) continue;
        if(path[2]!==previous[j].path[2]) corners[j]++;
        const held=feet.map((sole,side)=>Math.min(...sole.map((p,k)=>{
          const before=previous[j].feet[side][k];
          return Math.max(p[1],before[1])>.016*size ? Infinity : Math.hypot(p[0]-before[0],p[2]-before[2])/size;
        })));
        worst.slide=Math.max(worst.slide,Math.min(...held)*rate);
      }
      previous=now;
    }
    t.diagnostic(round({...worst,corners}));
    assert.ok(corners.every(count=>count>rate),'Not everyone turned a corner');
    assert.ok(worst.sunk>-.002,round(worst));
    assert.ok(worst.floating<.01,round(worst));
    assert.ok(worst.slide<.03,round(worst));
  });

  test(name+' hands close on the umbrella shaft while shaft and canopy clear the head through the walk',t=>{
    const worst=everyone(()=>({loose:0,open:0,shaft:Infinity,canopy:Infinity}));
    for(let i=0;i<150;i++){
      crowd.pose(i*.37);
      for(const [j,{shaft,thickness,hand,head,cover,crown}] of people.entries()){
        const [foot,tip]=shaft.map(end=>mean(end.map(crowd.body))), seat=axial(foot,tip), found=worst[j];
        const palm=hand.map(v=>seat(crowd.body(v)));
        found.loose=Math.max(found.loose,Math.min(...palm.map(p=>p.off))-thickness);
        const side=palm[0].axis[1]>.5 ? [1,0,0] : [0,1,0], n=palm[0].axis;
        const u=[side[1]*n[2]-side[2]*n[1],side[2]*n[0]-side[0]*n[2],side[0]*n[1]-side[1]*n[0]], w=[n[1]*u[2]-n[2]*u[1],n[2]*u[0]-n[0]*u[2],n[0]*u[1]-n[1]*u[0]];
        const angles=palm.map(({across})=>Math.atan2(across[0]*w[0]+across[1]*w[1]+across[2]*w[2],across[0]*u[0]+across[1]*u[1]+across[2]*u[2])).sort((a,b)=>a-b);
        found.open=Math.max(found.open,...angles.map((a,k)=>k ? a-angles[k-1] : a-angles.at(-1)+2*Math.PI));
        const skull=head.map(crowd.body);
        found.shaft=Math.min(found.shaft,...skull.map(p=>seat(p).off-thickness));
        const top=seat(crowd.body(crown)).along, brim=cover.map(v=>seat(crowd.body(v)));
        const roof=skull.map(p=>{
          const {along,off}=seat(p);
          const over=brim.filter(b=>Math.abs(b.off-off)<.12).map(b=>b.along);
          return Math.min(top,...over)-along;
        });
        found.canopy=Math.min(found.canopy,...roof);
      }
    }
    t.diagnostic(round(worst));
    for(const {loose,open,shaft,canopy} of worst){
      assert.ok(loose<.004,round(worst));
      assert.ok(open<Math.PI,round(worst));
      assert.ok(shaft>.012,round(worst));
      assert.ok(canopy>.012,round(worst));
    }
  });

  test(name+' cloth covers the legs from the hem up through whole steps on straights and corners',t=>{
    const worst=everyone(()=>({bare:0,checked:0}));
    for(let i=0;i<24;i++){
      crowd.pose(i*1.913);
      for(const [j,{limbs,cloth}] of people.entries()){
        const placed=new Map();
        const at=v=>{ if(!placed.has(v)) placed.set(v,crowd.body(v)); return placed.get(v); };
        const drape=cloth.map(face=>face.map(at)), cover=draped(drape), hem=Array(24).fill(Infinity);
        const sector=(x,z)=>Math.floor((Math.atan2(x,z)/(2*Math.PI)+1)*24)%24;
        for(const face of drape) if(face.some(p=>p[1]<.8)) for(const [x,y,z] of spread(face)) hem[sector(x,z)]=Math.min(hem[sector(x,z)],y);
        for(const face of limbs) for(const p of spread(face.map(at))){
          const k=sector(p[0],p[2]);
          if(p[1]<Math.max(hem[k],hem[(k+1)%24],hem[(k+23)%24])+.02 || p[1]>.86) continue;
          worst[j].checked++;
          worst[j].bare=Math.max(worst[j].bare,-cover(p));
        }
      }
    }
    t.diagnostic(round(worst));
    for(const {bare,checked} of worst) {
      assert.ok(checked>5000,round(worst));
      assert.ok(bare<.003,round(worst));
    }
  });
}

const kyoto=walkers(false), skyline=walkers(true);
const pairs=people=>people.flatMap((a,i)=>people.slice(0,i).map(b=>[a,b]));
const tint=list=>list.reduce((sum,[weight,c])=>sum.map((x,k)=>x+weight*Math.sqrt(c[k])),[0,0,0]).map(x=>x/list.reduce((sum,[weight])=>sum+weight,0));
const area=([a,b,c])=>{
  const u=b.position.map((x,k)=>x-a.position[k]), v=c.position.map((x,k)=>x-a.position[k]);
  return .5*Math.hypot(u[1]*v[2]-u[2]*v[1],u[2]*v[0]-u[0]*v[2],u[0]*v[1]-u[1]*v[0]);
};

test('Kyoto shows different people: no shared silhouette, build, dress or umbrella',t=>{
  const looks=kyoto.people.map(({figure,cloth,cover,vertices,crown})=>{
    const torso=vertices.filter(v=>v.region===parts.wrap && v.position[1]>1.1 && v.position[1]<1.3), top=vertices.filter(v=>v.region===parts.head);
    return {
      front:silhouette(figure,[0,1]),side:silhouette(figure,[2,1]),
      dress:tint(cloth.map(face=>[area(face),face[0].dye])),paper:tint(cover.map(v=>[1,v.dye])),design:cover[0].weave,
      weaves:new Set(cloth.map(([v])=>v.weave)),shoulders:Math.max(...torso.map(v=>Math.abs(v.position[0]))),
      tall:Math.max(...top.map(v=>v.position[1])),crown:crown.position[1],
    };
  });
  const seen=pairs(looks).map(([a,b])=>({front:alike(a.front,b.front),side:alike(a.side,b.side),dress:apart(a.dress,b.dress),paper:apart(a.paper,b.paper)}));
  t.diagnostic(round({seen,looks:looks.map(({dress,paper,design,shoulders,tall,weaves})=>({dress,paper,design,shoulders,tall,weaves:[...weaves]}))}));
  for(const {front,side,dress,paper} of seen){
    assert.ok(front<.93 && side<.86,round(seen));
    assert.ok(dress>.08 && paper>.12,round(seen));
  }
  assert.equal(new Set(looks.map(({design})=>design)).size,looks.length);
  const builds=looks.map(({shoulders})=>shoulders).sort();
  assert.ok(builds.at(-1)/builds[0]>1.12,round(builds));
  assert.ok(looks.every(({weaves})=>weaves.size>1));
});

test('Skyline commuters wear different coats and umbrellas and never repeat a neighbour',t=>{
  const looks=skyline.people.map(({cloth,cover,faces})=>({dress:tint(cloth.map(face=>[area(face),face[0].dye])),paper:tint(cover.map(v=>[1,v.dye])),skin:faces.length}));
  const seen=pairs(looks).map(([a,b])=>({dress:apart(a.dress,b.dress),paper:apart(a.paper,b.paper)}));
  t.diagnostic(round(seen));
  assert.ok(seen.every(({dress,paper})=>dress+paper>.2),round(seen));
});

test('paper umbrellas have a skin above and below, a closed rim and ribs that reach it',t=>{
  const found=kyoto.people.map(({faces,vertices,crown})=>{
    const paper=faces.filter(face=>face.every(v=>v.kind===kinds.paper));
    const up=paper.filter(face=>face.every(v=>v.uv[1]<=1 && v.normal[1]>.3)), under=paper.filter(face=>face.every(v=>v.uv[1]>=2 && v.normal[1]<-.3));
    const upper=new Map(up.flat().map(v=>[v.uv.join(),v])), gaps=[];
    for(const v of new Set(under.flat())){
      const partner=upper.get([v.uv[0],v.uv[1]-2].join());
      if(partner) gaps.push(partner.position[1]-v.position[1]);
    }
    const edges=new Map();
    for(const face of paper) for(let k=0;k<3;k++) {
      const ends=[face[k],face[(k+1)%3]].map(v=>v.position.map(x=>Math.round(x*1e4)).join()).sort().join('|');
      edges.set(ends,(edges.get(ends) ?? 0)+1);
    }
    const reach=v=>Math.hypot(v.position[0]-crown.position[0],v.position[2]-crown.position[2]);
    const radius=Math.max(...paper.flat().map(reach));
    const open=[...edges].filter(([key,count])=>count===1 && key.split('|').every(p=>{ const [x,,z]=p.split(',').map(c=>c/1e4); return Math.hypot(x-crown.position[0],z-crown.position[2])>.8*radius; })).length;
    const struts=vertices.filter(v=>v.kind===kinds.lacquer && v.region===parts.carry && reach(v)>.4*radius).length;
    return {up:up.length,under:under.length,thin:Math.min(...gaps),open,struts,radius};
  });
  t.diagnostic(round(found));
  for(const {up,under,thin,open,struts} of found){
    assert.ok(up>150 && under>60,round(found));
    assert.ok(thin>.008,round(found));
    assert.equal(open,0);
    assert.ok(struts>=32,round(found));
  }
});

for(const [name,crowd] of [['Kyoto',kyoto],['Skyline',skyline]]) test(name+' shoulders turn against the leading leg while the hips turn with it',t=>{
  const feet=crowd.mesh.material.uniforms.feet.value;
  const found=crowd.people.map(({vertices},j)=>{
    const beside=(low,high)=>[1,-1].map(side=>vertices.filter(v=>v.region===parts.wrap && v.position[1]>low && v.position[1]<high && v.position[0]*side>.09));
    const levels=[beside(1.15,1.33),beside(.75,1)], turn=[0,0];
    for(let i=0;i<120;i++){
      crowd.pose(20+i*.04);
      const lead=Math.sign(feet[2*j].y-feet[2*j+1].y);
      for(const [k,sides] of levels.entries()){ const [a,b]=sides.map(list=>mean(list.map(crowd.body))[2]); turn[k]+=lead*(a-b)/120; }
    }
    return {shoulders:turn[0],hips:turn[1]};
  });
  t.diagnostic(round(found));
  for(const {shoulders,hips} of found) assert.ok(shoulders<-.004 && hips>.004,round(found));
});

test('Kyoto kimono walk in small steps with cloth that trails the arm and heads that look around',t=>{
  const found=kyoto.people.map((person,j)=>{
    const [,,r,length,size,speed,,stride]=lanes[0][j], tall=Math.max(...person.head.map(v=>v.position[1]));
    const sleeve=person.vertices.filter(v=>v.region===parts.swing && v.kind===kinds.cloth), loosest=Math.max(...sleeve.filter(v=>v.follow<1).map(v=>v.slack));
    const tail=sleeve.filter(v=>v.slack>.9*loosest), hand=person.vertices.filter(v=>v.region===parts.swing && v.kind===kinds.skin && v.follow===1);
    const strides=[];
    for(let i=0,before=0,started=0;started<6;i++){
      kyoto.pose(20+i*.02);
      const {phase}=kyoto.route(j);
      if(phase<before) started++;
      before=phase;
      if(started) strides.push([2*Math.PI*phase,...[hand,tail].map(list=>mean(list.map(kyoto.body))[2])]);
    }
    const [,...rest]=mean(strides), [arm,cloth]=rest.map((level,k)=>Math.atan2(...[Math.sin,Math.cos].map(wave=>strides.reduce((sum,row)=>sum+(row[k+1]-level)*wave(row[0]),0))));
    const lag=((cloth-arm)/(2*Math.PI)+1.5)%1-.5;
    const face=person.vertices.filter(v=>v.kind===kinds.face), front=face.reduce((a,b)=>b.position[2]>a.position[2] ? b : a), back=person.head.reduce((a,b)=>b.position[2]<a.position[2] ? b : a);
    const yaw=(a,b)=>Math.atan2(a[0]-b[0],a[2]-b[2]), straight=yaw(front.position,back.position), looks=[];
    for(let i=0;i<240;i++){
      kyoto.pose(i*.5);
      looks.push(yaw(...[front,back].map(kyoto.body))-straight);
    }
    return {step:stride/2/tall,lag,left:Math.max(...looks),right:Math.min(...looks),ahead:looks.filter(x=>Math.abs(x)<.3).length/looks.length};
  });
  t.diagnostic(round(found));
  for(const {step,lag,left,right,ahead} of found){
    assert.ok(step>.2 && step<.32,round(found));
    assert.ok(lag>.04 && lag<.35,round(found));
    assert.ok(left-right>.3,round(found));
    assert.ok(ahead>.4,round(found));
  }
});
