import {PerspectiveCamera, Vector4} from 'three';

function copyPanel(source, target) {
  if (!target) {
    const camera=new PerspectiveCamera();
    camera.matrixAutoUpdate=camera.matrixWorldAutoUpdate=false;
    target={camera,curve:new Float64Array(8),rim:new Vector4()};
  }
  target.camera.matrixWorld.copy(source.camera.matrixWorld);
  target.camera.matrixWorldInverse.copy(source.camera.matrixWorldInverse);
  target.camera.projectionMatrixInverse.copy(source.camera.projectionMatrixInverse);
  target.y=source.y;
  target.height=source.height;
  target.halfWidthMm=source.halfWidthMm;
  target.nearMm=source.nearMm;
  target.farMm=source.farMm;
  target.frameDepth=source.frameDepth;
  if(source.frameDepth) target.rim.copy(source.rim);
  target.arc=source.arc && target.curve;
  if(source.arc) target.curve.set(source.arc);
  return target;
}

function structure(model) {
  const nodes=[], instances=[], values=[], invalidators=[], opacities=[];
  function visit(node, selectable) {
    selectable ||= model.targets.has(node);
    nodes.push(node);
    if (node.isInstancedMesh && (selectable || node.userData.overlay)) instances.push({node});
    if (node.pickInputs) values.push(...node.pickInputs);
    if (node.invalidatePick) invalidators.push(node.invalidatePick);
    if (node.userData.readingId!==undefined && 'opacity' in node.userData) opacities.push(node.userData);
    for (const child of node.children) visit(child,selectable);
  }
  visit(model.root,false);
  visit(model.expanded,false);
  const width=nodes.length*17;
  const fade=width+4*values.length;
  const spacing=fade+opacities.length;
  function snapshot(frame) {
    const data=frame.data ??= new Float64Array(spacing);
    for(let i=0;i<opacities.length;i++) data[fade+i]=opacities[i].opacity;
    for(let i=0;i<nodes.length;i++) {
      const node=nodes[i];
      node.matrixWorld.toArray(data,17*i);
      data[17*i+16]=node.layers.mask*2 + +node.visible;
    }
    for(let i=0;i<values.length;i++) {
      const v=values[i];
      if (v.toArray) v.toArray(data,width+4*i);
      else data[width+4*i]=v.value;
    }
    for(let i=0;i<instances.length;i++) {
      const slot=instances[i], mesh=slot.node, attr=mesh.instanceMatrix;
      if (slot.attr!==attr || slot.version!==attr.version || slot.state.count!==mesh.count) {
        slot.attr=attr;
        slot.version=attr.version;
        slot.state={count:mesh.count,array:attr.array.slice(0,16*mesh.count),items:mesh.userData.cells?.slice()};
      }
      frame.instances[i]=slot.state;
    }
  }
  function swap(frame) {
    const data=frame.data;
    for(let i=0;i<opacities.length;i++) {
      const opacity=opacities[i].opacity;
      opacities[i].opacity=data[fade+i];
      data[fade+i]=opacity;
    }
    for(let i=0;i<nodes.length;i++){
      const node=nodes[i], elements=node.matrixWorld.elements;
      let k=17*i;
      for(let j=0;j<16;j++,k++){
        const tmp=elements[j];
        elements[j]=data[k];
        data[k]=tmp;
      }
      const flags=data[k];
      data[k]=node.layers.mask*2 + +node.visible;
      node.visible=!!(flags&1);
      node.layers.mask=Math.floor(flags/2);
    }
    for(let i=0;i<values.length;i++) {
      const v=values[i], k=width+4*i;
      if (v.toArray) {
        const tmp=v.toArray();
        v.fromArray(data,k);
        data.set(tmp,k);
      } else {
        const tmp=v.value;
        v.value=data[k];
        data[k]=tmp;
      }
    }
    for(let i=0;i<instances.length;i++) {
      const mesh=instances[i].node, attr=mesh.instanceMatrix;
      const state=frame.instances[i];
      frame.instances[i]={array:attr.array,count:mesh.count,items:mesh.userData.cells,sphere:mesh.boundingSphere};
      mesh.boundingSphere=state.sphere ?? null;
      attr.array=state.array;
      mesh.count=state.count;
      if(state.items) mesh.userData.cells=state.items;
    }
    for (const invalidate of invalidators) invalidate();
  }
  return {model,expanded:model.expanded.children.length,snapshot,swap};
}

export function pickHistory() {
  const frames=new Array(16);
  let next=0, shape, held, spare;
  function reset() {
    next=0;
    frames.fill(undefined);
    shape=held=spare=undefined;
  }
  function remember(id,model,passes,rows) {
    if (!id) return;
    let frame=frames[next];
    if(held && frame===held) {
      frame=spare;
      spare=undefined;
    }
    if (model && (shape?.model!==model || shape.expanded!==model.expanded.children.length)) shape=structure(model);
    if (!frame || frame.shape!==shape) frames[next]=frame={passes:[],instances:[],shape};
    else frames[next]=frame;
    next=(next+1)%frames.length;
    frame.id=id;
    frame.model=model;
    if (!model) return;
    frame.rows=rows;
    for(let i=0;i<passes.length;i++) frame.passes[i]=copyPanel(passes[i],frame.passes[i]);
    frame.passes.length=passes.length;
    shape.snapshot(frame);
  }
  function pin(id) {
    if(held && !frames.includes(held)) spare=held;
    held=id ? frames.find(f=>f?.id===id) : undefined;
  }
  function point(resolve,x,y,id) {
    if(id==null) return resolve(x,y);
    if (!id) return null;
    const frame=held?.id===id ? held : frames.find(f=>f?.id===id);
    if(!frame?.model || frame.model!==shape?.model) return null;
    frame.shape.swap(frame);
    try { return resolve(x,y,frame); }
    finally { frame.shape.swap(frame); }
  }
  return {remember,pin,point,reset};
}
