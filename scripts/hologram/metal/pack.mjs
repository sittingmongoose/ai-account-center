import { readFileSync, writeFileSync, mkdirSync, readdirSync, copyFileSync } from 'node:fs';
import { join } from 'node:path';
import { gunzipSync } from 'node:zlib';
import { fileURLToPath } from 'node:url';
import { nativeLayouts } from './fields.mjs';
import { bakeScenery } from './scenery.mjs';
import { prepareSkyline } from '../../../web-dashboard/hologram/worlds/towers.js';
import { programDigest } from './catalog.mjs';
import { catalogEvery, stylesEvery } from './variants.mjs';
import { validateArchive } from './archive.mjs';

const root = fileURLToPath(new URL('../../../',import.meta.url));
const [derived, resources] = process.argv.slice(2);
if (!derived || !resources) throw Error('Specify the derived sources and app resources directories');
const scenes = join(root,'ios-app/Renderer');
const archive = JSON.parse(gunzipSync(readFileSync(join(scenes,'Landscapes.gz'))));
validateArchive(archive);
const {digest, layouts, styles, metal} = archive;
const staticData = bakeScenery(()=>{
  prepareSkyline();
  return catalogEvery();
}, {packed:true});
if (staticData.bytes.length >= 32*1024*1024) throw Error('Native scenery exceeds 32 MiB');
const actual = programDigest(staticData.result);
if (digest!==actual || JSON.stringify(stylesEvery(layouts))!==JSON.stringify(styles)) throw Error('Changed surface programs. Run node scripts/hologram/metal/bake.mjs');
const result = await Bun.build({
  entrypoints:[join(scenes,'entry.js')], target:'browser', format:'iife', minify:true,
  sourcemap:'none', splitting:false, write:false, metafile:true,
});
if (!result.success || result.outputs.length!==1) throw new AggregateError(result.logs,'Unable to build landscape scene code');
const source = await result.outputs[0].text();
if (/WebGLRenderer|createShader\(|\bfetch\(|\bimport\s*\(/.test(source)) throw Error('Native scenes must be self-contained');
const notices = join(root,'web-dashboard/public/assets/THIRD-PARTY-NOTICES.txt');
const words = path => readFileSync(path,'utf8').trim().split(/\s+/).join(' ');
for (const folder of new Set(Object.keys(result.metafile.inputs).flatMap(path => path.match(/^.*node_modules\/(?:@[^/]+\/)?[^/]+/) ?? []))) {
  const license = readdirSync(folder).find(name => /^licen[cs]e/i.test(name));
  if (!license || !words(notices).includes(words(join(folder,license)))) throw Error('The third-party notices lack the license of '+folder);
}
const packedLayouts = nativeLayouts(layouts);
const maps = join(root,'web-dashboard/hologram/worlds/maps');
mkdirSync(derived,{recursive:true});
mkdirSync(join(resources,'AACMaps'),{recursive:true});
function update(path,body) {
  try {
    if (readFileSync(path,'utf8')===body) return;
  } catch (error) {
    if (error.code!=='ENOENT') throw error;
  }
  writeFileSync(path,body);
}
update(join(derived,'Landscapes.metal'),metal);
writeFileSync(join(resources,'AACScenery.bin'),staticData.bytes);
update(join(resources,'AACScenes.jsbundle'),source+'\n;globalThis.aacScenes=globalThis.__aacOpen('+packedLayouts+','+JSON.stringify(staticData.directory)+');\n');
update(join(resources,'AACStyles.json'),JSON.stringify(styles));
for (const name of readdirSync(maps)) {
  if (name.endsWith('.webp')) copyFileSync(join(maps,name),join(resources,'AACMaps',name));
}
copyFileSync(notices,join(resources,'THIRD-PARTY-NOTICES.txt'));
console.log('Built',styles.length,'Metal configurations from',Object.keys(layouts).length,'shader pairs');
