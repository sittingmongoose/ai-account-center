import { sightlineProjection } from './scenic-depth.js';

export const wardStart=47;
export const wardFalloff=.0134;

export function streetProjection(streetReach) {
  return sightlineProjection(streetReach,{start:wardStart,falloff:wardFalloff});
}
