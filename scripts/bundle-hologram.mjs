import { existsSync, readFileSync, realpathSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { sculptureHeader, sculptureColumns, indexSize } from '../web-dashboard/hologram/worlds/sculpture-format.js';

const tfjsOnly = {
  name: 'tfjs-only',
  setup(build) {
    build.onResolve({ filter: /^@tensorflow(-models\/face-(landmarks-)?detection|\/tfjs-(core|converter|backend-webgl))$/ }, ({ path }) => ({
      path: require.resolve(path + '/dist/index.js'),
    }));
    build.onResolve({ filter: /^@mediapipe\/face_(mesh|detection)$/ }, ({ path }) => ({
      path, namespace: 'disabled-mediapipe',
    }));
    build.onLoad({ filter: /.*/, namespace: 'disabled-mediapipe' }, () => ({
      loader: 'js',
      contents: `
        class Unsupported {
          constructor() { throw new Error('Use the TensorFlow.js runtime.'); }
        }
        export { Unsupported as FaceMesh, Unsupported as FaceDetection };
      `,
    }));
    build.onLoad({ filter: /[\\/]long[\\/]src[\\/]long\.js$/ }, ({ path }) => {
      const source = readFileSync(path, 'utf8');
      const contents = source.replace(/try\s*\{\s*wasm = new WebAssembly\.Instance[^]*?catch \(e\) \{[^}]*\}/, '');
      if (contents === source) throw new Error('Expected long.js 4 with optional WebAssembly acceleration.');
      return { loader: 'js', contents };
    });
  },
};

function readModel(directory) {
  const model = JSON.parse(readFileSync(join(directory, 'model.json'), 'utf8'));
  if (!model.modelTopology || !model.weightsManifest?.length) throw new Error('Missing model or weights in ' + directory);
  for (const group of model.weightsManifest) {
    if (!group.weights?.length || !group.paths?.length) throw new Error('Missing weight group in ' + directory);
    let bytes = 0;
    group.paths = group.paths.map(path => {
      if (!/^[a-zA-Z0-9_-]+\.bin$/.test(path)) throw new Error('Expected a local model shard in ' + directory);
      const shard = readFileSync(join(directory, path));
      if (!shard.length) throw new Error('Empty model shard in ' + directory);
      bytes += shard.length;
      return shard.toString('base64');
    });
    const sizes = { float32: 4, int32: 4, float16: 2, uint16: 2, uint8: 1, bool: 1 };
    const expected = group.weights.reduce((total, weight) =>
      total + sizes[weight.quantization?.dtype ?? weight.dtype] * weight.shape.reduce((n, dim) => n * dim, 1), 0);
    if (expected !== bytes) throw new Error('Incorrect model shard size in ' + directory);
  }
  return model;
}

function modelExport(root) {
  const models = Object.fromEntries(['detector', 'landmarks'].map(name => [name, readModel(join(root, 'models', name))]));
  return `
const localModels = ${JSON.stringify(models)};
const modelUrls = new Map();
function decodeShard(encoded) {
  if (Uint8Array.fromBase64) return Uint8Array.fromBase64(encoded);
  const binary = atob(encoded);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return bytes;
}
export function aacHologramModel(name) {
  if (name !== 'detector' && name !== 'landmarks') throw new Error('Unknown hologram model.');
  if (!modelUrls.has(name)) {
    const model = localModels[name];
    for (const group of model.weightsManifest) {
      group.paths = group.paths.map(encoded =>
        URL.createObjectURL(new Blob([decodeShard(encoded)], { type: 'application/octet-stream' })));
    }
    modelUrls.set(name, URL.createObjectURL(new Blob([JSON.stringify(model)], { type: 'application/json' })));
  }
  return modelUrls.get(name);
}
`;
}

function atlas(root) {
  const maps = join(root, 'worlds/maps');
  if (!existsSync(maps)) return '';
  const textures = Object.fromEntries(['storm', 'dusk', 'cloud', 'sunrise', 'asphalt', 'grain', 'metropolitan', 'polar', 'supercell', 'sealine', 'violet', 'northsea', 'caustic', 'lunar', 'lime', 'lime-relief', 'strata', 'strata-relief', 'sandstone', 'sandstone-relief', 'arid', 'arid-relief', 'basalt', 'basalt-relief', 'lichen', 'lichen-relief'].map(name => {
    const bytes = readFileSync(join(maps, name + '.webp'));
    if (bytes.toString('ascii', 8, 12) !== 'WEBP') throw new Error('Invalid surface map ' + name);
    return [name, 'data:image/webp;base64,' + bytes.toString('base64')];
  }));
  return '\nconst worldMaps=' + JSON.stringify(textures) + ';\nexport function aacWorldMap(name){return worldMaps[name]}\n';
}

const sculptureAssets = {
  name: 'sculpture-assets',
  setup(build) {
    build.onLoad({ filter: /[\\/]worlds[\\/]sculptures[\\/][^\\/]+\.js$/ }, async ({ path }) => {
      const assets = await import('data:text/javascript;base64,' + readFileSync(path, 'base64'));
      const declarations = Object.entries(assets).map(([name, source]) => {
        const bytes = Buffer.from(source, 'base64');
        const { indices } = sculptureHeader(new DataView(bytes.buffer, bytes.byteOffset, bytes.length));
        if (indices > bytes.length || (bytes.length - indices) % indexSize) throw Error('Invalid sculpture ' + name);
        const columns = sculptureColumns(source, indices, false);
        if (sculptureColumns(columns, indices, true) !== source) throw Error('Lossy sculpture ' + name);
        const standalone = build.config.entrypoints.some(entry => realpathSync(entry) === path);
        return `export const ${name} =${standalone ? '' : ' () =>'} sculptureColumns(${JSON.stringify(columns)}, ${indices}, true);`;
      });
      return {
        loader: 'js',
        contents: `import { sculptureColumns } from ${JSON.stringify(join(dirname(path), '..', 'sculpture-format.js'))};\n` + declarations.join('\n'),
      };
    });
  },
};

export async function bundle(root, entry) {
  const result = await Bun.build({
    entrypoints: [join(root, entry)],
    target: 'browser',
    format: 'esm',
    minify: true,
    metafile: true,
    plugins: [tfjsOnly, sculptureAssets],
  });
  const inputs = Object.keys(result.metafile.inputs).map(path => path.replaceAll('\\', '/'));
  const outputs = Object.values(result.metafile.outputs);
  if (result.outputs.length !== 1 || outputs.length !== 1 || outputs[0].imports.length ||
      inputs.some(path => path.includes('node_modules/@mediapipe/') || path.endsWith('.wasm')) ||
      (entry !== 'detector.js' && inputs.some(path => /node_modules\/@tensorflow(-models)?\//.test(path)))) {
    throw new Error('Expected one standalone ' + entry + ' bundle with TensorFlow.js isolated in detector.js.');
  }
  const source = await result.outputs[0].text();
  if (/\bWebAssembly\b|\.wasm\b/.test(source)) throw new Error('Unexpected runtime dependency in ' + entry);
  const notice = '/*! Includes long.js under Apache-2.0, modified to remove optional binary acceleration. See THIRD-PARTY-NOTICES.txt. */\n';
  if (entry === 'detector.js') return notice + source + modelExport(root);
  if (entry === 'scenery.js' || entry === 'worlds/artwork.js' || entry.startsWith('../tests/')) return source + atlas(root);
  return source;
}

export async function presentation(root) {
  const hologram = await bundle(root, 'index.js');
  const landscapes = await bundle(root, 'landscapes.js');
  const scenery = await bundle(root, 'scenery.js');
  const acoustics = await bundle(root, 'audio.js');
  return { hologram, landscapes, scenery, acoustics };
}

if (import.meta.main) {
  if (existsSync('package.json')) {
    const { devDependencies } = JSON.parse(readFileSync('package.json', 'utf8'));
    for (const name of [
      'three', '@tensorflow/tfjs-core', '@tensorflow/tfjs-converter', '@tensorflow/tfjs-backend-webgl',
      '@tensorflow-models/face-detection', '@tensorflow-models/face-landmarks-detection',
    ]) {
      const { version } = JSON.parse(readFileSync(join('node_modules', name, 'package.json'), 'utf8'));
      if (version !== devDependencies[name]) throw new Error('Install the pinned version of ' + name);
    }
  }
  const root = 'web-dashboard/hologram';
  const viewer = await presentation(root);
  const detector = await bundle(root, 'detector.js');
  process.stdout.write(JSON.stringify({ ...viewer, detector }));
}
