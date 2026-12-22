import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const root=fileURLToPath(new URL('../../../../',import.meta.url));
const screens={
  'Duo open':[669,790,'flat','deck'],
  'Duo half open':[669,790,'duo','deck'],
  'Duo half open, ring':[669,790,'duo','ring'],
  'Duo closed':[594,387,'flat','deck'],
  'the narrowest one-row panel':[590,387,'flat','deck'],
  'the widest stacked panel':[589,387,'flat','deck'],
  'the narrowest phone':[320,568,'flat','deck'],
  'iPhone 17 Pro':[402,735,'flat','deck'],
  'iPhone 17 Pro, landscape':[750,337,'flat','ring'],
};
const short=['0%','55%','658M','$296.35'];
const long=['26.7M tokens · $34.38','316M tokens · $426.55','62.5K credits · 1 banked','$1,234,567.89','Not reported yet'];
const dates=['Today · Tue, Dec 22 · 5:23 AM · in 1h 0m','Today · Wed, Dec 23 · 12:48 PM · in 23h 59m','Tomorrow · Wed, Dec 23 · 11:23 AM','Wed, Dec 30 · in 12 days · 11:23 AM'];
let script;

async function open(t,[width,height,mode,kind]) {
  script??=execFileSync('bun',['build','./web-dashboard/tests/browser/optics/reading-panel.js','--target=browser'],{cwd:root,maxBuffer:24000000});
  const styles=readFileSync(root+'web-dashboard/leptos/style/app.css');
  const fonts=['public/assets/InstrumentSans','leptos/fonts/MartianMono'].map(path=>[path.split('/').at(-1),readFileSync(`${root}web-dashboard/${path}.ttf`)]);
  await t.page.setViewportSize({width,height});
  await t.page.route('**/reading-panel.js',route=>route.fulfill({body:script,contentType:'text/javascript'}));
  await t.page.route('**/app.css',route=>route.fulfill({body:styles,contentType:'text/css'}));
  for (const [name,body] of fonts) await t.page.route(`**/${name}.ttf`,route=>route.fulfill({body,contentType:'font/ttf'}));
  await t.page.route('**/reading-panel.html',route=>route.fulfill({contentType:'text/html',
    body:'<!doctype html><meta name="viewport" content="width=device-width"><link rel="stylesheet" href="/app.css"><body>'}));
  await t.goto('/reading-panel.html');
  await t.page.evaluate(async ([kind,mode])=>{
    window.show=await (await import('/reading-panel.js')).readingPanel(kind,mode);
  },[kind,mode]);
}

export const tests=Object.fromEntries(Object.entries(screens).map(([name,screen])=>['Whole amounts on '+name,async t=>{
  await open(t,screen);
  const shown=await t.page.evaluate(texts=>texts.map(text=>window.show(text)),[...short,...long,...dates,...short]);
  console.log(JSON.stringify(shown.map(({text,size,width,ink,picker,dock,cut})=>[text,size,Math.round(width),Math.round(ink),Math.round(picker),dock,cut])));
  await t.check('No amount or date loses its end',shown.every(row=>!row.cut),JSON.stringify(shown.filter(row=>row.cut)));
  await t.check('Short amounts keep the large type, before and after a long one',
    [...shown.slice(0,short.length),...shown.slice(-short.length)].every(row=>row.size>=20),JSON.stringify(shown));
  await t.check('The panel keeps its height and the reading picker stays usable',
    new Set(shown.map(row=>row.dock)).size===1 && shown.every(row=>row.picker>=24),JSON.stringify(shown));
}]));
