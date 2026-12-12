import assert from 'node:assert/strict';
import test from 'node:test';
import { Group, Texture } from 'three';
import { alpine } from '../hologram/worlds/alpine.js';
import { snowfield, valleyUniforms } from '../hologram/worlds/snow-valley.js';

function scene(items) {
  const root = new Group(), frames = [], releases = [];
  const maps = new Map([['strata',new Texture()],['strata-relief',new Texture()]]);
  const kit = {
    root, phase:{time:{value:0}}, style:'cinematic', color:()=>'#39b8ee',
    textures:{acquire:name=>maps.get(name)}, exhibit:{items,max:100,unit:'%'},
    animate:fn=>frames.push(fn), release:fn=>releases.push(fn), pick(){}, prepareView(){},
  };
  alpine(kit);
  const ridge = root.getObjectByName('Alpine ridge');
  const terrain = valleyUniforms(kit);
  const frame = t=>frames.forEach(fn=>fn(t));
  const release = ()=>releases.forEach(fn=>fn());
  return {ridge,terrain,frame,release,maps};
}

test('Low ice shelves have broken relief between the trace and the toe without exceeding a reading',()=>{
  const items = [0,2,97,3,100,0].map((value,id)=>({id,at:id,end:id+1,value}));
  const {ridge,frame,release} = scene(items);
  const {position,geology} = ridge.geometry.attributes;
  const settled = position.array.slice();
  const crest = new Map();
  for (let i=0;i<position.count;i++) {
    if (geology.getX(i)===0) crest.set(position.getX(i),Math.max(crest.get(position.getX(i))??0,position.getY(i)));
  }
  let shelves = 0, hollows = 0;
  for (let i=0;i<position.count;i++) {
    const x = position.getX(i), y = position.getY(i), d = geology.getX(i);
    assert.ok(y>=0 && y<=crest.get(x)+.000002);
    assert.ok(geology.getZ(i)>=0 && geology.getZ(i)<=1);
    if (x>-33 && x< -25 && d>.31 && d<.62) {
      if (y>.5) shelves++;
      if (y<.22) hollows++;
    }
  }
  assert.ok(shelves>10 && hollows>10);
  for (const progress of [.61,.2,0,1]) frame(progress);
  assert.deepEqual(position.array,settled);
  release();
});

test('Glacier shadows follow sunlight across a gap without filling the gap or stamping missing readings',()=>{
  const items = [{id:1,at:0,end:1,value:null},{id:2,at:4,end:5,value:100},{id:3,at:9,end:10,value:null}];
  const {terrain,ridge,frame,release,maps} = scene(items);
  for (const uniforms of [terrain,ridge.material.uniforms]) {
    assert.equal(uniforms.granite.value,maps.get('strata'));
    assert.equal(uniforms.graniteRelief.value,maps.get('strata-relief'));
  }
  const texture = terrain.iceShadow.value;
  const {data,width} = texture.image;
  const at = (x,z)=>{
    const pixel = Math.floor((z+.424*x+34)*4)*width+Math.floor((x+38)*4);
    return data.slice(4*pixel,4*pixel+4);
  };
  const crest = -16+.33*22;
  const ray = x=>at(x,crest-.424*(x+3));
  assert.equal(at(-32,crest)[0],0);
  assert.equal(at(32,crest)[0],0);
  assert.equal(ray(-19)[1],0);
  assert.equal(ray(-5)[0],255);
  assert.equal(ray(6)[0],0);
  assert.ok(ray(6)[1]>ray(20)[1] && ray(20)[1]>0);
  assert.ok(ray(6)[3]<ray(20)[3]);
  assert.equal(at(20,4)[1],0);
  for (const t of [0,.4,1,.1,0]) {
    frame(t);
    assert.equal(terrain.iceRise.value,t);
  }
  let disposed = 0;
  texture.addEventListener('dispose',()=>disposed++);
  release();
  assert.equal(disposed,1);
});

test('Distant rock shoulders cast shadows into open snow beyond the immediate slope',()=>{
  const points = [];
  const ground = snowfield({
    vertex(x,y,z,color,snow,depth,shade) { return points.push({x,y,z,shade})-1; },
    triangle(){},
  });
  let distant = 0, open = 0;
  for (const {x,y,z,shade} of points) {
    if (Math.abs(x)>35 || z> -37 || z< -97 || y<6) continue;
    if (ground(x-2.5,z+1.06)-y>.45) continue;
    if (shade>.96) open++;
    if (shade<.32 && [7,10,14,19,26].some(d=>ground(x-d,z+.424*d)-y>.45*d+1)) distant++;
  }
  assert.ok(open>100 && distant>30);
});
