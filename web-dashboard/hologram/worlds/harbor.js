import { selectionLayer } from '../selection.js';
import { metalwork, berth } from './cargo.js';
import { breakwater } from './breakwater.js';

export function harbor(kit) {
  const batch = metalwork(kit);
  const items = kit.exhibit.items;
  const lane = Math.min(7.5,38/Math.max(1,items.length-1));
  breakwater(kit,batch,lane);
  items.forEach((item,i)=>selectionLayer(kit,
    part=>berth(part,batch,item,i,(i-(items.length-1)/2)*lane),
    (id,old)=>item.id===id || item.id===old,kit.root,batch.material));
}
