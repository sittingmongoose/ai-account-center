import assert from 'node:assert/strict';
import test from 'node:test';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import * as THREE from 'three';
import { volcanoPalms } from '../hologram/worlds/volcano-palms.js';
import { eruptionLight } from '../hologram/worlds/volcano-eruption.js';
import { programFor } from '../../ios-app/Renderer/programs.js';
import { shaderPair } from '../../scripts/hologram/metal/shaders-glsl.mjs';

const f = Math.fround;

function meshes() {
  const root = new THREE.Group();
  const light = { eye: { value: new THREE.Vector3() } };
  for (const key of ['seconds', 'flash', 'flare', 'reveal', 'horizon']) light[key] = { value: 1 };
  volcanoPalms({ root, textures: { acquire: () => null } }, light);
  return Object.fromEntries(root.children.map(mesh => [mesh.name, mesh]));
}

function evaluate(source, scope) {
  const tokens = source.match(/\d*\.\d+|\d+\.?|[A-Za-z_]\w*(?:\.[xyzwrgb]+)?|&&|\|\||[<>!=]=|[-+*/(),<>]/g);
  let at = 0;
  const peek = () => tokens[at];
  const take = () => tokens[at++];
  const calls = {
    smoothstep: (a, b, x) => {
      const t = Math.min(1, Math.max(0, f(f(x - a) / f(b - a))));
      return f(f(t * t) * f(3 - f(2 * t)));
    },
    sin: x => scope.sin(x),
  };
  function primary() {
    const token = take();
    if (token === '(') {
      const value = either();
      assert.equal(take(), ')');
      return value;
    }
    if (token === '-') return f(-primary());
    if (/^[\d.]/.test(token)) return f(Number(token));
    if (peek() === '(') {
      take();
      const args = [either()];
      while (peek() === ',') { take(); args.push(either()); }
      assert.equal(take(), ')');
      assert.ok(calls[token], 'unsupported call ' + token);
      return calls[token](...args);
    }
    assert.ok(token in scope, 'unbound ' + token);
    return scope[token];
  }
  function product() {
    let value = primary();
    while (peek() === '*' || peek() === '/') {
      const op = take(), right = primary();
      value = f(op === '*' ? value * right : value / right);
    }
    return value;
  }
  function sum() {
    let value = product();
    while (peek() === '+' || peek() === '-') {
      const op = take(), right = product();
      value = f(op === '+' ? value + right : value - right);
    }
    return value;
  }
  function compare() {
    let value = sum();
    while (['<', '>', '<=', '>=', '==', '!='].includes(peek())) {
      const op = take(), right = sum();
      value = { '<': value < right, '>': value > right, '<=': value <= right, '>=': value >= right, '==': value === right, '!=': value !== right }[op];
    }
    return value;
  }
  function both() {
    let value = compare();
    while (peek() === '&&') { take(); const right = compare(); value = value && right; }
    return value;
  }
  function either() {
    let value = both();
    while (peek() === '||') { take(); const right = both(); value = value || right; }
    return value;
  }
  const value = either();
  assert.equal(at, tokens.length, 'unparsed ' + tokens.slice(at).join(' '));
  return value;
}

function cliffGates(fragment) {
  const vent = fragment.match(/if\((mark\.y[^)]*)\)\s*\{\s*float seam=([^;]+);\s*float vent=([^;]+);/);
  const wet = fragment.match(/float wet=0\.;\s*if\((p\.y[^)]*)\)\s*wet=([^;]+);/);
  const wetTerm = fragment.match(/if\((wet[^)]*)\)\s*color\+=vec3\(\.041/);
  return { vent: vent && { gate: vent[1], seam: vent[2], value: vent[3] }, wet: wet && { gate: wet[1], value: wet[2] }, wetTerm: wetTerm?.[1] };
}

const between = (lo, hi, step) => Array.from({ length: Math.round((hi - lo) / step) + 1 }, (_, i) => f(lo + i * step));
const around = x => {
  const bits = new Uint32Array(new Float32Array([x]).buffer)[0];
  return [-2, -1, 0, 1, 2].map(d => new Float32Array(new Uint32Array([bits + d]).buffer)[0]);
};

test('sea stack vent gate skips only fragments whose vent light is exactly zero', () => {
  const mesh = meshes()['Volcano sea stacks'];
  const { vent } = cliffGates(mesh.material.fragmentShader);
  assert.ok(vent, 'sea stack vent gate is missing');
  const check = (y, py, w, r, s) => {
    const scope = { 'mark.y': f(y), 'p.y': f(py), 'p.z': f(1), 'mark.w': f(w), 'mark.z': f(0), 'rock.r': f(r), seconds: f(0), sin: () => f(s) };
    if (evaluate(vent.gate, scope)) return 1;
    scope.seam = evaluate(vent.seam, scope);
    assert.ok(Object.is(evaluate(vent.value, scope), 0), `vent lit while skipped at mark.y=${y} p.y=${py} mark.w=${w} rock.r=${r} sin=${s}`);
    return 0;
  };
  let skipped = 0, total = 0;
  for (const r of [0, .5, 1]) for (const s of [-1, 0, 1]) {
    for (const y of [...between(0, 1, .001), ...around(.37)]) { total++; skipped += 1 - check(y, 1, .5, r, s); }
    for (const w of [...between(0, 1.2, .0005), ...around(.83), ...around(.84)]) { total++; skipped += 1 - check(1, 1, w, r, s); }
    for (const py of [...between(-2.5, 1.2, .0005), ...around(.29)]) { total++; skipped += 1 - check(1, py, .5, r, s); }
  }
  const position = mesh.geometry.attributes.position.array, traits = mesh.geometry.attributes.traits.array, index = mesh.geometry.index.array;
  const weights = [[1, 0, 0], [0, 1, 0], [0, 0, 1], [.5, .5, 0], [0, .5, .5], [.5, 0, .5], [1 / 3, 1 / 3, 1 / 3]];
  let meshSkipped = 0, meshTotal = 0;
  for (let t = 0; t < index.length; t += 3) {
    for (const [a, b, c] of weights) {
      const lerp = (array, size, k) => f(a * array[index[t] * size + k] + b * array[index[t + 1] * size + k] + c * array[index[t + 2] * size + k]);
      meshTotal++;
      meshSkipped += 1 - check(lerp(traits, 4, 1), lerp(position, 3, 1), lerp(traits, 4, 3), 1, 1);
    }
  }
  assert.ok(skipped > total * .3 && skipped < total, `boundary sweep skipped ${skipped}/${total}`);
  assert.ok(meshSkipped > meshTotal * .9, `real stacks skip the vent on ${meshSkipped}/${meshTotal} samples`);
});

test('sea stack wet gates skip only exactly dry rock and every wet value still lands', () => {
  const { wet, wetTerm } = cliffGates(meshes()['Volcano sea stacks'].material.fragmentShader);
  assert.ok(wet && wetTerm, 'sea stack wet gates are missing');
  let dry = 0;
  for (const py of [...between(0, 9, .001), ...around(2.84)]) for (const s of [-1, -.5, 0, 1]) for (const g of [0, .5, 1]) {
    const scope = { 'p.y': f(py), 'p.z': f(0), 'rock.g': f(g), seconds: f(0), sin: () => f(s) };
    if (evaluate(wet.gate, scope)) continue;
    dry++;
    assert.ok(Object.is(evaluate(wet.value, scope), 0), `wet rock skipped at p.y=${py} sin=${s} rock.g=${g}`);
  }
  assert.ok(dry > 1000, `dry rock never skipped (${dry})`);
  for (const value of [1e-30, 1e-7, .001, .05, .5, 1]) assert.equal(evaluate(wetTerm, { wet: f(value) }), true, `wet ${value} dropped`);
  assert.equal(evaluate(wetTerm, { wet: 0 }), false);
});

test('flash gates run for every real eruption flash and skip only the dark frames', () => {
  const all = meshes();
  const gates = ['Volcano sea stacks', 'Volcano coconut grove', 'Volcano shore break'].map(name => {
    const found = [...all[name].material.fragmentShader.matchAll(/if\((flash[^)]*)\)/g)].map(m => m[1]);
    assert.equal(found.length, 1, name + ' has one flash gate');
    return [name, found[0]];
  });
  let lit = 0, dark = 0;
  for (let t = 0; t < 900; t += .05) {
    const flash = f(eruptionLight(t).flash);
    if (flash === 0) dark++; else lit++;
    for (const [name, gate] of gates) assert.equal(evaluate(gate, { flash }), flash !== 0, `${name} at t=${t.toFixed(2)} flash=${flash}`);
  }
  assert.ok(lit > 0 && dark > lit, `flash lit ${lit} dark ${dark}`);
});

function paths(dis) {
  const fns = {};
  let fn = null, block = null;
  const ignore = /^Op(Decorate|MemberDecorate|Name|MemberName|Type|Constant|Capability|Extension|ExtInstImport|MemoryModel|EntryPoint|ExecutionMode|Source|Variable|String|Line|NoLine|FunctionParameter|Undef|ModuleProcessed|SpecConstant|SelectionMerge|LoopMerge|Phi)/;
  for (const raw of dis.split('\n')) {
    const line = raw.trim();
    let m;
    if ((m = line.match(/^%(\w+) = OpFunction /))) { fn = fns[m[1]] = { blocks: {}, first: null }; continue; }
    if (line.startsWith('OpFunctionEnd')) { fn = null; continue; }
    if (!fn) continue;
    if ((m = line.match(/^%(\w+) = OpLabel/))) { block = fn.blocks[m[1]] = { ops: 0, sample: 0, derivative: 0, calls: [], next: [] }; fn.first ??= m[1]; continue; }
    const op = (line.match(/(?:^%\w+ = )?(Op\w+)/) ?? [])[1];
    if (!op || !block) continue;
    if (op === 'OpBranch') block.next = [line.match(/OpBranch %(\w+)/)[1]];
    else if (op === 'OpBranchConditional') block.next = line.match(/OpBranchConditional %\w+ %(\w+) %(\w+)/).slice(1);
    else if (op === 'OpSwitch') block.next = [...new Set(line.replace(/^OpSwitch %\w+ /, '').match(/%\w+/g).map(id => id.slice(1)))];
    else if (/^Op(Return|ReturnValue|Kill|Unreachable)$/.test(op)) block.next = [];
    else if (op === 'OpFunctionCall') block.calls.push(line.match(/OpFunctionCall %\w+ %(\w+)/)[1]);
    else if (!ignore.test(op)) {
      block.ops++;
      if (/^OpImageSample/.test(op)) block.sample++;
      if (/^Op(DPdx|DPdy|Fwidth)/.test(op)) block.derivative++;
    }
  }
  const walk = id => {
    const out = [];
    const visit = (label, acc) => {
      const b = fns[id].blocks[label];
      let runs = [{ ops: acc.ops + b.ops, sample: acc.sample + b.sample, derivative: acc.derivative + b.derivative }];
      for (const call of b.calls) runs = runs.flatMap(r => walk(call).map(c => ({ ops: r.ops + c.ops, sample: r.sample + c.sample, derivative: r.derivative + c.derivative })));
      for (const r of runs) if (b.next.length) for (const n of b.next) visit(n, r); else out.push(r);
    };
    visit(fns[id].first, { ops: 0, sample: 0, derivative: 0 });
    return out;
  };
  return walk(dis.match(/OpEntryPoint Fragment %(\w+)/)[1]);
}

function fragmentPaths(program) {
  const cwd = mkdtempSync(join(tmpdir(), 'aac-reef-'));
  try {
    const { vert, frag } = shaderPair(program);
    writeFileSync(join(cwd, 'shader.vert'), vert);
    writeFileSync(join(cwd, 'shader.frag'), frag);
    const run = (tool, ...args) => {
      const r = spawnSync(tool, args, { cwd, encoding: 'utf8' });
      assert.equal(r.status, 0, `${tool} failed\n${r.stdout}${r.stderr}${r.error ?? ''}`);
      return r.stdout;
    };
    run('glslangValidator', '-V', '-R', '--sdub', 'AACUniforms', '0', '0', '--aml', '-Os', '--lto', '-l', 'shader.vert', 'shader.frag');
    run('spirv-val', 'frag.spv');
    return paths(run('spirv-dis', 'frag.spv', '--raw-id'));
  } finally {
    rmSync(cwd, { recursive: true, force: true });
  }
}

test('gates remove compiled work from the common paths and leave every sample and derivative where it was', t => {
  const all = meshes();
  const cases = [
    ['Volcano sea stacks', /if\(mark\.y>[^)]*\)/, 'if(true)', 25],
    ['Volcano sea stacks', /float wet=0\.;\s*if\(p\.y<[^)]*\)\s*wet=/, 'float wet=', 8],
    ['Volcano sea stacks', /if\(wet[^)]*\) /, '', 5],
    ['Volcano sea stacks', /if\(flash[^)]*\) /, '', 5],
    ['Volcano coconut grove', /if\(flash[^)]*\) /, '', 5],
    ['Volcano shore break', /if\(flash[^)]*\) /, '', 1],
  ];
  const gatedPaths = {};
  for (const [name, gate, ungated, saving] of cases) {
    const program = programFor(all[name]);
    assert.match(program.fragmentShader, gate, `${name} gate missing`);
    const gated = gatedPaths[name] ??= fragmentPaths(program);
    const plain = fragmentPaths({ ...program, fragmentShader: program.fragmentShader.replace(gate, ungated) });
    const cheapest = list => Math.min(...list.map(p => p.ops));
    const placement = list => [...new Set(list.map(p => p.sample + '/' + p.derivative))].sort().join(',');
    t.diagnostic(`${name} ${gate.source}: cheapest path ${cheapest(plain)} -> ${cheapest(gated)} ops`);
    assert.ok(cheapest(plain) - cheapest(gated) >= saving, `${name} ${gate} saves ${cheapest(plain) - cheapest(gated)} ops, expected ${saving}`);
    assert.equal(placement(gated), placement(plain), `${name} gate moved samples or derivatives`);
  }
  const placement = list => [...new Set(list.map(p => p.sample + '/' + p.derivative))].join(',');
  assert.equal(placement(gatedPaths['Volcano sea stacks']), '6/2');
  assert.equal(placement(gatedPaths['Volcano coconut grove']), '0/3');
});
