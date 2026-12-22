import assert from 'node:assert/strict';
import test from 'node:test';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { Group, Texture } from 'three';
import { shaderPair } from '../../scripts/hologram/metal/shaders-glsl.mjs';
import { programFor } from '../../ios-app/Renderer/programs.js';
import { alpine } from '../hologram/worlds/alpine.js';
import { snowfall } from '../hologram/worlds/snowfall.js';

function ridgeProgram() {
  const root = new Group(), frames = [];
  const maps = new Map([['strata',new Texture()],['strata-relief',new Texture()],['caustic',new Texture()]]);
  alpine({
    root, phase:{time:{value:0}}, style:'cinematic', color:()=>'#39b8ee',
    textures:{acquire:name=>maps.get(name)}, exhibit:{items:[10,22,35].map((value,id)=>({id,at:id,end:id+1,value})),max:100,unit:'%'},
    animate:fn=>frames.push(fn), release(){}, pick(){}, prepareView(){},
  });
  frames.forEach(fn=>fn(1));
  return programFor(root.getObjectByName('Alpine ridge'));
}

function run(cwd, tool, ...args) {
  const { error, status, stdout, stderr } = spawnSync(tool, args, { cwd, encoding: 'utf8' });
  if (error) throw error;
  if (status !== 0) throw new Error(`${tool} ${args.join(' ')}\n${stdout}${stderr}`);
  return stdout;
}

function production(program, fragmentShader) {
  const cwd = mkdtempSync(join(tmpdir(), 'aac-alpine-paths-'));
  try {
    const { vert, frag } = shaderPair({ ...program, fragmentShader });
    writeFileSync(join(cwd, 'shader.vert'), vert);
    writeFileSync(join(cwd, 'shader.frag'), frag);
    run(cwd, 'glslangValidator', '-V', '-R', '--sdub', 'AACUniforms', '0', '0', '--aml', '-Os', '--lto', '-l', 'shader.vert', 'shader.frag');
    run(cwd, 'spirv-opt', '--convert-relaxed-to-half', '--simplify-instructions',
      '--redundancy-elimination', '--eliminate-dead-code-aggressive', 'frag.spv', '-o', 'frag.spv');
    return run(cwd, 'spirv-dis', '--raw-id', 'frag.spv').split('\n');
  } finally {
    rmSync(cwd, { recursive: true, force: true });
  }
}

const taken = '(gl_FragCoord.x > -11111.)', skipped = '(gl_FragCoord.x > -22222.)';

function pathWork(program, gates) {
  let fragmentShader = program.fragmentShader;
  for (const [gate, enter, optional] of gates) {
    if (optional && !fragmentShader.includes(gate)) continue;
    assert.ok(fragmentShader.includes(gate), 'Missing gate '+gate);
    fragmentShader = fragmentShader.split(gate).join(enter ? taken : skipped);
  }
  {
    const constants = new Map(), forced = new Map(), blocks = new Map(), entries = new Map();
    let block = null, fn = null, main = null;
    for (const line of production(program, fragmentShader)) {
      let m = line.match(/OpEntryPoint Fragment %(\d+)/);
      if (m) { main = m[1]; continue; }
      m = line.match(/^\s*%(\d+) = OpFunction /);
      if (m) { fn = m[1]; continue; }
      m = line.match(/^\s*%(\d+) = OpConstant %\d+ (-?[\d.e+]+)$/);
      if (m) { constants.set(m[1], +m[2]); continue; }
      m = line.match(/^\s*%(\d+) = OpLabel/);
      if (m) {
        block = { next:[], calls:[], samples:0, lattice:0, lengths:0, derivatives:0, merge:null, uniform:[] };
        blocks.set(m[1], block);
        if (!entries.has(fn)) entries.set(fn, m[1]);
        continue;
      }
      if (!block) continue;
      m = line.match(/^\s*%(\d+) = OpFOrdGreaterThan %\d+ %\d+ %(\d+)/);
      if (m && constants.get(m[2]) === -11111) forced.set(m[1], 0);
      if (m && constants.get(m[2]) === -22222) forced.set(m[1], 1);
      m = line.match(/Op(?:Selection|Loop)Merge %(\d+)/);
      if (m) { block.merge = m[1]; continue; }
      m = line.match(/OpBranchConditional %(\d+) %(\d+) %(\d+)/);
      if (m) {
        const side = forced.get(m[1]);
        block.next = side === undefined ? [m[2], m[3]] : [m[2+side]];
        block.uniform = [block.merge];
        continue;
      }
      m = line.match(/OpBranch %(\d+)/);
      if (m) { block.next = block.uniform = [m[1]]; continue; }
      if (/OpSwitch /.test(line)) {
        block.next = [...line.split('OpSwitch')[1].matchAll(/%(\d+)/g)].slice(1).map(id=>id[1]);
        block.uniform = block.next.length === 1 ? block.next : [block.merge];
        continue;
      }
      if (/= Op(DPdx|DPdy|Fwidth|Image\w*ImplicitLod|ImageQueryLod)/.test(line)) block.derivatives++;
      m = line.match(/OpFunctionCall %\d+ %(\d+)/);
      if (m) block.calls.push(m[1]);
      if (/OpImageSample/.test(line)) block.samples++;
      if (/OpExtInst %\d+ %\d+ Floor /.test(line)) block.lattice++;
      if (/OpExtInst %\d+ %\d+ Length /.test(line)) block.lengths++;
    }
    const work = { samples:0, lattice:0, lengths:0, derivatives:0, uniformDerivatives:0 };
    const spine = new Set();
    for (let id = entries.get(main); id && !spine.has(id); id = blocks.get(id).uniform[0]) {
      spine.add(id);
      work.uniformDerivatives += blocks.get(id).derivatives;
    }
    const walk = start => {
      const seen = new Set(), stack = [start];
      while (stack.length) {
        const id = stack.pop();
        if (seen.has(id)) continue;
        seen.add(id);
        const visit = blocks.get(id);
        for (const key of ['samples','lattice','lengths','derivatives']) work[key] += visit[key];
        visit.calls.forEach(call=>walk(entries.get(call)));
        stack.push(...visit.next);
      }
    };
    walk(entries.get(main));
    return work;
  }
}

function literal(text) {
  const m = text.match(/^(-?)0x([0-9a-f]+)(?:\.([0-9a-f]*))?p([+-]?\d+)$/i);
  if (!m) return Number(text);
  const digits = m[3] ?? '';
  return (m[1] ? -1 : 1) * parseInt(m[2]+digits,16) / 16**digits.length * 2**Number(m[4]);
}

function dataflow(lines, marker) {
  const types = new Map(), constants = new Map(), defs = new Map(), sinks = [], guards = new Map();
  let block = null;
  const control = /^Op(Type|Decorate|MemberDecorate|Name|MemberName|EntryPoint|ExecutionMode|Capability|Extension|ExtInstImport|MemoryModel|Source|String|Label|Function$|FunctionEnd|SelectionMerge|LoopMerge|Branch|BranchConditional|Return$|Switch|Kill|Unreachable)/;
  for (const line of lines) {
    let m = line.match(/^\s*%(\d+) = OpLabel/);
    if (m) { block = m[1]; continue; }
    m = line.match(/^\s*OpBranchConditional %(\d+) %(\d+) %(\d+)/);
    if (m) { guards.set(block, { cond:m[1], then:m[2] }); continue; }
    m = line.match(/^\s*%(\d+) = OpTypeFloat (\d+)/);
    if (m) { types.set(m[1], m[2] === '16' ? 'h' : 'f'); continue; }
    m = line.match(/^\s*%(\d+) = OpTypeVector %(\d+) (\d+)/);
    if (m) { if (types.has(m[2])) types.set(m[1], types.get(m[2])+m[3]); continue; }
    m = line.match(/^\s*%(\d+) = (OpConstant\w*|OpUndef|OpSpecConstant\w*) %(\d+)(.*)$/);
    if (m) { constants.set(m[1], { type:m[3], undefined:m[2] === 'OpUndef', args:m[4].trim().split(/\s+/).filter(Boolean) }); continue; }
    m = line.match(/^\s*%(\d+) = (Op\w+) %(\d+)(.*)$/);
    if (m && !control.test(m[2])) {
      let op = m[2], args = m[4].trim().split(/\s+/).filter(Boolean);
      if (op === 'OpExtInst') { op += '.'+args[1]; args = args.slice(2); }
      defs.set(m[1], { op, type:m[3], args });
      continue;
    }
    m = line.match(/^\s*(OpStore|OpReturnValue) (.*)$/);
    if (m) sinks.push({ op:m[1], args:m[2].trim().split(/\s+/) });
  }
  const id = token => token.slice(1);
  const constant = value => constants.has(value)
    || (['OpFConvert','OpCopyObject'].includes(defs.get(value)?.op) && constant(id(defs.get(value).args[0])));
  const constantValue = value => constants.has(value) ? constants.get(value) : constantValue(id(defs.get(value).args[0]));
  const constantKey = value => {
    const { type, args } = constants.get(value);
    return (types.get(type) ?? 't')+':'+args.map(token=>token.startsWith('%') && constants.has(id(token)) ? constantKey(id(token)) : token).join(',');
  };
  const incoming = (value, seen) => {
    const def = defs.get(value);
    if (def?.op !== 'OpPhi') return [origin(value, seen)];
    if (seen.has(value)) return [];
    seen.add(value);
    const from = [];
    for (let i = 0; i < def.args.length; i += 2) if (!constant(id(def.args[i]))) from.push(...incoming(id(def.args[i]), seen));
    seen.delete(value);
    return from;
  };
  const origin = (value, seen = new Set()) => {
    if (constants.has(value)) return constantKey(value);
    const def = defs.get(value);
    if (!def) return 'x';
    if (def.op === 'OpCopyObject') return origin(id(def.args[0]), seen);
    if (def.op === 'OpFConvert') return types.get(def.type)+'<'+origin(id(def.args[0]), seen);
    if (def.op === 'OpPhi') {
      const from = [...new Set(incoming(value, seen))].sort();
      return from.length === 1 ? from[0] : '{'+from.join('|')+'}';
    }
    return def.op+(types.get(def.type) ?? '');
  };
  const operand = token => token.startsWith('%') ? origin(id(token)) : token;
  const precision = [];
  for (const def of defs.values()) {
    if (!types.has(def.type) || ['OpPhi','OpFConvert','OpCopyObject'].includes(def.op)) continue;
    precision.push(def.op+types.get(def.type)+'('+def.args.map(operand).join(',')+')');
  }
  for (const { op, args } of sinks) {
    const def = defs.get(id(args[op === 'OpStore' ? 1 : 0]));
    if (def && types.has(def.type)) precision.push(op+'('+args.map(operand).join(',')+')');
  }
  const strip = value => {
    let def = defs.get(value);
    while (def && ['OpFConvert','OpCopyObject'].includes(def.op)) { value = id(def.args[0]); def = defs.get(value); }
    return value;
  };
  const numbers = value => {
    const known = constants.get(strip(value));
    if (known?.undefined) return [NaN];
    const { args } = known ?? { args:[] };
    if (!args.length) return [0];
    return args[0].startsWith('%') ? args.flatMap(arg=>numbers(id(arg))) : [literal(args[0])];
  };
  const vanishes = (value, weight) => {
    value = strip(value);
    if (value === weight) return true;
    if (constants.has(value)) return numbers(value).every(number=>number === 0);
    const def = defs.get(value);
    if (['OpFMul','OpVectorTimesScalar'].includes(def?.op)) return def.args.some(arg=>vanishes(id(arg), weight));
    return def?.op === 'OpFNegate' && vanishes(id(def.args[0]), weight);
  };
  const defaults = [];
  for (const def of defs.values()) {
    if (def.op !== 'OpPhi' || def.args.length !== 4) continue;
    const sides = [[id(def.args[0]), id(def.args[1])], [id(def.args[2]), id(def.args[3])]];
    const fixed = sides.find(([value])=>constant(value)), computed = sides.find(([value])=>!constant(value));
    const branch = fixed && computed && guards.get(fixed[1]);
    const skip = branch?.then === computed[1] ? defs.get(branch.cond) : null;
    if (skip?.op !== 'OpFOrdGreaterThan' || !constant(id(skip.args[1])) || numbers(id(skip.args[1]))[0] !== marker) continue;
    const weight = strip(id(skip.args[0])), result = defs.get(strip(computed[0]));
    const blend = result?.op === 'OpExtInst.FMix' && strip(id(result.args[2])) === weight && constant(id(result.args[0]));
    const atZero = blend ? numbers(id(result.args[0])) : vanishes(computed[0], weight) ? numbers(fixed[0]).map(()=>0) : null;
    defaults.push([numbers(fixed[0]), atZero]);
  }
  return { precision, defaults };
}

function excess(list, than) {
  const count = keys => keys.reduce((map,key)=>map.set(key,(map.get(key) ?? 0)+1),new Map());
  const have = count(list), base = count(than);
  return [...have].filter(([key,n])=>n > (base.get(key) ?? 0)).map(([key,n])=>key+' x'+(n-(base.get(key) ?? 0)));
}

test('Every Alpine derivative stays in uniform control flow, outside the new skips and moved blocks',()=>{
  const all = pathWork(ridgeProgram(),[['(finish>.5)',false]]);
  assert.equal(all.derivatives,6,'Derivative work changed');
  assert.equal(all.uniformDerivatives,6,'A derivative runs inside a divergent branch');
});

const ridgeGates = [
  ['(field.y < -.5)',false],['(finish>.5)',false],['(field.y > .5)',false],['(excess > 0.)',false],
  ['(weight.x>0.)',true],['(weight.z>0.)',false],['(weight.y>0.)',true],['(lip>0.)',true],
  ['(facing.x>0.)',true],['(facing.z>0.)',false],['(facing.y>0.)',true],
  ['(firnLine<1. || driftBase+.24*firn>.12)',true],['(firnLine<1. || drift<.71)',true],['(firnLine<1.)',false],
];
const near = [['(coarse>0.)',true,true],['(fine>0.)',true,true],['(breeze>0.)',true,true]];
const far = [['(coarse>0.)',false,true],['(fine>0.)',false,true],['(breeze>0.)',false,true]];
const snowed = [['(snow<1.)',false],['(snow>0.)',true]];
const mixed = [['(snow<1.)',true],['(snow>0.)',true],['(moraineW>0.)',true]];
const lowSteep = [['(py<2.3 && n.y<.71)',true]];

test('Fully snowed ridge fragments skip the moraine granite lookup that only clear ice reads',()=>{
  const ridge = ridgeProgram();
  assert.equal(pathWork(ridge,[...ridgeGates,...snowed,...lowSteep]).samples,2,'Moraine granite sampled under full snow');
  assert.equal(pathWork(ridge,[...ridgeGates,...mixed,...lowSteep]).samples,9,'Moraine granite missing from exposed ice');
});

test('Ridge noise runs only where its filtered weight is above zero',()=>{
  const ridge = ridgeProgram();
  const close = pathWork(ridge,[...ridgeGates,...near,...snowed,...lowSteep]);
  const distant = pathWork(ridge,[...ridgeGates,...far,...snowed,...lowSteep]);
  assert.equal(close.lattice,5,'Close snow lost a resolved noise layer');
  assert.equal(distant.lattice,2,'Unresolved flake, chip or wind noise still evaluated');
  assert.equal(pathWork(ridge,[...ridgeGates,...near,...mixed,...lowSteep]).lattice,7,'Clear ice lost its depth noise');
});

const skipGates = ['(coarse>0.)','(fine>0.)','(breeze>0.)'];
const skipMarker = 2**-12;

test('Skipped ridge noise keeps the value and the precision of every result that reaches the output',()=>{
  const ridge = ridgeProgram();
  let gateFree = ridge.fragmentShader;
  for (const gate of skipGates) gateFree = gateFree.split('if '+gate).join('if (true)');
  const gated = dataflow(production(ridge,ridge.fragmentShader)), reference = dataflow(production(ridge,gateFree));
  assert.ok(reference.precision.length>1000,'Production SPIR-V dataflow not read');
  assert.deepEqual({ gained:excess(gated.precision,reference.precision), lost:excess(reference.precision,gated.precision) },
    { gained:[], lost:[] },'A skip gate changed the precision of a value that reaches the output');
  for (const gate of skipGates) {
    const uses = ridge.fragmentShader.split('if '+gate).length-1;
    assert.ok(uses>0,'Missing skip gate '+gate);
    const marked = ridge.fragmentShader.split('if '+gate).join('if '+gate.replace('>0.)','>'+skipMarker+')'));
    const { defaults } = dataflow(production(ridge,marked),skipMarker);
    assert.equal(defaults.length,uses,'A skipped noise layer lost its default behind '+gate);
    for (const [fallback,atZero] of defaults) {
      assert.ok(fallback.every(Number.isFinite),'An undefined value stands in for a skipped layer behind '+gate);
      assert.deepEqual(fallback,atZero,'A skip default differs from its result at zero weight behind '+gate);
    }
  }
});

test('Every terrain derivative stays in uniform control flow and the strata lookup runs only on glazed snow',()=>{
  const root = new Group();
  snowfall({ root, phase:{time:{value:0}}, textures:{}, tick(){}, animate(){}, prepareView(){}, release(){} });
  const terrain = programFor(root.getObjectByName('Snowfields'));
  assert.equal(terrain.fragmentShader.split('if (exposed>0.)').length-1,2);
  const all = pathWork(terrain,[]);
  assert.ok(all.derivatives>=5,'terrain derivatives not read');
  assert.equal(all.uniformDerivatives,all.derivatives,'A terrain derivative runs inside a divergent branch');
  const glazed = pathWork(terrain,[['(exposed>0.)',true]]), bare = pathWork(terrain,[['(exposed>0.)',false]]);
  assert.equal(glazed.samples-bare.samples,4,'The strata lookup must cost four filtered taps and only on glazed snow');
  assert.equal(glazed.lattice-bare.lattice,3,'The two stripe noise layers and the strata cell must run only on glazed snow');
});
