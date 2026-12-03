import { readFileSync } from 'node:fs';

export function addressCases() {
  const source = readFileSync(new URL('../../leptos/src/lib.rs', import.meta.url), 'utf8');
  const start = source.indexOf('fn the_classic_addresses_open_the_same_tabs');
  const block = source.slice(start, source.indexOf('] {', start));
  const cases = [...block.matchAll(/\("([^"]*)", "([^"]*)", Page::(\w+)\)/g)].map(([, path, search, page]) => [
    path,
    search,
    page.toLowerCase(),
  ]);
  if (cases.length < 20) throw new Error('lib.rs address cases not found');
  return cases;
}
