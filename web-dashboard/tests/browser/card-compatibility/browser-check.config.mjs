import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import dashboard from '../browser-check.config.mjs';

const parentDir = fileURLToPath(new URL('..', import.meta.url));
const fixtureDir = fileURLToPath(new URL('./fixtures/', import.meta.url));

export default (ctx) => {
  const nested = Object.create(ctx);
  nested.configDir = parentDir;
  const base = dashboard(nested);
  return {
    ...base,
    async setup(...args) {
      const state = await base.setup(...args);
      try {
        const cards = path.join(state.reports, 'v1', 'writers', 'vm.card-fixture', 'cards');
        fs.mkdirSync(cards, { recursive: true });
        for (const name of fs.readdirSync(fixtureDir)) {
          fs.copyFileSync(path.join(fixtureDir, name), path.join(cards, name), fs.constants.COPYFILE_EXCL);
        }
        return state;
      } catch (error) {
        await base.teardown(null, state);
        throw error;
      }
    },
  };
};
