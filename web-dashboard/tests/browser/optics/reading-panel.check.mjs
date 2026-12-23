import { openControls } from './control-page.mjs';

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
const usual=['claude · claude-opus-4-7','first.last.name1@example.com'];
const names=[...usual,'model-number-12-preview-2026-long-context-edition'];
const short=['0%','55%','658M','$296.35'];
const long=['26.7M tokens · $34.38','316M tokens · $426.55','62.5K credits · 1 banked','$1,234,567.89','Not reported yet'];
const dates=['Today · Tue, Dec 22 · 5:23 AM · in 1h 0m','Today · Wed, Dec 23 · 12:48 PM · in 23h 59m','Tomorrow · Wed, Dec 23 · 11:23 AM','Wed, Dec 30 · in 12 days · 11:23 AM'];
async function open(t,[width,height,mode,kind],name) {
  await openControls(t,'reading-panel',{width,height});
  await t.page.evaluate(async ([kind,mode,name])=>{
    window.show=await (await import('/reading-panel.js')).readingPanel(kind,mode,name);
  },[kind,mode,name]);
}

export const tests=Object.fromEntries(Object.entries(screens).map(([place,screen])=>['Whole amounts on '+place,async t=>{
  for (const name of names) {
    await open(t,screen,name);
    const shown=await t.page.evaluate(texts=>texts.map(text=>window.show(text)),[...short,...long,...dates,...short]);
    await t.equal(`${name}: no amount or date loses its end`,shown.filter(row=>row.cut),[]);
    await t.equal(`${name}: short amounts keep the large type, before and after a long one`,
      [...shown.slice(0,short.length),...shown.slice(-short.length)].filter(row=>row.size<20),[]);
    const oneLine=shown.filter(row=>row.nameLines===1);
    await t.equal(`${name}: the panel keeps its height while the name has one line`,oneLine.filter(row=>row.dock!==oneLine[0].dock).map(row=>[row.text,row.dock,oneLine[0].dock]),[]);
    if (usual.includes(name)) await t.equal(`${name}: the name has one line beside or above every amount`,oneLine.length,shown.length);
    await t.equal(`${name}: no word of the name breaks`,shown.filter(row=>row.broken.length),[]);
  }
}]));
