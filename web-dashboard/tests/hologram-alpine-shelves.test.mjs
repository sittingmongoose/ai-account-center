import assert from 'node:assert/strict';
import test from 'node:test';
import { DoubleSide, Group, Mesh, MeshBasicMaterial, Raycaster, Vector3 } from 'three';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { exhibit } from './browser/optics/samples.js';
import { bakeScenery } from '../../scripts/hologram/metal/scenery.mjs';
import { installScenery } from '../../ios-app/Renderer/scenery.js';
import { scenerySource } from '../hologram/worlds/scenery.js';
import { flightPeriod } from '../hologram/worlds/alpine-air.js';
import { bootTrail, benchStage, benchSpan, nearby, cableHold, snowBench, plinthFloor } from '../hologram/worlds/snow-shelves.js';
import { snowfall } from '../hologram/worlds/snowfall.js';
import { snowfield, valleyRandom } from '../hologram/worlds/snow-valley.js';
import { stationX, stationZ, spanX, spanZ, cableLength, cableHeight, boughClearance } from '../hologram/worlds/lift-clock.js';

const seat=new Vector3(17.143,228.392,138.96);
const opening=130.851;
const beta=(180-opening)*Math.PI/360;
const start=8+3.1*(Math.tan(beta)/beta-1);
const rate=3, columns=68*rate, rows=52*rate;

function relief(mesh,eye) {
  const {position,layerData}=mesh.geometry.attributes;
  const {buildup}=mesh.material.uniforms;
  const p=new Vector3();
  const depths=new Float64Array(columns*rows);
  const screen=Array.from({length:position.count},(_,i)=>{
    p.fromBufferAttribute(position,i);
    p.y+=layerData.getX(i)*buildup.value;
    p.applyMatrix4(mesh.matrixWorld);
    const r=eye.y/(eye.y-p.y);
    const x=(eye.x+(p.x-eye.x)*r+34)*rate-.5;
    const z=(eye.z+(p.z-eye.z)*r-start)*rate-.5;
    return {x,z,r};
  });
  const indices=mesh.geometry.index.array;
  for(let j=0;j<indices.length;j+=3) {
    const a=screen[indices[j]], b=screen[indices[j+1]], c=screen[indices[j+2]];
    const x0=Math.max(0,Math.ceil(Math.min(a.x,b.x,c.x)));
    const x1=Math.min(columns-1,Math.floor(Math.max(a.x,b.x,c.x)));
    const z0=Math.max(0,Math.ceil(Math.min(a.z,b.z,c.z)));
    const z1=Math.min(rows-1,Math.floor(Math.max(a.z,b.z,c.z)));
    const dx=b.x-a.x, dz=b.z-a.z, ex=c.x-a.x, ez=c.z-a.z;
    const area=dx*ez-dz*ex;
    if(Math.abs(area)<1e-8) continue;
    for(let z=z0;z<=z1;z++) for(let x=x0;x<=x1;x++) {
      const u=((x-a.x)*ez-(z-a.z)*ex)/area;
      const v=((z-a.z)*dx-(x-a.x)*dz)/area;
      if(u<0 || v<0 || u+v>1) continue;
      const k=z*columns+x;
      depths[k]=Math.max(depths[k],a.r+u*(b.r-a.r)+v*(c.r-a.r));
    }
  }
  const local=mesh.matrixWorld.clone().invert();
  const blocks=new Array(9).fill(0), samples=new Array(9).fill(0), active=[0,0,0,0,0];
  for(let i=0;i<depths.length;i++) {
    const row=Math.floor(i/columns), col=i%columns;
    const cell=3*Math.floor(3*row/rows)+Math.floor(3*col/columns);
    const gain=depths[i];
    if(!gain) continue;
    const height=eye.y*(1-1/gain);
    p.set((col+.5)/rate-34,0,(row+.5)/rate+start).lerp(eye,height/eye.y).applyMatrix4(local);
    if(Math.abs(p.x)>58 || p.z>58 || p.z<=-16 || (p.z<10 && Math.abs(p.x)<38)) continue;
    samples[cell]++;
    active[0]++;
    if(height>2) active[1]++;
    if(height>5) {
      blocks[cell]++;
      active[2]++;
    }
    if(height>7) active[3]++;
    if(height>10) active[4]++;
  }
  return {
    coverage:blocks.map((n,k)=>+(100*n/Math.max(1,samples[k])).toFixed(1)),
    cells:blocks.map(n=>+(900*n/depths.length).toFixed(1)),
    support:active.slice(1).map(n=>+(100*n/active[0]).toFixed(1)),
    area:+(100*active[0]/depths.length).toFixed(1),
  };
}

test('The Alpine snow alone lifts the middle and front of the lower pane without counting distant peaks',t=>{
  const {frame,scene}=foldedWorld(t,exhibit('ribbon'));
  const mesh=scene.getObjectByName('Snowfields');
  for(const angle of [0,28]) {
    for(const seconds of [0,9,32]) {
      frame(seat,angle,opening,0,seat,seconds);
      const result=relief(mesh,seat);
      assert.ok(result.area>55);
      assert.ok(result.support.every((percent,k)=>percent>[70,45,23,1][k]));
      assert.ok(result.cells.slice(3,6).every(percent=>percent>25));
      assert.ok(result.coverage.slice(6).every(percent=>percent>78));
      t.diagnostic([angle,seconds,'over 5 mm per cell',result.cells,'support per cell',result.coverage,'active area',result.area,
        'support over 2/5/7/10 mm',result.support].join(' '));
    }
    const pose=mesh.matrixWorld.clone();
    for(const offset of [-8,8]) {
      const eye=seat.clone();
      eye.x+=offset;
      frame(eye,angle,opening,0,seat,9);
      assert.ok(mesh.matrixWorld.equals(pose));
      const result=relief(mesh,eye);
      assert.ok(result.coverage.slice(3).every(percent=>percent>25));
    }
  }
});

function valley() {
  const root=new Group(), phase={enabled:true};
  let advance,view,reveal;
  snowfall({root,phase,textures:{},tick:f=>advance=f,prepareView:f=>view=f,animate:f=>reveal=f});
  const get=name=>root.getObjectByName(name);
  return {get,advance,phase,view,reveal};
}

function groundSurface() {
  let vertices=0;
  return snowfield({vertex:()=>vertices++,triangle(){}});
}

const near=(a,b)=>assert.ok(Math.abs(a-b)<.00002,a+' vs '+b);

test('The banked rescue flight throws powder from the snow and lets it settle on both early and loaded slopes',t=>{
  const {get,advance,phase,view,reveal}=valley();
  const ground=groundSurface(), wake=get('Rotor powder');
  const {position,burst,bed,arc}=wake.geometry.attributes;
  const {air,period}=wake.material.uniforms;
  assert.equal(air,get('Snowfields').material.uniforms.air);
  assert.equal(period.value,flightPeriod);
  assert.ok(wake.isPoints && wake.material.depthTest && !wake.material.depthWrite);
  assert.ok(position.count>900 && position.count<2100);
  const versions=Object.values(wake.geometry.attributes).map(a=>a.version);
  let drifting=0, quiet=0, low=0;
  for(let i=0;i<position.count;i++) {
    const time=burst.getX(i), lag=burst.getY(i), duration=burst.getZ(i);
    advance(time);
    const [body,,axis]=air.value;
    const drop=body.y-ground(body.x,body.z);
    const x=position.getX(i),y=position.getY(i),z=position.getZ(i);
    const rx=x-body.x+drop*axis.x/axis.y,rz=z-body.z+drop*axis.z/axis.y;
    const radius=Math.hypot(rx,rz);
    near(arc.getZ(i),body.y-y);
    assert.ok(radius>1.94 && radius<6.88);
    const dx=bed.getX(i)-x,dz=bed.getZ(i)-z;
    assert.ok(dx*rx+dz*rz>0);
    assert.ok(lag>.08 && lag<.72 && duration>.5 && duration<1.83);
    if(time>6 && time<10) low++;
    if(time>22 && time<34) quiet++;
    if(time+lag+duration>flightPeriod) drifting++;
    for(let step=0;step<=24;step++) {
      const u=step/24, v=1-u;
      const px=x+u*dx,pz=z+u*dz;
      const py=y*v+bed.getY(i)*u+4*v*u*arc.getY(i);
      const rise=arc.getX(i)*v+bed.getW(i)*u;
      const clearance=py-ground(px,pz), layer=ground(px,pz,true);
      assert.ok(Math.max(Math.abs(px-17.1)-4.73,Math.abs(pz-20.32)-4.1)>.25);
      assert.ok(Math.max(Math.abs(px-10.69)-1.3,Math.abs(pz-29.7)-1.44)>.22);
      assert.ok(clearance>=-.00002 && clearance+rise-layer>=-.00002);
      if(!step || step===24) {
        near(clearance,0);
        near(rise,layer);
      }
    }
  }
  assert.ok(low>125 && drifting>20 && quiet===0);
  view(seat);
  advance(8);
  const first=air.value.map(v=>v.clone());
  advance(26);
  assert.equal(wake.visible,false);
  phase.enabled=false;
  advance(0);
  assert.equal(wake.visible,false);
  phase.enabled=true;
  reveal(0);
  assert.equal(wake.parent.visible,false);
  reveal(1);
  advance(8+flightPeriod);
  assert.equal(wake.visible,true);
  first.forEach((v,i)=>near(v.clone().sub(air.value[i]).length(),0));
  advance(8);
  assert.deepEqual(air.value,first);
  assert.deepEqual(Object.values(wake.geometry.attributes).map(a=>a.version),versions);
  t.diagnostic(position.count+' baked launches, '+low+' in the lowest four seconds, '+drifting+' settle after the cycle wraps');
});

test('Snow, ice ledges, chalet steps and the boot trail clear the moving cabin and station pier',t=>{
  const ground=groundSurface();
  let clearance=Infinity;
  for(let j=0;j<=512;j++) {
    const u=j/512;
    for(let i=-8;i<=8;i++) for(let k=-6;k<=6;k++) {
      const a=1.86*i/8,b=1.38*k/6;
      const x=stationX-spanX*u+(-a*spanX+b*spanZ)/cableLength;
      const z=stationZ+spanZ*u+(a*spanZ+b*spanX)/cableLength;
      clearance=Math.min(clearance,cableHeight(u)-4.14-ground(x,z)-ground(x,z,true));
    }
  }
  assert.ok(clearance>.3);
  t.diagnostic('Minimum loaded snow clearance under the tram '+clearance.toFixed(3));
  for(const ice of ground.ice) {
    const {x,z,u,v,width,reach}=ice;
    for(const tree of ground.trees) {
      const dx=tree.x-x,dz=tree.z-z;
      assert.ok(Math.max(Math.abs(dx*u+dz*v)-width*.5,Math.abs(dz*u-dx*v)-reach*1.1)>.14*tree.h);
    }
    const along=((stationX-x)*spanX+(z-stationZ)*spanZ)/cableLength;
    if(along< -8 || along>cableLength+8) continue;
    const across=((x-stationX)*spanZ+(z-stationZ)*spanX)/cableLength;
    const side=Math.abs(u*spanZ+v*spanX)/cableLength;
    const outward=Math.abs(u*spanX-v*spanZ)/cableLength;
    assert.ok(Math.abs(across)>.5*width*side+1.28*reach*outward+1.38);
  }
  const {get}=valley();
  const terrace=get('Chalet terrace').geometry;
  const {position,finish}=terrace.attributes;
  const stone=[];
  for(let i=0;i<position.count;i++) {
    if(finish.getX(i)!==7 || position.getY(i)>0) continue;
    const x=position.getX(i), y=position.getY(i), z=position.getZ(i);
    assert.ok(y<ground(x,z)-.1);
    stone.push([x,z]);
  }
  assert.ok(stone.length>100);
  const {position:base,finish:paint}=get('Chalet').geometry.attributes;
  for(let i=0;i<base.count;i++) {
    if(paint.getX(i)===9 || base.getY(i)>.265) continue;
    const x=base.getX(i), z=base.getZ(i);
    if(base.getY(i)-ground(x,z)>.026) {
      assert.ok(stone.some(([sx,sz])=>Math.abs(sx-x)<.25 && Math.abs(sz-z)<.47));
    }
  }
  let tread=Infinity;
  for(let j=0;j<3;j++) for(let i=0;i<=12;i++) {
    const x=19.46+i*.13, z=23.14+.307*(j+1);
    tread=Math.min(tread,.59-.149*j-ground(x,z)-ground(x,z,true));
  }
  assert.ok(tread>.149/4,'Loaded snow buries more than three quarters of a chalet step riser: '+tread);
  t.diagnostic('Lowest loaded snow margin under a chalet step tread '+tread.toFixed(4));
  for(let i=0;i<=16;i++) for(let k=-12;k<=12;k++) {
    const along=1.83+1.63*i/16, across=k*1.53/12;
    const x=stationX+(along*spanX+across*spanZ)/cableLength;
    const z=stationZ+(-along*spanZ+across*spanX)/cableLength;
    assert.ok(bootTrail(x,z)>.42);
  }
});

test('Spruces under the cable keep their tops below the cabin, the stage keeps its grade and the cable road its carved bench',t=>{
  const nodes=[];
  const ground=snowfield({vertex:(x,y,z)=>nodes.push([x,z])-1,triangle(){}});
  let under=0, bough=Infinity;
  for(const {x,z,h} of ground.trees) {
    const limit=boughClearance(x,z,h);
    if(!Number.isFinite(limit)) continue;
    under++;
    bough=Math.min(bough,limit-(ground(x,z)-.09+h));
  }
  assert.ok(under>=8,'Too few spruces under the cable to test: '+under);
  assert.ok(bough>=0,'A spruce top reaches the cabin path: '+bough);
  let stage=0, road=0;
  for(const [x,z] of nodes) {
    if(z<=benchSpan.near || z>=benchSpan.far || Math.abs(x)>=benchSpan.x) continue;
    const grade=ground.timberline(x,z);
    if(benchStage(x,z)) {
      stage++;
      assert.equal(ground(x,z),grade,`Bench relief moved the stage at ${x} ${z}`);
    } else if(cableHold(x,z)===1) {
      road++;
      assert.ok(ground(x,z)<=Math.max(snowBench(x,z,grade),plinthFloor(x,z)),`Blurred snow rose over the cable road bench at ${x} ${z}`);
    }
  }
  assert.ok(stage>100 && road>150,`Too few stage or cable road nodes to test: ${stage} ${road}`);
  t.diagnostic(`Lowest bough margin ${bough.toFixed(4)} over ${under} spruces; ${stage} stage and ${road} cable road nodes`);
});

test('Grove benches find every grid line within reach, as a full scan does',()=>{
  const random=valleyRandom();
  for(let trial=0;trial<4000;trial++) {
    const axis=[];
    let at=-60+40*random();
    for(let i=1+Math.floor(40*random());i>0;i--) {
      axis.push(at);
      at+=.05+12*random()**3;
    }
    const pick=axis[Math.floor(random()*axis.length)];
    const reach=trial%7===0 ? 0 : 14*random();
    const center=trial%5===0 ? pick+(random()<.5 ? -reach : reach) : axis[0]-20+(at-axis[0]+40)*random();
    const [first,last]=nearby(axis,center,reach);
    const inside=axis.flatMap((value,i)=>value>=center-reach && value<=center+reach ? [i] : []);
    assert.ok(first>=0 && last<=axis.length && first<=last);
    for(const i of inside) assert.ok(i>=first && i<last,`Line ${i} of ${axis.length} within ${reach} of ${center} was skipped`);
    if(inside.length) assert.ok(first>=inside[0]-1 && last<=inside.at(-1)+2);
  }
});

test('The terrace, shadow imprint and airborne snow survive a portable scenery round trip',t=>{
  t.after(()=>scenerySource(undefined));
  const {result,bytes,directory}=bakeScenery(valley);
  const size=Object.entries(directory).reduce((n,[key,entry])=>key.startsWith('snow/') ? n+entry.size : n,0);
  assert.ok(size<4*1024*1024);
  assert.ok(directory['snow/terrace'] && directory['snow/wake']);
  installScenery(directory,(start,length)=>new Uint8Array(bytes.subarray(start,start+length)));
  const replay=valley();
  for(const name of ['Chalet terrace','Rotor powder']) {
    const a=result.get(name).geometry,b=replay.get(name).geometry;
    assert.deepEqual(a.index.array,b.index.array);
    assert.notEqual(a,b);
    for(const [key,channel] of Object.entries(a.attributes)) {
      assert.deepEqual(b.attributes[key].array,channel.array);
      assert.equal(b.attributes[key].normalized,channel.normalized);
    }
  }
  const shadow=world=>world.get('Snowfields').material.uniforms.shadowField.value.image;
  const {width,data}=shadow(replay);
  assert.deepEqual(data,shadow(result).data);
  const at=(x,z)=>4*(Math.floor((z+72)*3.2)*width+Math.floor((x+80)*3.2));
  assert.ok(data[at(20.6,20.8)]>160);
  assert.ok(data[at(16,24.5)+3]>207 && data[at(10.1,29.8)+3]<45);
  t.diagnostic('Snow geometry and seed buffers '+size+' bytes');
});

test('Loaded shelves leave a view of the tram, the chalet door and its east lantern from high and low seats',t=>{
  const {frame,scene}=foldedWorld(t,exhibit('ribbon'));
  const material=new MeshBasicMaterial({side:DoubleSide});
  const obstacles=['Snowfields','Spruce grove','Valley spruces'].map(name=>{
    const geometry=scene.getObjectByName(name).geometry.clone();
    const {position,layerData}=geometry.attributes;
    for(let j=0;j<position.count;j++) position.setY(j,position.getY(j)+layerData.getX(j));
    return new Mesh(geometry,material);
  });
  const ray=new Raycaster();
  for(const eye of [seat,new Vector3(0,150,294)]) for(const angle of [0,28]) {
    frame(eye,angle,opening,0,eye,32);
    const transform=scene.getObjectByName('Snowfields').matrixWorld;
    for(const mesh of obstacles) mesh.matrixWorld.copy(transform);
    function clear(x,y,z) {
      const point=new Vector3(x,y,z).applyMatrix4(transform);
      ray.set(eye,point.clone().sub(eye).normalize());
      ray.far=point.distanceTo(eye);
      assert.equal(ray.intersectObjects(obstacles,false).length,0,[angle,eye.y,x,y,z].join(' '));
    }
    clear(16,1.1,22.92);
    clear(21.08,1.77,23.14);
    for(let i=0;i<=24;i++) {
      const t=i/24;
      clear(stationX-spanX*t,cableHeight(t)-2.65,stationZ+spanZ*t);
    }
  }
  for(const mesh of obstacles) mesh.geometry.dispose();
  material.dispose();
});

for(const [bank,left,right,foot,direction] of [['approach',10,13,24,1],['rear',13,21,15,-1]]) {
  test('The '+bank+' snowbank rolls into the chalet clearing without a knife edge',t=>{
    const ground=groundSurface();
    for(const load of [0,1]) {
      let worst=0,relief=0;
      for(let x=left;x<=right;x+=.25) {
        const level=i=>ground(x,foot+i*direction)+load*ground(x,foot+i*direction,true);
        const angle=i=>Math.atan(level(i+1)-level(i));
        for(let i=0;i<4;i++) {
          worst=Math.max(worst,Math.abs(angle(i)-angle(i-1))*180/Math.PI);
          relief=Math.max(relief,level(i)-level(0));
        }
      }
      t.diagnostic(JSON.stringify({bank,load,worst,relief}));
      assert.ok(relief>.65,bank+' lost its snowbank');
      assert.ok(worst<50,bank+' snow changes slope by '+worst+' degrees in one cell');
    }
  });
}
