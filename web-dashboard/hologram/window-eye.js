import { applyMotion, clamp, defaults, displayWindow, foldedLean, limitOffset, rejoinDuration, settleSeat, windowLean } from './eye.js';

const axes = ['x','y','z'];
const zero = () => ({x:0,y:0,z:0});
const atRest = () => ({...zero(),leant:0});
const separation = (a,b) => Math.hypot(a.x-b.x,a.y-b.y,a.z-b.z);
const smooth = t => t*t*(3-2*t);
const mix = (a,b,t) => a+(b-a)*t;
const motionGap = 145;
const lifetime = 420;
const responseTime = 18;
const fitTime = 36;
const maxLead = 32;
const predictionGuard = 2;
const forecastTravel = 10;
const motionScale = .065;
const sampleMargin = 2;
const nanometre = 1e-6;
const foldedShare = .32;
const flatShare = .49;
const shareTime = 470;
const headSpeed = .62;
const glideTime = 110;
const rejoinTimes = [90,240];
const rejoinPerHold = 1.5;
const missedCadences = 2.25;
const turning = .25;
export const pathPace = .1;
const fastestTurn = .007;

function departure(point, prior, before) {
  const elapsed=point.time-prior.time;
  const pace=before ? elapsed/(prior.time-before.time) : 0;
  const carried=axes.map(k=>before ? (prior[k]-before[k])*pace : 0);
  const moved=axes.map(k=>point[k]-prior[k]);
  const travel=Math.hypot(...carried);
  const kept=travel ? clamp(moved.reduce((sum,v,i)=>sum+v*carried[i],0)/(travel*travel),0,1) : 0;
  return {travel,distance:Math.hypot(...moved.map((v,i)=>v-kept*carried[i]))};
}

const discontinuity = (point,prior,before) => point.time-prior.time>motionGap ||
  departure(point,prior,before).distance>sampleMargin+headSpeed*(point.time-prior.time);

function fitLine(points, channels) {
  const last=points.at(-1), previous=points.at(-2);
  const elapsed=previous ? last.time-previous.time : 0;
  let mass=0, time=0, square=0;
  let x=0, y=0, z=0, tx=0, ty=0, tz=0;
  for (let i=points.length-1; i>=0; i--) {
    const point=points[i];
    const t=point.time-last.time, w=Math.exp(t/fitTime);
    const dx=point.x-last.x, dy=point.y-last.y, dz=point.z-last.z;
    mass+=w;
    time+=w*t;
    square+=w*t*t;
    x+=w*dx;
    y+=w*dy;
    z+=w*dz;
    tx+=w*t*dx;
    ty+=w*t*dy;
    tz+=w*t*dz;
  }
  const span=square-time*time/mass;
  const support=clamp(elapsed/fitTime,0,1);

  function fitAxis(output, value, prior, change, product) {
    const gradient=span>1 ? (product-time*change/mass)/span : 0;
    const signal=clamp((Math.abs(gradient)-.012)/motionScale,0,1);
    const confidence=signal*(2-signal);
    const recent=elapsed ? (value-prior)/elapsed : 0;
    const ratio=gradient ? clamp(recent/gradient,0,1) : 0;
    const evidence=mix(ratio,ratio*ratio,support);
    const continuing=mix(1,evidence,confidence);
    const trend=clamp(gradient,-.85,.85)*confidence;
    const rising=clamp((Math.abs(recent)-Math.abs(gradient))/motionScale,0,1)*confidence*ratio;
    const speed=mix(trend*continuing,clamp(recent,-.85,.85),rising*0.25);
    const fitted=value+(change-time*speed)/mass*mix(1-confidence,1,support);
    const memory=Math.exp(-elapsed/mix(fitTime,responseTime,confidence))*continuing;
    output.value=mix(fitted,output.value+speed*elapsed,memory);
    output.speed=mix(speed,output.speed,memory*ratio);
    output.glide=trend*(1-confidence);
  }

  fitAxis(channels.x,last.x,previous?.x,x,tx);
  fitAxis(channels.y,last.y,previous?.y,y,ty);
  fitAxis(channels.z,last.z,previous?.z,z,tz);
}

function pathOf(points, channels) {
  if (points.length<3) return null;
  const last=points.at(-1), first=points[0];
  const half=last.time-(last.time-first.time)/2;
  const middle=points.slice(1,-1).reduce((a,b)=>Math.abs(b.time-half)<Math.abs(a.time-half) ? b : a);
  const late=last.time-middle.time, early=middle.time-first.time;
  const trust=smooth(clamp(Math.hypot(channels.x.speed,channels.y.speed,channels.z.speed)/pathPace,0,1));
  const speed=zero(), bend=zero();
  for (const k of axes) {
    const recent=(last[k]-middle[k])/late;
    bend[k]=(recent-(middle[k]-first[k])/early)*2/(late+early);
    speed[k]=recent+bend[k]*late/2;
  }
  const pace=axes.reduce((sum,k)=>sum+speed[k]**2,0);
  const along=pace ? axes.reduce((sum,k)=>sum+speed[k]*bend[k],0)/pace : 0;
  const across=Math.hypot(...axes.map(k=>bend[k]-along*speed[k]));
  return {speed,bend,trust,turn:pace ? Math.min(fastestTurn,across/Math.sqrt(pace)) : 0};
}

function pathAt({speed,bend,turn}, axis, time) {
  const angle=turn*time;
  if (angle<.001) return speed[axis]*time+bend[axis]*time*time/2;
  return speed[axis]*Math.sin(angle)/turn+bend[axis]*(1-Math.cos(angle))/(turn*turn);
}

function bridge(channel, path, axis, limit, time) {
  const over=time-limit;
  if (!path || over<=0) return 0;
  const missed=pathAt(path,axis,limit)-channel.speed*limit;
  return path.trust*(pathAt(path,axis,time)-pathAt(path,axis,limit)+missed*smooth(clamp(over/fitTime,0,1)));
}

function glided(speed, time) {
  if (Math.abs(speed)*responseTime<=nanometre) return 0;
  const t=clamp(time/glideTime,0,1);
  return speed*glideTime*t*(1-t*t*(1-t/2));
}

function settling({offset,speed,span}, axis, time) {
  const t=clamp(time/span,0,1), rest=1-t;
  return rest*rest*((1+2*t)*offset[axis]+t*span*speed[axis]);
}

function continuesPath(points, point, path) {
  if (points.length<2) return false;
  const last=points.at(-1), {travel,distance}=departure(point,last,points.at(-2));
  const allowed=sampleMargin+turning*travel;
  return distance<=allowed || !!path &&
    Math.hypot(...axes.map(k=>point[k]-last[k]-pathAt(path,k,point.time-last.time)))<=allowed;
}

function between(points, point) {
  if (points.length<2) return [];
  const a=points.at(-2), b=points.at(-1);
  const step=b.time-a.time, gap=point.time-b.time;
  const count=gap>motionGap ? 0 : Math.floor(gap/step+.4)-1;
  return Array.from({length:Math.max(0,count)},(_,i)=>{
    const elapsed=gap*(i+1)/(count+1), filled={time:b.time+elapsed,delay:point.delay};
    for (const k of axes) {
      const before=(b[k]-a[k])/step, after=(point[k]-b[k])/gap;
      filled[k]=b[k]+elapsed*(after+(elapsed-gap)*(after-before)/(step+gap));
    }
    return filled;
  });
}

function deliveryDelay(point, arrival) {
  return point.estimate ?? point.delay ?? arrival-point.time;
}

function measureDelivery(previous, point, arrival) {
  if (!previous) {
    point.estimate=point.delay;
    point.jitter=0;
    point.support=1;
    return;
  }
  const delay=deliveryDelay(previous,arrival);
  const elapsed=point.time-previous.time;
  const shift=(point.delay-delay)*((previous.delay ?? delay)-delay);
  const carry=Math.exp(-elapsed/(4*motionGap))*(1-clamp(shift/(maxLead*maxLead),0,1));
  point.estimate=mix(point.delay,delay,carry);
  point.jitter=Math.max(Math.abs(point.delay-point.estimate),(previous.jitter??0)*Math.exp(-elapsed/lifetime));
  point.support=Math.min(1,maxLead/elapsed)**6/(1+(point.jitter/(maxLead/2))**4);
}

function forecastLimit(channels, base, lead, support) {
  const speed=Math.hypot(channels.x.speed,channels.y.speed,channels.z.speed);
  const travel=speed*maxLead;
  const confidence=1/(1+(travel/forecastTravel)**6);
  const extension=.75*Math.min(maxLead,lead)*support;
  return base+mix(.75*maxLead,maxLead+extension,confidence);
}

function predictionTime(age, bias, limit) {
  return clamp(age+bias,0,Math.min(Math.max(0,age),limit));
}

function follow(track, goal, speed, dt, tau, decay) {
  const rate=1/tau, offset=track.position-goal;
  const excess=(track.velocity+rate*offset)*track.velocity;
  if (excess>0) {
    const brake=Math.exp(-dt*rate*excess/(track.velocity*track.velocity+motionScale*motionScale));
    track.velocity*=brake;
    if (track.acceleration*track.velocity>0) track.acceleration*=brake;
  }
  const midpoint=goal-3*tau*speed;
  const halfStep=dt*speed/2;
  const start=track.position-midpoint+halfStep;
  const velocity=track.velocity-speed;
  const p=velocity+rate*start;
  const q=.5*(track.acceleration+rate*(velocity+p));
  const displacement=(start+dt*(p+dt*q))*decay;
  const slope=(p+2*dt*q)*decay;
  track.position=midpoint+halfStep+displacement;
  track.velocity=speed+slope-rate*displacement;
  track.acceleration=2*q*decay-rate*(slope+track.velocity-speed);
}

function finishHold(channel, value) {
  if (Math.abs(channel.position-value)>nanometre || Math.abs(channel.value-value)>nanometre ||
      Math.abs(channel.velocity)*responseTime>nanometre || Math.abs(channel.acceleration)*responseTime**2>nanometre) return;
  channel.position=channel.value=value;
  channel.velocity=channel.acceleration=0;
}

function track(value) {
  return {value,speed:0,position:value,velocity:0,acceleration:0};
}

function sightline(seat, config) {
  const y=(config.eyeY??defaults.eyeY)+seat.y, z=(config.eyeZ??defaults.eyeZ)+seat.z;
  if (displayWindow(config)) return Math.atan2(y,z);
  const tilt=((config.angle??defaults.angle)-90)*Math.PI/180;
  const half=(config.heightMm??defaults.heightMm)*(config.hinge??defaults.hinge)/2;
  return Math.atan2(y-half*Math.cos(tilt),z+half*Math.sin(tilt));
}

function facing({x,y,z}, elevation) {
  const rise=Math.sin(elevation), run=Math.cos(elevation);
  return {x,y:y*run-z*rise,z:y*rise+z*run};
}

function shareOf(config) {
  return config.gentle ? clamp(config.headShare??(displayWindow(config) ? flatShare : foldedShare),0,1) : 1;
}

const steadyMargin = 1.5;
const leanTime = shareTime/2;

const leanOf = config => displayWindow(config) ? windowLean : foldedLean;
const fromSeat = (offset,seat,elevation) => facing({x:offset.x-seat.x,y:offset.y-seat.y,z:offset.z-seat.z},elevation);

function anchored(offset, seat, config, share, forward) {
  if (share===1 && !forward) return;
  const elevation=sightline(seat,config);
  const head=fromSeat(offset,seat,elevation);
  const view=facing({x:head.x*share,y:head.y*share,z:forward ? forward(head.z) : head.z},-elevation);
  for (const k of axes) offset[k]=seat[k]+view[k];
}

export function windowEye() {
  let points=[], seat=null, channels=null, pending=null, lastTime=null, arrival=null;
  let shown=atRest(), reference=zero(), share=1, lean=0, steady=0, eased=0, lost=null, returning=null, parked=false;
  let path=null, approach, bridged=false, carry=null, pace=atRest(), aim=zero(), stride=zero(), doubted=false, drawn=null, span=rejoinTimes[1], priorArrival, renderLead;
  let displayed=null, hold=null;
  const target=zero();

  const sideways = (config,x) => (x-(config.eyeX??defaults.eyeX))*(config.mirror ? -1 : 1);

  function seen(config) {
    const eye=applyMotion(config,shown,true), closer=-leanOf(config).nearing*shown.leant;
    if (closer) eye.growth=Math.exp(closer);
    return eye;
  }

  function release(config) {
    if (!hold) return;
    displayed={eye:hold.eye,seat:hold.seat};
    shown.x=sideways(config,hold.eye);
    reference.x=sideways(config,hold.seat);
    hold=null;
  }

  function reset() {
    pending=lastTime=seat=channels=arrival=lost=returning=path=carry=null;
    points=[];
    priorArrival=renderLead=approach=undefined;
    bridged=doubted=false;
    pace=atRest();
    stride=zero();
    parked=true;
  }

  function rejoin(point, now, confirmation=0) {
    const duration=Math.max(rejoinDuration(0),rejoinDuration(separation(shown,point))-confirmation);
    returning={from:{...shown},speed:bridged || lost ? {...pace} : atRest(),lead:drawn===null ? 0 : now-drawn,seat:{...reference},start:now,duration};
    carry=null;
  }

  function resume(point, now, delta, displayedArrival) {
    if (!returning || returning.elapsed!==undefined) {
      if (displayedArrival===null || arrival-displayedArrival>motionGap) rejoin(point,now);
      else if (returning) {
        const {elapsed,...active}=returning;
        returning={...active,start:now-delta-elapsed};
      } else {
        bridged=true;
        span=clamp((carry ? carry.start+carry.span-now : 0)+rejoinPerHold*(now-delta-lost.start),...rejoinTimes);
      }
    }
    lost=null;
  }

  function steadied(head, dt, config) {
    const {reach,pace:drift,ease}=leanOf(config);
    steady=clamp(steady+clamp(head-steady,-dt*drift,dt*drift),head-steadyMargin,head+steadyMargin);
    eased=mix(clamp(steady,-reach,reach),eased,ease && Math.exp(-dt/ease));
  }

  function forward(head, config) {
    const {gain,tremor}=leanOf(config);
    return mix(1,tremor,lean)*head+lean*(gain-tremor)*eased;
  }

  function viewed(head, config) {
    const view={...head};
    anchored(view,seat,config,share,lean && (head=>forward(head,config)));
    for (const axis of axes) view[axis]=limitOffset(config,axis,view[axis]);
    return view;
  }

  function receive(sample, now, config) {
    if (!sample.valid) {
      if (lastTime===null || !Number.isFinite(sample.time) || sample.time>=lastTime) doubted=true;
      return;
    }
    const age=now-sample.time;
    if (!Number.isFinite(age) || age < -5 || age>=lifetime || !axes.every(k=>Number.isFinite(sample[k])) ||
      lastTime!==null && sample.time<=lastTime) return;
    lastTime=sample.time;
    release(config);
    const {x,y,z,time}=sample;
    const point={x,y,z,time,delay:age};
    const prior=points.at(-1);
    if (!prior || now-arrival>motionGap || discontinuity(point,prior,points.at(-2) ?? approach) ||
        doubted && (returning || !continuesPath(points,point,path)) ||
        pending && separation(point,pending)<separation(point,prior)) {
      if (seat && (!pending || now-pending.received>motionGap || discontinuity(point,pending,pending.before))) {
        const {before,received,...last}=pending??{};
        pending={...point,received:now,before:pending && now-received<=motionGap ? last : undefined};
        return;
      }
      points.length=0;
      approach=pending ?? undefined;
      path=null;
      if (!seat) {
        seat={x,y,z};
        share=shareOf(config);
        lean=Number(!!config.gentle);
        steady=eased=0;
      }
      if (pending || parked) rejoin(point,now,pending ? now-pending.received : 0);
      channels={x:track(x),y:track(y),z:track(z)};
      parked=false;
    }
    pending=null;
    doubted=false;
    if (points.length>=2) {
      const a=points.at(-2), b=points.at(-1);
      const dt=b.time-a.time;
      if (dt>0) for (const k of axes) {
        const back=b[k]-a[k], ahead=point[k]-b[k];
        if (back*ahead<0 && Math.min(Math.abs(back),Math.abs(ahead))>1.5+.2*dt &&
            Math.abs(back+ahead)<.6*Math.abs(back)) {
          points[points.length-1]={...points.at(-1),[k]:mix(a[k],point[k],dt/(time-a.time))};
        }
      }
    }
    for (const next of [...bridged ? between(points,point) : [],point]) {
      measureDelivery(points.at(-1),next,arrival);
      points.push(next);
      while (points.length>2 && (next.time-points[0].time>112 || points.length>10)) points.shift();
      fitLine(points,channels);
    }
    path=pathOf(points,channels);
    if (priorArrival===undefined) priorArrival=arrival;
    arrival=now;
  }

  function sample(now, delta, config) {
    release(config);
    const latest=points.at(-1), before={...shown};
    const age=latest ? Math.max(0,now-latest.time) : null;
    const valid=!!latest && age<lifetime;
    const fresh=valid && age<=225 && now-arrival<motionGap;
    const held=!fresh;
    const displayedArrival=priorArrival===undefined ? arrival : priorArrival;
    if (held) {
      if (!seat) parked=true;
      else {
        if (!lost) lost={...shown,aim:{...aim},speed:{...stride},eased,start:now-delta};
        if (returning && returning.elapsed===undefined) {
          returning={...returning,elapsed:Math.max(0,now-delta-returning.start)};
        }
        const progress=displayedArrival===null ? 0 : settleSeat(now-displayedArrival);
        const left=viewed(lost.aim,config);
        for (const axis of axes) aim[axis]=lost.aim[axis]+glided(lost.speed[axis],now-lost.start);
        const rested=viewed(aim,config);
        for (const axis of axes) shown[axis]=mix(lost[axis]+rested[axis]-left[axis],reference[axis],progress);
        steadied(fromSeat(aim,seat,sightline(seat,config)).z,clamp(delta,0,45),config);
        shown.leant=mix(lost.leant+lean*(eased-lost.eased),0,progress);
      }
    } else {
      if (lost) resume(latest,now,delta,displayedArrival);
      const dt=clamp(delta,0,45);
      const previous=points.at(-2);
      if (priorArrival!==undefined || renderLead===undefined) {
        const lead=clamp(now-arrival-dt/2,0,2*maxLead);
        renderLead=previous && renderLead!==undefined
          ? mix(lead,renderLead,Math.exp(-(latest.time-previous.time)/lifetime)) : lead;
        priorArrival=undefined;
      }
      const delay=deliveryDelay(latest,arrival);
      const base=clamp(delay,0,maxLead);
      const queue=Math.max(0,renderLead-maxLead/2);
      const reserve=Math.min(predictionGuard,renderLead)+queue*mix(1.25,.5,base/maxLead);
      const limit=forecastLimit(channels,base,renderLead,latest.support??0);
      const bias=base*.75-delay-reserve;
      const begin=predictionTime(age-dt,bias,limit);
      const horizon=predictionTime(age,bias,limit);
      const overdue=previous && now-arrival>missedCadences*(latest.time-previous.time)+2*latest.jitter ? path : null;
      const reach=age+bias, bridging=!!overdue && reach>limit;
      const rejoins=bridged!==bridging && !returning;
      const decay=Math.exp(-dt/responseTime);
      for (const axis of axes) {
        const channel=channels[axis];
        const glide=channel.glide ?? 0;
        const advance=dt ? (horizon-begin)/dt : 0;
        const extended=bridge(channel,overdue,axis,limit,reach);
        const goal=channel.value+channel.speed*horizon+glide*(horizon-base)+extended;
        const speed=(channel.speed+glide)*advance+(extended && dt ? (extended-bridge(channel,overdue,axis,limit,reach-dt))/dt : 0);
        if (rejoins) Object.assign(channel,{position:goal-3*responseTime*speed,velocity:speed,acceleration:0});
        else follow(channel,goal,speed,dt,responseTime,decay);
        if (!channel.speed && !glide && latest[axis]===previous?.[axis]) finishHold(channel,latest[axis]);
        target[axis]=channel.position;
      }
      if (rejoins) {
        carry={offset:zero(),speed:zero(),start:now-dt,span};
        for (const axis of axes) {
          const {position,velocity}=channels[axis];
          carry.offset[axis]=aim[axis]-position+dt*velocity;
          carry.speed[axis]=stride[axis]-velocity;
        }
        if (axes.every(k=>Math.abs(carry.offset[k])+responseTime*Math.abs(carry.speed[k])<=10*nanometre)) carry=null;
      }
      if (carry && now-carry.start>=carry.span) carry=null;
      for (const axis of axes) {
        if (carry) target[axis]+=settling(carry,axis,now-carry.start);
        if (delta>0) stride[axis]=(target[axis]-aim[axis])/delta;
        aim[axis]=target[axis];
      }
      share+=clamp(shareOf(config)-share,-dt/shareTime,dt/shareTime);
      lean+=clamp(Number(!!config.gentle)-lean,-dt/leanTime,dt/leanTime);
      anchored(target,seat,config,share,lean && (head=>{
        steadied(head,dt,config);
        return forward(head,config);
      }));
      bridged=bridging;
      span=rejoinTimes[1];
      if (returning && now-returning.start>=returning.duration) returning=null;
      const part=returning ? smooth(clamp((now-returning.start)/returning.duration,0,1)) : 1;
      const rejoined=(key,value)=>returning ? mix(returning.from[key]+glided(returning.speed[key],now-returning.start+returning.lead),value,part) : value;
      for (const axis of axes) {
        shown[axis]=rejoined(axis,limitOffset(config,axis,target[axis]));
        reference[axis]=returning ? mix(returning.seat[axis],seat[axis],part) : seat[axis];
      }
      shown.leant=rejoined('leant',lean*eased);
    }
    if (delta>0) for (const key in pace) pace[key]=(shown[key]-before[key])/delta;
    drawn=now;
    const eye=seen(config);
    displayed={eye:eye.x,seat:applyMotion(config,reference,true).x};
    return {eye,valid,held,fresh,age,time:latest?.time??null};
  }

  const channelCopy = () => channels && {x:{...channels.x},y:{...channels.y},z:{...channels.z}};
  return {
    receive,sample,reset,
    manual(config) {
      if (!parked) reset();
      const control=config.eyeX??defaults.eyeX;
      hold??={control,...displayed??{eye:control,seat:defaults.eyeX}};
      if (config.manualSide || control!==hold.control) hold.control=hold.eye=control;
      return {...seen(config),x:hold.eye};
    },
    reference(config) {
      const seated=applyMotion(config,reference,true);
      return hold ? {...seated,x:hold.seat} : seated;
    },
    capture() {
      return {displayed,hold:hold && {...hold},points:[...points],path,approach,bridged,doubted,drawn,carry,pace:{...pace},aim:{...aim},stride:{...stride},seat,reference:{...reference},channels:channelCopy(),pending,lastTime,arrival,priorArrival,renderLead,shown:{...shown},share,lean,steady,eased,lost,returning,parked};
    },
    restore(state) {
      ({displayed=null,hold=null,points,path=null,approach,bridged=false,doubted=false,drawn=null,carry=null,pace,aim=null,stride=zero(),seat,channels,pending,lastTime,arrival,priorArrival,renderLead,shown,share,lean=0,steady=0,eased=0,lost,returning,parked}=state);
      points=[...points];
      if (channels) {
        const saved=channels;
        channels={};
        for (const axis of axes) channels[axis]=Object.assign(track(saved[axis].value),saved[axis]);
      }
      shown={...atRest(),...shown};
      pace={...atRest(),...pace};
      stride={...stride};
      aim=aim ? {...aim} : channels ? {x:channels.x.position,y:channels.y.position,z:channels.z.position} : zero();
      if (lost && (lost.start===undefined || !lost.aim)) lost={...lost,start:0,aim:{...aim},speed:zero()};
      if (lost) lost={...atRest(),eased,...lost};
      if (returning) returning={lead:0,...returning,speed:{...atRest(),...returning.speed},from:{...atRest(),...returning.from}};
      reference={...state.reference};
    }
  };
}
