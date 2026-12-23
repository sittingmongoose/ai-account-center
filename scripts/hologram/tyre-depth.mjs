import { execFileSync } from 'node:child_process';
import { writeFileSync,readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { routes, track, pavementSpan, density, stride, samples } from '../../web-dashboard/hologram/worlds/traffic-routes.js';
import { roadSlope } from '../../web-dashboard/hologram/worlds/passage.js';

const directory=new URL('../../web-dashboard/hologram/worlds/',import.meta.url);
const map=fileURLToPath(new URL('maps/grain.webp',directory));
const pixels=execFileSync('ffmpeg',['-loglevel','error','-threads','1','-i',map,'-vf','vflip','-pix_fmt','rgb24','-f','rawvideo','-']);
if (pixels.length!==512*512*3) throw Error('Changed road texture size');
const red=(x,y)=>pixels[3*((y&511)*512+(x&511))]/255;
const mix=(a,b,t)=>a+(b-a)*t;

function grain(u,v) {
  const x=u*512-.5,y=v*512-.5;
  const a=Math.floor(x),b=Math.floor(y);
  return mix(mix(red(a,b),red(a+1,b),x-a),mix(red(a,b+1),red(a+1,b+1),x-a),y-b)-.5;
}

const smoothstep=(a,b,x)=>{const t=Math.min(1,Math.max(0,(x-a)/(b-a)));return t*t*(3-2*t);};

function surface(x,z) {
  const slope=roadSlope(x,z);
  const gutter=(1-smoothstep(0,1.45,Math.abs(slope-2.87)))*(1-smoothstep(3.04,3.12,slope));
  const tide=Math.sin(x*.38+z*.27)*.19+Math.sin(z*.96)*.115+Math.sin(x*1.13+z*.3)*.08;
  return .58+tide+.55*grain(x*.019,z*.019)+.094*grain(x*.116,z*.11)-.52*gutter;
}

const heights=Buffer.alloc(samples);
for (const [lane,[dx,dz,center]] of routes.entries()) {
  for(const side of [0,1]){
    for(let step=0;step<stride;step++){
      const along=step/density-pavementSpan/2;
      const across=center+(side*2-1)*track;
      const value=dx ? surface(along,across) : surface(across,along);
      heights[(lane*2+side)*stride+step]=Math.min(255,Math.max(0,Math.round((value-.14)*416)));
    }
  }
}
const path=new URL('tyre-heights.js',directory);
const code="export const tyreHeights='"+heights.toString('base64')+"';\n";
if (process.argv.includes('--check')) {
  if (readFileSync(path,'utf8')!==code) throw Error('Road height field changed');
} else writeFileSync(path,code);
