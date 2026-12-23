export function writeLayerDepth(shader) {
  const entry = /\bvoid\s+main\s*\(\s*(?:void\s*)?\)\s*\{/;
  if (!entry.test(shader.fragmentShader)) throw new Error('Missing surface fragment entry point');
  shader.fragmentShader = shader.fragmentShader.replace(entry, '$&\n    gl_FragDepth=gl_FragCoord.z;');
}
