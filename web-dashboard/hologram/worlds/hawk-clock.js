import { glide } from './motion-phase.js';

export const hawkPeriod = 66, nearPass = .088, farPass = .631;

export function hawkPhase(seconds) {
  return ((seconds%hawkPeriod)+hawkPeriod)%hawkPeriod/hawkPeriod;
}

export function hawkRoute(tau) {
  const w = 2*Math.PI*tau;
  return tau+.0605*(Math.sin(w-.82)+.7311)+.0119*(Math.sin(2*w-1.63)+.9982);
}

export function bump(tau,center,width) {
  const d = Math.abs(tau-center);
  return glide(1-Math.min(d,1-d)/width,0,1);
}

export function hawkEffort(tau) {
  return Math.min(1,bump(tau,.30,.14)+.60*bump(tau,.721,.058));
}

export function wingAngle(radians) {
  return 174*radians;
}

export function wingReach(beat) {
  return .5+.5*Math.sin(beat-.45);
}
