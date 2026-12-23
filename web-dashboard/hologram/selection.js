export function sameReadings(a,b) {
  if (!a || !b) return false;
  if (a === b) return true;
  const keys = Object.keys(a);
  return keys.length===Object.keys(b).length && keys.every(key=>a[key]===b[key]);
}

export function selectionLayer(kit, build, affected = () => true, parent = kit.root, shared) {
  if (!kit.onSelection) return build(kit);
  const callbacks = {};
  const mounted = [];
  let current = kit.selected;
  let value;
  function create(id) {
    const child = {...kit, selected: id};
    for (const hook of ['prepareView','animate','tick','follow','detail']) {
      child[hook] = fn => {
        if (!callbacks[hook]) {
          const list = callbacks[hook] = [];
          kit[hook]((first,second) => { for (const update of list) update(first,second); });
        }
        callbacks[hook].push(fn);
      };
    }
    const start = parent.children.length;
    value = build(child);
    for (let i=start; i<parent.children.length; i++) mounted.push(parent.children[i]);
  }
  kit.onSelection(id=>{
    if (id === current) return;
    const before=current;
    current=id;
    if (!affected(id,before)) return;
    for (const list of Object.values(callbacks)) list.length=0;
    for (const node of mounted.splice(0)) kit.retire(node,shared);
    create(id);
  });
  create(current);
  if (typeof value === 'function') return arg=>value(arg);
  return value;
}
