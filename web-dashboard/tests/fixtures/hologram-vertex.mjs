const sizes={void:0,bool:1,int:1,float:1,vec2:2,vec3:3,vec4:4,mat2:4,mat4:16};
const kindOf=size=>size===1 ? 'float' : `vec${size}`;
const single={
  sin:x=>`Math.sin(${x})`,cos:x=>`Math.cos(${x})`,abs:x=>`Math.abs(${x})`,exp:x=>`Math.exp(${x})`,sqrt:x=>`Math.sqrt(${x})`,
  floor:x=>`Math.floor(${x})`,sign:x=>`Math.sign(${x})`,fract:x=>`${x}-Math.floor(${x})`,
  max:(a,b)=>`Math.max(${a},${b})`,min:(a,b)=>`Math.min(${a},${b})`,clamp:(x,a,b)=>`Math.min(${b},Math.max(${a},${x}))`,
  mix:(a,b,t)=>`${a}+(${b}-${a})*${t}`,step:(edge,x)=>`${x}<${edge} ? 0 : 1`,smoothstep:(a,b,x)=>`smooth(${a},${b},${x})`,
};
const smooth=(a,b,x)=>{ const t=Math.min(1,Math.max(0,(x-a)/(b-a))); return t*t*(3-2*t); };
const ranks=[['||'],['&&'],['==','!='],['<','>','<=','>='],['+','-'],['*','/']];

export function vertexProgram(source,matrices=[]) {
  const text=source.replace(/#ifdef AAC_METAL[^#]*#else([^#]*)#endif/g,'$1');
  const words=text.match(/\d*\.\d+|\d+\.?|[A-Za-z_]\w*|[-+*/=!<>]=|&&|\|\||\S/g);
  const declared={attribute:[['position','vec3'],['normal','vec3'],['uv','vec2']],uniform:matrices.map(name=>[name,'mat4']),varying:[['gl_Position','vec4']]};
  const routines=new Map(), scopes=[new Map()];
  let at=0, out='', temporaries=0;
  const fail=reason=>{ throw new Error(`${reason} at ${words.slice(Math.max(0,at-8),at+4).join(' ')}`); };
  const next=()=>words[at];
  const accept=word=>next()===word && ++at>0;
  const need=word=>{ if(!accept(word)) fail(`Expected ${word}`); };
  const list=(close,item)=>{
    const found=[];
    while(!accept(close)) { found.push(item()); if(next()!==close) need(','); }
    return found;
  };
  const hold=code=>{ out+=`const t${temporaries}=${code};`; return `t${temporaries++}`; };
  const scoped=fn=>{
    const outer=out;
    out='';
    scopes.push(new Map());
    fn();
    scopes.pop();
    const inner=out;
    out=outer;
    return `{${inner}}`;
  };
  const cells=(name,type)=>Array.from({length:sizes[type]},(_,k)=>`${name}$${k}`);
  const declare=(name,type,array)=>{ scopes.at(-1).set(name,{type,array,parts:cells(name,type)}); return cells(name,type); };
  const find=name=>scopes.findLast(scope=>scope.has(name))?.get(name) ?? fail(`Unknown ${name}`);
  const each=(nodes,fn)=>{
    const size=Math.max(...nodes.map(n=>n.parts.length));
    return {type:kindOf(size),parts:Array.from({length:size},(_,k)=>hold(fn(...nodes.map(n=>n.parts[n.parts.length===1 ? 0 : k]))))};
  };
  const product=(a,b)=>a.parts.map((x,k)=>`${x}*${b.parts[k]}`).join('+');
  function call(name) {
    const given=list(')',expression);
    if(name==='int') return {type:'int',parts:[hold(`Math.trunc(${given[0].parts[0]})`)]};
    if(sizes[name]) {
      const flat=given.flatMap(n=>n.parts);
      return {type:name,parts:Array.from({length:sizes[name]},(_,k)=>flat[flat.length===1 ? 0 : k])};
    }
    if(single[name]) return each(given,single[name]);
    if(name==='dot') return {type:'float',parts:[hold(product(...given))]};
    if(name==='length') return {type:'float',parts:[hold(`Math.sqrt(${product(given[0],given[0])})`)]};
    if(name==='normalize') { const size=hold(`Math.sqrt(${product(given[0],given[0])})`); return each(given,x=>`${x}/${size}`); }
    const type=routines.get(name) ?? fail(`Unknown function ${name}`);
    const result=hold(`${name}(${given.flatMap(n=>n.parts)})`);
    return {type,parts:sizes[type]===1 ? [result] : Array.from({length:sizes[type]},(_,k)=>`${result}[${k}]`)};
  }
  function primary() {
    const word=words[at++];
    if(word==='(') { const inner=expression(); need(')'); return inner; }
    if(/^[\d.]/.test(word)) return {type:'float',parts:[String(Number(word))]};
    if(!/^\w+$/.test(word)) fail(`Unexpected ${word}`);
    if(accept('(')) return call(word);
    if(!matrices.includes(word) && (word==='projectionMatrix' || word==='modelViewMatrix')) return {type:'identity',parts:[]};
    const seen=find(word);
    if(seen.type==='mat4' && accept('[')) {
      const column=4*Number(words[at++]);
      need(']');
      if(!accept('[')) return {type:'vec4',parts:seen.parts.slice(column,column+4)};
      const part=seen.parts[column+Number(words[at++])];
      need(']');
      return {type:'float',parts:[part]};
    }
    if(!seen.array) return {type:seen.type,parts:seen.parts};
    need('[');
    const entry=hold(`${word}[${expression().parts[0]}]`);
    need(']');
    return {type:seen.type,parts:seen.parts.map((_,k)=>`${entry}[${k}]`)};
  }
  function postfix() {
    let node=primary();
    while(accept('.')) {
      const parts=[...words[at++]].map(c=>node.parts['xyzw'.indexOf(c)]);
      node={type:kindOf(parts.length),parts};
    }
    return node;
  }
  function unary() {
    if(accept('-')) return each([unary()],x=>`-${x}`);
    if(accept('!')) return {type:'bool',parts:[hold(`!${unary().parts[0]}`)]};
    return postfix();
  }
  function combine(sign,a,b) {
    if(a.type==='identity') return b;
    if(sign==='*' && a.type==='mat2') {
      const [x,y]=b.parts;
      return {type:'vec2',parts:[0,1].map(k=>hold(`${a.parts[k]}*${x}+${a.parts[k+2]}*${y}`))};
    }
    if(sign==='*' && a.type==='mat4') return {type:'vec4',parts:[0,1,2,3].map(k=>hold(b.parts.map((part,j)=>`${a.parts[4*j+k]}*${part}`).join('+')))};
    return each([a,b],(x,y)=>`${x}${sign}${y}`);
  }
  function binary(rank) {
    if(rank===ranks.length) return unary();
    let left=binary(rank+1);
    while(ranks[rank].includes(next())) {
      const sign=words[at++], right=binary(rank+1);
      left=rank<4 ? {type:'bool',parts:[hold(`${left.parts[0]}${sign}${right.parts[0]}`)]} : combine(sign,left,right);
    }
    return left;
  }
  function expression() {
    const test=binary(0);
    if(!accept('?')) return test;
    const yes=expression();
    need(':');
    return each([test,yes,expression()],(t,a,b)=>`${t} ? ${a} : ${b}`);
  }
  function assignment() {
    const left=postfix(), sign=words[at++];
    if(!['=','+=','-=','*=','/='].includes(sign)) fail('Expected an assignment');
    const right=expression(), value=sign==='=' ? right : combine(sign[0],left,right);
    const settled=value.parts.map(hold);
    left.parts.forEach((part,k)=>{ out+=`${part}=${settled[settled.length===1 ? 0 : k]};`; });
    need(';');
  }
  function names(type,emit) {
    do {
      const name=words[at++];
      const array=accept('[');
      if(array) { expression(); need(']'); }
      const value=accept('=') ? expression().parts.map(hold) : undefined;
      emit(name,declare(name,type,array),value);
    } while(accept(','));
    need(';');
  }
  function statement() {
    if(accept('{')) { out+=scoped(()=>{ while(!accept('}')) statement(); }); return; }
    if(accept('if')) {
      need('(');
      const test=expression().parts[0];
      need(')');
      out+=`if(${test})${scoped(statement)}`;
      if(accept('else')) out+=`else${scoped(statement)}`;
      return;
    }
    if(accept('return')) { const {parts}=expression(); need(';'); out+=`return ${parts.length===1 ? parts[0] : `[${parts}]`};`; return; }
    if(sizes[next()] && words[at+1]!=='(') {
      names(words[at++],(_,seats,value)=>{ out+=`let ${seats.map((seat,k)=>value ? `${seat}=${value[value.length===1 ? 0 : k]}` : seat)};`; });
      return;
    }
    assignment();
  }
  for(const group of Object.values(declared)) for(const [name,type] of group) declare(name,type);
  declare('gl_InstanceID','int');
  let body='';
  while(at<words.length) {
    accept('flat');
    const group=declared[next()];
    if(group || accept('const')) {
      if(group) at++;
      const type=words[at++];
      names(type,(name,seats,value)=>{
        if(group) group.push([name,type,scopes[0].get(name).array]);
        else out+=`const ${seats.map((seat,k)=>`${seat}=${value[k]}`)};`;
      });
      body+=out;
      out='';
      continue;
    }
    const type=words[at++], name=words[at++];
    if(!(type in sizes)) fail(`Unexpected ${type}`);
    need('(');
    routines.set(name,type);
    let given;
    const inner=scoped(()=>{
      given=list(')',()=>{ const kind=words[at++]; return declare(words[at++],kind); }).flat();
      statement();
    });
    body+=`function ${name}(${given})${inner}`;
  }
  const seats=group=>declared[group].filter(([,,array])=>!array).flatMap(([name,type])=>cells(name,type));
  const take=(group,from)=>declared[group].map(([name,type,array])=>array ? `${name}=${from}.${name};`
    : `[${cells(name,type)}]=${from}.${name};`).join('');
  const arrays=declared.uniform.filter(([,,array])=>array).map(([name])=>name);
  const pack=([name,type])=>`${name}:${sizes[type]===1 ? `${name}$0` : `[${cells(name,type)}]`}`;
  return {
    attributes:declared.attribute.map(([name])=>name),uniforms:declared.uniform.map(([name])=>name),
    ...new Function('smooth',`let gl_InstanceID$0=0,${[...arrays,...seats('attribute'),...seats('uniform'),...seats('varying')]};
      ${body}
      return {
        share(values){${take('uniform','values')}},
        vertex(given,instance=0){
          ${take('attribute','given')}
          gl_InstanceID$0=instance;
          main();
          return {${declared.varying.map(pack)}};
        },
      };`)(smooth),
  };
}

const plain=value=>Array.isArray(value) ? value.map(plain) : value?.toArray ? value.toArray() : [value];

export function vertexStage(mesh) {
  const {attributes}=mesh.geometry, shared=mesh.material.uniforms;
  const program=vertexProgram(mesh.material.vertexShader);
  const vertices=Array.from({length:attributes.position.count},(_,i)=>Object.fromEntries(
    program.attributes.map(name=>[name,Array.from({length:attributes[name]?.itemSize ?? 2},(_,k)=>attributes[name]?.getComponent(i,k) ?? 0)])));
  return {
    vertices,
    settle:()=>program.share(Object.fromEntries(program.uniforms.map(name=>[name,plain(shared[name].value)]))),
    vertex:(i,instance)=>program.vertex(vertices[i],instance),
  };
}
