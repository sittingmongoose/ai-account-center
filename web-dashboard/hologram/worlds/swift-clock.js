const {cos,sin,PI}=Math;
export const climb=2.12, reach=21-1.54*climb, rise=climb*.55/.46;
const turn=2*PI/256, track=[0];
for(let i=0;i<256;i++){
  const a=(i+.5)*turn;
  track.push(track[i]+turn*Math.hypot(reach*cos(a),-4.145*sin(a)-rise*cos(a)));
}

export const flockSize=7, lap=track[track.length-1];
export function swiftDistance(t,i=0) {
  return t*3.54-i*4.39+.198*sin(2*PI*i/flockSize+.51)+.49*sin(t*.885);
}

export function headingAt(distance){
  const d=distance-lap*Math.floor(distance/lap);
  let i=0;
  for(let half=128;half;half>>=1) if(track[i+half]<=d) i+=half;
  return turn*(i+(d-track[i])/(track[i+1]-track[i]));
}
