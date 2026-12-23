import { surfacesBuiltIn } from './fixtures/hologram-work.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import { foldedWorld } from './fixtures/hologram-fold.mjs';
import { keepClear, laptop } from './fixtures/hologram-flights.mjs';
import { exhibit } from './browser/optics/samples.js';
import { heightOf } from '../hologram/worlds/rooftops.js';

const hours={dial:'Day clock',day:'Hourly totals',map:'Weekly totals',city:'City blocks'},views=Object.keys(hours);
const whale={kind:'heat',name:'Breaching whale',others:['Island cutters'],meets:['Atlantic swell'],level:0,among:'the hours, the land and the boats',begin:46,lap:69,every:.6,least:3};
const beside=view=>({...whale,data:chart=>({...chart,heatView:view})});
const seaward=[[0,0],[0,30],[0,180],[0,200],[0,220],[.5,30],[.5,-150],[1,30],[1,140],[1,-160]],landward=[[1,155],[1,160],[1,165]];

keepClear(views.flatMap(view=>[
  {...beside(view),guest:`whale in the ${view} view`,from:seaward},
  {...beside(view),guest:`whale behind the land of the ${view} view`,from:landward,often:0},
]));

const risingBeside={dial:[[0,50],[0,55],[0,60]],day:[[0,40],[0,45]],map:[[0,40],[0,50]],city:[[0,20],[0,40],[0,50]]};
keepClear(views.map(view=>({...beside(view),guest:`tail of the whale rising in the ${view} view`,from:risingBeside[view]})));

const busyMornings=({items,max,...chart})=>({...chart,max,items:items.map(item=>({...item,value:item.col<12 && item.col%7===item.row ? max : 0}))});
for (const view of ['dial','day']) test(`Guests know the tallest hour of every weekday in the ${view} view, whichever weekday is chosen first`,t=>{
  const chart={...busyMornings(exhibit('heat')),heatView:view},weekdays=[0,1,2,3,4,5,6].map(row=>chart.items.findIndex(item=>item.row===row));
  const {stage,rig}=foldedWorld(t,chart,weekdays[3]),draw=()=>stage.frame(laptop,laptop.seat,1,40,true,0,{});
  assert.ok(surfacesBuiltIn(draw)>0,'no roof was read while loading');
  const {root,phase}=rig(),roofs=phase.rooftops.within(0),field=root.getObjectByName(hours[view]),tallest=Array(24).fill(0);
  for (const chosen of weekdays) {
    const built=surfacesBuiltIn(()=>{
      stage.set(chart,chart.items[chosen].id,'cinematic',true,'selection');
      draw();
    });
    assert.equal(built,0,'choosing a weekday reads the roofs again in the middle of the show');
    assert.equal(rig().phase,phase,'choosing a weekday builds the world again');
    field.userData.cells.forEach(({col},i)=>{
      const [height,x,y,z]=[5,12,13,14].map(k=>field.instanceMatrix.array[16*i+k]);
      tallest[col]=Math.max(tallest[col],y+height);
      const known=heightOf(roofs,x,z);
      assert.ok(known>=y+height-1e-3,`the hour ${col} is ${(y+height).toFixed(2)} tall and known as ${known.toFixed(2)}`);
      if (col>13 && col<22) assert.ok(known<3,`the empty hour ${col} is known as ${known.toFixed(2)}`);
    });
  }
  assert.ok(Math.min(...tallest.slice(0,12))>6 && Math.max(...tallest.slice(12))<2,`the hours are ${tallest.map(top=>top.toFixed(1))} tall`);
});
