import './glacier.js';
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

globalThis.__aacOpen = (layouts,scenery) => {
  installScenery(scenery,globalThis.__aacScenery);
  const model = metalWorld(layouts, nativeCaption, globalThis.__aacBind);
  const filter = presentationEye();
  let config, size, exhibit, selected;
  let direct = {};
  return {
    set(json,pending) {
      const change = JSON.parse(json);
      if (change.reason !== 'selection' || 'chart' in change) exhibit = change;
      else if (pending) exhibit=JSON.parse(pending);
      if (!exhibit) throw Error('Selection without a scene');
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
      size=settings.size;
    },
    control(json) { direct=JSON.parse(json); },
    pose(time,x,y,z,valid,now) {
      filter.receive({time,x,y,z,valid,world:true},now);
    },
    recenter() { filter.reset(config); },
    capture(page=false,departing=false) {
      if (!config || !size) return '';
      const pose=departing ? model.exitPose : page ? model.pagePose : undefined;
      if (page && (direct.inspect || direct.spread)) return '';
      if (page || departing ? !pose : !model.settled) return '';
      return JSON.stringify({config,size,direct,pose,departing,rise:model.risePose,inspected:model.inspected,filter:filter.capture()});
    },
    restore(json) {
      const source=JSON.parse(json);
      ({config,size,direct}=source);
      model.stageEntry(source.departing);
      model.inspected=source.inspected;
      model.risePose=source.rise;
      if (source.pose) model.pagePose=source.pose;
      filter.restore(source.filter);
    },
    frame(width,height,outputWidth,outputHeight,quality,jx,jy,progress,time,effects,delta,now,tracking,sequence) {
      if (!size || !config) return null;
      if (size.bufferWidth!==width || size.bufferHeight!==height ||
        size.outputWidth!==outputWidth || size.outputHeight!==outputHeight) {
        size={...size,bufferWidth:width,bufferHeight:height,outputWidth,outputHeight};
      }
      const eye=tracking ? filter.sample(now,delta || 8,config).eye : filter.manual(config);
      const reference=config.instrument || config.tabletop ? filter.reference(config) : null;
      const view=reference && !config.instrument ? {...config,seat:reference} : config;
      return model.frame({size,config:view,eye,reference,progress,time,effects,delta,control:direct,quality,jx,jy,sequence});
    },
    pin(id) { model.pin(id); },
    point(x,y,id) { return JSON.stringify(model.point(x,y,id)); },
    dispose() {
      readAhead(null);
      model.dispose();
    },
  };
};
