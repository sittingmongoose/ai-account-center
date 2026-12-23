import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import * as THREE from 'three';
import { shaderPair } from '../../scripts/hologram/metal/shaders-glsl.mjs';
import { programFor } from '../../ios-app/Renderer/programs.js';
import { atlantic } from '../hologram/worlds/atlantic.js';
import { coastLight, seascape } from '../hologram/worlds/coast-light.js';
import { lanternGlow } from '../hologram/worlds/headland-light.js';
import { coastProfile } from '../hologram/worlds/outer-coast.js';

const precisions = { fp32: Math.fround, fp16: Math.f16round };
const mixForms = {
  lerp: R => (a, b, t) => R(a + R(R(b - a) * t)),
  spec: R => (a, b, t) => R(R(a * R(1 - t)) + R(b * t)),
};
const ranks = { '||': 1, '&&': 2, '<': 3, '>': 3, '<=': 3, '>=': 3, '==': 3, '!=': 3, '+': 4, '-': 4, '*': 5, '/': 5 };

function scalar(R, form) {
  const clamp = (x, a, b) => Math.min(b, Math.max(a, x));
  return {
    clamp, min: Math.min, max: Math.max, abs: Math.abs, sign: Math.sign, float: R,
    exp: x => R(Math.exp(x)), sqrt: x => R(Math.sqrt(x)), sin: x => R(Math.sin(x)), cos: x => R(Math.cos(x)),
    smoothstep: (a, b, x) => {
      const t = clamp(R(R(x - a) / R(b - a)), 0, 1);
      return R(R(t * t) * R(3 - R(2 * t)));
    },
    mix: mixForms[form](R),
  };
}

const scalars = new Map();
const compiled = new Map();

function compile(expression) {
  const tokens = expression.match(/\d*\.\d+|\d+\.?\d*|[A-Za-z_]\w*(?:\.[A-Za-z_]\w*)*|\|\||&&|[<>!=]=|\S/g);
  const known = scalar(Math.fround, 'lerp');
  let i = 0;
  const primary = () => {
    const token = tokens[i++];
    if (token === '(') {
      const inner = binary(0);
      assert.equal(tokens[i++], ')', expression);
      return inner;
    }
    if (token === '-') return `(-${primary()})`;
    if (tokens[i] === '(') {
      assert.ok(known[token], `no scalar ${token} in ${expression}`);
      i++;
      const args = [];
      while (tokens[i] !== ')') {
        args.push(binary(0));
        if (tokens[i] === ',') i++;
      }
      i++;
      return `calls.${token}(${args.join(',')})`;
    }
    return /^[\d.]/.test(token) ? `R(${+token})` : `value(${JSON.stringify(token)})`;
  };
  const binary = floor => {
    let left = primary();
    while (ranks[tokens[i]] > floor) {
      const op = tokens[i++];
      const right = binary(ranks[op]);
      left = ranks[op] >= 4 ? `R(${left}${op}${right})` : `(${left}${op === '==' ? '===' : op === '!=' ? '!==' : op}${right})`;
    }
    return left;
  };
  const code = binary(0);
  assert.equal(i, tokens.length, `unparsed ${expression}`);
  return new Function('R', 'calls', 'value', `return ${code};`);
}

function evaluate(expression, R, value, form = 'lerp') {
  if (!compiled.has(expression)) compiled.set(expression, compile(expression));
  if (!scalars.has(R)) scalars.set(R, { lerp: scalar(R, 'lerp'), spec: scalar(R, 'spec') });
  return compiled.get(expression)(R, scalars.get(R)[form], value);
}

function fields(env) {
  return name => {
    const [base, member] = name.split('.');
    const v = env[base];
    assert.ok(v !== undefined && (!member || v[member] !== undefined), `unbound ${name}`);
    return member ? v[member] : v;
  };
}

function statements(text) {
  return text.split(';').map(s => s.trim()).filter(Boolean);
}

const declarations = new Map();

function runFloats(lines, R, env) {
  const value = fields(env);
  for (const line of lines) {
    if (!declarations.has(line)) declarations.set(line, line.match(/^(?:highp |mediump )?float (\w+)=([^]*)$/).slice(1));
    const [name, expression] = declarations.get(line);
    env[name] = R(evaluate(expression, R, value));
  }
  return env;
}

function channel(expression, k) {
  return expression.replace(/vec[234]\(([^()]*)\)/g, (_, args) => {
    const parts = args.split(',');
    return parts.length === 1 ? parts[0] : parts[k];
  });
}

function kit() {
  const root = new THREE.Group();
  return { root, exhibit: {}, phase: { time: { value: 0 }, enabled: false }, textures: null,
    prepareView() {}, tick() {}, release() {} };
}

function block(source, head) {
  const start = source.indexOf(head);
  assert.ok(start >= 0, `missing ${head}`);
  let depth = 0;
  for (let i = start + head.length - 1; i < source.length; i++) {
    if (source[i] === '{') depth++;
    if (source[i] === '}' && --depth === 0) return source.slice(start + head.length, i);
  }
  throw new Error(`unclosed ${head}`);
}

function random(seed) {
  let s = seed >>> 0;
  return (a, b) => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return a + (b - a) * (s / 2 ** 32);
  };
}

function atlanticShader() {
  const k = kit();
  atlantic(k, {});
  return k.root.children.find(mesh => mesh.name === 'Atlantic swell').material.fragmentShader;
}

function skyShader() {
  const k = kit();
  const { light } = coastLight(k, 12);
  seascape(k, light);
  return k.sky.fragmentShader;
}

function twilightRegions(sky) {
  return [...sky.matchAll(/if \(twilight!=0\.\) ?/g)].map(m => {
    const from = m.index + m[0].length;
    if (sky[from] === '{') {
      const inner = block(sky.slice(m.index), `${m[0]}{`);
      return { start: m.index, end: from + inner.length + 2, inner };
    }
    const inner = sky.slice(from, sky.indexOf(';', from) + 1);
    return { start: m.index, end: from + inner.length, inner };
  });
}

function foamStatements() {
  const frag = atlanticShader();
  const outerHead = frag.match(/if\(([^)]*)\)\{\s*float rockDist=/);
  assert.ok(outerHead, 'outer foam gate');
  const outer = block(frag, `if(${outerHead[1]}){`);
  const gate = outer.match(/if\(([^)]*)\)\{/);
  assert.ok(gate, 'inner foam gate');
  const inner = block(outer, gate[0]);
  const pre = statements(outer.slice(0, outer.indexOf(gate[0])));
  const work = statements(inner).filter(s => /^float /.test(s));
  assert.ok(work.some(s => /^float froth=/.test(s)), 'froth computed inside the gate');
  const blend = inner.match(/water=mix\(water,mist,([^;]*)\);/);
  assert.ok(blend, 'foam blend');
  return { outerHead, gate, pre, work, blend };
}

test('Atlantic foam is skipped only where the real foam statements blend exactly nothing in FP32 and production FP16', () => {
  const { outerHead, gate, pre, work, blend } = foamStatements();
  const feeds = new Set(gate[1].match(/\w+/g)), early = [];
  for (const statement of [...pre].reverse()) {
    const [, name, expression] = statement.match(/^(?:highp |mediump )?float (\w+)=([^]*)$/);
    if (feeds.has(name)) expression.match(/\w+/g).forEach(word => feeds.add(word));
    else early.push(name);
  }
  assert.deepEqual(early, [], 'foam-only work computed before the foam gate');
  assert.match(blend[1], /proximity/);
  const next = random(4074);
  for (const [name, R] of Object.entries(precisions)) {
    const counts = { closed: 0, open: 0, nonzero: 0, nearShore: 0 };
    for (let i = 0; i < 60000; i++) {
      const v3 = () => ({ r: R(next(-.502, .498)), g: R(next(-.502, .498)), b: R(next(-.502, .498)) });
      const swell = v3(), chop = v3(), ripple = v3(), small = v3();
      if (i % 5 === 0) chop.b = R(-.502);
      const edge = i % 4 === 0;
      const sd = { x: R(next(0, 1)), y: R(edge ? next(4.5, 6.5) : next(0, 40)), z: R(edge ? next(3, 5.5) : next(0, 40)), w: R(next(0, 40)) };
      const vein = R(R(R(.6875 * chop.b) + R(.5 * ripple.b)) + R(.375 * small.b));
      const heave = R(R(R(R(.5625 * R(next(-1, 1))) + R(.4375 * swell.b)) + R(.375 * chop.b)) + R(.125 * ripple.b));
      const curl = R(heave + R(.15625 * R(next(-1, 1))));
      const impact = R(i % 3 === 0 || next(0, 1) < .4 ? 0 : next(0, 1.68));
      const proximity = R(i % 10 === 0 ? 0 : next(0, 1));
      const env = runFloats([...pre, ...work], R,
        { sd, swell, chop, ripple, small, vein, py: R(next(-1.5, 2)), curl, cz: R(next(0, 1)), heave, impact, proximity });
      const weight = evaluate(blend[1], R, fields(env));
      const open = evaluate(outerHead[1], Math.fround, fields(env)) && evaluate(gate[1], R, fields(env));
      if (weight !== 0) counts.nonzero++;
      if (env.shore === 0 && env.rockDist < 5.5) counts.nearShore++;
      if (open) counts.open++;
      else {
        counts.closed++;
        assert.equal(weight, 0, `${name}: closed gate dropped foam weight ${weight} at ${JSON.stringify(env)}`);
      }
    }
    assert.ok(counts.closed > 1000 && counts.nonzero > 1000 && counts.nearShore > 100, `${name} ${JSON.stringify(counts)}`);
  }
});

function surfByDistance() {
  const { gate, pre, work, blend } = foamStatements();
  const R = Math.fround, next = random(1907), samples = 6000, textureLevel = 1 / 255;
  const relief = Number(readFileSync(new URL('../../scripts/hologram/swell.py', import.meta.url), 'utf8').match(/displacement \* \[\d+, \d+, (\d+)\]/)[1]) * textureLevel;
  const height = () => Math.min(.498, Math.max(-.502, relief * Math.sqrt(-2 * Math.log(1 - next(0, 1))) * Math.cos(next(0, 2 * Math.PI))));
  const foam = (distance, waves) => {
    const [swell, chop, ripple, small] = waves.map(b => ({ b: R(b) }));
    const heave = R(.4375 * swell.b + .375 * chop.b + .125 * ripple.b);
    const env = runFloats([...pre, ...work], R, { sd: { y: R(distance), z: 9 }, swell, chop, ripple, small, py: 0, cz: .5, impact: 0, proximity: 1,
      vein: R(.6875 * chop.b + .5 * ripple.b + .375 * small.b), heave, curl: heave });
    return evaluate(gate[1], R, fields(env)) ? evaluate(blend[1], R, fields(env)) : 0;
  };
  return [0, 1, 2, 3, 6].map(distance => {
    const levels = new Map();
    let sum = 0, water = 0, jump = 0;
    for (let i = 0; i < samples; i++) {
      const waves = [height(), height(), height(), height()], weight = foam(distance, waves);
      sum += weight;
      if (weight < .02) water++;
      else if (weight < .98) {
        const level = Math.round(weight * 255);
        levels.set(level, (levels.get(level) ?? 0) + 1);
      }
      for (let k = 1; k < 4; k++) jump = Math.max(jump, Math.abs(foam(distance, waves.map((b, j) => j === k ? b + textureLevel : b)) - weight));
    }
    return { distance, mean: sum / samples, water: water / samples, oneGrey: Math.max(0, ...levels.values()) / samples, jump };
  });
}

test('Surf is dense against a rock and gives way to open water with every step away from it', () => {
  const rows = surfByDistance(), report = JSON.stringify(rows);
  const [touching, near, , far, open] = rows;
  assert.ok(touching.mean > .7 && near.mean > .6 && open.mean < .02, report);
  assert.ok(touching.water < .02 && far.water > .5, report);
  assert.ok(rows.every((row, i) => !i || row.mean < rows[i - 1].mean && row.water > rows[i - 1].water), report);
});

test('Surf thins out strand by strand: it never rests on one grey and never jumps between two', () => {
  const rows = surfByDistance(), report = JSON.stringify(rows);
  for (const { distance, oneGrey, jump } of rows) {
    assert.ok(oneGrey < .02, `${(100 * oneGrey).toFixed(1)}% of the surf ${distance} units from a rock rests on one grey: ${report}`);
    assert.ok(jump < .03, `One level of the wave texture moves the surf ${distance} units from a rock by ${jump.toFixed(3)}: ${report}`);
  }
});

test('Atlantic village lights and coastal stars are gated at the zero edge of the factor they multiply', () => {
  const R = Math.fround;
  const frag = atlanticShader();
  const villageGate = frag.match(/if\(ridge>([.\d]+)\)\{/);
  assert.ok(villageGate, 'village gate');
  const factor = block(frag, villageGate[0]).match(/smoothstep\([.\d]+,[.\d]+,ridge\)/);
  assert.ok(factor);
  const village = ridge => evaluate(factor[0], R, fields({ ridge }));
  const open = R(+villageGate[1]);
  const bluffLines = statements(block(coastProfile, 'float bluff(float a) {'));
  const bluff = a => {
    const env = runFloats(bluffLines.slice(0, -1), R, { a });
    return evaluate(bluffLines.at(-1).replace(/^return /, ''), R, fields(env));
  };
  let skipped = 0;
  for (let i = 0; i < 20000; i++) {
    const ridge = R(bluff(R(i * 2 * Math.PI / 20000)));
    if (ridge > open) continue;
    skipped++;
    assert.equal(village(ridge), 0, `village light at ridge ${ridge}`);
  }
  assert.ok(skipped > 1000, `village gate never closes: ${skipped}`);
  for (const ridge of [open, R(open - 1e-6), -.006]) assert.equal(village(ridge), 0, `village light at ridge ${ridge}`);
  assert.ok(village(R(open + 1e-5)) > 0);

  const sky = skyShader();
  const starGate = sky.match(/if \((elevation>[.\d]+)\) \{/);
  assert.ok(starGate, 'star gate');
  const starLine = statements(block(sky, starGate[0])).find(s => /^night\+=/.test(s) && /float\(elevation\)/.test(s));
  assert.ok(starLine, 'star light statement');
  const addend = starLine.slice('night+='.length);
  const nightGate = sky.match(/if \((daylight<[.\d]+)\) \{/);
  assert.ok(nightGate && block(sky, nightGate[0]).includes(starGate[0]), 'star gate inside the night branch');
  const lit = R(+starGate[1].split('>')[1]);
  const bits = new DataView(new ArrayBuffer(4));
  bits.setFloat32(0, lit);
  const center = bits.getUint32(0);
  const next = random(4081);
  const counts = { checked: 0, closed: 0, fp16Zero: 0, fp32OpenLit: 0 };
  for (let d = -200; d <= 200; d++) {
    bits.setUint32(0, center + d);
    const elevation = bits.getFloat32(0);
    const gateOpen = evaluate(starGate[1], R, fields({ elevation }));
    for (const [daylight, twilight] of [[0, 0], [0, .25], [.5, .9], [1, 0]]) {
      counts.checked++;
      if (!gateOpen) counts.closed++;
      const nightRuns = evaluate(nightGate[1], R, fields({ daylight: R(daylight), twilight: R(twilight) }));
      const star = next(0, 1), night = d % 2 ? [0, 0, 0] : [next(0, .3), next(0, .3), next(0, .3)];
      for (const [name, P] of Object.entries(precisions)) {
        const before = night.map(P);
        const env = { elevation, star: P(star), night: Object.assign([...before], { r: before[0], g: before[1], b: before[2] }) };
        const ungated = before.map((v, k) => nightRuns ? P(v + evaluate(channel(addend, k), P, name => (name === 'night' ? before[k] : fields(env)(name)))) : v);
        const gated = before.map((v, k) => nightRuns && gateOpen ? ungated[k] : v);
        ungated.forEach((v, k) => assert.ok(Object.is(v, gated[k]), `${name} star gate changed night[${k}] ${v} -> ${gated[k]} at elevation ${elevation}`));
        const edge = evaluate(starLine.match(/smoothstep\([.\d]+,[.\d]+,float\(elevation\)\)/)[0], P, fields({ elevation }));
        if (!gateOpen) assert.equal(edge, 0, `${name} star light ${edge} behind the closed gate at elevation ${elevation}`);
        if (name === 'fp16' && edge === 0) counts.fp16Zero++;
        if (name === 'fp32' && gateOpen && edge > 0) counts.fp32OpenLit++;
      }
    }
  }
  assert.equal(counts.checked, 1604);
  assert.ok(counts.closed >= 800 && counts.closed < 1604 && counts.fp32OpenLit > 0 && counts.fp16Zero > 0, JSON.stringify(counts));
  const starFactor = elevation => evaluate(starLine.match(/smoothstep\([.\d]+,[.\d]+,float\(elevation\)\)/)[0], R, fields({ elevation }));
  for (const elevation of [lit, R(lit - 1e-6), R(lit - .01), 0, -.3]) assert.equal(starFactor(elevation), 0, `star light at elevation ${elevation}`);
  assert.ok(starFactor(R(lit + 1e-5)) > 0);
});

test('twilight and daylight gates follow exact 0 and 1 from the real coast clock', () => {
  const k = kit();
  const clock = coastLight(k, 0);
  const seen = { twilightZero: 0, twilightLive: 0, daylightOne: 0 };
  for (let hour = 0; hour < 24; hour++) {
    clock.set(hour);
    clock.advance(1000);
    const { daylight, twilight } = clock.light;
    assert.ok(twilight.value >= 0 && twilight.value <= 1 && daylight.value >= 0 && daylight.value <= 1);
    if (twilight.value === 0) seen.twilightZero++; else seen.twilightLive++;
    if (daylight.value === 1) seen.daylightOne++;
  }
  assert.ok(seen.twilightZero > 0 && seen.twilightLive > 0 && seen.daylightOne > 0, JSON.stringify(seen));

  const sky = skyShader();
  const body = block(sky, sky.match(/vec3 coastalSky\([^)]*\) \{/)[0]);
  const regions = twilightRegions(body);
  assert.equal(regions.length, twilightRegions(sky).length, 'twilight gates outside coastalSky');
  assert.ok(regions.length >= 4, `exact twilight gates ${regions.length}`);
  assert.ok(regions.filter(region => body[region.end - 1] === '}').length >= 2, 'twilight blocks');
  let outside = '';
  let at = 0;
  for (const region of regions) {
    assert.ok(region.start >= at, 'nested twilight gates');
    outside += body.slice(at, region.start);
    at = region.end;
  }
  outside += body.slice(at);
  const duskDeclaration = body.match(/\bdusk=([^,;]+)/);
  assert.ok(duskDeclaration, 'dusk declaration');
  const next = random(4088);
  const kinds = { identity: 0, twilightOnly: 0 };
  for (const region of regions) {
    for (const statement of statements(region.inner)) {
      const parts = statement.match(/^(?:(?:highp |mediump |H )?(?:float|vec[234]) )?(\w+)(\+=|-=|\*=|=)([^]*)$/);
      assert.ok(parts, `unrecognized twilight-gated statement ${statement}`);
      const [, target, op, rhs] = parts;
      const declares = /^(?:(?:highp |mediump |H )?(?:float|vec[234]) )/.test(statement);
      let identity = !declares;
      for (let trial = 0; identity && trial < 64; trial++) {
        for (const [name, R] of Object.entries(precisions)) {
          for (const form of Object.keys(mixForms)) {
            const env = {};
            const value = token => {
              const [base, member] = token.split('.');
              if (base === 'twilight') return 0;
              if (base === 'dusk') return R(evaluate(duskDeclaration[1], R, value, form));
              env[base] ??= [0, 1, 2, 3].map(() => R(next(.001, 2)));
              const vector = env[base];
              return member ? vector['rgbaxyzw'.indexOf(member) % 4] : vector[current];
            };
            let current = 0;
            for (current = 0; current < 3; current++) {
              const before = value(target);
              const term = evaluate(channel(rhs, current), R, value, form);
              const after = op === '=' ? term : op === '+=' ? R(before + term) : op === '-=' ? R(before - term) : R(before * term);
              if (!Object.is(after, before)) identity = false;
            }
            if (!identity) break;
          }
          if (!identity) break;
        }
      }
      if (identity) {
        kinds.identity++;
        continue;
      }
      kinds.twilightOnly++;
      const reads = [...outside.matchAll(new RegExp(`\\b${target}\\b(?!=0\\.[,;])`, 'g'))];
      assert.equal(reads.length, 0, `twilight gate holds live work at twilight 0: ${statement.replace(/\s+/g, ' ')} (${target} is read outside the twilight gates)`);
    }
  }
  assert.ok(kinds.identity > 0 && kinds.twilightOnly > 0, JSON.stringify(kinds));

  const halo = lanternGlow({ daylight: { value: 1 } });
  assert.match(halo.vertexShader, /if \(daylight==1\.\) \{ gl_Position=vec4\(2\.,2\.,2\.,1\.\); return; \}/);
  assert.equal(halo.blending, THREE.AdditiveBlending);
  assert.equal(halo.depthWrite, false);
  const alpha = halo.fragmentShader.match(/gl_FragColor=vec4\([^;]*,(glow\*\(1\.-daylight\))\);/);
  assert.ok(alpha);
  for (const R of Object.values(precisions)) {
    const at = (glow, daylight) => evaluate(alpha[1], R, fields({ glow: R(glow), daylight: R(daylight) }));
    assert.equal(at(2.7, 1), 0);
    assert.ok(at(2.7, .999) > 0);
  }
});

test('gated shader work stays derivative-safe and removes real production SPIR-V work', () => {
  const frag = atlanticShader();
  const sky = skyShader();
  const gated = [block(frag, 'if(proximity>0.){'), block(frag, frag.match(/if\(ridge>[.\d]+\)\{/)[0]), block(sky, sky.match(/if \(elevation>[.\d]+\) \{/)[0]),
    ...twilightRegions(sky).map(region => region.inner)];
  for (const code of gated) assert.doesNotMatch(code, /dFdx|dFdy|fwidth|texture2D\(|texture\(|discard/);

  const k = kit();
  const { light } = coastLight(k, 12);
  atlantic(k, light);
  seascape(k, light);
  const ocean = programFor(k.root.children.find(mesh => mesh.name === 'Atlantic swell'));
  const coast = programFor(Object.assign(new THREE.Mesh(new THREE.BoxGeometry(), k.sky), { name: 'Coastal sky' }));
  const ops = (program, edits = []) => {
    let fragmentShader = program.fragmentShader;
    for (const [from, to] of edits) {
      assert.ok(fragmentShader.includes(from), from);
      fragmentShader = fragmentShader.split(from).join(to);
    }
    const cwd = mkdtempSync(join(tmpdir(), 'swell-gpu-'));
    try {
      const { vert, frag: fragment } = shaderPair({ ...program, fragmentShader });
      writeFileSync(join(cwd, 'shader.vert'), vert);
      writeFileSync(join(cwd, 'shader.frag'), fragment);
      const run = (tool, ...args) => {
        const r = spawnSync(tool, args, { cwd, encoding: 'utf8' });
        assert.equal(r.status, 0, `${tool} failed\n${r.stdout}${r.stderr}${r.error ?? ''}`);
        return r.stdout;
      };
      run('glslangValidator', '-V', '-R', '--sdub', 'AACUniforms', '0', '0', '--aml', '-Os', '--lto', '-l', 'shader.vert', 'shader.frag');
      if (/\bmediump\b/.test(fragment)) run('spirv-opt', '--convert-relaxed-to-half', '--simplify-instructions', '--redundancy-elimination', '--eliminate-dead-code-aggressive', 'frag.spv', '-o', 'frag.spv');
      return run('spirv-dis', 'frag.spv', '--raw-id').split('\n').filter(l => /^\s*(%\d+ = )?Op/.test(l)
        && !/Op(Decorate|MemberDecorate|Name|MemberName|Type|Constant|Capability|Extension|ExtInstImport|MemoryModel|EntryPoint|ExecutionMode|Source|Variable|String|Line|NoLine|Function\b|FunctionEnd|FunctionParameter|Label|Undef|ModuleProcessed|SpecConstant)/.test(l));
    } finally {
      rmSync(cwd, { recursive: true, force: true });
    }
  };
  const all = ops(ocean).length;
  assert.ok(all - ops(ocean, [['if(proximity>0.){', 'if(false){']]).length >= 80);
  assert.ok(all - ops(ocean, [[ocean.fragmentShader.match(/if\(ridge>[.\d]+\)\{/)[0], 'if(false){']]).length >= 20);
  const noon = [['if (daylight<1.) {', 'if (false) {'], ['if (daylight+twilight>0.) {', 'if (true) {'], ['if (daylight>0.) {', 'if (true) {']];
  const live = ops(coast, noon), still = ops(coast, [...noon, ['twilight!=0.', 'false']]);
  const exps = lines => lines.filter(l => / (Exp|Exp2) /.test(l)).length;
  assert.ok(live.length - still.length >= 20 && exps(live) - exps(still) >= 2);
  const night = [['if (daylight<1.) {', 'if (true) {'], ['if (daylight+twilight>0.) {', 'if (false) {'], ['twilight!=0.', 'false']];
  assert.ok(ops(coast, night).length - ops(coast, [...night, [coast.fragmentShader.match(/if \(elevation>[.\d]+\) \{/)[0], 'if (false) {']]).length >= 50);
});
