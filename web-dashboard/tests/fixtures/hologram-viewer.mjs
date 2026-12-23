export function viewer(config, seat={x:config.eyeX*(config.mirror ? -1 : 1),y:config.eyeY,z:config.eyeZ}) {
  const tilt=(config.angle-90)*Math.PI/180;
  const half=config.window ? 0 : config.heightMm*config.hinge/2;
  const centre={y:half*Math.cos(tilt),z:-half*Math.sin(tilt)};
  const up=seat.y-centre.y, out=seat.z-centre.z, reach=Math.hypot(up,out);
  const rise=up/reach, run=out/reach;
  return {
    reach,centre,
    offset:(side,climb,lean)=>[side,climb*run+lean*rise,lean*run-climb*rise],
    measure:(x,y,z)=>[x,y*run-z*rise,y*rise+z*run],
    read:eye=>{
      const y=eye.y-seat.y, z=eye.z-seat.z;
      return {side:eye.x-seat.x,climb:y*run-z*rise,lean:y*rise+z*run};
    },
  };
}
