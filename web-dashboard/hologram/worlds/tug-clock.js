export const radius=4.65, straight=12.8, half=straight+Math.PI*radius;
export const channelCentre=[-21.63,35.95];
export const tugArc=t=>t*1.89+5;
export const tugHeave=t=>.044*Math.sin(2.07*t)+.023*Math.sin(3.43*t+.47);
export const hornAt=(straight-5)/1.89, hornPeriod=2*half/1.89;

export function channel(point,arc) {
  const length=2*half;
  const travel=((arc%length)+length)%length;
  const side=travel<half ? 1 : -1;
  const distance=travel%half;
  const turn=Math.max(0,distance-straight)/radius;
  point.set(channelCentre[0]+side*(Math.min(distance,straight)-straight/2+radius*Math.sin(turn)),
    channelCentre[1]-side*radius*Math.cos(turn));
  return Math.sin(turn);
}
