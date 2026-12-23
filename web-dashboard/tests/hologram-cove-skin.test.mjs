import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from 'three';
import { coveCorals } from '../hologram/worlds/cove-corals.js';
import { rayHead } from '../hologram/worlds/cove-ray.js';
import { fishEye } from '../hologram/worlds/cove-fish.js';

const f32 = Math.fround;

function meshes() {
  const root = new THREE.Group();
  const light = { eye: { value: new THREE.Vector3(0, 28, 72) } };
  for (const key of ['seconds', 'flash', 'flare', 'reveal', 'horizon']) light[key] = { value: 1 };
  coveCorals({ root }, light);
  return Object.fromEntries(root.children.map(mesh => [mesh.name, mesh]));
}

function tokens(source) {
  return source.match(/\d+\.\d*(?:e[-+]?\d+)?|\.\d+(?:e[-+]?\d+)?|\d+|[A-Za-z_]\w*|&&|\|\||[<>=!]=|[-+*/(),.?:<>]/g);
}

function parse(list) {
  let i = 0;
  const peek = () => list[i];
  const next = () => list[i++];
  const expect = token => assert.equal(next(), token);
  const levels = [['?'], ['||'], ['&&'], ['<', '>', '<=', '>=', '==', '!='], ['+', '-'], ['*', '/']];
  function postfix(node) {
    while (peek() === '.') {
      next();
      node = { swizzle: next(), of: node };
    }
    return node;
  }
  function primary() {
    const token = next();
    if (token === '(') {
      const inner = binary(0);
      expect(')');
      return postfix(inner);
    }
    if (/^[\d.]/.test(token)) return { number: f32(Number(token)) };
    if (peek() === '(') {
      next();
      const args = [];
      if (peek() !== ')') {
        args.push(binary(0));
        while (peek() === ',') {
          next();
          args.push(binary(0));
        }
      }
      expect(')');
      return postfix({ call: token, args });
    }
    return postfix({ name: token });
  }
  function unary() {
    if (peek() === '-') {
      next();
      return { negate: unary() };
    }
    return primary();
  }
  function binary(level) {
    if (level === levels.length) return unary();
    let left = binary(level + 1);
    while (levels[level].includes(peek())) {
      const op = next();
      if (op === '?') {
        const yes = binary(0);
        expect(':');
        left = { choose: left, yes, no: binary(level) };
      } else {
        left = { op, left, right: binary(level + 1) };
      }
    }
    return left;
  }
  const tree = binary(0);
  assert.equal(i, list.length, 'unparsed tail ' + list.slice(i).join(' '));
  return tree;
}

const zip = (a, b, fn) => Array.isArray(a) || Array.isArray(b)
  ? Array.from({ length: (Array.isArray(a) ? a : b).length }, (_, k) => fn(Array.isArray(a) ? a[k] : a, Array.isArray(b) ? b[k] : b))
  : fn(a, b);
const each = (a, fn) => Array.isArray(a) ? a.map(fn) : fn(a);
const arithmetic = {
  '+': (a, b) => f32(a + b), '-': (a, b) => f32(a - b), '*': (a, b) => f32(a * b), '/': (a, b) => f32(a / b),
  '<': (a, b) => +(a < b), '>': (a, b) => +(a > b), '<=': (a, b) => +(a <= b), '>=': (a, b) => +(a >= b),
  '==': (a, b) => +(a === b), '!=': (a, b) => +(a !== b), '&&': (a, b) => +(a && b), '||': (a, b) => +(a || b),
};
function smooth(e0, e1, x) {
  const t = f32(Math.min(1, Math.max(0, f32(f32(x - e0) / f32(e1 - e0)))));
  return f32(f32(t * t) * f32(3 - f32(2 * t)));
}
const pick = (value, k) => Array.isArray(value) ? value[k] : value;
const flat = args => args.flatMap(value => Array.isArray(value) ? value : [value]);
const builtins = {
  smoothstep: (e0, e1, x) => Array.isArray(x) ? x.map((v, k) => smooth(pick(e0, k), pick(e1, k), v)) : smooth(e0, e1, x),
  mix: (a, b, t) => zip(zip(a, t, (u, w) => f32(u * f32(1 - w))), zip(b, t, (u, w) => f32(u * w)), (u, v) => f32(u + v)),
  max: (a, b) => zip(a, b, Math.max), min: (a, b) => zip(a, b, Math.min),
  abs: a => each(a, Math.abs), cos: a => each(a, v => f32(Math.cos(v))), sin: a => each(a, v => f32(Math.sin(v))),
  length: a => f32(Math.sqrt(flat([a]).reduce((sum, v) => f32(sum + f32(v * v)), 0))),
  vec2: (...args) => args.length === 1 ? [args[0], args[0]] : flat(args),
  vec3: (...args) => args.length === 1 ? [args[0], args[0], args[0]] : flat(args),
};
function evaluate(node, scope) {
  if ('number' in node) return node.number;
  if ('name' in node) {
    assert.ok(node.name in scope, 'unbound ' + node.name);
    return scope[node.name];
  }
  if ('negate' in node) return each(evaluate(node.negate, scope), v => -v);
  if ('swizzle' in node) {
    const value = evaluate(node.of, scope);
    const picked = [...node.swizzle].map(c => value['xyzw'.indexOf(c)]);
    return picked.length === 1 ? picked[0] : picked;
  }
  if ('choose' in node) return evaluate(node.choose, scope) ? evaluate(node.yes, scope) : evaluate(node.no, scope);
  if ('call' in node) {
    assert.ok(node.call in builtins, 'unsupported call ' + node.call);
    return builtins[node.call](...node.args.map(arg => evaluate(arg, scope)));
  }
  return zip(evaluate(node.left, scope), evaluate(node.right, scope), arithmetic[node.op]);
}
function compile(body) {
  return body.split(';').map(text => text.trim()).filter(Boolean).map(text => {
    const match = text.match(/^(?:(?:float|vec[234])\s+)?([A-Za-z_]\w*)\s*([-+*/]?=)\s*([\s\S]+)$/);
    assert.ok(match, 'unsupported statement ' + text);
    return { name: match[1], op: match[2], tree: parse(tokens(match[3])) };
  });
}
function run(statements, scope) {
  for (const { name, op, tree } of statements) {
    const value = evaluate(tree, scope);
    scope[name] = op === '=' ? value : zip(scope[name], value, arithmetic[op[0]]);
  }
  return scope;
}
function guarded(source, pattern) {
  const match = source.match(pattern);
  assert.ok(match, 'missing ' + pattern);
  let depth = 1, end = match.index + match[0].length;
  for (; depth; end++) {
    if (source[end] === '{') depth++;
    if (source[end] === '}') depth--;
    assert.ok(end < source.length, 'unclosed ' + match[0]);
  }
  return { limit: Number(match[1]), at: match.index, body: source.slice(match.index + match[0].length, end - 1) };
}
function statement(source, pattern) {
  const match = source.match(pattern);
  assert.ok(match, 'missing ' + pattern);
  return compile(match[0]);
}
function random(seed) {
  return () => (seed = Math.imul(seed ^ seed >>> 15, 2246822519) + 1013904223 >>> 0) / 4294967296;
}
function* skinSamples(geometry, keep) {
  const { position, mark } = geometry.attributes;
  const index = geometry.index.array;
  const weights = [[1, 0, 0], [0, 1, 0], [0, 0, 1], [1 / 3, 1 / 3, 1 / 3], [.5, .5, 0], [0, .5, .5], [.5, 0, .5], [.7, .15, .15], [.15, .7, .15], [.15, .15, .7]];
  for (let t = 0; t < index.length; t += 3) {
    const corners = [0, 1, 2].map(k => index[t + k]);
    if (!corners.every(i => keep(mark.getX(i), mark.getW(i)))) continue;
    const a = new THREE.Vector3(), b = new THREE.Vector3(), c = new THREE.Vector3();
    a.fromBufferAttribute(position, corners[0]);
    b.fromBufferAttribute(position, corners[1]);
    c.fromBufferAttribute(position, corners[2]);
    const area = new THREE.Triangle(a, b, c).getArea();
    for (const w of weights) {
      const blend = attribute => [0, 1, 2, 3].slice(0, attribute.itemSize).map(axis => {
        const get = i => attribute.getComponent(i, axis);
        return w[0] * get(corners[0]) + w[1] * get(corners[1]) + w[2] * get(corners[2]);
      });
      yield { point: blend(position).map(f32), mark: blend(mark).map(f32), area: area / weights.length };
    }
  }
}

function rayParts() {
  const ray = meshes()['Spotted eagle ray'];
  const source = ray.material.fragmentShader;
  return {
    ray, source,
    head: guarded(source, /if\(x>(-?[\d.]+)\) \{/),
    shared: [...statement(source, /float throat=[^;]+;/), ...statement(source, /vec3 pearl=[^;]+;/)],
  };
}

test('the eagle ray head block leaves the skin colour bit-identical wherever its guard skips it', () => {
  const { ray, head, shared } = rayParts();
  const block = compile(head.body);
  const draw = random(7213);
  const points = [];
  for (const { point } of skinSamples(ray.geometry, part => part < 1.5)) points.push(point);
  for (let x = 1.4; x <= rayHead + 1e-9; x += .026) {
    for (let z = 0; z <= 1.6; z += .04) {
      for (const h of [-.45, -.2, 0, .075, .2, .4, .6]) points.push([f32(x), f32(h), f32(z)]);
    }
  }
  let skipped = 0, changed = 0, active = 0;
  for (const [x, h, z] of points) {
    const scope = run(shared, { x, z: f32(Math.abs(z)), h });
    const before = [draw(), draw(), draw()].map(v => f32(.004 + .9 * v));
    const after = run(block, { ...scope, color: [...before] }).color;
    if (x <= head.limit) {
      skipped++;
      assert.deepEqual(after, before, `head work at ${[x, h, z]} changes the colour`);
    } else {
      active++;
      if (after.some((v, k) => v !== before[k])) changed++;
    }
  }
  assert.ok(skipped > 5000, 'skipped samples ' + skipped);
  assert.ok(active > 200 && changed > .9 * active, `head block changes ${changed} of ${active} samples beyond its guard`);
  assert.equal(head.limit, rayHead);
});

test('the eagle ray head guard is the crown mask edge and every other head term starts beyond it', () => {
  const { head } = rayParts();
  const crown = head.body.match(/float crownMask=smoothstep\(([\d.]+),/);
  assert.ok(crown);
  assert.equal(Number(crown[1]), head.limit);
  const gates = [...head.body.matchAll(/smoothstep\(([\d.]+),[\d.]+,x\)/g)].map(match => Number(match[1]));
  assert.ok(gates.length >= 4);
  assert.ok(gates.every(edge => edge >= head.limit), 'x gates ' + gates);
});

test('the eagle ray keeps its spot footprint derivative in the same convergent block ahead of the new branches', () => {
  const { source, head } = rayParts();
  const albedo = guarded(source, /vec3 albedo\(\) \{()/).body;
  const derivative = albedo.indexOf('fwidth(g)');
  const tail = albedo.indexOf('if (detail.x > 1.5)');
  const belly = guarded(albedo, /if\(detail\.w<0\.\) \{/);
  const crown = albedo.indexOf(head.body);
  assert.ok(tail >= 0 && derivative > tail && derivative < belly.at && belly.at < crown);
  assert.equal(albedo.match(/\b(?:fwidth|dFdx|dFdy)\(/g).length, 1);
  assert.doesNotMatch(belly.body, /\b(?:fwidth|dFdx|dFdy)\(/);
  assert.doesNotMatch(head.body, /\b(?:fwidth|dFdx|dFdy)\(/);
  const cut = albedo.slice(tail, derivative);
  assert.doesNotMatch(cut.slice(cut.indexOf('}') + 1), /\bif\s*\(|\breturn\b/);
});

test('most of the eagle ray upper skin skips the head block', () => {
  const { ray, head } = rayParts();
  let total = 0, skipped = 0;
  for (const { point, area } of skinSamples(ray.geometry, (part, side) => part < 1.5 && side > 0)) {
    total += area;
    if (point[0] <= head.limit) skipped += area;
  }
  assert.ok(total > 10);
  assert.ok(skipped / total > .8, 'upper skin share beyond the head ' + skipped / total);
});

function fishParts() {
  const fish = meshes()['Cove reef fish'];
  const source = fish.material.fragmentShader;
  return { fish, source, eye: guarded(source, /if\(d<(-?[\d.]+)\) \{/), distance: statement(source, /float d=[^;]+;/) };
}

test('the reef fish eye block leaves the scale colour bit-identical wherever its guard skips it', () => {
  const { fish, eye, distance } = fishParts();
  const block = compile(eye.body);
  const draw = random(4096);
  const points = [];
  for (const { mark } of skinSamples(fish.geometry, () => true)) points.push(mark);
  for (const species of [0, 1, 2]) {
    for (let x = .25; x <= .4; x += .004) {
      for (let y = -.1; y <= .6; y += .01) points.push([species, f32(x), f32(y), 0]);
    }
  }
  let skipped = 0, active = 0, changed = 0;
  for (const detail of points) {
    const scope = run(distance, { x: detail[1], y: detail[2], detail });
    const before = [draw(), draw(), draw()].map(v => f32(2 * v));
    const colours = { gold: [1.94, 1.15, .038].map(f32), ink: [.006, .012, .046].map(f32) };
    const after = run(block, { ...scope, ...colours, c: [...before] }).c;
    if (scope.d >= eye.limit) {
      skipped++;
      assert.deepEqual(after, before, `eye work at ${detail} changes the colour`);
    } else {
      active++;
      if (after.some((v, k) => v !== before[k])) changed++;
    }
  }
  assert.ok(skipped > 20000 && active > 1000, `skipped ${skipped}, active ${active}`);
  assert.ok(changed > .95 * active, `eye block changes ${changed} of ${active} samples inside its guard`);
  assert.equal(eye.limit, fishEye);
  assert.match(eye.body, new RegExp(`c=mix\\(c,gold,1\\.-smoothstep\\(\\.041,${String(fishEye).replace('.', '\\.')},d\\)\\)`));
});

test('nearly all reef fish skin skips the eye block', () => {
  const { fish, eye, distance } = fishParts();
  let total = 0, skipped = 0;
  for (const { mark, area } of skinSamples(fish.geometry, () => true)) {
    const { d } = run(distance, { x: mark[1], y: mark[2], detail: mark });
    total += area;
    if (d >= eye.limit) skipped += area;
  }
  assert.ok(total > 1);
  assert.ok(skipped / total > .95, 'fish skin share outside the eye ' + skipped / total);
});
