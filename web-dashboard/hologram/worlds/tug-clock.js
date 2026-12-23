export const radius=4.65, straight=12.8, half=straight+Math.PI*radius;
export const channelCentre=[-21.63,35.95];
export const tugArc=t=>t*1.89+5;
export const tugHeave=t=>.044*Math.sin(2.07*t)+.023*Math.sin(3.43*t+.47);
const reached=arc=>(arc-5)/1.89;
export const hornAt=reached(straight), homeAt=reached(half), hornPeriod=2*half/1.89;

const beam=1.6,quarter=2.3,stride=1.5;
export const tugTops=[[-quarter,beam,1.7],[0,beam,1.7],[quarter,beam,1.7],[.4,1.5,3.2],[-.4,.5,4.7]];
export const deckhouse=[-.9,1.3,3.2];
export function tugLane(point,ahead) {
  return (from,to,take)=>{
    const last=tugArc(to);
    for (let arc=tugArc(from);;arc=Math.min(last,arc+stride)) {
      channel(ahead,arc+.1);
      channel(point,arc);
      const x=ahead.x-point.x,z=ahead.y-point.y,far=Math.hypot(x,z);
      for (let k=-1;k<=1;k++) take(point.x+k*quarter*x/far,point.y+k*quarter*z/far,beam);
      if (arc>=last) return;
    }
  };
}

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
