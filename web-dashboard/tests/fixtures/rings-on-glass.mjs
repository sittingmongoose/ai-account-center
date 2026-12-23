import { Vector3 } from 'three';
import { calibrationModel } from '../../../ios-app/Renderer/instrument.js';

const turned = ([c, s], [a, b]) => [c * a - s * b, s * a + c * b];
const rim = 31.42, depth = 32;

function posed(point, station, { mast, rings, axis, orbit, lift }) {
  let [x, y, z] = point;
  if (station > 5.5) {
    [x, z] = turned([orbit.x, orbit.y], [x, z - depth]);
    z += depth;
  } else if (station > 0.5) {
    let up = y - 8.6, out = z - depth;
    if (station > 2.5) {
      [up, out] = turned([0.89156829, 0.45288629], [up - 25.4, out]);
      if (station > 3.5) [x, out] = turned(station > 4.5 ? [axis.x, -axis.y] : [rings.z, -rings.w], [x, out]);
      [up, out] = turned([rings.x, rings.y], [up, out]);
      up += 25.4;
    }
    if (station < 1.5 || station > 2.5) {
      const heading = 0.08 + 0.68 * mast.z;
      [x, out] = turned([Math.cos(heading), -Math.sin(heading)], [x, out]);
      up += mast.z * 11.5;
    } else up *= mast.z;
    [up, out] = turned([mast.x, mast.y], [up, out]);
    y = up + 8.6;
    z = out + depth;
  }
  return [x, y + lift.x, z];
}

export function ringsModel() {
  const model = calibrationModel();
  function glass(size, config, eye, rise = 1, winding = rise) {
    const area = { left: size.width, right: 0, top: size.height, bottom: 0 };
    model.render({
      begin() {}, present() {}, result() {},
      draw(scene, { camera, y: floor, height }) {
        const body = scene.children[2], at = new Vector3();
        const values = Object.fromEntries(Object.entries(body.material.uniforms).map(([name, { value }]) => [name, value]));
        const { position, station, finish } = body.geometry.attributes;
        const place = ([x, y, z]) => {
          at.set(x, y, z).applyMatrix4(body.matrixWorld).project(camera);
          if (Math.max(Math.abs(at.x), Math.abs(at.y), Math.abs(at.z)) > 1) return;
          const across = (at.x / 2 + 0.5) * size.width, down = (1 - (floor + (at.y / 2 + 0.5) * height) / size.bufferHeight) * size.height;
          area.left = Math.min(area.left, across);
          area.right = Math.max(area.right, across);
          area.top = Math.min(area.top, down);
          area.bottom = Math.max(area.bottom, down);
        };
        for (let i = 0; i < position.count; i++) {
          if (finish.getX(i) > 3.5) continue;
          const point = posed([position.getX(i), position.getY(i), position.getZ(i)], station.getX(i), values);
          if (point[1] >= 0) place(point);
        }
        if (floor === 0) for (let i = 0; i < 96; i++) place([rim * Math.sin(i * Math.PI / 48), 0, depth + rim * Math.cos(i * Math.PI / 48)]);
      },
    }, size, config, eye, rise, undefined, winding);
    return area;
  }
  return { glass, dispose: model.dispose };
}
