export const bursts = [0, .78, 1.34, 2.45, 3.06, 4.19, 5.02, 5.64];
export const cycle = 6.6;
export const strikes = [12.3, 37.6, 55.4];
export const storm = 86;

export function thunderAge(t) {
  const phase=t-storm*Math.floor(t/storm);
  return phase-(phase>=strikes[2] ? strikes[2] : phase>=strikes[1] ? strikes[1] :
    phase>=strikes[0] ? strikes[0] : strikes[2]-storm);
}
