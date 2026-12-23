export const reel = {
  seconds: 12,
  scenes: [
    {kind:'skyline', clock:26.1, turn:.17, detail:true, approach:2.38, returnAt:5.04},
    {kind:'heat', clock:9, turn:.59, select:36, tap:4.7},
    {kind:'columns', clock:7, turn:-.19, detail:true, approach:3.24, returnAt:9.65},
    {kind:'stack', clock:14.93, turn:.51, select:18, tap:3.4},
    {kind:'beams', clock:27.1, turn:.26, detail:true, approach:3.24, returnAt:9.65},
    {kind:'ribbon', clock:2.44, turn:-.24, detail:true, approach:3.24, returnAt:9.65},
    {kind:'deck', clock:34.3, turn:.31, select:1, tap:2.7, spread:true, approach:6.7, returnAt:9.65},
    {kind:'ring', clock:6.5, turn:-.45, select:1, tap:7.9},
  ],
};

export function exhibit(name) {
  const [id, length, series, unit] = {
    skyline:['quota-skyline',3,1,'%'], columns:['quota',5,1,'%'], ribbon:['trend',240,3,'tokens'],
    heat:['heat',168,1,'USD'], ring:['donut',10,1,'tokens'], stack:['daily',27,3,'USD'],
    beams:['models',9,1,'USD'], deck:['info-kpis',5,1,'tokens'],
  }[name];
  const hours=name==='heat', shares=name==='ring';
  const items=Array.from({length},(_,i)=>{
    const row=hours?Math.floor(i/24):i%series;
    const col=hours?i%24:Math.floor(i/series);
    const value=shares?[41,22,13,9,7,4,1,1,1,1][i]:Math.round((.55+.41*Math.sin(col*.29+row+i*.77))*(name==='stack'?33:100));
    return {
      id:'test-'+i, label:'Reading '+(1+i), text:unit==='USD'?'$'+value:value+(unit==='%'?'%':'M'),
      state:'measured', value, col, row, at:col*3600000, end:(col+1)*3600000, series:'tool-'+row,
      share:shares?value+'%':undefined,
    };
  });
  return {id, kind:name==='beams'?'stack':name, items, max:100, unit, heatView:hours?'dial':undefined};
}
