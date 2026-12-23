export const tests={
  async 'World highlight transfer to the browser surface before WebGPU'(t){
    await t.goto('/');
    const {sdr,rows}=await t.page.evaluate(()=>window.webglRange());
    console.log('SignalGPU',JSON.stringify({sdr,rows:rows.map(x=>[x.limit,x.data])}));
    const equal=(a,b)=>JSON.stringify(a)===JSON.stringify(b);
    await t.check('Immediate drop and reentry repeat byte for byte',equal(rows[0].data,rows[7].data)&&equal(rows[0].data,rows[9].data)&&equal(rows[5].data,rows[8].data));
    await t.check('Every fallback matches the dedicated SDR frame',rows.every(r=>equal(sdr,r.fallback)));
    await t.check('Bright neutrals at six alpha samples keep the hue and premultiplication',
      rows.every(r=>r.data.slice(8).every(([x,y,z,a])=>x===y&&y===z&&x<=a&&x>0))&&new Set(rows[0].data.slice(8).map(p=>p[3])).size>=5);
    await t.check('Black and three darker samples stay still',
      rows.every(r=>equal(r.data.slice(0,4),rows[0].data.slice(0,4)))&&equal(rows[0].data[0],[0,0,0,0]));
    await t.check('Peak output uses every available code for each alpha',
      rows[6].data.slice(8).every(([r,g,b,a])=>r===a&&g===a&&b===a),JSON.stringify(rows[6].data.slice(8)));
    await t.check('Above white stays ordered for each opacity',rows.slice(1,7).every((r,i)=>
      r.data.slice(8).every((p,k)=>p[0]>=rows[i].data[8+k][0])));
  },
};
