import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const page = readFileSync(new URL('../leptos/index.html', import.meta.url), 'utf8');
const begin = page.indexOf('\n      };\n', page.indexOf('const recoverRuntime = async')) + '\n      };\n'.length;
const end = page.indexOf('const startNotice =', begin);
assert.ok(begin > 10 && end > begin, 'index.html defines what Reload does between the recovery and the notice');
const source = page.slice(begin, end).replaceAll('{{PKG}}', '/pkg/0123456789ab').replaceAll('{{CSS}}', '/app/app.css?v=0123456789ab');
const HERE = 'http://127.0.0.1:4000/app/home';
const PROGRAM = ['/pkg/0123456789ab/aac_web.js', '/pkg/0123456789ab/aac_web_bg.wasm', '/app/app.css?v=0123456789ab'];

const channels = [];
class Channel extends MessageChannel {
  constructor() {
    super();
    channels.push(this);
  }
}
test.after(() => channels.forEach(({ port1 }) => port1.close()));

class Worker extends EventTarget {
  constructor(name, state, seen, hears = () => {}) {
    super();
    Object.assign(this, { name, state, seen, hears });
  }
  turns(state) {
    this.state = state;
    this.dispatchEvent(new Event('statechange'));
  }
  postMessage({ type }, [port] = []) {
    this.seen.push(`${this.name} hears ${type}`);
    this.hears(type, port, this);
  }
}

const renews = (whole) => (type, port) => { if (type === 'renew-copy') port.postMessage(whole); };
const takesOver = (type, port, worker) => {
  if (type === 'renew-copy') port.postMessage(true);
  if (type === 'activate-now') queueMicrotask(() => worker.turns('activated'));
};

function visit({ served = async () => new Response('page'), update = async () => {}, ...roles } = {}) {
  const seen = [], limits = [];
  const scope = (path) => ({
    scope: path, installing: null, waiting: null, active: null, unregister: async () => seen.push(`unregistered ${path}`),
  });
  const own = scope('/'), other = scope('/separate-app/');
  for (const [role, [state, hears]] of Object.entries(roles)) own[role] = new Worker(role, state, seen, hears);
  own.update = async () => { seen.push('looks for an update'); await update(own, seen); };
  const saved = new Map([['http://127.0.0.1:4000/app/home', 'saved page']]);
  const container = Object.keys(roles).length ? { getRegistration: async () => own, getRegistrations: async () => [own, other] } : undefined;
  const reloaded = Promise.withResolvers();
  const press = new Function(
    'window', 'navigator', 'caches', 'fetch', 'location', 'setTimeout', 'MessageChannel', `${source}\nreturn startAgain;`,
  )({ caches: true }, { serviceWorker: container }, {
    keys: async () => (container ? ['aac-shell-0123456789ab'] : []),
    open: async () => ({ keys: async () => [...saved.keys()], delete: async (key) => { seen.push('deleted a saved file'); return saved.delete(key); } }),
  }, async (address, { cache }) => {
    if (address === HERE) return served();
    seen.push(`${cache} ${address}`);
    return new Response('file');
  }, { href: HERE, reload: () => { seen.push('reloaded'); reloaded.resolve(); } }, (run, ms) => limits.push([ms, run]), Channel);
  const button = {};
  press({ target: button });
  assert.equal(button.disabled, true);
  return { seen, own, limits, reloaded: reloaded.promise };
}

test('an answer that is not the dashboard costs neither the saved copy nor anyone\'s registration', async () => {
  const { seen, reloaded } = visit({
    served: async () => new Response('Please sign in to the network'),
    update: async () => { throw new TypeError('sw.js is a page'); },
    active: ['activated', renews(false)],
  });
  await reloaded;
  assert.deepEqual(seen, ['looks for an update', 'active hears renew-copy', ...PROGRAM.map((file) => `reload ${file}`), 'reloaded']);
});

test('a server that answers has the worker renew its copy, and the page reloads once it is whole', async () => {
  const answer = Promise.withResolvers();
  const { seen, reloaded } = visit({ active: ['activated', async (type, port) => port.postMessage(await answer.promise)] });
  await new Promise(setImmediate);
  assert.deepEqual(seen, ['looks for an update', 'active hears renew-copy'], 'the page waits for the copy');
  answer.resolve(true);
  await reloaded;
  assert.deepEqual(seen, ['looks for an update', 'active hears renew-copy', 'reloaded']);
});

test('without the server, or while it fails, only the page reloads', async () => {
  for (const served of [async () => { throw new TypeError('offline'); }, async () => new Response('', { status: 503 })]) {
    const { seen, reloaded } = visit({ served, active: ['activated', renews(true)] });
    await reloaded;
    assert.deepEqual(seen, ['reloaded']);
  }
});

test('an update found by the press is installed, put in charge and then loaded, whatever the worker before it understands', async () => {
  const { seen, own, reloaded } = visit({
    active: ['activated'],
    update: async (registration, heard) => { registration.installing = new Worker('update', 'installing', heard, takesOver); },
  });
  await new Promise(setImmediate);
  assert.deepEqual(seen, ['looks for an update'], 'the page waits for the installation');
  own.waiting = own.installing;
  own.installing = null;
  own.waiting.turns('installed');
  await reloaded;
  assert.deepEqual(seen, ['looks for an update', 'active hears activate-now', 'update hears activate-now', 'reloaded']);
});

test('an update that cannot be installed leaves the worker in charge to renew its copy', async () => {
  const { seen, own, reloaded } = visit({
    active: ['activated', renews(true)],
    update: async (registration, heard) => { registration.installing = new Worker('update', 'installing', heard); },
  });
  await new Promise(setImmediate);
  const failed = own.installing;
  own.installing = null;
  failed.turns('redundant');
  await reloaded;
  assert.deepEqual(seen, ['looks for an update', 'active hears renew-copy', 'reloaded']);
});

test('an update that has been waiting renews its copy before it takes over', async () => {
  const { seen, reloaded } = visit({ active: ['activated'], waiting: ['installed', takesOver] });
  await reloaded;
  assert.deepEqual(seen, [
    'looks for an update', 'waiting hears renew-copy', 'active hears activate-now', 'waiting hears activate-now', 'reloaded',
  ]);
});

test('a worker that never answers holds the page for half a minute at most', async () => {
  const { seen, limits, reloaded } = visit({ active: ['activated'] });
  await new Promise(setImmediate);
  assert.deepEqual(seen, ['looks for an update', 'active hears renew-copy']);
  assert.deepEqual(limits.map(([ms]) => ms), [30000]);
  limits[0][1]();
  await reloaded;
  assert.equal(seen.filter((event) => event === 'reloaded').length, 1);
});

test('a browser without a worker, such as the iPhone app, fetches the program past its cache', async () => {
  const { seen, reloaded } = visit();
  await reloaded;
  assert.deepEqual(seen, [...PROGRAM.map((file) => `reload ${file}`), 'reloaded']);
});
