import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { writeFileSync, mkdirSync } from 'node:fs';

export const tests={
  async 'Hologram score and timed weather stay balanced through eight animated scenes'(t) {
    const save=t.args.mixdown==='1'||t.args.mixdown===1;
    const cwd=fileURLToPath(new URL('.',import.meta.url));
    const body=execFileSync('bun',['build','./soundtrack.js','--target=browser'],{cwd,maxBuffer:5_000_000});
    await t.page.route('**/soundtrack.js',route=>route.fulfill({body,contentType:'text/javascript'}));
    await t.goto('/');
    const timing=await t.page.evaluate(async ()=>(await import('/soundtrack.js')).sampleTiming());
    console.log('Music preparation times',JSON.stringify(timing));
    await t.check('First use and cached replay cover the same eight score openings',
      timing.cached.length===8 && timing.fresh.every(({kind,ms},i)=>kind===timing.cached[i].kind && ms>=0 && timing.cached[i].ms>=0));
    const levels=await t.page.evaluate(async save=>(await import('/soundtrack.js')).mixdown(save), save);
    await t.equal('All eight music and ambient arrangements rendered',levels.length,8);
    for(const {kind,rms,peak,stereo} of levels) {
      await t.check(kind+' has distinct stereo channels, audible sound and no overload',
        rms>.009 && rms<.17 && peak<.95 && peak>.03 && stereo>.002,JSON.stringify({rms,peak,stereo}));
    }
    console.log('Stereo master levels',JSON.stringify(levels));
    if(save) {
      const count=await t.page.evaluate(()=>window.stereoMix.length);
      const parts=[];
      for(let i=0;i<count;i+=524288){
        const encoded=await t.page.evaluate(i=>window.stereoMix.subarray(i,i+524288).toBase64(),i);
        parts.push(Buffer.from(encoded,'base64'));
      }
      const directory=new URL('../../../../target/holo-work/',import.meta.url);
      mkdirSync(directory,{recursive:true});
      writeFileSync(new URL('soundtrack.s16',directory),Buffer.concat(parts));
    }
  },
};
