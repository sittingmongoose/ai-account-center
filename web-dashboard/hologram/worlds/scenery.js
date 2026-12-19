let source;

export function scenerySource(next) {
  source=next;
}

export function scenery(name,build) {
  if (!source) return build();
  const ready=source.read?.(name);
  if (ready!==undefined) return ready;
  const value=build();
  source.collect?.(name,value);
  return value;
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
