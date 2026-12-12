import './glacier.js';
import './shadows.js';
import { installScenery } from './scenery.js';
import { metalWorld } from './world.js';
import { pageOf } from '../../web-dashboard/hologram/stage.js';
import { nativeCaption } from './labels.js';
import { readAhead } from './readAhead.js';
import { eyeFilter } from '../../web-dashboard/hologram/eye.js';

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
  const filter = eyeFilter();
  let config, size, exhibit, selected;
  let direct = {};
  return {
    set(json) {
      const change = JSON.parse(json);
      if (change.reason !== 'selection' || 'chart' in change) exhibit = change;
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
      size=settings.size;
    },
    control(json) { direct=JSON.parse(json); },
    pose(time,x,y,z,valid,now) {
      filter.receive({time,x,y,z,valid,world:true},now);
    },
    recenter() { filter.reset(); },
    capture(page=false) {
      if (!config || !size) return '';
      const pose=page ? model.pagePose : undefined;
      if (page ? !pose || direct.inspect || direct.spread : !model.settled) return '';
      return JSON.stringify({config,size,direct,pose,inspected:model.inspected,filter:filter.capture()});
    },
    restore(json) {
      const source=JSON.parse(json);
      ({config,size,direct}=source);
      model.inspected=source.inspected;
      if (source.pose) model.pagePose=source.pose;
      filter.restore(source.filter);
    },
    frame(width,height,outputWidth,outputHeight,quality,jx,jy,progress,time,effects,delta,now,tracking) {
      if (!size || !config) return null;
      if (size.bufferWidth!==width || size.bufferHeight!==height ||
        size.outputWidth!==outputWidth || size.outputHeight!==outputHeight) {
        size={...size,bufferWidth:width,bufferHeight:height,outputWidth,outputHeight};
      }
      const eye=tracking ? filter.sample(now,delta || 8,config).eye : undefined;
      return model.frame({size,config,eye,progress,time,effects,delta,control:direct,quality,jx,jy});
    },
    point(x,y) { return JSON.stringify(model.point(x,y)); },
    dispose() {
      readAhead(null);
      model.dispose();
    },
  };
};
