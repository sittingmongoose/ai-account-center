import { execFileSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { join } from 'node:path';

export default ({configDir}) => ({
  name: 'hologram-optics',
  static: 'static',
  testTimeoutMs: 30000,
  beforeEach: async t => {
    if (existsSync(join(configDir, 'static/fixture.js'))) return;
    const body = execFileSync('bun',['build','./fixture.js','--target=browser'],{cwd:configDir,maxBuffer:24000000});
    await t.page.route('**/fixture.js',route => route.fulfill({body,contentType:'text/javascript'}));
  },
});
