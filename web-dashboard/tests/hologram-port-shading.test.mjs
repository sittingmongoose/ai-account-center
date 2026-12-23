import assert from 'node:assert/strict';
import test from 'node:test';
import { Mesh, PlaneGeometry } from 'three';
import { assembly } from '../hologram/stage.js';
import { quay } from '../hologram/worlds/port-quay.js';
import { exhibit } from './browser/optics/samples.js';

const chart=exhibit('beams');
const rig=assembly(chart,chart.items[0].id,'cinematic',true,(_,w,h)=>new Mesh(new PlaneGeometry(w,h)));
const port=rig.root.getObjectByName('Strait feeder').material.fragmentShader;
const sea=rig.root.getObjectByName('Singapore Strait').material.fragmentShader;
const sky=rig.sky.fragmentShader;
rig.dispose();

function numbers(source,pattern) {
  const match=source.match(pattern);
  assert.ok(match,`Missing shader expression ${pattern}`);
  return match.slice(1).map(Number);
}

test('Every quay finish is dispatched ahead of the ship detail range, with hoist shading confined to asphalt',()=>{
  const [first,last]=numbers(port,/if\(kind>=([\d.]+) && kind<=([\d.]+)\)/);
  const quayStart=port.indexOf(`if(kind>=${first}. && kind<=${last}.)`);
  const paving=port.indexOf('else if(kind==1. ||');
  const cargo=port.indexOf('else if(kind==2.)');
  const transport=port.indexOf('else if(kind>=51.)');
  const ships=port.indexOf('if(kind>=60.)');
  assert.ok(quayStart>=0 && paving>quayStart && cargo>paving && transport>cargo && ships>transport);
  const finishes=port.slice(quayStart,paving);
  assert.deepEqual(Object.values(quay).sort((a,b)=>a-b),Array.from({length:last-first+1},(_,i)=>first+i));
  for(const id of Object.values(quay)) assert.ok(finishes.includes(`kind==${id}.`));
  const asphalt=port.slice(port.indexOf('if(kind==1.)'),port.indexOf('else if(kind==2.)'));
  const post=asphalt.indexOf('glow+=amber');
  assert.ok(post>=0 && asphalt.indexOf('if(kind==1.) shade*=hoistShade(p.xz,p.y)')>post);
  assert.equal(port.match(/shade\*=hoistShade/g).length,1);
});

test('Steel, cargo and rail detail use face masks without moving texture derivatives inside them',()=>{
  assert.ok(/if\(girder>0.\)\s*{\s*float seam/.test(port),'Unmasked steel seam');
  const cargo=port.slice(port.indexOf('else if(kind==2.)'),port.indexOf('else if(kind>=51.)'));
  const start=cargo.indexOf('if(side>0.)');
  const rust=cargo.indexOf('texture2D(grit');
  assert.ok(rust>=0 && start>rust);
  assert.ok(/if\(abs\(n.y\)>0.\)\s*{\s*float tab/.test(cargo));
  assert.ok(/if\(doors>0.\)\s*{\s*lock=/.test(cargo));
  assert.doesNotMatch(cargo.slice(start),/texture2D|fwidth/);
  const rail=port.slice(port.indexOf('else if(kind==57.)'),port.indexOf('else if(kind==55.)'));
  assert.ok(/if\(rail>.5 && gold>.5\)\s*{\s*float reflector/.test(rail));
  assert.ok(/if\(rail>.5\)\s*{[^}]+} else {[^}]+paintLines/.test(rail));
  const [low,high]=numbers(port,/if\(dims.x>=([\d.]+) && dims.x<=([\d.]+)\)/);
  for(const length of [1.009,1.01,1.011,1.859,1.86,1.861]) {
    assert.equal(length>=low && length<=high,length>=1.01 && length<=1.86);
  }
});

test('The fog bypass ends at the outer blend onset, even while the inner blend is active',()=>{
  const [edge]=numbers(port,/if\(radius<=([\d.]+)\) return rgb/);
  const [start]=numbers(port,/float mist = smoothstep\(([\d.]+),/);
  const [inner]=numbers(port,/float distanceFog = smoothstep\(([\d.]+),/);
  assert.ok(inner<edge);
  for(const radius of [inner,46.999,47,47.001,107,170]) assert.equal(radius<=edge,radius<=start);
});

test('Open water skips local distances only outside both the basin and the wake echo',()=>{
  const [south,span]=numbers(sea,/inStrait=site.y<(-?[\d.]+) && abs\(p.x\)<([\d.]+)/);
  const [north,edge]=numbers(sea,/inBasin=!inStrait && p.y<=([\d.]+) && abs\(p.x\)<=([\d.]+)/);
  const [radius2]=numbers(sea,/nearWake=dot\(offset,offset\)<([\d.]+)/);
  assert.ok(/if\(inBasin \|\| nearWake\)\s*{[^}]*landingGap/.test(sea));
  assert.ok(/if\(nearWake\)\s*{[^}]*echo = [^;]*dist/.test(sea));
  assert.ok(sea.indexOf('if(!inBasin) return water;')>sea.indexOf('water=anchored('));
  for(const x of [-113,-96,-95,0,96,96.001,112.99,113]) for(const y of [-59.01,-59,61,69,69.01]) {
    for(const shift of [0,12]) for(const distance of [20.999,21,21.001]) {
      const strait=y+shift<south && Math.abs(x)<span;
      const basin=!strait && y<=north && Math.abs(x)<=edge;
      const far=(y+shift< -59 && Math.abs(x)<113) || y>69 || Math.abs(x)>96;
      assert.equal(strait,y+shift< -59 && Math.abs(x)<113);
      assert.equal(basin || distance**2<radius2,!far || distance<21);
    }
  }
});

test('Reflected feeder and tug bounds contain the full feathered ray intervals at both drift signs',()=>{
  const [padding]=numbers(sea,/halfDrift=direction\*\(\.5\*\(roof\+([\d.]+)\)\)/);
  const [feather]=numbers(sea,/smoothstep\(-([\d.]+),\.055,end-start\)/);
  const [epsilon]=numbers(sea,/inversesqrt\(direction\*direction\+([\d.]+)\)/);
  assert.ok(sea.includes('lessThan(abs(p+halfDrift),extent+abs(halfDrift))'));
  assert.ok(sea.indexOf('if(!inReflection(d,')>sea.indexOf('d -= direction*max(.0,-heave)'));
  const feeder=numbers(sea,/inReflection\(berth,drift,vec2\(([\d.]+),([\d.]+)\),([\d.]+)\)/);
  const tug=numbers(sea,/inReflection\(d,direction,vec2\(([\d.]+),([\d.]+)\),([\d.]+)\)/);
  const [fade]=numbers(sea,/smoothstep\(-.13,([\d.]+),hull\(reflected\)\)/);
  assert.ok(feeder[0]>15.5+fade && feeder[1]>3.1+fade && feeder[2]>=1.02);
  for(const [name,box,count] of [['berth',feeder,2],['d',tug,4]]) {
    const hits=[...sea.matchAll(/crossing\((berth|d)(?:[+-]vec2\(([\d.]+),0\.\))?,(?:drift|direction),vec2\(([\d.]+),([\d.]+)\),vec2\(([\d.]+),([\d.]+)\)\)/g)];
    const components=hits.filter(hit=>hit[1]===name);
    assert.equal(components.length,count);
    for(const [,,offset='0',w,h,low,high] of components) {
      assert.ok(low>feather && +high+feather<=box[2]+padding);
      for(const [axis,width] of [[0,+offset + +w],[1,+h]]) {
        assert.ok(width+Math.sqrt(epsilon)*(+high+feather)<box[axis]);
        for(const drift of [-8.55,-.00001,0,.00001,8.55]) {
          const half=drift*(box[2]+padding)/2;
          const inside=p=>Math.abs(p+half)<box[axis]+Math.abs(half);
          const velocity=(drift<0?-1:1)*Math.sqrt(drift**2+epsilon);
          for(const t of [low-feather,+high+feather]) for(const sign of [-1,1]) {
            assert.ok(inside(sign*width-velocity*t));
            assert.ok(!inside(sign*(box[axis]+Math.abs(half)+.001)-half));
          }
        }
      }
    }
  }
});

test('Ridge cutoffs retain filtered tree heights and the sloping crane cable in reflected wharves',()=>{
  const [top]=numbers(sky,/const float wharfTop=([\d.]+)/);
  const [spur]=numbers(sky,/if\(altitude>=([\d.]+)\) return sky/);
  const [aa]=numbers(sky,/clamp\(\.62\*fwidth\(view.z\),.105,([\d.]+)\)/);
  const [stretch]=numbers(sea,/if\(view.z> -([\d.]+)\)/);
  const [base,spread]=numbers(sea,/wharf\(roll,y,([\d.]+)\+([\d.]+)\*stretch\)/);
  assert.equal(numbers(sea,/const float wharfTop=([\d.]+)/)[0],top);
  const lower=sky.indexOf('if(altitude>=wharfTop) return sky;');
  assert.ok(lower>sky.indexOf('float bluff=') && lower<sky.indexOf('float ridge='));
  assert.ok(sea.includes('if(y<wharfTop && reflection>0.)'));
  assert.ok(spur>4.83+2.17+1.09+.39+.84*.5+aa);
  assert.ok(top>2.97+1.23+.63+.43+1.47*.5+aa);
  const blur=Math.max(aa,base+spread*stretch);
  const size=.77+.46, deck=1.94+1.18, rake=.035+.36*.42;
  const cable=(deck+1.39+.043)*size+blur*(1+.46-.86*.035);
  const boom=(deck+(.83+2.38)*rake+.086)*size+blur*(1+rake);
  const tower=(deck+.66+.78)*size+blur;
  const roof=.42+.75+1.68+2.1+.73+blur;
  assert.ok(top>Math.max(cable,boom,tower,roof,(deck+1.39+.24)*size));
  assert.ok(top<=6.6 && cable>(deck+1.39+.043)*size+blur);
});

test('Zero cloud and solar weights skip only their own contribution, preserving grazing light and sampling',()=>{
  const [lee]=numbers(sky,/float lee=smoothstep\(([\d.]+),/);
  const [sun]=numbers(sky,/float warmth=pow\(max\(0\.,dot\(view.xy,eastLight\)\),([\d.]+)\)/);
  const [glint]=numbers(sea,/float hot=pow\(max\(0\.,leeway\),([\d.]+)\)/);
  for(const [source,name,term] of [[sky,'lee','morning'],[sky,'warmth','solar'],[sea,'hot','gleam']]) {
    const start=source.indexOf(`if(${name}>0.)`);
    const block=source.slice(start,source.indexOf('}',start));
    assert.ok(start>source.indexOf('photoSample(sunrise,') && block.includes(term));
    assert.doesNotMatch(block,/texture2D|fwidth|photoSample/);
  }
  for(const dot of [-1,-.001,0,.001,1]) for(const power of [sun,glint]) {
    assert.equal(Math.fround(Math.max(0,dot)**power)>0,dot>0);
  }
  for(const roll of [-.521,-.52,0,.52,.521]) assert.equal(Math.abs(roll)>lee,Math.abs(roll)>.52);
  assert.ok(sea.indexOf('float satin=')>sea.indexOf('if(hot>0.)'));
});
