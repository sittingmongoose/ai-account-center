export const cabinX = 16, cabinZ = 19.62;

export function clearance(x,z) {
  return Math.max(.71*(Math.abs(x)-35.5),.58*(z-6),.73*(-16-z));
}
