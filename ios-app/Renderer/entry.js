import './glacier.js';
import { compareParallax } from './study.js';
import './shadows.js';
import { installScenery } from './scenery.js';
import { metalWorld } from './world.js';
import { pageOf } from '../../web-dashboard/hologram/stage.js';
import { nativeCaption } from './labels.js';
import { readAhead } from './readAhead.js';
import { presentationEye } from './presentation-eye.js';
import { defaultEye } from '../../web-dashboard/hologram/eye.js';

if (typeof globalThis.atob !== 'function') {
  globalThis.atob = input => {
    const bytes = globalThis.__aacBase64(input);
    if (!bytes) throw Error('Invalid mesh data');
    let text = '';
    for (let i=0; i<bytes.length; i+=8192) text+=String.fromCharCode(...bytes.subarray(i,i+8192));
    return text;
  };
}

const approvedMargins = { top: 64, bottom: 90 };
const withRoom = size => ({ top: approvedMargins.top, bottom: size.height - approvedMargins.bottom, ...size });

globalThis.__aacOpen = (layouts,scenery) => {
  installScenery(scenery,globalThis.__aacScenery);
  const model = metalWorld(layouts, nativeCaption, globalThis.__aacBind);
  const filter = presentationEye();
  const compare=compareParallax();
  let config, size, exhibit, selected;
  let direct = {};
  let viewBase = null, viewCopy = null, shownTime = -1, shownEye = null;
  const frameReq = { size: null, config: null, eye: null, reference: null, progress: 0, time: 0, effects: false, delta: 0, control: null, quality: 1, jx: 0, jy: 0, sequence: 0 };
  const sightEye = { x: 0, y: 0, z: 0, growth: 1 };
  const sightSeat = { x: 0, y: 0, z: 0 };
  return {
    set(json,pending) {
      const change = JSON.parse(json);
      if ('chart' in change) exhibit = change;
      else if (pending) exhibit=JSON.parse(pending);
      if (!exhibit) throw Error('Selection without a scene');
      if (change.finish) exhibit = {...exhibit,finish:change.finish};
      model.set(exhibit.chart,change.selected,exhibit.finish,exhibit.dark,change.reason,change.direction);
      selected=change.selected;
      const {chart}=exhibit;
      readAhead(chart,selected,exhibit.dark,change.direction);
      if (chart?.id!=='models' || chart.kind!=='stack') return '';
      const page=pageOf(chart,selected);
      if (page.items.length===chart.items.length) return '';
      const index=chart.items.findIndex(item=>item.id===selected);
      if (index<0) return '';
      const ahead=page.start+page.items.length;
      const behind=page.start-1;
      const distance=ahead+behind-2*index;
      const next=distance<0 || (distance===0 && change.direction!==-1) ? ahead : behind;
      const target=chart.items[(next+chart.items.length)%chart.items.length].id;
      return JSON.stringify({selected,target,here:page.items.map(item=>item.id),
        there:pageOf(chart,target).items.map(item=>item.id)});
    },
    depart(json) {
      if (!config || !size || config.instrument || !(model.settled || model.exitPose)) return 0;
      const {chart,selected,finish,dark,reason,direction}=JSON.parse(json);
      if (!chart || reason!=='exhibit' && reason!=='style') return 0;
      model.set(chart,selected,finish,dark,reason,direction,true);
      return model.exitPose.cut;
    },
    neighboringPage(target) {
      return JSON.stringify({...exhibit,selected:target,reason:'refresh'});
    },
    crossing(json) {
      const change=JSON.parse(json);
      if (change.reason!=='selection' || 'chart' in change || !model.pagePose ||
        direct.inspect || direct.spread) return '';
      return change.selected ?? '';
    },
    restart() { model.restart(); },
    configure(json) {
      const settings=JSON.parse(json);
      config=settings.config;
      if(config.tabletop && config.mode==='duo' && !config.instrument && !config.seat) {
        config.seat=defaultEye(config);
        config.seat.x=0;
      }
      if (config.auto && config.halfBendMm>0 && config.angle>=90 && config.angle<=150) {
        config.bendRadius=config.halfBendMm*360/(Math.PI*(180-config.angle));
      }
      size=withRoom(settings.size);
    },
    control(json) { direct=JSON.parse(json); },
    pose(time,x,y,z,valid,now) {
      filter.receive({time,x,y,z,valid,world:true},now,config);
    },
    recenter() {
      filter.reset(config);
      compare.recenter(direct.wave===4 ? direct.pulse : undefined);
    },
    capture(page=false,departing=false) {
      if (!config || !size) return '';
      const pose=departing ? model.exitPose : page ? model.pagePose : model.entryPose;
      if (!pose || page && (direct.inspect || direct.spread)) return '';
      return JSON.stringify({config,size,direct,pose,departing,rise:model.risePose,filter:filter.capture(),study:compare.capture()});
    },
    restore(json) {
      const source=JSON.parse(json);
      ({config,size,direct}=source);
      model.stageEntry(source.departing);
      model.risePose=source.rise;
      model.entryPose=source.pose;
      filter.restore(source.filter);
      compare.restore(source.study);
    },
    frame(width,height,outputWidth,outputHeight,quality,jx,jy,progress,time,effects,delta,now,tracking,sequence) {
      shownTime=-1;
      if (!size || !config) return null;
      if (size.bufferWidth!==width || size.bufferHeight!==height ||
        size.outputWidth!==outputWidth || size.outputHeight!==outputHeight) {
        size={...size,bufferWidth:width,bufferHeight:height,outputWidth,outputHeight};
      }
      const pose=tracking && filter.sample(now,delta || 8,config);
      shownTime=pose && pose.valid && !pose.held ? pose.time : -1;
      let eye=pose ? pose.eye : filter.manual(config);
      const reference=config.instrument || config.tabletop ? filter.reference(config) : null;
      const needStand=(direct.stand===2 || direct.stand===3) && config.mode==='duo' && config.tabletop && !config.instrument && !direct.noMotion;
      const needSight=!!(config.sightOffset || config.sightHeight || config.sightDistance);
      let view=config;
      if ((reference && !config.instrument) || needStand || needSight) {
        if (viewBase!==config) { viewBase=config; viewCopy={...config}; }
        view=viewCopy;
        view.seat=reference && !config.instrument ? reference : config.seat;
        view.stand=needStand ? direct.stand : config.stand;
      }
      if(Number.isFinite(config.motionSample)) time=config.motionSample;
      let offset=config.sightOffset;
      if (offset>=1000) {
        const t=now*.001;
        const cycle=Math.sin(t*2*Math.PI*.5);
        const horizontal=offset===1001 ? .5 : offset===1002 ? 6 : offset===1003 ? 24 : offset===1004 ? 1.5 : 0;
        offset=horizontal*cycle;
      }
      if(needSight) {
        if (!view.seat) {
          sightSeat.x=config.eyeX; sightSeat.y=config.eyeY; sightSeat.z=config.eyeZ;
          view.seat=sightSeat;
        }
        sightEye.x=(eye?.x??config.eyeX)+(offset??0);
        sightEye.y=(eye?.y??config.eyeY)+(config.sightHeight??0);
        sightEye.z=(eye?.z??config.eyeZ)+(config.sightDistance??0);
        sightEye.growth=eye?.growth??1;
        eye=sightEye;
      }
      frameReq.size=size; frameReq.config=view; frameReq.reference=reference;
      frameReq.progress=progress; frameReq.time=time; frameReq.effects=effects;
      frameReq.delta=delta; frameReq.quality=quality; frameReq.jx=jx; frameReq.jy=jy;
      frameReq.sequence=sequence;
      if (config.sightOffset>=1010) {
        const d={...direct,wave:config.sightOffset<1020?3:2,travel:config.sightOffset%10===1?.5:config.sightOffset%10===2?6:20,rate:.5};
        shownEye=frameReq.eye=compare(config,eye,d,now,true,true);
        frameReq.control=d;
        return model.frame(frameReq);
      }
      shownEye=frameReq.eye=compare(config,eye,direct,now,effects,!tracking || pose?.fresh);
      frameReq.control=direct;
      return model.frame(frameReq);
    },
    get eyeTime() { return shownTime; },
    get shownGrowth() { return shownEye?.growth ?? 1; },
    get shownEye() { return shownEye ? [shownEye.x,shownEye.y,shownEye.z] : []; },
    pin(id) { model.pin(id); },
    point(x,y,id,touch) {
      if (direct.wave===4) compare.cancel(direct.pulse);
      return JSON.stringify(model.point(x,y,id,touch));
    },
    dispose() {
      readAhead(null);
      model.dispose();
    },
  };
};
