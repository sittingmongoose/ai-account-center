import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { gunzipSync } from 'node:zlib';
import { exhibit } from './browser/optics/samples.js';
import { defaults } from '../hologram/projection.js';
import '../../ios-app/Renderer/entry.js';

const {layouts} = JSON.parse(gunzipSync(readFileSync('ios-app/Renderer/Landscapes.gz')));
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


test('Physical taps near the hinge',t=>{
  bridge(t);
  const {world,frame,pick}=viewer('heat/dial');
  t.after(()=>world.dispose());
  const sweep=[];
  for(let row=-24;row<=24;row+=3){
    const y=.5+row/890;
    let seen=[];
    for(let col=-24;col<=24;col+=3){
      const x=.5+col/626;
      const a=pick(x,y,104),b=JSON.parse(world.point(x,y,104,true));
      if(b)seen.push([col,b.id,a?.id!=null]);
      if(b&&!a)sweep.push([col,row,b.id]);
    }
    console.log(row,JSON.stringify(seen));
  }
  console.log(sweep.length);
});