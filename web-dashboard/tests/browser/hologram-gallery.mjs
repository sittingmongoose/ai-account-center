import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../../../', import.meta.url));

export async function gallery(page) {
  const bundles = JSON.parse(execFileSync('bun', ['-e', [
    "import { presentation } from './scripts/bundle-hologram.mjs'",
    "process.stdout.write(JSON.stringify(await presentation('web-dashboard/hologram')))",
  ].join(';')], { cwd: root, maxBuffer: 16000000, encoding: 'utf8' }));
  for (const [name, body] of Object.entries(bundles)) {
    await page.route(url => url.pathname.endsWith('/'+name+'.mjs'),
      route => route.fulfill({ body, contentType: 'text/javascript' }));
  }
  const css = readFileSync(root + 'web-dashboard/leptos/style/app.css', 'utf8');
  await page.route(url => url.pathname === '/app/app.css',
    route => route.fulfill({ body: css, contentType: 'text/css' }));
}
