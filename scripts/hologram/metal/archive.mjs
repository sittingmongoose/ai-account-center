import { createHash } from 'node:crypto';
import { validateLayout } from './fields.mjs';

const keyPattern = /^p[0-9a-f]{16}$/;
const blends = new Set(['opaque', 'alpha', 'add', 'premultiplied', 'premultipliedAdd']);
const primitives = new Set(['point', 'line', 'strip', 'triangle']);
const byteFormats = new Set([undefined, 'snorm', 'unorm', 'uint']);
const plain = value => value !== null && typeof value === 'object' && !Array.isArray(value);
const uint = value => Number.isSafeInteger(value) && value >= 0;
const named = value => typeof value === 'string' && value.length > 0;

function uniqueRows(rows, member, label) {
  if (!Array.isArray(rows) || !rows.every(plain) ||
      new Set(rows.map(row => row[member])).size !== rows.length ||
      new Set(rows.map(row => row.name)).size !== rows.length) throw Error('Invalid ' + label);
}

export function archiveSeal({ digest, layouts, styles, metal }) {
  return createHash('sha256').update(JSON.stringify([digest, layouts, styles, metal])).digest('hex');
}

export function archiveStages(metal) {
  if (typeof metal !== 'string' || !metal.trimStart().startsWith('#include <metal_stdlib>\n')) throw Error('Missing Metal stage source');
  const stages = [];
  let offset = 0;
  for (const match of metal.matchAll(/\n*#include <metal_stdlib>\n.*?\}\n(?=\n*#include <metal_stdlib>\n|$)/gs)) {
    if (match.index !== offset) throw Error('Unrecognized Metal source at byte ' + offset);
    const [source] = match;
    const namespaces = [...source.matchAll(/^namespace aac_(p[0-9a-f]{16})_([vf]) \{$/gm)];
    const hosts = [...source.matchAll(/\[\[host_name\("([^"]+)"\)\]\]/g)];
    if (namespaces.length !== 1 || hosts.length !== 1 || !source.trimEnd().endsWith('}')) {
      throw Error('Expected one Metal namespace and entry point per stage');
    }
    const [, key, stage] = namespaces[0];
    const name = key + '_' + stage;
    const kind = stage === 'v' ? 'vertex' : 'fragment';
    if (hosts[0][1] !== name || !source.slice(hosts[0].index).startsWith(hosts[0][0] + ' ' + kind + ' ') ||
        !new RegExp('^' + kind + ' \\w+ ' + name + '\\(').test(source.slice(hosts[0].index + hosts[0][0].length + 1))) {
      throw Error('Metal entry point does not match ' + name);
    }
    stages.push({ key, stage, source });
    offset += source.length;
  }
  if (!stages.length || offset !== metal.length) throw Error('Unterminated Metal stage source');
  return stages;
}

function bindingLocations(source, binding) {
  return new Set([...source.matchAll(new RegExp('\\[\\[' + binding + '\\((\\d+)\\)\\]\\]', 'g'))].map(match => Number(match[1])));
}

function sameLocations(a, b) {
  return a.size === b.size && [...a].every(location => b.has(location));
}

export function validateArchive(data, programs = null) {
  if (!plain(data) || !/^[0-9a-f]{64}$/.test(data.digest) || !plain(data.layouts) || !Array.isArray(data.styles)) {
    throw Error('Invalid Metal archive');
  }

  const layouts = Object.entries(data.layouts);
  const keys = new Set(layouts.map(([key]) => key));
  if (!keys.size || (programs && (programs.length !== keys.size || programs.some(({ key }) => !keys.has(key))))) {
    throw Error('Archived layouts do not match the program catalogue');
  }

  for (const [key, layout] of layouts) {
    if (!keyPattern.test(key) || !plain(layout) || typeof layout.readableDepth !== 'boolean') {
      throw Error('Invalid Metal layout ' + key);
    }
    validateLayout(layout);
    uniqueRows(layout.attributes, 'location', key + ' attributes');
    uniqueRows(layout.textures, 'slot', key + ' textures');
    if (!layout.attributes.every(({ name, location, size }) => named(name) && uint(location) && [1, 2, 3, 4, 16].includes(size)) ||
        !layout.textures.every(({ name, slot, depth }) => named(name) && uint(slot) && typeof depth === 'boolean')) {
      throw Error('Invalid Metal layout references for ' + key);
    }
  }

  const stages = archiveStages(data.metal);
  const remaining = new Set([...keys].flatMap(key => [key + '_v', key + '_f']));
  const sourceByStage = new Map();
  for (const { key, stage, source } of stages) {
    const name = key + '_' + stage;
    if (!remaining.delete(name)) throw Error('Unexpected or duplicate Metal stage ' + name);
    sourceByStage.set(name, source);
  }
  if (remaining.size) throw Error('Missing Metal stages: ' + [...remaining].join(' '));

  for (const [key, layout] of layouts) {
    const vertex = sourceByStage.get(key + '_v');
    const fragment = sourceByStage.get(key + '_f');
    const attributes = new Set(layout.attributes.flatMap(({ location, size }) =>
      Array.from({ length: size === 16 ? 4 : 1 }, (_, index) => location + index)));
    const textures = new Set(layout.textures.map(({ slot }) => slot));
    const readableDepth = /\bfloat4 aacDepth \[\[color\(1\)\]\];/.test(fragment);
    if (!sameLocations(attributes, bindingLocations(vertex, 'attribute')) ||
        !sameLocations(textures, bindingLocations(vertex + fragment, 'texture')) || readableDepth !== layout.readableDepth) {
      throw Error('Layout does not match Metal stage references for ' + key);
    }
  }

  const styled = new Set();
  const uniqueStyles = new Set();
  for (const style of data.styles) {
    if (!plain(style) || !keys.has(style.key)) throw Error('Style references an unknown program: ' + style?.key);
    const { key, blend, attributes, volume, depthTest, writesDepth, depthFunc, primitive } = style;
    const layout = data.layouts[key];
    if (!blends.has(blend) || !primitives.has(primitive) || (volume !== undefined && typeof volume !== 'boolean') ||
        typeof depthTest !== 'boolean' || typeof writesDepth !== 'boolean' || (writesDepth && !layout.readableDepth) ||
        !uint(depthFunc) || depthFunc >= 8 || !Array.isArray(attributes) || attributes.length !== layout.attributes.length ||
        !attributes.every((value, index) => plain(value) && value.location === layout.attributes[index].location &&
          value.size === layout.attributes[index].size && typeof value.instance === 'boolean' && byteFormats.has(value.bytes))) {
      throw Error('Style does not match layout ' + key);
    }
    const identity = JSON.stringify([key, blend, primitive, depthTest, writesDepth, depthFunc, volume ?? false,
      attributes.map(({ location, size, instance, bytes }) => [location, size, instance, bytes])]);
    if (uniqueStyles.has(identity)) throw Error('Duplicate Metal style ' + key);
    uniqueStyles.add(identity);
    styled.add(key);
  }
  if (styled.size !== keys.size) throw Error('Archived programs lack styles: ' + [...keys].filter(key => !styled.has(key)).join(' '));
  if (data.seal !== archiveSeal(data)) throw Error('The Metal archive is not what the bake wrote. Run node scripts/hologram/metal/bake.mjs');
  return stages;
}
