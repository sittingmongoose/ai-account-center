export function cycle(t,period) {
  return t - period * Math.floor(t / period);
}

export function distance(t,period) {
  return cycle(t + period/2,period) - period/2;
}

export function glide(v,a,b) {
  if (v <= a) return 0;
  if (v >= b) return 1;
  const x = (v - a) / (b - a);
  return x * x * x * (x * (x * 6 - 15) + 10);
}

export function shaderFloat(value) {
  if (!Number.isFinite(value)) throw new RangeError('Invalid shader number');
  const literal=String(value).replace(/^(-?)0\./,'$1.');
  return /[.e]/.test(literal) ? literal : literal+'.';
}

export function ramp(lo,hi,value) {
  const t=Math.max(0,Math.min(1,(value-lo)/(hi-lo)));
  return t*t*(3-2*t);
}
