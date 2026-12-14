import { metalwork, pier, berth } from './cargo.js';
import { breakwater } from './breakwater.js';

export function harbor(kit) {
  const batch = metalwork(kit);
  const items = kit.exhibit.items;
  const lane = Math.min(7.5,38/Math.max(1,items.length-1));
  breakwater(kit,batch,lane);
  const base = pier(batch);
  items.forEach((item,i)=>berth(kit,batch,base,item,i,(i-(items.length-1)/2)*lane));
}
