import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { defaults } from '../hologram/projection.js';
import { granary } from '../hologram/worlds/granary.js';

const styles = ['sculpted', 'mechanical', 'holographic', 'cinematic', 'plain'];
const clearanceFloor = .05;
const flush = 1e-4;

function corners(position, first) {
  const unique = [];
  for (let i = first; i < first+24; i++) {
    const p = [position.getX(i), position.getY(i), position.getZ(i)];
    if (!unique.some(q => Math.hypot(q[0]-p[0], q[1]-p[1], q[2]-p[2]) < 1e-5)) unique.push(p);
  }
  return unique;
}

function solid(points) {
  assert.equal(points.length, 8);
  const center = [0, 1, 2].map(k => points.reduce((sum, p) => sum+p[k], 0)/8);
  const offsets = points.slice(1).map(p => p.map((v, k) => v-points[0][k]))
    .sort((a, b) => Math.hypot(...a)-Math.hypot(...b));
  const square = (a, b) => Math.abs(a[0]*b[0]+a[1]*b[1]+a[2]*b[2]) < 1e-3*Math.hypot(...a)*Math.hypot(...b);
  const edges = offsets.reduce((found, e) => found.length < 3 && found.every(f => square(f, e)) ? [...found, e] : found, []);
  assert.equal(edges.length, 3);
  const axes = edges.map(e => {
    const length = Math.hypot(...e);
    return { unit: e.map(v => v/length), half: length/2 };
  });
  const ys = points.map(p => p[1]);
  const footprint = hull(points.map(p => [p[0], p[2]]));
  return { center, axes, footprint, low: Math.min(...ys), high: Math.max(...ys) };
}

function hull(points) {
  const sorted = [...points].sort((a, b) => a[0]-b[0] || a[1]-b[1]);
  const cross = (o, a, b) => (a[0]-o[0])*(b[1]-o[1])-(a[1]-o[1])*(b[0]-o[0]);
  const chain = list => {
    const out = [];
    for (const p of list) {
      while (out.length >= 2 && cross(out[out.length-2], out[out.length-1], p) <= 1e-12) out.pop();
      out.push(p);
    }
    out.pop();
    return out;
  };
  return [...chain(sorted), ...chain([...sorted].reverse())];
}

function separation(a, b) {
  let gap = -Infinity;
  for (const poly of [a, b]) {
    for (let i = 0; i < poly.length; i++) {
      const p = poly[i], q = poly[(i+1)%poly.length];
      const length = Math.hypot(q[0]-p[0], q[1]-p[1]);
      if (length < 1e-9) continue;
      const n = [(q[1]-p[1])/length, -(q[0]-p[0])/length];
      const span = poly => poly.map(v => v[0]*n[0]+v[1]*n[1]);
      const sa = span(a), sb = span(b);
      gap = Math.max(gap, Math.min(...sb)-Math.max(...sa), Math.min(...sa)-Math.max(...sb));
    }
  }
  if (gap <= 0) return gap;
  let best = Infinity;
  for (const [poly, other] of [[a, b], [b, a]]) {
    for (const v of poly) {
      for (let i = 0; i < other.length; i++) {
        const p = other[i], q = other[(i+1)%other.length];
        const d = [q[0]-p[0], q[1]-p[1]], l2 = d[0]*d[0]+d[1]*d[1];
        const t = l2 ? Math.max(0, Math.min(1, ((v[0]-p[0])*d[0]+(v[1]-p[1])*d[1])/l2)) : 0;
        best = Math.min(best, Math.hypot(v[0]-p[0]-t*d[0], v[1]-p[1]-t*d[1]));
      }
    }
  }
  return best;
}

function clearance(part, tri) {
  const vertical = Math.max(tri.low-part.high, part.low-tri.high);
  return Math.max(vertical, separation(part.footprint, tri.footprint));
}

function binGeometry(style) {
  const root=new THREE.Group();
  const item={id:'oats',label:'Oats',state:'measured',value:56};
  granary({
    root,style,exhibit:{items:[item],max:100,unit:'%'},
    phase:{time:{value:0}},color:()=>0xffe0ab,label:()=>new THREE.Group(),
    pick(){},prepareView(){},animate(){},
  },[0],{value:null});
  return root.getObjectByName('Galvanized bin').geometry;
}

function binLadder(geometry) {
  const {position,surface}=geometry.attributes;
  const box=new THREE.BoxGeometry(),pattern=box.index.array,span=box.attributes.position.count;
  const indices=geometry.index.array,boxes=[];
  for(let i=0;i<indices.length;i+=3) {
    const first=indices[i];
    if(!pattern.every((v,j)=>indices[i+j]===first+v))continue;
    const points=corners(position,first);
    const y=points.map(p=>p[1]);
    boxes.push({first,points,surface:surface.getX(first),height:Math.max(...y)-Math.min(...y)});
    i+=pattern.length-3;
  }
  box.dispose();
  const uprights=boxes.filter(b=>b.surface===4&&b.height>20);
  assert.equal(uprights.length,2);
  const tips=uprights.flatMap(b=>b.points);
  const x=tips.reduce((sum,p)=>sum+p[0],0),z=tips.reduce((sum,p)=>sum+p[2],0);
  const top=Math.max(...tips.map(p=>p[1]));
  const links=boxes.filter(b=>{
    if(b.surface!==2||b.points.some(p=>p[1]>=top))return false;
    const lateral=b.points.map(p=>z*p[0]-x*p[2]);
    return Math.min(...lateral)<0&&Math.max(...lateral)>0&&b.points.every(p=>p[0]*x+p[2]*z>0);
  });
  const solids=[...uprights,...links];
  const vertices=new Set(solids.flatMap(({first})=>Array.from({length:span},(_,offset)=>first+offset)));
  return {top,parts:solids.map(({points})=>solid(points)),vertices};
}

function build(style) {
  const geometry=binGeometry(style);
  const { position, surface } = geometry.attributes;
  const {parts,vertices}=binLadder(geometry);
  const inLadder=i=>vertices.has(i);
  const triangles = [];
  const index = geometry.index.array;
  for (let i = 0; i < index.length; i += 3) {
    const ids = [index[i], index[i+1], index[i+2]];
    if (ids.some(inLadder)) {
      assert.ok(ids.every(inLadder));
      continue;
    }
    const points = ids.map(j => [position.getX(j), position.getY(j), position.getZ(j)]);
    const ys = points.map(p => p[1]);
    triangles.push({
      surface: surface.getX(ids[0]), footprint: hull(points.map(p => [p[0], p[2]])),
      low: Math.min(...ys), high: Math.max(...ys),
      radius: Math.max(...points.map(p => Math.hypot(p[0], p[2]))),
    });
  }
  geometry.dispose();
  const rails = parts.filter(p => p.high-p.low > 20);
  const rest = parts.filter(p => p.high-p.low <= 20);
  const breadth = p => p.axes.map(a => a.half*2).sort((a, b) => b-a)[1];
  const rungs = rest.filter(p => breadth(p) < .2);
  const standoffs = rest.filter(p => breadth(p) >= .2);
  return { parts, rails, rungs, standoffs, triangles };
}

const radialUnit = p => {
  const r = Math.hypot(p.center[0], p.center[2]);
  return [p.center[0]/r, p.center[2]/r];
};

const longAxis = p => p.axes.reduce((a, b) => Math.abs(b.unit[1]) < .5 && b.half > a.half ? b : a, { half: -1 });

const twist = p => {
  const axis = longAxis(p).unit, [rx, rz] = radialUnit(p);
  return Math.abs(axis[0]*rx+axis[2]*rz);
};

const overlap = (a, b) => Math.min(a.high, b.high) > Math.max(a.low, b.low) && separation(a.footprint, b.footprint) < 0;

for (const style of styles) {
  test(`granary ladder classifies into two rails, rungs and standoffs (${style})`, () => {
    const { parts, rails, rungs, standoffs } = build(style);
    assert.equal(rails.length, 2);
    assert.equal(rungs.length, 43);
    assert.equal(standoffs.length, 8);
    assert.equal(parts.length, 53);
  });

  test(`granary ladder hardware fits the bin tangent (${style})`, () => {
    const { rails, rungs, standoffs } = build(style);
    for (const p of rungs) assert.ok(Math.abs(longAxis(p).unit[1]) < 1e-6 && twist(p) < 1e-6, `rung twist ${twist(p)}`);
    for (const p of standoffs) assert.ok(twist(p) < 1e-6, `standoff twist ${twist(p)}`);
    for (const rail of rails) {
      const across = rail.axes.filter(a => Math.abs(a.unit[1]) < 1e-6).map(a => a.unit);
      const ladderMid = rungs.reduce((s, p) => [s[0]+p.center[0], s[1]+p.center[2]], [0, 0]);
      const m = Math.hypot(...ladderMid);
      const radial = [ladderMid[0]/m, ladderMid[1]/m];
      assert.ok(across.some(u => Math.abs(u[0]*radial[0]+u[2]*radial[1]) > 1-1e-9), 'rail faces the bin');
    }
  });

  test(`granary ladder rails are symmetric about the ladder plane (${style})`, () => {
    const { rails, rungs } = build(style);
    const mid = rungs.reduce((s, p) => [s[0]+p.center[0], s[1]+p.center[2]], [0, 0]);
    const m = Math.hypot(...mid), radial = [mid[0]/m, mid[1]/m], tangent = [radial[1], -radial[0]];
    const [a, b] = rails.map(r => ({
      reach: r.center[0]*radial[0]+r.center[2]*radial[1],
      lateral: r.center[0]*tangent[0]+r.center[2]*tangent[1],
      low: r.low, high: r.high,
    }));
    assert.ok(Math.abs(a.reach-b.reach) < 1e-5, `reach ${a.reach} ${b.reach}`);
    assert.ok(Math.abs(a.lateral+b.lateral) < 1e-5, `lateral ${a.lateral} ${b.lateral}`);
    assert.ok(Math.abs(a.low-b.low) < 1e-6 && Math.abs(a.high-b.high) < 1e-6);
    for (const p of rungs) {
      const lateral = p.center[0]*tangent[0]+p.center[2]*tangent[1];
      assert.ok(Math.abs(lateral) < 1e-5, `rung off center ${lateral}`);
    }
  });

  test(`granary ladder rungs and standoffs are attached and evenly spaced (${style})`, () => {
    const { rails, rungs, standoffs, triangles } = build(style);
    for (const p of [...rungs, ...standoffs]) {
      for (const rail of rails) assert.ok(overlap(p, rail), 'hardware detached from a rail');
      assert.ok(p.low > Math.min(...rails.map(r => r.low)) && p.high < Math.min(...rails.map(r => r.high)));
    }
    const even = list => {
      const ys = list.map(p => (p.low+p.high)/2).sort((a, b) => a-b);
      const steps = ys.slice(1).map((y, i) => y-ys[i]);
      return Math.max(...steps)-Math.min(...steps);
    };
    assert.ok(even(rungs) < 1e-5, `rung spacing spread ${even(rungs)}`);
    assert.ok(even(standoffs) < 1e-5, `standoff spacing spread ${even(standoffs)}`);
    const wall = triangles.filter(t => t.surface === 0);
    const wallRadius = Math.max(...wall.map(t => t.radius));
    for (const p of standoffs) {
      assert.ok(wall.some(t => clearance(p, t) < 0), 'standoff does not reach the wall');
      const inner = separation(p.footprint, [[0, 0]]);
      assert.ok(inner < wallRadius*Math.cos(Math.PI/24) && inner > wallRadius-.15, `standoff weld depth ${wallRadius-inner}`);
    }
    for (const rail of rails) assert.ok(Math.abs(rail.low) < flush, `rail foot at ${rail.low}`);
  });

  test(`granary ladder keeps signed clearance from every bin, eave, roof and band (${style})`, () => {
    const { rails, rungs, standoffs, triangles } = build(style);
    let worst = Infinity;
    for (const p of [...rails, ...rungs]) {
      for (const t of triangles) worst = Math.min(worst, clearance(p, t));
    }
    assert.ok(worst >= clearanceFloor, `rail or rung clearance ${worst}`);
    let hardware = Infinity;
    for (const p of standoffs) {
      for (const t of triangles) if (t.surface !== 0) hardware = Math.min(hardware, clearance(p, t));
    }
    assert.ok(hardware >= clearanceFloor, `standoff clearance ${hardware}`);
  });
}

test('the folded Prairie signs and their catwalk posts stay clear of the ladder tops at seated distances',t=>{
  const items=[43,78,56,91,22].map((value,i)=>({
    id:'farm-'+i,label:'Account '+i,provider:'Provider',owner:'Account '+i,series:'Weekly',value,state:'measured',
  }));
  const {scene,stage,display}=foldedWorld(t,{id:'quota',kind:'columns',max:100,unit:'%',items},2);
  const signs=scene.getObjectsByProperty('name','Enamel nameplate');
  const bins=scene.getObjectsByProperty('name','Galvanized bin');
  assert.equal(signs.length,5);
  assert.equal(bins.length,5);
  const {top:ladderTop}=binLadder(bins[0].geometry);
  assert.ok(ladderTop>24);
  const vertex=new THREE.Vector3(),relative=new THREE.Matrix4();
  let least=Infinity,checks=0,picks=0;
  for(const [y,z] of [[330,440],[400,450],[420,560]]) for(const angle of [125,132.292,133]) {
    const seat={x:0,y,z};
    const config={...defaults,seat,mode:'duo',auto:true,tabletop:true,angle,bendRadius:3.1/((180-angle)*Math.PI/360)};
    for(const yaw of [-28,0,28]) for(const x of [-90,0,90]){
      for(let f=0;f<=28;f++){
        stage.frame(config,{x,y,z},1,7.61+f*.10,true,f?100:500,{angle:yaw*Math.PI/180,inspect:f>0&&f<=15});
        scene.updateMatrixWorld(true);
        for(const [i,sign] of signs.entries()){
          const body=bins[i],mast=body.material.uniforms.mast.value;
          assert.ok(mast.y>ladderTop);
          relative.copy(body.matrixWorld).invert().multiply(sign.matrixWorld);
          const points=sign.geometry.attributes.position;
          for(let j=0;j<points.count;j++){
            vertex.fromBufferAttribute(points,j).applyMatrix4(relative);
            const gap=vertex.y-ladderTop;
            if(gap<least) least=gap;
            if(!(gap>.05)) assert.fail('folded sign gap '+gap+' at '+[angle,x,y,z,yaw,f,i].join('/'));
          }
          checks++;
          if(f===28){
            const q=display(sign.getWorldPosition(vertex));
            picks++;
            assert.equal(stage.point(...q)?.item,items[i],[angle,x,y,z,yaw,i].join('/'));
          }
        }
      }
    }
  }
  t.diagnostic(JSON.stringify({least,checks,picks}));
});