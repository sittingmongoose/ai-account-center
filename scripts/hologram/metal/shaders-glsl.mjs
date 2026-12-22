const builtins = {
  modelMatrix: 'mat4',
  modelViewMatrix: 'mat4',
  projectionMatrix: 'mat4',
  viewMatrix: 'mat4',
  normalMatrix: 'mat3',
  cameraPosition: 'vec3',
};

function prefix(source, vertex, { defines, instanced, instanceColor, writesDepth }) {
  const lines = ['#version 450', '#define HIGH_PRECISION 1', '#define texture2D texture'];
  if (!vertex && /\bsubgroupAny\s*\(/.test(source)) {
    lines.push('#extension GL_KHR_shader_subgroup_vote : require');
  }
  lines.push('#define AAC_METAL 1');
  for (const [name, value] of Object.entries(defines ?? {})) {
    if (value !== false) lines.push(`#define ${name} ${value}`);
  }
  if (instanced) lines.push('#define USE_INSTANCING');
  if (instanceColor) lines.push('#define USE_INSTANCING_COLOR');
  for (const [name, type] of Object.entries(builtins)) {
    const declared = new RegExp(`\\buniform\\s+(?:highp\\s+)?${type}\\s+[^;]*\\b${name}\\b`);
    if (new RegExp(`\\b${name}\\b`).test(source) && !declared.test(source)) {
      lines.push(`uniform ${type} ${name};`);
    }
  }
  if (vertex) {
    lines.push('#define attribute in', 'in vec3 position, normal;', 'in vec2 uv;');
    if (instanced) lines.push('in mat4 instanceMatrix;');
    if (instanceColor) lines.push('in vec3 instanceColor;');
  } else {
    lines.push('layout(location=0) out vec4 aacColor;');
    if (writesDepth) lines.push('layout(location=1) out vec4 aacDepth;');
    lines.push('#define gl_FragColor aacColor', '#define dFdy(x) (-dFdy(x))');
    if (/\bsceneDepth\b/.test(source)) {
      lines.push('layout(input_attachment_index=1,set=2,binding=0) uniform subpassInput aacScene;');
      source = source.replace(/\btexelFetch\s*\(\s*sceneDepth\s*,\s*ivec2\s*\(\s*gl_FragCoord\.xy\s*\)\s*,\s*0\s*\)/g, 'subpassLoad(aacScene)');
      if (/\bsceneDepth\b/.test(source)) throw new Error('sceneDepth is read only as texelFetch(sceneDepth, ivec2(gl_FragCoord.xy), 0)');
    }
    if (/\bgl_FragCoord\.xy\b/.test(source)) {
      lines.push('uniform float aacViewportHeight;');
      source = source.replace(/\bgl_FragCoord\.xy\b/g, 'vec2(gl_FragCoord.x, aacViewportHeight - gl_FragCoord.y)');
    }
    if (/\btexture(?:2D)?\s*\(\s*planar\s*,/.test(source)) {
      lines.push('vec4 aacMirror(sampler2D image, vec2 uv) { return texture(image, vec2(uv.x, 1.0 - uv.y)); }');
      source = source.replace(/\btexture(?:2D)?\s*\(\s*planar\s*,/g, 'aacMirror(planar,');
    }
  }
  return [...lines, '#line 1', source].join('\n');
}

export function depthEntry(preprocessed) {
  const entry = /\bvoid\s+main\s*\(\s*(?:void\s*)?\)\s*\{/g;
  const found = preprocessed.match(entry)?.length ?? 0;
  if (found !== 1) throw new Error(`Expected one fragment entry point, found ${found}`);
  const written = /\bgl_FragDepth\b/.test(preprocessed) ? 'gl_FragDepth' : 'gl_FragCoord.z';
  return preprocessed.replace(entry, 'void aacMain() {') + `\nvoid main() { aacMain(); aacDepth = vec4(${written}); }\n`;
}

function declarations(bindings, names, render) {
  return names.split(',').map(item => {
    const name = item.trim();
    if (!bindings.has(name)) bindings.set(name, bindings.size);
    return render(name, bindings.get(name));
  }).join(' ');
}

export function shaderPair(program) {
  const varyings = new Map();
  const textures = new Map();
  function stage(shader, vertex) {
    const source = shader
      .replace(/\/\*[\s\S]*?\*\/|\/\/[^\n]*/g, ' ')
      .replace(/#include\s*<(?:tonemapping|colorspace)_fragment>/g, '')
      .replace(/\b(flat\s+)?varying\s+(\w+)\s+([^;]+);/g, (_, flat, type, names) =>
        declarations(varyings, names, (name, location) =>
          `layout(location=${location}) ${flat ?? ''}${vertex ? 'out' : 'in'} ${type} ${name};`))
      .replace(/\buniform\s+(?:highp\s+)?sampler2D\s+sceneDepth\s*;/g, vertex ? '$&' : '')
      .replace(/\buniform\s+(?:highp\s+)?(sampler[23]D)\s+([^;]+);/g, (_, type, names) =>
        declarations(textures, names, (name, slot) =>
          `layout(set=1,binding=${slot}) uniform ${type} ${name};`));
    return prefix(source, vertex, program);
  }
  return { vert: stage(program.vertexShader, true), frag: stage(program.fragmentShader, false) };
}
