import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { gunzipSync } from 'node:zlib';
import { exhibit } from './browser/optics/samples.js';
import { defaults } from '../hologram/projection.js';
import '../../ios-app/Renderer/entry.js';

const {layouts} = JSON.parse(gunzipSync(readFileSync(new URL('../../ios-app/Renderer/Landscapes.gz',import.meta.url))));
const size={width:626,height:890,bufferWidth:1252,bufferHeight:1780,outputWidth:1878,outputHeight:2670,top:80,bottom:745};
const seat={...defaults,auto:true,mode:'duo',angle:134.06,tabletop:true,eyeX:0,eyeY:246,eyeZ:190,halfBendMm:3.1};

function viewer(name, position={}, spread=0) {
  const [kind,heatView]=name.split('/');
  const chart={...exhibit(kind),heatView};
  const world=globalThis.__aacOpen(layouts);
  function frame(id,eyeX=0,angle=0,open=spread,inspect=false) {
    world.configure(JSON.stringify({size,config:{...seat,...position,eyeX}}));
    world.control(JSON.stringify({angle,spread:open,inspect}));
    const small=angle!==0;
    return world.frame(small?1000:1252,small?1422:1780,1878,2670,small ? .8 : 1,0,0,1,12+id/60,true,16,1000+16*id,false,id);
  }
  world.set(JSON.stringify({chart,selected:chart.items[0].id,finish:'cinematic',reason:'entry',dark:true}));
  for(let i=101;i<=104;i++) frame(i);
  return {world,frame,pick:(x,y,id)=>JSON.parse(world.point(x,y,id))};
}

function bridge(t) {
  const saved={__aacBind:globalThis.__aacBind,__aacCaption:globalThis.__aacCaption};
  t.after(()=>Object.assign(globalThis,saved));
  globalThis.__aacBind=()=>{};
  globalThis.__aacCaption=key=>{
    const {width,height}=JSON.parse(key);
    return new Uint8Array(width*height*4);
  };
}

test('the presented frame wins on both sides of the crease after a four millimeter lean', t=>{
  bridge(t);
  for(const [view,eyeY,eyeZ,col,row] of [
    ['day',246,190,22,64],['dial',246,190,59,48],['dial',200,320,58,40],['dial',300,260,42,46],
  ]) {
    const {world,frame,pick}=viewer('heat/'+view,{eyeY,eyeZ});
    try {
      const x=(col+.5)/96, y=(row+.5)/96;
      const shown=pick(x,y);
      assert.ok(shown?.id);
      frame(0);
      world.pin(0);
      assert.equal(pick(x,y,0),null);
      frame(105,4);
      const latest=pick(x,y);
      assert.notEqual(latest?.id,shown.id);
      assert.deepEqual(pick(x,y,104),shown);
      assert.deepEqual(pick(x,y),latest);
      assert.equal(pick(x,y,100),null);
    } finally { world.dispose(); }
  }
});

test('holding a touch pins one scene through motion, scaling and inspection without changing live hits', t=>{
  bridge(t);
  for (const [name,col,row,open=0] of [
    ['skyline',19,9],['columns',12,20],['ribbon',11,19],['stack',31,23],['deck',11,19],
    ['beams',7,20],['ring',19,20],['heat/map',10,28],['heat/city',10,26],['deck',19,5,1],['ribbon',29,27,1],
  ]) {
    const {world,frame,pick}=viewer(name,{},open);
    try {
      const x=(col+.5)/44, y=(row+.5)/44;
      const shown=pick(x,y);
      assert.ok(shown?.id,name);
      frame(105,48,.7,0);
      world.pin(104);
      const latest=pick(x,y);
      assert.notEqual(latest?.id,shown.id,name);
      assert.deepEqual(pick(x,y,104),shown,name);
      assert.deepEqual(pick(x,y),latest,name);
      for(let i=106;i<132;i++) frame(i,-46,.03*i,0,true);
      assert.equal(pick(x,y,105),null,name);
      assert.deepEqual(pick(x,y,104),shown,name);
      world.restart();
      assert.equal(pick(x,y,104),null,name);
    } finally { world.dispose(); }
  }
});

test('The dial tolerates an off-center touch on each side of the bend without changing exact hits',t=>{
  bridge(t);
  const {world,frame,pick}=viewer('heat/dial');
  t.after(()=>world.dispose());
  const x=.5;
  const mid=pick(x,.5,104);
  assert.ok(mid?.id);
  const ys=[.5-12/size.height,.5+12/size.height];
  const touch=(y,id)=>JSON.parse(world.point(x,y,id,true));
  for (const y of ys) {
    assert.equal(pick(x,y,104),null);
    assert.equal(touch(y,104)?.id,mid.id);
    assert.equal(touch(y,undefined)?.id,mid.id);
  }
  world.pin(104);
  for(let sequence=105;sequence<126;sequence++) frame(sequence,29,Math.PI/3);
  for (const y of ys) {
    const latest=touch(y);
    assert.notEqual(latest?.id,mid.id);
    assert.equal(touch(y,104)?.id,mid.id);
    assert.equal(touch(y,0),null);
    assert.equal(touch(y,103),null);
    assert.deepEqual(touch(y),latest);
  }
});

test('Around the bend a finger reads the crystal under it, else the nearest one it nearly touches, and nothing beyond three millimeters',t=>{
  bridge(t);
  const {world,pick}=viewer('heat/dial');
  t.after(()=>world.dispose());
  const taps=[];
  for(let row=-18;row<=18;row+=3) for(let col=-96;col<=96;col+=3) {
    const x=.5+col/size.width, y=.5+row/size.height;
    taps.push({col,row,under:pick(x,y,104)?.id,read:JSON.parse(world.point(x,y,104,true))?.id});
  }
  const crystals=taps.filter(({under})=>under);
  assert.ok(new Set(crystals.map(({under})=>under)).size>5);
  const away=(tap,among)=>Math.min(...among.map(({col,row})=>Math.hypot(col-tap.col,row-tap.row)*seat.widthMm/size.width));
  for(const tap of taps) {
    const {under,read}=tap;
    if(under) assert.equal(read,under);
    else if(read) {
      const own=away(tap,crystals.filter(crystal=>crystal.under===read));
      const other=away(tap,crystals.filter(crystal=>crystal.under!==read));
      assert.ok(own<=3,`A finger reads ${read} from ${own.toFixed(2)} mm away.`);
      assert.ok(own-other<.5,`A finger reads ${read} although another crystal is ${(own-other).toFixed(2)} mm nearer.`);
    } else {
      const missed=away(tap,crystals);
      assert.ok(missed>1,`A finger ${missed.toFixed(2)} mm beside a crystal reads nothing.`);
    }
  }
});
