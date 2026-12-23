import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../../../../', import.meta.url));
const scripts = new Map();

function built(name) {
  if (!scripts.has(name)) {
    scripts.set(name, execFileSync('bun', ['build', `./web-dashboard/tests/browser/optics/${name}.js`, '--target=browser'], { cwd: root, maxBuffer: 24000000 }));
  }
  return scripts.get(name);
}

export async function openControls(t, name, { width, height }) {
  const file = path => readFileSync(`${root}web-dashboard/${path}`);
  const answers = {
    [name + '.js']: ['text/javascript', built(name)],
    'app.css': ['text/css', file('leptos/style/app.css')],
    'status-bar.css': ['text/css', file('public/status-bar.css')],
    'InstrumentSans.ttf': ['font/ttf', file('public/assets/InstrumentSans.ttf')],
    'MartianMono.ttf': ['font/ttf', file('leptos/fonts/MartianMono.ttf')],
    [name + '.html']: ['text/html', `<!doctype html><meta name="viewport" content="width=device-width"><link rel="icon" href="data:,">
      <link rel="stylesheet" href="/status-bar.css"><link rel="stylesheet" href="/app.css"><body>`],
  };
  await t.page.setViewportSize({ width, height });
  for (const [path, [contentType, body]] of Object.entries(answers)) await t.page.route('**/' + path, route => route.fulfill({ body, contentType }));
  await t.goto(`/${name}.html`);
}
