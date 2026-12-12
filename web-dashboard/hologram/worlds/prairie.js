import { farmGrain } from './farm-light.js';
import { granary } from './granary.js';
import { wheat } from './wheat.js';

export function prairie(kit) {
  const span = Math.max(0,kit.exhibit.items.length-1)*5.2;
  const centers = kit.exhibit.items.map((_,i) => -3-span+10.4*i);
  const grain = farmGrain(kit);
  wheat(kit,span,grain);
  granary(kit,centers,grain);
}
