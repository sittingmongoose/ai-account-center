import { glide } from './motion-phase.js';

export const hoists = [
  {x:-24.7,z:-29.87,side:1,rest:-.62,period:17.9,offset:.02},
  {x:24.7,z:-29.87,side:-1,rest:Math.PI+.29,period:19.7,offset:.39},
];

const reachIn=4.73, reachOut=11.43, lowIn=4.35, lowOut=2.3, liftTop=7.3;
const lift=.13, outbound=.16, inland=.38, reverse=.62, offshore=.84;
export const dropIn=.40, dropOut=.86;

export function hoistPhase(t,{period,offset}) {
  return ((t/period+offset)%1+1)%1;
}

export function hoistSpeed(u) {
  const phase = u < reverse ? (u-lift)/(dropIn-lift) : (u-reverse)/(dropOut-reverse);
  return Math.sin(Math.PI*Math.max(0,Math.min(1,phase)))**2;
}

function acceleration(u,a,b) {
  const x = Math.min(1,Math.max(0,(u-a)/(b-a)));
  return 60*x*(1-x)*(1-2*x)/((b-a)*(b-a));
}

function elapsed(u,end,period) {
  return ((u-end)%1+1)%1*period;
}

function ring(t) {
  return Math.exp(-2.4*t)*Math.sin(3.9*t)*(1-Math.exp(-6*t));
}

function settle(t) {
  return Math.exp(-3*t)*Math.sin(5*t);
}

export function hoistPose(u,{period,rest},pose) {
  pose.reach = reachOut+(reachIn-reachOut)*(glide(u,outbound,inland)-glide(u,reverse,offshore));
  pose.height = lowOut+(liftTop-lowOut)*glide(u,lift,.27)-(liftTop-lowIn)*glide(u,.26,dropIn)
    +(liftTop-lowIn)*glide(u,.63,.77)-(liftTop-lowOut)*glide(u,.72,dropOut)
    +.06*(settle(elapsed(u,dropIn,period))+settle(elapsed(u,dropOut,period)));
  const drive = (reachIn-reachOut)*(acceleration(u,outbound,inland)-acceleration(u,reverse,offshore))/(period*period);
  pose.drift = (9.41-pose.height)*(-.038*drive-.045*ring(elapsed(u,inland,period))+.045*ring(elapsed(u,offshore,period)));
  pose.yaw = rest+.005*Math.sin(u*6.28318530718);
  pose.along = pose.reach+pose.drift;
}
