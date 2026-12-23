export const shopRows=[[51.1,50.9,42.7,31,23,22,19],[50.6,51.4,44.35,28,26,21,18]];
export function shopDepth(side,lot) {
  return 7-lot*24+side*2;
}

export function rainChain(side,lot) {
  return [side*(shopRows[+(side>0)][lot]-4.45),12.61,shopDepth(side,lot)+5.39];
}

export const parasols=[[-15.5,28.5,7.06,11.58,1,6.25],[13.75,29.5,7.75,11.6,-1,6.5],[-31.55,-11.5,6.1,12.5,-1,7.5]];
export const parasolRibs=16,parasolDrop=1.98,parasolTilt=.48;

export function ribEnd([x,z,r,h,tone],i) {
  const a=i*2*Math.PI/parasolRibs;
  return [x+r*Math.cos(a),h-parasolDrop+parasolTilt*Math.cos(a)*tone,z+r*Math.sin(a)];
}

export const streetHeight=1.18;

export function streetPoint(p,vista){
  const depth=p.x*vista.x+p.z*vista.y;
  p.x+=vista.x*vista.w*depth;
  p.z+=vista.y*vista.w*depth;
  if(vista.z>0) p.y*=streetHeight;
  return p.divideScalar(1+vista.z*depth);
}
