import * as THREE from 'three';
import { imprint } from './scenery.js';

export const courtyard={left:-44,back:-26,width:88,depth:72};
const {left,back}=courtyard;
const unit=2,columns=courtyard.width/unit,rows=courtyard.depth/unit;
const width=256,height=32;
const horizontal=512,vertical=2048;

export function roofAtlas(geometry,cloth,foliage){
  const {pixels,ready}=imprint('kyoto/overhead',width*4,height);
  const atlas=new THREE.DataTexture(pixels,width,height);
  atlas.needsUpdate=true;
  if(ready)return atlas;
  const cells=Array.from({length:columns*rows},()=>[]);
  let offset=cells.length;
  function write(at,a,b){
    if(at>=width*height||a<0||b<0||a>65535||b>65535) throw Error('Roof intersection atlas overflow');
    pixels.set([a&255,a>>8,b&255,b>>8],at*4);
  }
  const {position,finish}=geometry.attributes;
  const vertices=geometry.index.array;
  const point=i=>new THREE.Vector3().fromBufferAttribute(position,vertices[i]);
  for(let i=0;i<vertices.length;i+=3){
    const kind=finish.getX(vertices[i]);
    if(kind===cloth||kind===foliage) continue;
    const a=point(i),b=point(i+1),c=point(i+2);
    const area=(b.x-a.x)*(c.z-a.z)-(b.z-a.z)*(c.x-a.x);
    if(Math.abs(area)<1e-6) continue;
    const x0=Math.floor((Math.min(a.x,b.x,c.x)-left)/unit),x1=Math.floor((Math.max(a.x,b.x,c.x)-left)/unit);
    const z0=Math.floor((Math.min(a.z,b.z,c.z)-back)/unit),z1=Math.floor((Math.max(a.z,b.z,c.z)-back)/unit);
    if(x0<0||x1>=columns||z0<0||z1>=rows) throw Error('Outside roof intersection grid');
    for(let z=z0;z<=z1;z++)for(let x=x0;x<=x1;x++) cells[x+z*columns].push(offset);
    for(const p of [a,b,c])write(offset++,32768+Math.round(p.x*horizontal),32768+Math.round(p.z*horizontal));
    write(offset++,Math.round(a.y*vertical),Math.round(b.y*vertical));
    write(offset++,Math.round(c.y*vertical),0);
  }
  for(const [i,list] of cells.entries()){
    write(i,offset,list.length);
    for(let j=0;j<list.length;j+=2) write(offset++,list[j],list[j+1]??0);
  }
  return atlas;
}

export const rainLevel=`
  uniform sampler2D roofs;
  vec2 pairAt(int index){
    vec2 uv=vec2(index%${width},index/${width})+.5;
    vec4 word=floor(textureLod(roofs,uv/vec2(${width}.,${height}.),0.)*255.+.5);
    return word.xz+256.*word.yw;
  }
  vec3 landing(vec2 point){
    ivec2 cell=ivec2(floor((point-vec2(${left}.,${back}.))/${unit}.));
    vec3 best=vec3(0.);
    if(cell.x<0||cell.y<0||cell.x>=${columns}||cell.y>=${rows}) return best;
    ivec2 range=ivec2(pairAt(cell.y*${columns}+cell.x));
    for(int j=0;j<range.y;j+=2){
      ivec2 indices=ivec2(pairAt(range.x+j/2));
      for(int m=0;m<2;m++){
        int base=indices[m];
        if(base==0) break;
        vec2 a=pairAt(base),u=(pairAt(base+1)-a)/${horizontal}.,v=(pairAt(base+2)-a)/${horizontal}.;
        vec2 d=point-(a-32768.)/${horizontal}.;
        mat2 inverseBasis=mat2(v.y,-u.y,-v.x,u.x)/(u.x*v.y-v.x*u.y);
        vec2 t=inverseBasis*d;
        if(min(t.x,t.y)<0.||t.x+t.y>1.) continue;
        vec3 h=vec3(pairAt(base+3),pairAt(base+4).x)/${vertical}.;
        vec2 slope=h.yz-h.xx;
        float y=h.x+dot(slope,t);
        if(y>best.x) best=vec3(y,slope*inverseBasis);
      }
    }
    return best;
  }
`;
