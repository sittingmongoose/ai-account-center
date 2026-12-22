let source;
const origins=new WeakMap();

export function scenerySource(next) {
  source=next;
}

function remember(name,value) {
  if (value?.isBufferGeometry) {
    const array=value.attributes.position?.array;
    if (array) origins.set(array,[name,'position']);
  } else if (ArrayBuffer.isView(value)) origins.set(value,[name]);
  return value;
}

export function scenery(name,build) {
  if (!source) return build();
  const ready=source.read?.(name);
  if (ready!==undefined) return remember(name,ready);
  const value=build();
  source.collect?.(name,value);
  return remember(name,value);
}

export function sceneryCopy(copy,original) {
  const origin=origins.get(original);
  if (origin) origins.set(copy,origin);
  return copy;
}

export function bakedScenery(value,suffix,derive) {
  const origin=origins.get(value);
  if (!origin || !source) return undefined;
  const [name,attribute]=origin, key=name+suffix;
  if (source.read) return source.has?.(key) ? source.read(key) : undefined;
  source.derive?.(name,attribute,key,derive);
  return undefined;
}

export function derivedScenery(value,suffix,build) {
  const origin=origins.get(value);
  return origin ? scenery(origin[0]+suffix,build) : build();
}

export function optionalScenery(name,build,absent=build) {
  return !source || (source.read && !source.has?.(name)) ? absent() : scenery(name,build);
}

export function scenerySet(name,build) {
  let contents;
  return key=>scenery(name+'/'+key,()=>(contents??=build())[key]);
}

export function imprint(name,width,height) {
  const recorded=source?.read?.(name);
  if (recorded!==undefined) {
    if (recorded.length!==width*height) throw Error('Scenery map size changed for '+name);
    return {pixels:recorded,ready:true};
  }
  const pixels=new Uint8Array(width*height);
  source?.collect?.(name,pixels);
  return {pixels,ready:false};
}
