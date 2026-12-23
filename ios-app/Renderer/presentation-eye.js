import { applyMotion, limitOffset, clamp, displayWindow, settleSeat, rejoinDuration, measuredEye as measured } from '../../web-dashboard/hologram/eye.js';
import { windowEye } from '../../web-dashboard/hologram/window-eye.js';

const poseLifetime = 420;
const sampleMargin = .84;
const axes = ['x','y','z'];
const measuredWindow = 187;
const fitWindow = 240;
const taperSpan = 55;
const evalShift = 13.3;
const coastKnee = 45;
const coastTail = 45;

const powerAfterOneTimeConstant=1-Math.exp(-1);
const powerAfterTwoTimeConstants=1-Math.exp(-2);

function fittedVelocity(frames,start,axis,age,seated,power) {
  const count=frames.length-start;
  const last=frames.at(-1);
  const first=frames[start];
  const span=last.time-first.time;
  const interval=last.time-frames[frames.length-2].time;
  let time=0,squares=0,cubes=0,fourths=0,distance=0,linear=0,quadratic=0,energy=0;
  let opening=first;
  for(let i=start;i<frames.length;i++) {
    const frame=frames[i];
    const t=(frame.time-last.time)/span;
    if(t<=-.75) opening=frame;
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
  const raw=(last[axis]-frames[frames.length-2][axis])/interval;
  if (Math.abs(raw)>1.15 || Math.abs(velocity)>1.15 || Math.abs(raw-velocity)>.27+jitter*.1) return 0;
  const stop=clamp((Math.abs(raw-speed)-.085-.065*jitter)*11,0,1);
  const mean=trend/span;
  const straight=clamp((.103-Math.abs(mean))*27,0,1)*clamp((3.7-Math.abs(bend))*.49,0,1);
  const glide=seated ? mean : mean*(1+clamp((age+interval*.24-35)/136,.11,.44));
  const confidence=clamp((Math.abs(trend)-.81-2*jitter)*.8,0,1);
  const prediction=(velocity*trust+(glide*confidence-velocity*trust)*straight)*(1-stop);
  if (!seated || !prediction) return prediction;
  const sign=Math.sign(prediction);
  const mismatch=clamp(2*jitter/sampleMargin-1,0,1);
  const delayed = clamp((future/span-.55)/.15,0,1);
  const ongoing = smoothFraction((power-powerAfterOneTimeConstant)/(powerAfterTwoTimeConstants-powerAfterOneTimeConstant));
  const brake=clamp((Math.abs(mean)-.08)/.08,0,1);
  if (sign*mean<0) {
    const verified=Math.max(0,sign*raw);
    const velocityError=sign*(slope/span-raw);
    const unsupported=clamp(brake+mismatch+Math.max(0,velocityError*interval/sampleMargin-.5),0,1);
    const projected = prediction + unsupported*(sign*Math.min(Math.abs(prediction),2*verified)-prediction);
    const reach = sign*(last[axis]-frames[frames.length-3][axis]);
    const evidence = clamp(reach/sampleMargin-(2-ongoing),0,1);
    return projected*(evidence+(1-evidence)*ongoing*delayed);
  }
  if (!brake) return prediction;
  const oldest=frames[frames.length-4],a=frames[frames.length-3],b=frames[frames.length-2];
  const prior=(b[axis]-a[axis])/(b.time-a.time);
  const previous=(a[axis]-oldest[axis])/(a.time-oldest.time);
  const slowing=clamp((Math.max(sign*prior,sign*previous-sampleMargin/interval)-sign*raw)*span,0,1);
  const earlyTravel=sign*(opening[axis]-first[axis]);
  const underway=clamp(Math.max(earlyTravel/sampleMargin-1,sign*(previous-prior)*span),0,1);
  const expected=(slope-interval*bend/span)/span;
  const excess=sign*(expected-raw);
  const correction=underway*slowing*mismatch*excess*(1+2*future/(last.time-oldest.time));
  const local = sign*(last[axis]-a[axis])/(last.time-a.time);
  const progress = clamp((sign*(raw-prior)*interval/sampleMargin-0.18)*2,0,1);
  const witnessed = Math.max(0, sign*raw*0.25+local*0.75);
  const limit = Math.max(0,Math.abs(prediction)-0.9*witnessed);
  const trustLocal = (1-progress)*clamp((Math.abs(mean)-.06)/.05,0,1)*clamp((.85-future/span)/0.3,0,1);
  const slowingRatio = clamp(1-witnessed/Math.abs(mean),0,1);
  const deceleration = delayed*(1-ongoing)*slowingRatio*Math.abs(prediction);
  return sign*Math.max(0,Math.abs(prediction)-Math.max(limit*trustLocal,brake*correction,deceleration));
}

function estimate(frames, start, axis, age, seated, power) {
  const n = frames.length;
  const count = n - start;
  if (count < 3) return 0;
  if(count>=5 && frames[n-1].time-frames[start].time>=86) return fittedVelocity(frames,start,axis,age,seated,power);
  const a = frames[n-3], b = frames[n-2], c = frames[n-1];
  const previous = (b[axis]-a[axis])/(b.time-a.time);
  const latest = (c[axis]-b[axis])/(c.time-b.time);
  if (Math.abs(latest)>1.15 || Math.abs(previous)>1.15) return 0;
  const recent = .43*previous+.57*latest;
  const speed = Math.abs(recent);
  const bound = Math.min(speed,1.25*Math.abs(latest),1.6*Math.abs(previous));
  return previous*latest>0 ? Math.sign(recent)*clamp((speed-.025)*18,0,1)*bound : 0;
}

function unconfirmedStep(span) {
  return Math.max(2.65,span*.1);
}

function steadyInput(samples,start,axis,velocity,reading,momentum,even) {
  const n=samples.length;
  const count=n-start;
  if(count<2) {
    momentum[axis]=0;
    momentum[axis+'Center']=samples[n-1][axis];
    momentum[axis+'Pace']=0;
    momentum[axis+'Power']=0;
    return;
  }
  const c=samples[n-1], b=samples[n-2];
  const span=c.time-b.time;
  const prior=count>=3 ? b[axis]-samples[n-3][axis] : 0;
  const margin=count>3 ? sampleMargin : sampleMargin/2;
  const change=c[axis]-b[axis];
  const expected=count>=3 ? prior*span/(b.time-samples[n-3].time) : 0;
  const key=axis+'Center';
  const history=count<4 ? b[axis] : momentum[key]??b[axis];
  const center=history+(b[axis]-history)*(1-Math.exp(-span/100));
  momentum[key]=center;
  const trend=axis+'Pace', variance=axis+'Power';
  const fade=Math.exp(-span/540);
  const pace=momentum[trend]??0, power=momentum[variance]??0;
  const error=clamp((b[axis]-history)/margin,-1,1);
  const uncertainty=pace/Math.max(.04,power);
  momentum[trend]=fade*pace+(1-fade)*Math.min(1,(prior/margin)**2);
  momentum[variance]=fade*power+(1-fade)*error*error;
  const support=margin+Math.max(0,Math.sign(change)*expected);
  if(count>=3) {
    const step=Math.abs(change);
    const recent=Math.max(step,Math.abs(prior));
    const trust=clamp((recent-.19)*10,0,1);
    if (step<.001 || recent<.19) velocity[axis]=0;
    else if (Math.abs(velocity[axis])>.04) velocity[axis]*=trust;
  }
  let lo=samples[start][axis],hi=lo,path=0;
  for(let j=start+1;j<n-2;j++) {
    const v = samples[j][axis];
    lo=Math.min(lo,v);hi=Math.max(hi,v);
    path+=Math.abs(v-samples[j-1][axis]);
  }
  const spread=hi-lo;
  const directed=Math.max(0,spread-.55*Math.max(0,path-spread-.15*count));
  const certainty=clamp((directed-4.5)/3.2,0,1);
  momentum[axis]=Math.max(2*certainty,momentum[axis]-span/210);
  const strength=Math.min(1,momentum[axis]);
  if (Math.abs(change)>support && (c[axis]<lo-margin || c[axis]>hi+margin)) {
    const unconfirmed=Math.abs(change)-support>unconfirmedStep(span);
    if (unconfirmed || strength<1) {
      const allowed=unconfirmed ? Math.max(margin,support-margin) : support;
      const carried=even && b.held?.[axis] && Math.sign(b[axis]-b.supported[axis])===Math.sign(change) ? b.supported[axis]-b[axis] : 0;
      reading[axis]=b[axis]+carried+Math.sign(change)*allowed;
      if (c.cushion) { (c.supported??={})[axis]=reading[axis]; if (even) (c.held??={})[axis]=true; }
      if (unconfirmed) velocity[axis]=0;
    }
  }
  if (even && c.cushion && !c.held?.[axis] && b.supported?.[axis] !== undefined) {
    const behind = b.supported[axis] - b[axis];
    const gap = b.supported[axis] - c[axis];
    const remaining = (behind < 0 ? clamp(gap, behind, 0) : clamp(gap, 0, behind)) * Math.exp(-span / 60);
    if (Math.abs(remaining) > .005) (c.supported ??= {})[axis] = c[axis] + remaining;
  }
  if(strength===1) return;
  if(count>=3) {
    const a=samples[n-3];
    const travel=c[axis]-a[axis];
    if(Math.abs(prior)>unconfirmedStep(b.time-a.time) && prior*travel>0 && Math.abs(travel)>.78*Math.abs(prior)) return;
  }
  const value=reading[axis];
  const step=b[axis]-samples[start][axis];
  const motion=clamp((directed-.56)/1.1,0,1);
  const limit=margin+(strength+motion)*span*.25;
  const stable=clamp(b[axis],lo-limit,hi+limit);
  const measured=clamp(reading[axis],stable-limit,stable+limit);
  const still=1-Math.max(motion,strength);
  reading[axis]=measured+((lo+hi)*.5-measured)*still*.35;
  const v=velocity[axis];
  const speed=step/Math.max(1,b.time-samples[start].time);
  const continuous=clamp((Math.abs(step)-.75)*1.15,0,1)*motion;
  const smoothed=v*speed>0 ? Math.sign(v)*Math.min(Math.abs(v),Math.abs(speed)*1.35)*continuous : 0;
  velocity[axis]=smoothed+(v-smoothed)*strength;
  if(prior*change>0 && Math.abs(change)<=support+unconfirmedStep(span)){
    const reach=Math.min(Math.abs(expected),Math.abs(change));
    const displacement=Math.sign(change)*(b[axis]-history);
    const confidence=clamp((power-0.16)/0.12,0,1)*clamp((1-uncertainty)/.32,0,1);
    const established=clamp((Math.max(displacement,reach*.81)-1+0.33*confidence)/.14,0,1);
    const onset=(1-clamp((directed-1)/2,0,1))*clamp((Math.abs(change)-Math.abs(expected)*1.1)/margin,0,1);
    const consistent=clamp((displacement-.64*margin)/.16,0,1)*clamp((reach/margin-.35)/.22,0,1);
    const impulse=clamp((Math.abs(change)/margin-1.65)*1.45,0,1);
    const proof=onset*established*consistent*(1-strength)*impulse;
    const rate=Math.sign(change)*Math.min(Math.abs(change),Math.abs(expected)*3.3)/span;
    reading[axis]+=(value-reading[axis])*proof;
    velocity[axis]+=(rate*1.45-velocity[axis])*proof;
  }
}

function smoothFraction(t) {
  const a = clamp(t, 0, 1);
  return a*a*(3-2*a);
}

const restWindow = 300;
const recentWindow = 110;
const quietMillimeters = 6.5;
const blendMillimeters = 2;
const restRange = 2*quietMillimeters+blendMillimeters;
const sideResponse = {near:.25,far:.8,radius:quietMillimeters,transition:1.5};
const depthResponse = {near:.22,far:.675,radius:5,transition:1.5,approach:1.38,follow:1.5};

function beyondRest(delta, radius, transition) {
  const outside = Math.max(0,Math.abs(delta)-radius);
  return outside >= transition ? outside-transition/2 : outside*outside/(2*transition);
}

function headPaceScale(samples, moves, limit) {
  const latest = samples.at(-1), before = samples.at(-2);
  const head = latest.raw ?? latest, prior = before.raw ?? before;
  const along = axes.reduce((sum, axis) => sum + (moves[axis] ?? 0) * (head[axis] - prior[axis]), 0);
  if (along <= 0) return 1;
  let pace = 0;
  for (let i = 1; i < samples.length; i++) {
    const a = samples[i-1].raw ?? samples[i-1], b = samples[i].raw ?? samples[i];
    pace = Math.max(pace, Math.hypot(b.x - a.x, b.y - a.y, b.z - a.z) / (b.time - a.time));
  }
  return Math.min(1, limit * pace / Math.hypot(...axes.map(axis => moves[axis] ?? 0)));
}

function quietReadings(sample, trail, age) {
  const rx = sample.x, ry = sample.y, rz = sample.z;
  let minX = rx, maxX = rx, sumX = rx, rMinX = rx, rMaxX = rx, prevX = rx, pathX = 0;
  let minY = ry, maxY = ry, sumY = ry, rMinY = ry, rMaxY = ry, prevY = ry, pathY = 0;
  let minZ = rz, maxZ = rz, sumZ = rz, rMinZ = rz, rMaxZ = rz, prevZ = rz, pathZ = 0;
  let weight = 1, crossed = false;
  for (let i = trail.length - 1; i >= 0; i--) {
    const frame = trail[i];
    const elapsed = sample.time - frame.time;
    const next = i + 1 < trail.length ? trail[i + 1] : sample;
    const invSpan = 1 / Math.max(1e-6, next.time - frame.time);
    let vx = frame.x, vy = frame.y, vz = frame.z;
    if (elapsed > restWindow) {
      const f = (elapsed - restWindow) * invSpan;
      vx += (next.x - vx) * f;
      vy += (next.y - vy) * f;
      vz += (next.z - vz) * f;
    }
    pathX += Math.abs(vx - prevX); prevX = vx;
    pathY += Math.abs(vy - prevY); prevY = vy;
    pathZ += Math.abs(vz - prevZ); prevZ = vz;
    if (vx < minX) minX = vx; if (vx > maxX) maxX = vx;
    if (vy < minY) minY = vy; if (vy > maxY) maxY = vy;
    if (vz < minZ) minZ = vz; if (vz > maxZ) maxZ = vz;
    if (elapsed <= recentWindow) {
      const w = elapsed <= 80 ? 1 : (recentWindow - elapsed) / 30;
      if (vx < rMinX) rMinX = vx; if (vx > rMaxX) rMaxX = vx;
      if (vy < rMinY) rMinY = vy; if (vy > rMaxY) rMaxY = vy;
      if (vz < rMinZ) rMinZ = vz; if (vz > rMaxZ) rMaxZ = vz;
      sumX += vx * w; sumY += vy * w; sumZ += vz * w;
      weight += w;
    } else if (!crossed) {
      crossed = true;
      const f = (elapsed - recentWindow) * invSpan;
      const ex = frame.x + (next.x - frame.x) * f;
      const ey = frame.y + (next.y - frame.y) * f;
      const ez = frame.z + (next.z - frame.z) * f;
      if (ex < rMinX) rMinX = ex; if (ex > rMaxX) rMaxX = ex;
      if (ey < rMinY) rMinY = ey; if (ey > rMaxY) rMaxY = ey;
      if (ez < rMinZ) rMinZ = ez; if (ez > rMaxZ) rMaxZ = ez;
    }
  }
  const recentSpan = Math.max(rMaxX - rMinX, rMaxY - rMinY, rMaxZ - rMinZ);
  const quiet = smoothFraction((3.5 - recentSpan) / 2.25);
  const past = trail.at(-1), prior = trail.at(-2), first = trail.at(-3);
  const invW = 1 / weight;
  function build(axis, raw, sum, min, max, prev, path) {
    let follow = 0;
    if (first) {
      const step = raw - past[axis];
      const period = sample.time - past.time;
      const last = (past[axis] - prior[axis]) * period / (past.time - prior.time);
      const sustained = Math.min(Math.abs(last), Math.abs(step));
      const earlier = (prior[axis] - first[axis]) * period / (prior.time - first.time);
      const support = step * last > 0 && step * earlier > 0 ? smoothFraction(sustained / (period * .003)) : 0;
      const rising = smoothFraction((Math.abs(step) - .65 * Math.abs(last)) / Math.max(.025, .45 * Math.abs(last)));
      const noise = Math.abs(step - 2 * last + earlier);
      const confidence = 1 - smoothFraction((noise - .1 - Math.abs(step) * .22) / (.16 + Math.abs(step) * .2));
      const delay = smoothFraction((age + period - 80) / 50);
      const divergence = smoothFraction((Math.abs(step) - 3 * Math.abs(last) - sampleMargin) / sampleMargin);
      const aligned = Math.abs(raw - prev);
      const drift = smoothFraction((2 * aligned - path) / Math.max(.12, aligned));
      follow = support * delay * drift * (1 - divergence) * rising * confidence;
    }
    const spread = max - min;
    follow *= smoothFraction((2 * restRange - spread) / restRange);
    const mean = raw + (sum * invW - raw) * quiet * (1 - follow);
    const settled = spread < 1.2 && (spread < .2 || path > 2.25 * spread) && Math.abs(raw - prev) <= .04 + .25 * spread;
    return { mean, settled, follow, spread };
  }
  return {
    x: build('x', rx, sumX, minX, maxX, prevX, pathX),
    y: build('y', ry, sumY, minY, maxY, prevY, pathY),
    z: build('z', rz, sumZ, minZ, maxZ, prevZ, pathZ),
  };
}

function pathMotion(means,anchor,resting) {
  const {x,y,z}=means;
  const motion=Math.max(Math.abs(x.mean-(resting.x?.raw??anchor.x)),Math.abs(y.mean-(resting.y?.raw??anchor.y)),Math.abs(z.mean-(resting.z?.raw??anchor.z)));
  const range=Math.hypot(x.mean-anchor.x,y.mean-anchor.y,z.mean-anchor.z);
  const {radius,transition,approach,follow}=depthResponse;
  return {
    range, motion, travel:motion ? follow*beyondRest(motion,quietMillimeters/2,transition)/motion : 0,
    gain:range ? Math.min(approach*beyondRest(range,radius,blendMillimeters)/range,1) : 0,
  };
}

function gentlePosition(axis, reading, anchor, resting, config, ready, path) {
  const depthRule=config.evenTravel||axis!=='x';
  const {mean,settled} = reading;
  const origin = anchor[axis];
  const previous = resting[axis];
  const base = previous?.raw ?? origin;
  const start = previous?.lean ?? 0;
  const delta = mean-base;
  const {near,far} = depthRule ? depthResponse : sideResponse;
  const {radius,transition} = sideResponse;
  const shift = mean-origin;
  const travel = path.motion ? (depthRule ? path.travel : 1.1*beyondRest(path.motion,quietMillimeters/2,transition)/path.motion)*Math.abs(delta) : 0;
  const span=path.range;
  const progress=span?shift/span:0;
  const end = depthRule ? shift*path.gain : progress*Math.min(beyondRest(span,radius,blendMillimeters),1.25*Math.max(0,span-10.75));
  const sign = Math.sign(delta);
  const following = start + sign*clamp(sign*(end-start),0,travel);
  const distance = Math.abs(shift);
  const low = Math.abs(progress)*Math.max(0,(span-restRange+quietMillimeters/2)*0.77);
  const high = depthRule ? distance*depthResponse.follow : Math.max(distance*(1-near),distance-radius/2*Math.abs(progress));
  let lean = Math.sign(shift)*clamp(Math.sign(shift)*following,low,high);
  if (ready && settled && (!previous || reading.spread<.2 || travel>0) && Math.abs(delta) >= .75) {
    resting[axis] = {raw:mean, lean:following};
  }
  if (config.evenTravel) {
    const position = origin + near*shift + (far-near)*lean;
    const view = position - origin;
    const room = Math.max(0, view < 0 ? origin-limitOffset(config,axis,-Infinity) : limitOffset(config,axis,Infinity)-origin);
    const band = Math.min(room, 2*quietMillimeters);
    return position - Math.sign(view)*beyondRest(view,room-band,2*band);
  }
  if (depthRule && lean) {
    const knee = .5;
    const reach = Math.abs(limitOffset(config,axis,origin+lean/knee)-origin);
    lean -= Math.sign(lean)*beyondRest(lean,knee*reach,2*knee*reach);
  }
  return origin + near*shift + (far-near)*lean;
}

function fittedMotion(samples, head, even) {
  const n = samples.length, tail = samples[0];
  const span = head.time - tail.time;
  if (n < 4 || span < 75 || tail.cushion !== 1) return;
  const W = Math.max(fitWindow, span + 1);
  const invW = 1 / W;
  const hx = head.supported?.x ?? head.x;
  const hy = head.supported?.y ?? head.y;
  const hz = head.supported?.z ?? head.z;
  let s0 = 0, s1 = 0, s2 = 0, s3 = 0, s4 = 0, wSq = 0;
  let d0x = 0, d1x = 0, d2x = 0, enx = 0;
  let d0y = 0, d1y = 0, d2y = 0, eny = 0;
  let d0z = 0, d1z = 0, d2z = 0, enz = 0;
  const midTime = head.time - span * 0.5;
  const recentTime = head.time - Math.min(68, span * 0.45);
  const stepTime = head.time - Math.min(26, span * 0.3);
  let midIdx = 0, recentIdx = 0, stepIdx = 0;
  for (let i = 0; i < n; i++) {
    const s = samples[i];
    if (s.time <= midTime) midIdx = i;
    if (s.time <= recentTime) recentIdx = i;
    if (s.time <= stepTime) stepIdx = i;
    const age = head.time - s.time;
    const taper = age <= W - taperSpan ? 1 : clamp((W - age) / taperSpan, 0, 1);
    const dt = i === 0 ? samples[1].time - s.time
      : i === n - 1 ? s.time - samples[n - 2].time
      : 0.5 * (samples[i + 1].time - samples[i - 1].time);
    const w = clamp(dt, 8, 60) * taper * taper * (3 - 2 * taper);
    if (w <= 0) continue;
    const u = -age * invW;
    const u2 = u * u;
    const wu = w * u;
    const wu2 = w * u2;
    s0 += w; s1 += wu; s2 += wu2; s3 += wu2 * u; s4 += wu2 * u2;
    wSq += w * w;
    const dx = (s.supported?.x ?? s.x) - hx;
    const dy = (s.supported?.y ?? s.y) - hy;
    const dz = (s.supported?.z ?? s.z) - hz;
    d0x += w * dx; d1x += wu * dx; d2x += wu2 * dx; enx += w * dx * dx;
    d0y += w * dy; d1y += wu * dy; d2y += wu2 * dy; eny += w * dy * dy;
    d0z += w * dz; d1z += wu * dz; d2z += wu2 * dz; enz += w * dz * dz;
  }
  if (s0 <= 0) return;
  const m1 = s1 / s0;
  const v11 = s2 - s1 * m1;
  if (v11 < 1e-6) return;
  const v12 = s3 - s2 * m1;
  const v22 = s4 - s2 * s2 / s0;
  const qDen = v22 - v12 * v12 / v11;
  const useQuad = n >= 5 && qDen > 1e-5;
  const qRatio = v12 / v11;
  const m2 = s2 / s0;
  const r1x = d1x - d0x * m1, r1y = d1y - d0y * m1, r1z = d1z - d0z * m1;
  const varX = Math.max(0, enx - d0x * d0x / s0);
  const varY = Math.max(0, eny - d0y * d0y / s0);
  const varZ = Math.max(0, enz - d0z * d0z / s0);
  const totVar = varX + varY + varZ;
  let sseX = Math.max(0, varX - (r1x * r1x) / v11);
  let sseY = Math.max(0, varY - (r1y * r1y) / v11);
  let sseZ = Math.max(0, varZ - (r1z * r1z) / v11);
  let c2rx = 0, c2ry = 0, c2rz = 0;
  if (useQuad) {
    const ox = d2x - d0x * m2 - qRatio * r1x;
    const oy = d2y - d0y * m2 - qRatio * r1y;
    const oz = d2z - d0z * m2 - qRatio * r1z;
    c2rx = ox / qDen; c2ry = oy / qDen; c2rz = oz / qDen;
    sseX = Math.max(0, sseX - c2rx * ox);
    sseY = Math.max(0, sseY - c2ry * oy);
    sseZ = Math.max(0, sseZ - c2rz * oz);
  }
  const nEff = (s0 * s0) / Math.max(1e-9, wSq);
  const dof = Math.max(1, nEff - 3);
  const varQ = (sseX + sseY + sseZ) / s0;
  const error = Math.sqrt(varQ);
  const rMag = Math.hypot(r1x, r1y, r1z);
  const invR = rMag > 1e-6 ? 1 / rMag : 0;
  const vhx = r1x * invR, vhy = r1y * invR, vhz = r1z * invR;
  const parScalar = invR ? c2rx * vhx + c2ry * vhy + c2rz * vhz : 0;
  const parKeep = parScalar < 0 ? parScalar : 0;
  const parDrop = parScalar > 0 ? parScalar : 0;
  const accelNorm = useQuad ? qDen * parDrop * parDrop / s0 : 0;
  const fitError = Math.sqrt(varQ + accelNorm);
  const c2px = c2rx - parScalar * vhx, c2py = c2ry - parScalar * vhy, c2pz = c2rz - parScalar * vhz;
  const perpNorm = qDen * (c2px * c2px + c2py * c2py + c2pz * c2pz) / s0;
  const decelNorm = qDen * parKeep * parKeep / s0;
  const noiseFloor = 2.8 * varQ / dof + 0.0005;
  const gammaPerp = useQuad ? clamp((perpNorm - noiseFloor) / (perpNorm + noiseFloor), 0, 1) : 0;
  const gammaDecel = useQuad && parKeep < 0 ? clamp((decelNorm - noiseFloor) / (decelNorm + noiseFloor), 0, 1) : 0;
  const c2x = gammaPerp * c2px + gammaDecel * parKeep * vhx;
  const c2y = gammaPerp * c2py + gammaDecel * parKeep * vhy;
  const c2z = gammaPerp * c2pz + gammaDecel * parKeep * vhz;
  const gammaAccel = even && useQuad && parDrop > 0 ? clamp((accelNorm - noiseFloor) / (accelNorm + noiseFloor), 0, 1) : 0;
  const f2x = even ? c2x + gammaAccel * parDrop * vhx : c2x, f2y = even ? c2y + gammaAccel * parDrop * vhy : c2y, f2z = even ? c2z + gammaAccel * parDrop * vhz : c2z;
  const c1x = (r1x - f2x * v12) / v11;
  const c1y = (r1y - f2y * v12) / v11;
  const c1z = (r1z - f2z * v12) / v11;
  const c0x = (d0x - c1x * s1 - f2x * s2) / s0;
  const c0y = (d0y - c1y * s1 - f2y * s2) / s0;
  const c0z = (d0z - c1z * s1 - f2z * s2) / s0;
  const invW2 = 2 * invW * invW;
  let vx = c1x * invW, vy = c1y * invW, vz = c1z * invW;
  const ax = c2x * invW2, ay = c2y * invW2, az = c2z * invW2;
  const mid = samples[Math.max(1, Math.min(n - 2, midIdx))];
  const rec = samples[Math.max(0, Math.min(n - 2, recentIdx))];
  const stp = samples[Math.max(0, Math.min(n - 2, stepIdx))];
  const mx = mid.supported?.x ?? mid.x, my = mid.supported?.y ?? mid.y, mz = mid.supported?.z ?? mid.z;
  const rx = rec.supported?.x ?? rec.x, ry = rec.supported?.y ?? rec.y, rz = rec.supported?.z ?? rec.z;
  const sx = stp.supported?.x ?? stp.x, sy = stp.supported?.y ?? stp.y, sz = stp.supported?.z ?? stp.z;
  const tx = tail.supported?.x ?? tail.x, ty = tail.supported?.y ?? tail.y, tz = tail.supported?.z ?? tail.z;
  const vEarly = Math.hypot(mx - tx, my - ty, mz - tz) / Math.max(1, mid.time - tail.time);
  const vLate = Math.hypot(hx - mx, hy - my, hz - mz) / Math.max(1, head.time - mid.time);
  const vRecent = Math.hypot(hx - rx, hy - ry, hz - rz) / Math.max(1, head.time - rec.time);
  const vStep = Math.hypot(hx - sx, hy - sy, hz - sz) / Math.max(1, head.time - stp.time);
  const vMid = Math.max(.001, rMag / (v11 * W));
  const coherent = smoothFraction((Math.min(vEarly, vLate) / vMid - .06) / .24);
  const travel = Math.sqrt(Math.max(0, totVar / s0 - varQ));
  const c0Par = invR ? c0x * vhx + c0y * vhy + c0z * vhz : 0;
  const overrun = smoothFraction((c0Par - Math.max(.28, 1.8 * error)) / .35);
  const brakeSignal = smoothFraction((travel - Math.max(.28, 2.0 * error)) / .25);
  const decelGate = smoothFraction((travel - Math.max(.65, 2.6 * error)) / .35);
  const stepBrake = smoothFraction((.65 - vStep / vMid) / .32);
  const braking = Math.max(smoothFraction((.65 - vRecent / vMid) / .45) * brakeSignal, Math.max(gammaDecel, overrun, stepBrake) * decelGate);
  const spanReady = smoothFraction((span - 75) / 40);
  const confidence = smoothFraction((travel - .035 - error * .45) / (.11 + error * .35));
  const blend = spanReady * confidence * smoothFraction((1.1 - fitError) / .6) * coherent;
  if (!blend) return;
  if (even) {
    const fittedSpeed = Math.hypot(vx, vy, vz);
    const measuredSpeed = clamp(fittedSpeed, Math.min(vRecent, vStep), Math.max(vRecent, vStep));
    if (fittedSpeed > 1e-6 && measuredSpeed !== fittedSpeed) { const scale = measuredSpeed / fittedSpeed; vx *= scale; vy *= scale; vz *= scale; }
  }
  const dampHead = 1 - braking;
  const px = hx + (c0x * vx > 0 ? (even ? 0 : c0x * dampHead) : c0x);
  const py = hy + (c0y * vy > 0 ? (even ? 0 : c0y * dampHead) : c0y);
  const pz = hz + (c0z * vz > 0 ? (even ? 0 : c0z * dampHead) : c0z);
  return {
    blend, braking,
    px, py, pz,
    vx, vy, vz, ax, ay, az,
  };
}

function evaluateAxisInto(curve, axis, evalOffset, out) {
  let u = evalOffset, du = 1;
  if (u > coastKnee) {
    const e = Math.exp(-(u - coastKnee) / coastTail);
    u = coastKnee + coastTail * (1 - e);
    du = e;
  } else if (u < -coastKnee) {
    const e = Math.exp((u + coastKnee) / coastTail);
    u = -coastKnee - coastTail * (1 - e);
    du = e;
  }
  const p = axis === 'x' ? curve.px : axis === 'y' ? curve.py : curve.pz;
  const v = axis === 'x' ? curve.vx : axis === 'y' ? curve.vy : curve.vz;
  const a = axis === 'x' ? curve.ax : axis === 'y' ? curve.ay : curve.az;
  if (u <= 0) {
    out.pos = p + v * u + 0.5 * a * u * u;
    out.vel = (v + a * u) * du;
    return;
  }
  const { vx, vy, vz, ax, ay, az, braking } = curve;
  const vMag = Math.hypot(vx, vy, vz);
  const invV = vMag > 1e-5 ? 1 / vMag : 0;
  const dot = invV ? (ax * vx + ay * vy + az * vz) * invV : 0;
  const keep = 1 - braking;
  const uCap = u * keep;
  const duCap = du * keep;
  const uPerp = u <= coastKnee ? u : coastKnee + 0.5 * (u - coastKnee);
  const duPerp = u <= coastKnee ? du : 0.5 * du;
  const decel = dot < 0 && invV > 0;
  const uStop = decel ? vMag / (-dot) : 0;
  const ut = decel ? Math.min(uCap, uStop) : uCap;
  const aTan = dot * v * invV;
  const aPerp = a - aTan;
  out.pos = p + v * ut + (decel ? 0.5 * aTan * ut * ut : 0) + 0.5 * aPerp * uPerp * uPerp * keep;
  const activeTan = !decel || uCap < uStop;
  out.vel = (activeTan ? (v + (decel ? aTan * uCap : 0)) * duCap : 0) + aPerp * uPerp * duPerp * keep;
}

function responseOf(config) {
  if (!displayWindow(config) && !(config.viewResponse==='window' && measured(config))) return 'study';
  return config.instrument ? 'check' : 'world';
}

export function presentationEye() {
  let response, current;
  function follow(next) {
    response=next;
    current=next==='study' ? studyEye() : windowEye();
  }
  function active(config) {
    const next=config ? responseOf(config) : response;
    if (next!==response) follow(next);
    return current;
  }
  follow('study');
  return {
    receive(sample,now,config) { active(config).receive(sample,now,config); },
    sample(now,delta,config) { return active(config).sample(now,delta,config); },
    reset(config) { active(config).reset(config); },
    manual(config) { return active(config).manual(config); },
    reference(config) { return active(config).reference(config); },
    capture() { return {response,eye:current.capture()}; },
    restore(state) {
      follow(state.response);
      current.restore(state.eye);
    },
  };
}

function studyEye() {
  let samples = [], delivered = 0, returning = null, baseDelay = null;
  const offset = {x:0,y:0,z:0};
  const velocity = {x:0,y:0,z:0};
  const momentum = {x:0,y:0,z:0};
  const reading = {x:0,y:0,z:0};
  const drift = {x:0,y:0,z:0};
  const evalOut = {pos:0,vel:0};
  let resting = {}, trail = [];
  let anchor = null, cushion = 0;
  let valid = false, center = null, registering = false, blend = null, engaged = 0;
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
    anchor = null;
    cushion = 0;
    engaged = 0;
    resting = {};
    trail = [];
    samples = [];
    valid = false;
    delivered = 0;
    baseDelay = null;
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
    capture: () => ({samples:[...samples],resting:{...resting},trail:[...trail],anchor,cushion,delivered,baseDelay,returning,offset:{...offset},velocity:{...velocity},reading:{...reading},momentum:{...momentum},drift:{...drift},valid,absent,center,registering,displayedX,previewed,parked:parked && {...parked},blend:blend && {...blend},engaged}),
    restore(state) {
      ({anchor=null,cushion=0,delivered,baseDelay=null,returning=null,valid,absent=null,center,registering,displayedX=0,previewed=false,parked=null,blend=null,engaged=0}=state);
      samples = [...state.samples];
      if (baseDelay === null) baseDelay = samples.at(-1)?.delay ?? null;
      resting = {...state.resting};
      trail = [...(state.trail ?? [])];
      if (blend) blend = {...blend};
      if (parked) parked = {...parked};
      Object.assign(offset,state.offset);
      Object.assign(velocity,state.velocity);
      Object.assign(momentum,state.momentum??{x:0,y:0,z:0});
      const last=state.reading??samples.at(-1);
      if(last) for(const axis of axes) reading[axis]=last[axis];
      Object.assign(drift,state.drift??{x:0,y:0,z:0});
    },
    receive(sample, now, config) {
      const last = samples.at(-1);
      if (!sample.valid) {
        trail.length = 0;
        returning = null;
        samples.length = 0;
        baseDelay = null;
        valid = false;
        return;
      }
      const age = now-sample.time;
      if (!Number.isFinite(age) || age < -5 || age >= poseLifetime || !axes.every(k=>Number.isFinite(sample[k]))) return;
      if ((last && sample.time <= last.time) || (returning && sample.time <= returning.time)) return;
      const prompt=age<=160;
      const grace=age<=225 && last && sample.time-last.time<=40 && delivered-last.time<=160;
      sample={...sample,timely:!!(prompt || grace)};
      const gentle=measured(config) && !config.instrument && config.gentle ? 1 : 0;
      if (measured(config) && !anchor) {
        anchor={x:sample.x,y:sample.y,z:sample.z};
        cushion=gentle;
      }
      if (anchor) {
        const change=Math.min(50,Math.max(0,now-delivered))/400;
        cushion+=clamp(gentle-cushion,-change,change);
        if(cushion) {
          const raw = sample;
          sample = {...raw,raw,cushion,lag:age};
          if (trail.length && raw.time-trail.at(-1).time > 145) trail.length = 0;
          while (trail.length>1 && raw.time-trail[1].time >= restWindow) trail.shift();
          const means=quietReadings(raw,trail,age);
          sample.follow={x:means.x.follow,y:means.y.follow,z:means.z.follow};
          const path=pathMotion(means,anchor,resting);
          const ready=trail.length>2 && sample.time-trail[0].time>=restWindow &&
            Math.max(means.x.spread,means.y.spread,means.z.spread)<quietMillimeters/2;
          for (const k of axes) {
            const target = limitOffset(config,k,gentlePosition(k,means[k],anchor,resting,config,ready,path));
            sample[k] += cushion*(target-raw[k]);
          }
          trail.push(raw);
        }
      }
      const maxGap = cushion ? 145 : 114;
      const maxWait = cushion ? 145 : 130;
      if (last && (sample.time-last.time > maxGap || sample.time-last.time < 6 ||
          now-delivered > maxWait || Math.abs(age-(delivered-last.time)) > 50)) samples.length = 0;
      if (center && !registering && (!valid || absent || now-delivered>145)) {
        const from=presented(offset,'offset');
        const gap=Math.hypot(sample.x-from.x,sample.y-from.y,sample.z-from.z);
        if (gap>1.5) {
          const interval=returning && sample.time-returning.time;
          if (!returning || interval>145 || Math.hypot(sample.x-returning.x,sample.y-returning.y,sample.z-returning.z)>2+.6*interval) {
            returning=sample;
            samples.length=0;
            baseDelay=null;
            valid=false;
            return;
          }
          blend={time:0,duration:rejoinDuration(gap),center:presented(center,'center'),offset:{...from}};
          for(const axis of axes) { offset[axis]=sample[axis]; drift[axis]=0; }
        }
        baseDelay = age;
      }
      if (baseDelay === null || !samples.length) baseDelay = age;
      else {
        const stepTime = sample.time - last.time;
        baseDelay += (age - baseDelay) * (1 - Math.exp(-clamp(stepTime, 0, 145) / 700));
      }
      absent = returning = null;
      delivered = now;
      if (center && samples.length>=2) {
        const a=samples.at(-2), b=samples.at(-1);
        let adjusted;
        for(const axis of axes) {
          const d=b[axis]-a[axis], back=b[axis]-sample[axis];
          if (d*back>0 && Math.min(Math.abs(d),Math.abs(back))>1.45 && Math.abs(d-back)<.62*Math.abs(d)) {
            adjusted??=config?.evenTravel ? {...b,supported:{...b.supported},held:{...b.held}} : {...b};
            adjusted[axis]=a[axis]+(sample[axis]-a[axis])*(b.time-a.time)/(sample.time-a.time);
            if (config?.evenTravel) {
              delete adjusted.supported[axis];
              delete adjusted.held[axis];
            }
          }
        }
        if(adjusted) samples[samples.length-1]=adjusted;
      }
      samples.push(sample);
      const keepSpan = cushion === 1 ? fitWindow : measuredWindow;
      while (samples.length > 3 && sample.time-samples[0].time > keepSpan) samples.shift();
      valid = true;
      let mStart = 0;
      while (samples.length - mStart > 3 && sample.time - samples[mStart].time > measuredWindow) mStart++;
      const changing = samples.some(frame=>(frame.cushion??0)!==cushion);
      const tracking = changing ? samples.map(frame=>frame.raw??frame) : samples;
      for (const axis of axes) {
        reading[axis]=sample[axis];
        velocity[axis]=estimate(tracking,mStart,axis,age,!!center,momentum[axis+'Power']??0);
        if(center) steadyInput(samples,mStart,axis,velocity,reading,momentum,config?.evenTravel);
      }
      if (cushion) sample.delay=baseDelay;
      if (cushion===1) sample.path=fittedMotion(samples,sample,config?.evenTravel);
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
      const cadenceLead = config.evenTravel && intervals > 1 ? clamp((1000/30 - observed) / (1000/60), 0, 1) : 0;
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
      const leadGain = seated ? clamp((212-lag)/72,0,1) : clamp((150-lag)/32,0,1)*clamp((hold+30-elapsed)/30,0,1);
      const lead = seated ? Math.min(age+12,153)*leadGain : Math.min(78,age)*leadGain;
      const leadRate = seated ? (age+12 < 153 ? leadGain : 0) : (age < 78 ? leadGain : 0);
      const before = intervals>0 && cushion ? samples.at(-2) : null;
      const delayRef = baseDelay ?? latest?.delay ?? lag;
      const phase = latest ? now - latest.time - delayRef : elapsed;
      const evalOffset = phase - evalShift;
      const sampleSpan = before ? Math.max(1, latest.time - before.time) : 1;
      const reach = before && config.evenTravel ? Math.max(1, 2 - evalShift / sampleSpan) : 1;
      const mix = before ? clamp((evalOffset + sampleSpan) / sampleSpan, 0, reach) : 1;
      const curve = before && cushion===1 ? latest.path : null;
      const modeSettled = cushion === 0 || cushion === 1;
      const dt=clamp(delta,0,seated && delta>85 ? 1000/60 : 60);
      const curveBlend = curve?.blend ?? 0;
      engaged = curveBlend > engaged ? engaged + (curveBlend - engaged) * (1 - Math.exp(-dt / 80)) : curveBlend;
      const steer = config.evenTravel ? engaged : curveBlend;
      const moves = {};
      for (const axis of axes) {
        const speed = velocity[axis]*(1-.75*cushion);
        if (holdPose) continue;
        const rest = seated && center ? center[axis] : 0;
        const goal = before ? (latest.supported?.[axis] ?? latest[axis]) : reading[axis];
        const prevVal = before ? (before.supported?.[axis] ?? before[axis]) : goal;
        const shortStep = before ? Math.abs(goal-prevVal) : 0;
        const responsive = intervals>1 && before && before.cushion===cushion && cushion===1 ?
          (latest.follow?.[axis]??0)*smoothFraction((3-shortStep)/1.5) : 0;
        const confirmed = before && !latest.held?.[axis];
        const trueStep = confirmed ? latest[axis] - before[axis] : 0;
        const ahead = mix + responsive * evalShift / sampleSpan;
        const along = Math.min(ahead, 1);
        const raw = !before ? goal : config.evenTravel ? prevVal + along * (goal - prevVal) + (ahead - along) * trueStep : prevVal+(mix+responsive*(1-mix))*(goal-prevVal);
        const point = reading[axis]+cushion*(raw-reading[axis]);
        let advance = 0, free = 0;
        if (before && !config.evenTravel && axis !== 'x' && intervals > 1) {
          const room=limitOffset(config,axis,raw+restRange)-limitOffset(config,axis,raw-restRange)-restRange;
          free=smoothFraction(room/restRange);
          const distance=goal-offset[axis];
          advance=free*clamp(Math.sign(distance)*beyondRest(distance,.45,.45)*.9,-2,2);
        }
        if(responsive) {
          const step=goal-prevVal;
          const prior=prevVal-(samples.at(-3).supported?.[axis] ?? samples.at(-3)[axis]);
          const trend=Math.min(Math.abs(step),Math.abs(prior));
          const carry=step*prior>0 ? Math.sign(step)*Math.min(.7,trend*.85) : 0;
          advance+=responsive*(carry-advance);
        }
        const predShift = speed*lead*(1-.7*cushion)+advance*cushion;
        const predicted=point+clamp(predShift,-20,20);
        let trajectory = predicted, trajVel = 0;
        if (curve) {
          evaluateAxisInto(curve, axis, evalOffset, evalOut);
          trajectory = evalOut.pos;
          trajVel = evalOut.vel;
        }
        const target = live ? predicted + (trajectory - predicted) * steer : rest;
        const error = target-offset[axis];
        const motion = clamp(Math.max((Math.abs(error)-.5)/4, (Math.abs(speed)-.02)/.15),0,1);
        if (seated && live) {
          const k=(1+2.12*motion)/27*(1-cushion)+cushion/(22-5*(free+cadenceLead)*(1-.85*steer)-6*responsive*(1-steer)-4*steer);
          const rawVel = !(before && modeSettled && mix > 0) ? 0 : config.evenTravel ? (!latest.held?.[axis] && mix < reach ? (ahead < 1 ? goal - prevVal : trueStep) / sampleSpan : 0) : latest.supported?.[axis] === undefined && mix < 1 ? (goal - prevVal) / sampleSpan * (1 - responsive) : 0;
          const measVel = modeSettled ? speed * leadRate : 0;
          const predVel = (1 - cushion) * measVel + cushion * rawVel;
          const targetVel = clamp(predVel + ((curve ? trajVel : predVel) - predVel) * steer, -.35, .35);
          const follow = modeSettled ? clamp(speed * .85, -.28, .28) * (1 - cushion) + .25 * targetVel * cushion : 0;
          const lagOffset = 2 * (targetVel - follow) / k * (1 - cushion * cadenceLead * (1 - steer) / 3);
          const w0 = -error + dt * targetVel + lagOffset;
          const dw0 = drift[axis] - targetVel;
          const c = dw0 + k * w0;
          const decay = Math.exp(-k * dt);
          const w1 = (w0 + c * dt) * decay;
          const dw1 = (dw0 - k * c * dt) * decay;
          const step = error - lagOffset + w1;
          drift[axis] = clamp(targetVel + dw1, -.46, .46);
          const cap = dt*(.54-.265*cushion);
          moves[axis] = clamp(step, -cap, cap);
        } else {
          drift[axis]=0;
          const tau=live?34/(1+5.8*motion):170;
          offset[axis]+=error*(1-Math.exp(-dt/tau));
        }
      }
      const scale = before && config.evenTravel ? headPaceScale(samples, moves, dt / cushion) : 1;
      for (const axis of axes) if (axis in moves) offset[axis] += moves[axis] * scale;
      if (blend && (!holdPose || hidden && (elapsed>1250 || live && !blend.duration))) {
        blend.time += clamp(delta,0,40);
        if (blend.time >= (blend.duration ?? 240)) blend = null;
      }
      const eye=applyMotion(config,presented(offset,'offset'),true);
      displayedX=eye.x;
      return {eye,valid:live,fresh:live && !holdPose && latest.timely,age:latest ? age:null,time:latest ? latest.time:null,held:holdPose};
    },
  };
}
