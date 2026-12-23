import test from 'node:test';
import assert from 'node:assert/strict';
import { movingThings } from './fixtures/hologram-clearance.mjs';
import { flock, flockCentres, fromGlass, keepCalm, nearest, shown } from './fixtures/hologram-flights.mjs';

keepCalm([
  {kind:'beams',name:'Harbor gulls',starts:[40,46,52,64],spots:flockCentres,jolt:4.5,surface:flock,least:2},
  {kind:'heat',name:'Gulls around the frame',starts:[40,52,58,70],spots:flockCentres,jolt:2.5,surface:flock,least:2},
]);

test('No gull is thrown at the viewer when a flick turns the harbor all the way round',t=>{
  const view=shown(t,{kind:'beams'}),{rig,show,follow}=view,flick=50;
  show(30,0,0);
  for (const [start,zoom,from,by] of [[48.4,0,113,-360],[48.4,0,113,360],[118.32,1,49,360]]) {
    let nearest=-Infinity,furthest=0,before=[];
    for (let i=-14;i<0;i++) follow(start+i/10,zoom,from);
    for (let i=0;i<=95;i++) {
      follow(start+i/60,zoom,from+by*(1-(1-Math.min(1,i/flick))**3));
      const {root}=rig(),now=flockCentres(root,root.getObjectByName('Harbor gulls')).map(place=>fromGlass(view,place));
      nearest=Math.max(nearest,...now.map(({z})=>z));
      furthest=Math.max(furthest,...before.map((place,k)=>place.distanceTo(now[k])));
      before=now;
    }
    t.diagnostic(`${start} s, zoom ${zoom}, ${from} by ${by}: ${nearest.toFixed(0)} mm in front of the glass, at most ${furthest.toFixed(0)} mm in one picture`);
    assert.ok(nearest<=450,`a gull comes ${nearest.toFixed(0)} mm toward the viewer at ${start} s`);
    assert.ok(furthest<=30,`a gull is thrown ${furthest.toFixed(0)} mm in one picture at ${start} s`);
  }
});

test('A gull pressed from behind by the tug does not rest in the container once the harbor stands still',t=>{
  const view=shown(t,{kind:'beams'}),{rig,show,follow}=view,settled=30;
  show(30,0,0);
  const {root}=rig(),load=movingThings(root,['Hoisted container','Harbor tug','Strait feeder']);
  for (const [start,to] of [[55.09,-142],[100.66,-62]]) {
    let closest={millimetres:Infinity},clock=start;
    for (let i=-14;i<0;i++) follow(start+i/10,1,0);
    for (let turn=0;turn>to;turn-=1.5) follow(clock+=1/60,1,turn);
    for (let i=0;i<240;i++) {
      follow(clock+=1/60,1,to);
      if (i>=settled && i%6===0) closest=nearest(view,flock(root,root.getObjectByName('Harbor gulls')),[load],closest);
    }
    t.diagnostic(`turned to ${to} from ${start} s: ${closest.millimetres.toFixed(1)} mm to ${closest.from}`);
    assert.ok(closest.millimetres>=3.5,`a gull rests ${closest.millimetres.toFixed(1)} mm from ${closest.from}, turned to ${to} from ${start} s`);
  }
});
