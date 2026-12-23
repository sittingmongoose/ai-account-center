export const flightPeriod = 42;

const brakingStart=.18, offset=.097;
const fundamental=.59, second=.142, third=.027;
const { PI,sin,cos }=Math;

export function flightPhase(seconds,derivatives) {
  const t=seconds/flightPeriod;
  const a=(t-brakingStart)*2*PI;
  const first=sin(a), next=sin(2*a), last=sin(3*a);
  const easing=fundamental*first+second*next+third*last;
  if (derivatives) {
    derivatives.a=a;
    derivatives.t=t;
    derivatives.velocity=1-fundamental*cos(a)-2*second*cos(2*a)-3*third*cos(3*a);
    derivatives.braking=fundamental*first+4*second*next+9*third*last;
  }
  return offset+t-brakingStart-easing/(2*PI);
}

export function rotorApproach(seconds) {
  const z=.69*cos(flightPhase(seconds)*2*PI-.315)+.075, near=Math.min(1,Math.max(0,(z+.42)/1.177));
  return (near*near*(3-2*near))**1.65;
}
