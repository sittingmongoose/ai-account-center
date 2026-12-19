import { windpump } from './farm-windpump.js';
import { farmGrain } from './farm-light.js';
import { granary } from './granary.js';
import { wheat } from './wheat.js';

export function prairie(kit) {
  const span = Math.max(0,kit.exhibit.items.length-1)*5.2;
  const centers = kit.exhibit.items.map((_,i) => -3-span+10.4*i);
  const grain = farmGrain(kit);
  const {phase}=kit;
  const height={value:1};
  phase.towerHeight=height;
  kit.prepareView(()=>{
    const seat=phase.config?.seat?.y??phase.config?.eyeY??260;
    height.value=phase.folded&&phase.config?.tabletop ?
      1+.41*Math.min(1,Math.max(0,(seat-160)/120))*(phase.sweep?.value??1)*(1-(phase.closeup||0)):1;
  });
  wheat(kit,span,grain);
  granary(kit,centers,grain);
  windpump(kit);
}
