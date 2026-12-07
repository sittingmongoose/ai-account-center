import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import dashboard from '../browser-check.config.mjs';

const parentDir = fileURLToPath(new URL('..', import.meta.url));
const fixtureDir = fileURLToPath(new URL('./fixtures/', import.meta.url));
const computers = new URL('../../../public/computers.json', import.meta.url);
const aliasCard = 'vm.card-fixture--legacy-alias.json';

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
          const source = path.join(fixtureDir, name);
          const dest = path.join(cards, name);
          if (name === aliasCard) {
            const { mac: { sshAlias } } = JSON.parse(fs.readFileSync(computers, 'utf8'));
            const card = fs.readFileSync(source, 'utf8').replace('mac.chart-review', `${sshAlias}.chart-review`);
            fs.writeFileSync(dest, card, { flag: 'wx' });
          } else {
            fs.copyFileSync(source, dest, fs.constants.COPYFILE_EXCL);
          }
        }
        return state;
      } catch (error) {
        await base.teardown(null, state);
        throw error;
      }
    },
  };
};
