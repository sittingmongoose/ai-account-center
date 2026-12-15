export const tramCycle = 32;
export const tramTrip = 13.5;
export const tramOffset = 6;

const ramp=.155;
const phaseAt=clock=>(clock+tramOffset)%tramCycle;
const progress=phase=>Math.min(1,(phase%(tramCycle/2))/tramTrip);

export function haulSpeed(clock) {
  const t=progress(phaseAt(clock));
  return Math.min(1,Math.min(t,1-t)/ramp);
}

export function cabinTrip(clock) {
  const phase = phaseAt(clock);
  const t = progress(phase);
  const edge = Math.min(t,1-t);
  const u = edge<ramp ? .5*edge*edge/ramp : edge-.5*ramp;
  const fraction = u/(1-ramp);
  return (phase<tramCycle/2)===(t<.5) ? 1-fraction : fraction;
}

export const stationX = 7.65, stationZ = 30.6, spanX = 57, spanZ = 17;
export const cableLength = Math.hypot(spanX, spanZ);

export function cableHeight(t) {
  const u = Math.max(0, Math.min(1, t / .9));
  return 8.87 + 9.2 * u - 3.36 * u * (1 - u);
}

export function boughClearance(x, z, height) {
  const reach = .32 * height;
  const offset = ((x-stationX)*spanZ + (z-stationZ)*spanX) / cableLength;
  if (Math.abs(offset) > 1.38 + reach) return Infinity;
  const along = ((stationX-x)*spanX + (z-stationZ)*spanZ) / cableLength;
  if (along < -1.86-reach || along > cableLength+1.86+reach) return Infinity;
  return cableHeight((along-1.86-reach)/cableLength) - 4.59;
}
