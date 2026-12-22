import { readFileSync, writeFileSync } from 'node:fs';
import { gzipSync, gunzipSync } from 'node:zlib';
import { programDigest } from './catalog.mjs';
import { catalogEvery, stylesEvery } from './variants.mjs';
import { compileProgram } from './compile.mjs';
import { validateArchive } from './archive.mjs';

const archive = new URL('../../../ios-app/Renderer/Landscapes.gz', import.meta.url);
const programs = catalogEvery();
const digest = programDigest(programs);
if (process.argv.includes('--check')) {
  const data = JSON.parse(gunzipSync(readFileSync(archive)));
  validateArchive(data, programs);
  if (data.digest !== digest || JSON.stringify(stylesEvery(data.layouts)) !== JSON.stringify(data.styles)) {
    throw Error('Landscape shaders changed. Run node scripts/hologram/metal/bake.mjs');
  }
} else {
  const layouts = {};
  let metal = '';
  for (const program of programs) {
    const {source, ...layout} = compileProgram(program);
    metal += source;
    layouts[program.key] = layout;
  }
  const styles = stylesEvery(layouts);
  const catalog = {digest, layouts, styles, metal};
  validateArchive(catalog, programs);
  const data = gzipSync(JSON.stringify(catalog), {level:9});
  writeFileSync(archive, data);
  console.log('Metal source', metal.length, 'bytes, compressed archive', data.length, 'bytes,', styles.length, 'pipelines');
}
console.log(programs.length, 'Metal shader pairs', digest);
