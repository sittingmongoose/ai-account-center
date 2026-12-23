import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { breakwater, tugFootprint } from '../hologram/worlds/breakwater.js';
import { metalwork } from '../hologram/worlds/cargo.js';
import { ribs } from '../hologram/worlds/port-current.js';
import { functionSource, program, work } from './glsl-float.mjs';

const f = Math.fround;

function harbor(t) {
  const root = new THREE.Group(), ticks = [], views = [], cleanup = [];
  const phase = { time: { value: 0 } };
  const wave = new THREE.Texture();
  const kit = {
    root, phase, style: 'cinematic', exhibit: { items: Array(9) },
    textures: { acquire: name => name === 'northsea' ? wave : null },
    tick: fn => ticks.push(fn), prepareView: fn => views.push(fn), release: fn => cleanup.push(fn),
  };
  breakwater(kit, metalwork(kit), 4.75);
  const water = root.getObjectByName('Singapore Strait').material;
  t.after(() => {
    cleanup.forEach(fn => fn());
    root.traverse(node => {
      node.geometry?.dispose();
      node.material?.dispose();
      node.dispose?.();
    });
    wave.dispose();
  });
  const constant = (type, name) => new RegExp(`const ${type} ${name} = ${type}\\(([^)]*)\\)`).exec(water.fragmentShader)[1].split(',').map(Number).map(f);
  return {
    water, shader: water.fragmentShader, tug: root.getObjectByName('Harbor tug'),
    globals: { amber: constant('vec3', 'amber'), shadowDirection: constant('vec2', 'shadowDirection'), clock: 0, boat: [0, f(-.124), 0] },
  };
}

function random(seed) {
  return (lo, hi) => {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    return f(lo + (hi - lo) * seed / 4294967296);
  };
}

const rotation = angle => ({ mat: [Math.cos(angle), -Math.sin(angle), Math.sin(angle), Math.cos(angle)].map(f) });
const same = (a, b) => a.every((x, i) => Object.is(x, b[i]));
function statement(shader, name) {
  const line = new RegExp(`\\n[ \\t]*([^\\n]*\\bwater=${name}\\([^\\n]*;)`).exec(shader);
  assert.ok(line, 'missing call to ' + name);
  return line[1];
}
function cost(build, name, args) {
  work.arithmetic = 0;
  work.transcendental = 0;
  build.call(name, args.map(v => Array.isArray(v) ? v.slice() : v));
  return { ...work };
}

const washBefore = `
  vec3 washBefore(vec3 water,vec2 d,vec2 course,float gap,vec3 wave,float pixel,float load,float reach) {
    float age = course.x;
    float flow = clock*2.7+wave.z*2.;
    float foam = .46+.89*wave.z+.36*wave.x;
    float track = abs(course.y+.32*sin(age*.56-flow*.42)+.66*wave.x);
    float ridge = track-2.18-age*.28;
    float spread = .58+age*.044+pixel*.32;
    float aft = smoothstep(-15.1,-14.1,d.x);
    float tail = (1.-aft)*(1.-smoothstep(1.,reach,age));
    float boil = exp(-track*track/(1.86+age*.29));
    float curl = sin(age*1.73-track*1.13-flow);
    float train = exp(-abs(ridge+.39*curl)/spread);
    train += .34*exp(-abs(ridge+1.3+.62*curl)/spread);
    float trail = tail*(boil*(.72+.37*curl)+train*(.51+.25*curl));
    float bow = ${ribs.at(-1)[0]}-d.x;
    float shoulder = gap-.29*max(0.,bow-2.6);
    float surge = .29*wave.y+.17*wave.z;
    float pressure = (1.-smoothstep(1.,14.,bow))*exp(-abs(shoulder-.47+surge)/(pixel*.4+.29));
    float contact = exp(-abs(gap-.11+surge)/(pixel*.33+.185));
    float crest = load*(pressure*.87+contact*(.38+.62*smoothstep(9.,15.,d.x))+trail);
    float lace = smoothstep(.03,.91,foam+.28*crest);
    water *= 1.-.51*tail*boil;
    water += vec3(.023,.19,.21)*(trail+.61*pressure);
    return mix(water,vec3(.72,.91,.93)+amber*.48*max(0.,wave.y),min(1.,crest*lace));
  }`;

const shadowsBefore = `
  vec3 berthBefore(vec3 water,vec2 berth,mat2 frame,float lift){
    float shade = min(hull(berth-frame*shadowDirection*1.88),hull(berth-frame*shadowDirection*3.18)+.43);
    water *= .28+.72*smoothstep(-.17,.72,shade+lift);
    return water;
  }`;

test('Harbor wash skips only the stern trail and bow pressure terms that are exactly zero, for the feeder and the sailing ships',t=>{
  const {shader,globals} = harbor(t);
  const build = program([...['hull','skin','wash'].map(name=>functionSource(shader,name)),washBefore],globals);
  const pick = random(4061);
  const zones = {trail:0,bow:0,skipped:0};
  for(let i=0;i<20000;i++) {
    globals.clock = pick(0,900);
    const moored = i%2===1;
    const d = [pick(-45,25),pick(-20,20)];
    const course = [Math.max(0,f(ribs[0][0]-d[0])),pick(-20,20)];
    const args = [[pick(0,.4),pick(0,.5),pick(0,.6)],d,course,build.call(moored?'skin':'hull',[d]),
      [pick(-2.6,2.6),pick(-2.6,2.6),pick(-1.8,1.8)],i%10===0?pick(0,40):pick(.0005,2),moored?pick(.4,1.6):f(.58),f(moored?23:8)];
    const live = build.call('wash',args.map(v=>Array.isArray(v)?v.slice():v));
    const before = build.call('washBefore',args.map(v=>Array.isArray(v)?v.slice():v));
    assert.ok(same(live,before),`wash differs at ${args.flat()}`);
    const age = Math.max(0,f(ribs[0][0]-d[0]));
    if(d[0]<-14.1 && age<args[7]) zones.trail++;
    if(f(ribs.at(-1)[0]-d[0])<14) zones.bow++;
    if((d[0]>=-14.1 || age>=args[7]) && f(ribs.at(-1)[0]-d[0])>=14) zones.skipped++;
  }
  assert.ok(zones.trail>2000 && zones.bow>2000 && zones.skipped>2000,JSON.stringify(zones));
  for(const [d,reach,skipped] of [[[-30,-4],8,10],[[-6,5],23,10],[[-45,1],23,10],[[-18,-2],8,2],[[6,1],8,8],[[-20,3],23,2]]) {
    const args = [[.1,.2,.3],d,[Math.max(0,f(ribs[0][0]-d[0])),d[1]],build.call('hull',[d]),[.3,-.2,.4],.05,.58,reach];
    const live = cost(build,'wash',args), before = cost(build,'washBefore',args);
    assert.equal(before.transcendental-live.transcendental,skipped,`${d}: ${live.transcendental} of ${before.transcendental} transcendental operations`);
    if(skipped===10) assert.ok(live.arithmetic<before.arithmetic*.6,`${d}: ${live.arithmetic} of ${before.arithmetic} operations`);
  }
});

test('Tug and feeder shadows on the water skip only pixels their footprints cannot darken',t=>{
  const {water,shader,globals} = harbor(t);
  assert.ok(Math.abs(Math.hypot(...water.uniforms.axis.value.toArray())-1)<1e-6,'the feeder frame is a rotation');
  const tugLine = statement(shader,'tugShadow');
  const berthLine = statement(shader,'berthShadow');
  const tugShadow = functionSource(shader,'tugShadow');
  const everywhere = tugShadow.replace(/if\(dot\(footprint,footprint\)>=[^;]*return water;/,'').replace('vec3 tugShadow(','vec3 everywhere(');
  assert.equal(everywhere.match(/return/g).length,tugShadow.match(/return/g).length-1);
  const build = program([
    ...['tugHull','boxShade','hull','hullClearance','tugShadow','berthShadow'].map(name=>functionSource(shader,name)),
    shadowsBefore, everywhere,
    `vec3 tugBefore(vec3 water,vec2 d,mat2 heading,float surge){ return dot(d,d)<64. ? everywhere(water,d,heading*shadowDirection,surge) : water; }`,
    `vec3 tugLive(vec3 water,vec2 d,mat2 heading,float surge){ ${tugLine} return water; }`,
    `vec3 berthLive(vec3 water,vec2 berth,mat2 frame,float lift){ vec2 slope=vec2(0.,lift); ${berthLine} return water; }`,
  ],globals);
  const pick = random(4044);
  const direction = globals.shadowDirection;
  let darkened = 0, ring = 0;
  for(let i=0;i<30000;i++) {
    globals.boat[1] = pick(-.2,-.05);
    const heading = rotation(pick(0,6.2832)), surge = pick(-.25,.25), color = [pick(0,.4),pick(0,.5),pick(0,.6)];
    const u = [f(f(heading.mat[0]*direction[0])+f(heading.mat[2]*direction[1])),f(f(heading.mat[1]*direction[0])+f(heading.mat[3]*direction[1]))];
    let d;
    if(i%3) {
      const {center,radius} = tugFootprint, r = pick(radius-.7,radius+.3), a = pick(0,6.2832);
      d = [f(center*u[0]+r*Math.cos(a)-surge+u[0]*globals.boat[1]),f(center*u[1]+r*Math.sin(a)-surge+u[1]*globals.boat[1])];
      ring++;
    } else d = i%2 ? [pick(-5.6,5.6),pick(-5.6,5.6)] : [pick(-9,9),pick(-9,9)];
    const live = build.call('tugLive',[color.slice(),d,heading,surge]);
    const before = build.call('tugBefore',[color.slice(),d,heading,surge]);
    assert.ok(same(live,before),`tug shadow differs at ${d}`);
    if(!same(before,color)) darkened++;
  }
  assert.ok(darkened>1500 && ring>15000,`${darkened} darkened, ${ring} at the footprint edge`);
  let shaded = 0;
  for(let i=0;i<30000;i++) {
    const frame = rotation(i%2 ? .153 : pick(0,6.2832)), lift = pick(-3,3), color = [pick(0,.4),pick(0,.5),pick(0,.6)];
    const berth = i%3 ? [pick(-26,26),pick(-11,11)] : [pick(-120,100),pick(-90,40)];
    const live = build.call('berthLive',[color.slice(),berth,frame,lift]);
    const before = build.call('berthBefore',[color.slice(),berth,frame,lift]);
    assert.ok(same(live,before),`feeder shadow differs at ${berth} ${lift}`);
    if(!same(before,color)) shaded++;
  }
  assert.ok(shaded>1500,shaded+' shaded');
  const heading = rotation(.7), frame = rotation(.153);
  const tugFar = [[.1,.2,.3],[-6.5,2],heading,.1], berthFar = [[.1,.2,.3],[-40,-6],frame,.2];
  assert.ok(cost(build,'tugLive',tugFar).arithmetic*3<cost(build,'tugBefore',tugFar).arithmetic,'tug shadow skipped outside its footprint');
  assert.ok(cost(build,'berthLive',berthFar).arithmetic*3<cost(build,'berthBefore',berthFar).arithmetic,'feeder shadow skipped away from the hull');
  assert.ok(!same(build.call('tugLive',[[.1,.2,.3],[.5,0],heading,.1]),[.1,.2,.3].map(f)),'the tug still darkens its own footprint');
  assert.ok(!same(build.call('berthLive',[[.1,.2,.3],[-2,4.2],frame,0]),[.1,.2,.3].map(f)),'the feeder still darkens the water beside it');
});

test('The tug shadow fades as gently as the shadow of a hoisted load',t=>{
  const {shader,globals} = harbor(t);
  const build = program(['tugHull','boxShade','tugShadow'].map(name=>functionSource(shader,name)),globals);
  const [base,spread] = /float soft = ([.\d]+)\+([.\d]+)\*drop;/.exec(shader).slice(1).map(Number);
  const step = .02, hull = 1.5*.65/(2*(base+spread*.92));
  let steepest = 0, darkest = 1;
  for(const turn of [0,.7,1.57,2.6,3.4,4.71,5.5]) {
    const {mat:[a,b,c,d]} = rotation(turn), [x,y] = globals.shadowDirection;
    const downSun = [f(a*x+c*y),f(b*x+d*y)];
    const lit = (u,v)=>build.call('tugShadow',[[1,1,1],[f(u),f(v)],downSun,0])[0];
    for(let u=-7;u<7;u+=.35) {
      let across = lit(-7,u), along = lit(u,-7);
      for(let v=-7+step;v<7;v+=step) {
        const nextAcross = lit(v,u), nextAlong = lit(u,v);
        steepest = Math.max(steepest,Math.abs(nextAcross-across)/step,Math.abs(nextAlong-along)/step);
        darkest = Math.min(darkest,nextAcross);
        [across,along] = [nextAcross,nextAlong];
      }
    }
  }
  assert.ok(steepest<hull*1.3,`the shadow changes by ${steepest.toFixed(2)} per unit, a load's by at most ${hull.toFixed(2)}`);
  assert.ok(darkest<.36,`the shadow still darkens the water to ${darkest}`);
});

test('The mirrored tug shows what a ray from the water meets on the real tug',t=>{
  const {shader,globals,tug} = harbor(t);
  const build = program(['tugHull','crossing','inReflection','launch'].map(name=>functionSource(shader,name)),globals);
  const {position,paint} = tug.geometry.attributes, {index} = tug.geometry, size = tug.scale.x;
  const body = new THREE.Mesh(tug.geometry,new THREE.MeshBasicMaterial({side:THREE.DoubleSide}));
  t.after(()=>body.material.dispose());
  const caster = new THREE.Raycaster(), origin = new THREE.Vector3(), aim = new THREE.Vector3();
  const heave = f(-.124), water = [.02,.17,.21];
  const pick = random(1226), seen = {dark:0,pale:0}, wrong = {dark:0,pale:0};
  for(let i=0;i<1600;i++) {
    const turn = pick(0,6.2832), length = pick(.6,1.1), reach = pick(0,2.6);
    const direction = [f(length*Math.cos(turn)),f(length*Math.sin(turn))];
    const along = pick(-2.6,2.6), out = f(1.3+reach), side = direction[1]>0 ? -1 : 1;
    const d = [f(along-direction[0]*reach),f(side*out)];
    if(Math.abs(direction[1])<.35) continue;
    origin.set(d[0]+direction[0]*heave,0,d[1]+direction[1]*heave).divideScalar(size);
    aim.set(direction[0],1,direction[1]).normalize();
    caster.set(origin,aim);
    const hit = caster.intersectObject(body)[0];
    if(!hit) continue;
    const level = hit.point.y*size, tint = index.getX(hit.faceIndex*3);
    const cream = paint.getX(tint)>.9 && paint.getY(tint)>.85;
    const part = level<1.68 && !cream ? 'dark' : cream && level<3 ? 'pale' : '';
    if(!part) continue;
    const shown = build.call('launch',[water.slice(),d,direction,heave,.55,d.slice()]);
    seen[part]++;
    if((shown[1]>water[1]*1.25) !== (part==='pale')) wrong[part]++;
  }
  t.diagnostic(JSON.stringify({seen,wrong}));
  assert.ok(seen.dark>250 && seen.pale>60,JSON.stringify(seen));
  assert.ok(wrong.dark<=seen.dark*.02,`${wrong.dark} of ${seen.dark} rays that meet the hull or the red deckhouse show the pale wheelhouse`);
  assert.ok(wrong.pale<=seen.pale*.5,`${wrong.pale} of ${seen.pale} rays that meet the pale wheelhouse miss it`);
});

test('The tug reflection is only blended where its mirrored hull can appear',t=>{
  const {shader,globals} = harbor(t);
  const towLive = statement(shader,'launch');
  const launch = functionSource(shader,'launch');
  const blend = launch.indexOf('vec3 tugImage');
  assert.ok(blend>0,'launch blends the tug image');
  const launchBefore = launch.slice(0,blend).replace(/^vec3 launch\([^)]*\)\{/,'vec3 launchBefore(vec3 water,vec2 d,vec2 direction,float heave,float scatter){')+'return image;\n  }';
  const build = program([
    ...['tugHull','crossing','inReflection','launch'].map(name=>functionSource(shader,name)),
    launchBefore,
    `vec3 towBefore(vec3 water,vec2 d,vec2 offset,mat2 heading,vec2 direction,float scatter){
      if(dot(offset,offset)<1024.) {
        vec3 tugImage = mix(water,launchBefore(water,d,heading*direction,boat.y,scatter),.43+.46*scatter);
        water = mix(tugImage,water,smoothstep(23.,32.,length(offset)));
      }
      return water;
    }`,
    `vec3 towLive(vec3 water,vec2 d,vec2 offset,mat2 heading,vec2 direction,float scatter){ ${towLive} return water; }`,
  ],globals);
  const pick = random(2026);
  let mirrored = 0;
  for(let i=0;i<30000;i++) {
    globals.boat[1] = pick(-.2,-.05);
    const heading = rotation(pick(0,6.2832));
    const d = i%2 ? [pick(-6,6),pick(-6,6)] : [pick(-34,34),pick(-34,34)];
    const r = i%5;
    const direction = r<2 ? [pick(-1.2,1.2),pick(-1.2,1.2)] : r<4 ? [pick(-9,9),pick(-9,9)] : [pick(-.05,.05),pick(-.05,.05)];
    const args = [[pick(0,.4),pick(0,.5),pick(0,.6)],d,d.slice(),heading,direction,pick(0,1)];
    const live = build.call('towLive',args.map(v=>Array.isArray(v)?v.slice():v));
    const before = build.call('towBefore',args.map(v=>Array.isArray(v)?v.slice():v));
    assert.ok(same(live,before),`tug reflection differs at ${d} ${direction}`);
    if(!same(before,args[0])) mirrored++;
  }
  assert.ok(mirrored>1000,mirrored+' mirrored');
  const outside = [[.1,.2,.3],[9,-7],[9,-7],rotation(.3),[.4,.2],.5];
  const live = cost(build,'towLive',outside), before = cost(build,'towBefore',outside);
  assert.deepEqual([before.arithmetic-live.arithmetic,before.transcendental-live.transcendental],[10,1],'no blend outside the mirrored hull');
  const inside = [[.1,.2,.3],[.3,.1],[.3,.1],rotation(.3),[.4,.2],.5];
  assert.ok(!same(build.call('towLive',inside),[.1,.2,.3].map(f)),'the mirrored hull still shows beside the tug');
});
