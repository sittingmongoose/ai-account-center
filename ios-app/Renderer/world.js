import { createWorld } from '../../web-dashboard/hologram/stage.js';
import { scenePacket } from './packet.js';

export function metalWorld(layouts, label, bind) {
  const output = scenePacket(layouts,label,bind);
  const stage = createWorld(output);
  let bounds;
  return {
    set: stage.set,
    get settled() { return stage.settled; },
    get pagePose() { return stage.pagePose; },
    set pagePose(pose) { stage.pagePose=pose; },
    get inspected() { return stage.inspected; },
    set inspected(on) { stage.inspected=on; },
    restart: stage.restart,
    point(x,y) {
      const hit = stage.point(x,y);
      return hit?.item ? {id:hit.item.id, point:hit.point} : null;
    },
    frame({size,config,eye,progress,time,effects,delta,control,quality=1,jx=0,jy=0}) {
      output.size(size,jx,jy);
      if (bounds !== size) {
        bounds = size;
        stage.resize();
      }
      stage.resolution(quality);
      if (!stage.frame(config,eye,progress,time,effects,delta,control)) return null;
      return output.result(stage.changing);
    },
    dispose:stage.dispose,
  };
}
