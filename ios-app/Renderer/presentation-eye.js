import { applyMotion, clamp, settleSeat, rejoinDuration, measuredEye as measured } from '../../web-dashboard/hologram/eye.js';

const poseLifetime = 420;
const axes = ['x','y','z'];

function fittedVelocity(frames,axis,age,seated) {
  const last=frames.at(-1);
  const count=frames.length;
  const span=last.time-frames[0].time;
  const interval=last.time-frames[count-2].time;
  let time=0,squares=0,cubes=0,fourths=0,distance=0,linear=0,quadratic=0,energy=0;
  for(const frame of frames) {
    const t=(frame.time-last.time)/span;
    const d=frame[axis]-last[axis];
    const t2=t*t;
    time+=t;
    squares+=t2;
    cubes+=t2*t;
    fourths+=t2*t2;
    distance+=d;
    linear+=t*d;
    quadratic+=t2*d;
    energy+=d*d;
  }
  const variance=squares-time*time/count;
  const cross=cubes-squares*time/count;
  const squaredVariance=fourths-squares*squares/count;
  linear-=time*distance/count;
  quadratic-=squares*distance/count;
  energy-=distance*distance/count;
  const trend=linear/variance;
  const bend=(quadratic-cross*trend)/Math.max(.0001,squaredVariance-cross*cross/variance);
  const slope=(linear-bend*cross)/variance;
  const jitter=Math.sqrt(Math.max(0,(energy-slope*linear-bend*quadratic)/(count-3)));
  const travel=Math.sqrt(Math.max(0,12*energy/count));
  const trust=clamp((travel-1.55-3.38*jitter)/(1.37+jitter*4),0,1);
  const noise=seated ? clamp((jitter-.5)*2,0,1)*clamp((9-travel)/4,0,1) : 0;
  const fit=clamp((span-47)/84,0,1)*(1-noise)/(1+.21*jitter*jitter);
  const speed=(trend+fit*(slope-trend))/span;
  const curve=fit*bend/(span*span);
  const future=Math.min(124,age+interval*.42+12);
  const velocity=(speed+future*curve)*.8;
  const raw=(last[axis]-frames[count-2][axis])/interval;
  if (Math.abs(raw)>1.15 || Math.abs(velocity)>1.15 || Math.abs(raw-velocity)>.27+jitter*.1) return 0;
  const stop=clamp((Math.abs(raw-speed)-.085-.065*jitter)*11,0,1);
  const mean=trend/span;
  const straight=clamp((.103-Math.abs(mean))*27,0,1)*clamp((3.7-Math.abs(bend))*.49,0,1);
  const glide=seated ? mean : mean*(1+clamp((age+interval*.24-35)/136,.11,.44));
  const confidence=clamp((Math.abs(trend)-.81-2*jitter)*.8,0,1);
  return (velocity*trust+(glide*confidence-velocity*trust)*straight)*(1-stop);
}

function estimate(frames, axis, age, seated) {
  const n = frames.length;
  if (n < 3) return 0;
  if(n>=5 && frames[n-1].time-frames[0].time>=86) return fittedVelocity(frames,axis,age,seated);
  const a = frames[n-3], b = frames[n-2], c = frames[n-1];
  const previous = (b[axis]-a[axis])/(b.time-a.time);
  const latest = (c[axis]-b[axis])/(c.time-b.time);
  if (Math.abs(latest)>1.15 || Math.abs(previous)>1.15) return 0;
  const recent = .43*previous+.57*latest;
  const speed = Math.abs(recent);
  const bound = Math.min(speed,1.25*Math.abs(latest),1.6*Math.abs(previous));
  return previous*latest>0 ? Math.sign(recent)*clamp((speed-.025)*18,0,1)*bound : 0;
}

function steadyInput(samples,axis,velocity,reading,momentum) {
  const n=samples.length;
  if(n<2) {
    momentum[axis]=0;
    return;
  }
  const c=samples[n-1], b=samples[n-2];
  const span=c.time-b.time;
  if(n>=3) {
    const step=Math.abs(c[axis]-b[axis]);
    const recent=Math.max(step,Math.abs(b[axis]-samples[n-3][axis]));
    const trust=clamp((recent-.19)*10,0,1);
    if (step<.001 || recent<.19) velocity[axis]=0;
    else if (Math.abs(velocity[axis])>.04) velocity[axis]*=trust;
  }
  let lo=samples[0][axis],hi=lo,path=0;
  for(let j=1;j<n-2;j++) {
    const v = samples[j][axis];
    lo=Math.min(lo,v);hi=Math.max(hi,v);
    path+=Math.abs(v-samples[j-1][axis]);
  }
  const spread=hi-lo;
  const directed=Math.max(0,spread-.55*Math.max(0,path-spread-.15*n));
  const certainty=clamp((directed-4.5)/3.2,0,1);
  momentum[axis]=Math.max(2*certainty,momentum[axis]-span/210);
  const strength=Math.min(1,momentum[axis]);
  if(strength===1) return;
  if(n>=3) {
    const a=samples[n-3];
    const step=b[axis]-a[axis], travel=c[axis]-a[axis];
    if(Math.abs(step)>Math.max(2.65,(b.time-a.time)*.1) && step*travel>0 && Math.abs(travel)>.78*Math.abs(step)) return;
  }
  const step=b[axis]-samples[0][axis];
  const motion=clamp((directed-.56)/1.1,0,1);
  const limit=(n>3 ? .84 : .42)+(strength+motion)*span*.25;
  const stable=clamp(b[axis],lo-limit,hi+limit);
  const measured=clamp(c[axis],stable-limit,stable+limit);
  const still=1-Math.max(motion,strength);
  reading[axis]=measured+((lo+hi)*.5-measured)*still*.35;
  const v=velocity[axis];
  const speed=step/Math.max(1,b.time-samples[0].time);
  const continuous=clamp((Math.abs(step)-.75)*1.15,0,1)*motion;
  const smoothed=v*speed>0 ? Math.sign(v)*Math.min(Math.abs(v),Math.abs(speed)*1.35)*continuous : 0;
  velocity[axis]=smoothed+(v-smoothed)*strength;
}
export function presentationEye() {
  let samples = [], delivered = 0, returning = null;
  const offset = {x:0,y:0,z:0};
  const velocity = {x:0,y:0,z:0};
  const momentum = {x:0,y:0,z:0};
  const reading = {x:0,y:0,z:0};
  const drift = {x:0,y:0,z:0};
  let valid = false, center = null, registering = false, blend = null;
  let absent = null, parked = null, displayedX = 0, previewed = false;
  function presented(current,previous) {
    if (!blend) return current;
    const t = blend.time / (blend.duration ?? 240);
    const next = t*t*(3-2*t);
    const p = blend[previous];
    return {x:p.x+(current.x-p.x)*next,y:p.y+(current.y-p.y)*next,z:p.z+(current.z-p.z)*next};
  }
  function reset(config) {
    registering = Boolean(measured(config) && (center || registering));
    if (blend && registering) {
      center = presented(center,'center');
      Object.assign(offset,presented(offset,'offset'));
    }
    blend = absent = returning = null;
    if (!registering) center = parked = null;
    if (!measured(config)) previewed = false;
    samples = [];
    valid = false;
    delivered = 0;
    for (const axis of axes) {
      velocity[axis] = drift[axis] = momentum[axis] = 0;
      if (!registering) offset[axis] = 0;
    }
  }
  return {
    reset,
    manual(config) {
      if (!center || !measured(config)) {
        if (center) reset();
        previewed = Boolean(measured(config));
        return;
      }
      if (!parked) {
        reset(config);
        parked={control:config.eyeX,x:displayedX};
      }
      if (config.eyeX!==parked.control || config.manualSide) {
        parked.control=parked.x=config.eyeX;
      }
      return {...applyMotion(config,offset,true),x:parked.x};
    },
    reference(config) { return center && measured(config) ? applyMotion(config,presented(center,'center'),true) : null; },
    capture: () => ({samples:[...samples],delivered,returning,offset:{...offset},velocity:{...velocity},reading:{...reading},momentum:{...momentum},drift:{...drift},valid,absent,center,registering,displayedX,previewed,parked:parked && {...parked},blend:blend && {...blend}}),
    restore(state) {
      ({samples,delivered,returning=null,valid,absent=null,center,registering,displayedX=0,previewed=false,parked=null,blend=null}=state);
      Object.assign(offset,state.offset);
      Object.assign(velocity,state.velocity);
      Object.assign(momentum,state.momentum??{x:0,y:0,z:0});
      const last=state.reading??samples.at(-1);
      if(last) for(const axis of axes) reading[axis]=last[axis];
      Object.assign(drift,state.drift??{x:0,y:0,z:0});
    },
    receive(sample, now) {
      const last = samples.at(-1);
      if (!sample.valid) {
        returning = null;
        samples.length = 0;
        valid = false;
        return;
      }
      const age = now-sample.time;
      if (!Number.isFinite(age) || age < -5 || age >= poseLifetime || !axes.every(k=>Number.isFinite(sample[k]))) return;
      if ((last && sample.time <= last.time) || (returning && sample.time <= returning.time)) return;
      if (last && (sample.time-last.time > 114 || sample.time-last.time < 6 ||
          now-delivered > 130 || Math.abs(age-(delivered-last.time)) > 50)) samples.length = 0;
      if (center && !registering && (!valid || absent || now-delivered>145)) {
        const from=presented(offset,'offset');
        const gap=Math.hypot(sample.x-from.x,sample.y-from.y,sample.z-from.z);
        if (gap>1.5) {
          const interval=returning && sample.time-returning.time;
          if (!returning || interval>114 || Math.hypot(sample.x-returning.x,sample.y-returning.y,sample.z-returning.z)>2+.6*interval) {
            returning=sample;
            samples.length=0;
            valid=false;
            return;
          }
          blend={time:0,duration:rejoinDuration(gap),center:presented(center,'center'),offset:{...from}};
          for(const axis of axes) { offset[axis]=sample[axis]; drift[axis]=0; }
        }
      }
      absent = returning = null;
      delivered = now;
      if (center && samples.length>=2) {
        const a=samples.at(-2), b=samples.at(-1);
        let adjusted;
        for(const axis of axes) {
          const d=b[axis]-a[axis], back=b[axis]-sample[axis];
          if (d*back>0 && Math.min(Math.abs(d),Math.abs(back))>1.45 && Math.abs(d-back)<.62*Math.abs(d)) {
            adjusted??={...b};
            adjusted[axis]=a[axis]+(sample[axis]-a[axis])*(b.time-a.time)/(sample.time-a.time);
          }
        }
        if(adjusted) samples[samples.length-1]=adjusted;
      }
      samples.push(sample);
      while (samples.length > 3 && sample.time-samples[0].time > 187) samples.shift();
      valid = true;
      for (const axis of axes) {
        reading[axis]=sample[axis];
        velocity[axis]=estimate(samples,axis,age,!!center);
        if(center) steadyInput(samples,axis,velocity,reading,momentum);
      }
    },
    sample(now, delta, config) {
      const latest = samples.at(-1);
      const age = latest ? Math.max(0,now-latest.time) : 0;
      const elapsed = Math.max(0,now-delivered);
      const live = valid && age < poseLifetime;
      const seated = measured(config);
      if (parked) {
        if (seated) offset.x=(parked.x-(config.eyeX ?? 0))*(config.mirror?-1:1);
        else reset();
        parked=null;
      }
      if (live && seated && (!center || registering)) {
        const first = samples.find(point=>now-point.time < poseLifetime);
        if (center ? registering : previewed) blend = {time:0,center:center ?? {x:0,y:0,z:0},offset:{...offset}};
        center = {x:0,y:first.y,z:first.z};
        offset.y = center.y;
        offset.z = center.z;
        if (blend) offset.x = first.x;
        registering = false;
      }
      previewed = seated && !center;
      const lag = live ? delivered-latest.time : 0;
      if (delta > 85) for (const axis of axes) velocity[axis] = 0;
      const intervals = Math.min(2,samples.length-1);
      const observed = intervals < 1 ? 0 : (latest.time-samples.at(-1-intervals).time)/intervals;
      const period = observed < 24 ? 1000/60 : 1000/30;
      const deliveryJitter = 48;
      const presentationLead = 36;
      const hold = 2*period + deliveryJitter + presentationLead;
      const hidden = seated && center && !registering && (!live || elapsed>=hold);
      if(hidden) {
        if(blend?.duration) {
          Object.assign(offset,presented(offset,'offset'));
          blend=null;
        }
        absent ??= {...offset};
        const ease=settleSeat(elapsed);
        for(const axis of axes) {
          offset[axis]=absent[axis]+(center[axis]-absent[axis])*ease;
          drift[axis]=0;
        }
      }
      const holdPose=hidden || (registering && !live);
      const lead = seated ? Math.min(age+12,153)*clamp((212-lag)/72,0,1) :
          Math.min(78,age)*clamp((150-lag)/32,0,1)*clamp((hold+30-elapsed)/30,0,1);
      for (const axis of axes) {
        const speed = velocity[axis];
        if (holdPose) continue;
        const rest = seated && center ? center[axis] : 0;
        const target = live ? reading[axis]+clamp(speed*lead,-20,20) : rest;
        const error = target-offset[axis];
        const motion = clamp(Math.max((Math.abs(error)-.5)/4, (Math.abs(speed)-.02)/.15),0,1);
        const dt=clamp(delta,0,seated && delta>85 ? 1000/60 : 60);
        if (seated && live) {
          const k=(1+2.12*motion)/27;
          const follow=clamp(speed*.48,-.21,.21);
          const approach=(drift[axis]-follow)-k*error;
          const decay=Math.exp(-k*dt);
          const step=follow*dt+error*(1-decay)+approach*dt*decay;
          drift[axis]=clamp(follow+(drift[axis]-follow-k*approach*dt)*decay,-.46,.46);
          offset[axis]+=clamp(step,-dt*.54,dt*.54);
        } else {
          drift[axis]=0;
          const tau=live?34/(1+5.8*motion):170;
          offset[axis]+=error*(1-Math.exp(-dt/tau));
        }
      }
      if (blend && (!holdPose || hidden && (elapsed>1250 || live && !blend.duration))) {
        blend.time += clamp(delta,0,40);
        if (blend.time >= (blend.duration ?? 240)) blend = null;
      }
      const eye=applyMotion(config,presented(offset,'offset'),true);
      displayedX=eye.x;
      return {eye,valid:live,age:latest ? age:null};
    },
  };
}
