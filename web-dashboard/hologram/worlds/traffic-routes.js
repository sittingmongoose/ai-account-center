import { ramp } from './motion-phase.js';
export const routes = [
  [1, 0, 12.4, [-.65, 6.4, 11.3, 18.2]],
  [-1, 0, 9.6, [.5, 5.3, 12.6, 17.4]],
  [0, 1, 30.1, [3, 15]],
  [0, -1, 32.9, [9, 21]],
];

export const track=.8*.803;
export const pavementSpan=128;
export const density=64;
export const stride=pavementSpan*density;
export const samples=stride*routes.length*2;

const boulevardSpan=120, avenueSpan=84;
export const junctionX=31.5, junctionZ=11;
export const trafficPeriod=24, avenueCenter=6;
export const fillingStarts=1, fillingEnds=28;

export function roadFill(t) {
  return ramp(fillingStarts,fillingEnds,t);
}

export function laneSpan(dx) {
  return dx ? boulevardSpan : avenueSpan;
}

export function laneSpeed(dx,seconds=1) {
  return seconds*laneSpan(dx)/trafficPeriod;
}

export function crossingOffset(dx) {
  return dx ? junctionX : junctionZ-avenueCenter;
}

export function lanePosition(t,dx,dz,crossing) {
  const span=laneSpan(dx);
  const travel=laneSpeed(dx,t%trafficPeriod-crossing);
  const offset=crossingOffset(dx)+(dx+dz)*travel+span/2;
  return ((offset%span)+span)%span-span/2;
}

export function driveBy(t) {
  const [dx,dz,,times]=routes[0];
  let offset=trafficPeriod/2;
  for (let i=0;i<times.length;i++) {
    const age=lanePosition(t,dx,dz,times[i])/(laneSpeed(dx)*(dx+dz));
    if (Math.abs(age)<Math.abs(offset)) offset=age;
  }
  return offset;
}
