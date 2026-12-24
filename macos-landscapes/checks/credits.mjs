import { readFileSync, readdirSync } from 'node:fs';
import { basename, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../../', import.meta.url));
const [resources] = process.argv.slice(2);
if (!resources) throw Error('Specify the app resources directory');
const json = file => JSON.parse(readFileSync(join(root, file), 'utf8'));

async function packages() {
  const { dependencies, devDependencies } = json('package.json');
  const versions = { ...dependencies, ...devDependencies };
  const { outputs } = await Bun.build({
    entrypoints: ['ios-app/Renderer/entry.js', 'ios-app/Renderer/native-sound.js', 'KitSource/Studio.js'].map(file => join(root, file)),
    target: 'browser', packages: 'external',
  });
  const scripts = await Promise.all(outputs.map(output => output.text()));
  return scripts.flatMap(script => new Bun.Transpiler({ loader: 'js' }).scanImports(script)).map(({ path }) => {
    const name = path.split('/', path.startsWith('@') ? 2 : 1).join('/');
    return name + ' ' + versions[name];
  });
}

const instruments = Object.values(json('scripts/hologram/score/sources.json')).map(({ repo, sha }) => repo + '/tree/' + sha);
const recordings = Object.values(json('scripts/hologram/score/recordings.json')).flatMap(({ author, title, page }) => [author + ' - ' + title, page]);
const pictures = readdirSync(resources, { recursive: true }).filter(file => /\.(webp|png|jpe?g|usdz|glb|ttf|otf|woff2?)$/i.test(file)).map(file => basename(file));
const shipped = new Set([...await packages(), ...instruments, ...recordings, ...pictures]);

const credits = readFileSync(join(resources, 'THIRD-PARTY-NOTICES.txt'), 'utf8').split(/\s+/).join(' ');
const missing = [...shipped].filter(name => !new RegExp('(?<![\\w-])' + RegExp.escape(name) + '(?![\\w-])').test(credits));
if (missing.length) throw Error('The app does not credit ' + missing.join(', '));
console.log('PASS credits for all', shipped.size, 'packages, instruments, recordings, pictures, models and fonts in the app');
