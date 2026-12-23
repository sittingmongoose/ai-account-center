export const burnerPhase = (time,variant) => time*(.63+.074*variant)+variant*4.4;

export function burnerHeat(time,variant) {
  const value=Math.cos(burnerPhase(time,variant));
  const a=Math.max(0,Math.min(1,(value-.38)/.56));
  return a*a*(3-2*a)*(.94+.06*Math.sin(time*19+Math.sin(time*7)));
}
