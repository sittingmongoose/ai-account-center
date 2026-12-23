const f = Math.fround;
export const work = { arithmetic: 0, transcendental: 0 };
const size = v => Array.isArray(v) ? v.length : 1;
const heavy = (v, n = 1) => { work.transcendental += n * size(v); return v; };
const lanes = 'xyzw', colors = 'rgba';

function tokenize(source) {
  const pattern = /\s*(?:(\d+\.\d*(?:e[-+]?\d+)?|\.\d+(?:e[-+]?\d+)?|\d+(?:e[-+]?\d+)?)|([A-Za-z_]\w*)|(\+=|-=|\*=|\/=|==|!=|<=|>=|&&|\|\||[-+*/<>=!?:;,.(){}[\]]))/y;
  const tokens = [];
  let at = 0;
  while (at < source.length) {
    pattern.lastIndex = at;
    const match = pattern.exec(source);
    if (!match) {
      if (/^\s*$/.test(source.slice(at))) break;
      throw new Error('cannot read GLSL at ' + source.slice(at, at + 40));
    }
    at = pattern.lastIndex;
    if (match[1] !== undefined) tokens.push({ kind: 'number', value: f(Number(match[1])) });
    else if (/^(?:high|medium|low)p$/.test(match[2])) continue;
    else if (match[2] !== undefined) tokens.push({ kind: 'name', value: match[2] });
    else if (match[3] !== undefined) tokens.push({ kind: 'symbol', value: match[3] });
  }
  return tokens;
}

const map = (a, fn) => Array.isArray(a) ? a.map(fn) : fn(a);
const zip = (a, b, fn) => {
  if (Array.isArray(a) && Array.isArray(b)) {
    if (a.length !== b.length) throw new Error('vector size mismatch');
    return a.map((x, i) => fn(x, b[i]));
  }
  if (Array.isArray(a)) return a.map(x => fn(x, b));
  if (Array.isArray(b)) return b.map(y => fn(a, y));
  return fn(a, b);
};
const zip3 = (a, b, c, fn) => {
  const size = [a, b, c].find(Array.isArray)?.length;
  if (size === undefined) return fn(a, b, c);
  const at = (v, i) => Array.isArray(v) ? v[i] : v;
  return Array.from({ length: size }, (_, i) => fn(at(a, i), at(b, i), at(c, i)));
};
const flatten = args => args.flatMap(a => Array.isArray(a) ? a : [a]);
const vector = size => (...args) => {
  const values = flatten(args).map(Number).map(f);
  if (values.length === 1) return Array(size).fill(values[0]);
  if (values.length < size) throw new Error('short vector constructor');
  return values.slice(0, size);
};
const dot = (a, b) => a.reduce((sum, x, i) => f(sum + f(x * b[i])), 0);
const smooth = (e0, e1, x) => {
  const t = Math.min(1, Math.max(0, f(f(x - e0) / f(e1 - e0))));
  return f(f(t * t) * f(3 - f(2 * t)));
};

export const builtins = {
  vec2: vector(2), vec3: vector(3), vec4: vector(4),
  mat2: (...args) => ({ mat: flatten(args).map(f) }),
  mat4: (...args) => ({ mat: flatten(args).map(f) }),
  float: x => f(Number(x)), int: x => Math.trunc(x), bool: x => !!x,
  abs: a => map(a, x => Math.abs(x)),
  sign: a => map(a, x => x > 0 ? 1 : x < 0 ? -1 : 0),
  floor: a => map(a, x => Math.floor(x)),
  ceil: a => map(a, x => Math.ceil(x)),
  fract: a => map(a, x => f(x - Math.floor(x))),
  sin: a => heavy(map(a, x => f(Math.sin(x)))),
  cos: a => heavy(map(a, x => f(Math.cos(x)))),
  exp: a => heavy(map(a, x => f(Math.exp(x)))),
  atan: (y, x = 1) => heavy(zip(y, x, (a, b) => f(Math.atan2(a, b)))),
  pow: (a, b) => heavy(zip(a, b, (x, y) => f(Math.pow(x, y)))),
  sqrt: a => heavy(map(a, x => f(Math.sqrt(x)))),
  inversesqrt: a => heavy(map(a, x => f(1 / Math.sqrt(x)))),
  max: (a, b) => zip(a, b, Math.max),
  min: (a, b) => zip(a, b, Math.min),
  mod: (a, b) => zip(a, b, (x, y) => f(x - f(y * Math.floor(f(x / y))))),
  step: (e, x) => zip(e, x, (a, b) => b < a ? 0 : 1),
  clamp: (x, lo, hi) => zip3(x, lo, hi, (a, b, c) => Math.min(c, Math.max(b, a))),
  mix: (x, y, t) => zip3(x, y, t, (a, b, c) => f(a + f(f(b - a) * c))),
  smoothstep: (e0, e1, x) => zip3(e0, e1, x, smooth),
  dot,
  length: a => Array.isArray(a) ? heavy(f(Math.sqrt(dot(a, a)))) : Math.abs(a),
  lessThan: (a, b) => zip(a, b, (x, y) => x < y),
  all: a => a.every(Boolean),
  any: a => a.some(Boolean),
};

const arithmetic = {
  '+': (x, y) => f(x + y), '-': (x, y) => f(x - y), '*': (x, y) => f(x * y), '/': (x, y) => f(x / y),
};
const isMatrix = v => v?.mat !== undefined;
const square = ({ mat }, v) => {
  if (mat.length !== v.length * v.length) throw new Error('matrix and vector sizes differ');
  return mat;
};
const binary = (op, a, b) => {
  if (op === '*' && isMatrix(a) && isMatrix(b)) {
    const side = Math.sqrt(b.mat.length);
    return { mat: Array.from({ length: side }, (_, column) => binary('*', a, entry(b, column))).flat() };
  }
  if (op === '*' && isMatrix(a) && Array.isArray(b)) {
    const m = square(a, b);
    return b.map((_, row) => b.reduce((sum, x, column) => f(sum + f(m[column * b.length + row] * x)), 0));
  }
  if (op === '*' && Array.isArray(a) && isMatrix(b)) {
    const m = square(b, a);
    return a.map((_, column) => a.reduce((sum, x, row) => f(sum + f(x * m[column * a.length + row])), 0));
  }
  if (isMatrix(a) || isMatrix(b)) throw new Error('unsupported matrix operation');
  const result = zip(a, b, arithmetic[op]);
  work.arithmetic += size(result);
  if (op === '/') heavy(result);
  return result;
};
const swizzle = (value, name) => {
  const set = lanes.includes(name[0]) ? lanes : colors;
  const picked = [...name].map(c => {
    const i = set.indexOf(c);
    if (i < 0 || i >= value.length) throw new Error('bad swizzle ' + name);
    return value[i];
  });
  return picked.length === 1 ? picked[0] : picked;
};
const entry = (value, i) => {
  if (!isMatrix(value)) return value[i];
  const side = Math.sqrt(value.mat.length);
  return value.mat.slice(i * side, (i + 1) * side);
};
const same = (a, b) => Array.isArray(a) && Array.isArray(b) ? a.length === b.length && a.every((x, i) => x === b[i]) : a === b;
const types = new Set(['float', 'vec2', 'vec3', 'vec4', 'bool', 'int', 'mat2', 'mat4']);

function parser(tokens) {
  let at = 0;
  const peek = (value, offset = 0) => tokens[at + offset]?.value === value;
  const take = value => {
    const token = tokens[at];
    if (value !== undefined && token?.value !== value) throw new Error(`expected ${value} near token ${at}: ${token?.value}`);
    at++;
    return token;
  };
  const accept = value => peek(value) ? (at++, true) : false;

  function primary() {
    const token = take();
    if (token.kind === 'number') return () => token.value;
    if (token.value === '(') {
      const inner = expression();
      take(')');
      return inner;
    }
    if (token.kind !== 'name') throw new Error('unexpected ' + token.value);
    const name = token.value;
    if (name === 'true' || name === 'false') return () => name === 'true';
    if (accept('(')) {
      const args = [];
      if (!accept(')')) {
        do args.push(expression()); while (accept(','));
        take(')');
      }
      return scope => scope.call(name, args.map(a => a(scope)));
    }
    return scope => scope.get(name);
  }
  function postfix() {
    let node = primary();
    while (peek('.') || peek('[')) {
      if (accept('.')) {
        const name = take().value, base = node;
        node = scope => swizzle(base(scope), name);
      } else {
        take('[');
        const index = expression(), base = node;
        take(']');
        node = scope => entry(base(scope), Math.trunc(index(scope)));
      }
    }
    return node;
  }
  function unary() {
    if (accept('-')) { const v = unary(); return scope => map(v(scope), x => f(-x)); }
    if (accept('+')) return unary();
    if (accept('!')) { const v = unary(); return scope => !v(scope); }
    return postfix();
  }
  const chain = (next, ops, apply) => () => {
    let node = next();
    for (;;) {
      const op = ops.find(o => peek(o));
      if (!op) return node;
      take(op);
      const left = node, right = next();
      node = scope => apply(op, left, right, scope);
    }
  };
  const product = chain(unary, ['*', '/'], (op, l, r, s) => binary(op, l(s), r(s)));
  const sum = chain(product, ['+', '-'], (op, l, r, s) => binary(op, l(s), r(s)));
  const compare = chain(sum, ['<=', '>=', '<', '>'], (op, l, r, s) => {
    const a = l(s), b = r(s);
    return op === '<' ? a < b : op === '>' ? a > b : op === '<=' ? a <= b : a >= b;
  });
  const equal = chain(compare, ['==', '!='], (op, l, r, s) => same(l(s), r(s)) === (op === '=='));
  const both = chain(equal, ['&&'], (op, l, r, s) => l(s) && r(s));
  const either = chain(both, ['||'], (op, l, r, s) => l(s) || r(s));
  function expression() {
    const test = either();
    if (!accept('?')) return test;
    const yes = expression();
    take(':');
    const no = expression();
    return scope => test(scope) ? yes(scope) : no(scope);
  }

  function assignment() {
    const name = take().value;
    let lane = null, index = null;
    if (accept('[')) {
      index = expression();
      take(']');
    }
    if (accept('.')) lane = take().value;
    const op = take().value;
    const value = expression();
    return scope => {
      let next = value(scope);
      const whole = scope.get(name), column = index && Math.trunc(index(scope));
      const current = index ? entry(whole, column) : whole;
      const old = lane ? swizzle(current, lane) : current;
      if (op !== '=') next = binary(op[0], old, next);
      if (!lane) return scope.set(name, next);
      const set = lanes.includes(lane[0]) ? lanes : colors;
      const copy = current.slice();
      [...lane].forEach((c, i) => { copy[set.indexOf(c)] = Array.isArray(next) ? next[i] : next; });
      if (index) whole.mat.splice(column * copy.length, copy.length, ...copy);
      else scope.set(name, copy);
    };
  }
  function statement() {
    if (accept('{')) {
      const body = [];
      while (!accept('}')) body.push(statement());
      return scope => {
        const inner = scope.child();
        for (const run of body) {
          const result = run(inner);
          if (result) return result;
        }
      };
    }
    if (accept('if')) {
      take('(');
      const test = expression();
      take(')');
      const yes = statement();
      const no = accept('else') ? statement() : null;
      return scope => test(scope) ? yes(scope) : no?.(scope);
    }
    if (accept('for')) {
      take('(');
      const start = statement(), test = expression();
      take(';');
      const counter = take().value;
      take('+');
      take('+');
      take(')');
      const body = statement();
      return scope => {
        const inner = scope.child();
        for (start(inner); test(inner); inner.set(counter, inner.get(counter) + 1)) {
          const result = body(inner);
          if (result) return result;
        }
      };
    }
    if (accept('return')) {
      const value = peek(';') ? null : expression();
      take(';');
      return scope => ({ value: value?.(scope) });
    }
    accept('const');
    if (types.has(tokens[at].value) && tokens[at + 1]?.kind === 'name') {
      take();
      const declared = [];
      do {
        const name = take().value;
        const value = accept('=') ? expression() : null;
        declared.push([name, value]);
      } while (accept(','));
      take(';');
      return scope => {
        for (const [name, value] of declared) scope.declare(name, value ? value(scope) : 0);
      };
    }
    let operator = at + 1;
    if (peek('[', 1)) operator = tokens.findIndex((token, i) => i > at && token.value === ']') + 1;
    if (tokens[operator]?.value === '.') operator += 2;
    const isAssignment = tokens[at].kind === 'name' && ['=', '+=', '-=', '*=', '/='].includes(tokens[operator]?.value);
    const run = isAssignment ? assignment() : expression();
    take(';');
    return scope => { run(scope); };
  }
  return { statement, expression, take, peek, accept, done: () => at >= tokens.length, next: () => tokens[at] };
}

class Scope {
  constructor(parent, program) { this.parent = parent; this.program = program; this.values = new Map(); }
  child() { return new Scope(this, this.program); }
  declare(name, value) { this.values.set(name, value); }
  find(name) {
    for (let s = this; s; s = s.parent) if (s.values.has(name)) return s;
    return null;
  }
  get(name) {
    const owner = this.find(name);
    if (!owner) throw new Error('unknown name ' + name);
    return owner.values.get(name);
  }
  set(name, value) {
    const owner = this.find(name);
    if (!owner) throw new Error('assignment to unknown ' + name);
    owner.values.set(name, value);
  }
  call(name, args) { return this.program.call(name, args); }
}

export function functionSource(shader, name) {
  const head = new RegExp(`\\b(?:void|float|vec2|vec3|vec4|mat4|bool)\\s+${name}\\s*\\(`).exec(shader);
  if (!head) throw new Error('missing GLSL function ' + name);
  let depth = 0, at = shader.indexOf('{', head.index);
  for (let i = at; i < shader.length; i++) {
    if (shader[i] === '{') depth++;
    if (shader[i] === '}' && --depth === 0) return shader.slice(head.index, i + 1);
  }
  throw new Error('unterminated GLSL function ' + name);
}

export function program(sources, globals = {}, natives = {}) {
  const functions = new Map();
  for (const source of sources) {
    const p = parser(tokenize(source));
    while (!p.done()) {
      p.take();
      const name = p.take().value;
      p.take('(');
      const params = [];
      if (!p.accept(')')) {
        do {
          const shared = p.accept('inout');
          if (p.peek('in')) p.take();
          p.take();
          params.push({ name: p.take().value, shared });
        } while (p.accept(','));
        p.take(')');
      }
      functions.set(name, { params, body: p.statement() });
    }
  }
  const root = new Scope(null, null);
  const self = {
    call(name, args) {
      const fn = functions.get(name);
      if (!fn) {
        const native = natives[name] ?? builtins[name];
        if (!native) throw new Error('unknown function ' + name);
        const result = native(...args);
        if (!/^(vec\d|mat[24]|float|int|bool)$/.test(name)) work.arithmetic += size(result);
        return result;
      }
      const scope = root.child();
      fn.params.forEach(({ name, shared }, i) => scope.declare(name, Array.isArray(args[i]) ? args[i].slice() :
        isMatrix(args[i]) && !shared ? { mat: args[i].mat.slice() } : args[i]));
      return fn.body(scope)?.value;
    },
  };
  root.program = self;
  for (const [name, value] of Object.entries(globals)) root.declare(name, value);
  return self;
}
