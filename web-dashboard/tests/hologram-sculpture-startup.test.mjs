import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { artwork } from '../hologram/worlds/artwork.js';

const ui = new URL('../../dist/ui/', import.meta.url);
const html = readFileSync(new URL('app/index.html', ui), 'utf8');
const paths = [...html.matchAll(/'(\/pkg\/[a-f0-9]{12}\/(?:landscapes|scenery)\.mjs)'/g)].map(match => match[1]);
const load = name => import(new URL('.' + paths.find(path => path.endsWith('/' + name + '.mjs')), ui));
const names = ['beacon', 'chalet', 'fastback', 'tug'];

test('importing and binding restore no sculptures, each first read restores exactly its own bytes once', async t => {
  const restored = [];
  const decode = TextDecoder.prototype.decode;
  t.mock.method(TextDecoder.prototype, 'decode', function (...args) {
    const value = decode.apply(this, args);
    if (names.some(name => artwork[name] === value)) restored.push(value.length);
    return value;
  });
  const { bindScenery } = await load('landscapes');
  const media = await load('scenery');
  const stage = bindScenery(media);
  assert.deepEqual(restored, []);
  const sizes = [];
  for (const name of names) {
    assert.equal(media.artwork[name], artwork[name]);
    sizes.push(artwork[name].length);
    assert.equal(bindScenery(media), stage);
    assert.equal(media.artwork[name], artwork[name]);
    assert.deepEqual(restored, sizes);
  }
});

test('invalid model overrides fail before installation and a valid replacement can be rebound', async () => {
  const { bindScenery } = await load('landscapes');
  const media = await load('scenery');
  const stage = bindScenery(media);
  for (const name of names) {
    for (const value of [undefined, '', 1, () => artwork[name]]) {
      const damaged = { ...media.artwork, [name]: value };
      assert.throws(() => bindScenery({ ...media, artwork: damaged }), /Incomplete landscape artwork/);
    }
    const next = { ...media.artwork };
    Object.defineProperty(next, name, { get: () => '' });
    assert.throws(() => bindScenery({ ...media, artwork: next }), /Incomplete landscape artwork/);
    assert.equal(bindScenery({ ...media, artwork: Object.freeze({ ...media.artwork }) }), stage);
    assert.equal(bindScenery(media), stage);
  }
});
