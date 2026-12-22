import { isDeepStrictEqual } from 'node:util';

export function stageSource(source, stage, name) {
  const msl = source.replace(/^#pragma clang diagnostic ignored .*$/gm, '').replace(/[ \t]*\/\/[^\n]*/g, '');
  const start = msl.indexOf('using namespace metal;');
  const entry = stage === 'vert' ? 'vertex' : 'fragment';
  const signature = new RegExp(`^${entry} \\w+ ${name}\\(`, 'm');
  if (start < 0 || !signature.test(msl)) throw new Error(`Unexpected Metal output for ${name}`);
  const body = msl.slice(start).replace(/^constant \w+ (_\d+) = \{\};\n/gm, (declaration, symbol) =>
    msl.match(new RegExp('\\b' + symbol + '\\b', 'g'))?.length === 1 ? '' : declaration
  ).replace(signature, `[[host_name("${name}")]] $&`);
  return `${msl.slice(0, start)}namespace aac_${name} {\n${body}}\n`;
}

export function programLayout(vert, frag) {
  for (const input of frag.inputs ?? []) {
    const output = vert.outputs?.find(item => item.location === input.location);
    if (output?.name !== input.name || output.type !== input.type) {
      throw new Error(`Unmatched fragment input ${input.name} at location ${input.location}`);
    }
  }
  const sizes = { float: 1, vec2: 2, vec3: 3, vec4: 4, mat4: 16 };
  const attributes = (vert.inputs ?? []).map(({ name, location, type, array }) => {
    if (!sizes[type] || array) throw new Error(`Unsupported attribute ${name} (${type})`);
    return { name, location, size: sizes[type] };
  }).sort((a, b) => a.location - b.location);
  const textures = new Map();
  let uniforms = [];
  let bytes = 0;
  for (const stage of [vert, frag]) {
    for (const { name, binding: slot, type, array } of stage.textures ?? []) {
      if (!/^sampler[23]D$/.test(type) || array) throw new Error(`Unsupported texture ${name} (${type})`);
      if (stage === vert && name === 'planar') throw new Error('The planar render target is synchronized for fragment sampling only');
      const depth = type === 'sampler3D';
      const other = textures.get(slot);
      if (other && (other.name !== name || other.depth !== depth)) throw new Error(`Texture conflict at ${slot}`);
      textures.set(slot, { name, slot, depth });
    }
    for (const block of stage.ubos ?? []) {
      if (block.binding !== 0 || block.name !== 'AACUniforms') throw new Error(`Unexpected block ${block.name}`);
      const members = stage.types[block.type].members.map(({ name, type, offset, array }) => {
        if (array?.length > 1) throw new Error(`Unsupported multidimensional uniform ${name}`);
        return { name, type, offset, count: array?.[0] ?? 1 };
      });
      if (uniforms.length && !isDeepStrictEqual(uniforms, members)) {
        throw new Error('Vertex and fragment uniform layouts differ');
      }
      uniforms = members;
      bytes = Math.ceil(block.block_size / 16) * 16;
    }
  }
  const readableDepth = (frag.outputs ?? []).some(({ location, name, type }) => location === 1 && name === 'aacDepth' && type === 'vec4');
  return { uniforms, bytes, attributes, textures: [...textures.values()].sort((a, b) => a.slot - b.slot), readableDepth };
}
