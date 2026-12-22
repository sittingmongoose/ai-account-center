import * as THREE from 'three';

function putVector(words, offset, value) {
  if (value.isColor) {
    words[offset] = value.r;
    words[offset+1] = value.g;
    words[offset+2] = value.b;
  } else {
    words[offset] = value.x;
    words[offset+1] = value.y;
    if (value.z !== undefined) words[offset+2] = value.z;
    if (value.w !== undefined) words[offset+3] = value.w;
  }
}

function putArray(words, start, type, count, array) {
  const stride = type === 'float' ? 1 : +type.at(-1);
  const list = typeof array[0] !== 'number';
  for (let i = 0; i<count; i++) {
    const offset = start + i*4;
    if (list && array[i]) putVector(words,offset,array[i]);
    else for (let j=0;j<stride;j++) words[offset+j] = array[i*stride+j] ?? 0;
  }
}

export function constants() {
  const projection = {elements:new Float32Array(16)};
  const view = {elements:new Float32Array(16)};
  let inverse;
  const builtins = Object.create(null);
  builtins.projectionMatrix = projection;
  const shift = builtins.aacProjectionOffset = new THREE.Vector2();
  const paneSize = builtins.aacPaneSize = new THREE.Vector2();
  function prepare(camera, height, width, panelHeight, jx, jy) {
    const source=camera.projectionMatrix.elements;
    projection.elements.set(source);
    shift.set(2*jx/width,-2*jy/panelHeight);
    projection.elements[8]=source[8]-shift.x;
    projection.elements[9]=source[9]-shift.y;
    inverse=camera.matrixWorldInverse;
    view.elements.set(inverse.elements);
    builtins.viewMatrix=view;
    builtins.cameraPosition = camera.position;
    builtins.aacViewportHeight = height;
    paneSize.set(width,panelHeight);
  }
  function write(words, bits, start, mesh, draw, repeated=false) {
    const mat = mesh.material;
    builtins.modelMatrix = mesh.matrixWorld;
    if (draw.view) builtins.modelViewMatrix = mesh.modelViewMatrix.multiplyMatrices(inverse, mesh.matrixWorld);
    if (draw.inverse) builtins.normalMatrix = mesh.normalMatrix.getNormalMatrix(mesh.modelViewMatrix);
    if(repeated) return draw.layout.panel(words,bits,start,mesh,builtins,putVector,putArray);
    if(draw.layout.write) return draw.layout.write(words,bits,start,mesh,builtins,putVector,putArray);
    for (const {name,offset,type,count} of draw.layout.uniforms) {
      const index = start + (offset>>2);
      const value = builtins[name] ?? (mat.isShaderMaterial ? mat.uniforms[name]?.value : name==='tint' ? mat.color : mat.opacity);
      if (value == null) throw Error('Missing uniform ' + name + ' on ' + mesh.name);
      if (count>1) putArray(words,index,type,count,value);
      else if (type==='float') words[index] = value;
      else if (type==='int') bits[index] = value;
      else if (type==='mat4') words.set(value.elements,index);
      else if (type==='mat3') {
        const matrix=value.elements;
        for (let i=0;i<9;i++) words[index+i+Math.floor(i/3)] = matrix[i];
      } else if (Array.isArray(value) || ArrayBuffer.isView(value)) {
        for (let i=0; i<+type.at(-1); i++) words[index+i] = value[i];
      } else putVector(words,index,value);
    }
  }
  return { prepare, write };
}
