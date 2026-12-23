import assert from 'node:assert/strict';
import test from 'node:test';
import { Matrix4, Vector3 } from 'three';
import { coastTurn } from '../hologram/steady-turn.js';
import { reel } from './browser/optics/samples.js';
import { phone, shown } from './fixtures/hologram-flights.mjs';

const pictureTurn=.25,round=Array.from({length:360/pictureTurn+3},(_,i)=>(i-1)*pictureTurn-180),places=[-30,-15,0,15,30];
const things=places.flatMap(x=>places.flatMap(z=>[0,14].map(y=>new Vector3(x,y,z)))).filter(({x,z})=>Math.hypot(x,z)<38);

function onPane({camera,widthMm,heightMm},{matrixWorld}) {
  const ahead=new Matrix4().multiplyMatrices(camera.matrixWorldInverse,matrixWorld);
  return things.map(thing=>{
    const point=thing.clone().applyMatrix4(ahead);
    if (point.z>=0) return null;
    const {x,y}=point.applyMatrix4(camera.projectionMatrix);
    return Math.abs(x)<=1 && Math.abs(y)<=1 ? [x*widthMm/2,y*heightMm/2] : null;
  });
}

function strongestKick({passes,rig,show,follow},zoom) {
  show(46,zoom,round[0]-pictureTurn);
  const pictures=round.map(turn=>{
    follow(46,zoom,turn);
    return passes().flatMap(pass=>onPane(pass,rig().root));
  });
  let strongest={millimetres:0};
  for (let i=1;i<pictures.length-1;i++) things.concat(things).forEach((_,thing)=>{
    const [before,now,after]=[i-1,i,i+1].map(at=>pictures[at][thing]);
    if (!before || !now || !after) return;
    const millimetres=Math.hypot(before[0]-2*now[0]+after[0],before[1]-2*now[1]+after[1]);
    if (millimetres>strongest.millimetres) strongest={millimetres,turn:round[i]};
  });
  return strongest;
}

for (const {kind} of reel.scenes) test(`${kind} turns all the way round on the phone, and nothing on its two panes gets a kick`,t=>{
  const world=shown(t,{kind,config:phone});
  for (const [look,zoom] of [['wide',0],['halfway',.5],['close',1]]) {
    const {millimetres,turn}=strongestKick(world,zoom);
    t.diagnostic(`${look}: at most ${millimetres.toFixed(2)} mm in a quarter of a degree, at ${turn} degrees`);
    assert.ok(millimetres<.15,`${look}: ${millimetres.toFixed(2)} mm at ${turn} degrees`);
  }
});

test('Straight ahead every world keeps its full size on the phone, however far it is open and wherever the eye is',t=>{
  const barely=.001,opened=angle=>({...phone,angle,bendRadius:3.1*360/((180-angle)*Math.PI)});
  for (const {kind} of reel.scenes) for (const [angle,y,z] of [[92,260,350],[125,180,240],[150,150,500]]) {
    const {rig,show}=shown(t,{kind,config:{...opened(angle),seat:{x:0,y,z}}}),size=(zoom,turn)=>{ show(46,zoom,turn); return rig().root.scale.x; };
    const where=`${kind}, open by ${angle} degrees, seen from ${y} and ${z} mm`;
    assert.equal(size(0,0),1,where);
    for (const zoom of [0,1]) for (const turn of [-barely,barely]) {
      const straight=size(zoom,0),turned=size(zoom,turn);
      assert.ok(Math.abs(turned/straight-1)<2e-5,`${where}: ${straight} when straight, ${turned} at the first touch`);
    }
  }
});

test('The lighthouse leaves its place and arrives at the other without a kick, and stands exactly at both',()=>{
  const degree=Math.PI/180,at=turn=>coastTurn(turn*degree);
  assert.deepEqual([at(0),at(60),at(-60),at(180)],[0,1,1,1]);
  for (let turn=-180;turn<=180;turn+=.25) {
    assert.equal(at(turn),at(-turn));
    assert.ok(Math.abs(at(turn-.25)-2*at(turn)+at(turn+.25))<5e-4,`${turn} degrees`);
  }
});
