import { Matrix3, Vector3 } from 'three';

const scenes = ['skyline','columns','ribbon','ring','stack','deck','beams','heat'];

export function skyMotion() {
  const basis = new Matrix3(), rotation = new Matrix3(), crown = new Vector3();
  const data = new Float32Array(12);
  function plane(x,y,z,a,b,c) {
    basis.set(1-x*a,-x*b,-x*c, -y*a,1-y*b,-y*c, -z*a,-z*b,1-z*c);
  }
  function turn(s,c) {
    rotation.set(c,0,-s, 0,1,0, s,0,c);
  }
  return function sample(kind,eye,u) {
    const id = scenes.indexOf(kind)+1;
    if (!id) return null;
    basis.identity();
    const folded = (u.horizon?.value ?? u.outlook?.value) > .5;
    let azimuth=0, elevation=0;
    if (kind==='heat') {
      if (folded) {
        const y=eye.y-u.waterLevel.value, z=eye.z+47;
        azimuth=Math.atan2(eye.x,Math.hypot(y,z));
        elevation=Math.atan2(y,z);
      }
    } else if (kind==='ring' || kind==='ribbon') {
      if (folded) {
        const y=eye.y-39, z=eye.z+28, d=.72*y+.694*z+30;
        plane(eye.x,y,z,0,.72/d,.694/d);
      }
    } else if (kind==='beams') {
      const {x,y,z}=u.eye.value, axis=u.portAxis.value, swing=u.swing.value;
      const d=x*axis.x+z*axis.y-axis.z*(1-.635*axis.w);
      plane(x,y,z,axis.x/d,0,axis.y/d);
      turn(swing.x,swing.y);
      basis.multiply(rotation);
    } else {
      const {x,y,z}=u.skyOffset.value, axis=u.skyAxis.value;
      plane(x,y,z,0,axis.x,axis.y);
      if (kind==='columns') {
        crown.copy(u.stormCrown.value).sub(eye).applyMatrix3(basis).normalize();
        azimuth=Math.atan2(crown.x,-crown.z);
        elevation=Math.asin(crown.y);
      } else if (kind==='deck') {
        const m=u.metropolis.value, yaw=u.heading.value;
        azimuth=Math.atan2(eye.x-m.x-x,eye.z-m.z-z+113*m.w)
          +(.39*Math.sin(yaw)+.14*(Math.cos(yaw)-1))/(folded?3.35:1.42);
        elevation=Math.atan2(eye.y-m.y-y,eye.z-m.z-z+96*m.w);
      } else if (kind==='stack') {
        const yaw=u.heading.value;
        turn(Math.sin(yaw),Math.cos(yaw));
        basis.premultiply(rotation);
      }
    }
    basis.toArray(data);
    data[9]=azimuth;
    data[10]=elevation;
    data[11]=folded ? id : -id;
    return data;
  };
}
