import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const root=fileURLToPath(new URL('../../../../',import.meta.url));
const build="import { bundle } from './scripts/bundle-hologram.mjs';process.stdout.write(await bundle('web-dashboard/hologram','../tests/browser/optics/look-marks.js'));";
const looks=['sculpted','mechanical','holographic'];

export const tests={
  async 'A look tells ground, air, glass and frame from the solid parts of a scene'(t) {
    const script=execFileSync('bun',['-e',build],{cwd:root,maxBuffer:24000000});
    await t.page.route('**/look-marks.js',route=>route.fulfill({body:script,contentType:'text/javascript'}));
    await t.page.route('**/look-marks.html',route=>route.fulfill({body:'<!doctype html>',contentType:'text/html'}));
    await t.goto('/look-marks.html');
    const seen=await t.page.evaluate(async styles=>(await import('/look-marks.js')).lookMarks(styles),['cinematic',...looks]);
    console.log(JSON.stringify(seen));
    const shows=(name,look)=>JSON.stringify({plain:seen[name].cinematic,worn:seen[name][look]});
    for (const look of looks) {
      for (const name of ['cut facets','boxes']) await t.check(`${look} shapes ${name}`,seen[name][look].spread>40,shows(name,look));
      for (const name of ['smooth ground','boxes behind a cloud','boxes behind a storm','boxes behind a sign and a leaf','front edge of the glass'])
        await t.check(`${look} draws no triangle and no edge on: ${name}`,seen[name][look].spread<=seen[name].cinematic.spread+4,shows(name,look));
      for (const name of ['black frame around the glass','black glass over the scene'])
        await t.check(`${look} leaves it black: ${name}`,seen[name][look].most.every((value,c)=>value<=seen[name].cinematic.most[c]+2),shows(name,look));
      const {least,most}=seen['boxes behind a storm'][look], {least:plain}=seen['boxes behind a storm'].cinematic;
      await t.check(`${look} colours the storm`,Math.max(...most.map((value,c)=>Math.abs((value+least[c])/2-plain[c])))>12,shows('boxes behind a storm',look));
    }
  },
};
