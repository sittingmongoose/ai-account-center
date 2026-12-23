import { fileURLToPath } from 'node:url';
import { writeFileSync } from 'node:fs';
import { exhibit, reel } from '../../../web-dashboard/tests/browser/optics/samples.js';

const names=['skyline','heat','columns','ring','ribbon','beams','stack','deck'];
const models=['Atlas','Iris','Summit','Marlin','Delta','Cascade','Echo','Tower','North','South'];
const make = name => {
  const chart = exhibit(name);
  const selected = {ring:0,heat:44,columns:2,skyline:1,ribbon:101,beams:3,stack:10,deck:2}[name];
  const providers = ['Claude','Codex','Gemini'];
  const windows=['5h','Weekly','Daily'];
  for (const [index,item] of chart.items.entries()) {
    if (name==='skyline' || name==='columns') {
      item.provider=providers[index%3];
      item.owner=['Studio','Personal','Work','Lab','Research'][index];
      item.series=windows[index%3];
      item.label=item.provider+' · '+item.owner+' · '+item.series;
    } else if (name==='ring' || name==='beams') {
      item.label=models[index];
      if(name==='ring') item.text=(item.value*1.38).toFixed(1)+'M';
    } else if (name==='heat') {
      item.label=['Mon','Tue','Wed','Thu','Fri','Sat','Sun'][item.row]+' · '+item.col+':00';
    } else if (name==='stack' || name==='ribbon') {
      item.label='Dec '+(1+item.col);
      item.series=providers[item.row];
      if(name==='stack') item.stackTotal='$'+chart.items.filter(i=>i.col===item.col).reduce((sum,i)=>sum+i.value,0);
    } else if(name==='deck') {
      item.label=['Requests','Tokens','Cost','Cache hit','Sessions'][index];
      item.text=['5,784','138M','$184.20','81%','132'][index];
    }
  }
  return {chart, selected:chart.items[selected].id, finish:'cinematic',dark:true,reason:'refresh',direction:1};
};
function allocate(total,weights) {
  const scale=total/weights.reduce((sum,x)=>sum+x,0);
  let assigned=0, running=0;
  return weights.map(x=>{
    running+=x;
    const value=Math.round(scale*running)-assigned;
    assigned+=value;
    return value;
  });
}

function week(phase = 0) {
  const scenes=Object.fromEntries(names.map(name=>[name,make(name)]));
  const money=cents=>'$'+(cents/100).toFixed(2);
  const millions=amount=>amount>=1000000 ? (amount/1000000).toFixed(2)+'M' : Math.round(amount/1000)+'K';
  const days=['Mon','Tue','Wed','Thu','Fri','Sat','Sun'];
  const active=[.68,.91,.62,1.32,.86,.43,1.03];
  const shares=[41-phase,22+phase,13,9,7,4,1,1,1,1];
  const cost=18420+phase*57;
  const tokens=138000000+phase*1000000;
  const daily=allocate(cost,active);
  const price=allocate(cost,[34,22,15,12,8,4.4,2.1,1.5,.6,.4]);
  const budget=[43+phase,78+phase,56+phase,91+phase,22];
  const pulse=(x,h,w)=>Math.exp(-((x-h)**2)/w);
  const rhythm=(day,h,series)=>.035+.76*pulse(h,10.5-1.7*series+Math.sin(day),7)
    +1.26*pulse(h,15.2+1.9*series+Math.cos(day*2),6)+.4*pulse(h,21.2-.8*series,9);
  const daySeries=daily.map((v,i)=>allocate(v,[.64+.3*Math.sin(i),.49+.14*Math.cos(i*2),.41+.14*Math.cos(i*.56)]));
  const hourSeries=daily.map((_,i)=>Array.from({length:24},(_,h)=>rhythm(i,h,1)*(.83+.31*Math.sin(i+h*.95))));
  const hours=daily.flatMap((v,i)=>allocate(v,hourSeries[i]));
  const job=(kind,row,col,value,text)=>({
    id:'sample-'+kind+'-'+row+'-'+col, state:'measured', value, col, row, text,
    series:['Claude','Codex','Gemini'][row],
  });
  const weekStart=Date.UTC(2026,10,30);
  const dailyItems=daySeries.flatMap((parts,day)=>parts.map((v,s)=>({
    ...job('bill',s,day,v/100,money(v)), label:days[day], stackTotal:money(daily[day]),
    at:weekStart+day*86400000, end:weekStart+(day+1)*86400000,
  })));
  const weights=Array.from({length:56*3},(_,i)=>{
    const t=Math.floor(i/3), d=Math.floor(t/8), s=i%3;
    return daySeries[d][s]*rhythm(d,1.5+t%8*3,s)*(1+.136*Math.sin(3*d+i*.34));
  });
  const trends=allocate(tokens,weights).map((amount,i)=>{
    const col=Math.floor(i/3), row=i%3, hour=(col%8)*3;
    return {...job('tokens',row,col,amount,millions(amount)),
      label:days[Math.floor(col/8)]+' · '+hour+':00',at:weekStart+10800000*col,end:weekStart+10800000*(col+1)};
  });
  function replace(name,items,max,selected) {
    scenes[name].chart.items=items;
    scenes[name].chart.max=max;
    scenes[name].selected=items[selected].id;
  }
  replace('ribbon',trends,Math.max(...trends.map(item=>item.value)),87);
  replace('stack',dailyItems,Math.max(...daily)/100,10);
  replace('heat',scenes.heat.chart.items.map((item,i)=>({
    ...item,value:hours[i]/100,text:money(hours[i]),
  })),Math.max(...hours)/100,44);
  replace('beams',price.map((v,i)=>({
    ...job('port',0,i,v/100,money(v)),label:models[i],
  })),Math.max(...price)/100,3);
  replace('ring',shares.map((v,i)=>({
    ...job('share',0,i,v*tokens/100,millions(v*tokens/100)),share:v+'%',label:models[i],
  })),tokens,0);
  Object.assign(scenes.deck.chart.items[1],{text:tokens/1000000+'M',value:tokens});
  Object.assign(scenes.deck.chart.items[2],{text:money(cost),value:cost/100});
  for(const name of ['skyline','columns']) {
    scenes[name].chart.items.forEach((item,i)=>Object.assign(item,{value:budget[i],text:budget[i]+'%'}));
  }
  return scenes;
}

export function sampleCharts() {
  return Object.fromEntries(names.map(name => [name, make(name)]));
}

export function sampleTour(script = reel) {
  return { ...script, samples: week(), updates: [1, 2, 3].map(week) };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  if (process.argv[3]) writeFileSync(process.argv[3], JSON.stringify(sampleTour()));
  writeFileSync(process.argv[2], JSON.stringify(sampleCharts()));
}
