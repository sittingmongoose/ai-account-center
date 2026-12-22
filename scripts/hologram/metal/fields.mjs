const context = new Set(['projectionMatrix','modelViewMatrix','modelMatrix','normalMatrix','viewMatrix','cameraPosition','aacProjectionOffset','aacViewportHeight','aacPaneSize']);

const dimensions = new Map([
  ['int',4],['float',4],['vec2',8],['vec3',12],['vec4',16],['mat3',48],['mat4',64],
]);

export function validateLayout({bytes,uniforms}) {
  if(!Number.isSafeInteger(bytes) || bytes<0 || bytes%16 || !Array.isArray(uniforms)) throw Error('Invalid Metal block');
  let end=0;
  const names=new Set();
  for (const {name,type,count,offset} of uniforms) {
    const size=dimensions.get(type);
    const array=count>1;
    const alignment=array || size>=12 ? 16 : size;
    if(!size || typeof name!=='string' || !name || names.has(name) ||
        !Number.isSafeInteger(offset) || offset<end || offset%alignment ||
        !Number.isSafeInteger(count) || count<1 || (array && (type==='int' || size>16))) {
      throw Error('Invalid Metal field '+name);
    }
    names.add(name);
    end=offset+(array ? count*16 : size);
    if(!Number.isSafeInteger(end) || end>bytes) throw Error('Metal field exceeds block '+name);
  }
}

function field({name,offset,type,count}) {
  const at='s+'+(offset/4);
  const key=JSON.stringify(name);
  const value=context.has(name) ? 'b['+key+']'
    : '(m.isShaderMaterial?m.uniforms['+key+']?.value:m.'+(name==='tint'?'color':'opacity')+')';
  const read=`v=${value};if(v==null)throw Error("Missing uniform "+${key}+" on "+n.name);`;
  if(count>1) return read+'a(w,'+at+','+JSON.stringify(type)+','+count+',v);';
  if(type==='float' || type==='int') return read+(type==='int'?'i':'w')+'['+at+']=v;';
  if(type==='mat4') return read+'w.set(v.elements,'+at+');';
  if(type==='mat3') return read+'v=v.elements;'+Array.from({length:9},(_,k)=>'w['+at+'+'+(k+Math.floor(k/3))+']=v['+k+'];').join('');
  if(!/^vec[234]$/.test(type)) throw Error('Unexpected Metal type '+type);
  return read+'if(Array.isArray(v)||ArrayBuffer.isView(v)){'+Array.from({length:+type.at(-1)},(_,k)=>'w['+at+'+'+k+']=v['+k+'];').join('')+'}else p(w,'+at+',v);';
}

export function nativeLayouts(layouts) {
  const programs = Object.entries(layouts).map(([id,layout])=>{
    validateLayout(layout);
    const base=JSON.stringify(layout);
    const writes=layout.uniforms.map(field).join('');
    const view=layout.uniforms.filter(f=>context.has(f.name)&&f.name!=='modelMatrix').map(field).join('');
    return `[${JSON.stringify(id)}]:{...${base},write(w,i,s,n,b,p,a){let v,m=n.material;${writes}},panel(w,i,s,n,b,p,a){let v;${view}}}`;
  });
  return '{'+programs.join(',')+'}';
}
