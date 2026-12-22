import assert from 'node:assert/strict';
import test from 'node:test';
import {valleyFinish} from '../hologram/worlds/alpenglow.js';
import * as flight from '../hologram/worlds/alpine-air.js';
import {flightPeriod} from '../hologram/worlds/rescue-clock.js';

const ground=valleyFinish(0,0);

test('Rotor shadows integrate the moving blades over their actual angular travel',()=>{
  const rate=2*Math.PI*flight.rotorTurns/flightPeriod;
  const sweep=Number(ground.match(/float motion=([\d.]+)\*air\[2\]\.w/)?.[1]??0);
  assert.ok(Math.abs(sweep-.02*rate)<.0001,'integration half angle '+sweep);
  assert.ok(ground.includes(flight.rotorSweep));
  assert.match(ground,/rotorCover\(atan\(flatBlade.y,flatBlade.x\)-air\[1\].w,r\/span,sqrt\(motion\*motion\+penumbra\*penumbra\)\)/);
  const blade=flight.rotorSweep;
  assert.match(blade,/sweptBlade\(x\+h,halfBlade\)-sweptBlade\(x-h,halfBlade\)\)\/\(2\.\*h\)/);
  const period=Number(blade.match(/float period=([\d.]+)/)[1]);
  const chord=Number(blade.match(/halfBlade=min\([\d.]+,([\d.]+)\/max/)[1]);
  assert.ok(Math.abs(period-Math.PI/2)<1e-6);
  const integral=(x,d)=>{
    const whole=Math.floor(x/period);
    const phase=x-period*whole;
    return 2*whole*d+Math.min(d,phase)+Math.max(0,phase-period+d);
  };
  for(const r of [.16,.28,.54,.87]) {
    const half=chord/r;
    const width=Math.hypot(sweep,.025/r);
    const cover=angle=>(integral(angle+width,half)-integral(angle-width,half))/(2*width);
    let sum=0;
    for(let i=0;i<4096;i++) {
      const angle=(i/4096-3)*period;
      const value=cover(angle);
      assert.ok(Math.abs(value-cover(angle+period))<1e-10);
      assert.ok(value>=-1e-9 && value<1);
      for(const fps of [30,60,120])assert.ok(Math.abs(value-cover(angle+rate/fps))<.14);
      sum+=value;
    }
    assert.ok(Math.abs(sum/4096-.08/r/(Math.PI/2))<1e-6);
  }
});

test('Snowfield sidewalls keep their lighting continuous and filter narrow bands',()=>{
  assert.match(ground,/projectionWeights\(normalUp,\.01\)/);
  assert.match(ground,/facet = normalize\(up\+vec3\(/);
  assert.match(ground,/veinStep = fwidth\(veinPhase\)/);
  assert.match(ground,/sin\(veinHalf\)\/veinHalf/);
  assert.match(ground,/smoothstep\(2\.,3\.6,veinStep\)/);
  const vein=angle=>Math.min(1,Math.max(0,(Math.sin(angle)-.62)/.37));
  let mean=0;
  for(let k=0;k<8192;k++){
    const t=vein(2*Math.PI*k/8192);
    mean+=t*t*(3-2*t);
  }
  const unresolved=Number(ground.match(/float vein = \(([\d.]+)\+/)[1]);
  assert.ok(Math.abs(mean/8192-unresolved)<.002);
});
