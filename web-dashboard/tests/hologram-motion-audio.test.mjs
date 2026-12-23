import test from 'node:test';
import assert from 'node:assert/strict';
import { MathUtils } from 'three';
import { worlds } from '../hologram/landscape-worlds.js';

import { routes } from '../hologram/worlds/traffic-routes.js';
import { nozzles } from '../hologram/worlds/fountain-show.js';

function take(kind,project=(x,z)=>x) {
  const voices = [];
  const events = [];
  function voice(name,fallback) {
    const item = {name};
    voices.push(item);
    return (gain,pan = fallback) => {
      item.gain = gain;
      item.pan = pan;
    };
  }
  const update = worlds[kind](voice,(...event)=>events.push(event),project,voice);
  return {
    events,
    at(seconds, live=1, projection, start=seconds, levels) {
      events.length=0;
      update(seconds,live,0,start,projection,levels);
    },
    channel(name,index=0) {
      return voices.filter(row=>row.name===name)[index];
    },
  };
}

function close(actual,expected,at,epsilon=1e-9) {
  assert.ok(Math.abs(actual-expected)<=epsilon, at+' s, got '+actual+', expected '+expected);
}

test('the feathers follow the acceleration and release of both flight strokes', () => {
  const mix=take('stack');
  for (const [center,width,intensity] of [[.30,.14,1],[.721,.058,.60]]) {
    for (const offset of [-1.1,-.75,-.5,-.32,0,.22,.5,.75,1.1]) {
      const t=66*(center+width*offset);
      const sweep=MathUtils.smootherstep(1-Math.abs(offset),0,1);
      const beat=.5+.5*Math.sin(174*2*Math.PI*t/66-.45);
      for (const clock of [t,t+66,t+132]) {
        mix.at(clock,1,[0,0,-.41]);
        const feathers=mix.channel('feathers');
        close(feathers.pan,-.41,clock);
        close(feathers.gain,.082*intensity*sweep*beat*beat,clock);
      }
      mix.at(t,0);
      assert.equal(mix.channel('feathers').gain,0);
    }
  }
});

test('both winches follow their actual jib pivots and swinging loads without a projected position', () => {
  const sides=[take('beams',x=>x),take('beams',(_,z)=>z)];
  for (const [i,period,offset,base,yaw] of [[0,17.9,.02,-24.7,-.62],[1,19.7,.39,24.7,Math.PI+.29]]) {
    for (const u of [.215,.325,.38,.42,.63,.68,.785,.84,.855,.91,.97,.09]) {
      const t=(1+u-offset)*period;
      const glide=(a,b)=>MathUtils.smootherstep(u,a,b);
      const lift=2.3+5*glide(.13,.27)-2.95*glide(.26,.4)+2.95*glide(.63,.77)-5*glide(.72,.86);
      const elapsed=end=>MathUtils.euclideanModulo(u-end,1)*period;
      const kick=end=>Math.exp(-3*elapsed(end))*Math.sin(5*elapsed(end));
      const ring=end=>Math.exp(-2.4*elapsed(end))*Math.sin(3.9*elapsed(end))*(1-Math.exp(-6*elapsed(end)));
      const reach=p=>11.43-6.7*(MathUtils.smootherstep(p,.16,.38)-MathUtils.smootherstep(p,.62,.84));
      const step=1e-6;
      const acceleration=(reach(u+step)+reach(u-step)-2*reach(u))/(step*period)**2;
      const drop=9.41-lift-.06*(kick(.4)+kick(.86));
      const along=reach(u)+drop*(-.038*acceleration-.045*ring(.38)+.045*ring(.84));
      const angle=yaw+.005*Math.sin(u*Math.PI*2);
      const expected=[base+along*Math.cos(angle),-29.87-along*Math.sin(angle)];
      for (const [axis,sound] of sides.entries()) {
        sound.at(t);
        close(sound.channel('winch',i).pan,expected[axis]/51,t,2e-7);
        sound.at(t,1,[0,0,-.47,.26]);
        close(sound.channel('winch',i).pan,i ? .26 : -.47,t);
        sound.at(t,0);
        assert.equal(sound.channel('winch',i).gain,0);
      }
    }
  }
});

test('a car crossing stays attached to its tyre sound when a route is retimed',t=>{
  const lead=routes[0][3];
  const original=lead[0];
  const mix=take('skyline');
  t.after(()=>{lead[0]=original});
  for(const offset of [0,.86,.31,-.84]) {
    lead[0]=original+offset;
    const center=lead[0]-31.5/5+24;
    for (const dt of [0,.124,-.124,.278]) {
      mix.at(center+dt);
      const sound=mix.channel('tyreSpray');
      close(sound.gain,.168/(1+2.2*dt*dt),center+dt);
      close(sound.pan,dt*1.54*.33,center+dt);
    }
    mix.at(center,0);
    assert.equal(mix.channel('tyreSpray').gain,0);
  }
});

test('pilot hull panning uses the actual turning circle even without a projected anchor',()=>{
  const mix=take('heat');
  for(const t of [0,3.7,12.18,26.5,39.18,57.22,99,118.33,144,184,299,444,690.35]) {
    const bearing=4.16+t*.019*1.91;
    mix.at(t);
    close(mix.channel('pilotHull').pan,49.5/51*Math.sin(bearing),t);
    mix.at(t,1,[0,0,.264]);
    close(mix.channel('pilotHull').pan,.264,t);
    mix.at(t,0);
    assert.equal(mix.channel('pilotHull').gain,0);
  }
});

test('the pilot hull is as loud as the boat is near, wherever the scene has it sail',()=>{
  const mix=take('heat'),loudness=(t,depth)=>{
    mix.at(t,1,[0,0,.264],t,[0,0,depth]);
    return mix.channel('pilotHull').gain;
  };
  for (const t of [0,26.5,99,184,444]) {
    const depths=[-1,-.6,-.2,.2,.6,.97],heard=depths.map(depth=>loudness(t,depth)),full=.163+.038*Math.sin(t*2.12);
    heard.forEach((gain,i)=>close(gain,full*(.22+.78*ramp(depths[i],-.89,.98)),t));
    close(loudness(t,-Math.cos(4.16+t*.019*1.91)*49.5/51),loudness(t),t);
  }
});

function ramp(t,a,b) {
  return MathUtils.smoothstep(t,a,b);
}

test('both nozzle rings follow twelve real pressure waves during wet and paused shots',()=>{
  const mix=take('skyline');
  assert.equal(nozzles.length,12);
  for(let frame=0;frame<=1200;frame++) {
    const t=frame/120;
    let jets=0;
    for(const n of nozzles) {
      const pressure=n.inner ? .9+.1*Math.sin(.5*t+1) : .66+.34*Math.sin(.8*t-.7853982*n.seed);
      const age=MathUtils.euclideanModulo(t+n.advance-n.flight,3.2);
      jets+=pressure*ramp(age,0,.16)*Math.exp(-Math.max(0,age-.16)/.46);
    }
    mix.at(t);
    close(mix.channel('fountain').gain,.032+.019*jets,t);
    mix.at(t,0);
    assert.equal(mix.channel('fountain').gain,0);
  }
});

test('cabin wind and rotor position stay in phase at both ends and across late loops',()=>{
  const mix=take('ribbon');
  for (const t of [0,.05,.1,.84,1.66,2.52,4,7.49,8.6,8.71,15.38,24,29.78,32.5,41.999,42,42.001,44.78,49,51.328,87,98,306,427,505.46]) {
    const a=(t/42-.18)*2*Math.PI;
    const phase=.097*2*Math.PI+a-.59*Math.sin(a)-.142*Math.sin(2*a)-.027*Math.sin(3*a);
    const expected=.94*Math.sin(phase-.315);
    const wind=Math.abs(MathUtils.euclideanModulo(t+4.3,8.6)-4.3);
    mix.at(t);
    close(mix.channel('rotor').pan,expected,t);
    close(mix.channel('glacierCreak').gain,.178+.038*(1-ramp(wind,.05,1.68)),t);
    mix.at(t,1,[0,0,-.35]);
    close(mix.channel('rotor').pan,-.35,t);
    mix.at(t,0);
    close(mix.channel('rotor').gain,0,t);
    close(mix.channel('glacierCreak').gain,.178,t);
  }
});

test('two ocean surges share the foam onset, contact position and late decay',()=>{
  const mix=take('heat');
  const intensity=(age,up,down)=>ramp(age,0,up)*Math.exp(-Math.max(0,age-up)/down);
  for(const offset of [-1,1.65]) for(const delay of [-.025,.002,.122,.34,.56,1.67,2,2.76]) {
    const t=30*5.6+offset+delay;
    const age=v=>MathUtils.euclideanModulo(v+2.8,5.6)-2.8;
    const crash=dt=>intensity(age(t+1)-dt,.128,.43)+.68*intensity(age(t-1.65)-dt,.128,.43);
    const spray=dt=>intensity(age(t+1)-dt,.11,.39)+.68*intensity(age(t-1.65)-dt,.11,.39);
    mix.at(t,1,[-.562]);
    close(mix.channel('breakerCrash').pan,-.562,t);
    close(mix.channel('breakerCrash').gain,.294*crash(0)+.089*spray(.29),t);
    mix.at(t,0);
    close(mix.channel('breakerCrash').gain,0,t);
  }
});
