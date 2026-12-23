import * as THREE from 'three';

const width = 416, height = 232, density = 4, skew = .424, offsetX = 38, offsetZ = 34;

let nativeImprint, nativeLight;
export function installIceShadows(imprint, light) {
  nativeImprint = imprint;
  nativeLight = light;
}

function imprint({attributes:{position,geology},index}, heights) {
  const data = position.array, faces = index.array, field = geology.array;
  if (nativeImprint?.(data,faces,field,heights)) return;
  const u = new Float32Array(position.count), v = new Float32Array(position.count);
  for (let k=0;k<position.count;k++) {
    const x = data[k*3];
    u[k] = (x+offsetX)*density-.5;
    v[k] = (data[k*3+2]+skew*x+offsetZ)*density-.5;
  }
  for (let i=0;i<index.count;i+=3) {
    const a = faces[i], b = faces[i+1], c = faces[i+2];
    if (field[3*a+1]<0) continue;
    const ax = u[a], ay = v[a];
    const left = Math.ceil(Math.min(ax,u[b],u[c])), right = Math.floor(Math.max(ax,u[b],u[c]));
    if (left>right) continue;
    const bx = u[b]-ax, by = v[b]-ay, cx = u[c]-ax, cy = v[c]-ay;
    const area = cx*by-cy*bx;
    if (area<=0) continue;
    const back = Math.ceil(Math.min(ay,v[b],v[c])), front = Math.floor(Math.max(ay,v[b],v[c]));
    for (let j=back;j<=front;j++) {
      for (let k=left;k<=right;k++) {
        const s = ((j-ay)*cx-(k-ax)*cy)/area;
        const t = ((k-ax)*by-(j-ay)*bx)/area;
        if (s<0 || t<0 || s+t>1) continue;
        const h = data[a*3+1]*(1-s-t)+data[b*3+1]*s+data[c*3+1]*t;
        heights[j*width+k] = Math.max(heights[j*width+k],h);
      }
    }
  }
}

function shadowFront(pixels) {
  const pairs = new Uint16Array(pixels.buffer);
  let front = -width*skew;
  for (let j=height-1;j>=0 && j>front;j--) {
    const end = Math.min(width,(j-front)/skew);
    for (let i=0;i<end;i++) {
      const redGreen = pairs[2*(j*width+i)];
      if (redGreen) {
        front = Math.max(front,j-skew*i);
        break;
      }
    }
  }
  return (front+.5*(1-skew))/density-offsetZ+skew*offsetX;
}

export function glacierLight(kit) {
  const heights = new Float32Array(width*height);
  let count = 0;
  kit.root.traverse(node=>{
    if (node.name !== 'Alpine ridge') return;
    imprint(node.geometry,heights);
    count++;
  });
  if (!count) return { iceShadow:{ value:null }, iceRise:{ value:0 }, iceFront:{ value:0 } };
  const pixels = new Uint8Array(width*height*4);
  if (!nativeLight?.(heights,pixels)) for (let j=0;j<height;j++) {
    let horizon = 0, caster = 0;
    for (let i=0;i<width;i++) {
      const k = j*width+i;
      horizon -= .45/density;
      if (heights[k]>=horizon) {
        horizon = heights[k];
        caster = i;
      }
      pixels[4*k] = Math.min(255,heights[k]*160);
      pixels[4*k+1] = horizon*255/32;
      pixels[4*k+2] = Math.min(255,caster*255/300);
      pixels[4*k+3] = Math.min(255,(i-caster)*2);
    }
  }
  const map = new THREE.DataTexture(pixels,width,height);
  map.minFilter = map.magFilter = THREE.LinearFilter;
  map.needsUpdate = true;
  kit.release?.(()=>map.dispose());
  const iceRise = { value:1 };
  kit.animate(t=>iceRise.value=t);
  return { iceShadow:{value:map}, iceRise, iceFront:{value:shadowFront(pixels)} };
}
