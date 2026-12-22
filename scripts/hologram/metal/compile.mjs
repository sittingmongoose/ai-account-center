import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { programLayout, stageSource } from './shaders-metal.mjs';
import { depthEntry, shaderPair } from './shaders-glsl.mjs';

function run(cwd, tool, ...args) {
  const { error, status, stdout, stderr } = spawnSync(tool, args, { cwd, encoding: 'utf8' });
  if (error) throw error;
  if (status !== 0) throw new Error(`${tool} ${args.join(' ')}\n${stdout}${stderr}`);
  return stdout;
}

function metalStage(cwd, stage, name) {
  const file = stage + '.spv';
  const reflection = JSON.parse(run(cwd, 'spirv-cross', file, '--reflect'));
  const msl = run(cwd, 'spirv-cross', file, '--msl', '--msl-ios', '--msl-version', '20400',
    '--msl-decoration-binding', '--msl-framebuffer-fetch', '--fixup-clipspace', '--rename-entry-point', 'main', name, stage);
  return { reflection, source: stageSource(msl, stage, name) };
}

export function compileProgram(program) {
  const { key } = program;
  if (!/^p[a-zA-Z0-9]*$/.test(key)) throw new Error(`Invalid Metal program key ${key}`);
  const cwd = mkdtempSync(join(tmpdir(), 'aac-metal-'));
  try {
    const { vert, frag } = shaderPair(program);
    writeFileSync(join(cwd, 'shader.vert'), vert);
    writeFileSync(join(cwd, 'shader.frag'), frag);
    if (program.writesDepth) writeFileSync(join(cwd, 'shader.frag'), depthEntry(run(cwd, 'glslangValidator', '-E', 'shader.frag')));
    const target = frag.includes('#extension GL_KHR_shader_subgroup_vote : require') ? ['--target-env', 'vulkan1.1'] : [];
    run(cwd, 'glslangValidator', '-V', ...target, '-R', '--sdub', 'AACUniforms', '0', '0',
      '--aml', '-Os', '--lto', '-l', 'shader.vert', 'shader.frag');
    if (/\bmediump\b/.test(frag)) {
      run(cwd, 'spirv-opt', '--convert-relaxed-to-half', '--simplify-instructions',
        '--redundancy-elimination', '--eliminate-dead-code-aggressive', 'frag.spv', '-o', 'frag.spv');
    }
    const vertex = metalStage(cwd, 'vert', key + '_v');
    const fragment = metalStage(cwd, 'frag', key + '_f');
    return { source: vertex.source + fragment.source, ...programLayout(vertex.reflection, fragment.reflection) };
  } catch (error) {
    throw new Error(`${key}: ${error.message}`, { cause: error });
  } finally {
    rmSync(cwd, { recursive: true, force: true });
  }
}
