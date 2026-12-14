import { createWorld } from '../../web-dashboard/hologram/stage.js';
import { scenePacket } from './packet.js';
import { calibrationModel, windingTime } from './instrument.js';
import { tabletop } from './tabletop.js';
import { pickHistory } from './picking.js';
import { skyMotion } from './sky-motion.js';

export function metalWorld(layouts, label, bind) {
  const output = scenePacket(layouts,label,bind);
  const picks = pickHistory();
  const backdrop = skyMotion();
  let frameID = 0, temporal = false, sky;
  output.remember = (model,passes,rows,visible,uniforms) => {
    picks.remember(frameID,model,passes,rows);
    sky = temporal && visible ? backdrop(visible.kind,passes[0].camera.position,uniforms) : null;
  };
  output.surround = tabletop().update;
  const stage = createWorld(output);
  let bounds, instrument, aligning=false, cycle, elapsed=0;
  return {
    set(...args) {
      picks.reset();
      if (!stage.set(...args)) output.stageEntry(false);
    },
    get settled() { return stage.settled; },
    stageEntry: output.stageEntry,
    get risePose() { return aligning ? {cycle,elapsed} : undefined; },
    set risePose(pose) {
      cycle=pose?.cycle;
      elapsed=pose?.elapsed ?? 0;
    },
    get exitPose() { return stage.exitPose; },
    get pagePose() { return stage.pagePose; },
    set pagePose(pose) { stage.pagePose=pose; },
    get inspected() { return stage.inspected; },
    set inspected(on) { stage.inspected=on; },
    restart() { picks.reset(); stage.restart(); },
    pin: picks.pin,
    point(x,y,id) {
      if (aligning && id==null) return null;
      const hit = picks.point(stage.point,x,y,id);
      return hit?.item ? {id:hit.item.id, point:hit.point} : null;
    },
    frame({size,config,eye,reference,progress,time,effects,delta,control,quality=1,jx=0,jy=0,sequence}) {
      frameID=sequence ?? frameID+1;
      if (progress>=1) output.stageEntry(false);
      temporal = !!(jx || jy);
      output.size(size,jx,jy);
      aligning=config.mode==='duo' && config.instrument===true;
      if (aligning) {
        if (cycle!==config.raise) elapsed=0;
        cycle=config.raise;
        elapsed=!cycle || !effects || delta>=500 ? windingTime : Math.min(windingTime,elapsed+Math.min(65,delta||0));
        return (instrument??=calibrationModel()).render(output,size,config,eye,Math.min(1,elapsed/1850),reference,elapsed/windingTime);
      }
      cycle=undefined;
      if (bounds !== size) {
        bounds = size;
        stage.resize();
      }
      stage.resolution(quality);
      if (!stage.frame(config,eye,progress,time,effects,delta,control)) return null;
      const packet = output.result(stage.changing);
      if (sky) packet.skyMotion = sky;
      if (stage.dissolve) packet.dissolve=stage.dissolve;
      if (stage.defocus) packet.defocus=stage.defocus;
      if (stage.retainField) packet.retainField=true;
      if (stage.soundKind) {
        packet.soundKind = stage.soundKind;
        packet.soundTime = stage.soundTime;
      }
      if (stage.soundPan) packet.soundPan = stage.soundPan.slice();
      if (stage.soundLevels) packet.soundLevels = stage.soundLevels.slice();
      return packet;
    },
    dispose() { picks.reset(); instrument?.dispose(); stage.dispose(); },
  };
}
